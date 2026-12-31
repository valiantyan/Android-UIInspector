# 05 E2E 验收报告（0013-wp13-streaming-tee-dirty-rect-optimistic）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 7 | Passed: 7 | Failed: 0 | Missing: 0
- Runner: `command+desktop+probe`
- Command: `./scripts/e2e-project.sh docs/tasks/0013-wp13-streaming-tee-dirty-rect-optimistic`
- Executed-At: `2026-12-31T07:13:14Z`
- Acceptance-SHA256: `3418ab7ca35b165a75855a5ab050df683ffbaa26ea8527f03cfd91ff8c583fce`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-05 | 运行 Host-JVM `agent-android/test/NetworkPerfBench.java`（使用 `ThreadMXBean.getThreadAllocatedBytes`）全绿：2 MiB ASCII 与 2 MiB CJK 经流式 Tee + `MSG_NET_EVENT_BIN` 端侧总分配严格 `<= 3 MiB`；50 MiB 未知长度上传经 `BoundedCountingSink` 分配 `<= 3 MiB`；100 req/s 并发 + 13.6 MB/s 令牌桶限速回环下 `Ping` P99 `< 15 ms` | e2e | PASS | `evidence/AC-01.log` | Host-JVM NetworkPerfBench (ThreadMXBean.getThreadAllocatedBytes) 全绿：2 MiB ASCII/CJK 端侧总分配 <= 3 MiB，50 MiB 上传硬锁 2 MiB，断连 1000x 透传 0 B，100 req/s + 13.6 MB/s 回环 Ping P99 < 15 ms |
| AC-02 | REQ-01, REQ-02, REQ-03, REQ-05 | Host-JVM `AgentPureSelfTest` 覆盖 `StreamingNetworkTee`（含混淆降级）、`BoundedCountingSink`、`ReflectCache` 多 ClassLoader 隔离、`ProbeCircuitBreaker`（8ms 软预算 / 连续 2 次超时 / OOM 熔断与恢复）、断连 0-alloc 透传、`PropertyMutator` 渲染/布局分离，并产出 `MSG_NET_EVENT_BIN` / `MSG_NET_HISTORY_BIN` / `MSG_NET_BODY_CHUNK_BIN` / `MSG_SCREENSHOT_DIRTY_BIN` 二进制夹具经 Rust 全量工作区单测反向全字段解码校验通过 | e2e | PASS | `evidence/AC-02.log` | Host-JVM AgentPureSelfTest（505 断言）覆盖 StreamingNetworkTee / BoundedCountingSink / ReflectCache 多 ClassLoader / ProbeCircuitBreaker / 断连 0-alloc / 渲染布局分离并产出 WP-13 二进制契约夹具，经 Rust 全量工作区单测反向全字段解码校验通过 |
| AC-03 | REQ-02, REQ-04, REQ-05 | Rust 桌面端离线单测全绿：脏矩形 PNG 合成到 `ScreenshotSurface`（NV12 & BGRA）保持吸色 `ΔRGB = 0`；`OptimisticEditStore` 连点 `+1dp` 乐观预测状态更新耗时 `< 1 ms`、停手 80–120 ms 防抖校准清除预测层、RPC 失败按 `edit_seq` 精确回滚且不覆盖更新序列、一键开关退回同步校准模式生效 | e2e | PASS | `evidence/AC-03.log` | Rust 桌面端离线单测全绿：脏矩形无损合成保持吸色 ΔRGB = 0，连点 +1dp 乐观预测更新 < 1 ms，停手 100 ms 防抖校准清除预测层，RPC 失败按 edit_seq 精确回滚，一键开关配置序列化生效 |
| AC-04 | REQ-02, REQ-03, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测探针 E2E 全绿：`SetProperty(bg_color=#00FF00)` 后回传脏矩形中心像素精确等于 `#00FF00`（`ΔRGB = 0`）且脏矩形字节远小于全屏截屏；静止画面命中 0B `FrameUnchanged`；Wire v2 载荷分离网络历史与增量快照全绿 | e2e | PASS | `evidence/AC-04.log` | Android 物理真机（com.example.inspectordemo，CPH2385 / API 31）探针 E2E 全绿：SetProperty(bg_color=#00FF00) 脏矩形中心像素与桌面合成吸色均精确等于 #00FF00 (ΔRGB=0) 且字节远小于全屏，静止帧命中 0B FrameUnchanged |
| AC-05 | REQ-03, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）执行列表 Fling 10s 挂载前后 `dumpsys gfxinfo com.example.inspectordemo framestats` 对比实测，验证 `Δp95 < 0.5 ms` | e2e | PASS | `evidence/AC-05.log` | Android 物理真机（com.example.inspectordemo，CPH2385 / API 31）同 PID 列表 Fling 10s 挂载前后 dumpsys gfxinfo framestats 对比通过：UI 线程与 App CPU（UI+RenderThread）Δp95 均 < 0.5 ms |
| AC-06 | REQ-04, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/network-curl-window.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp09-render-isolation.e2e.ts` 及新增 `tests/wp13-optimistic-overlay.e2e.ts`），验证 `< 1 ms` 乐观叠加层、同步切换开关与全部既有桌面能力零回归 | e2e | PASS | `evidence/AC-06.log` | Android 物理真机（com.example.inspectordemo，CPH2385 / API 31）实测通过 5 套桌面 E2E（22/22：desktop-inspector / network-curl-window / wp02-desktop-fixes / wp09-render-isolation / wp13-optimistic-overlay），验证 <1ms 乐观预览叠加层、同步切换开关及既有能力零回归 |
| AC-07 | REQ-01, REQ-06 | `./scripts/build-agent.sh` 重建三架构 `.so`（16KB 对齐、0 `@plt`）与 `aui_agent.dex` 且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：ADR-0004、`docs/architecture.md` 与 `docs/invariants.md` 同步更新、版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行 | e2e | PASS | `evidence/AC-07.log` | ./scripts/build-agent.sh 重建三架构 16KB 对齐零 @plt .so 与 aui_agent.dex 且 CI=true ./scripts/check-project.sh (--locked) 全绿：ADR-0004 / docs/architecture.md / docs/invariants.md 同步更新，版本 3.4.1，Cargo.lock 零新增外部 crate，全仓生产文件 < 1,000 行 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 2094 | `939cb45fc55faa810c49b08f9a4cae74c958f64b90a70c3bcaff02dc92600d57` |
| AC-02 | `evidence/AC-02.log` | 22033 | `7b15ddf1454377e92f3c81b6331e3116214b65ad88ea765b98fce199db6f66fb` |
| AC-03 | `evidence/AC-03.log` | 2514 | `3001c9a170dd1495c8b94d48f17c0ed86dfa1dd1582fb275a101ac1b83cce9cd` |
| AC-04 | `evidence/AC-04.log` | 2019 | `c70f55558c25e287eb6f9c736046fef6674d6565e4606cc974e3aaaca83db06c` |
| AC-05 | `evidence/AC-05.log` | 5423 | `ee9dbe63118392d0f2df4ec8b6e0fbf36d99be8a532f8ee81c562c768decb8ca` |
| AC-06 | `evidence/AC-06.log` | 7438 | `c0126598a58e09e7ccccf0e1260b3860225d91f5e31f76188d5b747665c684ce` |
| AC-07 | `evidence/AC-07.log` | 24363 | `a1df7cf7fa651aa1141b65305fa7c6a25515706d44a2601fa48f9456fa95b732` |
