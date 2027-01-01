- Task-ID: 0013-wp13-streaming-tee-dirty-rect-optimistic
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0013-wp13-streaming-tee-dirty-rect-optimistic` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-05 | 运行 Host-JVM `agent-android/test/NetworkPerfBench.java`（使用 `ThreadMXBean.getThreadAllocatedBytes`）全绿：2 MiB ASCII 与 2 MiB CJK 经流式 Tee + `MSG_NET_EVENT_BIN` 端侧总分配严格 `<= 3 MiB`；50 MiB 未知长度上传经 `BoundedCountingSink` 分配 `<= 3 MiB`；100 req/s 并发 + 13.6 MB/s 令牌桶限速回环下 `Ping` P99 `< 15 ms` | e2e | - |
| AC-02 | REQ-01, REQ-02, REQ-03, REQ-05 | Host-JVM `AgentPureSelfTest` 覆盖 `StreamingNetworkTee`（含混淆降级）、`BoundedCountingSink`、`ReflectCache` 多 ClassLoader 隔离、`ProbeCircuitBreaker`（8ms 软预算 / 连续 2 次超时 / OOM 熔断与恢复）、断连 0-alloc 透传、`PropertyMutator` 渲染/布局分离，并产出 `MSG_NET_EVENT_BIN` / `MSG_NET_HISTORY_BIN` / `MSG_NET_BODY_CHUNK_BIN` / `MSG_SCREENSHOT_DIRTY_BIN` 二进制夹具经 Rust 全量工作区单测反向全字段解码校验通过 | e2e | - |
| AC-03 | REQ-02, REQ-04, REQ-05 | Rust 桌面端离线单测全绿：脏矩形 PNG 合成到 `ScreenshotSurface`（NV12 & BGRA）保持吸色 `ΔRGB = 0`；`OptimisticEditStore` 连点 `+1dp` 乐观预测状态更新耗时 `< 1 ms`、停手 80–120 ms 防抖校准清除预测层、RPC 失败按 `edit_seq` 精确回滚且不覆盖更新序列、一键开关退回同步校准模式生效 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测探针 E2E 全绿：`SetProperty(bg_color=#00FF00)` 后回传脏矩形中心像素精确等于 `#00FF00`（`ΔRGB = 0`）且脏矩形字节远小于全屏截屏；静止画面命中 0B `FrameUnchanged`；Wire v2 载荷分离网络历史与增量快照全绿 | e2e | - |
| AC-05 | REQ-03, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）执行列表 Fling 10s 挂载前后 `dumpsys gfxinfo com.example.inspectordemo framestats` 对比实测，验证 `Δp95 < 0.5 ms` | e2e | - |
| AC-06 | REQ-04, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/network-curl-window.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp09-render-isolation.e2e.ts` 及新增 `tests/wp13-optimistic-overlay.e2e.ts`），验证 `< 1 ms` 乐观叠加层、同步切换开关与全部既有桌面能力零回归 | e2e | - |
| AC-07 | REQ-01, REQ-06 | `./scripts/build-agent.sh` 重建三架构 `.so`（16KB 对齐、0 `@plt`）与 `aui_agent.dex` 且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：ADR-0004、`docs/architecture.md` 与 `docs/invariants.md` 同步更新、版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行 | e2e | - |
