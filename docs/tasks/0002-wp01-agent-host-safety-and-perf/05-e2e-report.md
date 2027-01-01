# 05 E2E 验收报告（0002-wp01-agent-host-safety-and-perf）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 5 | Passed: 5 | Failed: 0 | Missing: 0
- Runner: `command+probe`
- Command: `./scripts/e2e-project.sh docs/tasks/0002-wp01-agent-host-safety-and-perf`
- Executed-At: `2026-12-30T12:40:12Z`
- Acceptance-SHA256: `1909688857908fb4dcbe4d372d38044c7e2018bdd48bebf00c94c0dd9725f98f`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | Host-JVM 自测验证 SSE (`<5ms` 透出)、50MB 未知长度上传安全拒绝（分配 `<=3MB`）、`URL("https://a.com:443/x").equals(URL("https://a.com/x")) == true`、`UrlConnectionHook` `request_headers_stage`/隐式建连/204/4xx 防 Pending 与缓冲区释放、CJK 精确计费、满 2MB UTF-8 截断、截断 gzip 保留前缀 + deflate 解压、`pendingNetEvents` 16 MiB 上限与 `frameBaos` 缩容全通过 | e2e | PASS | `evidence/host-jvm-and-contracts.log` | Host-JVM 自测通过网络宿主零伤害全项校验（SSE <5ms、50MB 未知长度上传拒绝、URL.equals、UrlConnectionHook 隐式建连/204/404/释放缓冲、CJK 精确计费、满 2MB UTF-8 截断、截断 gzip/deflate 与 16 MiB 队列上限） |
| AC-02 | REQ-02 | Host-JVM 自测验证 150 层嵌套 `FastJsonWriter` 不越界、无锁 `ExposedBaos` 前缀预留零拷贝、`TextView` `charAt` 截断、`WindowCollector` 坐标快路径与裁剪逻辑、`ComposeBindings` 直读 `MutableVector.content[]` 及删除全树 `modifier.toString()` 全部通过 | e2e | PASS | `evidence/host-jvm-and-contracts.log` | Host-JVM 自测通过树采集与序列化快赢全项校验（150 层深树 FastJsonWriter、无锁 ExposedBaos 前缀预留与缩容、TextView charAt 截断、O(1) 坐标与裁剪算法、ComposeBindings 直读 MutableVector.content[] 与去全树 modifier.toString()） |
| AC-03 | REQ-03 | `./scripts/build-agent.sh` 三架构 `.so` + `aui_agent.dex` 编译通过且 ELF 校验满足 `PT_LOAD p_align == 0x4000`、导出 `Agent_OnAttach`、业务函数零 `@plt`；Host-JVM 自测验证 `FrameIo.releaseThreadLocals()`/`deflater.finished()`、`NodeRegistry` 取消守卫/弱引用清理与反射缓存容量上限全部通过 | e2e | PASS | `evidence/AC-03.log` | 三架构 JVMTI 加载器与 aui_agent.dex 构建通过，ELF 检验全部满足 PT_LOAD 16KB 对齐、导出 Agent_OnAttach 与业务函数零 @plt |
| AC-04 | REQ-04 | Host-JVM 自测与 Rust 工作区单测验证 `Pong` 版本/哈希向后兼容反序列化与失配检测、`ResetProperty` 往返编解码与 `PropertyMutator` 单属性还原（保留原基线/`Drawable`、`text_size_sp` raw px 基线、RTL margin、`null` 字符串、先校验后保存）、`session.rs` 控制命令错误检查与 `logcat.rs` `AuiAgentNet:V` 过滤全通过 | e2e | PASS | `evidence/AC-04.log` | Rust 协议与 ADB 单测全绿（Pong 向后兼容与失配检测、ResetProperty 往返编解码、控制命令 AgentMessage::Error 校验与 AuiAgentNet:V logcat 过滤） |
| AC-05 | REQ-05 | 在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 跑通探针 E2E（验证 `Pong` 版本/哈希握手、`ResetProperty` 单属性还原、`fastPathHits` 实测统计与坐标精度、连续重连后内存与 FD 稳定及 `AuiAgentNet` logcat 可见性），全日志零外部私有包名且 `./scripts/check.sh` 全绿 | e2e | PASS | `evidence/AC-05.log` | 在线模拟器公开包 NowInAndroid 跑通探针 E2E（Pong 握手与单客户端抢占、ResetProperty 原生单属性还原、fastPath>=80% 且 verifyMismatches=0、50× 重连零 FD 泄漏与 AuiAgentNet 日志可见） |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/host-jvm-and-contracts.log` | 10123 | `b4d1e1c5521e6ea7274d2961a8c0736a55f436a95df1798615dc18a653652545` |
| AC-02 | `evidence/host-jvm-and-contracts.log` | 10123 | `b4d1e1c5521e6ea7274d2961a8c0736a55f436a95df1798615dc18a653652545` |
| AC-03 | `evidence/AC-03.log` | 3433 | `36a373db4e35a1a0c4f42b07ef5b77ccab53a7254af74db6e30f826af675b921` |
| AC-04 | `evidence/AC-04.log` | 3962 | `75e50506fddd0c17f45ad3358310f0c22d6fe39875d1fdc2ce5347e85fea4bc5` |
| AC-05 | `evidence/AC-05.log` | 3183 | `d753908758050d89b1738244a6cc3c74e65e2e9b067f14a6cac679bff8a2e419` |
