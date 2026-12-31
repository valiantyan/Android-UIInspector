# Android UI Inspector 领域词汇表

桌面端调试器与端侧探针的统一领域词汇，用于在不侵入目标 APK 的前提下检视实时视图树、热改内存属性、跳转本地源码并抓取进程内 HTTP 流量。

## Language

**Probe**（探针）:
注入到可调试 Android 进程内的零依赖 Native JVMTI 加载器与 Java 代理，通过抽象本地套接字暴露实时 UI 与网络调试能力。
_Avoid_: plugin, SDK

**Skeleton Snapshot**（骨架快照）:
仅包含窗口几何、节点标识、边界、可见性与摘要标签的轻量树状快照，不包含每个节点的完整属性列表。
_Avoid_: full snapshot, raw dump

**Node Properties**（节点属性）:
围绕 **Skeleton Snapshot** 中当前选中节点按需拉取的可编辑与只读属性明细列表。
_Avoid_: node dump, full attributes

**Application Request Headers**（应用层请求头）:
目标 App 代码在传输层拦截器标准化或补全请求之前附带的 HTTP 请求头（OkHttp `Pending`/建连前失败阶段及 `HttpURLConnection` 抓包均显式标注 `application` 阶段）。
_Avoid_: raw headers, initial headers

**Wire Request Headers**（网络层请求头）:
经传输层拦截器（OkHttp `BridgeInterceptor` 与 `networkInterceptors`）处理后真正发送到网络线上的最终 HTTP 请求头（标注 `wire` 阶段）。
_Avoid_: real headers, final raw headers

**Delta Update**（增量更新）:
用于在请求完成后更新 `Pending` 记录状态与响应数据、并省略已发送请求体的后续事件；`request_headers` 为空时继承 `Pending` 旧头（并保留其 `application` 阶段标记），非空时覆盖为 **Wire Request Headers**。
_Avoid_: patch record, partial overwrite

**Session Epoch**（会话世代，`session_gen` / `network_session_epoch`）:
`session_gen` 在每次连接、切换或断开目标进程时单调递增，用于隔离异步 RPC 回调；`network_session_epoch` 仅在切换目标 App 或显式清空网络记录时递增，用于触发网络窗口缓存重置与解除 **Pin Freeze**（目标进程闪退断连时保持 `network_session_epoch` 不变，保留崩溃前已捕获的请求供排查）。
_Avoid_: session id, refresh tick

**Read-Only Fallback**（只读降级）:
当 **Probe** 无法挂载（如 Release 包、ROM 限制或 API < 26）时，基于 `screencap` 与 `uiautomator` 工作的只读检视模式。
_Avoid_: offline mode, mock mode

**Pin Freeze**（固定冻结）:
网络窗口中围绕已固定请求冻结可见列表顺序的模式，避免后台持续抓包将当前查看卡片顶出屏幕，同时允许在飞请求原地更新。
_Avoid_: pause capture, list lock

## Relationships

- **Probe** 产出 **Skeleton Snapshot** 帧与按需的 **Node Properties**；不可用时桌面端进入 **Read-Only Fallback**。
- `Pending` 网络记录初始携带 **Application Request Headers**，完成后由 **Delta Update** 收敛状态并按需替换为 **Wire Request Headers**。
- `network_session_epoch` 递增会使网络窗口缓存失效，并自动解除当前的 **Pin Freeze**；目标 App 异常断连仅递增 `session_gen`，不清空已抓到的网络记录。

## Flagged ambiguities

- **暂停采集 vs. Pin Freeze**：暂停采集会停止在 **Probe** 侧收集新请求；**Pin Freeze** 仍继续在后台抓包，仅稳定当前列表展示顺序。
- **热修改 vs. 源码修改**：属性热改仅作用于目标进程内存对象，永远不会修改本地源码文件。
