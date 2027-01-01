# Changelog

本项目重要变更均记录于此文件；每个正式发布的 `v*` 标签须在下方拥有对应的 `## vX.Y.Z` 章节。

## v4.0.0

### 全栈代际性能优化、原生 GPUI 重构、交互体验打磨与确定性工程门禁（#83～#103）

- **跨端协议与端侧零伤害架构跃迁（AUI Wire v2 · ADR-0008）**：
  - 全新 **AUI Wire v2 零依赖二进制多路复用协议**与桌面 `72B UiNodeFlat` 连续 Arena：1,500 节点快照线体积缩减 **15.2×**（`569 KB → 37.4 KB`），解码仅 `5` 次堆分配、`0.062 ms`，支持 64-bit 指纹 `DeltaSnapshot`、树图拆帧渐进交付、32KiB 分片优先级抢占与单请求 `CancelReq`（USB 2.0 满载流下交互 RPC `P99 = 2.63 ms`、`Ping P99 = 0.20 ms`，零超时误断连）。
  - **无损脏矩形截屏与 `<1ms` 乐观叠加预览**：基于帧哈希跳过 `FrameUnchanged` 与 API 26 `PixelCopy(srcRect)` 局部采集（单属性变更像素传输缩减 **218×**，吸色 `ΔRGB = 0`），配合桌面 `<1ms`（`1.88 µs/click`）乐观叠加层与 `edit_seq` 精确校准回滚。
  - **端侧 32KB 流式网络抓包 Tee 与 8ms 自动熔断器**：彻底消除大包 UTF-8 字符串膨胀与 `GetNetworkHistory` 64 MiB 缓冲常驻，2 MiB 响应端侧分配压至 `2.15–2.36 MiB`（断连透传 `0 B`），同进程 10s 高刷滑动 `gfxinfo` `ui_Δp95 = -0.008 ms`；修复 `OkHttpHook` SSE 阻塞、`UrlConnectionHook.getDefaultPort()` 遗漏与 6 处原生/引用泄漏（50× 重连 `fd +0`）。
- **桌面原生 GPUI 瘦身、120Hz 真渲染隔离与大载荷引擎**：
  - **剥离 `gpui-component` 原生 GPUI 化**：自研支持 macOS 中文拼音 IME 组合态、UTF-16 Emoji、选区与 128 步 Undo/Redo 的原生 `TextInput`、`h_resizable` 分栏与叠加滚动条，`Cargo.lock` 净减 **69 个包**，Release 二进制缩小 **44.6%**（`30.5 MB → 16.9 MB`），稳态物理内存下降 **57%～60%**（启动页 `41 MB` / 工作区 `55 MB`），冷启动提速 **64%**（`449–482 ms`，支持 Xcode 预编译 `shaders.metallib`）。
  - **`.cached()` 物理渲染防火墙与零拷贝图像管线**：拆分领域 Store 与 5 大定尺寸 `.cached()` 防火墙面板，悬停/取色/日志刷新期间非活跃面板 `Prepaint/Paint` 精确为 `0.00 ms`；NV12 `CVPixelBuffer` + `zune-jpeg BGRA` 将截屏常驻内存压降 **80.6%**（`2.46 MB`）；独立网络/ADB 子窗 `orderOut:` 隐藏复用复开耗时 `< 3.5 ms`。
  - **24B `JsonTape` 零拷贝引擎与 64KB 流式导出**：淘汰网络窗口 `serde_json::Value` DOM，2 MiB 嵌套 JSON 仅 `1` 次分配、`0.85 ms` 首解析、内存省 `6.1×`（纯文本省 `35.6×`）；2 MiB cURL 视口虚拟化展开 `0.396 ms`（提速 41×）；64 MiB 满载流式导出额外堆峰值压至 TXT/JSON `64.1 KiB`、XLSX `0.88 MiB`。
- **ADB 常驻发现、Release 高速只读降级与 20 万文件企业大仓秒开**：
  - 常驻 `DeviceRegistry`（Smart Socket 热发现 `1.58 µs`、`check_adb_health 0.475 ms`）、预推复用单 Shell 冷部署（`185.9 ms`）与 `SessionSupervisor` 闪断 `262.9 ms` 自动自愈（强杀目标 App 后网络窗口完整保留历史抓包不白屏）。
  - **`shell` UID 常驻 `app_process` Helper 只读降级（ADR-0009）**：免 Root 免 Debuggable 将 Release 不可调试包采集从 `1.2–1.8s` 提速至热帧 **`p50 = 13.3 ms / p95 = 46.6 ms`**（提速 40×–100×），受限 ROM 拒权时无感回退 `screencap | gzip -1`。
  - **20 万文件持久化增量源码索引**：紧凑二进制缓存 + `mmap` 零反序列化热加载 `0.249 ms`、XML ID 查询 `0.0005 ms`、macOS FSEvents 单文件增量 `0.049 ms`（常驻 `9.61 MiB`），补齐 Compose 祖先回溯与 `.kt` `testTag` 定位。
