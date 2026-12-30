- Task-ID: 0001-wp00-release-baseline-and-test-isolation

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 在根 `Cargo.toml` 增加 `[profile.dev.package."*"] opt-level = 2`；在 `scripts/build-desktop-app.sh` 增加 `--release` 参数支持并打包 `target/release/inspector-app` | `Cargo.toml`, `scripts/build-desktop-app.sh` |
| TASK-02 | REQ-02 | 在 `crates/inspector-adb/src/adb_client.rs` 抽出内部 `*_at(addr: SocketAddr, ...)` 函数并由生产接口委托；改写回环单测直调真实函数并补 `FAIL` 与超限负向用例，完成字节序破坏反证 | `crates/inspector-adb/src/adb_client.rs` |
| TASK-03 | REQ-03 | 在 `crates/inspector-app/src/state/network.rs` 抽出纯 Rust `NetworkRingBuffer` 并由 `InspectorApp` 委托；单测直调 `upsert`/`clear` 覆盖 500 条、32MB 与 delta 字节账，完成删除淘汰循环反证 | `crates/inspector-app/src/state/network.rs`, `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/state/events.rs`, `crates/inspector-app/src/views/network_window/mod.rs` |
| TASK-04 | REQ-04 | 新增测试专用 `agent-android/test/org/json/{JSONException,JSONObject,JSONArray}.java`；更新 `scripts/check-project.sh` 仅在 Host-JVM 运行期前置 shim classpath；改写 `AgentPureSelfTest.writeNetworkContractFixture` 直调生产 `NetworkCaptureManager.buildRecordJson`/`emitRecord`/`writeHistoryResponseToBaos` 并完成键名破坏反证 | `agent-android/test/org/json/*.java`, `agent-android/test/AgentPureSelfTest.java`, `scripts/check-project.sh` |
| TASK-05 | REQ-05 | 扩展 `SourceConfig::default_config_path()` 支持 `--config-path` 与 `AUI_CONFIG_PATH` 并补充单元测试；更新 `e2e.config.ts` 通过 `launchArguments` 传入临时配置文件，在桌面 E2E 套件中增加前后隔离清理与宿主机真实 `config.json` 零变更断言 | `crates/inspector-source/src/config.rs`, `e2e.config.ts`, `tests/isolated-config.ts`, `tests/desktop-inspector.e2e.ts`, `tests/adb-command-center.e2e.ts`, `tests/network-curl-window.e2e.ts` |
| TASK-06 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 新增脱敏 Release 实机基线测试 `tests/release-baseline.e2e.ts`，基于 Release 构建在真机采集冷/热启、工作区切屏、20× 快照刷新与宿主 `footprint` RSS 基线；冻结 `04-acceptance.md`、编写 `e2e-plan.json` 并执行 `./scripts/e2e.sh` 与 `./scripts/check.sh` 完成验收与隐私脱敏复核 | `tests/release-baseline.e2e.ts`, `docs/tasks/0001-wp00-release-baseline-and-test-isolation/04-acceptance.md`, `docs/tasks/0001-wp00-release-baseline-and-test-isolation/e2e-plan.json` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（仅新增内部数据结构 `NetworkRingBuffer` 与测试基础设施，无新增对外领域概念）
- 是否需要新增或替换 `docs/adr/`：否（不涉及架构决策变更）
- 是否触及 `docs/invariants.md`：否（保持主线程零阻塞与探针零侵入红线不变，并强化测试防伪能力）

## 风险与回滚方案

- **风险 1**：Host-JVM `org.json` shim 若与 Android 运行时行为存在细微转义差异，可能导致测试与真机表现不一致。**应对**：仅将 shim 放在 `agent-android/test/org/json/` 并在 `check-project.sh` 运行期单独挂入 classpath，编译 `agent-android/src` 时仍严格链接 `android.jar`，确保 `aui_agent.dex` 零受影响；shim 严格实现 RFC 8259 字符串转义。
- **风险 2**：E2E 实机日志意外输出私有包名。**应对**：目标包仅通过运行期 `AUI_E2E_PKG` 传入，基线脚本不打印包名，提交前对全部变更与 `evidence/` 执行关键词扫描清零。
- **回滚方式**：双向门改动，可直接 `git revert` 本次 Squash 提交恢复。
