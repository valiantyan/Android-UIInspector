- Task-ID: 0016-wp16-remove-gpui-component-and-rss-diet
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 彻底移除 `gpui-component = "1.1.0"` 与零新增外部 crate：删除 `crates/inspector-app/Cargo.toml` 中的 `gpui-component` 依赖，刷新 `Cargo.lock` 清除 `gpui-component` 及其全部独占传递依赖，移除 `main.rs` 与 `verify_render_isolation.rs` 中的 `gpui_component::init(cx)` 与全部 `gpui_component::Root` 窗体包裹，在 `views/theme.rs` 提供原生 `ThemeState` 全局态并保持三窗口深/浅色 Liquid Glass 同步与双主题 WCAG AA 全绿 | P0 |
| REQ-02 | 原生单行 `TextInput` / `InputState` / `InputEvent` 原语：基于 GPUI 0.3 `EntityInputHandler` / `ElementInputHandler` 在 `crates/inspector-app/src/views/ui/{text_input,text_input_view}.rs` 实现单行文本输入框，完整支持 macOS 中文拼音 IME 组合态（下划线渲染与 UTF-16 范围映射）、UTF-8 字符安全光标/选区/词跳转/鼠标拖拽与双击选词、剪贴板（`Cmd+C/X/V`）、有界撤销/重做栈（`Cmd+Z` / `Shift+Cmd+Z`）、`PressEnter`/`Blur`/`Change` 事件、Placeholder、焦点高亮、`.small()` / `.cleanable(true)` 及完整 AccessKit `Role::TextInput` / `SetValue` 契约 | P0 |
| REQ-03 | 原生水平分栏拖拽器与叠加滚动条原语：在 `crates/inspector-app/src/views/ui/{resizable,scrollbar}.rs` 实现 `h_resizable`/`resizable_panel`（支持 3 栏主工作区与 2 栏 ADB 命令中心平滑拖拽、`col-resize` 光标、最小/最大宽度夹紧、极窄/零宽保护且与 `.cached()` 面板完全兼容）与 `ScrollableElement`/`ScrollbarAxis`/`ScrollbarHandle`（适配 `ScrollHandle`、`UniformListScrollHandle`、`ListState` 的垂直/水平叠加滑块渲染、点击轨道与鼠标拖拽滑块、Dark/Light 主题 Token 且无布局抖动） | P0 |
| REQ-04 | WP-09 `.cached()` 渲染隔离与全量桌面 E2E 零退化：保持 `verify_render_isolation` 实窗 Metal 校验非活跃面板精确 `0.00 ms`（0 次重绘），并在在线 Android 设备（公开演示包 `com.example.inspectordemo` / `.release`）跑通全部 10 套核心桌面 E2E 套件（0 fail / 0 skip / 0 flaky） | P0 |
| REQ-05 | Release 宿主内存压降与体积瘦身核验：在 Release 构建下对在线 Android 设备 + `com.example.inspectordemo` 运行 `tests/release-baseline.e2e.ts` 实测二进制体积、启动页及工作区 `footprint`/RSS，验证较 WP-00 基线（启动页 `96 / 104.6 MB`、工作区 `129–137 / 143.6–144.7 MB`、二进制 `31,976,960 B`）显著瘦身且宿主稳态/剔除 `runtime-shaders` 驱动瞬态池后的基础内存降幅 `>= 25%` | P0 |
| REQ-06 | 离线单测、Shift-Left 变异反证、文档同步与全量 CI 门禁：补齐原生输入框（含中文 IME 组合态、UTF-8 混排、剪贴板、Undo/Redo、事件）、分栏夹紧与滚动条几何单测；完成 `>= 4` 项变异反证；同步更新 `docs/architecture.md` 与 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md`；保持全仓生产文件 `< 1,000` 行、版本号 `3.4.1` 并通过 `CI=true ./scripts/check.sh` 全绿门禁 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-06 | 依赖剥离与架构规范检查通过：`Cargo.toml`/`Cargo.lock` 与全仓源码中 0 处引用 `gpui-component`/`gpui_component`，`Cargo.lock` 净减少 `>= 65` 个包且 0 新增外部 crate，`docs/architecture.md` 与 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 已同步记录原生 GPUI 原语替代方案，`CI=true ./scripts/check-project.sh`（`--locked`）全绿且所有生产文件 `< 1,000` 行 | e2e | - |
| AC-02 | REQ-02, REQ-03, REQ-06 | 原生 UI 原语离线单测全绿：覆盖单行 `TextInput` 中文拼音 IME 组合态（`marked_text_range` → 候选词上屏 `replace_text_in_range` → 取消组合 `unmark_text`）、中英文/Emoji UTF-8 边界光标与选区、复制/剪切/粘贴、有界 Undo/Redo 栈、`PressEnter`/`Blur`/`Change` 事件；分栏拖拽器最小/最大宽度夹紧与零宽/极窄保护；滚动条 thumb 位置与尺寸边界计算；双主题 `GlassPalette` WCAG AA 全绿 | e2e | - |
| AC-03 | REQ-04 | 真实 macOS GPUI Metal 窗口渲染隔离反证通过（`cargo run --locked -p inspector-app --example verify_render_isolation`）：在剥离 `gpui-component::Root` 与使用原生 `h_resizable`/`TextInput`/`Scrollbar` 后，四阶段高频交互期间非活跃 `.cached()` 防火墙面板重绘精确为 `0` / `0.00 ms` | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-04 | 在线 Android 设备（`com.example.inspectordemo` / `.release`）运行全部 10 套核心桌面 E2E 套件（`desktop-inspector`、`wp02-desktop-fixes`、`wp07-ui-chrome`、`wp08-ux-features`、`wp09-render-isolation`、`wp11-registry-and-self-healing`、`wp13-optimistic-overlay`、`network-curl-window`、`adb-command-center`、`coverage-gaps`）100% 回归通过（0 fail / 0 skip / 0 flaky） | e2e | - |
| AC-05 | REQ-05 | Release 构建（`./scripts/build-desktop-app.sh --release`）在在线 Android 设备 + `com.example.inspectordemo` 运行 `tests/release-baseline.e2e.ts` 通过，真实采集 Release 二进制体积、启动页与工作区 `footprint`/RSS，验证较 WP-00 基线二进制与宿主内存显著瘦身（稳态/非驱动瞬态压降 `>= 25%`）且不触碰宿主机真实 `config.json` | e2e | - |