- **全界面视觉/交互打磨、网络吸顶固定分栏与国产 ROM ADB 修复**：
  - Dark / Light 双主题最差壁纸对比度全量达标 WCAG 2.1 AA（`4.70:1 ~ 17.08:1`），三窗统一 Chrome、补齐 `⌘F`/`⌘G`/`Esc`/`Enter`/`⌘W` 键盘闭环，逐页实机截图修复 11 项排版裁切与对齐瑕疵；属性面板支持 Click-to-Edit、失焦自动提交、`dp/px/sp/#FFF` 解析与 Diff 单项原生还原（`ResetProperty`）。
  - **网络窗口上下吸顶固定分栏（Sticky Split Dock）**：固定单条请求独立吸顶停靠（支持 30%–85% 无级拖拽与一键「放大 ⤢ / 还原 ⤡」），自动展开响应并取消 `380px` 上限，下方请求流保持实时更新且固定项免受环形缓冲淘汰；普通卡片响应框随窗口高度自适应扩展（`380px ~ 560px`）。
  - **ADB 命令中心响应式布局与 54 条命令修复**：移除参数表单 `80px` 裁切上限改为按视口自适应，关闭 `adb install` 默认 `-g` 解决 OPPO ColorOS 等国产 ROM `SecurityException` 安装失败并增加设备端确认提示，修齐 `dumpsys`、`am_start`、`settings`、`reconnect`、`shell_custom`、`logcat -c` 与 `zsh` 元字符转义。
- **工程治理与确定性质量门禁**：
  - 接入 `AgentScaffold` 四阶段任务文档流与 SHA-256 E2E 防伪门禁；扩充内置双变体 `sample-app`，沉淀 37+ 条零私有依赖桌面真机自动化 E2E、180+ Rust 单测、559 Java Host-JVM 断言与 5 套 C Sanitizer 测试。

## v3.4.1

### 明确区分应用层/网络层请求头阶段、修复派生 `OkHttpClient` 拦截器顺序与跨 ClassLoader 去重，并补齐 Shift Left 门禁（#79）
- **区分 `Wire` 与 `Application` 请求头阶段**：
  - 端侧 `OkHttpHook` 与 `NetworkCaptureManager` 新增 `request_headers_stage` 字段：仅当请求真实经过 `BridgeInterceptor` / `networkInterceptors`（`Completed` 的 `networkResponse().request()` 或建连后 `Failed` 的 `slot.wireRequest`）时标记为 `Wire`；对 `Pending`、建连/TLS 阶段失败（如 `SSLHandshakeException` 未触达 `networkInterceptors`）及纯缓存命中明确标记为 `Application`，并在增量合并 `merge_delta_record` 中准确保留或升级阶段。
  - 桌面端网络请求卡片在展开 `Application` 阶段 cURL 时显式展示黄色提示条与「应用层头」数量标注，不再将未发出的内部占位头（如 `traceId` / `rawTraceId` / `businessTag`）误呈现为最终线缆发包头；同时修复展开卡片在 `Pending -> Completed` 转换时的同帧 `dirty_ids` 重测高度遗漏。
- **修复 `OkHttpClient.newBuilder()` 派生客户端拦截器尾置与跨 `DexClassLoader` 去重**：
  - 将 `OkHttpHook` 注入逻辑升级为 `ensureInterceptorAtTail`，按处理器类名识别并清理任意 ClassLoader 遗留的重复代理，同时在扫描及首次拦截派生客户端时自动将 `AuiInterceptorHandler` 与 `AuiNetworkObserverHandler` 重排至拦截器链队尾，避免派生客户端将业务 `networkInterceptors` 排在探针观测器之后导致抓不到最终线缆头。
- **Shift Left 自动化门禁**：
  - 在 `AgentPureSelfTest` 与 `./scripts/check.sh` 中新增 Host-JVM OkHttp 全链路反射仿真测试（覆盖正常完成、`newBuilder()` 派生客户端建连后失败、建连前 TLS 失败、缓存短路与跨 ClassLoader 重挂载去重）及 Java→Rust `NetworkHistory` 契约夹具校验，提交前与 CI 自动拦截同类回归。

## v3.4.0

### 网络请求导出精简为 5 项核心字段并支持 JSON / TXT / 原生 Excel (.xlsx)（#77）
- **精简核心 5 字段**：导出内容统一收口为 `method`、`url`、`curl`、`request_headers` 与 `result`（异常取 `error`，HTTP 4xx/5xx 标注 `[HTTP <code>]` 与响应体，2xx/3xx 直接取响应体或二进制摘要，Pending 置空），去除外层冗余元数据。
- **多格式导出支持**：在顶栏「导出 ▾」菜单顶部新增 `JSON | TXT | Excel` 格式分段切换，联动保存框建议文件名与后缀：
  - **JSON (`.json`)**：直接导出顶层数组 `[{ method, url, curl, request_headers, result }, ...]`；
  - **TXT (`.txt`)**：按序号分节排版（Headers / cURL / Result），便于直接查阅与发群排查；
  - **Excel (`.xlsx`)**：基于 `rust_xlsxwriter` 生成原生工作簿（加粗冻结首行、列宽与自动换行、非法控制符清理及 32,767 字符单单元格安全截断）。

## v3.3.0

