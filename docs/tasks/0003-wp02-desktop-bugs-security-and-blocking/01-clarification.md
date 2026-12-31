- Task-ID: 0003-wp02-desktop-bugs-security-and-blocking
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- **Wire cURL 可复现性与命令注入风险**：`inspector-protocol/src/network.rs` 的 `format_curl()` 保留 `Content-Length`/`Transfer-Encoding` 请求头却美化 JSON 请求体、带 `Accept-Encoding: gzip/deflate/br` 时未追加 `--compressed`、对多行 `--data-raw` 续行插入 `"  "` 空格破坏 XML/非 JSON/签名字节，且直接拼接未校验/未转义的 HTTP `method` 存在 Shell 命令注入隐患。
- **属性热改与 Diff 抽屉闭环损坏**：`state/properties.rs` 的 `reset_single_property` 调用 `apply_property_edit`（走 `SetProperty`）伪造还原，导致异步反向回插 Diff、节点持续标脏并覆盖原 `Drawable`；快速连点不同属性被 `edit_seq` 跳过快照时漏写 `edit_diffs`；画布 Hit Stack 对只读/Compose 节点仍展示「隐藏」按钮，且隐藏未选中骨架节点因 `properties` 为空漏记 `edit_diffs`。
- **网络窗断连白屏与历史顺序乱序**：目标 App 崩溃/断连时 `events.rs` 递增 `session_gen` 却保留了记录，但 `NetworkWindowStore::sync` 见 `session_gen` 变化即清空状态并直接返回空 `display_rows` 造成网络窗白屏；`NetworkRingBuffer::upsert` 在历史回放（`GetNetworkHistory`）时无条件 `push_front` 可能把最新实时请求顶到队尾先被淘汰，且未阻止 `Pending` 覆盖已 `Completed`/`Failed` 的终态记录。
- **ADB 窗口并发竞态、主线程阻塞、深拷贝与命令目录缺陷**：`AdbWindowView::execute_now` 缺少 `run_gen` 代际校验，重跑命令时旧取消回调将 `running_handle` 置 `None` 进而误杀新命令；`refresh_devices`/`refresh_processes_for` 绑定调用方 `Window` 句柄，关闭 ADB 子窗导致主窗永久锁死在 `ScanningDevices`；`launch_interactive_terminal` 在主线程同步执行 `osascript.status()`；每帧深拷贝 `adb_history`、`adb_logs` 与 `dirty_nodes`；ADB 命令目录存在 `logcat` 默认 `"-t 200"` 破坏流式、`start-server --one-device` 全局参数后置与 `screencap` 历史重跑丢失 `binary_save_dir` 三处缺陷；`command_runner.rs` 存在 `Condvar::wait_timeout().unwrap()`、线程创建失败泄漏子进程、终端命令 `serial` 未校验控制字符/换行及 Windows 路径误用 POSIX 单引号。
- **桌面端安全、死锁与状态栏收口缺口**：`property_panel.rs::parse_rgba_u32` 未校验 `s.is_ascii()` 遇多字节 UTF-8 切片 Panic；`inspector-source/src/ide.rs` 使用 `.stderr(Stdio::piped())` 且不读管道存在 64KB 死锁；`inspector-adb/src/session.rs` 未校验/转义完整 `proc.package_name` 且 `recv_timeout` 混淆 `Disconnected` 与 `TimedOut`；`adb_client.rs` 未校验 `cmd.len() <= 0xFFFF`；`SourceConfig::save_to` 复用固定 `json.tmp.<pid>` 存在并发写 `ENOENT`/损坏风险；`events.rs` 排空满 128 条 logcat 未续发 `wake_tx` 导致尾批滞留且断连未清空 `edit_diffs`/`show_diff_drawer`；35+ 处绕过 `set_status()` 直改 `status_text` 且依赖子串猜色启发式；连接探针成功后未同步下发 `set_auto_sync(this.auto_refresh)`。

## 目标定义

- 彻底清零 WP-02 范围内的桌面端高危 Bug、安全注入、主线程阻塞、大对象每帧深拷贝与状态失真，并通过离线 Rust 单测、Shift-Left 变异反证及在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 桌面 E2E 完整闭环验证。

## 已确认决策

- 按维护者预先批准范围（`remediation-and-optimization-plan.md` WP-02）在独立特性分支 `fix/wp02-desktop-bugs-security-and-blocking` 实施交付，保持版本号 `v3.4.1` 不变。
- `reset_single_property` 直接接入 WP-01 已就绪的 `InspectorSession::reset_property(node_id, &key)`，同步清理 `edit_diffs`（含 `width`/`width_mode` 与 `height`/`height_mode` 共享基线键）。
- 严格遵守 `scripts/check-project.sh` 生产代码行数基线（默认 `<=1000`，`hierarchy_tree.rs <=1113`，`state/session.rs <=1037`，`property_panel.rs <=1017`）与 `docs/invariants.md` 主线程零阻塞 I/O 及缓存释放不变量。
- 所有桌面与探针 E2E 仅使用公开包 `com.google.samples.apps.nowinandroid.demo.debug`（通过 `AUI_E2E_PKG` 显式注入），严禁在代码、任务文档或 `evidence/*.log` 中出现任何外部私有包名。
- 严禁修改 12 个 `AgentScaffold` 上游锁定脚本与手改 `05-e2e-report.md`；保留 `target/` 编译缓存。

## 范围边界与 Non-Goals

- 不涉及 WP-03（冷启 Shader 预编译、2MB cURL 虚拟化预览、全流式导出）或 WP-07/WP-08（视觉对比度重设计、顶栏重构、全量窗口快捷键）。
- 不修改端侧探针 Java/C 源码（WP-01 已合入基线）。
- 不升级应用版本号（保持 `3.4.1`）。

## 待决问题

无
