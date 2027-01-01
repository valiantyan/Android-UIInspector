- Task-ID: 0017-adb-window-layout-and-commands
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 消除 ADB 命令中心参数表单裁切并优化垂直空间分配：移除 `runner_pane.rs` 硬编码的 `.max_h(px(80.0))`，改为基于窗口视口高度的响应式参数区上限计算（默认 720px 窗口高下 `push`、`install`、`am_start`、`screenrecord`、`backup`、`logcat` 等全部内置命令完整展开无裁切且无需微小缝隙滚动；最小 480px 窗口高下平滑滚动同时保证底部控制台可视高度 `>= 110px`） | P0 |
| REQ-02 | 优化表单参数标签、命令预览条与整体视觉层次：收敛过长参数标签并将格式说明移入 placeholder，合理放宽标签列宽以消除 `...` 截断；为 `adb-cmd-preview` 命令预览条增加长命令安全折行/溢出控制与右侧按钮组 `flex_shrink_0` 防挤压保护；理顺原始命令栏、参数表单卡片与控制台卡片的视觉边界与紧凑度，保持既有全部 AccessKit `accessibility_id` 与键盘交互契约兼容 | P0 |
| REQ-03 | 修复 `install` / `install_multiple` / `install_multi_package` 默认 `-g` 导致国产 ROM 安装失败的问题：将三者的 `-g`（授予全部运行时权限）改为 `default_on: false`（保留 `-r`、`-t` 默认开启）；并在执行 APK 安装命令启动时，向控制台输出清晰的 `System` 状态提示（提示用户留意手机端 USB 安装/授权确认框），避免等待设备确认期间界面空白造成卡死错觉 | P0 |
| REQ-04 | 系统性修复全量 54 条内置 ADB 命令巡检出的缺陷：① `dumpsys` 默认清空 `args`（移除硬编码 `"top"`），选中 `-l` 时忽略附带位置参数；② `am_start` 要求至少填写 `action` / `data` / `component` / `extra` 之一，并对 `-d` URI 参数做远端 shell 安全引用；③ `settings_cmd` 除 `list` 外校验键/值必填；④ `reconnect` 选中 `offline` 时不注入 `-s <serial>`；⑤ `shell_custom` 保持整串命令传递不经本地拆词剥离引号；⑥ `bugreport` 留空目录默认预填本机下载目录；⑦ `logcat` 勾选 `-c` 时省略冲突的 `-d`/`-v`/默认 `-T`；⑧ `format_command_preview` 补齐 `? [ ] # ~ { } \ !` 等 POSIX/zsh 元字符引用 | P0 |
| REQ-05 | 离线单测、Shift-Left 变异反证、桌面 E2E 覆盖与全量 CI 门禁：在 `inspector-adb` 与 `inspector-app` 补齐覆盖全部修复点（含参数区响应式高度计算、命令构造与校验、`install` 默认参数与提示、元字符转义）的离线单元测试并执行临时撤销反证；扩充 `tests/adb-command-center.e2e.ts` 覆盖多参数表单无裁切可视校验及核心修复命令实机执行；通过 `./scripts/e2e.sh` 生成 `05-e2e-report.md` 与 `./scripts/check.sh` 全绿门禁 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-03, REQ-04, REQ-05 | 离线单元与契约测试全绿（`cargo test -p inspector-adb -p inspector-app`）：覆盖 `install`/`install_multiple`/`install_multi_package` 默认不含 `-g`、`dumpsys` 切换 `-l`/空默认参数、`am_start` 空参拒绝与 URI 安全引用、`settings_cmd` 非 `list` 必填校验、`reconnect offline` 不注入 `-s`、`shell_custom` 保留引号与空格、`logcat -c` 互斥收敛、`format_command_preview` 全量 shell 元字符引用、响应式表单高度边界计算及安装确认系统提示 | e2e | - |
| AC-02 | REQ-01, REQ-02 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）验证 ADB 命令中心多参数表单布局无裁切：`push`、`install`、`am_start` 切换后，末尾参数输入框及「选择文件…」按钮完整可见无截断，预览栏与执行按钮不被长路径挤压，既有全部 ADB 命令中心 E2E 用例（常用目录、`devices -l`、高危拦截、`get-state`、收藏、停止流式命令）100% 回归通过 | e2e | - |
| AC-03 | REQ-03, REQ-04 | 桌面 E2E（`tests/adb-command-center.e2e.ts`）在在线真机上验证 ADB 命令修复：`install` 默认预览不含 `-g`；`dumpsys` 切换 `-l` 与 `window` 执行返回 `exit 0` 且输出非空无报错；`am_start` 未填目标参数时禁用执行并提示缺少参数；`shell_custom` 执行含引号与空格的命令在设备端输出正确结果；`reconnect` 切换 `offline` 时预览为 `adb reconnect offline`（不含 `-s`） | e2e | - |
| AC-04 | REQ-05 | 全量质量门禁 `CI=true ./scripts/check.sh` 退出码为 0（含 `verify-tasks.py --all`、生产代码行数 `< 1,000`、`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | - |
