- Task-ID: 0012-wp12-aui-wire-v2-and-flat-arena
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 在 `inspector-protocol` 拆分 `frame.rs`、`snapshot.rs`、`wire_v2.rs`、`lib.rs`（每文件 `< 1,000` 行），实现 AUI Wire v2 12 字节多路复用分片头（`[magic=0xA2][flags][msg_type:u16][req_id:u32][len:u32]`）、`len <= MAX_FRAME_LEN` 与有界 `MORE_FRAG` 重组校验，以及 `Pong`（`protocol_version = 2`）双轨协商向后兼容旧 v1 探针 | P0 |
| REQ-02 | 实现编译期锁定 72 字节的 `UiNodeFlat` 连续 Arena（`Vec<UiNodeFlat>` + 单块 UTF-8 String Slab + 前序 `subtree_end: u32` O(1) `is_descendant_of` 与 `hit_test` 整子树剪枝 + 解码直填 `id_to_idx` 彻底移除 `SnapshotIndex::build`）、端侧零依赖二进制骨架直写（无压缩直传）、基于 64-bit 节点指纹表的增量 `DeltaSnapshot` 与复合 `SetPropertyAndSync`，并将 `inspector-app`、`inspector-source`、`inspector-adb/fallback.rs` 全量迁移至平铺 Arena | P0 |
| REQ-03 | 拆掉端侧 `writeLock` 内压缩与桌面全局 `Mutex<RpcChannel>`：端侧拆分为 `Reader` / `Interactive` / `Bulk(Latest-Wins)` / `MuxWriter`（每 32 KB Bulk 分片让锁检查高优与取消）；桌面端实现按 `req_id` 全双工 `inflight` 映射、单次超时仅移除 `inflight[req_id]` 并发送 12 B `CancelReq(req_id)`（绝不 `shutdown` 误杀整连）、`select_node` 单槽 Latest-Wins + `CancelReq`、以及 `GetSnapshot` 树图拆帧渐进交付 | P0 |
| REQ-04 | 补齐跨端 Java↔Rust Wire v2 二进制夹具互操作（含全量骨架、Delta、分片与 `CancelReq`）、v1 兼容回退测试、Release `CountingAlloc` 微基准（1,500 节点 `<= 10` 分配 / `< 0.2 ms` 解码 / `< 5 µs` Drop）、500 轮随机树增删改移 Fuzz 等价测试，以及 13.6 MB/s 限速回环混合压测（`GetNodeProperties` P99 `< 6 ms` 且 0 次超时误断连） | P0 |
| REQ-05 | 在物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过 Wire v2 探针 E2E（含 v2 握手、渐进树图交付、Delta 快照与 `SetPropertyAndSync`）及核心桌面 E2E 回归（`desktop-inspector`、`wp02-desktop-fixes`、`wp09-render-isolation`、`wp11-registry-and-self-healing`） | P0 |
| REQ-06 | 新建 `docs/adr/0008-aui-wire-v2-multiplexed-binary-and-flat-arena.md` 并删除旧 `docs/adr/0003-skeleton-snapshot-and-handrolled-fast-json-wire.md`，同步更新 `docs/architecture.md` 与 `docs/invariants.md`；保持版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行，重建并验证三架构 `.so` 与 `aui_agent.dex` | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-04 | Release 模式运行 `crates/inspector-protocol/tests/wire_v2_bench.rs`（`CountingAlloc` 全局分配计数）与 500 轮随机树增删改移 Fuzz 测试全绿：1,500 节点二进制骨架解码堆分配 `<= 10` 次、解码耗时 `< 0.2 ms`、旧树 Drop 耗时 `< 5 µs`；500 轮随机增/删/改/移严格满足 `apply_delta(base) == full_snapshot` 100% 等价 | e2e | - |
| AC-02 | REQ-01, REQ-03, REQ-04 | `inspector-adb` 13.6 MB/s 限速回环混合压测、v1/v2 双轨握手回退与单次超时 `CancelReq` 离线单测全绿：并发 Bulk 流量下高优 `GetNodeProperties` P99 `< 6 ms`、单次超时 0 次误断连并保持会话可用、老探针（`protocol_version <= 1`）平滑回落 v1 JSON 通信 | e2e | - |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-04 | Host-JVM `AgentPureSelfTest` 真实调用端侧 Wire v2 编码器与 `MuxTransport` 产出二进制骨架 + Delta + 分片/`CancelReq` 夹具，并经 Rust `inspector-protocol` 与 `inspector-source` / `inspector-app` 全量工作区单测反向全字段解码校验通过 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）运行 `cargo run -p inspector-app --example e2e -- --pkg com.example.inspectordemo` 全绿：实测验证 Wire v2 握手（`protocol_version=2`）、渐进树图交付、`DeltaSnapshot` 增量生效与 `SetPropertyAndSync` 单轮属性热改同步 | e2e | - |
| AC-05 | REQ-02, REQ-03, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp09-render-isolation.e2e.ts`、`tests/wp11-registry-and-self-healing.e2e.ts`），验证平铺 Arena 与渐进树图交付零回归 | e2e | - |
| AC-06 | REQ-01, REQ-06 | `./scripts/build-agent.sh` 重建三架构 `.so`（16KB 对齐、0 `@plt`）与 `aui_agent.dex` 且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：ADR-0008 替代 ADR-0003、`docs/architecture.md` 与 `docs/invariants.md` 同步更新、版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行 | e2e | - |
