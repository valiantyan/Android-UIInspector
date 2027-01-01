- Task-ID: 0011-wp11-device-registry-and-self-healing
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 在完成 WP-09（`cfd90fb`）渲染隔离与 `WakeCallback` 注入、WP-10（`77a6004`）24B `JsonTape` 零拷贝引擎后，ADB 发现、冷部署与会话容错链路仍存在四类性能与稳定性瓶颈：
  1. **启动健康检查强 fork CLI + 三段串行瀑布**：`check_adb_health` 每次无条件派生 `adb version` 子进程（15–30 ms），且桌面启动页按 `check_adb_health` → `refresh_devices` → `refresh_processes_for` 三段串行经过主线程调度，拖慢冷/热启就绪。
  2. **设备/进程发现丢弃推送载荷并重复全量轮询**：`watch_device_changes` 仅订阅 `host:track-devices` 并丢弃 payload 后重新拉取 `host:devices-l` + `getprop` + `track-jdwp` + `ps`（24–40 ms/次），未缓存静态只读设备属性，也未维护常驻 `track-jdwp` 进程内存表。
  3. **冷部署多轮 `shell`/`sync` 且用完即删 + 命令中心高频命令走 CLI**：冷附着依次执行 `detect_process_abi`（shell #1）、`fast_attach`（shell #2）、2 次独立 `sync:SEND`、`deploy_and_attach`（shell #3，且执行 `rm -f` 删除 `/data/local/tmp/` 暂存文件导致跨 App 重复推送）与粗粒度轮询 `[10, 15, 25, ...]`；同时 `command_runner` 对 `shell`/`exec-out`/`logcat`/`devices` 仍走 `adb` CLI 子进程。
  4. **工作区非预期闪断缺少自动退避自愈**：当目标进程仍存活但探针连接因瞬时抖动或单客户端抢占断开时，桌面直接永久掉入断连态，需人工点击「重新附着」恢复。

## 目标定义

- 完整闭环交付 **WP-11（常驻 `DeviceRegistry`、单 Shell 预推冷部署与自动自愈）**：
  1. **`check_adb_health` Smart Socket 首查 + 桌面启动单后台管线合并**：`check_adb_health`（及可测 `check_adb_health_at`）优先直连 Smart Socket `host:version`（~0.15 ms）并用 `stat()`/`PATH` 检查 `adb` 二进制，仅在 `ConnectionRefused` 或直连失败时回退 CLI；桌面端启动页将健康检查 + 设备发现 + 首选设备进程预热合并为单后台管线。
  2. **常驻 `DeviceRegistry`**：新增独立模块维护 `host:track-devices-l` 完整在线设备内存表、首次上线缓存静态 `getprop`（`ro.product.model`/`ro.product.cpu.abi`/`ro.build.version.sdk`，后续热读 0 IPC）、每台在线设备常驻 `track-jdwp` 增量更新进程内存表（优雅退出 + 设备下线清理零线程/FD 泄漏），提供 `< 0.2 ms` 热读 API 并经既有 `WakeCallback` 直推桌面 UI。
  3. **后台单 `sync:` 预推 + 单 `shell:` 冷部署 + `command_runner` Smart Socket 直连**：设备上线时在 `DeviceRegistry` 后台以单条 `sync:` 会话（`STAT` 校验跳重 + `SEND`）预推内容哈希 `.so`/`.dex` 到 `/data/local/tmp/`；冷部署移除 `/data/local/tmp/` 的 `rm -f` 实现跨 App 复用，将 ABI 探测 + `code_cache` 原子 `chmod 555`/`444` 拷贝 + `attach-agent` 合并为 **1 条 `shell:`**（未命中预推时按需回退单 `sync:` 推送），并采用紧凑轮询 `[5, 5, 10, 15, 20, ...]` ms；`command_runner` 对高频无外部文件参数的 `shell`/`exec-out`/`logcat`/`devices` 优先直连 Smart Socket（支持 `shell,v2,raw:` 分离 stdout/stderr 与退出码、超时、流式回调、取消中止、二进制落盘、`serial` 防注入与安全回退），同步更新 `docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md` 与 `docs/architecture.md`。
  4. **桌面端 `SessionSupervisor` 自动退避自愈**：新增 `crates/inspector-app/src/state/supervisor.rs`，非预期断连按 `[200ms, 500ms, 1000ms]` 指数退避最多 3 次重试恢复探针会话与最新快照（校验 `session_gen`/`heal_gen` 与用户取消标记）；目标进程存活时 `<= 300ms` 自动恢复并提示状态栏；目标进程退出或拔线干净收口为断连态且绝不清空网络窗已捕获记录（100% 兼容 WP-02）。
  5. **离线单测、真机 PFGM00 基准与 E2E、变异反证与完整门禁闭环**。

## 已确认决策

- 经维护者 `@valiantyan` 按 Phase 4 WP-11 范围预先批准落盘，并明确接受 `/data/local/tmp/` 保留带内容哈希的 `.so`/`.dex` 供跨 App 复用。
- 严格遵守全局红线：不修改 12 个 `AgentScaffold` 锁定脚本；不手改 `05-e2e-report.md`；不将 `verify: e2e` 降级为 `manual`；保持版本号 `3.4.1`；零新增外部第三方 crate（`Cargo.lock` 零新增外部包且 `CI=true ./scripts/check.sh` `--locked` 必过）；全仓 Rust 生产文件 `< 1,000` 行；禁止任何外部私有包名进入代码、文档、测试或证据日志；保留 `target/debug` 缓存。
- 严守 `docs/invariants.md` 安全红线：完整校验 `package_name`/`process_name`/`serial`、POSIX 单引号转义、Android 14+ Safer DCL `chmod 555`/`444` 原子部署不变量、禁止覆盖已映射 `.so`、不破坏 WP-02 强杀 App 后网络窗不白屏保活语义。

## 范围边界与 Non-Goals

- 不修改 Android 端侧 Java/C 探针源码，不改动跨端 JSON 线协议（Phase 5 AUI Wire v2 不在本包范围内）。
- 不升级版本号（保持 `3.4.1`）。
- `install`/`push`/`pull`/`start-server`/`kill-server`/`connect` 等带宿主机文件或守护进程控制语义的 ADB 命令继续保持 CLI 执行。

## 待决问题

- 无
