- Task-ID: 0007-wp07-liquid-glass-a11y-and-chrome
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 双主题 WCAG 2.1 AA 对比度与设计 Token 收口：拆分 `text_tertiary`（`>= 4.5:1`）与 `text_disabled`；加深 Primary 按钮底色并按按钮语义匹配 `*_hover_bg`/`*_hover_border`；浅色窗底不透明度提至 `0xe4–0xee`（深色同步强化防亮壁纸穿透）；网络搜索命中改为左侧 3px 琥珀条 + URL 关键词局部高亮；收口 `MONO_FONT`（替换全仓 10 处 `"Menlo"`）、`GlassRadius` 阶梯、4 级 `GlassType` 字阶（11/12/13/18px）与 `CanvasOverlayPalette`（带 1px 深色防融色描边），并沉淀离线 WCAG 2.1 对比度自动化单测 | P0 |
| REQ-02 | 工作区顶栏单行瘦身与窄栏/最小窗口响应式防溢出：工作区顶栏锁单行 `h(44)` 禁 `flex_wrap()`，目标胶囊 `Role::Button` 限宽截断并内置状态圆点，`btn-reset-all` 仅脏态显示，`IDE ▾` 迁至二级页面信息条右侧；`spacing_grid` 去 `min_w(140)` 改弹性双列并补脏态高亮与非法输入错误文案；ADB 窗口改 `h_resizable` 弹性分栏且参数表单区加 `max_h` 纵向滚动保护 | P0 |
| REQ-03 | 三窗口 Chrome 统一、共享原语收编与滚动条补齐：抽出 `views/glass_chrome.rs`（`window_titlebar_frame`、`window_status_bar`、`glass_empty_state`、`glass_dropdown_btn`、`glass_segment_item`、`ToastState`）；消除 ADB 窗 96px 双缩进并将 Toast 移入统一底栏；网络窗与 ADB 窗均补齐主题切换按钮与 3s 自动消退 Toast（去除固定态重复提示）；高密度 `Input` 统一 `.small()`；`glass_pill_btn` 补 `justify_center()` 与 `.active()` 按压态并收编散落旁路；为控件树、属性面板、日志/Diff 抽屉、启动页列表、体检页与 ADB 目录/历史/参数表单补齐垂直滚动条 | P0 |
| REQ-04 | 排版细节、语义标识与只读提示修复：修复 JSON 树对象/数组行 `"data" : {` 多余空格 bug；网络请求卡片改 `border_1()` + 轻阴影 + 内嵌玻璃响应区；替换彩色 Emoji（`📌`/`🔍`）与误导性 `⌘`；端侧与桌面侧同步将 `LayoutGravity` `-1` / `0xffffffff` 映射为 `NONE (-1)`；启动页 Release 进程补「只读」徽标并修正计数文案；控件树分隔独立开关与互斥快捷筛选 | P1 |
| REQ-05 | 全量实机桌面 E2E 与最小尺寸视觉/几何验证：在不破坏既有 24 条桌面 E2E 用例前提下，新增 WP-07 专属 E2E 套件验证最小尺寸 `960×640`（主窗）与 `720×480`（ADB 窗）零折行/零溢出/零裁切、跨三窗口主题切换与底栏/Toast 行为、深浅主题与 ADB 窗实机截屏落盘，并通过 `./scripts/build-agent.sh`、`./scripts/e2e.sh` 与 `./scripts/check.sh` 全绿门禁 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `views/theme.rs` WCAG 2.1 自动化单测验证 `GlassPalette::dark()` 与 `GlassPalette::light()` 全部核心前景/背景（含主表面、卡片、底栏、输入框、Primary/Tint 正常及 Hover 态、Canvas 叠加徽标，以及最差深/浅壁纸 alpha 合成）对比度均 `>= 4.5:1`，且源码零散落硬编码 `"Menlo"` | e2e | - |
| AC-02 | REQ-03 | `glass_chrome.rs`、`response_view.rs`、`property_panel.rs` 与 `AgentPureSelfTest` 单元测试通过：验证 3s 自动消退 `ToastState` 代际隔离逻辑、JSON 树格式化无冒号前空格、`LayoutGravity` `-1`/`0xffffffff` 映射为 `NONE (-1)` 且 `./scripts/build-agent.sh` 三架构 `.so` 与 `.dex` 构建干净 | e2e | - |
| AC-03 | REQ-02 | 新增 `tests/wp07-ui-chrome.e2e.ts` 在在线模拟器实测通过：验证主窗最小尺寸 `960×640` 下工作区顶栏严格单行（零折行、高度锁定 44px）、目标胶囊 `Role::Button` 可点击、`btn-reset-all` 净态隐藏脏态出现、`IDE ▾` 位于二级条右侧、`spacing_grid` 窄栏零横向溢出；ADB 窗最小尺寸 `720×480` 下弹性分栏零坍塌、标题栏无 96px 双缩进且底栏 Toast 可见，并落盘实机截图至任务 `evidence/` | e2e | - |
| AC-04 | REQ-04 | `tests/wp07-ui-chrome.e2e.ts` 验证网络窗与 ADB 窗均提供主题切换按钮并跨三窗口实时同步深浅主题、网络窗固定态无重复底栏提示、无彩色 Emoji/误导 `⌘`、启动页切换 Release 显示「只读」徽标与准确计数文案 | e2e | - |
| AC-05 | REQ-05 | 既有全部桌面 E2E 回归套件（`desktop-inspector.e2e.ts`、`network-curl-window.e2e.ts`、`adb-command-center.e2e.ts`、`coverage-gaps.e2e.ts`、`wp02-desktop-fixes.e2e.ts`）在在线模拟器全绿通过 | e2e | - |
| AC-06 | REQ-05 | 全量质量门禁 `./scripts/check-project.sh`（含 LOC 基线、ELF 16KB/零 PLT、TS 反作弊与 `tsc --noEmit`、`AgentPureSelfTest`、`fmt`、`clippy -D warnings`、`cargo test --workspace`）零警告零错误全绿通过 | e2e | - |
