- Task-ID: 0011-wp11-device-registry-and-self-healing

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01, REQ-02, REQ-03 | 扩展 `adb_client.rs` 暴露 `adb_server_addr`、`host_version_at`、`host_track_devices_l_stream_at`、`device_stream_at`、`device_shell_at` 与单流批量 `device_sync_push_if_missing_batch_at`（`STAT` 跳重 + `SEND`）；升级 `discovery.rs` 实现 `check_adb_health_at` Smart Socket `host:version` 首查 + `stat()` 查可执行文件（仅直连失败/`ConnectionRefused` 回退 CLI）并补齐回环单测 | `crates/inspector-adb/src/adb_client.rs`, `crates/inspector-adb/src/discovery.rs` |
| TASK-02 | REQ-02, REQ-03 | 新增 `crates/inspector-adb/src/probe_deploy.rs` 收敛安全校验、单 `sync:` 预推（保留 `/data/local/tmp/` 跨 App 复用）、单 `shell:` 冷部署脚本生成（合并 ABI 探测 + 原子 `chmod 555`/`444` + `attach-agent`，无 `rm -f`）与紧凑轮询 `[5, 5, 10, 15, 20, ...]` ms；新增 `crates/inspector-adb/src/device_registry.rs` 实现常驻 `DeviceRegistry`（`host:track-devices-l` + 静态 `getprop` 缓存 + 每在线设备常驻 `track-jdwp` 增量进程表 + 离线线程/Socket 清理 + 后台单 `sync:` 预推 + `WakeCallback` 直推）；重构 `session.rs` 接入单 Shell 冷部署与 `InspectorSession::try_reconnect_existing` 并补齐单测 | `crates/inspector-adb/src/probe_deploy.rs`, `crates/inspector-adb/src/device_registry.rs`, `crates/inspector-adb/src/session.rs`, `crates/inspector-adb/src/lib.rs` |
| TASK-03 | REQ-03 | 新增 `crates/inspector-adb/src/command_runner_socket.rs` 并在 `command_runner.rs` 接入 Smart Socket 直连路由（`shell` 优先 `shell,v2,raw:` 分离 stdout/stderr 与退出码并回退 `shell:`、`exec-out` 支持文本与二进制落盘、`logcat` 安全单引号参数、`devices`/`devices -l` 直查 `host:devices[-l]`，`handle.cancel()` 立刻 `shutdown(Shutdown::Both)` 中止；严格校验 `serial` 防注入；`install`/`push`/`pull`/`start-server`/`kill-server`/`connect` 等保持 CLI）并补齐回环单测；更新 ADR-0002 与 `docs/architecture.md` | `crates/inspector-adb/src/command_runner_socket.rs`, `crates/inspector-adb/src/command_runner.rs`, `docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md`, `docs/architecture.md` |
| TASK-04 | REQ-01, REQ-02, REQ-04 | 新增 `crates/inspector-app/src/state/supervisor.rs` 实现 `SessionSupervisor` 状态机（`[200, 500, 1000]ms` 指数退避、代际 `session_gen`/`heal_gen` 与用户取消标记守卫、存活进程 `try_reconnect_existing` `<= 300ms` 自动恢复快照、退出/拔线干净收口且绝不清空 `network_buffer`）与全覆盖状态机单测；将 `DeviceRegistry` 与单后台启动管线接入 `state/{mod,stores,discovery,session,events}.rs` 及 `views/toolbar.rs` | `crates/inspector-app/src/state/supervisor.rs`, `crates/inspector-app/src/state/{mod,stores,discovery,session,events}.rs`, `crates/inspector-app/src/views/toolbar.rs` |
| TASK-05 | REQ-05 | 新增真机实测基准 `crates/inspector-app/examples/bench_wp11.rs` 与桌面自愈 E2E `tests/wp11-registry-and-self-healing.e2e.ts`；在在线物理真机 `PFGM00`（`com.example.inspectordemo`）实测基准指标并跑通核心桌面 E2E 回归；执行 >= 4 项 Shift-Left 变异反证并恢复；冻结 `04-acceptance.md` 与 `e2e-plan.json`，运行 `./scripts/e2e.sh` 产出 `05-e2e-report.md`，运行 `CI=true ./scripts/check.sh` 全部绿灯后提交 | `crates/inspector-app/examples/bench_wp11.rs`, `tests/wp11-registry-and-self-healing.e2e.ts`, `docs/tasks/0011-wp11-device-registry-and-self-healing/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（领域核心词汇保持不变）
- 是否需要新增或替换 `docs/adr/`：是（按 WP-11 范围更新 `docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md`，记录 `check_adb_health` Smart Socket 首查、`DeviceRegistry` `host:track-devices-l`/`track-jdwp` 常驻缓存、单 `sync:` 预推保留与 `command_runner` 高频命令直连 Smart Socket，同时同步更新 `docs/architecture.md`）
- 是否触及 `docs/invariants.md`：严格遵守第 1 节（主线程零阻塞 I/O）、第 2 节（零侵入与 JVMTI 原子部署 `chmod 555`/`444` 不覆盖已映射 `.so`、复用已有探针连接与版本握手）、第 4 节（纯 ADB 降级与拔线断连）与第 6 节（有界缓存、零线程/FD 泄漏）

## 风险与回滚方案

- **主要风险**：
  1. `host:track-devices-l` 或 `shell,v2,raw:` 在极旧 ADB 守护进程/ROM 上可能返回 `FAIL`：保留到 `host:track-devices` / 经典 `shell:` 的优雅回退，确保向后兼容。
  2. `SessionSupervisor` 自动退避重连若在 WP-02 强杀 App 场景误降级为 `ReadOnlyFallback` 或触发 `reset_network_state`，会破坏断连保活语义：通过专用 `InspectorSession::try_reconnect_existing` 仅做已附着探针直连复查，进程不存在时仅按退避收口为 `session = None` 且绝不清空 `network_buffer`，并由 `wp02-desktop-fixes.e2e.ts` 实机回归锁定。
  3. 每在线设备常驻 `track-jdwp` 线程若在设备拔线或 `DeviceRegistry::drop` 时未立刻 `shutdown(Shutdown::Both)`，会导致线程/FD 泄漏或退出阻塞：为每个 worker 持有 `TcpStream` 关闭句柄并在离线/销毁时同步关流、回收线程，并以回环单测断言归零。
- **回滚方案**：全部改动位于独立特性分支 `perf/wp11-device-registry-and-self-healing`，任一验证失败可按文件或整分支回退至基线 `77a6004`。
