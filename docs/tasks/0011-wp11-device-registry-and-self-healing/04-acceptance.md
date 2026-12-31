- Task-ID: 0011-wp11-device-registry-and-self-healing
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0011-wp11-device-registry-and-self-healing` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03 | `inspector-adb` 全量离线单元测试全绿：覆盖 `check_adb_health_at` 回环 Smart Socket `host:version` 首查与 `ConnectionRefused` 回退、`DeviceRegistry` 回环 `host:track-devices-l` + 静态 `getprop` 缓存 + `track-jdwp` 增量更新与设备下线线程/资源清理 + 热读 `< 0.2 ms`、单 Shell 冷部署脚本（去 `rm -f`、原子 `chmod 555/444`、多用户、非法包名拦截）与紧凑轮询 `[5, 5, 10, 15, 20, ...]` ms、以及 `command_runner` Smart Socket 路由/回环流式输出与取消中止/二进制落盘/`serial` 防注入 | e2e | - |
| AC-02 | REQ-04 | `inspector-app` `SessionSupervisor` 状态机离线单元测试全绿：覆盖 `[200, 500, 1000]ms` 指数退避序列、用户主动断开/切进程取消自愈、陈旧 `session_gen`/`heal_gen` 拦截、目标存活自愈恢复以及 3 次重试耗尽干净收口（不触发清空网络缓冲） | e2e | - |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 物理真机 `PFGM00` 运行 `cargo run -p inspector-app --example bench_wp11 -- --pkg com.example.inspectordemo` 全绿通过：实测并输出 `check_adb_health < 1 ms`、`DeviceRegistry` 热发现 `< 0.2 ms`、单 `sync:` 后台预推幂等跳过与预推命中单 Shell 冷部署分阶段耗时拆解，以及真机单客户端抢占闪断下 `try_reconnect_existing` 毫秒级会话恢复 | e2e | - |
| AC-04 | REQ-01, REQ-02, REQ-03, REQ-04, REQ-05 | 物理真机 `PFGM00`（`com.example.inspectordemo`）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/adb-command-center.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp11-registry-and-self-healing.e2e.ts`），验证单管线启动发现、ADB 命令中心 Smart Socket 执行与中止、WP-02 强杀 App 后网络窗断连保活，以及工作区存活闪断自动自愈恢复会话与快照 100% 绿灯 | e2e | - |
| AC-05 | REQ-03, REQ-05 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：全仓 Rust 生产文件 `< 1,000` 行、`Cargo.lock` 零新增外部第三方 crate、版本号保持 `3.4.1`、`docs/adr/0002-direct-adb-smart-socket-with-cli-fallback.md` 与 `docs/architecture.md` 同步更新、全部冻结任务与 E2E 校验通过 | e2e | - |
