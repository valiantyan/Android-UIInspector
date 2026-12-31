- Task-ID: 0018-ui-layout-and-style-polish
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 修复主工作区「实时画面」顶栏与「控件树」排版裁切：`ScreenCanvasPanel` 右侧工具按钮组支持自动换行（`.flex_wrap()`），无论默认态还是开启「取色中」状态，「取色」「缩放」「乐观预览」「全部边框」均完整落入面板可视区内无裁切；`HierarchyTreePanel` 搜索栏在换行或宽屏下具备自适应宽度（`flex_1().min_w(px(196.0))`），底部面包屑对祖先节点按需截断并保护末尾当前选中节点胶囊完整可见不硬切 | P0 |
| REQ-02 | 修复主工作区「属性与热重载」与顶部 IDE 下拉样式：`render_property_row` 只读属性保护左侧标签不被长值挤压（`flex_shrink_0` + 最大合理宽度），改为右侧只读值承担截断；统一单行数值步进框居中对齐、`glass_icon_btn` 高度 `24px` 与数值框/输入框高度和圆角协调一致；增大 `Padding / Margin` 双列网格列间距消除紧贴；`render_ide_menu_popover` 为当前选中的 IDE 展示高亮背景、强调色与加粗标识 | P0 |
| REQ-03 | 修复网络请求窗口展开 cURL 长 Header 断行错乱：`render_curl_compact_lines` 取消行级 `flex_wrap()` 导致的 `--header` / 长值 / `\` 三段拆散，保证 `--header` 与值起始处同行对齐、长值自然换行且尾部 `\` 紧跟行尾不单独成行 | P0 |
| REQ-04 | 修复 ADB 命令中心视觉与宽度问题：左侧分类栏选中态由 `rounded_l + border_l_2` 改为无畸变内嵌垂直胶囊指示条；加宽默认左侧目录分栏宽度（`280px → 320px`）避免命令中文名过度截断；放宽设备切换下拉弹窗宽度（`280px → 320px`）并为选中项补充 `FontWeight::SEMIBOLD` 提升暗色辨识度 | P0 |
| REQ-05 | 修复启动页与环境体检页布局对齐：`setup_guide.rs` 在 ADB 就绪（`is_ready == true`）时由主按钮「进入启动页 ↗」主导视觉权重而非让次要按钮「重新检测」拉伸 70% 宽；`launcher.rs` 应用列表在项数未溢出时不保留多余右侧空白，与上下输入框和主按钮右边缘对齐 | P0 |
| REQ-06 | 补齐回归单测、桌面 E2E 校验与全量门禁：补充覆盖核心布局/纯计算修复逻辑的单元测试并执行 Shift-Left 反证；扩展桌面 E2E 覆盖实机窗口下实时画面按钮无裁切、IDE 下拉选中态、环境体检页按钮布局与 ADB 命令中心回归；通过 `./scripts/e2e.sh` 产出 `05-e2e-report.md` 与 `CI=true ./scripts/check.sh` 全绿 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05, REQ-06 | `inspector-app` 离线单元测试全绿（`cargo test --locked -p inspector-app`），覆盖 IDE 菜单选中态匹配、cURL 紧凑行格式化/尾部反斜杠附着、启动页列表右侧内边距条件、以及所有既有布局/主题/渲染测试无回归 | e2e | - |
| AC-02 | REQ-01, REQ-02, REQ-05 | 桌面 E2E（`tests/ui-layout-polish.e2e.ts`）全绿通过，覆盖实时画面顶栏「乐观预览」「全部边框」在默认态与「取色中」状态下完整落入左侧面板无右端裁切、控件树搜索框自适应宽度、属性面板步进控件与数值框等高且双列间距充足、IDE 下拉菜单正常展开与交互、环境体检页就绪态主按钮「进入启动页 ↗」宽于次要按钮且单行排布 | e2e | - |
| AC-03 | REQ-04 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）全绿通过，验证加宽目录栏与设备切换弹窗后 ADB 命令中心所有表单无裁切、目录切换、高危拦截与真机命令执行全部通过 | e2e | - |
| AC-04 | REQ-03, REQ-06 | 桌面 E2E（`tests/network-curl-window.e2e.ts`）全绿通过且全量质量门禁 `CI=true ./scripts/check-project.sh` 退出码为 0（含生产代码单文件 `< 1,000` 行、`AgentPureSelfTest`、`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | - |
