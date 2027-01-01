- Task-ID: 0015-wp15-shell-uid-app-process-helper
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 在 `agent-android/src/dev/aui/shell/` 实现 `shell` UID 常驻 `app_process` Helper（`ShellHelperEntry` 及按职责拆分的树采集与显示捕获类），随 `./scripts/build-agent.sh` 自动编译进既有 `aui_agent.dex`（零额外 DEX、零第三方依赖，`javac --release 11 -Xlint:unchecked -Werror` 全绿）：监听 `localabstract:<socket_name>`，单连接原子抢占，空闲超时或对端断开后自动释放全部资源并干净退出（零僵尸 `app_process`/零 FD 泄漏）；启动一次初始化 `UiAutomation`（`UiAutomationConnection` 反射适配、专用 `HandlerThread` Looper、`FLAG_RETRIEVE_INTERACTIVE_WINDOWS \| FLAG_REPORT_VIEW_IDS`、跳过 `waitForIdle`），遍历多窗口 `AccessibilityWindowInfo`/`AccessibilityNodeInfo`（`finally` 必调 `recycle()`），复用 Wire v2 `BinarySnapshotWriter` 产出 `read_only_mode = true` 二进制骨架与紧凑只读节点元数据，并支持事件率受控防抖的只读 `PageChanged` 推送 | P0 |
| REQ-02 | 在 Helper 中实现高速截屏管线与确定性 OEM 回退：优先通过 API 26–35 反射适配的 `VirtualDisplay`/`SurfaceControl` + `ImageReader` 捕获最新帧、执行全黑帧检测并编码 JPEG 85（与树采集配合保证 `PFGM00` Release 热帧 p50 `< 100 ms`）；捕获 `SecurityException`/`NoSuchMethodError`/`Throwable`/空帧/超时/全黑帧，或命中确定性故障注入参数 `force_display_denied` 时，保留高速 `UiAutomation` 树并回传 `screenshot_fallback` 降级标记，由 Rust 侧无缝回退 `screencap \| gzip -1`（转有效 PNG）或 `screencap -p` 获取有效截屏，绝不报错中断快照 | P0 |
| REQ-03 | 在 `crates/inspector-adb` 新增 `shell_helper.rs` 并接入 `fallback.rs` 与 `session.rs` 的 `SessionInner::Fallback`：通过 ADB Smart Socket 复用 `/data/local/tmp/aui_agent_<hash>.dex` 启动并直连 `localabstract:` 复用常驻 Helper（热路径零 CLI fork、全后台非阻塞 I/O、支持 `set_auto_sync` 与 `PageChanged` 推送、`close_sync`/`Drop` 干净终止 Helper）；当 `VirtualDisplay` 权限拒绝/黑帧时无感回退 `screencap` 且保留高速树；当 Helper 无法启动或异常崩溃时无感回退并完整保留 `fallback.rs` 既有 `uiautomator dump` + `screencap -p` 兜底路径 | P0 |
| REQ-04 | 新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md`（按既有 ADR 规范记录 Context、Considered Options、Decision、Consequences、OEM 安全与回退边界及演进至可选 60fps `MediaCodec` H.264 底座说明），并同步更新 `docs/architecture.md` 与 `docs/invariants.md` | P0 |
| REQ-05 | 补齐 Host-JVM 与 Rust 离线单测并执行 >= 4 项 Shift-Left 变异反证：扩展 `agent-android/test/AgentPureSelfTest.java` 覆盖 ShellHelper 协议编解码、多窗口树与交互标记映射、节点 `recycle()` 保证、全黑帧检测、`SecurityException`/`force_display_denied` 自动回退及断连/超时退出守卫；在 `crates/inspector-adb` 补齐 `ShellHelperClient` 回环往返、模拟 `VirtualDisplay` 权限拒绝自动回退 `screencap`、模拟 Helper 崩溃自动回退旧 `uiautomator` 路径、`screencap \| gzip -1` 原始 RGBA 转 PNG 解码与退出清理单测 | P0 |
| REQ-06 | 在物理真机 `PFGM00`（严格仅使用公开 `com.example.inspectordemo.release` 与 `com.example.inspectordemo`）实测 Release 降级基准与桌面 E2E 回归：连续 >= 5 帧命中 `shell-helper` + `VirtualDisplay` 且热帧 p50 `< 100 ms`；故障注入 `force_display_denied` 验证无感降级成功返回有效树 + 有效截屏且 0 报错；断开会话后核验设备端 0 残留僵尸 `ShellHelperEntry` 进程；跑通 `tests/coverage-gaps.e2e.ts` 与 `tests/desktop-inspector.e2e.ts` 回归；全量通过 `./scripts/build-agent.sh`、`./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh`（版本保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行） | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-05 | `./scripts/build-agent.sh` 成功将 `agent-android/src/dev/aui/shell/` 编译打包进单一 `aui_agent.dex`（无新增 DEX 文件，`javac --release 11 -Xlint:unchecked -Werror` 通过），且 Host-JVM `AgentPureSelfTest` 全绿覆盖 ShellHelper 协议、多窗口树映射、节点 `recycle()`、全黑帧检测、`SecurityException`/`force_display_denied` 降级与生命周期退出守卫 | e2e | - |
| AC-02 | REQ-02, REQ-03, REQ-05 | `crates/inspector-adb` 离线单元测试全绿：`ShellHelperClient` 回环往返（含多窗口树、JPEG、只读属性与防抖 `PageChanged`）、模拟 `VirtualDisplay` 权限拒绝自动回退 `screencap`、模拟 Helper 崩溃自动回退既有 `uiautomator` 兜底路径、`screencap \| gzip -1` RGBA 转 PNG 编码与断连清理 | e2e | - |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-06 | Android 物理真机 `PFGM00` 连接公开 Release 包 `com.example.inspectordemo.release` 执行纯 ADB 只读降级实测：连续采集 >= 5 帧命中 `shell-helper` 与 `VirtualDisplay`，热帧 p50 `< 100 ms`，返回有效多窗口树与有效 JPEG 截屏，且会话断开后设备端无残留僵尸 `ShellHelperEntry` `app_process` 进程 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-06 | Android 物理真机 `PFGM00` 连接 `com.example.inspectordemo.release` 触发确定性 `VirtualDisplay` 权限拒绝故障注入（`force_display_denied`）：断言无感降级成功返回有效 `UiAutomation` 树与有效截屏像素且 0 报错，会话断开后设备端无残留僵尸 `ShellHelperEntry` 进程 | e2e | - |
| AC-05 | REQ-03, REQ-06 | Android 物理真机 `PFGM00` 桌面 E2E 回归（`tests/coverage-gaps.e2e.ts` 覆盖 Release 只读降级 + `tests/desktop-inspector.e2e.ts` 覆盖 Debug 探针，仅使用公开 `sample-app`）全绿通过 | e2e | - |
| AC-06 | REQ-04, REQ-06 | 新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md` 并同步更新 `docs/architecture.md` 与 `docs/invariants.md`；`CI=true ./scripts/check-project.sh`（`--locked`）全绿：版本号保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓所有生产文件 `< 1,000` 行（0 新增豁免） | e2e | - |
