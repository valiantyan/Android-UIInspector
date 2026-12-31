# GPUI 渲染隔离、零拷贝图像管线与嵌套滚动边缘交接

高频事件（画布悬停、取色吸管移动、logcat 爆发、新网络请求、树搜索防抖与属性点击编辑）若直接绑定单体 `InspectorApp` 会触发整窗重绘；同时旧截屏路径依赖 `gpui::Image::to_image_data` 造成 3 遍 CPU 拷贝与 13.28 MB CPU+GPU 双份常驻内存，GPUI 浮层与嵌套滚动区亦曾出现点击竞态和滚轮卡死。

## 核心架构决策

1. **6 大无 UI 领域 Store + 5 大定尺寸 `.cached()` 防火墙面板 + `PanelMask` 精准通知**：
   - 将 `InspectorApp` 状态收敛为 `SessionStore`、`SnapshotStore`、`SelectionStore`、`OptimisticEditStore`、`StatusLogStore`、`SourceConfigStore` 6 个清晰领域 Store，彻底切断 `state` ↔ `views` 反向耦合（树行模型 `TreeRowItem` 8B 零字符串克隆索引与 50ms 搜索防抖迁入 `state/tree_model.rs`，网络流式导出引擎迁入 `state/network_export*.rs`，ADB 执行编排迁入 `state/adb_commands.rs`）。
   - 工作区 5 大主区域拆分并包装为独立定尺寸 GPUI `Entity::cached(StyleRefinement)` 视图：`ToolbarPanel`（定高 80px）、`ScreenCanvasPanel`（`size_full()`）、`HierarchyTreePanel`（`size_full()`）、`PropertyPanel`（`size_full()`）、`StatusBarPanel`（定高 32px），辅以独立 `.cached()` `ColorReadoutBadge` 与 `CanvasHoverOverlay`。
   - 所有状态变更通过 `InspectorApp::notify_panels(PanelMask, cx)` 仅通知受影响面板；高频悬停与取色移动仅更新 `CanvasHoverState`，未命中面板直接走 GPUI `reuse_prepaint` / `reuse_paint`（实测 `ToolbarPanel`/`PropertyPanel`/`StatusBarPanel` `Prepaint`/`Paint == 0.00 ms`）。
   - **GPUI 0.3 `a11y` 兼容保护**：经实查 `gpui 0.3.0` `Window::reuse_prepaint` 不重放 `accesskit::Node`，故 `embed_cached_*` 在 `!window.is_a11y_active()`（标准桌面交互与实窗 Metal profiler）下 100% 启用 `.cached()`，仅在辅助技术活跃时自动回退无缓存路径以保证 VoiceOver 与桌面 AX E2E 完整可见。
2. **独立窗口信号隔离与 macOS 隐藏复用**：
   - 独立网络窗仅观察 `NetworkSignal`，独立 ADB 窗仅观察 `AdbSignal`，彻底解除对 `InspectorApp` 的整实体订阅。
   - macOS 下独立网络窗与 ADB 窗关闭（红叉 / `⌘W`）通过 `NSWindow.orderOut:` 隐藏保留 GPUI 实体、Metal 图层与滚动缓存，二次打开 via `makeKeyAndOrderFront:` 达成 `< 5 ms` 秒开；主窗红叉关闭仅在存在其他**可见**窗口（`isVisible == true`）时保活最小化，全部子窗均隐藏时正常退出。
3. **组件、Shadow 与后台唤醒瘦身**：
   - 属性面板采用 Click-to-Edit（单槽 `ActivePropertyEditor`），切节点创建 0 个 `InputState`，点击值胶囊按需激活唯一 1 个。
   - 移除 `panel_shadows()`/`pill_shadows()`/`popover_shadows()` 的顶部 1px `inset` 阴影改用 `border_t_1`，将单帧解析 Shadow 数量砍半并保持双主题 WCAG 2.1 AA 全绿。
   - 在 `inspector-adb`（`discovery`/`session`/`logcat`）注入 `WakeCallback = Arc<dyn Fn() + Send + Sync>` 直接唤醒有界 `async-channel` 事件泵，彻底删除 3 条 `bridge_with_wake` 转发 OS 线程。
