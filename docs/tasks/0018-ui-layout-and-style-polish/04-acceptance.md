- Task-ID: 0018-ui-layout-and-style-polish
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0018-ui-layout-and-style-polish` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05, REQ-06 | `inspector-app` 离线单元测试全绿（`cargo test --locked -p inspector-app`），覆盖 IDE 菜单选中态匹配、cURL 紧凑行格式化/尾部反斜杠附着、启动页列表右侧内边距条件、以及所有既有布局/主题/渲染测试无回归 | e2e | - |
| AC-02 | REQ-01, REQ-02, REQ-05 | 桌面 E2E（`tests/ui-layout-polish.e2e.ts`）全绿通过，覆盖实时画面顶栏「乐观预览」「全部边框」在默认态与「取色中」状态下完整落入左侧面板无右端裁切、控件树搜索框自适应宽度、属性面板步进控件与数值框等高且双列间距充足、IDE 下拉菜单正常展开与交互、环境体检页就绪态主按钮「进入启动页 ↗」宽于次要按钮且单行排布 | e2e | - |
| AC-03 | REQ-04 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）全绿通过，验证加宽目录栏与设备切换弹窗后 ADB 命令中心所有表单无裁切、目录切换、高危拦截与真机命令执行全部通过 | e2e | - |
| AC-04 | REQ-03, REQ-06 | 桌面 E2E（`tests/network-curl-window.e2e.ts`）全绿通过且全量质量门禁 `CI=true ./scripts/check-project.sh` 退出码为 0（含生产代码单文件 `< 1,000` 行、`AgentPureSelfTest`、`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | - |
