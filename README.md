# Android UI Inspector

基于 **Rust + GPUI** 与零配置 Android JVMTI 探针的桌面端 Android 页面调试器。无需修改目标 App 源码、无需接入调试 SDK、无需 Root，连接 USB 调试即可实时检视页面层级、热修改控件属性并一键跳转本地源码。

## 界面预览

### 工作区：画布拾取、视图树检视、属性热重载与源码直跳

![Android UI Inspector 工作区](./docs/screenshots/workspace.png)

### 独立网络请求窗口：多行高亮 cURL、吸顶固定分栏与可折叠 JSON 树

![Android UI Inspector 网络请求窗口](./docs/screenshots/network-window.png)

### 启动页：设备热插拔发现、可调试进程筛选与可选源码关联

![Android UI Inspector 启动页](./docs/screenshots/launcher.png)

> 以上截图均基于仓库内置的示例应用 [`sample-app/`](./sample-app)（`com.example.inspectordemo`）实机采集。

## 核心能力

- **Apple Liquid Glass 原生桌面体验**
  - macOS 原生实时窗后毛玻璃（`WindowBackgroundAppearance::Blurred`）与无界透明融合标题栏，统一采用悬浮玻璃胶囊、镜面高光卡片与分段控件。
  - 完整支持「深色液态玻璃 / 浅色液态玻璃」双主题（默认跟随系统外观，支持顶栏一键切换并持久化至本地配置）。
- **零配置自动挂载与安全降级**
  - 适配 **Android 8.0+（API 26+）**、32/64 位进程与工作资料；通过 ADB 发现运行中的 `debuggable` 进程，自动推送并挂载内置 JVMTI 探针（16KB 页对齐 `.so` + 只读 `.dex`），目标 App 无需 `INTERNET` 权限，重复附着复用通道不闪退；启动页内置无线连接（`adb connect host:port`）与「重启 ADB」快捷入口。
  - 遇到 Release 包或低版本设备（API < 26）时，自动启用 `shell` UID 常驻 `app_process` Helper 高速只读检视（受限机型无感回退 `screencap` + `uiautomator`），工作区二级条提供可点击的降级原因常驻入口，且拔线/掉线时主动标记断连。
  - 启动时后台静默检测 `adb` 环境：正常时直接进入启动页，异常时展示内置 ADB 配置引导与健康检查页（支持 Homebrew 命令复制、官方 Platform-Tools 下载页、自定义 `adb` 路径与一键重启 ADB 服务）。
- **多窗口画布拾取与视图树检视**
  - 同步采集 `Activity`、`Fragment`、`Dialog`、`PopupWindow`、`Toast` 及悬浮窗多窗口层级（为浮窗预留保底节点预算，超限截断时在树顶明确提示）。
  - 可拖拽三栏工作区，支持画布点击拾取、右键完整 Hit Stack 重叠控件弹窗（悬停联动画布高亮）、画面缩放（`-` / 实时百分比 / `适应` / `+`）、BGRA 像素取色器、全量边框叠加与选中节点间距标尺（支持同级间距与父子内边距测量，随 `dp | px` 实时切换）。
  - 视图树支持水平/垂直双向滚动、双向悬停高亮、祖先面包屑、精简系统层 / 仅可见开关、多词模糊搜索与 `Custom` / `Compose` / `0×0` 快捷筛选。
- **XML / 自定义 View / Jetpack Compose 属性热重载**
  - 完整展示 `ConstraintLayout`（含 `@id/` 资源名解析）/ `LinearLayout` / `FrameLayout` / `ViewGroup` / `TextView` / `ImageView` / `RecyclerView` / `WebView` 诊断字段，以及 Jetpack Compose `LayoutNode` 层级、`Modifier` 链与 Semantics 文本（`AndroidView` 嵌套自动去重）；只读诊断值支持点击一键复制。
  - 支持 `dp | px` 单位切换、2×2 `Padding / Margin` 网格热改、失焦自动提交与自然单位/短 Hex 解析（如 `16dp`、`48px`、`14sp`、`#FFF`），实时修改宽高、可见性、颜色、文字、字号与位移/缩放/旋转（Compose 安全支持 `GraphicsLayer` 变换热改）；所有改动仅在手机内存生效，内置 `Diff` 抽屉支持 XML（含属性转义与 `scaleType`）/ Compose（含 `Modifier.graphicsLayer`）片段复制、单节点还原与一键全部还原。
- **零配置网络抓包与独立 cURL 查看窗口**
  - 复用现有 JVMTI 探针通道，免手机代理、免装 CA 证书即可在进程内直接捕获目标 Debug App 的 `OkHttp`（Retrofit 等）与 `HttpURLConnection` / `HttpsURLConnection` 明文请求，严格单进程隔离，支持手动「重扫客户端」与已挂载 OkHttp 数量显示。
  - 进入工作区后自动后台静默采集（内存保留最近 500 条，文本/JSON 单条上限 2MB + 32MB 总缓冲预算防 OOM，二进制仅展示类型与大小）；点击顶栏「网络请求」按钮弹出独立窗口并排对照，采用虚拟化列表与 24B `JsonTape` 零拷贝引擎保证数百条记录与大响应顺滑滚动；每条卡片默认紧凑展示 URL、点击 URL 展开完整多行语法高亮 `curl`（展开后仅点顶栏收起防误触）并支持一键复制，点击「查看结果」可展开随视口自适应高度（380～560px）、带双向滚动条且默认全收起的语法高亮 JSON 折叠树（叶子值/错误堆栈/响应头均支持点击一键复制）；支持卡片「固定」停靠顶部可拖拽吸顶分栏（取消高度上限、支持一键「放大 ⤢ / 还原 ⤡」，下方列表保持实时流入且固定项免受环形缓冲淘汰）、URL 模糊搜索高亮定位、「仅失败」快捷筛选、`GET/POST/PUT/PATCH/DELETE` 方法筛选，以及顶栏「导出 ▾」支持按 JSON / TXT / 原生 Excel（`.xlsx`）三种格式将全部 / 仅成功 / 仅失败 / 当前可见请求后台流式导出（精简保留 `method`、`url`、`curl`、请求头与结果 5 项核心信息）并在 Finder 中一键定位。
