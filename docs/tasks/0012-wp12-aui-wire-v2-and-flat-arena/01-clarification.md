- Task-ID: 0012-wp12-aui-wire-v2-and-flat-arena
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 当前跨端通信采用 Wire v1 单锁串行 JSON + Zlib（`Mutex<RpcChannel>` + 端侧 `writeLock` 内 Zlib 压缩），大快照/网络抓包会引发 35–600 ms 的队头阻塞（HOL），且单次 RPC 超时调用 `shutdown(Shutdown::Both)` 误杀整条活跃探针会话。
- 桌面端将 1,500 节点骨架反序列化为递归 `UiNode`（272 B/节点）并二次构建 `SnapshotIndex`，产生 ~8,000 次堆分配，且释放旧树时在 GPUI 主线程触发数千次递归 `free()`。
- `GetSnapshot` 将视图树与截屏强绑定交付，且热改属性需串行执行 `SetProperty` + `GetSnapshot` 两轮 RPC；`select_node` 快速连按会堆积串行属性请求。

## 目标定义

- 引入零依赖二进制多路复用协议 **AUI Wire v2**（12 字节分片头、`req_id` 全双工、32 KB Bulk 分片让道、12 字节 `CancelReq`、树图拆帧渐进交付、基于 64-bit 节点指纹表的增量 `DeltaSnapshot` 与复合 `SetPropertyAndSync`）及编译期锁定 72 字节的 `UiNodeFlat` 连续平铺 Arena，同时保留 v1 JSON 双轨握手向后兼容，达成 1,500 节点解码 `<= 10` 次堆分配 / `< 0.2 ms`、旧树 Drop `< 5 µs`、13.6 MB/s 混合压测 `GetNodeProperties` P99 `< 6 ms` 且 0 次超时误断连。

## 已确认决策

- **双轨握手兼容**：保留初始 5 字节 v1 `Ping`（附带 `wire_v2: true` 能力声明）与 `Pong { protocol_version: 2, probe_hash }` 协商；当端侧返回 `protocol_version >= 2` 时双端在注册推送监听器前原子切换至 Wire v2，旧进程内驻留的 v1 探针（`protocol_version <= 1`）平滑回落 v1 JSON 线协议不中断。
- **72B 平铺 Arena 与移除 `SnapshotIndex::build`**：`UiNodeFlat` 编译期断言 `size_of::<UiNodeFlat>() == 72`，配合单块 UTF-8 String Slab、前序 `subtree_end: u32`（O(1) `is_descendant_of` 与 `hit_test` 整子树剪枝）和解码期直接填充的 `id_to_idx`，全仓迁移至平铺 `Snapshot` 并彻底移除 `SnapshotIndex::build`。
- **增量 `DeltaSnapshot` 与复合 `SetPropertyAndSync`**：采用基于 64-bit 节点内容指纹与子树指纹的三操作码增量编码（`OP_COPY_SUBTREE` / `OP_REUSE_NODE` / `OP_FULL_NODE`），确保任意增删改移满足 `apply_delta(base) == full_snapshot`；`SetPropertyAndSync` 将属性修改与树图同步合并为单轮 RPC。
- **全双工 32 KB 分片抢占与超时取消**：端侧拆分为 `Reader` / `Interactive` / `Bulk(Latest-Wins)` / `MuxWriter`（压缩前移至入队前，每写 32 KB Bulk 分片检查高优队列与取消集合）；桌面端拆掉全局 `Mutex<RpcChannel>` 改用 `inflight: HashMap<u32, Sender>`，单次超时或 `select_node` 被取代仅移除 `inflight[req_id]` 并发送 12 B `CancelReq(req_id)`，绝不误杀整连。
- **ADR 替换**：新建 `docs/adr/0008-aui-wire-v2-multiplexed-binary-and-flat-arena.md`（在 `Considered Options` 中记录旧 JSON v1 方案及向后兼容保留）并删除 `docs/adr/0003-skeleton-snapshot-and-handrolled-fast-json-wire.md`，同步更新 `docs/architecture.md` 与 `docs/invariants.md`。
- **约束红线**：零新增外部第三方 crate（`Cargo.lock` 零新增外部包）、版本号保持 `3.4.1`、全仓生产文件 `< 1,000` 行（仅保留既有 `UrlConnectionHook.java` 基线）、不触碰 12 个锁定 `AgentScaffold` 脚本、零外部私有包名。

## 范围边界与 Non-Goals

- 不包含 WP-13 范围的端侧 `okio.Source` Proxy 流式 Tee、载荷分离网络二进制帧、`PixelCopy(srcRect)` 脏矩形截屏、8ms 端侧熔断器或桌面 `< 1 ms` 乐观渲染叠加层。
- 不引入 Protobuf / FlatBuffers / MessagePack 等外部序列化依赖或代码生成器。
- 不修改版本号与发版脚本（保持 `3.4.1`）。

## 待决问题

- 无
