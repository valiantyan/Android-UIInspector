# 05 E2E 验收报告（0001-wp00-release-baseline-and-test-isolation）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 5 | Passed: 5 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0001-wp00-release-baseline-and-test-isolation`
- Executed-At: `2026-12-30T12:03:22Z`
- Acceptance-SHA256: `231f3cbc393d2a04af699d1e8435f3f1a39e99fea5cf5fc6f9700617f94d3834`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `scripts/build-desktop-app.sh --release` 成功产出 Release `.app` 包，并在真机上完成冷/热启、工作区切屏、20× 快照刷新与宿主 `footprint` RSS 实测基线归档（日志含全部非空实测指标且不含私有包名） | e2e | PASS | `evidence/AC-01.log` | Release 构建与实机基线采集通过（冷/热启、工作区切屏、20×快照与宿主 footprint/RSS 全部落盘且不含私有包名） |
| AC-02 | REQ-02 | `cargo test -p inspector-adb adb_client::tests` 直调生产 `*_at` 函数通过正向、FAIL 与超限负向用例，且临时破坏 `device_sync_push` 长度字节序后单测必红 | e2e | PASS | `evidence/AC-02.log` | adb_client.rs 直调生产 *_at 函数单测通过（含正向、FAIL 与超限负向用例，已完成字节序变异红灯反证） |
| AC-03 | REQ-03 | `cargo test -p inspector-app state::network::tests` 直调 `NetworkRingBuffer::upsert`/`clear` 验证 500 条上限、32MB 淘汰与 delta 字节账，且临时移除淘汰循环后单测必红 | e2e | PASS | `evidence/AC-03.log` | NetworkRingBuffer 直调 upsert/clear 单测通过（500 条上限、32MB 预算淘汰与 delta 字节账，已完成移除淘汰循环变异红灯反证） |
| AC-04 | REQ-04 | `./scripts/check-project.sh` 编译并运行 `AgentPureSelfTest` 直调生产 `NetworkCaptureManager` 产出 `network_contract.json` 并通过 Rust 协议单测，且临时改坏 `request_headers_stage` 键名后必红 | e2e | PASS | `evidence/AC-04.log` | Host-JVM org.json shim + AgentPureSelfTest 直调生产 NetworkCaptureManager 产出契约夹具并通过 Rust 协议单测（已完成键名变异红灯反证） |
| AC-05 | REQ-05 | `SourceConfig` CLI/环境变量解析单测全绿，且运行桌面 E2E 后宿主机真实 `~/Library/Application Support/Android-UIInspector/config.json` 的 `mtime` 与 SHA-256 哈希零变化 | e2e | PASS | `evidence/AC-05.log` | 桌面 E2E 全套通过 --config-path 隔离临时配置并在每用例 teardown 断言宿主机真实 config.json mtime 与 SHA-256 零变化 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 1911 | `a6a8a35651cd23575404d68c132f5054fd70a9304450af940ed9ef1281d72be8` |
| AC-02 | `evidence/AC-02.log` | 987 | `14504555628e666a5912b22fc0e35f761b0f74b7c2baaa57b149aea5f8441857` |
| AC-03 | `evidence/AC-03.log` | 1196 | `3667fcc66ab61d0fa443bc083f1d0456a2d31dcee0945944314b22b2f4804665` |
| AC-04 | `evidence/AC-04.log` | 9311 | `4db18ccf87db408293da8d5485868423a0954bf78eb3faffa7ca874a1b9e4b69` |
| AC-05 | `evidence/AC-05.log` | 3633 | `009ff520d8974106210499a212e96f7c040c63185e671f557b51a07bcd894db4` |
