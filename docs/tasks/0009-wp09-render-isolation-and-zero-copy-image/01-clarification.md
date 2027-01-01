- Task-ID: 0009-wp09-render-isolation-and-zero-copy-image
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 在完成 Phase 0–3（WP-00～WP-08）后，桌面端 `inspector-app` 与 `inspector-adb` 仍存在五类深层架构与渲染性能债：
  1. **`state` ↔ `views` 双向耦合与 3 个 >1,000 行 Rust 豁免热点文件**：`state/session.rs`（1,037 行）、`views/hierarchy_tree.rs`（1,113 行）、`views/property_panel.rs`（1,017 行）仍依赖 `scripts/check-project.sh` 中的 LOC 豁免基线；树行模型与网络流式导出引擎滞留在 `views/` 中，且 `TreeRowItem` 每行克隆 4 个 `String`、搜索输入无防抖、三处窗口创建模板散落重复。
  2. **ADR-0005 「假渲染隔离」**：全仓 0 处使用 GPUI 0.3 原生 `Entity::cached(StyleRefinement)`；93 字段的 `InspectorApp` 缺少清晰领域 Store 分层与定尺寸防火墙面板，状态栏、日志、取色读数或树/属性局部更新仍波及整窗渲染，且 `AdbWindowView` 缺乏独立 `AdbSignal` 隔离。
  3. **组件、阴影与独立窗口热路径开销**：切换选中节点在 `rebuild_property_editors` 瞬间创建 ~20–50 个 `InputState` Entity 与 Subscription；`panel_shadows()`/`pill_shadows()`/`popover_shadows()` 叠加 1px `inset` 高光阴影导致单帧解析 Shadow 数量翻倍；独立网络窗与 ADB 窗关闭即销毁 Metal 图层与滚动缓存，二次打开耗约 140ms。
  4. **截屏 3 遍拷贝与双份常驻内存（13.28 MB / 刷新峰值 26.5 MB）**：`gpui::Image::to_image_data` 执行 RGB8 → RGBA8 → 标量 BGRA 3 遍拷贝，且 `RenderImage` CPU 缓冲与 Metal Sprite Atlas 双份常驻。
  5. **3 条冗余 `bridge_with_wake` OS 线程**：`state/events.rs` 为 `watch_device_changes`、`SessionEvent` 与 `LogcatWatcher` 额外派生 3 条常驻阻塞转发线程。

## 目标定义

- 完整闭环交付 **WP-09（架构边界解耦、`.cached()` 渲染防火墙与零拷贝图像管线）**：
  1. 切断 `state`↔`views` 反向耦合与拆分热点文件：将树行模型迁入 `state/tree_model.rs`（`TreeRowItem` 瘦身为 8B `(node_idx, depth, flags)` 零字符串克隆 + 50ms 搜索防抖）；将网络导出引擎迁入 `state/network_export*.rs`；收敛 `adb_window` 执行编排至 `state/adb_commands.rs`；将 `state/session.rs` 拆分为 `state/discovery.rs` + `state/snapshot.rs` + `state/screenshot.rs` + 精简 `state/session.rs`；抽出 `platform.rs` 统一三窗模板与平台能力；清空 `scripts/check-project.sh` 中全部 3 个 Rust 文件的 `BASELINES` 豁免，使全仓所有 Rust 生产文件 `< 1,000` 行。
  2. 落地真渲染隔离架构：将 `InspectorApp` 拆分为 6 个清晰的无 UI 领域 Store（`SessionStore`、`SnapshotStore`、`SelectionStore`、`OptimisticEditStore`、`StatusLogStore`、`SourceConfigStore`）、5 大定尺寸 `Entity::cached(StyleRefinement)` 防火墙面板（`ToolbarPanel`、`ScreenCanvasPanel`、`HierarchyTreePanel`、`PropertyPanel`、`StatusBarPanel`）、独立 `AdbSignal` 与独立 `.cached()` `ColorReadoutBadge`，并通过 GPUI 实窗 draw-phase 探针硬反证悬停期间 `ToolbarPanel`/`PropertyPanel`/`StatusBarPanel` 的 `Prepaint`/`Paint` 精确为 `0.00 ms`（0 次重绘）。
  3. 落地组件、GPU 与线程瘦身：属性面板改为 **Click-to-Edit**（切节点 0 冗余 `InputState`，点击属性项才按需激活唯一 1 个）；移除 `inset` 阴影改用 `border_t_1` 砍半单帧解析 Shadow；macOS 独立网络/ADB 窗关闭时 `orderOut:` 隐藏复用实现二次打开 `< 5 ms` 且兼容全部多窗保护与 E2E 闭窗校验；在 `inspector-adb` 注入 `WakeCallback` 彻底删除 3 条 `bridge_with_wake` 转发线程。
  4. 落地零拷贝图像管线（方案 2A + macOS NV12）：基于 `Cargo.lock` 已有的 `zune-jpeg 0.5.17`，在 macOS 直接以 `raw_output().decode_into_planes_strided` 解码 4:2:0 JPEG 到 IOSurface-backed `CVPixelBuffer(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)` 并经 `window.paint_surface()` 零拷贝上屏（截屏常驻内存从 13.28 MB → ~2.49 MB，降幅 > 80%），同时保留精准 BT.601 全范围吸色；非 macOS 及 PNG/WebP 走 `zune-jpeg ColorSpace::BGRA` 单遍直出 `RenderImage`（零 RGB8 中间副本与标量交换）。
  5. 同步更新 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 与 `docs/architecture.md`，完成全量单测、Shift-Left 变异反证与在线模拟器全套 30+ 桌面 E2E 零回归闭环。

## 已确认决策

- 经维护者 `@valiantyan` 按总计划 WP-09 范围预先批准执行，直接落盘四阶段文档、代码改造、反证与实机 E2E 验收。
- 严格遵守全局红线：不修改 12 个 `AgentScaffold` 锁定脚本；不手改 `05-e2e-report.md`；不将 `verify: e2e` 降级为 `manual`；保持版本号 `3.4.1` 不升版；零新增外部第三方 crate（仅直接依赖已在 `Cargo.lock` 内的 `zune-jpeg`/`zune-core`/`image`/`objc2`/`objc2-core-video`/`objc2-core-foundation`/`raw-window-handle` 且保证 `cargo --locked` 全绿）；零外部私有包名。
- 经实查 `gpui 0.3.0` 源码确认：① `gpui/profiler` 依赖未在 `Cargo.lock` 内的 `hdrhistogram`，故在零新增外部 crate 红线下通过零依赖 `RenderPhaseProbe` 元素直接嵌入 GPUI 真实 `RequestLayout`/`Prepaint`/`Paint` 阶段完成 `0.00 ms` 实测硬反证；② `gpui 0.3.0` 的 `reuse_prepaint` 在 `window.is_a11y_active() == true` 时不重放 `accesskit::Node`，故默认交互态（`!window.is_a11y_active()`）100% 走 `Entity::cached(StyleRefinement)`，仅在辅助技术活跃时自动回退防 VoiceOver / E2E AX 节点丢失。
- 保留本地 `target/debug` 供后续 WP-10 / WP-11 复用。

## 范围边界与 Non-Goals

- 不实施 WP-10 的 24B `JsonTape` 重写或 WP-11 的常驻 `DeviceRegistry` / 单 Shell 冷部署。
- 不修改 Android 端侧 Java/C 探针源码。
- 不升级版本号（保持 `3.4.1`）。

## 待决问题

- 无
