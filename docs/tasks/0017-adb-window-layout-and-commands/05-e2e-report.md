# 05 E2E 验收报告（0017-adb-window-layout-and-commands）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 4 | Passed: 4 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0017-adb-window-layout-and-commands`
- Executed-At: `2026-12-31T11:12:07Z`
- Acceptance-SHA256: `b4db0ac19923a7a7c8fd653670b99dbd2814f930ad03dd3e7e23d8fa35d8db63`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-03, REQ-04, REQ-05 | 离线单元与契约测试全绿（`cargo test -p inspector-adb -p inspector-app`）：覆盖 `install`/`install_multiple`/`install_multi_package` 默认不含 `-g`、`dumpsys` 切换 `-l`/空默认参数、`am_start` 空参拒绝与 URI 安全引用、`settings_cmd` 非 `list` 必填校验、`reconnect offline` 不注入 `-s`、`shell_custom` 保留引号与空格、`logcat -c` 互斥收敛、`format_command_preview` 全量 shell 元字符引用、响应式表单高度边界计算及安装确认系统提示 | e2e | PASS | `evidence/AC-01.log` | inspector-adb 与 inspector-app 离线单元与契约测试全绿（覆盖 install 默认关闭 -g、dumpsys/am_start/settings/reconnect/shell_custom/logcat/preview 修复、响应式表单高度与安装确认提示） |
| AC-02 | REQ-01, REQ-02 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）验证 ADB 命令中心多参数表单布局无裁切：`push`、`install`、`am_start` 切换后，末尾参数输入框及「选择文件…」按钮完整可见无截断，预览栏与执行按钮不被长路径挤压，既有全部 ADB 命令中心 E2E 用例（常用目录、`devices -l`、高危拦截、`get-state`、收藏、停止流式命令）100% 回归通过 | e2e | PASS | `evidence/desktop-adb-command-center-e2e.log` | 桌面真机 E2E 6/6 通过：push/install/am_start 参数表单及选择按钮完整落入可视区无裁切，长路径不挤压执行按钮，既有 4 项 ADB 命令中心用例全绿回归 |
| AC-03 | REQ-03, REQ-04 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）在在线真机上验证 ADB 命令修复：`install` 默认预览不含 `-g`；`dumpsys` 切换 `-l` 与 `window` 执行返回 `exit 0` 且输出非空无报错；`am_start` 未填目标参数时禁用执行并提示缺少参数；`shell_custom` 执行含引号与空格的命令在设备端输出正确结果；`reconnect` 切换 `offline` 时预览为 `adb reconnect offline`（不含 `-s`） | e2e | PASS | `evidence/desktop-adb-command-center-e2e.log` | 桌面真机 E2E 实测通过：install 默认不含 -g、am_start 空参拦截、dumpsys -l 与 window 真机执行 exit 0、shell_custom 引号空格原样执行、reconnect offline 不注入 -s |
| AC-04 | REQ-05 | 全量质量门禁 `CI=true ./scripts/check.sh` 退出码为 0（含 `verify-tasks.py --all`、生产代码行数 `< 1,000`、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | PASS | `evidence/AC-04.log` | CI=true ./scripts/check-project.sh 全绿（版本同步、全仓生产代码 < 1,000 行、AgentPureSelfTest、cargo fmt、cargo clippy -D warnings、cargo test --workspace） |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 3108 | `909c2acb6d0f87007ada47f5ee232d3da4e56a39a15b08b6122b2ec9b8e91094` |
| AC-02 | `evidence/desktop-adb-command-center-e2e.log` | 2019 | `002a9ee5bd173260d41564fcca85c34bb158526e09d9d56cf222179e57f4d36d` |
| AC-03 | `evidence/desktop-adb-command-center-e2e.log` | 2019 | `002a9ee5bd173260d41564fcca85c34bb158526e09d9d56cf222179e57f4d36d` |
| AC-04 | `evidence/AC-04.log` | 25727 | `8c494f37fe76b6a4c8b071632b256e916c202eb7e19be3dd2c40d6f738005f7b` |
