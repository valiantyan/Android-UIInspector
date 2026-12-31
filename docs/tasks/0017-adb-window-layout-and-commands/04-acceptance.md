- Task-ID: 0017-adb-window-layout-and-commands
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0017-adb-window-layout-and-commands` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-03, REQ-04, REQ-05 | 离线单元与契约测试全绿（`cargo test -p inspector-adb -p inspector-app`）：覆盖 `install`/`install_multiple`/`install_multi_package` 默认不含 `-g`、`dumpsys` 切换 `-l`/空默认参数、`am_start` 空参拒绝与 URI 安全引用、`settings_cmd` 非 `list` 必填校验、`reconnect offline` 不注入 `-s`、`shell_custom` 保留引号与空格、`logcat -c` 互斥收敛、`format_command_preview` 全量 shell 元字符引用、响应式表单高度边界计算及安装确认系统提示 | e2e | - |
| AC-02 | REQ-01, REQ-02 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）验证 ADB 命令中心多参数表单布局无裁切：`push`、`install`、`am_start` 切换后，末尾参数输入框及「选择文件…」按钮完整可见无截断，预览栏与执行按钮不被长路径挤压，既有全部 ADB 命令中心 E2E 用例（常用目录、`devices -l`、高危拦截、`get-state`、收藏、停止流式命令）100% 回归通过 | e2e | - |
| AC-03 | REQ-03, REQ-04 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）在在线真机上验证 ADB 命令修复：`install` 默认预览不含 `-g`；`dumpsys` 切换 `-l` 与 `window` 执行返回 `exit 0` 且输出非空无报错；`am_start` 未填目标参数时禁用执行并提示缺少参数；`shell_custom` 执行含引号与空格的命令在设备端输出正确结果；`reconnect` 切换 `offline` 时预览为 `adb reconnect offline`（不含 `-s`） | e2e | - |
| AC-04 | REQ-05 | 全量质量门禁 `CI=true ./scripts/check.sh` 退出码为 0（含 `verify-tasks.py --all`、生产代码行数 `< 1,000`、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | - |
