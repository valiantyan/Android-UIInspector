# Android UI Inspector (Rust + GPUI)

基于 **Rust + GPUI** 的桌面端 Android 页面调试器（类 CodeLocator，对目标 Debug App **零代码侵入**）。

## 核心能力
- **零配置自动挂载（Android 8.0+ / API 26–36）**：通过 ADB 发现运行中的 `debuggable` 进程，自动推送并挂载内置 JVMTI 探针（API 26+ 零 PLT / 16KB 页对齐 `.so` + 只读 `.dex`），兼容 Android 8–16、32/64 位进程与工作资料，无需修改目标 App 代码或 Root，无需 `INTERNET` 权限。
- **全窗口层级**：同步查看 `Activity`、`Fragment`、`Dialog`、`PopupWindow`、`Toast` 多窗口视图树，支持画面点击拾取（按窗口 Z-order 顶层优先）。
- **XML / 自定义 View / Compose**：
  - XML View & 自定义 View（反射扫描 getter/setter）：实时热修改宽高、padding/margin、背景色、文字色、字号、缩放、旋转、位移等，仅在手机内存中生效（不改源码），支持单节点与一键全部还原；控件 ID 只读。
  - Jetpack Compose：完整反射采集 `LayoutNode` 层级、Semantics 文本与 Debug 源码行号；安全支持 `GraphicsLayer` 变换热改，不可变私有状态明确标只读。
- **切页自动刷新**：端侧监听 Activity 生命周期与窗口变化，防抖推送事件自动刷新桌面端画面与树。
- **零插件跳转源码**：按包名记住本地 Android 源码目录，自动索引 XML 布局（`View.getSourceLayoutResId` + `@+id/`）、Activity/Fragment/自定义 View 类及 Compose 文件行号，直连唤起 Android Studio / Zed / VS Code。
- **纯 ADB 只读降级**：连接 Release 包或受限 ROM 时自动降级为 `screencap` + `uiautomator` 只读查看。

## 安装使用（macOS Apple Silicon / arm64）

1. 前往 [Releases](https://github.com/valiantyan/Android-UIInspector/releases) 下载 `Android-UI-Inspector-1.0.0-macos-arm64.dmg`，双击挂载后将 `Android UI Inspector.app` 拖入 `Applications`（应用程序）。
2. 当前版本使用 ad-hoc 本地签名，首次从浏览器下载打开若触发 Gatekeeper 提示「无法验证开发者 / 已损坏」，请在终端执行一次：
   ```bash
   xattr -cr "/Applications/Android UI Inspector.app"
   ```
3. 需本机已安装 Android `adb`（Platform-Tools）并在手机端开启 USB 调试。

## 构建与运行

```bash
# 1. 编译端侧零配置探针（约 2 秒，需本地 Android SDK/NDK 与 JDK/Android Studio JBR）
./scripts/build-agent.sh

# 2. 运行质量门禁（格式、Clippy 与单元测试）
./scripts/check.sh

# 3. 启动 Rust + GPUI 桌面应用
cargo run -p inspector-app
```

## 工程规范与协作流程

- **架构与不变量**：详见 [docs/architecture.md](./docs/architecture.md) 与 [docs/invariants.md](./docs/invariants.md)。
- **Issue → PR 工作流**：所有 Bug 修复、自动化 E2E 发现的缺陷与新需求均先在 GitHub 创建 Issue，在特性分支完成修复并跑通 `./scripts/check.sh` 与 E2E 验证后提交 PR（关联 `Closes #<id>`），等待 CI 全绿后合入 `main`。详见 [docs/workflow.md](./docs/workflow.md)、[docs/e2e-testing.md](./docs/e2e-testing.md) 与 [AGENTS.md](./AGENTS.md)。

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。

