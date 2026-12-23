# Android UI Inspector (Rust + GPUI)

基于 **Rust + GPUI** 的桌面端 Android 页面调试器（类 CodeLocator，对目标 Debug App **零代码侵入**）。

## 核心能力
- **零配置自动挂载（Android 8.0+ / API 26–36）**：通过 ADB 发现运行中的 `debuggable` 进程，自动推送并挂载内置 JVMTI 探针（API 26+ 零 PLT / 16KB 页对齐 `.so` + 只读 `.dex`），兼容 Android 8–16、32/64 位进程与工作资料，无需修改目标 App 代码或 Root，无需 `INTERNET` 权限。
- **内置 ADB 健康检查与配置引导**：端侧探针已随应用内嵌，运行期仅依赖本机 `adb`；启动时后台静默检测 `adb version` 与 `adb devices`，正常时零打扰直进启动页（右上角留「环境体检」入口），异常时进入配置引导页（Homebrew 命令复制、官方 Platform-Tools 下载页、手动指定/清除 `adb` 路径与重新检测）。
- **全窗口层级与画布检视**：同步查看 `Activity`、`Fragment`、`Dialog`、`PopupWindow`、`Toast` 及悬浮窗视图树；支持可拖拽三栏布局、画面缩放（`-` / `适应` / `+`）、BGRA 像素取色器、间距标尺、右键 Hit Stack 弹窗、双向树↔画布悬停、祖先面包屑及快捷筛选（`Custom` / `Compose` / `0×0`）。
- **XML / 自定义 View / Compose / 容器诊断**：
  - XML View & 自定义 View：补齐 `ConstraintLayout` / `LinearLayout` / `FrameLayout` / `ViewGroup` / `TextView` / `ImageView` / `elevation` / 交互标志、`RecyclerView` 与 `WebView` 诊断信息；支持 `dp | px` 单位切换、2×2 间距网格、`Diff` 变更抽屉（XML/Compose 复制与单项/全部还原），热改仅在手机内存中生效。
  - Jetpack Compose：反射采集 `LayoutNode` 层级、`Modifier` 链与 Semantics 文本（支持 `AndroidView` 嵌套去重）；安全支持 `GraphicsLayer` 变换热改，不可变私有状态明确标只读。
- **切页自动刷新与日志**：支持 `SetAutoSync` 与脏节点局部同步；内置实时 ADB / 崩溃日志抽屉（按级别/Agent 过滤、自动滚动与堆栈跳转）。
- **零插件跳转源码**：按包名记住本地 Android 源码目录（并行构建与倒排索引），自动定位 XML 布局、Activity/Fragment/自定义 View 类及 Compose 文件行号，直连唤起 Android Studio / IntelliJ IDEA / VS Code / Cursor / Zed；支持 `adb track-devices` 热插拔与纯 ADB 只读降级（API < 26 或 Release 包）。

## 常用快捷键
- `⌘R` / `Ctrl+R`：刷新快照 / 重新扫描设备 / 重新检测 ADB 环境
- `⌘F` / `Ctrl+F`：聚焦视图树搜索框（支持多词、资源 ID、类名、文案与 `source_layout_res`）
- `⌘G` / `Shift+⌘G`（Windows/Linux 用 `Ctrl+G`）：循环切换搜索命中节点
- `↑` / `↓` / `←` / `→`：遍历与展开/折叠视图树节点；`Esc` 关闭弹层或清空搜索

## 安装使用（macOS Apple Silicon / arm64）

1. 前往 [Releases](https://github.com/valiantyan/Android-UIInspector/releases) 下载 `Android-UI-Inspector-1.0.1-macos-arm64.dmg`，双击挂载后将 `Android UI Inspector.app` 拖入 `Applications`（应用程序）。
2. 当前版本使用 ad-hoc 本地签名，首次从浏览器下载打开若触发 Gatekeeper 提示「无法验证开发者 / 已损坏」，请在终端执行一次：
   ```bash
   xattr -cr "/Applications/Android UI Inspector.app"
   ```
3. 需本机已安装 Android `adb`（Platform-Tools）并在手机端开启 USB 调试（未安装时启动应用会弹出内置配置引导）。

## 构建与运行

```bash
# 1. 编译端侧零配置探针（需本地 Android SDK/NDK 与 JDK/Android Studio JBR）
./scripts/build-agent.sh

# 2. 运行质量门禁（脚本语法、探针校验、fmt、Clippy 与单元测试）
./scripts/check.sh

# 3. 启动 Rust + GPUI 桌面应用
cargo run -p inspector-app

# 4. 构建 macOS arm64 DMG 发布包与 SHA256SUMS
./scripts/build-release-dmg.sh
```

## 文档与版本记录
- **更新日志**：[CHANGELOG.md](./CHANGELOG.md)
- **架构与不变量**：[docs/architecture.md](./docs/architecture.md) · [docs/invariants.md](./docs/invariants.md)
- **研发流程与验收**：[docs/workflow.md](./docs/workflow.md) · [docs/e2e-testing.md](./docs/e2e-testing.md) · [docs/acceptance-checklist.md](./docs/acceptance-checklist.md) · [AGENTS.md](./AGENTS.md)

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。
