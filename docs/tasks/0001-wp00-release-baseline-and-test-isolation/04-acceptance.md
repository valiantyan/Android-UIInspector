- Task-ID: 0001-wp00-release-baseline-and-test-isolation
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0001-wp00-release-baseline-and-test-isolation` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `scripts/build-desktop-app.sh --release` 成功产出 Release `.app` 包，并在真机上完成冷/热启、工作区切屏、20× 快照刷新与宿主 `footprint` RSS 实测基线归档（日志含全部非空实测指标且不含私有包名） | e2e | - |
| AC-02 | REQ-02 | `cargo test -p inspector-adb adb_client::tests` 直调生产 `*_at` 函数通过正向、FAIL 与超限负向用例，且临时破坏 `device_sync_push` 长度字节序后单测必红 | e2e | - |
| AC-03 | REQ-03 | `cargo test -p inspector-app state::network::tests` 直调 `NetworkRingBuffer::upsert`/`clear` 验证 500 条上限、32MB 淘汰与 delta 字节账，且临时移除淘汰循环后单测必红 | e2e | - |
| AC-04 | REQ-04 | `./scripts/check-project.sh` 编译并运行 `AgentPureSelfTest` 直调生产 `NetworkCaptureManager` 产出 `network_contract.json` 并通过 Rust 协议单测，且临时改坏 `request_headers_stage` 键名后必红 | e2e | - |
| AC-05 | REQ-05 | `SourceConfig` CLI/环境变量解析单测全绿，且运行桌面 E2E 后宿主机真实 `~/Library/Application Support/Android-UIInspector/config.json` 的 `mtime` 与 SHA-256 哈希零变化 | e2e | - |