### 网络请求窗口支持结构化 JSON 导出（全部 / 仅成功 / 仅失败 / 当前可见，#75）
- **顶栏「导出 ▾」下拉菜单与按需范围区分**：在网络请求独立窗口顶部右侧操作栏新增「导出 ▾」按钮（无记录时禁用），展开菜单按实时条数提供「导出全部」「导出仅成功（HTTP 2xx/3xx 且无异常）」「导出仅失败（ERR 传输异常或 HTTP 4xx/5xx）」，当开启方法筛选、有效「仅看匹配」或「📌 固定」冻结视图时自动置顶显示「导出当前可见 (N 条)」（0 条项自动禁用）。
- **结构化 JSON 格式**：按面板最新优先顺序输出包含顶层元数据（`schema_version`、`exported_at`、`app_version`、`package_name`、`pid`、`export_mode`、`filter`、`total_count`、`summary`）与完整请求记录（`started_at`、`outcome`、`curl`、原样请求/响应头、严格原始字符串 `request_body`/`response_body`、`error`、`stack` 及截断/二进制标记）的 `.json` 文件，便于直接提交给后端、脚本或 AI 排查复现。
- **异步写盘与原生保存体验**：点击导出瞬间冻结记录快照，通过 GPUI 原生保存面板默认定位 `~/Downloads` 并生成区分模式的建议文件名（如 `network-<pkg>-failed-YYYYMMDD-HHMMSS.json`），序列化与写盘全程在后台线程执行（主线程零阻塞）；成功后底部状态栏提示导出条数与文件名并附带可点击的「在 Finder 中显示」。

## v3.2.1

### 修复 Compose 1.8+/1.11 控件树全部显示 `ComposeNode` 与语义丢失（#73）
- **兼容 Compose 1.0–1.11+ 反射 API 变更**：`ComposeInspector` 与 `PropertyMutator` 同步适配 Compose 1.8+/1.11 的 `getSemanticsConfiguration()` / `_semanticsConfiguration` 及 Kotlin internal `$ui` 方法后缀（`getInteropViewFactoryHolder$ui`、`getOuterCoordinator$ui`、`getChildren$ui`、`invalidateLayer$ui`、`getOwner$ui`），同时保留对 Compose 1.0–1.7（`$ui_release` / `_collapsedSemantics`）的向后兼容，并改用 `SemanticsPropertyKey.getName()` 精确匹配语义键（避免 `GetTextLayoutResult` 等动作键污染文本预览）。
- **推断真实 Compose 节点类型与只读 SlotTable 来源**：新增 `ComposeNodeNamer`，在不修改目标进程状态的前提下优先只读复用已有 `CompositionData`/`SlotTable` 的 `@Composable` 名与源码位置，否则结合 `MeasurePolicy`（带容量有界缓存）、`ModifierInfo` 与 `SemanticsInfo` 推断 `Text`、`Box`、`Column`、`Row`、`Image`/`Icon`、`Spacer`/`Canvas`、`TopAppBar`、`NavigationSuiteScaffold`、`LazyGrid`/`SubcomposeLayout`、`AndroidView`、`Button` 等真实节点名称，并对 `text_preview` 做单行 40 字截断与 `content_desc` 分离上报，消除与桌面端右侧 `Compose` 标签和文案预览的重复包裹。
- **单测与实机 E2E 回归覆盖**：在 `AgentPureSelfTest` 新增 Compose 1.11/1.6 语义解析、`MeasurePolicy` 分类、`SlotTable` sourceInfo 解析与命名优先级单测，在 `examples/e2e.rs` 增加 Compose 节点命名回归断言。

## v3.2.0

### ADB 命令中心「书本式侧边书签目录」、高频常用首页与内置命令星标（#71）
- **侧边彩色书签索引 + 单章专注翻页**：将原顶部 3 行折行分类胶囊与 66 条命令「全部」平铺列表重构为左侧竖向彩色书签条（置顶「常用」「★ 收藏」+ 8 个分类章节短签）+ 右侧单章内容页，打开即可按章翻页、一眼聚焦目标命令。
- **「高频常用」默认首页与章节频率排序**：打开窗口默认落在精选 10 条高频命令的「常用」页（`devices`、`install`、`am start`、`am force-stop`、`pm clear`、`logcat`、`dumpsys`、`screencap`、`push`、`connect`），同时将 8 个分类内部全部按日常实战频率前置核心命令。
- **条目精简去噪与内置命令一键星标**：命令卡片改为等宽命令名 + 中文简称的双行精简布局，仅对高危（红标）与注意（琥珀点）命令标色并移除列表重复的 `Host/Device` 文本；新增内置命令右侧 `☆/★` 一键收藏并持久化至 `config.json`（`#[serde(default)]` 向后兼容），与自定义原始命令分两节展示在「★ 收藏」页。
- **跨章节分组搜索**：在顶部搜索框输入关键词时自动跨全量 66 条命令与自定义收藏检索，并按所属章节标题分组展示；清空搜索或点击任意书签立即恢复单章翻页视图。

## v3.1.1

