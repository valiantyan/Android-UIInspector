- Task-ID: 0016-wp16-remove-gpui-component-and-rss-diet
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 当前 `crates/inspector-app` 仅使用 `gpui-component = "1.1.0"` 的 4 项轻量原语（单行输入框 `Input`/`InputState`/`InputEvent`、水平分栏 `h_resizable`/`resizable_panel`、叠加滚动条 `ScrollableElement`/`ScrollbarAxis` 及 `Theme`/`Root` 外壳），却被迫引入 75+ 个独占传递依赖（含 `gpui-base`、`lsp-types`、`html5ever`、`ropey`、`tree-sitter` 生态、图标资源与全局表等）及启动期 17 处子模块 `init()`，显著放大 Release 二进制体积（WP-00 基线 `31,976,960` 字节）与宿主基础 RSS / `footprint`（WP-00 Release 基线：启动页 `96 MB / 104.6 MB`，工作区 `129–137 MB / 143.6–144.7 MB`）。
- 彻底剥离 `gpui-component 1.1.0`、改用轻量原生 GPUI 0.3 原语实现，在保持双主题 Liquid Glass 视觉质感、WCAG AA 对比度、中文拼音 IME 组合态、WP-09 `.cached()` 渲染隔离与全量桌面 E2E 零退化的前提下，可同时实现依赖瘦身、启动/二进制减重与宿主基础内存压降（目标较 WP-00 基线降低 `>= 25%`）。

## 目标定义

- 从 `crates/inspector-app/Cargo.toml` 与 `Cargo.lock` 中彻底移除 `gpui-component 1.1.0`（0 新增外部 crate），以 `crates/inspector-app/src/views/ui/` 轻量原生 GPUI 0.3 原语（单行 `TextInput`/`InputState`/`InputEvent`、水平分栏 `h_resizable`/`resizable_panel`、叠加滚动条 `ScrollableElement`/`ScrollbarAxis`）及 `views/theme.rs` 原生 `ThemeMode` 全局态替代全部 20 处引用，保证中文 IME 组合态、WP-09 `.cached()` `0.00 ms` 渲染防火墙与全套桌面 E2E 100% 回归通过，且 Release 实测宿主 `footprint`/RSS 较 WP-00 基线下降 `>= 25%`。

## 已确认决策

- **0 新增外部 crate**：全部 4 项原生原语仅基于工作区既有依赖（`gpui 0.3.0` 与 Rust 标准库）实现，刷新 `Cargo.lock` 后确认 `gpui-component` 及其独占传递依赖彻底清除且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿。
- **模块化拆分严守 `< 1,000` 行红线**：原生 UI 原语拆分至 `crates/inspector-app/src/views/ui/{mod,text_input,text_input_view,resizable,scrollbar}.rs`，全仓生产文件保持 `< 1,000` 行，0 新增 LOC 豁免。
- **原生单行输入框完整 IME 与无障碍契约**：基于 GPUI 0.3 `EntityInputHandler` / `ElementInputHandler` 实现完整 macOS 中文拼音 IME 组合态（下划线渲染、`marked_text_range`/`replace_and_mark_text_in_range`/`unmark_text`/`replace_text_in_range`/`bounds_for_range`/`character_index_for_point`）、UTF-8 安全光标/选区/词跳转/剪贴板/有界 Undo-Redo、`.small()` / `.cleanable(true)`，并暴露 `Role::TextInput`、`aria_placeholder`、`aria_label`、`aria_value` 与 `AccessibleAction::{Focus, SetValue}`，保证全部桌面 E2E 的 `getByRole('textbox', ...)`、`.fill()`、键盘快捷键与 `PressEnter`/`Blur`/`Change` 100% 兼容。
- **零侵入真机实测与隐私红线**：全部 Release RSS/`footprint` 与桌面 E2E 证据严格仅使用公开演示包 `com.example.inspectordemo` / `com.example.inspectordemo.release`，不写入任何外部私有包名。
- **版本与分支纪律**：保持版本号 `3.4.1`，仅在特性分支 `refactor/phase6b-remove-gpui-component` 上提交，不碰 `main`、不打 Tag，且严禁修改 12 个 `AgentScaffold` 上游锁定脚本。

## 范围边界与 Non-Goals

- **不做**多行代码编辑器、富文本/语法高亮编辑器或自定义弹窗框架（仅覆盖项目实际使用的单行输入、水平分栏、叠加滚动条与主题全局态）。
- **不牺牲** macOS Retina 清晰度、双主题 Liquid Glass 质感、WCAG 2.1 AA 对比度或 WP-09 `.cached()` 渲染防火墙来换取虚假内存指标。
- **不修改** Android 端侧探针（`agent-android/`、`agent-native/`）及 `AgentScaffold` 上游锁定脚本。

## 待决问题

- 无。