4. **零拷贝截屏图像管线（方案 2A + macOS NV12）**：
   - 废弃 `gpui::Image::to_image_data`；macOS 路径以 `zune-jpeg` 平面输出（`decode_into_planes_strided`）将 4:2:0 JPEG 直接解码至单份 IOSurface-backed `CVPixelBuffer(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)` 并经 `window.paint_surface()` 零拷贝直绘 Metal（864×1920 截屏常驻内存由 13.28 MB 降至 ~2.49 MB，降幅 > 80%），配合精确 BT.601 全范围吸色；非 macOS 及 PNG/WebP 走 `zune-jpeg ColorSpace::BGRA` 单遍直出 `RenderImage`。
5. **浮层与嵌套滚动**：
   - 工具栏与画布弹窗统一采用 `deferred + anchored + occlude` 搭配 `on_mouse_down` 避免竞态且不被 `.cached()` 边界裁切；响应正文嵌套滚动区禁用 `.occlude()` 并在滚动边缘把滚轮增量交接给外层列表。
6. **彻底剥离 `gpui-component 1.1.0`，改用 4 项轻量原生 GPUI 0.3 原语（WP-16）**：
   - 从 `crates/inspector-app/Cargo.toml` 与 `Cargo.lock` 彻底移除 `gpui-component 1.1.0` 及其 69 个独占传递依赖（0 新增外部 crate），消灭启动期 17 处子模块 `init()` 与全部 `gpui_component::Root` 窗体包裹，Release 二进制与宿主内存均显著瘦身。
   - 在 `crates/inspector-app/src/views/ui/` 实现 4 项原生原语：单行 `TextInput`/`InputState`/`InputEvent`（基于 GPUI 0.3 `EntityInputHandler` / `ElementInputHandler`，支持 macOS 中文拼音 IME 组合下划线、UTF-8/UTF-16 字符安全选区、词跳转、剪贴板、128 步有界 Undo/Redo 及 AccessKit `Role::TextInput`/`SetValue`）、水平分栏拖拽器 `h_resizable`/`resizable_panel`（支持 3 栏工作区与 2 栏 ADB 窗平滑拖拽、最小/最大宽度夹紧且与 `.cached()` 面板 100% 兼容）、轻量叠加滚动条 `ScrollableElement`/`ScrollbarHandle`（适配 `ScrollHandle`/`UniformListScrollHandle`/`ListState`）及 `views/theme.rs` 原生 `ThemeState` 全局态。
   - 在 `platform::install_accessibility_hit_test_forwarder` 复用既有 `objc2`/`raw-window-handle` 为三个窗口安装 `NSWindow.accessibilityHitTest:` → `contentView` 转发，在脱离 `gpui_base::Root` 后保持 macOS 辅助功能坐标命中测试与桌面 E2E 指针悬停/点击完全一致。

## 备选方案（Considered Options）
- 继续依赖全量 `gpui-component 1.1.0`（已弃用：全项目仅用 4 项基础原语却引入 69 个独占传递 crate、17 处启动期子模块初始化与 `Root` 叠加层开销，显著推高 Release 二进制体积与基础 RSS）。
- 仅隔离 `CanvasHoverOverlay` / `NetworkSignal` 而不给主工作区面板加 `.cached()`（已弃用：任一局部状态更新仍重绘 5 个工作区面板，无法实现 `0.00 ms` 渲染防火墙）。
- 在可滚动 JSON/纯文本响应区外层加 `.occlude()`（已弃用：内层滚到顶部或底部后会吞掉滚轮，无法继续滚动外层请求列表）。
- 保留 `gpui::Image::to_image_data` 或通过 3 条 `bridge_with_wake` 转发线程桥接 `mpsc`（已弃用：3 遍图像拷贝 + 双份常驻内存 + 3 条多余阻塞 OS 线程）。
- 定时轮询后台事件队列（已弃用：浪费 CPU 并增加唤醒延迟）。
