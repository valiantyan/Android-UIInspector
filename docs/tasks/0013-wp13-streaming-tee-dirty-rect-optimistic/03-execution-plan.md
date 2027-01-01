- Task-ID: 0013-wp13-streaming-tee-dirty-rect-optimistic

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-03 | 新增端侧 `ReflectCache.java`（按 `Class<?>` 弱键隔离多 ClassLoader、`SoftReference` 防类加载器泄漏与统一清空接口）与 `ProbeCircuitBreaker.java`（8 ms 主线程软预算早停、150 ms 硬超时、连续 2 次超时或 OOM 自动熔断退让关闭 Compose 反射/自动同步/抓包并释放全部缓冲池、支持重连/手动恢复），并将 `ComposeInspector`、`OkHttpHook`、`FlatTreeCollector`、`PageChangeObserver`、`AgentEntry`、`WireV2Session` 接入，同时实现最后一个客户端断开后 `NetworkCaptureManager` 自动进入 0-alloc 透传态 | `agent-android/src/dev/aui/agent/{ReflectCache,ProbeCircuitBreaker,ComposeInspector,OkHttpHook,FlatTreeCollector,PageChangeObserver,NetworkCaptureManager,AgentEntry,WireV2Session}.java` |
| TASK-02 | REQ-01 | 新增端侧 `StreamingNetworkTee.java`（零依赖 JDK `Proxy` 包装 `okio.Source` 32 KiB 分块池非阻塞 Tee、2 MiB 硬上限直通、强混淆/反射缺失自动降级、`BoundedCountingSink` 2 MiB 硬锁未知长度上传不吞流）与 `BinaryNetFrame.java`（`FastJsonWriter` 元信息 + 原始 UTF-8 `byte[]` 分块直写零二次转义）；升级 `NetworkCaptureManager`、`OkHttpHook`、`MuxTransport`、`WireV2Codec`、`WireV2Session` 支持 `MSG_NET_EVENT_BIN`、`MSG_NET_HISTORY_BIN`（逐条流式发帧）、>256 KiB 元数据优先 + 64 KiB `MSG_NET_BODY_CHUNK_BIN` 低优分片及 `FetchNetworkBody` 提权；保留 v1 JSON 兼容 | `agent-android/src/dev/aui/agent/{StreamingNetworkTee,BinaryNetFrame,NetworkCaptureManager,OkHttpHook,MuxTransport,WireV2Codec,WireV2Session}.java` |
| TASK-03 | REQ-01, REQ-02 | 扩展 `inspector-protocol`（新增 `wire_v2_net.rs` 与 `frame.rs`/`lib.rs` 常量和请求/响应定义）支持载荷分离二进制网络帧、分片重组、`MSG_SCREENSHOT_DIRTY_BIN`、`MSG_FRAME_UNCHANGED`、`SetProperty.await_frame`、`GetDirtyScreenshot` 与 `FetchNetworkBody`；在 `inspector-adb`（`transport_v2.rs`、`session.rs`）落地流式历史接收、>256 KiB 异步体重组与点击提权、脏矩形/静止帧路由与 `SetProperty(await_frame: false)` | `crates/inspector-protocol/src/{frame,lib,wire_v2_net}.rs`, `crates/inspector-adb/src/{transport_v2,session}.rs` |
| TASK-04 | REQ-02 | 在 `ScreenCapturer.java` 新增 64-bit 帧内容哈希跳过（静止发 0B `MSG_FRAME_UNCHANGED`）与 API 26 公开 `PixelCopy(srcRect)` 无损 PNG 脏矩形抓取（`MSG_SCREENSHOT_DIRTY_BIN`）；在 `NodeRegistry.java` 修复 `awaitNextFrame` 为 Traversal 提交后同步避免抓旧帧；在 `PropertyMutator.java` 区分纯渲染型（仅 `invalidate()`）与布局型属性；在 `WireV2Session.java` 接入 `GetDirtyScreenshot` 与 `SetProperty(await_frame: false)` 直回 `PropertyUpdated.node`；在桌面 `state/screenshot.rs` 与 `state/snapshot.rs` 实现脏矩形精确合成（NV12/BGRA 吸色 `ΔRGB = 0`）与 `FrameUnchanged` 零解码复用 | `agent-android/src/dev/aui/agent/{ScreenCapturer,NodeRegistry,PropertyMutator,WireV2Session}.java`, `crates/inspector-app/src/state/{screenshot,snapshot}.rs` |
| TASK-05 | REQ-04 | 新增桌面 `state/optimistic.rs` 与 `views/optimistic_overlay.rs` 实现 `< 1 ms` `OptimisticCanvasOverlay`（`padding`/`margin` 色带、`bg_color` 色块、`alpha`/隐藏轮廓、变换预测框）与 `OptimisticEditStore` 预测/防抖尾追（100 ms 单次脏矩形校准）/`edit_seq` 精确失败回滚；在 `inspector-source/src/config.rs` 与 `views/screen_canvas.rs` 提供一键开关退回同步校准模式；在 `views/network_window/` 点击查看加载中的大响应体时触发 `FetchNetworkBody` 提权 | `crates/inspector-source/src/config.rs`, `crates/inspector-app/src/state/{optimistic,stores,properties,mod,network,events}.rs`, `crates/inspector-app/src/views/{optimistic_overlay,screen_canvas,canvas_overlay,mod}.rs`, `crates/inspector-app/src/views/network_window/mod.rs` |
| TASK-06 | REQ-05, REQ-06 | 编写 `agent-android/test/NetworkPerfBench.java`、扩充 `AgentPureSelfTest.java` 与 Rust 跨端夹具/单测；为 `sample-app` 补充底部轻量可滚列表区支持真机高刷 Fling 10s `dumpsys gfxinfo` 对比并实测脏矩形 `#00FF00` / `FrameUnchanged` / 5 套桌面 E2E；更新 ADR-0004、`docs/architecture.md`、`docs/invariants.md`；执行 >= 4 项 Shift-Left 变异反证；重建探针产物、冻结 `04-acceptance.md`、编写 `e2e-plan.json`、运行 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh` | `agent-android/test/{NetworkPerfBench,AgentPureSelfTest}.java`, `crates/inspector-app/examples/e2e.rs`, `sample-app/src/com/example/inspectordemo/MainActivity.java`, `tests/wp13-optimistic-overlay.e2e.ts`, `docs/adr/0004-dual-layer-okhttp-and-urlhandler-network-capture.md`, `docs/architecture.md`, `docs/invariants.md`, `scripts/check-project.sh` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（沿用现有 Wire Request Headers / Delta Update / Skeleton Snapshot / Node Properties 领域词汇）。
- 是否需要新增或替换 `docs/adr/`：更新既有 `docs/adr/0004-dual-layer-okhttp-and-urlhandler-network-capture.md`（补充 `okio.Source` Proxy 流式 Tee、`BoundedCountingSink` 与载荷分离二进制帧决策及降级边界）。
- 是否触及 `docs/invariants.md`：是（补充端侧 8ms/150ms 硬预算熔断、断连 0-alloc 透传、无损脏矩形精确吸色与 `<1ms` 乐观叠加层防乱序回滚约束）。

## 风险与回滚方案

- **风险 1（目标 App 混淆导致 `okio.Source` 反射签名变化）**：`StreamingNetworkTee` 在反射缺失或 Proxy 包装异常时自动回落现有 `peekResponseBodySafe` / 元数据安全模式，绝不吞流或抛异常至宿主线程。
- **风险 2（`OptimisticCanvasOverlay` 在复杂 `ConstraintLayout` 下预测框短暂偏移）**：明确采用 DevTools 虚线预测样式、保留 `edit_seq` 防乱序与失败精确回滚、停手 100 ms 强制以真机脏矩形像素与真实树坐标无缝覆盖，并在 `SourceConfig` + 画布顶栏提供一键开关退回同步校准模式。
- **风险 3（150 ms 硬超时或 8 ms 软预算误触发）**：仅主线程采集超过 8 ms 早停非核心分支（仍返回核心视图树）、连续 2 次硬超时或 OOM 才开启熔断，且新会话重连或手动恢复立即复位。
- **回滚方案**：全部改动收敛于特性分支 `perf/wp13-streaming-tee-dirty-rect-optimistic`，可整分支回退至 WP-12 基线 `c69ab9c`，零新增外部依赖且保持版本号 `3.4.1`。
