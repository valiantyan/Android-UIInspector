# 双层 OkHttp 代理、流式 Tee 与载荷分离二进制网络抓包

为了在不修改目标 APK、不安装 MITM 根证书的前提下抓取真实 HTTP/HTTPS 流量，**Probe** 通过 JVMTI 堆标签扫描（`can_tag_objects`）发现存活的 `OkHttpClient` 实例，并注入两层动态 `Proxy` 拦截器：在 `interceptors` 中监听完整调用生命周期；在 `networkInterceptors` 中观测经 `BridgeInterceptor` 处理后的**网络层请求头（Wire Request Headers）**，确保 `ConnectInterceptor` 之后失败的请求也能保留最终发包头。响应完成时优先读取 `response.networkResponse().request()`，使**增量更新（Delta Update）**覆盖 `Pending` 阶段残留的**应用层请求头（Application Request Headers）**。非 OkHttp 请求则回退到 `URL.handlers` Hook（覆盖 `HttpURLConnection` / `HttpsURLConnection`）。

## 流式 Tee 与载荷分离二进制帧（WP-13 升级）
为根治旧版 `response.peekBody(2MB + 1)` + UTF-16 `String` + `org.json` 二次转义导致的 16×–28×（34–56.6 MiB）端侧瞬时分配、SSE 阻塞及 `GetNetworkHistory` 64 MiB 整帧拼接泄漏，Wire v2 网络通道升级为：
1. **零依赖 JDK `Proxy` `okio.Source` 非阻塞流式 Tee（`StreamingNetworkTee`）**：拦截响应时使用动态 `Proxy` 包装 `okio.Source`，按 32 KiB 分块池（`ChunkedBytes`）边读边旁路拷贝至多 2 MiB，达到上限即停止拷贝直接 0-alloc 透传；流式 SSE/NDJSON 直接旁路；当目标 App 经强混淆缺少标准 `okio.Source` 反射签名时自动安全降级至 `peekResponseBodyRawSafe` / 元信息模式，绝不破坏宿主响应流。
2. **`BoundedCountingSink` 上传硬上限**：对可重放请求体（含未知长度 `contentLength < 0` 且 `isOneShot() == false`）通过 `BoundedCountingSink` 硬锁 2 MiB 捕获上限并精确统计总字节，一次性流或未验证流严格不消费。
3. **载荷分离二进制帧（`BinaryNetFrame` + `wire_v2_net.rs`）**：新增 `MSG_NET_EVENT_BIN`（`msg_type = 8`）、`MSG_NET_HISTORY_BIN`（`msg_type = 9`）与 `MSG_NET_BODY_CHUNK_BIN`（`msg_type = 10`）。元信息由 `FastJsonWriter` 写出（~500 B），请求/响应体**直接流式传输原始 UTF-8 `byte[]` 分块**（零 UTF-16 转换、零 JSON-in-JSON 二次转义），使 2 MiB ASCII/CJK 端侧累计分配压降至 `<= 3 MiB`；同时保留 v1 JSON 兼容回退。
4. **逐条流式历史与 >256 KiB 分片提权**：`GetNetworkHistory` / `RescanNetworkClients` 改为逐条流式发送 `MSG_NET_HISTORY_BIN`（彻底消除大历史一次性拼帧）；`> 256 KiB` 大体量响应先秒推元数据，体数据按 64 KiB `MSG_NET_BODY_CHUNK_BIN` 低优灌入，用户在桌面点击查看时发送高优 `FetchNetworkBody` 立即提权拉取，且全链路维持 `Ping` P99 `< 15 ms`。
5. **断连 0-alloc 透传与熔断退让**：最后一个桌面客户端断开连接后自动暂停 `NetworkCaptureManager` 进入 0-alloc 透传态（重连恢复）；触发 `ProbeCircuitBreaker`（连续 2 次 150 ms 主线程硬超时或 OOM）时自动停抓并清空全部历史与 32 KiB 缓冲池。

## 影响与约束（Consequences）
- 严禁在 `GetSnapshot` 中触发会导致 STW 的 JVMTI 堆扫描；OkHttp 扫描仅在启动异步任务及防抖后的显式开关/重扫中执行。
- 目标 App 通过 `newBuilder()` 派生的客户端会自动继承两层已注入拦截器。
- **尾置重排与跨 ClassLoader 去重**：若目标 App 在父客户端被 Hook 后调用 `newBuilder().addInterceptor(...).addNetworkInterceptor(...)`，新业务拦截器会排在继承来的代理之后；`OkHttpHook` 必须通过 `ensureInterceptorAtTail`（及首次拦截时的 `ensureClientTailAligned`）将两层代理保持在队尾，并按处理器类名识别清理跨 `DexClassLoader` 遗留代理，禁止仅凭 `instanceof` 判重后早退；全部反射缓存统一收敛到按 `Class<?>` 弱身份键隔离的 `ReflectCache`。
- **显式区分请求头阶段（`Wire` vs `Application`）**：未到达 `networkInterceptors` 的请求（`Pending`、DNS/TCP/TLS 建连阶段 `Failed`、纯缓存命中）必须标记 `request_headers_stage = Application`，不得冒充 `Wire`；桌面端 `merge_delta_record` 继承 `Pending` 旧头时须保持 `Application` 阶段，UI 展开 cURL 时须给出明确提示。
- **Host-JVM 反射仿真与分配门禁**：任何对 `OkHttpHook`、`StreamingNetworkTee` 或 `BinaryNetFrame` 的修改，必须在 `AgentPureSelfTest.java` 覆盖对应场景并同步校验 Java→Rust `network_contract.json` 与 `wp13_net_dirty_contract.bin` 契约，且须通过 `NetworkPerfBench.java` 2 MiB ASCII/CJK `<= 3 MiB` 分配与 100 req/s + 13.6 MB/s `Ping` P99 `< 15 ms` 门禁。
