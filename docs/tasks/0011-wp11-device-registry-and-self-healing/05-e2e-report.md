# 05 E2E 验收报告（0011-wp11-device-registry-and-self-healing）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 5 | Passed: 5 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0011-wp11-device-registry-and-self-healing`
- Executed-At: `2026-12-31T04:58:29Z`
- Acceptance-SHA256: `084c073598aecc2c42cdb6315ccd244e3a70533f5ff5a0af491d3053849b55fc`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03 | `inspector-adb` 全量离线单元测试全绿：覆盖 `check_adb_health_at` 回环 Smart Socket `host:version` 首查与 `ConnectionRefused` 回退、`DeviceRegistry` 回环 `host:track-devices-l` + 静态 `getprop` 缓存 + `track-jdwp` 增量更新与设备下线线程/资源清理 + 热读 `< 0.2 ms`、单 Shell 冷部署脚本（去 `rm -f`、原子 `chmod 555/444`、多用户、非法包名拦截）与紧凑轮询 `[5, 5, 10, 15, 20, ...]` ms、以及 `command_runner` Smart Socket 路由/回环流式输出与取消中止/二进制落盘/`serial` 防注入 | e2e | PASS | `evidence/AC-01.log` | inspector-adb 离线单测全绿（45/45）：覆盖 check_adb_health_at Smart Socket 首查与回退、DeviceRegistry 回环 track-devices-l/静态 getprop/track-jdwp 增量与离线清理/<0.2ms 热读、单 Shell 冷部署（去 rm -f、chmod 555/444、多用户、防注入）与紧凑轮询、以及 command_runner Smart Socket 路由/流式/中止/二进制落盘/serial 防注入 |
| AC-02 | REQ-04 | `inspector-app` `SessionSupervisor` 状态机离线单元测试全绿：覆盖 `[200, 500, 1000]ms` 指数退避序列、用户主动断开/切进程取消自愈、陈旧 `session_gen`/`heal_gen` 拦截、目标存活自愈恢复以及 3 次重试耗尽干净收口（不触发清空网络缓冲） | e2e | PASS | `evidence/AC-02.log` | inspector-app SessionSupervisor 状态机离线单测全绿：覆盖 [200, 500, 1000]ms 指数退避、主动断开取消、陈旧 session_gen/heal_gen 拦截、首跳自愈成功与 3 次耗尽干净收口 |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 物理真机 `PFGM00` 运行 `cargo run -p inspector-app --example bench_wp11 -- --pkg com.example.inspectordemo` 全绿通过：实测并输出 `check_adb_health < 1 ms`、`DeviceRegistry` 热发现 `< 0.2 ms`、单 `sync:` 后台预推幂等跳过与预推命中单 Shell 冷部署分阶段耗时拆解，以及真机单客户端抢占闪断下 `try_reconnect_existing` 毫秒级会话恢复 | e2e | PASS | `evidence/AC-03.log` | 物理真机 PFGM00（com.example.inspectordemo）实测 bench_wp11 全绿：check_adb_health < 1 ms、DeviceRegistry 热发现 < 0.2 ms、单 sync 预推幂等跳过与预推命中单 Shell 冷部署（0 fallback sync、保留 /data/local/tmp 复用）、真机闪断直连自愈与 Smart Socket 命令执行全部达标 |
| AC-04 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/adb-command-center.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp11-registry-and-self-healing.e2e.ts`），验证单管线启动发现、ADB 命令中心 Smart Socket 执行与中止、WP-02 强杀 App 后网络窗断连保活，以及工作区存活闪断自动自愈恢复会话与快照 100% 绿灯 | e2e | PASS | `evidence/AC-04.log` | 物理真机 PFGM00（com.example.inspectordemo）实测通过 4 套桌面 E2E（21/21）：涵盖 WP-11 工作区存活闪断自动自愈恢复会话与快照、Smart Socket 命令中心执行与中止、WP-02 强杀 App 后网络窗断连保活及主工作区全链路零回归 |
| AC-05 | REQ-03, REQ-05 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：全仓 Rust 生产文件 `< 1,000` 行、`Cargo.lock` 零新增外部第三方 crate、版本号保持 `3.4.1`、`docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md` 与 `docs/architecture.md` 同步更新、全部冻结任务与 E2E 校验通过 | e2e | PASS | `evidence/AC-05.log` | CI=true ./scripts/check-project.sh (--locked) 全绿：全仓 Rust 生产文件 < 1,000 行、Cargo.lock 零新增外部 crate、版本号保持 3.4.1、ADR-0002 与 architecture.md 同步更新、全部 11 个冻结任务与 E2E 校验通过 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 5115 | `be35a98ee6299eb1ce9a8401ae5af13070b4bff70d38cc34b46cd23f65a6b0a7` |
| AC-02 | `evidence/AC-02.log` | 1241 | `4687e627d5432821126e530f642b0d204d5ff2ea59a0bb379725d5e397dca717` |
| AC-03 | `evidence/AC-03.log` | 1633 | `1ff8d73b2ce2ae1718398e043d0c000a738f0759f0cb80a096782e810bcf3962` |
| AC-04 | `evidence/AC-04.log` | 5937 | `b1848e1c52f5650a10a2edbe8e209c12cea4c94d4d6e659dad915dfee034a25d` |
| AC-05 | `evidence/AC-05.log` | 22002 | `5714b87afcf6425ba5e08d2d98f160f4f3836e67811ffa8711f41f5cbb18037f` |
