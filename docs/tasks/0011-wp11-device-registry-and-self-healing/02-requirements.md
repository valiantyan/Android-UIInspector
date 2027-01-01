- Task-ID: 0011-wp11-device-registry-and-self-healing
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | `check_adb_health` Smart Socket 首查与启动管线合并：`crates/inspector-adb/src/discovery.rs` 中 `check_adb_health`（及暴露供单测直调的 `check_adb_health_at`）优先直连 Smart Socket `host:version`（~0.15 ms）并用 `stat()`/`PATH` 检查可执行 `adb` 二进制，仅在 `ConnectionRefused` 或直连失败时回退 CLI 启动/诊断；桌面端启动页（`state/discovery.rs` + `state/mod.rs`）合并健康检查 + 设备发现 + 首选设备进程预热为单后台管线，消除三段串行瀑布 | P0 |
| REQ-02 | 常驻 `DeviceRegistry`：在 `crates/inspector-adb/src/device_registry.rs` 实现常驻设备与进程注册表，订阅 `host:track-devices-l` 直接解析维护完整在线设备表（不再丢弃 payload 后重复全量轮询），首次见到在线设备时缓存静态 `getprop`（`ro.product.model`/`ro.product.cpu.abi`/`ro.build.version.sdk`，后续热读 0 IPC），为每台在线设备维护常驻 `track-jdwp` 后台增量流更新可调试进程内存表（带优雅退出与设备离线资源清理，零线程/FD 泄漏），提供 `< 0.2 ms` 热读 API 并经既有 `WakeCallback` 直推桌面 UI | P0 |
| REQ-03 | 后台单 `sync:` 预推、单 `shell:` 冷部署与 `command_runner` Smart Socket 直连：设备上线时在 `DeviceRegistry` 后台以单条 `sync:` 会话（`STAT` 跳重 + `SEND`）预推带内容哈希的 `.so`/`.dex` 到 `/data/local/tmp/`；`probe_deploy.rs` + `session.rs` 移除 `/data/local/tmp/` 的 `rm -f` 实现跨 App 复用，将 ABI 探测 + `code_cache` 原子 `chmod 555`/`444` 部署 + `attach-agent` 合并为 **1 条 `shell:`**（未命中预推时按需回退单 `sync:` 推送），并采用紧凑轮询步进 `[5, 5, 10, 15, 20, ...]` ms；`command_runner` + `command_runner_socket.rs` 将 `shell`/`exec-out`/`logcat`/`devices` 优先直连 Smart Socket 执行（严格保留超时、流式逐行回调、取消中止、二进制输出落盘、`serial` 防注入与异常回退；`install`/`push`/`pull`/`start-server`/`kill-server`/`connect` 等保持 CLI）；同步更新 `docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md` 与 `docs/architecture.md` | P0 |
| REQ-04 | 桌面端 `SessionSupervisor` 自动退避自愈：新增 `crates/inspector-app/src/state/supervisor.rs`（接入 `state/session.rs`、`state/events.rs`、`state/stores.rs`、`state/mod.rs`、`views/toolbar.rs`），工作区活跃会话发生非预期连接闪断时自动按指数退避 `[200ms, 500ms, 1000ms]` 最多 3 次重试恢复探针会话与最新快照（每次校验 `session_gen`/`heal_gen` 与用户取消标记防陈旧任务错绑）；目标进程存活时 `<= 300ms` 自动恢复会话、刷新快照并在状态栏显示自愈提示；目标进程已退出或设备拔线时经探测确认后干净收口为断连态且绝不清空网络窗已捕获记录（100% 兼容 WP-02 断连保活） | P0 |
| REQ-05 | 全面离线单测、物理真机 `PFGM00` 基准与自动自愈 E2E、>= 4 项 Shift-Left 变异反证及完整门禁闭环：提供 `crates/inspector-app/examples/bench_wp11.rs` 在真机 `PFGM00`（`com.example.inspectordemo`）实测 `check_adb_health < 1 ms`、热发现 `< 0.2 ms`、预推命中单 Shell 冷部署拆解与直连自愈；跑通核心桌面 E2E 回归（`desktop-inspector`、`adb-command-center`、`wp02-desktop-fixes`、`wp11-registry-and-self-healing`）；完成 >= 4 项变异反证并通过 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh`（全仓 Rust 生产文件 `< 1,000` 行、版本号 `3.4.1`、零新增 crate） | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03 | `inspector-adb` 全量离线单元测试全绿：覆盖 `check_adb_health_at` 回环 Smart Socket `host:version` 首查与 `ConnectionRefused` 回退、`DeviceRegistry` 回环 `host:track-devices-l` + 静态 `getprop` 缓存 + `track-jdwp` 增量更新与设备下线线程/资源清理 + 热读 `< 0.2 ms`、单 Shell 冷部署脚本（去 `rm -f`、原子 `chmod 555/444`、多用户、非法包名拦截）与紧凑轮询 `[5, 5, 10, 15, 20, ...]` ms、以及 `command_runner` Smart Socket 路由/回环流式输出与取消中止/二进制落盘/`serial` 防注入 | e2e | - |
| AC-02 | REQ-04 | `inspector-app` `SessionSupervisor` 状态机离线单元测试全绿：覆盖 `[200, 500, 1000]ms` 指数退避序列、用户主动断开/切进程取消自愈、陈旧 `session_gen`/`heal_gen` 拦截、目标存活自愈恢复以及 3 次重试耗尽干净收口（不触发清空网络缓冲） | e2e | - |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 物理真机 `PFGM00` 运行 `cargo run -p inspector-app --example bench_wp11 -- --pkg com.example.inspectordemo` 全绿通过：实测并输出 `check_adb_health < 1 ms`、`DeviceRegistry` 热发现 `< 0.2 ms`、单 `sync:` 后台预推幂等跳过与预推命中单 Shell 冷部署分阶段耗时拆解，以及真机单客户端抢占闪断下 `try_reconnect_existing` 毫秒级会话恢复 | e2e | - |
| AC-04 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/adb-command-center.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp11-registry-and-self-healing.e2e.ts`），验证单管线启动发现、ADB 命令中心 Smart Socket 执行与中止、WP-02 强杀 App 后网络窗断连保活，以及工作区存活闪断自动自愈恢复会话与快照 100% 绿灯 | e2e | - |
| AC-05 | REQ-03, REQ-05 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：全仓 Rust 生产文件 `< 1,000` 行、`Cargo.lock` 零新增外部第三方 crate、版本号保持 `3.4.1`、`docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md` 与 `docs/architecture.md` 同步更新、全部冻结任务与 E2E 校验通过 | e2e | - |
