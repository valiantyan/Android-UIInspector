- Task-ID: 0002-wp01-agent-host-safety-and-perf

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 升级端侧网络抓包安全性与内存预算：`NetworkCaptureManager` 排除 SSE/NDJSON/stream+json、改 `encoded.length` 精确计费、修满 2MB `trimUtf8Continuation` 与 `tryGunzipBounded` 保留前缀并增 `deflate` 解压、单次序列化输出 `byte[]` 事件；`OkHttpHook` 拒绝未知长度或无 `isOneShot()` 保障流的 `writeTo`、`ensureInterceptorAtTail` 加 `synchronized (client)`、缓存设上限；`UrlConnectionHook` 覆写 `getDefaultPort()`、补 `request_headers_stage`、`getHeaderFields()` 隐式建连上报、4xx/5xx/HEAD/204/304 防永久 Pending 与清空缓冲区；`AgentEntry` `pendingNetEvents` 改 `byte[]` 16 MiB 上限与 `frameBaos` >2MB 缩容 | `agent-android/src/dev/aui/agent/NetworkCaptureManager.java`, `OkHttpHook.java`, `UrlConnectionHook.java`, `AgentEntry.java` |
| TASK-02 | REQ-02 | 树采集与序列化零协议快赢：`FastJsonWriter` `needsComma` 动态扩容与 `valueTruncated(CharSequence, int)`；`ExposedBaos` 去除 `extends ByteArrayOutputStream` 消锁并支持前缀预留零拷贝与缩容；`WindowCollector.writeViewNode` 修复 `depth == 0` 激活 O(1) 坐标快路径、下传父裁剪框并记录 `fastPathHits/totalNodes`、`TextView` 零 `toString()` 截断、`buildFragmentAndDialogMaps` 仅扫可见 `roots` 对应 Activity；`ComposeInspector` + `ComposeNodeNamer` 抽出 `ComposeBindings`、删除全树 `modifier.toString()`、直读 `MutableVector.content[]`、静态缓存改 `Class<?>` 键并设上限；`NodeRegistry` 惰性初始化 `MAIN_HANDLER` 并在快照前单次 `expungeStale()` | `agent-android/src/dev/aui/agent/FastJsonWriter.java`, `WindowCollector.java`, `ComposeInspector.java`, `ComposeNodeNamer.java`, `NodeRegistry.java`, `ViewInspector.java` |
| TASK-03 | REQ-03 | Native 并发安全与 6 处资源泄漏清零：`jvmti_loader.c` 引入零 PLT `__atomic_exchange_n` 自旋锁保护 `init_jvmti`/`load_and_start`/`native_find_instances_of_class` 扫描与清标全过程、`AddCapabilities` 失败调用 `DisposeEnvironment` 并透传 `dex_path`；`NetworkCaptureManager` 加 `AtomicBoolean RESCANNING` 并延迟首扫避开冷附着 STW；`AgentEntry` 单客户端 `AtomicReference<LocalSocket>` 抢占、退出 `pushThread` 再关 `out`、`finally` 必调 `ScreenCapturer.releasePools()`/`FrameIo.releaseThreadLocals()`/`PropertyMutator.purgeDeadBaselines()`；`FrameIo` 增 `releaseThreadLocals()` 与 `deflater.finished()` 校验；`NodeRegistry.runOnMainThread` 加 `AtomicBoolean cancelled`；`PageChangeObserver` 改 `WeakHashMap` + `OnAttachStateChangeListener` + 修 `startWatching()` + 去 `OnDrawListener`；`ScreenCapturer` 并行多窗 `PixelCopy`、去失败重复重试主窗与超时回调异步回收 Bitmap | `agent-native/jvmti_loader.c`, `agent-android/src/dev/aui/agent/AgentEntry.java`, `FrameIo.java`, `NodeRegistry.java`, `PageChangeObserver.java`, `ScreenCapturer.java`, `NetworkCaptureManager.java` |
| TASK-04 | REQ-04 | 协议握手、单属性原生还原与日志可见性：`inspector-protocol/src/lib.rs` 为 `Pong` 新增向后兼容 `protocol_version`/`probe_hash` 并新增 `AgentRequest::ResetProperty`；`AgentEntry` 回传 `protocol_version`/`probe_hash` 并处理 `ResetProperty`；`PropertyMutator` 实现 `resetProperty`、先校验后 `saveOnce()`、RTL margin 恢复、`text_size_sp` raw px 基线、修 `null` 字符串字面量与同步锁；`inspector-adb/src/session.rs` 校验握手失配、新增 `reset_property` 且对控制命令显式检查 `AgentMessage::Error`；`inspector-app` 状态栏与工具栏角标展示探针版本失配告警；`inspector-adb/src/logcat.rs` 增加 `AuiAgentNet:V` 与 `configure_no_window`；更新 ADR-0001 | `crates/inspector-protocol/src/lib.rs`, `crates/inspector-adb/src/session.rs`, `crates/inspector-adb/src/logcat.rs`, `crates/inspector-app/src/state/mod.rs`, `crates/inspector-app/src/state/session.rs`, `crates/inspector-app/src/views/toolbar.rs`, `agent-android/src/dev/aui/agent/AgentEntry.java`, `PropertyMutator.java`, `docs/adr/0001-zero-plt-jvmti-loader-and-readonly-atomic-deploy.md` |
| TASK-05 | REQ-05 | 补齐 Host-JVM 与 Rust 单测及 Shift-Left 变异反证，重新构建三架构 `.so` 与 `aui_agent.dex` 并校验 ELF 16KB/零 `@plt`，扩展 `examples/e2e.rs` 或新增实机校验并经 `./scripts/e2e.sh` 跑通在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 闭环验收与 `./scripts/check.sh` 全绿 | `agent-android/test/AgentPureSelfTest.java`, `agent-android/test/org/json/JSONObject.java`, `crates/inspector-protocol/src/lib.rs`, `crates/inspector-adb/src/session.rs`, `crates/inspector-adb/src/logcat.rs`, `crates/inspector-app/examples/e2e.rs`, `docs/tasks/0002-wp01-agent-host-safety-and-perf/04-acceptance.md`, `e2e-plan.json` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（沿用现有 Probe / Wire Request Headers / Application Request Headers / Skeleton Snapshot 等术语）。
- 是否需要新增或替换 `docs/adr/`：否，按 `AGENTS.md` 在既有的 `docs/adr/0001-zero-plt-jvmti-loader-and-readonly-atomic-deploy.md` 补充 `Pong` 协议版本与探针哈希握手约束说明。
- 是否触及 `docs/invariants.md`：遵守既有不变量（零侵入、16KB 页对齐与零 PLT、连接复用、基线精确还原、有界缓存与零泄漏），不破坏任何现有契约。

