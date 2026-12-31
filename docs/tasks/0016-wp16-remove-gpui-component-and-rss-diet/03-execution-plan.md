- Task-ID: 0016-wp16-remove-gpui-component-and-rss-diet

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 剥离 `gpui-component` 依赖与全局外壳：移除 `crates/inspector-app/Cargo.toml` 中的 `gpui-component = "1.1.0"`；在 `views/theme.rs` 提供轻量原生 `ThemeState` Global 与 `apply_gpui_theme`/`current_theme_mode`；移除 `main.rs`、`state/network.rs`、`state/adb_commands.rs`、`state/mod.rs`、`examples/verify_render_isolation.rs` 中的 `gpui_component::init(cx)` 与 `Root` 包裹 | `crates/inspector-app/Cargo.toml`, `Cargo.lock`, `crates/inspector-app/src/main.rs`, `crates/inspector-app/src/views/theme.rs`, `crates/inspector-app/src/state/{mod,network,adb_commands}.rs`, `crates/inspector-app/examples/verify_render_isolation.rs` |
| TASK-02 | REQ-02, REQ-06 | 实现原生单行输入框模块（纯逻辑 `TextBuffer` + GPUI 0.3 `InputState`/`Input`/`EntityInputHandler`/`TextInputElement`）：支持 macOS 中文拼音 IME 组合下划线与 UTF-16 映射、UTF-8 字符安全光标/选区/词跳转、鼠标点击/拖拽/双击/三击、剪贴板、有界 Undo/Redo 栈、`PressEnter`/`Blur`/`Change`、`.small()` / `.cleanable(true)` 与 AccessKit `Role::TextInput`/`SetValue`，并补齐全面离线单测 | `crates/inspector-app/src/views/ui/{mod,text_input,text_input_view}.rs`, `crates/inspector-app/src/views/mod.rs` |
| TASK-03 | REQ-03, REQ-06 | 实现原生水平分栏拖拽器 `h_resizable`/`resizable_panel` 与轻量叠加滚动条 `ScrollableElement`/`ScrollbarAxis`/`ScrollbarHandle`（统一支持 `ScrollHandle`、`UniformListScrollHandle`、`ListState`、点击轨道与拖拽滑块、零布局抖动与双主题适配），补齐宽度夹紧与 thumb 几何单测，并将全仓 20 处视图与状态调用迁移至 `crate::views::ui::*` | `crates/inspector-app/src/views/ui/{resizable,scrollbar}.rs`, `crates/inspector-app/src/state/{mod,properties,stores}.rs`, `crates/inspector-app/src/views/{hierarchy_tree,launcher,property_panel,property_row,spacing_grid,diff_drawer,log_panel,setup_guide}.rs`, `crates/inspector-app/src/views/network_window/{mod,response_view}.rs`, `crates/inspector-app/src/views/adb_window/{mod,catalog_pane,runner_pane}.rs` |
| TASK-04 | REQ-04, REQ-05 | 实证性能与内存验收：运行 `verify_render_isolation` 核验 `.cached()` `0.00 ms` 隔离；执行 `./scripts/build-desktop-app.sh --release` 并在真机 `PFGM00` 跑 `tests/release-baseline.e2e.ts` 实测二进制体积与 `footprint`/RSS（若距 `>= 25%` 目标尚有缺口，基于真实 `vmmap`/`footprint` 诊断做非破坏性空闲内存优化）；在真机跑通全部 10 套核心桌面 E2E 套件 | `tests/*.e2e.ts`, `crates/inspector-app/src/`（按实测诊断） |
| TASK-05 | REQ-06 | 执行 `>= 4` 项 Shift-Left 变异反证（破坏 IME 组合提交、破坏 Undo 栈、破坏 UTF-8 选区删除、破坏分栏最小宽度夹紧 → 验证单测红灯拦截 → 干净还原）；更新 `docs/architecture.md` 与 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md`；冻结 `04-acceptance.md`、编写 `e2e-plan.json`，跑通 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh` 全绿门禁 | `docs/architecture.md`, `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md`, `docs/tasks/0016-wp16-remove-gpui-component-and-rss-diet/{04-acceptance.md,e2e-plan.json,05-e2e-report.md}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（不引入新领域词汇，对外协议与业务模型保持不变）。
- 是否需要新增或替换 `docs/adr/`：否，增量更新 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 记录已剥离 `gpui-component 1.1.0` 并改用轻量原生 GPUI 原语。
- 是否触及 `docs/invariants.md`：严格遵守第 1 节（主线程零阻塞）与第 6 节（渲染流畅度、有界 Undo 历史栈与零内存泄漏），不新增或放宽任何不变量。

## 风险与回滚方案

- **风险 1（macOS 中文拼音 IME 或快捷键冒泡冲突）**：`Enter`/`Escape`/`Down` 在 `tree_search_input`、`wireless_connect_input`、属性编辑器与独立窗口中承担不同职责。应对：精准区分 `EntityInputHandler` 组合态拦截与非组合态编辑键，保持 `Enter`/`Escape`/`Down`/`Up` 冒泡契约与既有窗口级 `handle_key_down` 一致，并用离线 IME 单测 + 全量 10 套桌面 E2E 回归锁定。
- **风险 2（AccessKit `getByRole('textbox', ...)` 与 `.fill()` 兼容）**：桌面 E2E 通过无障碍树定位与填充输入框。应对：在原生 `Input` 完整暴露 `Role::TextInput`、`aria_placeholder`、`aria_label`、`aria_value`、`AccessibleAction::Focus` 与 `AccessibleAction::SetValue`。
- **风险 3（Release RSS 降幅排查）**：若仅剥离 `gpui-component` 后 `footprint`/RSS 降幅接近但略低于 25%，利用 macOS `footprint`/`vmmap` 定位真实物理页大户做针对性瘦身（不牺牲 Retina 与 Liquid Glass 质感）。
- **回滚方案**：本工作包独立在特性分支 `refactor/phase6b-remove-gpui-component` 交付，如遇不可解决回归可直接回退本分支提交恢复至 `38c268e`。
