# Android UI Inspector 不可违背不变量

修改 ADB 会话、JVMTI 探针、属性热重载、源码跳转或桌面 UI 时，必须严格遵守以下不变量。

## 1. 主线程零阻塞 I/O
- 所有 `adb` 子进程与 ADB Smart Socket 调用（设备扫描、进程枚举、无线连接、重启 ADB 服务、`sync:SEND`、`shell`、降级 `screencap`/`uiautomator`）、探针 Socket RPC、外部终端拉起与 logcat 监听，必须在 `cx.background_executor()` 或独立后台线程执行，严禁阻塞 GPUI 主线程渲染。
- 快照刷新并发保护：当已有刷新请求在飞时，新的页面变更事件必须合并记录到 `pending_refresh_reason` 并在当前请求结束后触发最新一次同步，避免丢事件或并发重入；Wire v2 下单次 RPC 超时或 `select_node` 选中切换仅移除对应 `inflight[req_id]` 并发送 12 字节 `CancelReq(req_id)`，**严禁调用 `shutdown(Shutdown::Both)` 误杀整条活跃会话**，且端侧写锁内严禁执行 Zlib 压缩，Bulk 大帧须每 32 KiB 让锁检查高优交互队列。

## 2. 零侵入与 JVMTI 探针部署安全
- **禁止就地覆盖已映射 `.so`**：推送到设备的文件名必须包含内容哈希（`short_hash`），并在目标 App `code_cache` 内执行「不存在才 `cp -> chmod -> mv`」原子部署（`.so` 设 `chmod 555`、`.dex` 设 `chmod 444`，满足 Android 14+ Safer DCL），防止目标进程发生 `SIGBUS`（详见 [`docs/adr/0001-zero-plt-jvmti-loader-and-readonly-atomic-deploy.md`](./adr/0001-zero-plt-jvmti-loader-and-readonly-atomic-deploy.md)）。
- **复用已有探针连接与版本握手**：挂载前优先尝试连接 `localabstract:aui_<pid>` 并经 `Ping`/`Pong` 校验探针协议版本与产物哈希（版本漂移时在顶栏告警提示重启目标进程）；已挂载进程直接复用连接，绝不重复触发 `am attach-agent`。排查线上问题时，禁止在桌面端会话活跃期间另起第二条 Socket 连接探测 `localabstract:aui_<pid>`（`AgentEntry.handleClient` 握手后会主动抢占旧客户端并覆盖 `OBSERVER` 与 `NetworkCaptureManager` 的单实例 `activeListener`，导致原桌面端失去实时推送），应优先使用 `adb logcat` 与源码只读查证。
- **兼容现代 Android 页大小与符号解析**：Native 加载器必须保持 `-fPIC -fno-builtin -fno-stack-protector` 及 16KB 最大页对齐（`-Wl,-z,max-page-size=16384`），支持 `arm64-v8a`、`armeabi-v7a`、`x86_64`。
- **仅暴露可调试目标**：启动页默认过滤 Release 包、系统应用与 HAL 噪声进程，只对具备 JDWP 调试能力的进程执行探针挂载。

## 3. 属性热修改仅内存生效且可完全还原
- 所有热改操作（XML View / 自定义 View / Compose `GraphicsLayer`）只修改目标进程内存对象，严禁改写本地源码或设备持久化文件。
- 首次修改某节点某属性前，端侧 `PropertyMutator` 必须保存原始基线值，保证单节点还原与一键全部还原精确恢复；纯渲染型属性（`alpha`/`bg_color`/`text_color`/`rotation`/`scale`/`translation`）仅调用 `invalidate()` 不无条件触发 `requestLayout()`；端侧 `awaitNextFrame` 须确保在 `ViewRootImpl` Traversal 提交新帧后再执行 `PixelCopy`。
- 桌面 `<1ms` 乐观预览叠加层（`OptimisticCanvasOverlay`）必须保留严格递增的 `edit_seq`：RPC 失败时仅按失败 `edit_seq` 精确回滚对应字段不得覆盖更新点击，停手 80–120 ms 后必须以真机脏矩形像素与真实树坐标覆盖清除预测层，且始终提供配置/画布开关一键退回同步校准模式。
- 只读边界不可破坏：控件 ID（`res_id`）及不可变 Compose 私有状态必须明确标记 `editable = false` 并提供只读说明。

