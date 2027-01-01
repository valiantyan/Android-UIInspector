# `shell` UID 常驻 `app_process` Helper 加速纯 ADB 只读降级与双层无感回退

当目标进程为非 Debuggable Release 包、API 限制或 ROM 禁止 `run-as`/`attach-agent` 时，桌面端必须进入 **Read-Only Fallback**（纯 ADB 只读降级）。原有兜底实现（`crates/inspector-adb/src/fallback.rs`）每帧并发派生两次 ADB 子命令：`uiautomator dump`（每次冷启 ART JVM + 强制等待 `waitForIdle`，耗时 400–1,200 ms 且持续动画页面易失败）与 `screencap -p`（在 `PFGM00` 实测单核 PNG 压缩耗时 982.4 ms），单帧物理耗时锁死在 **1,200–1,800 ms**，且不支持只读自动刷新与稳定多窗口采集。

同时，我们必须严守零侵入边界（绝不修改目标 Release APK、无需 Root）、零新增第三方 crate 与单 DEX 产物约定，并兼容受限 OEM ROM 对 `shell` UID 创建 `VirtualDisplay` 的拦截（抛出 `SecurityException` 或静默输出全黑帧）。

## 备选方案（Considered Options）
- **仅优化传统 CLI 组合（`uiautomator dump` + `screencap | gzip -1`）**：虽可将截屏从 ~982 ms 压至 ~260 ms，但 `uiautomator dump` 每次仍须冷启 JVM 并阻塞 `waitForIdle`，单帧下限仍 > 650–1,200 ms，无法进入 `< 100 ms` 实时区间，且不支持只读 `PageChanged` 推送。
- **单独维护第二套独立 Helper DEX/APK**：引入额外构建与分发产物、增加 `sync:` 推送与哈希管理复杂度，违背单 `aui_agent.dex` 极简产物约束。
- **直接一步到位上马 60fps `MediaCodec` H.264 投屏流**：在桌面端引入 VideoToolbox/FFmpeg 解码复杂度与 4:2:0 亚采样色差风险，超出纯 ADB 只读降级提速的最小充分范围。

## 核心决策（Decision）
我们在既有 `assets/agent/aui_agent.dex` 内增量提供以 `uid=2000 (shell)` 独立运行的常驻 `app_process` Helper（`agent-android/src/dev/aui/shell/{ShellHelperEntry,ShellUiTreeCollector,ShellDisplayCapturer}.java`），并由 Rust 侧 `crates/inspector-adb/src/shell_helper.rs` 接入 `SessionInner::Fallback`：

1. **单 DEX 复用与零僵尸生命周期**：通过 ADB Smart Socket 复用 `/data/local/tmp/aui_agent_<hash>.dex`（按需单 `sync:` 推送 + `chmod 444` 兼容 Android 14+ Safer DCL），以 `CLASSPATH=... exec app_process -Xnoimage-dex2oat / dev.aui.shell.ShellHelperEntry <socket_name>` 启动并直连 `localabstract:<socket_name>`。Helper 实施单连接原子抢占；当活跃对端断开、收到 `Shutdown`、首次建连超时或空闲超时后，自动唤醒 `accept()`、依次释放 `UiAutomation` / `VirtualDisplay` / `ImageReader` / `LocalServerSocket` 并 `System.exit(0)`，Rust 侧 `close_sync`/`Drop` 同步关闭客户端与启动 `shell:` 流实现双保险零僵尸退出。
2. **常驻 `UiAutomation` 多窗口树与 Wire v2 复用**：启动时在专用 `HandlerThread` Looper 上一次连接 `UiAutomation`（反射适配 `UiAutomationConnection`，配置 `FLAG_RETRIEVE_INTERACTIVE_WINDOWS | FLAG_REPORT_VIEW_IDS`，跳过 `waitForIdle`），遍历多窗口并按 `layer` 排序，在 `finally` 中严格对所有 `AccessibilityWindowInfo`/`AccessibilityNodeInfo` 调用 `recycle()` 防泄漏；直接复用 `BinarySnapshotWriter.encodeFull` 输出 `read_only_mode = true` 的 Wire v2 扁平二进制骨架与紧凑交互状态元数据，并经速率受控防抖的 `OnAccessibilityEventListener` 推送只读 `PageChanged`。
3. **高速截屏与双层无感回退（不删除旧兜底）**：
   - **主路径**：并行于树采集，通过 API 26–33 `SurfaceControl.createDisplay(..., secure=false)` / API 34+ `DisplayManager.createVirtualDisplay` + `ImageReader(RGBA_8888)` 捕获最新帧、执行零分配全黑帧检测（区分 OEM/FLAG_SECURE 黑屏与深色主题 UI）并编码 JPEG 85（静态帧直接复用已校验最新帧），将 `PFGM00` Release 热帧压降至 **`< 100 ms`**（实测热帧 p50 约 12–35 ms）。
   - **第一层回退（OEM 权限拒绝 / 黑帧 / 故障注入 `force_display_denied`）**：捕获 `SecurityException` / `NoSuchMethodError` / `Throwable` / 超时 / 全黑帧，保留高速 `UiAutomation` 树并回传 `screenshot_status = "fallback"`，由 Rust 侧无缝走 `screencap | gzip -1`（解码转标准 PNG）→ `screencap -p` 获取有效像素，0 报错不中断快照。
   - **第二层回退（Helper 启动失败 / API < 26 / 进程异常崩溃）**：完整保留 `fallback.rs` 既有 `uiautomator dump` + `screencap -p` 兜底路径；`FallbackController` 捕获断连或启动失败后立即回收失效句柄并无缝切换至传统兜底。

## 演进至可选 60fps `MediaCodec` H.264 底座说明
本 ADR 建立的 `dev.aui.shell.ShellHelperEntry`（`uid=2000` 独立进程 + `DisplayManager`/`SurfaceControl` 镜像抽象 + Wire v2 多路复用帧）天然可作为未来可选 **60–120fps 实时投屏** 的统一底座：后续仅需在 `ShellDisplayCapturer` 旁增加 `MediaCodec` (`video/avc`) `createInputSurface()` 编码器替代 `ImageReader` 并在桌面侧接入 macOS VideoToolbox `CVPixelBuffer` 渲染即可实现目标 App 0 ms / 0 B 干扰的实时投屏；静止取色或吸色精度校验时仍自动回退无损 `PixelCopy`（ΔRGB = 0）。

## 影响与约束（Consequences）
- 严禁删除 `crates/inspector-adb/src/fallback.rs` 中的纯 CLI `uiautomator dump` + `screencap -p` 兜底实现；任何 OEM 拒权或 Helper 异常必须无感回退。
- Helper 严格运行在 `uid=2000 (shell)` 独立进程，不挂载目标 App 进程，不提供属性热改或网络抓包能力（`read_only_mode = true` 不可违背）。
- 每次断开只读会话后设备端不得残留 `ShellHelperEntry` `app_process` 进程，需由离线单测与真机 E2E 持续验证。
