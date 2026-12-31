- Task-ID: 0015-wp15-shell-uid-app-process-helper
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- **纯 ADB 只读降级模式（`ReadOnlyFallback`）物理瓶颈**：当前针对非 Debuggable Release 包或禁止 `run-as`/`attach-agent` 的进程，`crates/inspector-adb/src/fallback.rs` 每次快照均派生两次 ADB 子命令——`uiautomator dump`（冷启 ART JVM + 强制 `waitForIdle`，400–1,200 ms 且持续动画页面易失败）与 `screencap -p`（实测 `PFGM00` 单核 CPU PNG 编码耗时 982.4 ms），单帧合计 1,200–1,800 ms，且不支持只读自动刷新与稳定多窗口采集。
- **零侵入与 OEM 兼容性要求**：无法修改目标 Release APK 或依赖 Root；部分受限 OEM ROM 会拦截 `shell` UID 创建 `VirtualDisplay`（抛出 `SecurityException` 或静默输出全黑帧），必须保证权限拒绝、黑帧或 Helper 异常崩溃时均能无感降级回退，绝不中断快照且不删除既有 `uiautomator dump` + `screencap -p` 兜底路径。

## 目标定义

- 完成 Phase 6 工作包 **WP-15**：在现有 `aui_agent.dex` 内增量提供以 `uid=2000 (shell)` 运行的常驻 `app_process` Helper（`dev.aui.shell.ShellHelperEntry`），结合常驻 `UiAutomation` 多窗口树采集与 `VirtualDisplay`/`SurfaceControl` + `ImageReader` JPEG 85 截屏，将纯 ADB 只读降级单帧热路径耗时从 1,200–1,800 ms 提速 15–25× 至 **`< 100 ms`**，支持只读防抖 `PageChanged` 推送、OEM 权限拒绝/黑帧无感回退 `screencap`、Helper 崩溃无感回退旧 `fallback.rs` 兜底路径与断连零僵尸进程清理，并沉淀 `ADR-0009`（含演进至可选 60fps `MediaCodec` H.264 底座说明）。

## 已确认决策

- **单 DEX 零额外包复用**：在 `agent-android/src/dev/aui/shell/` 新增 `ShellHelperEntry.java` 及按职责拆分的辅助类（`ShellUiTreeCollector.java`、`ShellDisplayCapturer.java`，单文件均远小于 1,000 行），由 `./scripts/build-agent.sh` 自动编译进既有 `assets/agent/aui_agent.dex`，不新增额外 DEX 文件或外部依赖。
- **启动、连接与零僵尸退出**：Rust 侧通过 ADB Smart Socket 复用 `/data/local/tmp/aui_agent_<hash>.dex`（缺失时按需单 `sync:` 推送并确保可读权限），以 `CLASSPATH=/data/local/tmp/aui_agent_<hash>.dex app_process / dev.aui.shell.ShellHelperEntry <socket_name>` 启动；Helper 监听 `localabstract:<socket_name>`，执行单连接原子抢占，在对端断开、显式退出或空闲超时后自动释放 `UiAutomation`、`VirtualDisplay`/`ImageReader` 与套接字并干净退出进程（零僵尸 `app_process` / 零 FD 泄漏）。
- **高速 UI 树与协议复用**：Helper 启动时一次初始化 `UiAutomation`（专用 `HandlerThread` Looper + 反射适配 `UiAutomationConnection`，`FLAG_RETRIEVE_INTERACTIVE_WINDOWS | FLAG_REPORT_VIEW_IDS`，跳过 `waitForIdle`），遍历多窗口 `AccessibilityWindowInfo`/`AccessibilityNodeInfo`（严格 `finally` 调用 `recycle()` 防泄漏），复用 `BinarySnapshotWriter` 产出 AUI Wire v2 二进制骨架（`read_only_mode = true`）并附带紧凑交互状态与包名元数据，可选支持防抖只读 `PageChanged` 推送。
- **高速截屏与双层无感回退**：优先采用 `VirtualDisplay`/`SurfaceControl` + `ImageReader` 捕获最新帧、执行全黑帧检测并编码 JPEG 85（与树采集并发或流水线衔接确保 `PFGM00` Release 热帧 p50 `< 100 ms`）；遇到 `SecurityException` / `NoSuchMethodError` / `Throwable` / 超时 / 全黑帧或故障注入标志 `force_display_denied` 时，保留高速 `UiAutomation` 树并回传 `screenshot_fallback` 标记，由 Rust 侧无缝回退至 `screencap | gzip -1`（解码转有效 PNG）或 `screencap -p`；Helper 启动失败或异常崩溃时，无缝回退 `fallback.rs` 既有 `uiautomator dump` + `screencap -p` 兜底路径（严禁删除旧兜底）。
- **治理与红线约束**：新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md` 并同步 `docs/architecture.md` 与 `docs/invariants.md`；保持版本号 `3.4.1`；`Cargo.lock` 零新增外部第三方 crate；全仓所有生产文件 `< 1,000` 行；真机实测与 E2E 严格仅使用公开 `com.example.inspectordemo.release` 与 `com.example.inspectordemo`（零外部私有包名）；严禁修改 12 个 `AgentScaffold` 锁定脚本。

## 范围边界与 Non-Goals

- 本任务不实现 60–120fps `MediaCodec` H.264 投屏解码（仅在 `ADR-0009` 中明确其基于同一 `shell` Helper 底座的演进边界）。
- 不支持在只读降级模式下热修改目标进程内存属性或抓取进程内网络流量（`read_only_mode = true` 边界保持不变）。
- 不修改版本号（保持 `3.4.1`），不碰 `main`，不打 Tag，不引入新第三方依赖。

## 待决问题

- 无
