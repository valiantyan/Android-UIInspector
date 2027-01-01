# Android UI Inspector 架构说明

本文档记录 `Android-UIInspector` 的工作区 crate 分层、桌面端 `inspector-app` 模块边界、Android 端侧探针结构与运行时数据流，作为后续迭代与代码评审的基准参考。

## 1. 工作区与端侧分层

| 层级 | 路径 | 职责说明 | 允许依赖 |
| --- | --- | --- | --- |
| 桌面 UI 应用 | `crates/inspector-app` | GPUI 窗口生命周期、状态编排、异步事件泵、各业务视图渲染与 E2E 示例 | `inspector-adb`, `inspector-source`, `inspector-protocol` |
| ADB 与探针会话 | `crates/inspector-adb` | Smart Socket 首查健康检查、常驻 `DeviceRegistry`（`host:track-devices-l` + 静态 `getprop` 缓存 + 常驻 `track-jdwp` + 后台单 `sync:` 预推）、单 `shell:` 原子冷部署与直连重连、探针二进制内嵌、Wire v2 全双工多路复用客户端 `MuxClient`（含 32 KiB 分片、树图拆帧、Delta 基线自动恢复与非破坏性 `CancelReq`）及 v1 兼容回退 `LegacyV1Client`、logcat 实时监听、`shell` UID 常驻 `app_process` Helper 客户端 `ShellHelperClient`/`FallbackController` 与纯 ADB 只读降级双层兜底（`screencap \| gzip -1` + `uiautomator dump`/`screencap -p`）、全量 ADB 命令目录与 Smart Socket/CLI 双路径流式执行器 | `inspector-protocol` |
| 源码索引与跳转 | `crates/inspector-source` | 面向 20 万文件企业大仓的持久化 `mmap` 增量源码索引（`idx-<hash>-v1.bin`、`path_slab` + 16B `FileMeta` + 8B XML ID/符号倒排、`memchr` SIMD 扫描、`.git`/目录 `mtime` 双校验、macOS FSEvents 实时增量、`LruCache(4)` + `in_flight` 并发去重）、本地 Android 源码定位、IDE 唤起与 `config.json` 持久化 | `inspector-protocol` |
| 跨端协议模型 | `crates/inspector-protocol` | AUI Wire v2 12 字节多路复用分片帧与有界 `FragmentReassembler`（`frame.rs`）、72 字节 `UiNodeFlat` 连续 Arena `Snapshot`/`FlatSnapshot` 与前序 `subtree_end` O(1) 剪枝（`snapshot.rs` / `snapshot_builder.rs`）、零依赖二进制快照与 64-bit 指纹增量 `DeltaSnapshot` 编解码（`wire_v2.rs` / `wire_v2_delta.rs`）、载荷分离网络二进制帧与无损脏矩形编解码（`wire_v2_net.rs`）、`PropertyItem`/`PropertyValue`、`NetworkRecord`（含多行 POSIX cURL 格式化、2MB 零 DOM 边界预览与 JSON 美化）、`AgentRequest`/`AgentMessage`（含 `SetPropertyAndSync`、`GetDirtyScreenshot`、`FetchNetworkBody` 与 v1 兼容反序列化） | 无内部 crate 依赖 |
| Android 端侧 Java 探针 | `agent-android/` | 进程内 JVMTI 探针（`dev.aui.agent.*`：`AgentEntry`、`WireV2Session`、`WireV2Codec`、`MuxTransport`、`BinarySnapshotWriter`、`BinaryNetFrame`、`StreamingNetworkTee`、`FlatTreeCollector`、`ReflectCache`、`ProbeCircuitBreaker`、`NativeBridge`、`WindowCollector`、`FastJsonWriter`、`ViewInspector`、`ComposeInspector`、`ComposeNodeNamer`、`PropertyMutator`、`PageChangeObserver`、`ScreenCapturer`、`NetworkCaptureManager`、`OkHttpHook`、`UrlConnectionHook`、`FrameIo`、`NodeRegistry`）与 `uid=2000 (shell)` 只读降级常驻 Helper（`dev.aui.shell.*`：`ShellHelperEntry`、`ShellUiTreeCollector`、`ShellDisplayCapturer`，复用单一 `aui_agent.dex`） | Android Framework API（无第三方依赖） |
| Android 端侧 Native 加载器 | `agent-native/` | `jvmti_loader.c`：零 PLT、16KB 页对齐 JVMTI 入口与堆实例发现桥接，加载 `aui_agent.dex` 并启动 `AgentEntry` | JVMTI / JNI 标准头文件 |