### 修复 ADB 命令中心实时输出长行截断与横向滚动失效（#69）
- **双向虚拟化滚动支持**：`adb-console-output` 改用 `ListHorizontalSizingBehavior::Unconstrained`、`with_width_from_item`（按等宽显示宽度自动识别最宽行）与 `ScrollbarAxis::Both` 双轴滚动条，窄窗口或长行输出（如 `adb help`、`adb devices -l`、`dumpsys`）可自由横向/纵向滑动完整查看，底部与右侧预留内边距防滚动条遮挡。
- **消除热路径冗余拷贝**：在 `AdbWindowView` 中按变更脏标缓存 `Arc<Vec<OutputLine>>` 与最宽行索引，滚动与悬停重绘期间零全量 `Vec` 拷贝。

## v3.1.0

### 独立 ADB 命令中心（覆盖全量 ADB 命令与流式执行，#67）
- **声明式全量 ADB 命令目录与原始命令兜底**：
  - 在 `inspector-adb` 新增 8 大分类、66 条结构化命令目录，完整覆盖官方 `adb --help` 全部分组子命令（常规与服务、无线连接与配对 `connect`/`pair`/`mdns`、端口正向/反向转发 `forward`/`reverse`、单包/多 Split APK 安装与卸载、文件 `push`/`pull`/`sync`、诊断 `bugreport`/`jdwp`/`logcat`/`backup`/`restore`、设备控制与安全 `reboot`/`root`/`remount`/`verity`/`sideload`/`keygen`/`emu`/`wait-for-*`）及高频 `adb shell` 调试命令（`am`/`pm`/`dumpsys`/`wm`/`input`/`settings`/`getprop`/`setprop`/`screencap`/`screenrecord`）；
  - 顶部常驻「原始 ADB 命令栏」，支持 POSIX 引号分词解析、前导 `adb` 自动剥离与任意自定义参数执行；无参交互式 `adb shell` 提供一键「⌘ 交互式终端」拉起系统终端。
- **独立窗口、渲染隔离与安全流式执行**：
  - 沿用独立窗口渲染隔离架构新增 `AdbWindowView`，可在启动页与工作区工具栏随时打开，无需先连接目标 App；
  - 后台独立线程异步派生 `adb` 子进程实时流式回显 stdout/stderr，支持一键「■ 停止运行」并防止子进程/孙进程管道死锁或僵尸进程残留；`screencap` 直写本地 PNG 文件；
  - 默认自动跟随主窗口当前设备（自动注入 `-s <serial>`，Host 级命令自动忽略 `-s`）并支持在窗口内自由切换或选全局；连接 App 时自动预填包名；高危/破坏性命令（如 `reboot`、`uninstall`、`pm clear`、`kill-server`、`remount`、`sideload`、`rm -rf` 等）强制弹出二次确认条；
  - 复用 GPUI 原生文件/目录选择器点选 APK 与导出目录；支持会话内有界命令历史（上限 50 条）以及收藏常用命令持久化至 `config.json`（向后兼容 `#[serde(default)]`）。

## v3.0.3

### 网络窗口模块化重写与缓存/Pin 泄漏修复（#65）
- **局部等价重写 `network_window`**：将原 3,557 行单文件 `views/network_window.rs` 拆分为 5 个高内聚子模块（`mod.rs`、`store.rs`、`json_tree.rs`、`request_card.rs`、`response_view.rs`），所有生产文件均低于 1,000 行并移除 `scripts/check.sh` 中的行数基线配额豁免。
- **修复切进程/外部清空/淘汰缓存泄漏与 Pin 残留**：新增纯 Rust `NetworkWindowStore::sync` 作为唯一生命周期入口：
  - `session_gen`（会话世代）变更或外部清空列表时，自动全量重置 `resp_cache`、`curl_cache`、`expanded_*`、`json_expand_gens`、`resp_scroll_handles` 与 **Pin Freeze**（`pinned_request_id` / `frozen_records`），消除切进程后残留旧固定视图与内存滞留；
  - 500 条 / 32MB 环形缓冲淘汰旧请求时，按活跃集合对称裁剪全部 7 个状态/缓存集合并同步回收对应 `resp_scroll_handles`。
- **合并重复虚拟滚动容器**：提取统一的 `render_virtual_response_scroller` 复用 JSON 树与纯文本响应滚动区（保持边缘滚动交接，不加 `.occlude()`），保留全部既有无障碍 ID 与交互契约。

## v3.0.2

### OkHttp 抓包请求头对齐最终真实发包头（#61）
- **端侧 `OkHttpHook` 捕获最终网络层请求**：
  - 响应完成时优先从 `response.networkResponse().request()` 读取经 `BridgeInterceptor` 与目标 App 全部 `networkInterceptors` 处理后的真实发包 `Request`（覆盖 `Host`、`Connection`、`Accept-Encoding`、`User-Agent`、`dev-trace-id` 等最终头，消除应用层发包前残留的中间占位头如 `traceId` / `rawTraceId` / `businessTag`）；
  - 同步在 `OkHttpClient.networkInterceptors` 注入轻量线程局部观测器（`try/finally` 自动清理并支持同线程嵌套调用），使 `ConnectInterceptor` 之后失败的请求也能保留最终发包头；
  - 增量推送 `buildDeltaUpdateJson` 携带更新后的最终请求头，确保桌面端实时覆盖 `Pending` 阶段旧头，与 Android Studio Network Inspector 捕获结果完全一致。

