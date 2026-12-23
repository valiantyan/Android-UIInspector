# Android UI Inspector 架构说明

本文档记录 `Android-UIInspector` 的工作区 crate 分层、桌面端 `inspector-app` 模块边界、Android 端侧探针结构与运行时数据流，作为后续迭代与代码评审的基准参考。

## 1. 工作区与端侧分层

| 层级 | 路径 | 职责说明 | 允许依赖 |
| --- | --- | --- | --- |
| 桌面 UI 应用 | `crates/inspector-app` | GPUI 窗口生命周期、状态编排、异步事件泵、各业务视图渲染与 E2E 示例 | `inspector-adb`, `inspector-source`, `inspector-protocol` |
| ADB 与探针会话 | `crates/inspector-adb` | 设备与可调试进程发现、探针二进制内嵌、JVMTI 挂载与 Socket RPC 会话、logcat 实时监听、纯 ADB 只读降级 | `inspector-protocol` |
| 源码索引与跳转 | `crates/inspector-source` | 本地 Android 源码定位（Compose / XML Layout / `@+id` / Fragment / 自定义类）、IDE 唤起、`config.json` 持久化 | `inspector-protocol` |
| 跨端协议模型 | `crates/inspector-protocol` | `Snapshot`、`UiNode`、`Rect`、`PropertyItem`/`PropertyValue`、`NetworkRecord`（含单行 POSIX cURL 格式化与 JSON 美化）、`AgentRequest`/`AgentMessage`、帧编解码与坐标命中测试 | 无内部 crate 依赖 |
| Android 端侧 Java 探针 | `agent-android/` | `AgentEntry`、`NativeBridge`、`WindowCollector`、`ViewInspector`、`ComposeInspector`、`PropertyMutator`、`PageChangeObserver`、`ScreenCapturer`、`NetworkCaptureManager`、`OkHttpHook`、`UrlConnectionHook`、`FrameIo`、`NodeRegistry` | Android Framework API（无第三方依赖） |
| Android 端侧 Native 加载器 | `agent-native/` | `jvmti_loader.c`：零 PLT、16KB 页对齐 JVMTI 入口与堆实例发现桥接，加载 `aui_agent.dex` 并启动 `AgentEntry` | JVMTI / JNI 标准头文件 |

### 硬性架构约束
- **单向依赖 DAG**：`inspector-protocol` 为最底层且零内部依赖；`inspector-adb` 与 `inspector-source` 相互独立，且均禁止反向依赖 `inspector-app`。
- **状态与视图分离**：`crates/inspector-app/src/views/` 仅承载无状态或轻量渲染函数，禁止在视图层直接调用 `inspector-adb` 子进程或阻塞 I/O；全部状态变更与异步编排统一经 `InspectorApp` 状态子模块驱动。
- **文件体量上限**：生产代码软上限 **600–800 行**，硬评审阈值 **1,000 行**；超过阈值时按职责拆分为子模块，禁止继续向单文件堆叠跨领域逻辑。

## 2. `crates/inspector-app` 内部目录边界

- `src/main.rs`：GPUI 应用初始化、主题配置与主窗口打开。
- `src/state/`（状态与异步编排层）：按职责拆分为 6 个子模块：
  - `mod.rs`：顶层状态结构（`InspectorApp` / `AppScreen` / `PageBadge`）、初始化与根壳 `Render`
  - `session.rs`：设备/进程发现、探针连接、会话快照同步与节点选中/折叠
  - `properties.rs`：属性编辑器构建、热重载、单节点/全量还原与值解析
  - `source.rs`：源码目录/IDE 配置持久化、页面徽标归属计算与 IDE 跳转
  - `events.rs`：后台事件泵（`PageChanged` / `NetworkEvent` / `Disconnected`）与实时 logcat 日志聚合
  - `network.rs`：网络请求环形缓冲（500 条 / 32MB 预算）、采集控制与独立网络窗口生命周期管理