### 硬性架构约束
- **单向依赖 DAG**：`inspector-protocol` 为最底层且零内部依赖；`inspector-adb` 与 `inspector-source` 相互独立，且均禁止反向依赖 `inspector-app`。
- **状态与视图分离**：`crates/inspector-app/src/views/` 仅承载无状态或轻量渲染函数，禁止在视图层直接调用 `inspector-adb` 子进程或阻塞 I/O；全部状态变更与异步编排统一经 `InspectorApp` 状态子模块驱动。
- **文件体量上限**：生产代码软上限 **600–800 行**，硬评审阈值 **1,000 行**；超过阈值时按职责拆分为子模块，禁止继续向单文件堆叠跨领域逻辑。

## 2. 模块职责边界与运行时数据流

为避免文档随文件增删漂移，此处只记录高层次职责边界；具体文件以实际目录结构为准，关键底层权衡见 `docs/adr/`。

- `crates/inspector-app/src/{lib,main,platform}.rs`：应用库导出、GPUI 生命周期初始化、主窗关闭保护（仅在存在其他可见子窗时最小化保活）与统一三窗创建模板、macOS `orderOut:` 隐藏复用原语及 `NSWindow` `accessibilityHitTest:` 转发器（将 macOS 命中测试直达 GPUI AccessKit `contentView`）。
- `crates/inspector-app/src/state/`（状态与异步编排层）：由 6 个无 UI 领域 Store（`SessionStore`、`SnapshotStore`、`SelectionStore`、`OptimisticEditStore`、`StatusLogStore`、`SourceConfigStore`）与独立信号（`CanvasHoverState`、`OptimisticOverlayState`、`NetworkSignal`、`AdbSignal`）驱动；涵盖单后台启动管线与常驻 `DeviceRegistry` 接入（`discovery.rs`）、探针会话（`session.rs`）、指数退避自动自愈监督器（`supervisor.rs`）、快照与选区（`snapshot.rs`）、零拷贝 NV12/BGRA 截屏与无损脏矩形精确合成（`screenshot.rs`）、8B 零克隆树行模型与 50ms 搜索防抖（`tree_model.rs`）、`<1ms` 乐观属性预测与 100ms 尾追脏矩形校准/失败按 `edit_seq` 回滚（`optimistic.rs` / `properties.rs`）、`WakeCallback` 零转发线程事件泵（`events.rs`）、网络缓冲与流式导出引擎（`network.rs` / `network_export*.rs`）、ADB 命令执行编排（`adb_commands.rs`）及零依赖渲染阶段探针（`render_profiler.rs`）。
- `crates/inspector-app/src/views/`（界面渲染层）：已彻底剥离 `gpui-component` 改用零额外依赖的原生 GPUI 0.3 原语（`views/ui/{mod,text_input,text_input_view,resizable,scrollbar}.rs` 提供单行中文 IME `TextInput`/`InputState`/`InputEvent`、水平分栏 `h_resizable`/`resizable_panel` 与叠加滚动条 `ScrollableElement`；`views/theme.rs` 提供原生 `ThemeState` 全局态与三窗主题同步），承载启动页、环境体检、5 大定尺寸 `.cached()` 防火墙面板（`ToolbarPanel`、`ScreenCanvasPanel`、`HierarchyTreePanel`、`PropertyPanel`、`StatusBarPanel`）、共享 Liquid Glass Chrome（`glass_chrome.rs`）、画布隔离浮层/取色读数（`canvas_overlay.rs`）与 `<1ms` DevTools 风格乐观预测叠加层 `OptimisticCanvasOverlay`（`optimistic_overlay.rs`）、Click-to-Edit 属性行与窄栏间距网格（`property_row.rs` / `spacing_grid.rs`）、抽屉、独立网络窗口（含 24B `JsonTapeNode` + 8B `VisibleTapeRow` 零拷贝 JSON 响应引擎、`Vec<(u32, u32)>` 零 `String` 纯文本行索引、点击查看大响应体 `FetchNetworkBody` 提权与后台流式「复制结果」）与独立 ADB 命令中心窗口（详见 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md`）。
- `crates/inspector-source/src/`（源码索引与跳转层）：紧凑二进制持久化缓存（`cache.rs` / `cache_image.rs`，单块 `path_slab` + 16B `FileMeta` + 8B XML ID/Compose `testTag`/Kotlin-Java 符号倒排，原子落盘与零 serde `mmap` 只读加载）、`memchr` NEON SIMD 扫描器（`scanner.rs`）、后台 `.git/HEAD+index` 与并行目录 `mtime` 双校验 + macOS 原生 FSEvents 实时增量叠加层与防抖回写（`watcher.rs` / `incremental.rs`）、内存 `LruCache(4)` + `in_flight` 并发去重池（`pool.rs`）、Compose/Layout/类源码定位（`resolve.rs`）、`config.json` 原子持久化与跨平台 IDE 自动发现及唤起。
- `crates/inspector-app/examples/{e2e,e2e_release_fallback,verify_render_isolation,bench_wp11}.rs`：端侧探针参数化实机冒烟入口、WP-15 Release `shell` Helper 降级实机基准/拒权故障注入入口、真实 macOS GPUI Metal 窗口渲染隔离验证示例与 WP-11 常驻发现/单 Shell 冷部署/直连自愈真机基准；桌面自动化 E2E 规范见 `docs/e2e-testing.md`。

**运行时主链路**：桌面端通过 `check_adb_health` Smart Socket 首查与常驻 `DeviceRegistry`（`host:track-devices-l` + 静态 `getprop` 缓存 + 常驻 `track-jdwp` + 后台单 `sync:` 预推内容哈希 `.so`/`.dex` 至 `/data/local/tmp/` 跨 App 复用）实现 `< 0.2 ms` 热发现；冷附着以单 `shell:` 完成 ABI 探测、原子只读拷贝至目标 `code_cache`（`.so` `555` / `.dex` `444`）与 `attach-agent`，经 `Ping("wire_v2":true)`/`Pong` 协商升级为 **AUI Wire v2**（老进程驻留 v1 探针自动回落 `LegacyV1Client`）；会话意外闪断时由 `SessionSupervisor` 按 `[200, 500, 1000]ms` 退避自动恢复。端侧 `WireV2Session` + `FlatTreeCollector` + `BinarySnapshotWriter` + `MuxTransport` 采用树图拆帧渐进交付（先发零依赖二进制骨架或 64-bit 指纹 `DeltaSnapshot` 直入桌面 72B `UiNodeFlat` Arena，再以 32 KiB 分片异步回传 `MSG_SCREENSHOT_BIN`，每片让锁给高优 `Interactive` 请求）；选中节点以单槽 Latest-Wins 拉取 **Node Properties** 并对被取代旧请求发 12B `CancelReq`，属性热改走复合 `SetPropertyAndSync`；网络层通过双层 OkHttp 代理与 `URL.handlers` 异步上报并在完成时以 **Delta Update** 覆盖 **Wire Request Headers**（详见 `docs/adr/0008-aui-wire-v2-multiplexed-binary-and-flat-arena.md`）。

## 3. 端侧构建、图标与发布产物

| 路径 | 角色 | 说明 |
| --- | --- | --- |
| `assets/agent/aui_agent.dex` | 构建产物（gitignored） | 由 `./scripts/build-agent.sh` 编译生成，通过 `include_bytes!` 嵌入 `inspector-adb` |
| `assets/agent/libaui_loader_{arm64-v8a,armeabi-v7a,x86_64}.so` | 构建产物（gitignored） | 三架构零 PLT / 16KB 页对齐 JVMTI Native 加载器 |
| `assets/icon/{app_icon.png,AppIcon.icns}` | 应用图标资源 | 透明背景超椭圆 macOS 应用图标，随 `.app` bundle 打包 |
| `scripts/build-desktop-app.sh` | E2E 调试包组装 | 编译并组装用于桌面 E2E 的 debug bundle（`target/e2e/AndroidUIInspector.app`） |
| `scripts/build-release-dmg.sh` | 发布包构建 | 生成 `target/release-dist/Android-UI-Inspector-<ver>-macos-arm64.dmg` 与 `SHA256SUMS` |
| `scripts/publish-release.sh` | 本地兜底发版脚本 | 云端 `macos-latest` runner 容量不足时，本地校验 `main` 与 `CHANGELOG.md`、打包并发布 GitHub Release |
| `.github/workflows/release.yml` | 自动发版工作流 | 推 `v*` tag 时校验 `main` 与 `CHANGELOG.md`，自动构建并发布 GitHub Release |
| `~/Library/Application Support/Android-UIInspector/config.json` | 本地配置 | 记录用户选择的 IDE 路径、自定义 `adb` 路径与按包名记忆的本地 Android 源码根目录 |
| `~/Library/Caches/Android-UIInspector/idx-<hash>-v1.bin` | 持久化源码索引缓存 | 按源码根目录哈希命名的紧凑二进制 `mmap` 索引缓存（含 CRC32 头尾校验，支持 `AUI_SOURCE_CACHE_DIR` 覆盖，损坏时自动安全丢弃重建） |
| `/data/local/tmp/` → `run-as <pkg> code_cache/` | 设备端部署路径 | 经 ADB Smart Socket `sync:SEND` 推送至临时目录后原子拷贝至目标 Debug App 的 `code_cache`（`.so` `555` / `.dex` `444`），不触碰目标 APK |
