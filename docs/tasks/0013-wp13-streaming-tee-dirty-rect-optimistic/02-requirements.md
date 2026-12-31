- Task-ID: 0013-wp13-streaming-tee-dirty-rect-optimistic
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 端侧新增 `StreamingNetworkTee.java` 与 `BinaryNetFrame.java`：用零依赖 JDK `Proxy` 包装 `okio.Source` 实现非阻塞流式 Tee（32 KiB 分块池、2 MiB 上限停止拷贝直通、强混淆/反射缺失自动安全降级），提供 `BoundedCountingSink` 硬锁未知长度上传 2 MiB 上限且不消费一次性流；新增载荷分离二进制帧 `MSG_NET_EVENT_BIN`、`MSG_NET_HISTORY_BIN`（逐条流式发帧）与 `MSG_NET_BODY_CHUNK_BIN`（>256 KiB 先推元数据秒显再 64 KiB 低优分片灌入，桌面点击查看发高优 `FetchNetworkBody` 立即提权）；保留 v1 JSON 兼容；同步更新 `docs/adr/0004-dual-layer-okhttp-and-urlhandler-network-capture.md` | P0 |
| REQ-02 | 像素层提速与时序修正：在 `ScreenCapturer.java` / `WireV2Session.java` / `inspector-protocol` / `state/screenshot.rs` 落地 64-bit 帧内容哈希跳过（静止发 0B `MSG_FRAME_UNCHANGED`，桌面零解码复用）、API 26 公开 `PixelCopy(srcRect)` 无损脏矩形局部块（`MSG_SCREENSHOT_DIRTY_BIN`，桌面精确合成并保持吸色 `ΔRGB = 0`）、修复 `NodeRegistry.awaitNextFrame` 确保在 `ViewRootImpl` Traversal 提交渲染帧后再执行 `PixelCopy`，以及 `PropertyMutator` 区分纯渲染型（仅 `invalidate()`）与布局型属性 | P0 |
| REQ-03 | 端侧新增独立 `ReflectCache.java`（按 `Class<?>` 弱键隔离多 ClassLoader，供 `ComposeInspector`/`OkHttpHook`/`ViewInspector`/`StreamingNetworkTee` 复用）与 `ProbeCircuitBreaker.java`（8 ms 主线程软预算早停 + 150 ms 硬超时，连续 2 次超时或捕获 OOM 自动熔断退让关闭 Compose 反射/自动同步/抓包并释放缓冲池，支持重连/手动恢复）；最后一个客户端断开后自动暂停 `NetworkCaptureManager` 进入 0-alloc 透传态，重连恢复 | P0 |
| REQ-04 | 桌面端落地 `< 1 ms` `OptimisticCanvasOverlay`（绘制 `padding`/`margin` 色带、`bg_color` 色块、`alpha`/隐藏轮廓、变换预测框）与 `OptimisticEditStore` 预测状态机：连点 `+/-` 或属性编辑立即本地更新并发送轻量 `SetProperty(await_frame: false)`（端侧直回 `PropertyUpdated.node`），停手 80–120 ms 防抖尾追单次脏矩形截屏校准并清除预测层，RPC 失败按 `edit_seq` 精确回滚；在 `SourceConfig` 与画布顶栏提供一键开关退回同步校准模式 | P0 |
| REQ-05 | 补齐 Host-JVM `NetworkPerfBench.java`（`ThreadMXBean.getThreadAllocatedBytes` 实测 2 MiB ASCII/CJK 总分配 `<= 3 MiB` 与 100 req/s + 13.6 MB/s 限速回环 `Ping` P99 `< 15 ms`）、Java↔Rust 跨端二进制网络帧与脏矩形夹具互操作、`ReflectCache` 多 ClassLoader / `ProbeCircuitBreaker` 熔断 / 断连 0-alloc 透传单测，以及桌面乐观叠加层 `< 1 ms` 更新/尾追校准/`edit_seq` 回滚单测 | P0 |
| REQ-06 | 在 Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测验证：① `SetProperty(bg_color=#00FF00)` 脏矩形像素中心精确 `#00FF00`（`ΔRGB = 0`）且字节远小于全屏、静止帧命中 `FrameUnchanged` (0B)；② 列表 Fling 10s 挂载前后 `dumpsys gfxinfo com.example.inspectordemo framestats` 对比验证 `Δp95 < 0.5 ms`；③ 桌面核心 E2E（`desktop-inspector`、`network-curl-window`、`wp02-desktop-fixes`、`wp09-render-isolation` 及新增 WP-13 乐观渲染/同步切换 E2E）全绿零回归；重建并验证三架构 `.so` 与 `aui_agent.dex` 且 `CI=true ./scripts/check.sh` 全绿（保持版本 `3.4.1`、零新增外部 crate、全仓生产文件 `< 1,000` 行） | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-05 | 运行 Host-JVM `agent-android/test/NetworkPerfBench.java`（使用 `ThreadMXBean.getThreadAllocatedBytes`）全绿：2 MiB ASCII 与 2 MiB CJK 经流式 Tee + `MSG_NET_EVENT_BIN` 端侧总分配严格 `<= 3 MiB`；50 MiB 未知长度上传经 `BoundedCountingSink` 分配 `<= 3 MiB`；100 req/s 并发 + 13.6 MB/s 令牌桶限速回环下 `Ping` P99 `< 15 ms` | e2e | - |
| AC-02 | REQ-01, REQ-02, REQ-03, REQ-05 | Host-JVM `AgentPureSelfTest` 覆盖 `StreamingNetworkTee`（含混淆降级）、`BoundedCountingSink`、`ReflectCache` 多 ClassLoader 隔离、`ProbeCircuitBreaker`（8ms 软预算 / 连续 2 次超时 / OOM 熔断与恢复）、断连 0-alloc 透传、`PropertyMutator` 渲染/布局分离，并产出 `MSG_NET_EVENT_BIN` / `MSG_NET_HISTORY_BIN` / `MSG_NET_BODY_CHUNK_BIN` / `MSG_SCREENSHOT_DIRTY_BIN` 二进制夹具经 Rust 全量工作区单测反向全字段解码校验通过 | e2e | - |
| AC-03 | REQ-02, REQ-04, REQ-05 | Rust 桌面端离线单测全绿：脏矩形 PNG 合成到 `ScreenshotSurface`（NV12 & BGRA）保持吸色 `ΔRGB = 0`；`OptimisticEditStore` 连点 `+1dp` 乐观预测状态更新耗时 `< 1 ms`、停手 80–120 ms 防抖校准清除预测层、RPC 失败按 `edit_seq` 精确回滚且不覆盖更新序列、一键开关退回同步校准模式生效 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测探针 E2E 全绿：`SetProperty(bg_color=#00FF00)` 后回传脏矩形中心像素精确等于 `#00FF00`（`ΔRGB = 0`）且脏矩形字节远小于全屏截屏；静止画面命中 0B `FrameUnchanged`；Wire v2 载荷分离网络历史与增量快照全绿 | e2e | - |
| AC-05 | REQ-03, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）执行列表 Fling 10s 挂载前后 `dumpsys gfxinfo com.example.inspectordemo framestats` 对比实测，验证 `Δp95 < 0.5 ms` | e2e | - |
| AC-06 | REQ-04, REQ-06 | Android 物理真机（`com.example.inspectordemo`，实测 `CPH2385` / API 31）实测通过核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts`、`tests/network-curl-window.e2e.ts`、`tests/wp02-desktop-fixes.e2e.ts`、`tests/wp09-render-isolation.e2e.ts` 及新增 `tests/wp13-optimistic-overlay.e2e.ts`），验证 `< 1 ms` 乐观叠加层、同步切换开关与全部既有桌面能力零回归 | e2e | - |
| AC-07 | REQ-01, REQ-06 | `./scripts/build-agent.sh` 重建三架构 `.so`（16KB 对齐、0 `@plt`）与 `aui_agent.dex` 且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：ADR-0004、`docs/architecture.md` 与 `docs/invariants.md` 同步更新、版本号 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓生产文件 `< 1,000` 行 | e2e | - |
