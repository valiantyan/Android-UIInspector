- Task-ID: 0001-wp00-release-baseline-and-test-isolation
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 根 `Cargo.toml` 启用 `[profile.dev.package."*"] opt-level = 2`，`scripts/build-desktop-app.sh` 支持 `--release` 参数，并基于 Release 构建在真机采集并归档冷/热启、工作区切屏、20× 快照刷新耗时与宿主 `footprint` RSS 真实基线 | P0 |
| REQ-02 | `crates/inspector-adb/src/adb_client.rs` 抽出内部 `*_at(addr: SocketAddr, ...)` 函数，回环单测直调真实 `device_sync_push` / `host_version` / `device_track_jdwp_once` 并补齐 `FAIL` 与超限负向用例 | P0 |
| REQ-03 | `crates/inspector-app/src/state/network.rs` 抽出零 GPUI 依赖的 `NetworkRingBuffer`，单测直调 `upsert` / `clear` 验证 500 条上限、32MB 预算淘汰与 delta 更新字节加减账 | P0 |
| REQ-04 | `agent-android/test/org/json/` 提供轻量 Host-JVM 运行时 `org.json` shim（不进入 `aui_agent.dex`，编译 `src` 仍对照真实 `android.jar`），`AgentPureSelfTest` 直调生产 `NetworkCaptureManager.buildRecordJson` / `emitRecord` / `writeHistoryResponseToBaos` 产出契约夹具并通过 Rust 协议单测 | P0 |
| REQ-05 | `SourceConfig::default_config_path()` 优先解析 `--config-path` CLI 参数与 `AUI_CONFIG_PATH` 环境变量，`e2e.config.ts` 与桌面 E2E Fixture 使用临时隔离配置并在前后清理，保证运行 E2E 后宿主机真实 `config.json` 的 `mtime` 与内容哈希零变化 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `scripts/build-desktop-app.sh --release` 成功产出 Release `.app` 包，并在真机上完成冷/热启、工作区切屏、20× 快照刷新与宿主 `footprint` RSS 实测基线归档（日志含全部非空实测指标且不含私有包名） | e2e | - |
| AC-02 | REQ-02 | `cargo test -p inspector-adb adb_client::tests` 直调生产 `*_at` 函数通过正向、FAIL 与超限负向用例，且临时破坏 `device_sync_push` 长度字节序后单测必红 | e2e | - |
| AC-03 | REQ-03 | `cargo test -p inspector-app state::network::tests` 直调 `NetworkRingBuffer::upsert`/`clear` 验证 500 条上限、32MB 淘汰与 delta 字节账，且临时移除淘汰循环后单测必红 | e2e | - |
| AC-04 | REQ-04 | `./scripts/check-project.sh` 编译并运行 `AgentPureSelfTest` 直调生产 `NetworkCaptureManager` 产出 `network_contract.json` 并通过 Rust 协议单测，且临时改坏 `request_headers_stage` 键名后必红 | e2e | - |
| AC-05 | REQ-05 | `SourceConfig` CLI/环境变量解析单测全绿，且运行桌面 E2E 后宿主机真实 `~/Library/Application Support/Android-UIInspector/config.json` 的 `mtime` 与 SHA-256 哈希零变化 | e2e | - |
