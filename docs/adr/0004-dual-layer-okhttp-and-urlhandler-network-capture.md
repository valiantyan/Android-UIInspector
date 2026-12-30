# 双层 OkHttp 代理与 URL.handlers 网络抓包

为了在不修改目标 APK、不安装 MITM 根证书的前提下抓取真实 HTTP/HTTPS 流量，**Probe** 通过 JVMTI 堆标签扫描（`can_tag_objects`）发现存活的 `OkHttpClient` 实例，并注入两层动态 `Proxy` 拦截器：在 `interceptors` 中监听完整调用生命周期并窥探解压后的响应；在 `networkInterceptors` 中观测经 `BridgeInterceptor` 处理后的**网络层请求头（Wire Request Headers）**，确保 `ConnectInterceptor` 之后失败的请求也能保留最终发包头。响应完成时优先读取 `response.networkResponse().request()`，使**增量更新（Delta Update）**覆盖 `Pending` 阶段残留的**应用层请求头（Application Request Headers）**。非 OkHttp 请求则回退到 `URL.handlers` Hook（覆盖 `HttpURLConnection` / `HttpsURLConnection`）。

## 影响与约束（Consequences）
- 严禁在 `GetSnapshot` 中触发会导致 STW 的 JVMTI 堆扫描；OkHttp 扫描仅在启动异步任务及防抖后的显式开关/重扫中执行。
- 目标 App 通过 `newBuilder()` 派生的客户端会自动继承两层已注入拦截器。
- **尾置重排与跨 ClassLoader 去重**：若目标 App 在父客户端被 Hook 后调用 `newBuilder().addInterceptor(...).addNetworkInterceptor(...)`，新业务拦截器会排在继承来的代理之后；`OkHttpHook` 必须通过 `ensureInterceptorAtTail`（及首次拦截时的 `ensureClientTailAligned`）将两层代理保持在队尾，并按处理器类名识别清理跨 `DexClassLoader` 遗留代理，禁止仅凭 `instanceof` 判重后早退。
- **显式区分请求头阶段（`Wire` vs `Application`）**：未到达 `networkInterceptors` 的请求（`Pending`、DNS/TCP/TLS 建连阶段 `Failed`、纯缓存命中）必须标记 `request_headers_stage = Application`，不得冒充 `Wire`；桌面端 `merge_delta_record` 继承 `Pending` 旧头时须保持 `Application` 阶段，UI 展开 cURL 时须给出明确提示。
- **Host-JVM 反射仿真门禁**：任何对 `OkHttpHook` 拦截顺序、请求头提取或阶段协议的修改，必须在 `agent-android/test/AgentPureSelfTest.java` 覆盖对应场景并同步校验 Java→Rust `network_contract.json` 契约（由 `./scripts/check.sh` 自动执行）。
