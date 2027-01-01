- Task-ID: 0003-wp02-desktop-bugs-security-and-blocking

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 拆分 `NetworkRecord` UI 预览 `curl_lines()` 与可复现复制/导出 `format_curl()`：不区分大小写过滤 `Content-Length`/`Transfer-Encoding`，检测 `Accept-Encoding` 含 `gzip`/`deflate`/`br` 追加 `--compressed`，复制/导出保持原始 `request_body` 字节不插入续行空格，对 HTTP `method` 校验安全 token 或 POSIX 安全转义；`response_view.rs` 兼容空 `value` 的 `--compressed` 渲染并补全单测 | `crates/inspector-protocol/src/network.rs`, `crates/inspector-app/src/views/network_window/response_view.rs` |
| TASK-02 | REQ-02 | `state/properties.rs` 中 `reset_single_property` 切到 `session.reset_property(node_id, &key)` 并联动清理共享基线键与 `edit_diff_seqs`；抽出纯函数确保连点不同属性在 `Ok(None)`/跳过快照时照常写入 `edit_diffs` 与 `dirty_nodes`；`screen_canvas.rs` Hit Stack 仅对非只读 View 节点显示「隐藏」按钮，`apply_property_edit` 对未选中节点 `visibility` 兜底记录原始值并补单测 | `crates/inspector-app/src/state/properties.rs`, `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/views/screen_canvas.rs` |
| TASK-03 | REQ-03 | 新增 `InspectorApp::network_session_epoch` 仅在会话切换/主动清空时递增（断连保持不变）；更新 `views/network_window/{mod,store}.rs` 在 `epoch_changed && !live_records.is_empty()` 时重置缓存后继续构建 `display_rows`；更新 `state/network.rs` `NetworkRingBuffer::upsert` 按 `request_id` 降序归位且禁止 `Pending` 覆盖 `Completed`/`Failed` 终态记录并补单测 | `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/state/network.rs`, `crates/inspector-app/src/views/network_window/mod.rs`, `crates/inspector-app/src/views/network_window/store.rs` |
| TASK-04 | REQ-04 | 在 `state/adb_commands.rs` 抽出可单测的 `AdbRunState` (`run_gen`) 接入 `AdbWindowView::execute_now` 拦截旧回调；`refresh_devices`/`refresh_processes_for` 及关联筛选方法脱离 `Window` 改用实体级 `cx.spawn`；`launch_interactive_terminal` 下沉 `background_executor`；`adb_history` 改 `VecDeque<Arc<AdbHistoryEntry>>` 并保留 `binary_save_dir` 修复 `screencap` 重跑；`adb_logs` 改 `VecDeque<Arc<AdbLogEntry>>`、`dirty_nodes` 改 `Arc<HashSet<u64>>`；修复 `specs_device.rs` `logcat` `"-T 200"` 与 `specs.rs`/`command_catalog/mod.rs` `start-server --one-device` 全局前置顺序；加固 `command_runner.rs` 消除 `wait_timeout().unwrap()`、线程失败清理 `child`、校验 `serial` 禁换行/控制字符、Windows 去除 POSIX 单引号并补单测 | `crates/inspector-app/src/state/adb_commands.rs`, `crates/inspector-app/src/state/session.rs`, `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/views/adb_window/mod.rs`, `crates/inspector-app/src/views/adb_window/runner_pane.rs`, `crates/inspector-app/src/views/log_panel.rs`, `crates/inspector-app/src/views/hierarchy_tree.rs`, `crates/inspector-app/src/views/launcher.rs`, `crates/inspector-adb/src/command_runner.rs`, `crates/inspector-adb/src/command_catalog/mod.rs`, `crates/inspector-adb/src/command_catalog/specs.rs`, `crates/inspector-adb/src/command_catalog/specs_device.rs` |
| TASK-05 | REQ-05 | `property_panel.rs` `parse_rgba_u32` 补 `s.is_ascii()`（不增生产行数）并加单测；`ide.rs` 改 `.stderr(Stdio::null())`；`inspector-adb/src/session.rs` 校验完整 `proc.package_name` 并单引号转义且区分 `RecvTimeoutError::Disconnected` 与 `Timeout`；`adb_client.rs` 校验 `cmd.len() <= 0xFFFF` 并补断连/超时单测；`SourceConfig::save_to` 改 `json.tmp.<pid>.<seq>` + 串行写锁并补 20 线程并发写单测；`events.rs` 抽出可单测 `drain_logcat_batch` 排满 128 条续发 `wake_tx` 且断连清空 `edit_diffs`/`show_diff_drawer`；私有化 `status_text`/`status_level` 全量改走 `set_status()` 并移除子串猜色启发式；连接探针成功后同步下发 `set_auto_sync(this.auto_refresh)` | `crates/inspector-app/src/views/property_panel.rs`, `crates/inspector-source/src/ide.rs`, `crates/inspector-source/src/config.rs`, `crates/inspector-adb/src/session.rs`, `crates/inspector-adb/src/adb_client.rs`, `crates/inspector-app/src/state/events.rs`, `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/state/session.rs`, `crates/inspector-app/src/state/source.rs`, `crates/inspector-app/src/state/properties.rs`, `crates/inspector-app/src/views/screen_canvas.rs`, `crates/inspector-app/src/views/toolbar.rs` |
| TASK-06 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 新增针对性桌面 E2E 用例 `tests/wp02-desktop-fixes.e2e.ts`（显式使用公开包 `com.google.samples.apps.nowinandroid.demo.debug`，覆盖 Diff 抽屉单项还原、目标 App 强杀后网络窗保活且可导出、关闭 ADB 窗口后主窗口刷新不锁死），执行关键修复 Shift-Left 变异反证，冻结 `04-acceptance.md` 与 `e2e-plan.json`，跑通 `./scripts/e2e.sh` 生成 `05-e2e-report.md` 及 `./scripts/check.sh` 全绿 | `tests/wp02-desktop-fixes.e2e.ts`, `docs/tasks/0003-wp02-desktop-bugs-security-and-blocking/04-acceptance.md`, `docs/tasks/0003-wp02-desktop-bugs-security-and-blocking/e2e-plan.json` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（沿用既有领域词汇）。
- 是否需要新增或替换 `docs/adr/`：否（全部改动严格落实既有 ADR-0001 / ADR-0002 / ADR-0003 / ADR-0005）。
- 是否触及 `docs/invariants.md`：是，正向修复主线程零阻塞 I/O（`launch_interactive_terminal` 异步化）、属性精确单键还原（对接 `ResetProperty`）与热路径零全量深拷贝（`Arc` 共享 `adb_history`/`adb_logs`/`dirty_nodes`），不削弱任何不变量。

## 风险与回滚方案

- **风险 1**：热点文件生产行数接近基线上限（`property_panel.rs` 1017/1017、`hierarchy_tree.rs` 1112/1113、`state/session.rs` 1025/1037、`adb_window/mod.rs` 973/1000、`network_window/mod.rs` 979/1000）。
  - **应对**：`parse_rgba_u32` 在原行内加 `s.is_ascii() &&` 零增量；`AdbRunState` 下沉 `state/adb_commands.rs`；全部单测置于 `#[cfg(test)] mod tests` 块内；改动后经 `./scripts/check.sh` 机械验证零超限。
- **风险 2**：桌面 E2E 强杀公开测试包 `com.google.samples.apps.nowinandroid.demo.debug` 可能导致后续用例找不到进程。
  - **应对**：在 `finally` 中重新拉起 `com.google.samples.apps.nowinandroid.demo.debug` 并轮询等待新 PID 就绪，确保环境完全恢复。
- **回滚方案**：本任务位于独立特性分支 `fix/wp02-desktop-bugs-security-and-blocking`，如需回滚可直接重置分支至基线提交 `8adc95f`。