## v3.0.1

### 桌面图标重设计（#59）
- **全新 macOS 桌面应用图标**：将 `assets/icon/app_icon.png` 与 `assets/icon/AppIcon.icns` 替换为更简洁高辨识度的「Android 轮廓 × 四角取景框」设计（深墨绿渐变基底 + 缎面 Android 绿头部剪影 + 白色取景角标），严格按 Apple macOS 连续超椭圆规范（824×824 居中于 1024×1024 透明底）生成完整多分辨率 `.icns`，显著提升 Dock 小尺寸下的清晰度与原生质感。

## v3.0.0

### 真实大型应用全链路性能优化（#57）
基于 `emulator-5554`（API 36）真实大型生产应用 `com.example.app.wsdebug`（541–634 节点、2 窗口 [`MainActivity` + `PopupWindow`]、10 个 `OkHttpClient`）与真实 4,031 文件仓库 `sample-android-app` 的 ART 采样分析与优化：

- **直写 UTF-8 `FastJsonWriter` + `Deflater` 复用（消除 ~84% 主线程 JNI 开销）**：
  - 移除 `WindowCollector` 中基于未缓冲 `OutputStreamWriter` + `android.util.JsonWriter` 的 ~45,000 次/帧 `NativeConverter.encode` JNI 调用，新增 `FastJsonWriter` 直写 UTF-8 字节流；
  - `FrameIo` 复用线程局部 `Deflater` 并限制大压缩缓冲区留存上限（4 MB）。
- **O(1) 坐标传播、可见性剪枝与元数据缓存**：
  - `ViewInspector` 新增有界 `ClassMeta` 缓存（消除逐节点 `getSimpleNameNative` 与前缀扫描）并缓存 `getSourceLayoutResName` 未命中；
  - `WindowCollector` 在无变换子树采用 O(1) 自顶向下坐标累加，对不可见父容器子树跳过 `isShown()` / `getGlobalVisibleRect()`，仅对大面积可见叶节点检测 `transparent_bg`，并移除废弃的 `org.json` DOM 构建代码。
- **异步流水线 `PixelCopy` 与多窗口零拷贝合成**：
  - `ScreenCapturer` 在主线程序列化视图树之前先启动全屏主窗口非阻塞 `PixelCopy`，与树遍历并行执行；多窗口（`Dialog`/`PopupWindow`）直接复用主窗口位图作为 `composite`，消除额外 6.6 MB 位图分配与整屏 CPU 拷贝。
- **网络 Hook 反射缓存与流式历史响应**：
  - `OkHttpHook` 缓存全部反射 `Method` 与 `okio.Buffer` 元数据，仅在存在活跃监听者时构建 delta JSON；
  - `NetworkCaptureManager` 预编码存储 UTF-8 字节并在 `GetNetworkHistory` 中直写流式帧，消除 3× Dalvik 堆峰值。
- **协议索引与桌面渲染热路径优化**：
  - `inspector-protocol` 新增 `SnapshotIndex::android_content_id` / `is_descendant_of` 与零分配 `contains_ignore_ascii_case`；
  - `SnapshotIndex` 与有界 240 边框矩形列表移至后台线程单次构建，`screen_canvas.rs` 改用单个 GPUI `canvas()` + `paint_quad(outline(...))` 绘制全部边框；
  - `hierarchy_tree.rs` 与 `network_window.rs` 复用缓存行索引与预分词零分配 ASCII 搜索。

### 实机性能对比与 E2E 验证（`com.example.app.wsdebug`）
- **20× `GetSnapshot`（无截图）**：v2.0.0 **p50 = 127.2 ms** → v3.0.0 **p50 = 6.8 ms / p95 = 10.2 ms**（**18.7× 更快**；较 v1.3.1 的 1,453.6 ms 提升 **213.8×**）；
- **20× `GetSnapshot`（含 PixelCopy + JPEG）**：v2.0.0 **p50 = 136.3 ms / p95 = 154.0 ms** → v3.0.0 **p50 = 33.6 ms / p95 = 50.0 ms**；
- **`GetNetworkHistory`**：**7.1 ms → 3.2 ms**；**`GetNodeProperties`**：**2.0 ms**；**`SourceIndex::build`（4,031 文件）**：**22.4 ms**；
- **全量门禁与 E2E（`retries: 0`）**：`./scripts/build-agent.sh` 与 `./scripts/check.sh`（39/39 单元测试）通过；`examples/e2e.rs`（含性能 SLO 断言）通过；`tests/desktop-inspector.e2e.ts`（12/12，含新增真实应用性能与内存回归用例）与 `tests/network-curl-window.e2e.ts`（2/2）合计 **14/14 全部通过**（`27.12 s`）。

## v2.0.0

### 架构升级与全链路性能优化（#55）
基于 `emulator-5554`（API 36，`com.example.inspectordemo`）实机压测与第一性原理重构，全面消除不必要的中间层、冗余采集与主线程空转：

