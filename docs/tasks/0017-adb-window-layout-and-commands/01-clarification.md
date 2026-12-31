- Task-ID: 0017-adb-window-layout-and-commands
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 关联 GitHub Issue：`#97`
- **UI 裁切与排版问题**：在「ADB 命令中心」独立窗口中，`runner_pane.rs` 将参数表单滚动区硬编码为 `.max_h(px(80.0))`，导致 `push`、`install`、`am_start`、`screenrecord`、`backup`、`logcat` 等包含多行参数或 flags + 输入框的命令，第 2 行输入框和「选择文件…」按钮直接被从中间腰斩裁切，交互严重受损；同时存在参数标签固定 `110px + truncate()` 导致十余个参数名被截断为 `...`、长命令预览条未做溢出保护且右侧执行按钮缺少防挤压约束、表单与控制台垂直高度分配失衡等问题。
- **ADB 命令执行缺陷**：
  - 真机实证（OPPO `PFGM00` / Android 12 / ColorOS `PFGM00_11_C.27`）：`install`、`install_multiple`、`install_multi_package` 默认勾选 `-g`（`INSTALL_GRANT_RUNTIME_PERMISSIONS`），经国产 ROM USB 安装拦截器转交系统安装器二次确认时因安装器无该系统权限直接抛出 `SecurityException`，手机端直接弹出「安装失败」；且等待手机确认期间控制台没有任何提示，容易被误判为卡死。
  - 全量 54 条内置命令巡检另发现：`dumpsys` 切换服务残留默认 `top` 导致 `window`/`meminfo`/`battery`/`-l` 报错；`am_start` / `settings_cmd` 缺少必填参数校验；`shell_custom` 本地拆词剥离引号破坏远端 shell 命令；`reconnect offline` 错注入 `-s`；`bugreport` 留空目录依赖不可靠的当前工作目录；`logcat` 的 `-c` 与默认 `-d -T 200` 冲突；`format_command_preview` 漏转义部分 POSIX/zsh 元字符。

## 目标定义

- 系统性重构「ADB 命令中心」右侧表单与输出区排版，彻底消除所有内置命令的参数行裁切、标签截断与长命令挤压问题；同步修复 `install` 系列默认 `-g` 与安装确认提示以及全量巡检出的内置 ADB 命令缺陷，并通过离线单测与桌面 E2E 回归验证。

## 已确认决策

- **范围聚焦**：本次聚焦「ADB 命令中心」窗口 UI 排版与 `inspector-adb` 全量内置命令目录及执行链路，不改动主窗口与网络请求窗口。
- **安全默认与真机提示**：`install` / `install_multiple` / `install_multi_package` 默认关闭 `-g`（保留 `-r`、`-t` 默认开启），并在发起安装时于控制台输出设备端确认提示。
- **基准分支**：基于 `valiantyan/feat-integrate-agent-scaffold` 创建特性分支 `fix/adb-window-layout-and-commands`，PR 目标分支指向 `valiantyan/feat-integrate-agent-scaffold`。

## 范围边界与 Non-Goals

- 不改动主窗口（Launcher / Workspace）与网络请求独立窗口的布局。
- 不改动端侧 Android JVMTI 探针（`agent-android` / `agent-native`）或 Wire 协议。
- 不新增外部 crate 依赖。

## 待决问题

- 无