## 风险与回滚方案

- **风险 1**：`jvmti_loader.c` 引入原子自旋锁或 `dex_path` 透传可能意外引入 libc 符号或破坏 16KB 对齐。
  - **应对**：严格使用 `__atomic_*` 与内联汇编 `yield`/`pause`，构建后用 NDK `llvm-readelf`/`llvm-objdump` 对 3 个 `.so` 逐一验证 `p_align == 0x4000`、`Agent_OnAttach` 导出与零 `@plt`。
- **风险 2**：`WindowCollector` O(1) 坐标累加或裁剪框在带 `scroll` / `clipChildren=false` / `Dialog` 场景下出现坐标偏差。
  - **应对**：`depth == 0` 保留根 `getLocationOnScreen` 与 `getGlobalVisibleRect`，任何非单位变换节点及其子树安全回退 `getLocationOnScreen`/`getGlobalVisibleRect`，并在 Host-JVM 与模拟器实机同时对比校验零误差。
- **风险 3**：`crates/inspector-app/src/state/session.rs` 接近 1,037 行基线上限。
  - **应对**：将探针失配状态栏辅助方法收敛至 `crates/inspector-app/src/state/mod.rs`，确保 `state/session.rs` 生产行数不超限。
- **回滚方案**：本任务位于独立特性分支 `fix/wp01-agent-host-safety-and-perf`，如需回滚可直接重置分支至基线提交 `af1296e`。
