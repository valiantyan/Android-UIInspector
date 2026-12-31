- Task-ID: 0018-ui-layout-and-style-polish
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 关联 GitHub Issue：`#99`
- 在 `valiantyan/feat-integrate-agent-scaffold` 分支逐页实机截图排查桌面端全部页面（主工作区、网络请求窗口、ADB 命令中心、启动页、环境体检页及浅色/深色主题）时，发现 11 项 UI 排版、裁切、对齐与样式缺陷：
  1. **实时画面顶栏裁切**（`screen_canvas.rs`）：默认状态「全部边框」右边缘即被截断，开启「取色」后「乐观预览」拦腰裁切、「全部边框」完全溢出视口。
  2. **属性面板只读标签被挤压省略**（`property_row.rs`）：长只读值（如 `Constraints`）将左侧属性名挤压成 `Con...`。
  3. **属性面板步进控件高矮/圆角/对齐/列距不统一**（`property_row.rs` / `spacing_grid.rs` / `glass_chrome.rs`）：单行数值框左对齐而 Padding/Margin 居中；步进按钮 `22px/6px` 与输入框 `24px/10px` 错落；Padding/Margin 两列间距仅 `6px` 偏紧。
  4. **控件树搜索框局促与底部面包屑末项硬裁切**（`hierarchy_tree.rs`）：搜索框写死 `196px` 换行后孤悬左侧；面包屑末项高亮胶囊被右边界硬切无省略号。
  5. **顶部 IDE 选择下拉菜单缺选中态**（`toolbar_popovers.rs`）：已选中的 IDE 与未选项外观完全一致。
  6. **网络请求窗口 cURL 长 Header 异常折成 4 行**（`network_window/response_view.rs`）：`--header`、长值、尾部 `\` 被 `flex_wrap` 拆散到多行。
  7. **ADB 命令中心分类栏激活条边角弯曲畸变**（`adb_window/catalog_pane.rs`）：`rounded_l(8)` 与 `border_l_2` 叠加产生括号状弯折。
  8. **ADB 命令中心左侧命令列宽偏窄**（`adb_window/mod.rs`）：默认 `280px` 宽导致命令中文名仅剩 1–2 个字。
  9. **ADB 设备切换下拉弹窗偏窄且选中项缺加粗**（`adb_window/header_bar.rs`）：`280px` 宽度下设备信息折行，暗色模式选中辨识度偏弱。
  10. **环境体检页底部按钮比例失衡**（`setup_guide.rs`）：ADB 就绪后次要按钮「重新检测」仍占 `flex_1` 约 70% 宽，主按钮「进入启动页 ↗」被挤在最右侧。
  11. **启动页应用列表无滚动条时右边界内缩**（`launcher.rs`）：固定 `pr_2p5()` 导致列表卡片短于上下输入框与主按钮。

## 目标定义

- 系统性修复上述 11 项桌面端 UI 排版、裁切、对齐与样式缺陷，覆盖主工作区、网络请求窗口、ADB 命令中心、启动页与环境体检页，在浅色与深色双模式下保持视觉统一、无裁切、无误挤压，并通过单元测试、桌面 E2E 与全量质量门禁验证。

## 已确认决策

- **修复范围**：全量修复上述 11 项实测确认的桌面 UI 缺陷。
- **基准分支**：基于 `valiantyan/feat-integrate-agent-scaffold` 创建特性分支 `fix/ui-layout-and-style-polish`，PR 目标分支指向 `valiantyan/feat-integrate-agent-scaffold`。
- **审批节奏**：已获维护者一次性确认需求与验收范围（提速通道），分别完整落盘 `01-clarification.md` 与 `02-requirements.md` 审批元数据。

## 范围边界与 Non-Goals

- 不改动端侧 Android JVMTI 探针（`agent-android` / `agent-native`）与 Wire 协议。
- 不改动 `inspector-adb` / `inspector-source` 底层采集与索引逻辑。
- 不新增外部 crate 依赖，严守生产代码单文件 `< 1,000` 行上限与既有 AccessKit `accessibility_id` 契约。

## 待决问题

- 无
