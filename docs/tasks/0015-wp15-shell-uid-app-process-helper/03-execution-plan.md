- Task-ID: 0015-wp15-shell-uid-app-process-helper

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01, REQ-02 | 在 `agent-android/src/dev/aui/shell/` 实现 `ShellHelperEntry.java`（socket 监听、单连接抢占、空闲/断连退出、Wire v2 请求分发与防抖 `PageChanged` 推送）、`ShellUiTreeCollector.java`（常驻 `UiAutomation`/`UiAutomationConnection` 多窗口树遍历、`recycle()` 与 `BinarySnapshotWriter` 编码）与 `ShellDisplayCapturer.java`（API 26–35 `VirtualDisplay`/`SurfaceControl` + `ImageReader` JPEG 85、全黑帧检测与 `SecurityException`/`force_display_denied` 降级）；仅将 `BinarySnapshotWriter` 少量常量开放 `public` 以便复用；运行 `./scripts/build-agent.sh` 验证单一 `aui_agent.dex` 打包并在 `PFGM00` 实测确认最快最稳免 Root 截屏路径 | `agent-android/src/dev/aui/shell/ShellHelperEntry.java`, `agent-android/src/dev/aui/shell/ShellUiTreeCollector.java`, `agent-android/src/dev/aui/shell/ShellDisplayCapturer.java`, `agent-android/src/dev/aui/agent/BinarySnapshotWriter.java` |
| TASK-02 | REQ-02, REQ-03 | 在 `crates/inspector-protocol` 补充最小 gzip 解压/raw RGBA 转 PNG 辅助（复用既有 `flate2`，零新增 crate），在 `crates/inspector-adb/src/shell_helper.rs` 实现 `ShellHelperClient`（ADB Smart Socket 复用 `/data/local/tmp/aui_agent_<hash>.dex` 启动 `app_process`、直连 `localabstract:`、Wire v2 快照与 `PageChanged` 接收、`VirtualDisplay` 拒权时自动走 `screencap \| gzip -1`/`screencap -p`、`close_sync`/`Drop` 干净退出），接入 `fallback.rs` 与 `session.rs` 的 `SessionInner::Fallback`（保留完整旧 `uiautomator dump` + `screencap -p` 兜底路径并处理 Helper 崩溃自动回退），并让桌面 `state/mod.rs` / `views/toolbar.rs` 按需支持只读 Helper 的 `set_auto_sync` | `crates/inspector-protocol/src/frame.rs`, `crates/inspector-adb/src/shell_helper.rs`, `crates/inspector-adb/src/fallback.rs`, `crates/inspector-adb/src/session.rs`, `crates/inspector-adb/src/lib.rs`, `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/views/toolbar.rs` |
| TASK-03 | REQ-04 | 新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md`，同步更新 `docs/architecture.md` 与 `docs/invariants.md` | `docs/adr/0009-shell-uid-app-process-readonly-fallback.md`, `docs/architecture.md`, `docs/invariants.md` |
| TASK-04 | REQ-05 | 扩展 `agent-android/test/AgentPureSelfTest.java` 与 `crates/inspector-adb` 离线单元测试（覆盖回环往返、黑帧检测、`VirtualDisplay` 拒权回退、Helper 崩溃兜底、节点 `recycle()` 与断连/超时清理），并执行 >= 4 项 Shift-Left 变异反证 | `agent-android/test/AgentPureSelfTest.java`, `crates/inspector-adb/src/shell_helper.rs`, `crates/inspector-adb/src/fallback.rs`, `crates/inspector-adb/src/session.rs` |
| TASK-05 | REQ-06 | 扩展 `crates/inspector-app/examples/e2e.rs` 支持 `--release-fallback` 与 `--force-display-denied` 实测 `PFGM00` 上的 `com.example.inspectordemo.release`（热帧 p50 `< 100 ms`、权限拒绝无感回退、断连 0 僵尸进程核验），冻结 `04-acceptance.md` 与 `e2e-plan.json`，执行 `./scripts/e2e.sh`（含 `tests/coverage-gaps.e2e.ts` 与 `tests/desktop-inspector.e2e.ts` 回归）及 `CI=true ./scripts/check.sh` | `crates/inspector-app/examples/e2e.rs`, `docs/tasks/0015-wp15-shell-uid-app-process-helper/04-acceptance.md`, `docs/tasks/0015-wp15-shell-uid-app-process-helper/e2e-plan.json` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（沿用既有 **Read-Only Fallback** 与 **Skeleton Snapshot** 术语）
- 是否需要新增或替换 `docs/adr/`：是（新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md`，不替换既有 ADR）
- 是否触及 `docs/invariants.md`：是（补充第 4 节纯 ADB 只读降级安全中 `shell` UID `app_process` Helper 零侵入、双层无感回退与断连零僵尸进程约束）

## 风险与回滚方案

- **风险 1（Android 版本/OEM ROM `SurfaceControl`/`DisplayManager` 反射差异与静音黑帧）**：在 `ShellDisplayCapturer` 覆盖 API 26–33 `SurfaceControl.createDisplay` 与 API 34–35 `DisplayManager.createVirtualDisplay` 多签名反射，采样校验全黑帧并捕获一切异常；任何异常/超时/黑帧立即标记 `screenshot_fallback` 由 Rust 无缝回退 `screencap | gzip -1` / `screencap -p`。
- **风险 2（`app_process` 僵尸进程或 Binder 线程阻滞退出）**：Helper 内置单连接原子抢占、空闲超时与对端 EOF 检测，断连后依次关闭 `UiAutomation`、`VirtualDisplay`/`ImageReader`、`LocalServerSocket` 并执行 `System.exit(0)`；Rust `Drop`/`close_sync` 同步关闭 `localabstract:` 与启动 `shell:` 流确保双保险回收。
- **风险 3（Helper 崩溃导致只读模式不可用）**：保留全部 `fallback.rs` 既有 `uiautomator dump` + `screencap -p` 兜底代码；当 Helper 启动失败或运行时断连时自动清除失效句柄并无缝退回传统兜底。
- **回滚方案**：`ShellHelper` 为纯增量附加路径；若需回滚只需在 `SessionInner::Fallback` 中停用 `ShellHelperClient` 分支即可瞬时恢复原 `capture_fallback_snapshot` 行为，零破坏性变更。
