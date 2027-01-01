- Task-ID: 0009-wp09-render-isolation-and-zero-copy-image
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0009-wp09-render-isolation-and-zero-copy-image` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-03 | Rust 单元测试通过：`state/tree_model.rs` 瘦身 8B `TreeRowItem` 零字符串克隆索引正确性与 50ms 搜索防抖合并、Click-to-Edit 切节点 0 冗余 `InputState` 且点击精确激活 1 个、`GlassPalette` 砍半解析 Shadow（每组仅 1 个非 inset 阴影）且双主题 WCAG AA 全绿、`state/network_export*` 16×2MB 流式导出 `CountingAlloc` 预算全绿 | e2e | - |
| AC-02 | REQ-04 | 零拷贝图像管线单测与基准通过：JPEG → macOS `CVPixelBuffer(NV12)` 与 `zune-jpeg` BGRA `RenderImage` 解码正确性、BT.601 全范围与 BGRA 吸色精准一致、PNG 降级兼容，且实测截屏常驻内存较旧 13.28 MB（BGRA CPU+GPU 双副本）降幅 `>= 50%` | e2e | - |
| AC-03 | REQ-05 | 唤醒回调单测通过：验证 `inspector-adb`（`discovery`/`session`/`logcat`）与 `inspector-app/state/events.rs` 注入 `WakeCallback` 直达唤醒 GPUI 事件泵且源码中彻底移除 `bridge_with_wake` 转发线程 | e2e | - |
| AC-04 | REQ-02 | 真实 macOS GPUI Metal 窗口渲染隔离反证通过（`cargo run -p inspector-app --example verify_render_isolation`）：在 500 节点工作区连续悬停画布 20 次与悬停树节点 20 次及取色器移动 10 次期间，`ToolbarPanel`、`PropertyPanel`、`StatusBarPanel` 的 `render` 增量、`Prepaint` 与 `Paint` 耗时精确为 `0` / `0.00 ms` | e2e | - |
| AC-05 | REQ-02, REQ-03, REQ-06 | 新增 `tests/wp09-render-isolation.e2e.ts` 在在线模拟器实测通过（覆盖属性 Click-to-Edit 激活/提交/复原、独立网络窗与 ADB 窗隐藏复用二次打开 `< 5 ms` 进程内复开计时及状态保留、画布/树高频悬停与浮层弹窗不裁切），且既有全部 8 套 30 条桌面 E2E 回归用例全绿零回归 | e2e | - |
| AC-06 | REQ-01, REQ-06 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：`scripts/check-project.sh` 已清空全部 3 个 Rust 文件 LOC 基线豁免（全仓 Rust 生产文件 `< 1,000` 行）、零新增外部 crate、版本号保持 `3.4.1`、ADR-0005 与 `docs/architecture.md` 已同步更新 | e2e | - |
