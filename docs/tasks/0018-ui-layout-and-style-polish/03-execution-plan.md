- Task-ID: 0018-ui-layout-and-style-polish

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 修复主工作区「实时画面」顶栏与「控件树」布局：`screen_canvas.rs` 右侧按钮组加 `.flex_wrap()` 消除默认态与取色态裁切；`hierarchy_tree.rs` 调整搜索容器自适应拉伸（`flex_1().min_w(px(196.0))`）与底部面包屑祖先截断、保护末尾选中胶囊完整可见 | `crates/inspector-app/src/views/screen_canvas.rs`, `crates/inspector-app/src/views/hierarchy_tree.rs` |
| TASK-02 | REQ-02 | 修复主工作区「属性与热重载」与 IDE 下拉菜单：`property_row.rs` 保护只读属性标签不被挤压并统一数值框居中对齐与圆角；`glass_chrome.rs` 统一 `glass_icon_btn` 高度为 `24px`；`spacing_grid.rs` 增大双列网格间距并对齐圆角；`toolbar_popovers.rs` 为当前选中 IDE 补充高亮背景、强调色、加粗与勾选标识 | `crates/inspector-app/src/views/property_row.rs`, `crates/inspector-app/src/views/spacing_grid.rs`, `crates/inspector-app/src/views/glass_chrome.rs`, `crates/inspector-app/src/views/toolbar_popovers.rs` |
| TASK-03 | REQ-03 | 修复网络请求窗口 cURL 紧凑渲染折行错乱：`response_view.rs` 取消 `render_curl_compact_lines` 单行 `flex_wrap` 导致的 `--header` / 值 / `\` 拆行，将值与尾部 `\` 合并于同一可折行文本块并与 `--header` 同行顶对齐（保持文件 `< 1,000` 行） | `crates/inspector-app/src/views/network_window/response_view.rs` |
| TASK-04 | REQ-04 | 修复 ADB 命令中心左侧分类栏与弹窗样式：`catalog_pane.rs` 将激活边线改为内嵌垂直胶囊指示条消除圆角弯折；`adb_window/mod.rs` 将默认目录栏宽从 `280px` 调整为 `320px`；`header_bar.rs` 将设备弹窗宽增至 `320px` 并为选中项加粗 | `crates/inspector-app/src/views/adb_window/catalog_pane.rs`, `crates/inspector-app/src/views/adb_window/mod.rs`, `crates/inspector-app/src/views/adb_window/header_bar.rs` |
| TASK-05 | REQ-05 | 修复启动页与环境体检页布局：`setup_guide.rs` 就绪态下让「进入启动页 ↗」主按钮获得主权重、「重新检测」与「重启 ADB 服务」紧凑排列；`launcher.rs` 根据列表数量动态控制右侧滚动条预留边距，避免 2–3 条时右边缘内缩 | `crates/inspector-app/src/views/setup_guide.rs`, `crates/inspector-app/src/views/launcher.rs` |
| TASK-06 | REQ-06 | 补充单元测试并做 Shift-Left 反证；新增桌面 E2E（`tests/ui-layout-polish.e2e.ts`），编译运行新版 `inspector-app` 进行逐页截图对比复验；冻结 `04-acceptance.md`、编写 `e2e-plan.json`、运行 `./scripts/e2e.sh` 产出 `05-e2e-report.md` 并通过 `./scripts/check.sh` | `tests/ui-layout-polish.e2e.ts`, `docs/tasks/0018-ui-layout-and-style-polish/{04-acceptance.md,e2e-plan.json}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否
- 是否需要新增或替换 `docs/adr/`：否
- 是否触及 `docs/invariants.md`：否（零阻塞 I/O、零热路径额外克隆或全量重绘）

## 风险与回滚方案

- 风险 1：`response_view.rs` 当前 979 行，接近 1,000 行阈值，修改时须保持简洁不超线。
- 风险 2：桌面 E2E 用例依赖既有 `accessibility_id` 与按钮可见性，修改布局时严格保留全部 AccessKit ID 与语义角色。
- 回滚方案：所有改动均在独立特性分支 `fix/ui-layout-and-style-polish` 上，可直接回退或丢弃分支。
