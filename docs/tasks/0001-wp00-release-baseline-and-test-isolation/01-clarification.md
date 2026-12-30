- Task-ID: 0001-wp00-release-baseline-and-test-isolation
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 当前桌面 E2E 测速基线运行在未优化的 Debug 构建上，且根 `Cargo.toml` 未开启依赖优化，导致冷启、软件解码与 RSS 测量失真；`scripts/build-desktop-app.sh` 尚不支持 `--release`。
- 存在多处“假绿灯”单测与契约夹具：`crates/inspector-adb/src/adb_client.rs` 回环单测手写协议收发未调生产函数、`crates/inspector-app/src/state/network.rs` 淘汰测试复制了生产循环、`agent-android/test/AgentPureSelfTest.java` 手拼网络历史契约 JSON 未走生产 `NetworkCaptureManager.buildRecordJson` / `writeHistoryResponseToBaos`。
- 桌面 E2E 直接读写宿主机真实 `~/Library/Application Support/Android-UIInspector/config.json`，会永久改写开发者本地配置；且 `@e2e-dev/desktop` 仅白名单透传基础环境变量，会剥离自定义 `AUI_CONFIG_PATH`，必须同时支持 CLI `--config-path` 传参。

## 目标定义

- 建立可复现的 Release 实机性能/内存基线，消灭上述 Rust 与 Java→Rust 假绿灯测试并完成临时破坏反证，实现桌面 E2E 对宿主机真实 `config.json` 的零污染隔离。

## 已确认决策

- 基准分支与 PR 目标分支统一为 `valiantyan/feat-integrate-agent-scaffold`；本次为纯 `test`/`chore` 工程基线校准，按 ADR-0007 不升版（保持 `v3.4.1`）。
- 实机测试目标包仅通过本地运行期环境变量 `AUI_E2E_PKG` 注入，任何提交至 Git 仓库的代码、文档、日志及 Issue/PR 均禁止出现外部私有包名。
- `Cargo.toml` 增加 `[profile.dev.package."*"] opt-level = 2`；`scripts/build-desktop-app.sh` 新增 `--release` 开关（保持无参 Debug 兼容）。
- `adb_client.rs` 抽出内部 `*_at(addr: SocketAddr, ...)` 函数供生产路径与回环单测共用；`state/network.rs` 抽出零 GPUI 依赖的 `NetworkRingBuffer` 供 `InspectorApp` 与单测直接调用。
- 在 `agent-android/test/org/json/` 提供轻量 Host-JVM 运行时 `org.json` shim（仅挂在 `check-project.sh` 运行期 classpath 前置位置，编译 `agent-android/src` 仍严格对照真实 `android.jar`，且绝不打入 `aui_agent.dex`），让 `AgentPureSelfTest` 直调生产 `NetworkCaptureManager.buildRecordJson` / `emitRecord` / `writeHistoryResponseToBaos` 产出契约夹具。
- `SourceConfig::default_config_path()` 按 `--config-path` CLI 参数 → `AUI_CONFIG_PATH` 环境变量 → OS 默认路径优先级解析；`e2e.config.ts` 通过 `launchArguments` 传入临时配置文件路径，且 3 个桌面 E2E 套件在用例前后清理隔离文件并断言宿主机真实 `config.json` 未变更。

## 范围边界与 Non-Goals

- 不修改端侧生产探针逻辑（WP-01）与桌面端业务 Bug（WP-02）。
- 不修改 `sample-app` 或重构私有包 E2E 场景（WP-05）。
- 不修改 12 个 `AgentScaffold` 锁定脚本；不升级应用版本号。

## 待决问题

无
