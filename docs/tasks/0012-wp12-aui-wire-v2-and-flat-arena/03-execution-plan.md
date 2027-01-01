- Task-ID: 0012-wp12-aui-wire-v2-and-flat-arena

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01, REQ-02 | 拆分 `inspector-protocol` 为 `frame.rs`（v1 帧 + Wire v2 12B 多路复用分片头与有界 `FragmentReassembler`）、`snapshot.rs` + `snapshot_builder.rs`（72B `UiNodeFlat` 编译期锁定、`Snapshot`/`FlatSnapshot` Arena、`WindowMeta`、`NodeRef`、`NodeSourceInfo`、`SnapshotBuilder`、前序 `subtree_end` O(1) `is_descendant_of` 与 `hit_test` 剪枝、移除 `SnapshotIndex::build`）、`wire_v2.rs` + `wire_v2_delta.rs`（零依赖二进制全量/Delta 编解码与 64-bit 指纹计算）、`lib.rs`（`PROTOCOL_VERSION = 2`、`SetPropertyAndSync`、`AgentRequest`/`AgentMessage` 兼容反序列化） | `crates/inspector-protocol/src/{lib,frame,snapshot,snapshot_builder,wire_v2,wire_v2_delta}.rs` |
| TASK-02 | REQ-02 | 迁移 `inspector-source`、`inspector-adb/src/fallback.rs` 与 `inspector-app` 全部视图/状态/示例模块适配平铺 Arena `Snapshot` 与 `NodeRef`，彻底消除 `SnapshotIndex::build` 与递归树释放 | `crates/inspector-source/src/{resolve,lib}.rs`, `crates/inspector-adb/src/fallback.rs`, `crates/inspector-app/src/{state,views}/**/*.rs`, `crates/inspector-app/examples/{e2e,verify_render_isolation}.rs` |
| TASK-03 | REQ-01, REQ-02, REQ-03 | 端侧新增 `WireV2Codec.java`、`BinarySnapshotWriter.java`（纯 Java 零依赖二进制骨架、64-bit 指纹与 `DeltaSnapshot`）、`FlatTreeCollector.java`（Android View/Compose 直采平铺树）、`MuxTransport.java`（32 KB Bulk 分片让锁、Interactive 高优、Latest-Wins 合并与 `CancelReq`）与 `WireV2Session.java`（拆 `Reader`/`Interactive`/`Bulk(Latest-Wins)`/`MuxWriter`、入队前压缩、树图拆帧渐进交付、`SetPropertyAndSync`）；精简改造 `AgentEntry.java` 与 `FrameIo.java` 保留 v1/v2 双轨协商且确保全仓 Java `< 1,000` 行 | `agent-android/src/dev/aui/agent/{WireV2Codec,BinarySnapshotWriter,FlatTreeCollector,MuxTransport,WireV2Session,AgentEntry,FrameIo,WindowCollector,ComposeInspector}.java` |
| TASK-04 | REQ-01, REQ-03 | 桌面端拆出 `crates/inspector-adb/src/transport_v1.rs`（v1 兼容）与 `crates/inspector-adb/src/transport_v2.rs`（去全局 `Mutex<RpcChannel>`，独立 reader/writer 线程与 `inflight: HashMap<u32, Sender>`、单次超时仅移除 `inflight[req_id]` 发 12 B `CancelReq` 不 `shutdown`、渐进树图流接收、透明 Delta 状态跟踪）；更新 `session.rs` 保留 v1 回退并接入 `SetPropertyAndSync`；更新 `inspector-app` 接入渐进树图刷新与 `select_node` 单槽 Latest-Wins + `CancelReq` | `crates/inspector-adb/src/{lib,session,transport_v1,transport_v2}.rs`, `crates/inspector-app/src/state/{stores,snapshot,session,properties,source}.rs` |
| TASK-05 | REQ-04 | 编写独立 Release `CountingAlloc` 微基准与 500 轮随机树增删改移 Fuzz 集成测试（`crates/inspector-protocol/tests/wire_v2_bench.rs`）、13.6 MB/s 限速回环混合压测与 v1 兼容测试、`AgentPureSelfTest` 跨端 Wire v2 二进制夹具输出与 Rust 反向校验，并在 `scripts/check-project.sh` 透传夹具路径；执行 >= 4 项 Shift-Left 变异反证 | `crates/inspector-protocol/tests/wire_v2_bench.rs`, `crates/inspector-adb/src/transport_v2.rs`, `agent-android/test/AgentPureSelfTest.java`, `scripts/check-project.sh` |
| TASK-06 | REQ-05, REQ-06 | 替换 ADR-0003 为 `docs/adr/0008-aui-wire-v2-multiplexed-binary-and-flat-arena.md`，同步更新 `docs/architecture.md` 与 `docs/invariants.md`；重建探针产物，在 `PFGM00` 实测 `examples/e2e.rs` 与 4 套核心桌面 E2E；冻结 `04-acceptance.md`、编写 `e2e-plan.json`、运行 `./scripts/e2e.sh` 生成 `05-e2e-report.md` 并通过 `CI=true ./scripts/check.sh` | `docs/adr/0008-aui-wire-v2-multiplexed-binary-and-flat-arena.md`, `docs/architecture.md`, `docs/invariants.md`, `docs/tasks/0012-wp12-aui-wire-v2-and-flat-arena/{04-acceptance.md,e2e-plan.json}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（沿用现有 Skeleton Snapshot / Delta / Node Properties 核心词汇，协议版本细节沉淀于 ADR-0008 与 `docs/architecture.md`）。
- 是否需要新增或替换 `docs/adr/`：是（新建 `docs/adr/0008-aui-wire-v2-multiplexed-binary-and-flat-arena.md` 并在 `Considered Options` 记录旧 JSON v1 协议及向后兼容保留，同时删除旧 `docs/adr/0003-skeleton-snapshot-and-handrolled-fast-json-wire.md`）。
- 是否触及 `docs/invariants.md`：是（补充 Wire v2 12B 多路复用、`CancelReq` 不误杀连接、单槽 Latest-Wins 属性拉取与 72B 平铺 Arena 约束）。

## 风险与回滚方案

- **风险 1（旧进程驻留 v1 探针失配）**：通过初始 v1 `Ping` 附带 `wire_v2: true` 及 `Pong.protocol_version` 双轨协商，老探针（`<= 1`）完整保留 v1 通道与反序列化路径；端侧也兼容无 `wire_v2` 标记的旧客户端。
- **风险 2（DeltaSnapshot 树拓扑偏移错位）**：采用 `snapshot_gen`/`base_gen` 严格校验 + 64-bit 内容/子树双指纹 + 500 轮随机增删改移 Fuzz 100% 等价锁定；若生成号失配自动安全回退全量二进制快照。
- **风险 3（文件行数越过 1,000 行阈值）**：`WindowCollector.java` 仅调整少量方法为包内可见保持 `<= 991` 行；Wire v2 编解码、二进制快照写入、多路复用传输与桌面传输层均独立分文件。
- **回滚方案**：本工作包位于独立特性分支 `perf/wp12-aui-wire-v2-and-flat-arena`，如遇不可恢复阻塞可整分支回退至 `12ef465` 基线，无任何外部依赖或版本变更遗留。
