# 05 E2E 验收报告（0012-wp12-aui-wire-v2-and-flat-arena）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 6 | Passed: 6 | Failed: 0 | Missing: 0
- Runner: `command+desktop+probe`
- Command: `./scripts/e2e-project.sh docs/tasks/0012-wp12-aui-wire-v2-and-flat-arena`
- Executed-At: `2026-12-31T06:19:18Z`
- Acceptance-SHA256: `ebb2bc4b90a1e127b93789ce87b451bae41f0d7b9e19969a3288de076129a9a5`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-04 | Release 模式运行 `crates/inspector-protocol/tests/wire_v2_bench.rs`（`CountingAlloc` 全局分配计数）与 500 轮随机树增删改移 Fuzz 测试全绿：1,500 节点二进制骨架解码堆分配 `<= 10` 次、解码耗时 `< 0.2 ms`、旧树 Drop 耗时 `< 5 µs`；500 轮随机增/删/改/移严格满足 `apply_delta(base) == full_snapshot` 100% 等价 | e2e | PASS | `evidence/AC-01.log` | Release 模式 CountingAlloc 微基准与 500 轮随机树增删改移 Fuzz 全绿：1,500 节点二进制骨架解码堆分配 <= 10 次、解码 < 0.2 ms、Drop < 5 µs，500 轮随机变更严格满足 apply_delta(base) == full_snapshot |
| AC-02 | REQ-01, REQ-03, REQ-04 | `inspector-adb` 13.6 MB/s 限速回环混合压测、v1/v2 双轨握手回退与单次超时 `CancelReq` 离线单测全绿：并发 Bulk 流量下高优 `GetNodeProperties` P99 `< 6 ms`、单次超时 0 次误断连并保持会话可用、老探针（`protocol_version <= 1`）平滑回落 v1 JSON 通信 | e2e | PASS | `evidence/AC-02.log` | inspector-adb 离线单测全绿（47/47）：13.6 MB/s 限速混合压测下 GetNodeProperties P99 < 6 ms 且单次超时发 12B CancelReq 零误断连，v1 老探针平滑回落 JSON 线协议，v2 握手升级 MuxClient + 渐进 Delta + CancelReq 全部通过 |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-04 | Host-JVM `AgentPureSelfTest` 真实调用端侧 Wire v2 编码器与 `MuxTransport` 产出二进制骨架 + Delta + 分片/`CancelReq` 夹具，并经 Rust `inspector-protocol` 与 `inspector-source` / `inspector-app` 全量工作区单测反向全字段解码校验通过 | e2e | PASS | `evidence/AC-03.log` | Host-JVM AgentPureSelfTest（457 断言）产出真实 Wire v2 全量/Delta/32 KiB 多路复用分片/CancelReq 二进制夹具，并经 Rust 全量工作区单测反向全字段解码校验通过 |
| AC-04 | REQ-02, REQ-03, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）运行 `cargo run -p inspector-app --example e2e -- --pkg com.example.inspectordemo` 全绿：实测验证 Wire v2 握手（`protocol_version=2`）、渐进树图交付、`DeltaSnapshot` 增量生效与 `SetPropertyAndSync` 单轮属性热改同步 | e2e | PASS | `evidence/AC-04.log` | 物理真机 PFGM00（com.example.inspectordemo）实测 Wire v2 探针 E2E 全绿：验证 protocol_version=2 握手、渐进树图交付、DeltaSnapshot 增量生效与 SetPropertyAndSync 单轮热改同步 |
| AC-05 | REQ-02, REQ-03, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp09-render-isolation.e2e.ts`、`tests/wp11-registry-and-self-healing.e2e.ts`），验证平铺 Arena 与渐进树图交付零回归 | e2e | PASS | `evidence/AC-05.log` | 物理真机 PFGM00（com.example.inspectordemo）实测通过 4 套核心桌面 E2E 回归（20/20：desktop-inspector / wp02-desktop-fixes / wp09-render-isolation / wp11-registry-and-self-healing），平铺 Arena 与渐进树图交付零回归 |
| AC-06 | REQ-01, REQ-06 | `./scripts/build-agent.sh` 重建三架构 `.so`（16KB 对齐、0 `@plt`）与 `aui_agent.dex` 且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：ADR-0008 替代 ADR-0003、`docs/architecture.md` 与 `docs/invariants.md` 同步更新、版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行 | e2e | PASS | `evidence/AC-06.log` | ./scripts/build-agent.sh 重建三架构 16KB 对齐零 @plt .so 与 aui_agent.dex 且 CI=true ./scripts/check-project.sh (--locked) 全绿：ADR-0008 替代 ADR-0003、架构与不变量文档同步、版本 3.4.1、Cargo.lock 零新增外部 crate、全仓生产文件 < 1,000 行 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 1149 | `31e6ef87987c74bfaf27a7612ca093975cc714d00e3e3ebfa07666020cbe403c` |
| AC-02 | `evidence/AC-02.log` | 5462 | `0d02fdf88a2779c5b31ee48cea5cb88505a146ec483cbf10b18c3b3dd374108b` |
| AC-03 | `evidence/AC-03.log` | 21557 | `d0565211939ffb883e0c39e6b50260da99888274a5ad5bc3b4ee960e3dd1ff55` |
| AC-04 | `evidence/AC-04.log` | 1949 | `784854314f2d6f75aabbb5a457fa21ffd143837b1b0268512e5f7def357c04d5` |
| AC-05 | `evidence/AC-05.log` | 6566 | `74b7f7ebb7b20c4776358d957e4a9df9352dd74eeb6cd60bf882d8e234cb0f75` |
| AC-06 | `evidence/AC-06.log` | 23385 | `48fe2d2cc8cc3b43c5d9cbdbf21ea412c647618f2bc7afe08c8257bd29864169` |