- **骨架快照 + 按需属性 + Fast Zlib 协议（跨端体积 ↓ 81.4×）**：
  - `GetSnapshot` 默认仅传输轻量视图树骨架（含 `content_desc` 与 `transparent_bg` 命中测试位），不再急切序列化全部节点属性；新增 `GetNodeProperties` 仅在选中节点时按需采集（实机 **3.4 ms**），首屏/刷新在后台同任务合并选中节点属性零闪烁；
  - 端侧 `WindowCollector` / `ComposeInspector` 改用流式 `JsonWriter` + `ExposedBaos` 复用，移除 `org.json` DOM 构造与逐节点 `Rect`/`int[2]` 分配；引入 `FRAME_JSON_ZLIB` 快速压缩帧，40 节点实测从 **156,769 B → 1,925 B（81.4× 更小）**；
  - `inspector-protocol` 新增 `SnapshotIndex`，将重复 O(N) 树遍历降为 O(1) 元数据与 O(depth) 节点定位。
- **直连 ADB Smart Socket（`127.0.0.1:5037`），彻底移除 CLI 子进程与 `adb forward`**：
  - 新增零依赖 `inspector-adb::adb_client`，设备发现、进程列表（单帧 `track-jdwp`）、`host:track-devices`、logcat 流、探针部署（`sync:SEND` 内存直推，零 `$TMPDIR` 临时文件）与 `localabstract:` 探针直连全部走 TCP socket；
  - 实机设备+进程发现从 **186.9 ms → 23.8 ms（7.9× 更快）**；热重连从 **~50–90 ms → 1.6–2.9 ms（30×+ 更快）**；彻底消除异常退出残留 `adb forward` 端口映射问题。
- **端侧探针零空转、零周期 STW、截屏零拷贝池化**：
  - `PageChangeObserver` 由每 400 ms 全树轮询改为事件驱动 `ViewTreeObserver`（`OnDraw` / `OnGlobalLayout`）+ 2 s 窗口名册轻量检查，静止 App 零树遍历；
  - 移除 `GetSnapshot` 内周期性触发的 `JVMTI IterateThroughHeap` STW 全堆扫描；
  - `ScreenCapturer` 新增单全屏窗口 `PixelCopy` 直出复用 `Bitmap` 快速路径，20× 连续截屏快照实机 **p50 = 18.5 ms / p95 = 22.0 ms**；
  - `NodeRegistry` 零分配 lookup key + `Choreographer.awaitNextFrame` 精确帧同步，移除桌面端热改后 60 ms 盲睡。
- **桌面端虚拟化渲染域隔离与事件驱动唤醒**：
  - `hierarchy_tree` 与 `log_panel` 全面升级 GPUI `uniform_list` 虚拟化渲染（含 `CachedTreeModel` 与预计算 `stack_fqcn`）；
  - 鼠标悬停与取色器状态隔离至独立 `CanvasHoverOverlay` 实体（仅创建一次，零每帧实体分配），悬停画布/树行零全窗重绘；
  - 移除 220 ms 固定轮询泵，改为 `async-channel` coalesced 事件驱动唤醒（静置 0 次/秒唤醒）；
  - 网络请求存储升级 `HashMap + VecDeque` O(1) 索引与 `delta_update` 增量合并（避免重复推送请求头/请求体）；独立网络窗口观察轻量 `NetworkSignal` 并在后台线程异步解析 >64 KB 响应体。
- **源码索引无锁遍历与懒并行 XML 倒排**：
  - `SourceIndex::build` 改为线程局部无锁聚合，冷启动零 XML 文件读取；仅在缺失 `source_layout_res` 时惰性并行构建 `@+id/` 倒排索引；Pass 2 类查找升级 `files_by_package_dir` O(1) 命中。

### 端到端与稳定性验证
- 质量门禁 `./scripts/check.sh`（38/38 单元测试、fmt、clippy `-D warnings`）与 `./scripts/build-agent.sh` 全部通过；
- 实机 `examples/e2e.rs`（含 `[Perf]` 基准、属性热改/还原、`CustomView`、源码索引、零残留 `adb forward`）全部通过；
- 桌面 `tests/desktop-inspector.e2e.ts`（11/11，17.92 s）与 `tests/network-curl-window.e2e.ts`（2/2，3.50 s）全部通过（同步修复模拟器 `ro.product.model` 下划线归一化与持久化 `show_all_bounds` / 首屏可见控件测试问题）；
- 宿主空闲 RSS 稳定（106.2 MB → 106.1 MB），目标进程 PSS 稳定（64.7 MB）。

## v1.3.1

### 缺陷修复与性能优化
- **修复「网络请求」窗口大响应结果无法滚动与列表滑动卡顿（#51）**：
  - **响应结果区定高虚拟化滚动与自然边缘交接**：将展开后的 JSON 树与非 JSON/截断响应文本统一改为 GPUI `uniform_list` 虚拟化渲染并按行数精确计算视口高度上限（`380px`），配备双向滚动条（支持超长字段横向滚动与超长单行软换行），移除阻断外层滚轮的 `.occlude()`，实现内层独立顺滑滚动并在触达顶部/底部边缘时自然交接给外层列表；
  - **外层请求列表虚拟化与按需懒计算缓存**：将外层请求列表重构为 GPUI 变高虚拟列表 `gpui::list`（配垂直滚动条与增量 `splice` / `remeasure_items` 同步），底层记录改为 `Arc<NetworkRecord>` 零深拷贝共享；取消每帧对未展开卡片重复执行 `format_curl` / `curl_lines` / `serde_json` 解析与美化，按 `request_id` 缓存已展开卡片的 cURL 与 JSON 解析树；过滤与网络窗口无关的全局刷新（如每 220ms logcat 更新），大幅提升数百条请求下的列表滑动流畅度。

