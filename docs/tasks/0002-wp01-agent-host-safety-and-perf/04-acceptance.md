- Task-ID: 0002-wp01-agent-host-safety-and-perf
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0002-wp01-agent-host-safety-and-perf` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | Host-JVM 自测验证 SSE (`<5ms` 透出)、50MB 未知长度上传安全拒绝（分配 `<=3MB`）、`URL("https://a.com:443/x").equals(URL("https://a.com/x")) == true`、`UrlConnectionHook` `request_headers_stage`/隐式建连/204/4xx 防 Pending 与缓冲区释放、CJK 精确计费、满 2MB UTF-8 截断、截断 gzip 保留前缀 + deflate 解压、`pendingNetEvents` 16 MiB 上限与 `frameBaos` 缩容全通过 | e2e | - |
| AC-02 | REQ-02 | Host-JVM 自测验证 150 层嵌套 `FastJsonWriter` 不越界、无锁 `ExposedBaos` 前缀预留零拷贝、`TextView` `charAt` 截断、`WindowCollector` 坐标快路径与裁剪逻辑、`ComposeBindings` 直读 `MutableVector.content[]` 及删除全树 `modifier.toString()` 全部通过 | e2e | - |
| AC-03 | REQ-03 | `./scripts/build-agent.sh` 三架构 `.so` + `aui_agent.dex` 编译通过且 ELF 校验满足 `PT_LOAD p_align == 0x4000`、导出 `Agent_OnAttach`、业务函数零 `@plt`；Host-JVM 自测验证 `FrameIo.releaseThreadLocals()`/`deflater.finished()`、`NodeRegistry` 取消守卫/弱引用清理与反射缓存容量上限全部通过 | e2e | - |
| AC-04 | REQ-04 | Host-JVM 自测与 Rust 工作区单测验证 `Pong` 版本/哈希向后兼容反序列化与失配检测、`ResetProperty` 往返编解码与 `PropertyMutator` 单属性还原（保留原基线/`Drawable`、`text_size_sp` raw px 基线、RTL margin、`null` 字符串、先校验后保存）、`session.rs` 控制命令错误检查与 `logcat.rs` `AuiAgentNet:V` 过滤全通过 | e2e | - |
| AC-05 | REQ-05 | 在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 跑通探针 E2E（验证 `Pong` 版本/哈希握手、`ResetProperty` 单属性还原、`fastPathHits` 实测统计与坐标精度、连续重连后内存与 FD 稳定及 `AuiAgentNet` logcat 可见性），全日志零外部私有包名且 `./scripts/check.sh` 全绿 | e2e | - |
