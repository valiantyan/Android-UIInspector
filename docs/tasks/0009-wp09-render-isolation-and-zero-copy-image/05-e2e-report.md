# 05 E2E 验收报告（0009-wp09-render-isolation-and-zero-copy-image）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 6 | Passed: 6 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0009-wp09-render-isolation-and-zero-copy-image`
- Executed-At: `2026-12-31T04:03:43Z`
- Acceptance-SHA256: `906c09f6c2324a7ce23485fea3a6db10050d44a0608aad62f11d1b3e78e0a8a4`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-03 | Rust 单元测试通过：`state/tree_model.rs` 瘦身 8B `TreeRowItem` 零字符串克隆索引正确性与 50ms 搜索防抖合并、Click-to-Edit 切节点 0 冗余 `InputState` 且点击精确激活 1 个、`GlassPalette` 砍半解析 Shadow（每组仅 1 个非 inset 阴影）且双主题 WCAG AA 全绿、`state/network_export*` 16×2MB 流式导出 `CountingAlloc` 预算全绿 | e2e | PASS | `evidence/AC-01.log` | 8B TreeRowItem 零字符串克隆索引与 50ms 防抖、Click-to-Edit 单槽位状态机、GlassPalette 砍半单外投影 + 双主题 WCAG AA、16×2MB 流式导出 CountingAlloc 预算单测全绿 |
| AC-02 | REQ-04 | 零拷贝图像管线单测与基准通过：JPEG → macOS `CVPixelBuffer(NV12)` 与 `zune-jpeg` BGRA `RenderImage` 解码正确性、BT.601 全范围与 BGRA 吸色精准一致、PNG 降级兼容，且实测截屏常驻内存较旧 13.28 MB（BGRA CPU+GPU 双副本）降幅 `>= 50%` | e2e | PASS | `evidence/AC-02.log` | 零拷贝图像管线单测与基准通过：zune-jpeg → macOS IOSurface NV12 CVPixelBuffer 与 BGRA RenderImage 解码、BT.601 全范围吸色、PNG 降级兼容及常驻内存降幅 >= 50%（实测 80.6%，2.46 MB vs 12.66 MB） |
| AC-03 | REQ-05 | 唤醒回调单测通过：验证 `inspector-adb`（`discovery`/`session`/`logcat`）与 `inspector-app/state/events.rs` 注入 `WakeCallback` 直达唤醒 GPUI 事件泵且源码中彻底移除 `bridge_with_wake` 转发线程 | e2e | PASS | `evidence/AC-03.log` | WakeCallback 直达唤醒单测全绿（discovery/logcat/events），且 crates/ 源码中已彻底移除全部 3 条 bridge_with_wake 转发线程 |
| AC-04 | REQ-02 | 真实 macOS GPUI Metal 窗口渲染隔离反证通过（`cargo run -p inspector-app --example verify_render_isolation`）：在 500 节点工作区连续悬停画布 20 次与悬停树节点 20 次及取色器移动 10 次期间，`ToolbarPanel`、`PropertyPanel`、`StatusBarPanel` 的 `render` 增量、`Prepaint` 与 `Paint` 耗时精确为 `0` / `0.00 ms` | e2e | PASS | `evidence/AC-04.log` | 真实 macOS GPUI Metal 窗口 500 节点工作区四阶段隔离实测通过：20x 画布悬停、20x 树悬停、10x 取色器移动与 5x 状态条更新期间，未受影响 .cached() 防火墙面板（ToolbarPanel/PropertyPanel/StatusBarPanel 等）重绘精确为 0 / 0.00 ms |
| AC-05 | REQ-02, REQ-03, REQ-06 | 新增 `tests/wp09-render-isolation.e2e.ts` 在在线模拟器实测通过（覆盖属性 Click-to-Edit 激活/提交/复原、独立网络窗与 ADB 窗隐藏复用二次打开 `< 5 ms` 进程内复开计时及状态保留、画布/树高频悬停与浮层弹窗不裁切），且既有全部 8 套 30 条桌面 E2E 回归用例全绿零回归 | e2e | PASS | `evidence/AC-05.log` | 新增 wp09-render-isolation.e2e.ts (3/3：Click-to-Edit、网络/ADB 独立窗 <5ms 复用与状态保留、悬停与浮层不裁切) + 既有 8 套 31 条桌面 E2E 全套 9 套 34/34 在线模拟器全绿零回归 |
| AC-06 | REQ-01, REQ-06 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：`scripts/check-project.sh` 已清空全部 3 个 Rust 文件 LOC 基线豁免（全仓 Rust 生产文件 `< 1,000` 行）、零新增外部 crate、版本号保持 `3.4.1`、ADR-0005 与 `docs/architecture.md` 已同步更新 | e2e | PASS | `evidence/AC-06.log` | CI=true ./scripts/check-project.sh (--locked) 全绿：Rust LOC 豁免已清零（仅剩 1 条 Java 基线，全仓 Rust 生产文件 <1000 行）、零新增外部 crate、版本号 3.4.1 一致、9 个冻结任务与 9 套 E2E 全检通过、ADR-0005 与 docs/architecture.md 已同步 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 3460 | `739332fffbb02cf0caf2bea55ab2687d02f16a4c9f70bc9ebd70fa419c89eeb5` |
| AC-02 | `evidence/AC-02.log` | 1136 | `e5f8e014b358a9819005cdcea80b71e24932f3714f3d1dbd5be1d3ea71123c04` |
| AC-03 | `evidence/AC-03.log` | 2130 | `e8c292a6665daee23fb6609d963e8d4f7a039c339240840b62557cea43969dd3` |
| AC-04 | `evidence/AC-04.log` | 3445 | `0480aa9a77b0f63bae25fb1d9d79fd35a074949b812bfd2fa3febed99000213b` |
| AC-05 | `evidence/AC-05.log` | 12277 | `4139cafc7a69f2db215a2306095d2fe89e8423eefe5a9cbe12bc1a53f9170a53` |
| AC-06 | `evidence/AC-06.log` | 19035 | `ade8fc5248ad89fdd1a37431dd9e5f7ef5d5383eef52c4fc8c83b014b463e341` |