## 4. 纯 ADB 只读降级安全
- 当目标进程为 Release 包、ROM 限制 `run-as`/`attach-agent` 或探针握手失败时，会话必须安全降级为 `ConnectionMode::ReadOnlyFallback`（API 26+ 优先复用单一 `aui_agent.dex` 以 `uid=2000 (shell)` 独立运行 `app_process` Helper 提供 `< 100 ms` `UiAutomation` 多窗口树 + `VirtualDisplay`/`SurfaceControl` JPEG 85 与防抖只读刷新，详见 [`docs/adr/0009-shell-uid-app-process-readonly-fallback.md`](./adr/0009-shell-uid-app-process-readonly-fallback.md)），并在 UI 状态栏、工具栏可点击降级原因入口与日志面板明确提示降级原因，拔线或设备离线时主动标记断连，禁止静默失败或崩溃。
- **双层无感回退与零僵尸进程**：`shell` Helper 严禁侵入目标 App 进程或依赖 Root，严禁删除 `fallback.rs` 既有 `uiautomator dump` + `screencap -p` 兜底路径；当 `VirtualDisplay`/`SurfaceControl` 遭遇 OEM `SecurityException`、不支持方法、超时或全黑帧时，必须保留高速 `UiAutomation` 树并无感回退至 `screencap | gzip -1` / `screencap -p`；当 Helper 无法启动或异常崩溃时，必须无感回退至传统 `uiautomator dump` + `screencap -p`；会话关闭或超时后 Helper 必须释放 `UiAutomation`、`VirtualDisplay`/`ImageReader` 与套接字并立即退出，严禁残留僵尸 `app_process` 或 FD 泄漏。

## 5. 源码跳转、持久化索引与配置向后兼容
- 源码索引与增量更新（含 FSEvents 与目录重扫）必须跳过 `build/`、`.git/`、`src/test/`、`src/androidTest/` 等构建/忽略目录，防止误跳转到生成的中间文件。
- 持久化二进制索引缓存（`idx-<hash>-v1.bin`）必须通过原子临时文件 + `rename` 落盘，且 `mmap` 加载时必须严格校验魔数、版本、头尾 CRC32 与全量段边界；任何损坏、截断或版本漂移须安全丢弃并无感重建，绝不 panic 或 UB。
- 源码索引内存池严格有界（`LruCache(4)` + `in_flight` 并发去重），切目录、淘汰或 Drop 时须同步停止并释放 macOS FSEvents 监听流（`Stop -> Invalidate -> serial queue barrier -> Release`），严禁泄漏线程或文件描述符；所有冷扫、磁盘缓存读写、新鲜度校验与 FSEvents 增量更新必须在后台线程执行，严禁阻塞 GPUI 主线程。
- `SourceConfig` 的 JSON 序列化字段必须带 `#[serde(default)]`，保证未来新增字段不破坏用户既有 `config.json`。

## 6. 渲染流畅度与内存安全（宿主 + 端侧）
- **桌面渲染热路径零冗余计算**：`render()` 与滚轮/悬停等高频路径禁止对全量数据做无条件深拷贝（大对象优先 `Arc` 共享），禁止对折叠或不可见项执行 JSON 解析、格式化或 cURL 拼接；条目数可能超过 50 的滚动列表必须使用虚拟化组件（`gpui::list` / `uniform_list`）并避免嵌套滚动硬阻断（如在可滚动子区外层滥用 `.occlude()`）。
- **跨视图按需通知**：观察 `InspectorApp` 的独立窗口或子视图必须按版本号或相关字段过滤变更，禁止由无关高频事件（如高频 logcat 或主画布悬停事件）连带触发整窗重绘（详见 [`docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md`](./adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md)）。
- **有界缓存、硬预算熔断与零内存泄漏**：所有内存队列、解析缓存、Wire v2 分片重组缓冲（上限 64 MiB / 64 并发流）、延迟大网络体分片重组缓冲（上限 2 MiB / 32 并发流）与按 ID 索引的 UI 状态/滚动句柄（如 `network_records`、`adb_logs`、`resp_cache`、`resp_scroll_handles`）必须具备明确容量上限，或在收起、清空、淘汰、取消、断开连接时对称清理；`UiNodeFlat` 须维持 72 字节平铺连续 Arena 以避免主线程递归树释放抖动；端侧探针须由 `ProbeCircuitBreaker` 强制执行 **8 ms 软预算早停 / 150 ms 硬超时熔断**（连续 2 次超时或捕获 OOM 自动停用 Compose 反射/自动同步/抓包并释放全部缓冲池），最后一个桌面客户端断开后须自动暂停 `NetworkCaptureManager` 进入 0-alloc 透传态；端侧 `PixelCopy(srcRect)` 脏矩形须以无损 PNG 回传并在桌面精确合成以维持吸色 `ΔRGB = 0`，严禁长期持有已销毁 `Activity` / `View` 强引用或泄漏线程/FD。