## v1.3.0

### 新增与体验优化
- **升级「网络请求」窗口卡片交互、JSON 折叠树与固定防抖（#49）**：
  - **URL 紧凑展示、点击展开完整 cURL**：每条请求卡片默认只展示紧凑 URL 行，点击 URL 卡片就地展开/收起完整语法高亮多行 cURL，右侧「复制 cURL」始终支持一键复制完整可执行命令，与「▸ 查看结果 / ▾ 收起结果」独立触发；
  - **响应结果独立上下滚动 + 可折叠美化 JSON 树**：隔离响应区滚轮穿透并接入独立垂直滚动条，大响应体可单独顺畅上下滚动不带动外层列表；合法 JSON 响应以语法高亮树形结构展示，**默认全部收起**（展示 `{ N keys }` / `[ N items ]` 摘要），点击任意对象/数组节点按需逐层展开或收起，并提供「全部展开 / 全部收起」快捷操作（非 JSON 或截断响应降级独立滚动纯文本）；
  - **卡片「📌 固定」防闪烁滚动与搜索标签清晰化**：每张卡片新增「📌 固定 / 已固定」按钮，开启后冻结当前展示列表快照（新请求继续在后台采集不丢失，顶部提示新增数量并支持一键「取消固定并同步」，固定项自身 Pending 响应原地更新），彻底消除实时采集新数据插入顶部导致的画面闪烁与滚动位移；将易被误认为按钮的实心 `★ 当前定位` 改为轻量的 `🔍 匹配 i/N` 搜索标签。

## v1.2.2

