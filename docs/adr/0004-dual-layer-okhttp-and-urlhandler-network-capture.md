# 双层 OkHttp 代理与 URL.handlers 网络抓包

为了在不修改目标 APK、不安装 MITM 根证书的前提下抓取真实 HTTP/HTTPS 流量，**Probe** 通过 JVMTI 堆标签扫描（`can_tag_objects`）发现存活的 `OkHttpClient` 实例，并注入两层动态 `Proxy` 拦截器：在 `interceptors` 中监听完整调用生命周期并窥探解压后的响应；在 `networkInterceptors` 中观测经 `BridgeInterceptor` 处理后的**网络层请求头（Wire Request Headers）**，确保 `ConnectInterceptor` 之后失败的请求也能保留最终发包头。响应完成时优先读取 `response.networkResponse().request()`，使**增量更新（Delta Update）**覆盖 `Pending` 阶段残留的**应用层请求头（Application Request Headers）**。非 OkHttp 请求则回退到 `URL.handlers` Hook（覆盖 `HttpURLConnection` / `HttpsURLConnection`）。

## 影响与约束（Consequences）
- 严禁在 `GetSnapshot` 中触发会导致 STW 的 JVMTI 堆扫描；OkHttp 扫描仅在启动异步任务及防抖后的显式开关/重扫中执行。
- 目标 App 通过 `newBuilder()` 派生的客户端会自动继承两层已注入拦截器。