- **切页自动同步、零插件源码跳转与崩溃日志**
  - 开启自动同步后，手机端切页或弹窗自动防抖刷新快照；内置实时 ADB / 崩溃日志抽屉，支持按级别/Agent 过滤、按当前筛选结果复制与未读错误提醒。
  - 按包名可选关联本地 Android 源码目录（本地只读并行 XML `@+id` 与惰性 `.kt` `testTag` 倒排索引，支持 Compose 祖先回溯，自动拦截根目录与系统/家目录误扫），点击控件、`OnClick` 或顶部 `Activity / Fragment` 徽标直接唤起 Android Studio / IntelliJ IDEA / VS Code / Cursor / Windsurf / Trae / Antigravity / Zed 定位对应文件与行号。
- **独立 ADB 命令中心（全量 ADB 命令集成）**
  - 启动页与工作区工具栏均可一键打开独立「ADB 命令」窗口，采用**书本式侧边彩色书签索引 + 单章翻页**布局：默认聚焦 10 条「高频常用」命令，覆盖 8 大章节共 66 条官方 `adb` 全量子命令与高频 `adb shell` 调试命令（连接/无线配对、APK 安装卸载、文件推送拉取、端口正反向转发、`am`/`pm`/`dumpsys`/`wm`/`input`/`settings`/`screencap`/`screenrecord`/`bugreport`、`reboot`/`root`/`remount`/`sideload` 等），支持跨章节多词 AND 检索、控制台关键词过滤与单行点击复制、原始 ADB 命令栏兜底与一键拉起系统交互式终端。
  - 支持目标设备自动跟随/切换与离线设备级命令防护、当前 App 包名预填、截屏默认保存至 `~/Downloads` 并支持「在 Finder 中显示」、原生文件/目录选择器、实时流式输出与一键中止、高危命令二次确认、会话历史回填重跑，以及内置命令一键 `☆/★` 星标与自定义命令双收藏持久化至 `config.json`。

## 安装使用（macOS Apple Silicon / arm64）

1. 前往 [GitHub Releases](https://github.com/valiantyan/Android-UIInspector/releases) 下载最新安装包 `Android-UI-Inspector-<version>-macos-arm64.dmg`，双击挂载后将 **Android UI Inspector.app** 拖入 **Applications（应用程序）**。
2. 当前发行包采用 ad-hoc 本地签名，首次从浏览器下载打开若触发 macOS Gatekeeper 提示「无法验证开发者 / 已损坏」，请在终端执行一次：
   ```bash
   xattr -cr "/Applications/Android UI Inspector.app"
   ```
3. 启动前请确保本机已安装 Android Platform-Tools（`adb`）并在手机端开启 USB 调试（未安装时应用会自动弹出内置配置引导）。

## 常用快捷键

| 快捷键（macOS / Windows & Linux） | 功能 |
| --- | --- |
| `⌘R` / `Ctrl+R` | 刷新页面快照 / 重新扫描设备 / 重新检测 ADB 环境 |
| `⌘F` / `Ctrl+F` | 聚焦当前窗口搜索框（主窗视图树 / 网络窗 URL 搜索 / ADB 窗命令搜索） |
| `⌘G` / `Shift+⌘G`（`Ctrl+G`） | 循环定位搜索命中节点（主窗视图树 / 网络窗 URL 匹配） |
| `Enter` / `Shift+Enter` | 提交属性编辑或运行 ADB 命令 / 主树定位首条搜索结果 / 网络窗跳转下一条或上一条匹配 |
| `↑` / `↓` / `←` / `→` | 遍历及展开/折叠视图树节点 |
| `Esc` | 退出吸色器 / 关闭浮层或抽屉 / 清空搜索与筛选 / 撤销编辑焦点 |
| `⌘W` / `Ctrl+W` | 关闭当前独立子窗口（网络请求窗 / ADB 命令窗） |

## 本地构建与示例体验

```bash
# 1. 编译端侧零配置探针（需本地 Android SDK/NDK 与 JDK / Android Studio JBR）
./scripts/build-agent.sh

# 2. 运行全量质量门禁（脚本语法、探针校验、rustfmt、Clippy 与单元测试）
./scripts/check.sh

# 3. 启动 Rust + GPUI 桌面应用
cargo run -p inspector-app

# 4. 可选：编译并安装仓库内置的示例调试 App（com.example.inspectordemo）
./scripts/build-sample-app.sh
adb install -r target/sample-app/inspector-demo-debug.apk

# 5. 构建 macOS arm64 DMG 发布包与 SHA256SUMS（云端发版 runner 排队失败时亦可用 ./scripts/publish-release.sh 本地兜底发布）
./scripts/build-release-dmg.sh
```

## 文档与版本记录

- **更新日志**：[CHANGELOG.md](./CHANGELOG.md)
- **架构与核心不变量**：[docs/architecture.md](./docs/architecture.md) · [docs/invariants.md](./docs/invariants.md)
- **研发流程、发版与测试规范**：[docs/workflow.md](./docs/workflow.md) · [docs/e2e-testing.md](./docs/e2e-testing.md) · [docs/acceptance-checklist.md](./docs/acceptance-checklist.md) · [AGENTS.md](./AGENTS.md)

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。
