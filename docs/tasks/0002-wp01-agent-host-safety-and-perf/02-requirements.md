- Task-ID: 0002-wp01-agent-host-safety-and-perf
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 端侧网络抓包宿主零伤害：`NetworkCaptureManager.isBinaryContentType` 排除 `text/event-stream`/`application/x-ndjson`/`application/stream+json`；`OkHttpHook.extractRequestBody` 对 `contentLength() < 0` 或无 `isOneShot()` 保障/一次性流拒绝无界 `writeTo` 且 `ensureInterceptorAtTail` 加 `synchronized (client)`；`UrlConnectionHook` 覆写 `getDefaultPort()`、补 `request_headers_stage`、`getHeaderFields()` 隐式建连上报、4xx/5xx/HEAD/204/304 防永久 Pending 并清空 `TeeInputStream.buf`/`reqBodyBuf`；`NetworkCaptureManager` 按 `encoded.length` 精确计费、修满 2MB `trimUtf8Continuation` 与 `tryGunzipBounded` 保留前缀并增 `deflate` 解压；`pendingNetEvents` 改已编码 `byte[]` 并设 16 MiB 上限；`frameBaos` 超 2MB 缩容重置 | P0 |
| REQ-02 | 端侧树采集与序列化快赢：`FastJsonWriter` `needsComma` 动态扩容并新增直接按 `charAt` 截断写入；`ExposedBaos` 去除 `extends ByteArrayOutputStream` 消锁并支持前缀预留消除 `snapBaos -> frameBaos` 整帧拷贝；`WindowCollector.writeViewNode` 修复 `depth == 0` 令 `childTransformed = !selfIdentity` 激活 O(1) 坐标快路径并下传父裁剪框与统计接口、`TextView` 截断零 `toString()`、`buildFragmentAndDialogMaps` 仅扫可见 `roots` 对应 Activity；`ComposeInspector` + `ComposeNodeNamer` 抽 ClassLoader 级 `ComposeBindings`、删除全树 `modifier.toString()` 风暴、直读 `MutableVector.content[]`；`NodeRegistry.idFor` 快照前单次清理弱引用 | P0 |
| REQ-03 | Native 并发安全与 6 处资源泄漏清零：`jvmti_loader.c` 引入零 PLT `__atomic_exchange_n` 自旋锁保护 `init_jvmti`、`load_and_start` 与 `native_find_instances_of_class` 扫描-清标全过程，`AddCapabilities` 失败调用 `DisposeEnvironment`，Java 侧加 `AtomicBoolean RESCANNING` 并延迟首扫避开冷附着 STW；`AgentEntry` 维护 `AtomicReference<LocalSocket> activeClient` 单客户端抢占、退出 `pushThread` 再关 `out`、`finally` 必调 `ScreenCapturer.releasePools()`/`FrameIo.releaseThreadLocals()`（`deflater.end()` + `deflater.finished()` 校验）/`PropertyMutator.purgeDeadBaselines()`；`NodeRegistry.runOnMainThread` 加 `AtomicBoolean cancelled`；`PageChangeObserver` `hookedRoots` 改 `WeakHashMap` + `OnAttachStateChangeListener` 解绑 + 修 `startWatching()` 漏检 `autoSyncEnabled` + 去 `OnDrawListener`；`ScreenCapturer` 并行多窗 `PixelCopy`、去失败重复重试主窗、超时回调异步回收迟到 Bitmap；全部静态反射缓存加容量上限 | P0 |
| REQ-04 | 协议版本握手、单属性还原与日志可见性：`Pong` 新增向后兼容 `#[serde(default)] protocol_version: u32` 与 `probe_hash: Option<String>`，端侧回传版本与探针哈希、桌面失配时状态栏与角标显式告警并更新 ADR-0001；协议与端侧新增 `ResetProperty { node_id, key }` 走原生 `PropertyMutator.restoreSaved` 并修复先校验后 `saveOnce()`、RTL margin 恢复、`text_size_sp` raw px 基线、`null` String 字面量 `"null"`，`inspector-adb/src/session.rs` 提供 `reset_property` 且对控制命令显式检查 `AgentMessage::Error`；`logcat.rs` 增加 `AuiAgentNet:V` 并给 CLI 回退补 `configure_no_window` | P0 |
| REQ-05 | 端侧三架构产物构建验证（16KB 页对齐与零 `@plt`）、Host-JVM 与 Rust 单测及 Shift-Left 变异反证，以及在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 实机探针 E2E（含 `fastPathHits` 实测/坐标精度、连续重连内存/FD 稳定与 `AuiAgentNet` 日志可见性） | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | Host-JVM 自测验证 SSE (`<5ms` 透出)、50MB 未知长度上传安全拒绝（分配 `<=3MB`）、`URL("https://a.com:443/x").equals(URL("https://a.com/x")) == true`、`UrlConnectionHook` `request_headers_stage`/隐式建连/204/4xx 防 Pending 与缓冲区释放、CJK 精确计费、满 2MB UTF-8 截断、截断 gzip 保留前缀 + deflate 解压、`pendingNetEvents` 16 MiB 上限与 `frameBaos` 缩容全通过 | e2e | - |
| AC-02 | REQ-02 | Host-JVM 自测验证 150 层嵌套 `FastJsonWriter` 不越界、无锁 `ExposedBaos` 前缀预留零拷贝、`TextView` `charAt` 截断、`WindowCollector` 坐标快路径与裁剪逻辑、`ComposeBindings` 直读 `MutableVector.content[]` 及删除全树 `modifier.toString()` 全部通过 | e2e | - |
| AC-03 | REQ-03 | `./scripts/build-agent.sh` 三架构 `.so` + `aui_agent.dex` 编译通过且 ELF 校验满足 `PT_LOAD p_align == 0x4000`、导出 `Agent_OnAttach`、业务函数零 `@plt`；Host-JVM 自测验证 `FrameIo.releaseThreadLocals()`/`deflater.finished()`、`NodeRegistry` 取消守卫/弱引用清理与反射缓存容量上限全部通过 | e2e | - |
| AC-04 | REQ-04 | Host-JVM 自测与 Rust 工作区单测验证 `Pong` 版本/哈希向后兼容反序列化与失配检测、`ResetProperty` 往返编解码与 `PropertyMutator` 单属性还原（保留原基线/`Drawable`、`text_size_sp` raw px 基线、RTL margin、`null` 字符串、先校验后保存）、`session.rs` 控制命令错误检查与 `logcat.rs` `AuiAgentNet:V` 过滤全通过 | e2e | - |
| AC-05 | REQ-05 | 在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 跑通探针 E2E（验证 `Pong` 版本/哈希握手、`ResetProperty` 单属性还原、`fastPathHits` 实测统计与坐标精度、连续重连后内存与 FD 稳定及 `AuiAgentNet` logcat 可见性），全日志零外部私有包名且 `./scripts/check.sh` 全绿 | e2e | - |
