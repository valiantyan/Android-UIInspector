- Task-ID: 0007-wp07-liquid-glass-a11y-and-chrome

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 重构 `theme.rs` 调色板与设计 Token：拆分 `text_tertiary`/`text_disabled`，加深 Primary 底色并新增按语义匹配的 `*_hover_bg`/`*_hover_border`，提高浅色/深色窗底不透明度防壁纸穿透，导出 `MONO_FONT`、`GlassRadius`、`GlassType` 与 `CanvasOverlayPalette`，补齐 `glass_pill_btn` `justify_center()` 与 `.active()` 态，编写 WCAG 2.1 相对亮度与 alpha 合成对比度自动化单测 | `crates/inspector-app/src/views/theme.rs` |
| TASK-02 | REQ-03 | 新建 `views/glass_chrome.rs` 抽出跨窗口共享原语（`window_titlebar_frame`、`window_status_bar`、`glass_empty_state`、`glass_dropdown_btn`、`glass_segment_item`、`glass_icon_btn`、`ToastState` / `ToastTone` 3s 自动消退状态机及单测），并在 `views/mod.rs` 导出 | `crates/inspector-app/src/views/glass_chrome.rs`, `crates/inspector-app/src/views/mod.rs` |
| TASK-03 | REQ-02 | 改造工作区顶栏、间距网格与主窗底栏：`toolbar.rs` 锁单行 `h(44)` 禁 `flex_wrap()`、目标胶囊改 `Role::Button` 限宽截断并内置状态圆点、`btn-reset-all` 仅脏态出现、`IDE ▾` 迁至二级条右侧、`workspace-mode-badge` 置二级条左侧；`spacing_grid.rs` 改弹性双列去 `min_w(140)` 统一 `.small()` 并补脏态高亮与非法错误文案；`state/mod.rs` 接入 `window_status_bar` | `crates/inspector-app/src/views/toolbar.rs`, `crates/inspector-app/src/views/spacing_grid.rs`, `crates/inspector-app/src/state/mod.rs` |
| TASK-04 | REQ-02, REQ-03, REQ-04 | 统一三窗口 Chrome、滚动条与排版细节：改造 `adb_window/{mod,catalog_pane,runner_pane}.rs`（`h_resizable`、单缩进 `window_titlebar_frame`、统一底栏 3s Toast、主题切换、表单 `max_h` 滚动、去 `⌘`、动态命令数、目录/历史滚动条）；改造 `network_window/{mod,request_card,response_view,store,export}.rs`（单行顶栏 + 主题切换、统一底栏 3s Toast 去固定重复提示、左侧 3px 琥珀条 + URL 局部高亮、`border_1`+阴影+内嵌玻璃响应区、修 JSON 树 `"data" : {` 空格 bug、去彩色 Emoji）；为 `hierarchy_tree.rs`、`property_panel.rs`、`log_panel.rs`、`diff_drawer.rs`、`launcher.rs`、`setup_guide.rs` 补齐垂直滚动条、统一 `.small()` 与共享原语、替换全部硬编码 `"Menlo"`、应用 `CanvasOverlayPalette` 1px 深色描边、启动页 Release 补「只读」徽标与准确计数 | `crates/inspector-app/src/views/{adb_window,network_window,hierarchy_tree,property_panel,screen_canvas,log_panel,diff_drawer,launcher,setup_guide}*.rs` |
| TASK-05 | REQ-04 | 修复 `LayoutGravity` `-1`/`0xffffffff` 映射为 `NONE (-1)`（端侧 `ViewInspector.java` + 桌面侧 `property_panel.rs` 防御映射），补齐 `AgentPureSelfTest.java` 与 Rust 单元测试，运行 `./scripts/build-agent.sh` 重建并验证探针产物 | `agent-android/src/dev/aui/agent/ViewInspector.java`, `agent-android/test/AgentPureSelfTest.java`, `crates/inspector-app/src/views/property_panel.rs`, `assets/agent/aui_agent.dex` |
| TASK-06 | REQ-05 | 同步 `tests/network-curl-window.e2e.ts` 去除 `🔍` 后的匹配状态正则，新增 `tests/wp07-ui-chrome.e2e.ts` 实测最小尺寸 `960×640` / `720×480` 布局、跨三窗口主题切换、底栏与 Toast、Release 只读徽标并落盘实机截图；执行 Shift-Left 变异反证、全套 E2E、`./scripts/e2e.sh` 与 `./scripts/check.sh` 闭环验收 | `tests/network-curl-window.e2e.ts`, `tests/wp07-ui-chrome.e2e.ts`, `docs/tasks/0007-wp07-liquid-glass-a11y-and-chrome/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（不引入新领域实体）
- 是否需要新增或替换 `docs/adr/`：否（完全遵循现有 ADR-0005 独立窗口隔离与既有架构分层）
- 是否触及 `docs/invariants.md`：是（遵守第 1 节零阻塞与第 6 节滚动流畅度及有界缓存不变量，不引入每帧深拷贝或主线程 I/O）

## 风险与回滚方案

- **主要风险**：
  1. 顶栏元素重排或去 Emoji 可能影响既有 24 条桌面 E2E 的 `testId` / `aria_label` 定位；通过逐项核对 `tests/*.e2e.ts` 契约并全量跑通 5 个既有套件兜底。
  2. 新增 `glass_chrome.rs` 与视图改造需避免任何文件触及 `check-project.sh` 生产 LOC 基线（尤其 `property_panel.rs`、`adb_window/mod.rs`、`network_window/mod.rs`、`runner_pane.rs`）；通过将共享原语抽入 `glass_chrome.rs` 反而降低热点文件行数。
  3. 修改 `ViewInspector.java` 需重跑 `./scripts/build-agent.sh` 同步更新 `assets/agent/aui_agent.dex`。
- **回滚方案**：所有改动集中在独立特性分支 `feat/wp07-liquid-glass-a11y-and-chrome`，如任一验收项不通过可通过 `git checkout` / `git revert` 按文件精确回滚至基线 `f6177f7`。