### 体验修复
- **重构「网络请求」独立窗口 cURL 语法高亮与 URL 搜索整卡高亮定位（#47）**：
  - 将原先单行纯黑截断的 cURL 改为 Postman/Apifox 风格的结构化多行排版（`curl --request <METHOD> '<URL>' \` 起首，每条 `--header` 与 `--data-raw` 独立成行并 2 空格缩进），JSON 请求体自动美化缩进，配合等宽字体（macOS `Menlo`）与紫/绿语义语法着色，排查请求参数与值一目了然；
  - 搜索框严格仅模糊匹配接口 **URL**（忽略 Header 与响应体噪声，支持空格多词如 `messages/unread`），命中记录以**整张 cURL 卡片暖色高亮**与 URL 行底色突出显示（保留上下文时间线，亦提供「仅看匹配」切换）；
  - 新增「`定位` / `↑` / `↓`」快速跳转按钮与 `Enter` 快捷跳转（配合 `1 / N` 计数与「★ 当前定位」徽标），一键滚屏直达任意匹配接口卡片位置。

## v1.2.1

### 体验修复
- **修复「网络请求」独立窗口 cURL 卡片被压缩成细条、无法显示 cURL 与响应数据（#45）**：为网络请求滚动列表中的每张 cURL 卡片、卡片内部容器、展开后的完整响应区块及顶栏/筛选栏/状态栏补齐 `flex_shrink_0()` 与 `ScrollHandle` 滚动绑定，彻底消除 Taffy/GPUI Flexbox 在 `overflow_hidden` 卡片大量堆积时将卡片高度压扁的问题；同时优化展开态支持查看完整换行 cURL 与流畅分块滚动的 JSON 响应结果。

## v1.2.0

### 新增功能
- **零配置进程内网络抓包与独立 cURL 查看窗口（#43）**：
  - **免代理免装 CA 直出 HTTPS 明文**：基于现有 JVMTI 挂载通道，扩展零 PLT Native 堆实例发现能力，自动无侵入拦截目标 Debug 进程内的 `OkHttp 3/4/5`（Retrofit / Coil / Apollo 等）与 `HttpURLConnection` / `HttpsURLConnection` 请求，严格按当前调试 PID 隔离。
  - **独立「网络请求」窗口并排对照**：进入工作区连接探针后自动在后台静默采集（支持最多 500 条记录、单条文本/JSON 上限 2MB 与 32MB 总内存预算按最旧淘汰，二进制响应仅展示类型与字节大小）；点击顶部工具栏「网络请求 (N)」按钮打开独立 Liquid Glass 窗口，支持搜索过滤（URL / Method / 状态码 / cURL）、方法筛选、暂停/继续采集、清空与只读降级态明确提示。
  - **手风琴 cURL 卡片与一键复制**：每条请求默认输出可直接在终端复现的完整单行 POSIX `curl` 命令（原样保留全部请求头与请求体）并提供一键「复制 cURL」；响应结果默认隐藏，点击 cURL 区域才就地展开响应区（支持可折叠响应 Headers、JSON 自动格式化完整展示与一键「复制结果」）。

## v1.1.0

### 全新视觉设计
- **全面采用 Apple 与液态玻璃（Liquid Glass）桌面端 UI 设计（#39）**：
  - **macOS 原生毛玻璃与融合标题栏**：启用 GPUI 0.3 原生 `WindowBackgroundAppearance::Blurred`（底层 `NSVisualEffectView` 实时窗后毛玻璃）与透明融合标题栏（`appears_transparent` + 红绿灯自然融入顶部玻璃栏与可拖拽区域）。
  - **集中式 Liquid Glass 设计系统与深/浅双主题**：新增 `views/theme.rs` 统一管理玻璃材质原语（半透明光泽渐变、顶部 1px 镜面内高光折射边、柔光投影、发丝边框、悬浮胶囊按钮与分段控件），默认跟随系统深/浅外观并支持顶栏一键切换「深色 / 浅色」液态玻璃主题与持久化，同步定制 `gpui-component` 输入框、滚动条与拖拽分割线样式。
  - **全界面重塑**：全面重构顶部工具栏、三栏工作区（钛金属边框预览画布、视图树、属性检视面板与 2×2 间距网格）、启动页、ADB 环境体检引导页、悬浮下拉菜单、热改 Diff 抽屉、实时日志抽屉与底部状态栏，同时完整保留全部调试能力与无障碍/E2E 标识契约。

## v1.0.2

### 体验修复
- **macOS 窗口关闭后台保活与最小尺寸限制（#37）**：点击 macOS 窗口左上角红色关闭按钮时改为隐藏应用至后台保活（保留当前探针连接、快照与热改现场，点击 Dock 图标或 `⌘Tab` 即可恢复，显式 `⌘Q` 或菜单「退出 Android UI Inspector」才真正退出）；同时为窗口增加 `960 × 640` 最小宽高限制，防止手动缩小时挤压三栏布局。

## v1.0.1

### 体验修复
- **工具栏下拉菜单与画布浮层防遮挡（#32）**：工具栏进程切换、IDE 选择、源码目录 3 个下拉菜单及画布右键重叠控件浮层（Hit Stack）全面迁移至 GPUI 延迟顶层绘制（`deferred` + `anchored` + `occlude`），修复第二行工具栏按钮与下方三栏工作区面板遮挡下拉菜单、贴边裁切及事件穿透的问题；补齐点击菜单外部自动关闭、再次点击已展开按钮可靠收起与跨下拉按钮一次切换交互。

## v1.0.0

首个正式版本，涵盖稳定性加固、高频诊断/交互升级、Compose 与容器检视、内置 ADB 环境体检、应用图标与 macOS 发布打包。

### 新增与优化
- **稳定性与并发加固（#22）**：修复端侧截图并发竞争与握手期事件竞态；支持 `SetAutoSync` 与脏节点局部同步；补齐 `adb track-devices` 热插拔监听、动态/自定义 `adb` 路径、API < 26 自动只读降级与 64/32 位 ABI 探测；源码索引拆分为并行构建与倒排索引；支持三栏 `h_resizable` 拖拽布局与焦点/撤销还原。
- **高频诊断与效率升级（#24）**：补齐 `ConstraintLayout` / `LinearLayout` / `FrameLayout` / `ViewGroup` / `TextView` / `ImageView` / `elevation` / 交互标志等诊断与热改属性；新增 `dp | px` 切换、2×2 间距网格、`Diff` 变更抽屉（XML/Compose 复制与单项还原）、画布间距标尺、右键 Hit Stack 弹窗、双向树↔画布悬停、祖先面包屑、多词与筛选 Chips 搜索（`Custom` / `Compose` / `0×0`）、Logcat 解析增强及行内进程/IDE/源码切换菜单。
- **Compose / 容器检视与发布打包（#26）**：新增 `Compose` `Modifier` 链与语义信息汇总（并嵌套去重 `AndroidView`）、`RecyclerView` 与 `WebView` 诊断字段及悬浮窗采集；画布新增缩放（`-` / `适应` / `+`）与 BGRA 像素取色器；补充 macOS 原生菜单栏、平台快捷键提示、透明背景超椭圆图标（`AppIcon.icns`）与 `scripts/build-release-dmg.sh` 打包脚本。
- **内置 ADB 配置引导与健康检查门禁（#28）**：启动时后台静默检测 `adb version` 与 `adb devices`，正常时零打扰直进启动页（右上角留「环境体检」入口），异常时进入配置引导页提供 Homebrew 安装命令复制、官方 Platform-Tools 下载页、手动指定/清除 `adb` 路径与重新检测；修复只读降级模式下 `Width (px) (dp)` 重复单位文案并支持只读尺寸随 `dp | px` 换算；补齐 `.github/workflows/release.yml` 自动发版工作流与文档。
- **源码目录可选提示与安全护栏（#30）**：首页保留源码目录选择区并明确「不选也可正常使用，仅详情页无法跳转代码」及本地只读/防误扫隐私说明；未关联有效源码目录时禁用详情页「跳转源码 / 跳转类 / 所属页 / OnClick」、顶栏页面徽标与窗口 `↗` 入口（不再自动弹窗索要目录）；新增 `validate_source_root` 拦截根目录、家目录、系统敏感目录及无常见项目结构的文件夹。
