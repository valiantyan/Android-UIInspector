- Task-ID: 0017-adb-window-layout-and-commands

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-03, REQ-04 | 修复 `inspector-adb` 命令目录与构建逻辑：将 `install` / `install_multiple` / `install_multi_package` 的 `-g` 改为 `default_on: false`；精简过长参数标签并将格式提示移入 placeholder；修复 `dumpsys` 默认空参数及 `-l` 忽略附带参数、`am_start` 至少一项必填与 `-d` URI 远端 shell 安全引用、`settings_cmd` 非 `list` 必填校验、`reconnect offline` 免注 `-s`、`shell_custom` 整串传递不剥离引号、`logcat -c` 省略冲突参数、`format_command_preview` 补齐 POSIX/zsh 元字符转义 | `crates/inspector-adb/src/command_catalog/specs.rs`, `crates/inspector-adb/src/command_catalog/specs_device.rs`, `crates/inspector-adb/src/command_catalog/mod.rs` |
| TASK-02 | REQ-03, REQ-04 | 在 `inspector-app` 状态层补充 `pre_run_hint`（为 `install` / `install-multiple` / `install-multi-package` 输出设备确认系统提示）、响应式参数区高度计算纯函数 `adb_form_params_max_height`、`bugreport` 默认下载目录预填与 `target_serial` 精确跟随 `-s` 注入状态 | `crates/inspector-app/src/state/adb_commands.rs`, `crates/inspector-app/src/views/adb_window/mod.rs` |
| TASK-03 | REQ-01, REQ-02 | 重构 `runner_pane.rs` 表单与预览区排版：移除硬编码 `.max_h(px(80.0))` 改为基于窗口视口高度的响应式上限；放宽参数标签列宽至 `136px` 消除截断；优化 `adb-cmd-preview` 长命令折行/溢出控制与右侧按钮组 `flex_shrink_0` 防挤压；保持全量 AccessKit ID、单文件 `< 1,000` 行及无热路径重绘退化 | `crates/inspector-app/src/views/adb_window/runner_pane.rs`, `crates/inspector-app/src/views/adb_window/mod.rs` |
| TASK-04 | REQ-05 | 补齐 `inspector-adb` 与 `inspector-app` 离线单元测试并执行 Shift-Left 临时撤销反证；扩充 `tests/adb-command-center.e2e.ts` 覆盖多参数表单无裁切布局校验及 `install`/`dumpsys`/`am_start`/`shell_custom`/`reconnect` 实机与预览校验；冻结 `04-acceptance.md`、编写 `e2e-plan.json`，运行 `./scripts/e2e.sh` 生成 `05-e2e-report.md` 并通过 `CI=true ./scripts/check.sh` | `crates/inspector-adb/src/command_catalog/mod.rs`, `crates/inspector-app/src/state/adb_commands.rs`, `tests/adb-command-center.e2e.ts`, `docs/tasks/0017-adb-window-layout-and-commands/{04-acceptance.md,e2e-plan.json}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（沿用既有 ADB 命令中心与目录术语）
- 是否需要新增或替换 `docs/adr/`：否（不涉及底层探针、协议或渲染隔离架构变更）
- 是否触及 `docs/invariants.md`：否（继续严格遵守主线程零阻塞 I/O 与无热路径全量拷贝不变量）

## 风险与回滚方案

- 风险 1：`runner_pane.rs` 原有 965 行，改动时需严控代码行数在 `< 1,000` 行以内，纯计算函数与单测统一放在 `state/adb_commands.rs`。
- 风险 2：已有 `tests/adb-command-center.e2e.ts` 依赖特定 `accessibility_id` 与原始栏 placeholder，重构布局时完整保留所有既有 ID 与角色契约。
- 回滚方案：所有改动均收敛在特性分支 `fix/adb-window-layout-and-commands` 上，如出现异常可直接丢弃或回退该分支提交。
