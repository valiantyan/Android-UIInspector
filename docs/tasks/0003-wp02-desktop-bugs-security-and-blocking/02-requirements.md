- Task-ID: 0003-wp02-desktop-bugs-security-and-blocking
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | Wire cURL 可复现性与注入修复：`inspector-protocol/src/network.rs` 拆分 UI 预览 `curl_lines()` 与严格可复现的复制/导出 `format_curl()`；不区分大小写过滤 `Content-Length`/`Transfer-Encoding`；检测 `Accept-Encoding` 含 `gzip`/`deflate`/`br` 时追加 `--compressed`；复制/导出保留原始 `request_body` 字节不插入续行空格；HTTP `method` 校验安全 token 否则 POSIX 单引号/ANSI-C 安全转义防注入 | P0 |
| REQ-02 | 属性热改与 Diff 抽屉闭环：`reset_single_property` 改走 `session.reset_property(node_id, &key)` 原生单属性还原且不反向插入 Diff；连点不同属性即使被 `edit_seq` 跳过快照仍记录 `edit_diffs` 与 `dirty_nodes`；Hit Stack 仅对非只读 View 节点显示「隐藏」按钮，且隐藏未选中节点兜底记录 `visibility` 原始值写入 `edit_diffs` | P0 |
| REQ-03 | 网络窗断连保活与历史顺序：新增 `network_session_epoch` 区分会话切换/主动清空与目标进程崩溃断连，断连时不清空网络窗列表且 `NetworkWindowStore::sync` 在 `epoch_changed` 且 `!live_records.is_empty()` 时继续构建 `display_rows`；`NetworkRingBuffer::upsert` 按 `request_id` 降序归位且不以 `Pending` 覆盖已 `Completed`/`Failed` 的终态记录 | P0 |
| REQ-04 | ADB 窗口并发/阻塞/深拷贝与命令目录缺陷清零：`AdbWindowView` 引入 `run_gen` 拦截旧取消/结束回调防止误杀新命令；`refresh_devices`/`refresh_processes_for` 脱离 `Window` 改用实体级 `cx.spawn`；`launch_interactive_terminal` 下沉 `background_executor`；`adb_history` 改 `VecDeque<Arc<AdbHistoryEntry>>` 并保留 `binary_save_dir` 修复 `screencap` 重跑；`adb_logs` 改 `VecDeque<Arc<AdbLogEntry>>`、`dirty_nodes` 改 `Arc<HashSet<u64>>`；修复 `logcat` 默认 `"-T 200"` 与 `start-server --one-device` 全局前置顺序；`command_runner.rs` 消除 `Condvar::wait_timeout().unwrap()`、线程启动失败清理 `child`、校验 `serial` 禁换行/控制字符、Windows 去除 POSIX 单引号 | P0 |
| REQ-05 | 安全、死锁与状态栏收口：`parse_rgba_u32` 补 `s.is_ascii()` 防多字节 UTF-8 Panic；`ide.rs` 改 `.stderr(Stdio::null())` 消 64KB 死锁；`session.rs` 校验完整 `proc.package_name` 并单引号转义且区分 `Disconnected` 与 `TimedOut`；`adb_client.rs` 校验 `cmd.len() <= 0xFFFF` 并区分断连与超时；`SourceConfig::save_to` 改 `json.tmp.<pid>.<seq>` + 串行写锁消除并发竞态；`events.rs` 排空满 128 条 logcat 续发 `wake_tx` 且断连清空 `edit_diffs`/`show_diff_drawer`；私有化 `status_text`/`status_level` 全量改走 `set_status()` 并移除子串猜色启发式；连接探针成功后同步下发 `set_auto_sync(this.auto_refresh)` | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | Rust 单元测试验证 Wire cURL 过滤大小写 `Content-Length`/`Transfer-Encoding`、`Accept-Encoding` 含 `gzip`/`deflate`/`br` 追加 `--compressed`、多行 XML/非 JSON/尾换行 `format_curl()` 保留原始字节不插续行空格，以及恶意 `method` 安全转义防注入全部通过 | e2e | - |
| AC-02 | REQ-02 | 桌面端单元测试验证 `edit_diffs` 连续修改与未选中节点 `visibility` 兜底记录逻辑，并在在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 跑通桌面 E2E 验证 Diff 抽屉单项还原后条目彻底消失且目标 App 保持存活 | e2e | - |
| AC-03 | REQ-03 | 单元测试验证 `NetworkWindowStore::sync` 在断连及新 `network_session_epoch` 且有记录时不白屏、`NetworkRingBuffer::upsert` 历史回放按 `request_id` 降序归位且 `Pending` 不覆盖 `Completed`/`Failed`；在线模拟器公开包跑通桌面 E2E 验证目标 App 强杀断连后网络窗保持已抓列表不白屏且导出菜单与导出仍可用 | e2e | - |
| AC-04 | REQ-04 | 单元测试验证 `AdbWindowView` `run_gen` 拦截旧取消回调不误杀新命令、`adb_history` 保留 `binary_save_dir`、`specs` 命令拼装（`logcat -T 200` 与 `--one-device <serial> start-server`）及 `command_runner` 拒绝含换行/控制字符的 `serial` 与 Windows 无单引号命令；在线模拟器跑通桌面 E2E 验证关闭 ADB 窗口后主窗口刷新设备不锁死 | e2e | - |
| AC-05 | REQ-05 | 单元测试验证 `parse_rgba_u32("颜色ab")` 不 panic、`ide.rs` 大量 stderr 输出零死锁、`SourceConfig::save_to` 20 线程并发写零 `ENOENT`/损坏、`events` 300 条日志突发批量排空与续发唤醒零滞留、`session.rs` 完整包名校验/转义与 `Disconnected` vs `TimedOut` 区分、`adb_client` `>0xFFFF` 拒绝与断连/超时区分，以及状态栏私有化与全量 `./scripts/check.sh` 绿灯通过 | e2e | - |
