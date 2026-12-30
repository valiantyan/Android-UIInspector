- Task-ID: 0007-wp07-liquid-glass-a11y-and-chrome
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 在全维度视觉与交互审计中，Apple Liquid Glass 双主题与三窗口桌面界面存在以下系统性缺陷：
  1. **双主题对比度系统性跌破 WCAG AA（4.5:1）**：`text_tertiary` 在深/浅表面仅 2.58–3.37:1；Primary 按钮白字仅 2.63–3.32:1；`Tint*` 按钮复用 `*_soft_border` 作 hover 背景且硬编码蓝色 hover 边框导致高危红按钮出现「红底蓝边」；浅色模式窗底 77% 透明度在深壁纸穿透下全部语义色跌破 4.0:1；网络搜索命中卡片三层叠加 `amber_soft_*` 使语法色跌至 2.44–2.79:1；画布高亮/标尺缺少深色防融色描边；10 处硬编码 `"Menlo"`、圆角与字阶未收口。
  2. **工作区顶栏折行与窄栏/最小窗口溢出坍塌**：工作区顶栏允许 `flex_wrap()` 且默认宽即超载折行破坏 macOS 交通灯单行基线，目标进程胶囊无截断且错误标注 `Role::Label`，`IDE ▾` 与非脏态「还原全部热改」挤占顶栏；`spacing_grid` 两列硬写 `min_w(140)` 在 280px 属性窄栏下横向裁切且缺未提交脏态高亮与非法输入文案；ADB 命令中心左栏写死 `336px` 不可调整且参数表单缺纵向滚动上限，在 `720×480` 最小尺寸下挤压控制台。
  3. **三窗口 Chrome 割裂、原语旁路与排版细节缺陷**：ADB 窗口标题栏存在 `96px` 双重左缩进且缺统一底栏（Toast 插入表单引起跳动）；网络窗与 ADB 窗缺主题切换按钮且 Toast 永不自动消退（固定态顶栏蓝横幅与底栏绿 Toast 重复）；高密度输入框未统一 `.small()`；`glass_pill_btn` 缺 `justify_center()` 与 `.active()` 按压反馈；核心滚动区（控件树、属性面板、日志抽屉、Diff 抽屉、启动页、ADB 目录/历史）缺失滚动条；JSON 树对象/数组因 `.gap_1()` 渲染出 `"data" : {` 错位空格；网络请求卡使用 `border_2` 无阴影且贴边黑底响应区割裂；界面残留彩色 Emoji（`📌`/`🔍`）与误导性 `⌘`；`LayoutGravity` `-1` 裸显 `0xffffffff`；启动页 Release 进程缺「只读」徽标且计数文案失真。

## 目标定义

- 完整交付 WP-07（Apple Liquid Glass 双主题 WCAG AA 修复、顶栏瘦身与跨窗口设计统一）：
  1. 升级 `GlassPalette::dark()` / `light()`、Token 阶梯与 `CanvasOverlayPalette`，以自动化单测严格保障全核心前景/背景（含深浅壁纸最差合成）达到 WCAG 2.1 AA（`>= 4.5:1`）。
  2. 将工作区顶栏锁定为单行 `44px`、重构 `spacing_grid` 与 ADB 窗口为响应式弹性防溢出布局，并在最小尺寸 `960×640`（主窗）与 `720×480`（ADB 窗）完成实机截屏与几何验证。
  3. 抽出跨三窗口共享 Chrome 与交互原语（`views/glass_chrome.rs`），统一标题栏、底栏、3s 自动消退 Toast、主题切换、滚动条挂载、JSON 树排版、网络卡层次、去彩色 Emoji / 误导 `⌘`、`LayoutGravity` `NONE (-1)` 映射与启动页 Release 只读标识，且不破坏既有全部 24 条桌面 E2E 用例。

## 已确认决策

- 经维护者 `@valiantyan` 按总计划 WP-07 范围预先批准执行，直接推进至实现与实机 E2E 验收闭环。
- 严格遵守 `AgentScaffold` 零魔改红线：不触碰 12 个锁定脚本/模板，不手改 `05-e2e-report.md`，不将 `verify: e2e` 降级为 `manual`。
- 不升级应用版本号（保持 `v3.4.1`），零新增 crate 依赖，零外部私有包名，所有 Rust 生产文件严守 `scripts/check-project.sh` LOC 基线。
- 同步修复端侧 `ViewInspector.formatGravity(-1)` 与桌面端 `property_panel.rs` 展示映射，并通过 `./scripts/build-agent.sh` 重新编译验证探针产物。
- 移除网络窗 `🔍` 彩色 Emoji 时同步更新 `tests/network-curl-window.e2e.ts` 中 4 处匹配徽标正则以保持严格契约一致（不放宽断言）。

## 范围边界与 Non-Goals

- 不包含 WP-08 的独立窗口快捷键扩展、Blur 自动提交或 Compose 源码索引重构。
- 不包含 WP-09 的 `.cached()` 渲染防火墙重构与大规模状态拆分。
- 保留 `target/debug` 本地编译缓存，不执行 `cargo clean` 或非必要 Release 构建。

## 待决问题

- 无
