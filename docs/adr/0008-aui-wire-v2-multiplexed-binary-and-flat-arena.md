# AUI Wire v2 多路复用二进制线协议与 72B UiNodeFlat Arena

Wire v1（骨架快照 + 手写 `FastJsonWriter` + 可选 Zlib 压缩 + 串行 `Mutex<RpcChannel>`）在真实高频交互中暴露三大底层瓶颈：
1. **队头阻塞与超时误断连**：桌面端单锁串行 RPC 与端侧 `writeLock` 内同步 Zlib 压缩，使得截屏或大 `NetworkHistory` 帧阻塞 `GetNodeProperties` 数十至数百毫秒，且单次超时直接 `shutdown(Shutdown::Both)` 杀掉整条会话。
2. **递归树分配与释放抖动**：1,500 节点骨架经 JSON 解析为递归 `UiNode` 并二次构建 `SnapshotIndex::build` 触发数千次堆分配，替换快照时在 GPUI 主线程触发数千次递归 `free()`。
3. **重复全量传输与图树耦合**：每次刷新均等待 `PixelCopy` + 编码完成后才把整棵视图树打包回传，且未对不变子树做增量编码。

因此我们升级至 **AUI Wire v2（`PROTOCOL_VERSION = 2`）**，通过零外部依赖的 12 字节多路复用二进制分片协议、基于 64-bit 指纹的增量 `DeltaSnapshot`、树图拆帧渐进交付与编译期锁定 72 字节的平铺 `UiNodeFlat` Arena 根治上述瓶颈，并在握手阶段保留 Wire v1 向后兼容回退。

## 核心决策
- **12 字节多路复用分片头与双轨握手**：固定帧头 `[magic: u8 = 0xA2][flags: u8][msg_type: u16][req_id: u32][len: u32]`（强校验 `len <= 64 MiB` 与有界 `FragmentReassembler`）。初始握手仍沿用 v1 5B 帧发送 `{"cmd":"Ping","wire_v2":true}`；新探针回复 `Pong { protocol_version: 2 }` 后在注册推送监听器前原子切换为 Wire v2，进程内驻留的旧 v1 探针（`protocol_version <= 1`）平滑回落 `LegacyV1Client` 保持通信不中断。
- **零依赖二进制骨架、`DeltaSnapshot` 与 `SetPropertyAndSync`**：端侧 `FlatTreeCollector` + `BinarySnapshotWriter` 直接写出 String Intern Table 与前序扁平节点（无压缩直传）；基于 64-bit FNV-1a 内容/子树指纹的三操作码（`COPY_SUBTREE` / `REUSE_NODE` / `FULL_NODE`）增量编码满足 `apply_delta(base) == full_snapshot`；复合 `SetPropertyAndSync` 合并热改、等帧、刷新树与选中节点属性为单次交互往返。
- **72 字节 `UiNodeFlat` 连续 Arena**：`#[repr(C)]` `UiNodeFlat` 以编译期断言 `assert!(size_of::<UiNodeFlat>() == 72)` 锁定，配合单块 UTF-8 String Slab、前序 `subtree_end: u32`（O(1) `is_descendant_of` 与 `hit_test` 整子树剪枝）及解码期直填 `id_to_idx`，彻底移除 `SnapshotIndex::build`，1,500 节点解码堆分配 `<= 10` 次、Drop `< 5 µs`。
- **全双工多路复用、32 KiB 抢占与非破坏性 `CancelReq`**：端侧拆分 `Reader` / `Interactive` / `Bulk`（`GetSnapshot` 与截屏 Latest-Wins 合并）/ `MuxWriter`（压缩全部移出写锁，每写 32 KiB Bulk 分片让锁检查高优队列），并对 `GetSnapshot` / `SetPropertyAndSync` 实施树图拆帧渐进交付（先发树骨架，再异步发 `MSG_SCREENSHOT_BIN`）；桌面端以独立 reader/writer + `inflight: HashMap<u32, Sender>` 全双工复用，单次请求超时与 `select_node` 单槽 Latest-Wins 抢占仅移除 `inflight[req_id]` 并发送 12 字节 `CancelReq(req_id)`，绝不关闭活跃 Socket。

## 备选方案（Considered Options）
- **保留 Wire v1 骨架快照 + `FastJsonWriter` + `FRAME_JSON_ZLIB`（原 ADR-0003，降级保留用于老探针兼容）**：仍适合向后兼容目标进程中已驻留的 v1 探针（免强制重启目标 App），但存在 JSON 解析/递归树千次堆分配、无 `req_id` 多路复用、写锁内压缩与超时误断连，不能作为默认主链路。
- **基于 `OutputStreamWriter` 的 `android.util.JsonWriter`（已弃用）**：大型视图树在主线程引发 `CharsetEncoderICU` JNI 风暴。
- **Protobuf / FlatBuffers / MessagePack（已否决）**：需 schema 代码生成并向零依赖 Android 探针 DEX 与 Rust 工作区引入第三方运行时依赖，违背零依赖探针与零新增 crate 约束。

## 影响与约束（Consequences）
- Java `BinarySnapshotWriter` / `WireV2Codec` / `MuxTransport` 与 Rust `inspector-protocol`（`frame.rs` / `snapshot.rs` / `wire_v2.rs` / `wire_v2_delta.rs`）必须保持字节级协议与 64-bit FNV-1a 指纹算法严格一致，由 `AgentPureSelfTest` 产出的跨端二进制夹具、500 轮随机树增删改移 Fuzz、`CountingAlloc` 微基准及 13.6 MB/s 限速混合压测共同锁定。
- 旧 v1 探针路径（`AgentEntry.dispatchRequest` + `FastJsonWriter` + `LegacyV1Client`）与 v2 路径共存，握手前禁止提前注册推送监听器以免事件抢跑 `Pong`。
