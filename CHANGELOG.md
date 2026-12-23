# Changelog

本项目重要变更均记录于此文件；每个正式发布的 `v*` 标签须在下方拥有对应的 `## vX.Y.Z` 章节。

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
