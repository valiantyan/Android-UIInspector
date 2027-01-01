- Task-ID: 0013-wp13-streaming-tee-dirty-rect-optimistic
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- **端侧网络抓包高分配与串行拼帧**：当前 `OkHttpHook` 通过 `response.peekBody(2MB + 1)` 同步缓冲响应、经 `new String(..., UTF-8)` 转为 UTF-16 再走 `org.json` 二次转义，单条 2 MiB JSON 在端侧产生 16×–28× 瞬时分配；`GetNetworkHistory` 将全部历史记录一次性拼接为单帧发送，易引发大内存抖动与队头阻塞。
- **像素层全屏传输冗余与 VSync 竞态**：`GetSnapshot` 与属性热改后始终抓取并压缩整屏 JPEG（占端侧耗时 80–88%），静止画面仍重复编码传输；`NodeRegistry.awaitNextFrame` 仅挂接 `Choreographer.postFrameCallback`（`CALLBACK_ANIMATION` 阶段，早于 `CALLBACK_TRAVERSAL`），导致热改 `bg_color` 后 `PixelCopy` 存在抓到旧帧的竞态；`PropertyMutator` 对纯渲染属性（`alpha`/`bg_color`/`text_color`/变换）也无条件调用 `requestLayout()`。
- **端侧反射缓存多 ClassLoader 碰撞与缺主线程硬预算熔断**：反射缓存散落寄生于 `ComposeInspector` / `OkHttpHook`；主线程采集缺少 8 ms 软预算早停与 150 ms 硬超时熔断机制（现为 5,000 ms ANR 风险边缘值）；客户端断开后网络 Hook 仍继续缓冲分配未进入 0-alloc 透传态。
- **桌面属性热改感知延迟高**：连点 `+/-` 或提交属性需等待端侧往返与全屏截屏落地，感知延迟 60–120 ms，缺乏 `< 1 ms` 本地 DevTools 风格预测叠加层与防抖尾追校准。

## 目标定义

- 完成 Phase 5 收官工作包 **WP-13**，实现：
  1. 端侧零依赖 JDK `Proxy` `okio.Source` 非阻塞流式 Tee（32 KiB 分块池、2 MiB 上限透传、混淆自动降级）+ `BoundedCountingSink`（未知长度上传硬锁 2 MiB 不吞流）+ **`MSG_NET_EVENT_BIN` / `MSG_NET_HISTORY_BIN` / `MSG_NET_BODY_CHUNK_BIN`** 载荷分离二进制帧（元数据 `FastJsonWriter` + 原始 UTF-8 `byte[]` 零转义，历史逐条流式发帧，>256 KiB 先推元数据再 64 KiB 低优分片并支持点击提权拉取），同步更新 ADR-0004；
  2. 像素层 64-bit 内容哈希静止跳过（0B `MSG_FRAME_UNCHANGED`）+ API 26 公开 `PixelCopy(srcRect)` 无损脏矩形局部块（`MSG_SCREENSHOT_DIRTY_BIN`）+ 桌面 `ScreenshotSurface` 脏矩形合成与吸色 `ΔRGB = 0` + 修复 `awaitNextFrame` Traversal 后提交时序 + `PropertyMutator` 渲染型属性仅 `invalidate()`；
  3. 独立 `ReflectCache.java`（按 `Class<?>` 弱键隔离多 ClassLoader）+ `ProbeCircuitBreaker.java`（8 ms 软预算早停 / 150 ms 硬超时，连续 2 次超时或 OOM 自动熔断退让清池并支持恢复）+ 断连自动暂停 `NetworkCaptureManager` 进入 0-alloc 透传态；
  4. 桌面 `< 1 ms` `OptimisticCanvasOverlay`（`padding`/`margin` 色带、`bg_color` 色块、`alpha`/隐藏轮廓、变换预测框）+ `SetProperty(await_frame: false)` + 80–120 ms 防抖尾追单次脏矩形校准 + RPC 失败按 `edit_seq` 精确回滚 + 一键退回同步校准开关。

## 已确认决策

- **载荷分离零拷贝网络帧**：端侧 `StoredEntry` 保留元数据 UTF-8 字节与 32 KiB 分块原始 UTF-8 体数据（不经 UTF-16 `String` 与 JSON-in-JSON 二次转义），经 `BinaryNetFrame` + `MuxTransport` 直接分片写出，2 MiB ASCII 与 2 MiB CJK 端侧累计分配均严格 `<= 3 MiB`；同步保留 v1 JSON 探针兼容。
- **无损脏矩形与精准吸色**：API 26+ 公开 `PixelCopy.request(window, srcRect, dstBmp, ...)` 抓取修改节点脏矩形并编码为无损 PNG 块（`MSG_SCREENSHOT_DIRTY_BIN`）；桌面合入 `ScreenshotSurface` 同步刷新渲染与精确 BGRA 吸色缓冲区，保证吸色 `ΔRGB = 0`；无变化静止帧返回 0B `MSG_FRAME_UNCHANGED` 零解码复用。
- **端侧熔断与 0-alloc 断连透传**：主线程采集遵守 8 ms 软预算早停与 150 ms 硬超时，连续 2 次超时或捕获 `OutOfMemoryError` 自动开启熔断（停 Compose 反射/自动同步/抓包并清全部缓冲池）；最后一个客户端断开后自动暂停抓包进入 0-alloc 透传态，重连恢复。
- **桌面乐观叠加层与回滚护栏**：默认启用 `< 1 ms` `OptimisticCanvasOverlay` 与 100 ms（80–120 ms 窗口内）防抖尾追脏矩形校准，在 `SourceConfig`（`#[serde(default = "default_true")]`）与画布栏提供一键开关退回同步校准模式；RPC 失败仅按 `edit_seq` 精确回滚对应编辑，不误伤更新序列。
- **约束红线**：保持版本号 `3.4.1`；零新增外部第三方 crate（`Cargo.lock` 零新增外部包）；全仓生产文件严格 `< 1,000` 行（除既有 `UrlConnectionHook.java` <= 1224）；严禁修改 12 个 `AgentScaffold` 锁定脚本；零外部私有包名。

## 范围边界与 Non-Goals

- 不包含 Phase 6 范围的 200K 源码 `mmap` 索引（WP-14）、`shell` UID `app_process` 只读降级 Helper（WP-15）或剥离 `gpui-component`（WP-16）。
- 不修改版本号与发版脚本（保持 `3.4.1`），不引入任何第三方 Java 或 Rust 外部依赖。

## 待决问题

- 无
