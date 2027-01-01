- Task-ID: 0012-wp12-aui-wire-v2-and-flat-arena
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0012-wp12-aui-wire-v2-and-flat-arena` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-04 | Release 模式运行 `crates/inspector-protocol/tests/wire_v2_bench.rs`（`CountingAlloc` 全局分配计数）与 500 轮随机树增删改移 Fuzz 测试全绿：1,500 节点二进制骨架解码堆分配 `<= 10` 次、解码耗时 `< 0.2 ms`、旧树 Drop 耗时 `< 5 µs`；500 轮随机增/删/改/移严格满足 `apply_delta(base) == full_snapshot` 100% 等价 | e2e | - |
| AC-02 | REQ-01, REQ-03, REQ-04 | `inspector-adb` 13.6 MB/s 限速回环混合压测、v1/v2 双轨握手回退与单次超时 `CancelReq` 离线单测全绿：并发 Bulk 流量下高优 `GetNodeProperties` P99 `< 6 ms`、单次超时 0 次误断连并保持会话可用、老探针（`protocol_version <= 1`）平滑回落 v1 JSON 通信 | e2e | - |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-04 | Host-JVM `AgentPureSelfTest` 真实调用端侧 Wire v2 编码器与 `MuxTransport` 产出二进制骨架 + Delta + 分片/`CancelReq` 夹具，并经 Rust `inspector-protocol` 与 `inspector-source` / `inspector-app` 全量工作区单测反向全字段解码校验通过 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）运行 `cargo run -p inspector-app --example e2e -- --pkg com.example.inspectordemo` 全绿：实测验证 Wire v2 握手（`protocol_version=2`）、渐进树图交付、`DeltaSnapshot` 增量生效与 `SetPropertyAndSync` 单轮属性热改同步 | e2e | - |
| AC-05 | REQ-02, REQ-03, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp09-render-isolation.e2e.ts`、`tests/wp11-registry-and-self-healing.e2e.ts`），验证平铺 Arena 与渐进树图交付零回归 | e2e | - |
| AC-06 | REQ-01, REQ-06 | `./scripts/build-agent.sh` 重建三架构 `.so`（16KB 对齐、0 `@plt`）与 `aui_agent.dex` 且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：ADR-0008 替代 ADR-0003、`docs/architecture.md` 与 `docs/invariants.md` 同步更新、版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行 | e2e | - |
