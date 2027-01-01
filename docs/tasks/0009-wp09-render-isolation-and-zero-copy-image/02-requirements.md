- Task-ID: 0009-wp09-render-isolation-and-zero-copy-image
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 切断 `state`↔`views` 双向耦合、拆分热点文件并清零 Rust LOC 豁免基线：将树行模型迁入 `state/tree_model.rs`（`TreeRowItem` 瘦身为 8B `(node_idx, depth, flags)` 零字符串克隆 + 50ms 搜索防抖）；将网络流式导出引擎迁入 `state/network_export*.rs`；收敛 `adb_window` 执行编排至 `state/adb_commands.rs`；将 `state/session.rs` 拆分为 `state/discovery.rs` + `state/snapshot.rs` + `state/screenshot.rs` + 精简 `state/session.rs`；抽出 `platform.rs` 统一三窗创建模板与平台能力；清空 `scripts/check-project.sh` 中全部 3 个 Rust 文件的 `BASELINES` 豁免，使全仓全部 Rust 生产文件 `< 1,000` 行 | P0 |
| REQ-02 | 真渲染隔离架构与实测 `0.00 ms` 硬反证：将 `InspectorApp` 拆分为 6 个清晰无 UI 领域 Store（`SessionStore`、`SnapshotStore`、`SelectionStore`、`OptimisticEditStore`、`StatusLogStore`、`SourceConfigStore`）与 5 大定尺寸 `Entity::cached(StyleRefinement)` 防火墙面板（`ToolbarPanel`、`ScreenCanvasPanel`、`HierarchyTreePanel`、`PropertyPanel`、`StatusBarPanel`）+ 独立 `AdbSignal` + 独立 `.cached()` `ColorReadoutBadge`；确保工具栏下拉弹窗、Diff/日志抽屉、只读原因弹窗等 `deferred + anchored` 浮层不被裁切或遮挡；在真实 macOS GPUI Metal 窗口中自动化验证悬停画布与悬停树节点时，`ToolbarPanel`、`PropertyPanel`、`StatusBarPanel` 的 `Prepaint`/`Paint` 耗时精确为 `0.00 ms`（0 次重绘） | P0 |
| REQ-03 | 组件、GPU 阴影与独立窗口复用瘦身：属性面板改为 Click-to-Edit（空闲态渲染轻量静态值视图，切节点创建 0 个 `InputState` Entity，点击属性项才按需激活唯一 1 个 `InputState`，并兼容步进器、`Enter`/`Blur`/`Esc` 与 `spacing_grid` 全部交互契约）；移除顶部 1px `inset` 高光阴影改用 `border_t_1` 将单帧解析 Shadow 数量砍半且保持双主题 WCAG AA 全绿；macOS 独立网络窗与 ADB 窗关闭时通过 `orderOut:` 隐藏复用，二次打开耗时 `< 5 ms`，且不破坏主窗红叉多窗保护与现有 E2E 闭窗语义 | P0 |
| REQ-04 | 零拷贝图像管线（方案 2A + macOS NV12）：废弃 `gpui::Image::to_image_data` 3 遍拷贝与双份 13.28 MB 常驻内存，基于 `Cargo.lock` 已有的 `zune-jpeg 0.5.17` 在 macOS 将 JPEG 经 `decode_into_planes_strided` 直接解码至 IOSurface-backed `CVPixelBuffer(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)` 并经 `window.paint_surface()` 零拷贝上屏（常驻截屏内存下降 `>= 50%` 至 ~2.49 MB），同时保留精准 BT.601 全范围吸色；非 macOS 及 PNG/WebP 路径采用 `zune-jpeg ColorSpace::BGRA` 单遍直出 `RenderImage` | P0 |
| REQ-05 | 消除 3 条冗余 `bridge_with_wake` OS 线程：在 `crates/inspector-adb`（`discovery.rs`、`session.rs`、`logcat.rs`）注入 `WakeCallback = Arc<dyn Fn() + Send + Sync>`，推入通道时直接唤醒 GPUI 事件泵，彻底删除 `state/events.rs` 中的 `bridge_with_wake` 转发线程 | P0 |
| REQ-06 | 文档同步、单元测试、Shift-Left 变异反证与全套实机桌面 E2E 零回归：更新 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 与 `docs/architecture.md`；补齐全部模块单测与变异反证；新增 `tests/wp09-render-isolation.e2e.ts` 验证 Click-to-Edit、独立窗复用秒开与悬停交互；在线模拟器复跑既有全部 8 套 30 条桌面 E2E 零回归，并通过 `./scripts/e2e.sh` 与 `./scripts/check.sh`（含 `CI=true` `--locked`）全绿门禁 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-03 | Rust 单元测试通过：`state/tree_model.rs` 瘦身 8B `TreeRowItem` 零字符串克隆索引正确性与 50ms 搜索防抖合并、Click-to-Edit 切节点 0 冗余 `InputState` 且点击精确激活 1 个、`GlassPalette` 砍半解析 Shadow（每组仅 1 个非 inset 阴影）且双主题 WCAG AA 全绿、`state/network_export*` 16×2MB 流式导出 `CountingAlloc` 预算全绿 | e2e | - |
| AC-02 | REQ-04 | 零拷贝图像管线单测与基准通过：JPEG → macOS `CVPixelBuffer(NV12)` 与 `zune-jpeg` BGRA `RenderImage` 解码正确性、BT.601 全范围与 BGRA 吸色精准一致、PNG 降级兼容，且实测截屏常驻内存较旧 13.28 MB（BGRA CPU+GPU 双副本）降幅 `>= 50%` | e2e | - |
| AC-03 | REQ-05 | 唤醒回调单测通过：验证 `inspector-adb`（`discovery`/`session`/`logcat`）与 `inspector-app/state/events.rs` 注入 `WakeCallback` 直达唤醒 GPUI 事件泵且源码中彻底移除 `bridge_with_wake` 转发线程 | e2e | - |
| AC-04 | REQ-02 | 真实 macOS GPUI Metal 窗口渲染隔离反证通过（`cargo run -p inspector-app --example verify_render_isolation`）：在 500 节点工作区连续悬停画布 20 次与悬停树节点 20 次及取色器移动 10 次期间，`ToolbarPanel`、`PropertyPanel`、`StatusBarPanel` 的 `render` 增量、`Prepaint` 与 `Paint` 耗时精确为 `0` / `0.00 ms` | e2e | - |
| AC-05 | REQ-02, REQ-03, REQ-06 | 新增 `tests/wp09-render-isolation.e2e.ts` 在在线模拟器实测通过（覆盖属性 Click-to-Edit 激活/提交/复原、独立网络窗与 ADB 窗隐藏复用二次打开 `< 5 ms` 进程内复开计时及状态保留、画布/树高频悬停与浮层弹窗不裁切），且既有全部 8 套 30 条桌面 E2E 回归用例全绿零回归 | e2e | - |
| AC-06 | REQ-01, REQ-06 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：`scripts/check-project.sh` 已清空全部 3 个 Rust 文件 LOC 基线豁免（全仓 Rust 生产文件 `< 1,000` 行）、零新增外部 crate、版本号保持 `3.4.1`、ADR-0005 与 `docs/architecture.md` 已同步更新 | e2e | - |
