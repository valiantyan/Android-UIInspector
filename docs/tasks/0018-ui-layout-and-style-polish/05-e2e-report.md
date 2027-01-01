# 05 E2E 验收报告（0018-ui-layout-and-style-polish）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 4 | Passed: 4 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0018-ui-layout-and-style-polish`
- Executed-At: `2026-12-31T15:11:13Z`
- Acceptance-SHA256: `a8398c6314ecdf2851fd379d24b5d4e2953c7492b59c24c7a042e609084c5893`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05, REQ-06 | `inspector-app` 离线单元测试全绿（`cargo test --locked -p inspector-app`），覆盖 IDE 菜单选中态匹配、cURL 紧凑行格式化/尾部反斜杠附着、启动页列表右侧内边距条件、以及所有既有布局/主题/渲染测试无回归 | e2e | PASS | `evidence/AC-01.log` | inspector-app 离线单元测试全绿（覆盖 IDE 选中态匹配、cURL 紧凑折行反斜杠附着、启动页滚动留白条件及全部既有单测） |
| AC-02 | REQ-01, REQ-02, REQ-05 | 桌面 E2E（`tests/ui-layout-polish.e2e.ts`）全绿通过，覆盖实时画面顶栏「乐观预览」「全部边框」在默认态与「取色中」状态下完整落入左侧面板无右端裁切、控件树搜索框自适应宽度、属性面板步进控件与数值框等高且双列间距充足、IDE 下拉菜单正常展开与交互、环境体检页就绪态主按钮「进入启动页 ↗」宽于次要按钮且单行排布 | e2e | PASS | `evidence/AC-02.log` | 桌面真机 E2E 2/2 通过：环境体检页主按钮主导布局、实时画面默认与取色态零裁切、属性步进控件等高与双列间距、IDE 下拉菜单展开均实测通过 |
| AC-03 | REQ-04 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）全绿通过，验证加宽目录栏与设备切换弹窗后 ADB 命令中心所有表单无裁切、目录切换、高危拦截与真机命令执行全部通过 | e2e | PASS | `evidence/AC-03.log` | ADB 命令中心桌面真机 E2E 6/6 全绿回归：加宽目录栏与设备弹窗后所有表单无裁切、目录切换与真机执行全部通过 |
| AC-04 | REQ-03, REQ-06 | 桌面 E2E（`tests/network-curl-window.e2e.ts`）全绿通过且全量质量门禁 `CI=true ./scripts/check-project.sh` 退出码为 0（含生产代码单文件 `< 1,000` 行、`AgentPureSelfTest`、`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | PASS | `evidence/AC-04.log` | 网络请求窗口桌面真机 E2E 全绿通过且 CI=true ./scripts/check-project.sh 全量门禁退出码为 0 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 12098 | `913ede1d4a91fb5fd96ed30bf18f07e46aef85167f0a0c2f7e61d71e27715840` |
| AC-02 | `evidence/AC-02.log` | 1327 | `d0ae4693740880dfbc765a0c95656ba4baf2dec71efe15eff49c5c73fc9ddfd6` |
| AC-03 | `evidence/AC-03.log` | 2013 | `a0113740b51d33bb01f1641609b0a496f4c885813ae6102bfb87beae7e4a1fc2` |
| AC-04 | `evidence/AC-04.log` | 28459 | `30ad1890b0e670240fac95ea1a4afb7a41b552548f95d9415de32cbd78451569` |