- `src/views/`（界面渲染层）：
  - `theme.rs`：Apple Liquid Glass 设计令牌（深/浅双主题 `GlassThemeMode`/`GlassPalette`）、玻璃材质原语（光泽渐变、内高光投影、悬浮胶囊/分段控件、融合标题栏）与 `gpui-component` 主题同步
  - `setup_guide.rs`：内置 ADB 健康检查门禁与配置说明页（仅校验 `adb` 可用与服务响应）
  - `launcher.rs`：设备列表、可调试进程选择、源码目录/IDE 配置启动页与「环境体检」入口
  - `toolbar.rs`：顶部工具栏（刷新、自动同步、页面跳转徽标、行内进程/IDE/源码切换菜单、一键还原等）
  - `screen_canvas.rs`：设备截屏画布、缩放（`-` / `适应` / `+`）、BGRA 取色器、间距标尺、右键 Hit Stack 弹窗与点击坐标拾取
  - `hierarchy_tree.rs`：多窗口视图树、搜索/筛选 Chips（`Custom`/`Compose`/`0×0`）、面包屑与定位滚动
  - `property_panel.rs`：属性分组展示、`dp | px` 切换、可编辑输入框、数值微调与只读原因标注
  - `spacing_grid.rs`：紧凑 2×2 `padding` / `margin` 盒模型编辑网格
  - `diff_drawer.rs`：可折叠热改 `Diff` 抽屉（XML/Compose 复制与单项/全部还原）
  - `log_panel.rs`：底部可折叠实时 ADB / 崩溃日志抽屉
  - `network_window.rs`：独立「网络请求」窗口（搜索/方法筛选、手风琴 cURL 卡片、点击展开响应 Headers 与 JSON 美化结果、一键复制 cURL 与结果）
- `crates/inspector-source/src/`（源码索引与跳转层）：
  - `lib.rs`：对外导出与编排入口
  - `config.rs`：`SourceConfig` 持久化与 `config.json` 原子写入
  - `index.rs`：并行目录遍历与 XML `@+id` 倒排索引
  - `resolve.rs`：XML / 类 / Compose 文件与行号解析
  - `ide.rs`：跨平台 IDE 自动探测与唤起
- `examples/`：实机端到端验证脚本（`e2e.rs`）；自动化 E2E 测试执行规范见 `docs/e2e-testing.md`。

## 3. 端侧构建、图标与发布产物

| 路径 | 角色 | 说明 |
| --- | --- | --- |
| `assets/agent/aui_agent.dex` | 构建产物（gitignored） | 由 `./scripts/build-agent.sh` 编译生成，通过 `include_bytes!` 嵌入 `inspector-adb` |
| `assets/agent/libaui_loader_{arm64-v8a,armeabi-v7a,x86_64}.so` | 构建产物（gitignored） | 三架构零 PLT / 16KB 页对齐 JVMTI Native 加载器 |
| `assets/icon/{app_icon.png,AppIcon.icns}` | 应用图标资源 | 透明背景超椭圆 macOS 应用图标，随 `.app` bundle 打包 |
| `scripts/build-desktop-app.sh` | 本地应用打包 | 编译并组装 `Android UI Inspector.app` |
| `scripts/build-release-dmg.sh` | 发布包构建 | 生成 `target/release-dist/Android-UI-Inspector-<ver>-macos-arm64.dmg` 与 `SHA256SUMS` |
| `scripts/publish-release.sh` | 本地兜底发版脚本 | 云端 `macos-latest` runner 容量不足时，本地校验 `main` 与 `CHANGELOG.md`、打包并发布 GitHub Release |
| `.github/workflows/release.yml` | 自动发版工作流 | 推 `v*` tag 时校验 `main` 与 `CHANGELOG.md`，自动构建并发布 GitHub Release |
| `~/Library/Application Support/Android-UIInspector/config.json` | 本地配置 | 记录用户选择的 IDE 路径、自定义 `adb` 路径与按包名记忆的本地 Android 源码根目录 |
| `$TMPDIR/android_ui_inspector_stage/` | 宿主机暂存目录 | 按 FNV-1a 内容哈希缓存待 `adb push` 的探针文件 |
| `/data/local/tmp/` → `run-as <pkg> code_cache/` | 设备端部署路径 | 推送至临时目录后原子拷贝至目标 Debug App 的 `code_cache`，不触碰目标 APK |
