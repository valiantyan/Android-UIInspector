- Task-ID: 0002-wp01-agent-host-safety-and-perf
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- **网络抓包宿主安全与内存风险**：`NetworkCaptureManager.isBinaryContentType` 未排除 `text/event-stream`/`application/x-ndjson`/`application/stream+json` 导致 SSE 响应被 `peekBody` 阻塞；`OkHttpHook.extractRequestBody` 对 `contentLength() < 0` 或无 `isOneShot()` 保障的流执行无界 `writeTo` 存在 OOM 与吞流风险，`ensureInterceptorAtTail` 缺少 `synchronized (client)`；`UrlConnectionHook.DelegatingStreamHandler` 漏覆写 `getDefaultPort()` 破坏 `URL.equals`，且漏传 `request_headers_stage`、`getHeaderFields()` 隐式建连上报、4xx/5xx/HEAD/204/304 易永久停留在 `Pending` 且完成后不释放 `TeeInputStream.buf`/`reqBodyBuf`；`NetworkCaptureManager` 按 UTF-16 字符长计费（CJK 3× 少计）、满 2MB `trimUtf8Continuation` 跳回退、`tryGunzipBounded` 遇截断 `EOFException` 丢弃已解压前缀且缺 `deflate` 解压；`pendingNetEvents` 存 `String` 无字节上限且二次序列化；`frameBaos` 超大历史响应后永久泄漏内存。
- **树采集与序列化性能瓶颈**：`FastJsonWriter.needsComma` 固定 128 层深树越界崩溃；`ExposedBaos` 继承 `ByteArrayOutputStream` 产生海量 `synchronized` 锁并存在 `snapBaos -> frameBaos` 整帧拷贝；`WindowCollector.writeViewNode` 因 `depth == 0` 传 `parentTransformed = true` 导致 O(1) 坐标快路径恒为死代码，`TextView` 截断分配完整 `toString()`，`buildFragmentAndDialogMaps` 扫描所有后台 Activity；`ComposeInspector` + `ComposeNodeNamer` 缺少 ClassLoader 级绑定、全树触发 `modifier.toString()` 风暴并拷贝 `MutableVector`；`NodeRegistry.idFor` 逐节点清理弱引用队列。
- **Native 并发竞态与 6 处资源泄漏**：`jvmti_loader.c` 缺少零 PLT 自旋锁保护初始化与堆扫描-清标全过程、`AddCapabilities` 失败未 `DisposeEnvironment`，Java 侧缺 `RESCANNING` 互斥且冷附着即 STW；`AgentEntry` 无单客户端抢占、先关 `out` 与 `pushThread` 竞态且 `finally` 未释放 `ScreenCapturer`/`FrameIo`/`PropertyMutator` 资源；`NodeRegistry.runOnMainThread` 超时任务可能并发写坏 `snapBaos`；`PageChangeObserver` 强引用 `DecorView`、漏检 `autoSyncEnabled` 且含 `OnDrawListener` 120Hz 风暴；`ScreenCapturer` 串行多窗 `PixelCopy`、失败重复重试主窗且超时泄漏 Bitmap；多个静态反射缓存无上限。
- **协议握手、单属性还原与日志可见性缺口**：`Pong` 缺少版本与探针哈希握手导致旧探针静默错配；协议与端侧缺少单属性原生还原 `ResetProperty` 且 `PropertyMutator` 存在先保存后校验、破坏 RTL margin、`text_size_sp` sp 往返漂移与 `null` 变 `"null"` 等缺陷；`logcat.rs` 漏放行 `AuiAgentNet:V` 与 CLI `configure_no_window`；`session.rs` 控制命令静默忽略 `AgentMessage::Error`。

## 目标定义

- 一次性消除端侧探针所有宿主伤害、并发竞态与原生/引用泄漏，激活树采集与序列化零协议快赢，并补齐向后兼容的 `Pong` 版本握手、`ResetProperty` 单属性原生还原及 `AuiAgentNet` 日志可见性，完成 Host-JVM/Rust 单测、变异反证与在线模拟器公开包 E2E 闭环验证。

## 已确认决策

- 按维护者预先批准范围（`remediation-and-optimization-plan.md` WP-01）在独立特性分支 `fix/wp01-agent-host-safety-and-perf` 交付，保持版本号 `v3.4.1` 不变（留待过夜汇总统一决定发版节奏）。
- 严格维护 16KB 页对齐与零 `@plt` 约束（`jvmti_loader.c` 仅用 `__atomic_*` 内建原语与硬件 `yield`/`pause`），同步补充 `docs/adr/0001-zero-plt-jvmti-loader-and-readonly-atomic-deploy.md` 说明 `Pong` 版本与哈希握手约定。
- `Pong` 扩展字段使用 `#[serde(default)]` 保持向后兼容，桌面端仅在检测到协议版本或 `probe_hash` 不一致时通过状态栏与工具栏角标告警；`ResetProperty { node_id, key }` 由 `inspector-adb/src/session.rs` 提供 `reset_property` 封装供后续 WP-02 接入桌面 Diff 抽屉。
- 实机/模拟器 E2E 仅使用公开应用 `com.google.samples.apps.nowinandroid.demo.debug`，任何代码、文档、日志与证据中严禁出现外部私有包名。
- 保留 `target/` 编译缓存供后续工作包复用；严禁修改 12 个 `AgentScaffold` 锁定脚本与手改 `05-e2e-report.md`。

## 范围边界与 Non-Goals

- 不修改桌面端 WP-02/WP-03 范围（如 Diff 抽屉调用 `reset_single_property`、cURL 渲染/导出、ADB 窗口重构等）。
- 不升级应用版本号（保持 `3.4.1`）。
- 不引入 AUI Wire v2 二进制协议或破坏既有 JSON/Zlib 帧兼容。

## 待决问题

无
