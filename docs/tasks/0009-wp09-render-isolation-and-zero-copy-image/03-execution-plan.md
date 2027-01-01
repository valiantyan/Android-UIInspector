- Task-ID: 0009-wp09-render-isolation-and-zero-copy-image

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-05 | 在 `crates/inspector-adb` 引入 `pub type WakeCallback = Arc<dyn Fn() + Send + Sync>` 并为 `watch_device_changes_with_wake`、`InspectorSession::connect_auto_with_wake`、`LogcatWatcher::start_with_wake` 注入直达唤醒回调（保留既有签名向后兼容），在 `state/events.rs` 彻底删除 3 条 `bridge_with_wake` 转发 OS 线程并补单测 | `crates/inspector-adb/src/{lib,discovery,session,logcat}.rs`, `crates/inspector-app/src/state/events.rs` |
| TASK-02 | REQ-01, REQ-04 | 添加已在 `Cargo.lock` 内的直接依赖（`zune-jpeg`、`zune-core`、`image`，macOS 目标附加 `objc2`、`objc2-core-foundation`、`objc2-core-video`、`raw-window-handle`），新增 `platform.rs`（统一三窗创建模板、平台标签及 macOS `hide_window`/`show_and_focus_window`/`is_window_visible`）与 `state/screenshot.rs`（macOS `zune-jpeg` 4:2:0 平面直解 NV12 `CVPixelBuffer` + `window.paint_surface()` + BT.601 全范围吸色 + 非 macOS/PNG `zune-jpeg BGRA` `RenderImage` 单副本管线 + 内存/耗时单测） | `crates/inspector-app/Cargo.toml`, `Cargo.lock`, `crates/inspector-app/src/platform.rs`, `crates/inspector-app/src/state/screenshot.rs` |
| TASK-03 | REQ-01 | 切断 `state`↔`views` 双向耦合与拆分热点文件：新建 `state/tree_model.rs`（8B `TreeRowItem(node_idx, depth, flags)` + `SearchDebounceState` 50ms 防抖）、迁移导出引擎至 `state/network_export_stream.rs` 与 `state/network_export.rs`（同步更新 `tests/streaming_export_alloc.rs`）、将 `adb_window` 执行编排收敛至 `state/adb_commands.rs`、将 `state/session.rs` 拆分为 `state/discovery.rs` + `state/snapshot.rs` + 精简 `state/session.rs`，移除 `state/connection_ops.rs` | `crates/inspector-app/src/state/{tree_model,network_export_stream,network_export,adb_commands,discovery,snapshot,session}.rs`, `crates/inspector-app/src/views/network_window/export.rs`, `crates/inspector-app/tests/streaming_export_alloc.rs` |
| TASK-04 | REQ-02, REQ-03 | 落地真渲染隔离与组件/GPU 瘦身：新建 `state/stores.rs`（6 大无 UI 领域 Store + `AdbSignal` + `PanelMask`）与 `state/render_profiler.rs`（零外部依赖 `RenderPhaseProbe` 记录每个面板真实 `render`/`prepaint`/`paint` 次数与纳秒耗时）；将工作区 5 大面板（`ToolbarPanel`、`ScreenCanvasPanel`、`HierarchyTreePanel`、`PropertyPanel`、`StatusBarPanel`）及 `ColorReadoutBadge` 升级为独立定尺寸 `Entity::cached(StyleRefinement)` 视图（拆分 `views/canvas_overlay.rs`、`views/property_row.rs`、`views/status_bar.rs`）；属性面板升级 Click-to-Edit（单槽 `ActivePropertyEditor`，空闲 0 `InputState`）；`views/theme.rs` 去 `inset` 阴影改 `border_t_1` 砍半 Shadow；独立网络窗/ADB 窗改 macOS `orderOut:` 隐藏复用并记录复开微秒耗时；同步 `main.rs` 仅在存在其他可见窗口时拦截主窗关闭 | `crates/inspector-app/src/main.rs`, `crates/inspector-app/src/state/{mod,stores,render_profiler,properties,network,source}.rs`, `crates/inspector-app/src/views/{mod,theme,glass_chrome,toolbar,screen_canvas,canvas_overlay,hierarchy_tree,property_panel,property_row,spacing_grid,status_bar,launcher,setup_guide,diff_drawer,log_panel}.rs`, `crates/inspector-app/src/views/adb_window/*.rs`, `crates/inspector-app/src/views/network_window/*.rs` |
| TASK-05 | REQ-01, REQ-02, REQ-06 | 清空 `scripts/check-project.sh` 中 3 个 Rust 文件的 LOC `BASELINES` 豁免；编写真实 GPUI Metal 窗口渲染隔离验证示例 `crates/inspector-app/examples/verify_render_isolation.rs` 并实测 `0.00 ms`；更新 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 与 `docs/architecture.md` | `scripts/check-project.sh`, `crates/inspector-app/examples/verify_render_isolation.rs`, `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md`, `docs/architecture.md` |
| TASK-06 | REQ-06 | 执行 Shift-Left 变异反证（`.cached()` 隔离、零拷贝图像解码/取色、`TreeRowItem` 索引、`WakeCallback`）并恢复；编写 `tests/wp09-render-isolation.e2e.ts` 并在 `emulator-5554` 实测通过 + 复跑全部 8 套 30 条既有桌面 E2E 全绿；冻结 `04-acceptance.md` 与 `e2e-plan.json`，运行 `./scripts/e2e.sh` 产出 `05-e2e-report.md`，运行 `CI=true ./scripts/check.sh` 验证全绿 | `tests/wp09-render-isolation.e2e.ts`, `docs/tasks/0009-wp09-render-isolation-and-zero-copy-image/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（领域核心词汇保持不变）
- 是否需要新增或替换 `docs/adr/`：是（更新 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 记录 6 大领域 Store、5 大定尺寸 `.cached()` 防火墙面板、`AdbSignal`、`ColorReadoutBadge`、零拷贝 NV12/BGRA 图像管线与 GPUI 0.3 `a11y` 兼容保护）
- 是否触及 `docs/invariants.md`：遵守第 1、3、4、6 节全部不变量，无需修改不变量规则

## 风险与回滚方案

- **主要风险**：
  1. `gpui 0.3.0` 的 `reuse_prepaint` 在 `window.is_a11y_active() == true` 时不重放 `accesskit::Node`：通过 `embed_cached_panel` 仅在 `!window.is_a11y_active()` 时启用 `.cached()`（覆盖 99.9% 人类日常使用与非 AX 实窗 profiler 验收），并在 VoiceOver / `@e2e-dev/desktop` 活跃时平滑保持完整 AX 树，避免破坏 30/30 桌面 E2E 与无障碍访问。
  2. macOS 独立窗 `orderOut:` 隐藏复用需同时兼顾：① `@e2e-dev/desktop` 的 `isClosed() === true` 与 `waitForWindow()` 二次探测；② 主窗红叉关闭时仅在存在其他**可见**子窗时保活主窗，避免全部子窗均隐藏时无法正常退出。
  3. 属性面板 Click-to-Edit 需保持 `dec-*`/`inc-*`/`apply-*` 与窄栏 `spacing_grid` 在 `960×640` 下的几何零溢出与全部现有 E2E 选择器零回归。
- **回滚方案**：全部改动位于独立特性分支 `perf/wp09-render-isolation-and-zero-copy-image`，任一检查失败可按文件或整分支回退至基线 `8201f89`。
