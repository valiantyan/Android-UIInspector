- Task-ID: 0005-wp04-unit-test-coverage-leap
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | Java Host-JVM 单元测试补全与二进制帧互操作：在 `agent-android/test/AgentPureSelfTest.java`（配合最小无副作用测试可测性调整，保证 `aui_agent.dex` 零测试代码）补齐 `FrameIo`（`1023B`/`1024B` 压缩阈值边界、不可压缩回退、`>64MB` 与负帧长拒收、EOF/截断处理、Java→Rust 二进制帧互操作夹具）、`ViewInspector` 纯函数（框架类判定、`classMeta`、颜色/可见性/布局模式/Gravity/约束摘要/自定义属性反射）、`NodeRegistry` 弱引用 GC 回收与 `expungeStale()` 二次分配、`PropertyMutator` 只读守卫/非法参数拒绝/首次基线保留/RTL 双水平边距还原/`resetNode`/`resetAll`/`purgeDeadBaselines()`，`NetworkCaptureManager` 500 条容量与 32MB 字节预算淘汰及 `UrlConnectionHook` 配合 JDK `HttpServer` 回环覆盖 GET/POST/Chunked/GZIP/304/404/500 与头捕获 | P0 |
| REQ-02 | Rust 全工作区高危模块离线单元测试补全与边界加固：补齐 `inspector-protocol`（`>64MB` 读写拒收、zlib 解压炸弹拦截验证、Java→Rust `FrameIo` 二进制夹具解码、控制字符与非 ASCII shell 转义与 header 清洗）、`inspector-adb`（`logcat -v time` 全 6 级 V/D/I/W/E/F 与 `extract_stack_fqcn`；`session.rs` 补齐 `<=255` 包名长度与禁 `..`/首尾 `.` 校验、原子部署脚本生成与离线 API<26/Release 降级判定；`fallback.rs` 畸形 XML/越界与溢出 bounds/转义属性/异常层级/PNG 尺寸头）、`inspector-source`（`SourceConfig "{}"` 空 JSON 全默认反序列化、`resolve.rs` Compose 源码解析与 `index.rs` `>=32` 布局文件多线程并行索引、`ide.rs` 纯命令构造与含空格路径）与 `inspector-app`（`events.rs`、`PendingRefresh::merge`、`AdbOutputBuffer` 输出淘汰、`format_diff_as_compose`、`screen_canvas` 几何/坐标/采色、`hierarchy_tree` 快捷筛选）离线单元测试 | P0 |
| REQ-03 | C Native Loader Host-side ASan + UBSan 单元测试与门禁集成：为 `agent-native/jvmti_loader.c` 补最小 `#ifdef __ANDROID__` `AttachCurrentThread` 签名兼容（保持 Android NDK 零 `@plt` 与 16KB 页对齐并通过 `./scripts/build-agent.sh` 重建校验）；新增 `agent-native/test_jvmti_loader_host.c`（直接 `#include "jvmti_loader.c"` + mock JNI/JVMTI，<=1000 行）在 `clang -fsanitize=address,undefined -fno-omit-frame-pointer` 下验证 `Agent_OnAttach` options 解析与截断/超长/多余分隔符边界、重复与多线程幂等初始化、`AddCapabilities` 失败调用 `DisposeEnvironment`、`native_find_instances_of_class` 空/大结果与多 pthread 并发自旋锁互斥及 `native_get_static_object_field` 异常安全；将 Host C ASan+UBSan 测试与 Java→Rust 二进制帧夹具环境变量接入 `scripts/check-project.sh` | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | 编译运行 Host-JVM `AgentPureSelfTest` 全量通过（无警告），覆盖 `FrameIo` 1KB/`>64MB`/二进制帧互操作、`ViewInspector` 纯函数、`NodeRegistry` 弱引用 GC 回收、`PropertyMutator` 只读守卫与完整基线还原、`NetworkCaptureManager` 容量与字节淘汰及 `UrlConnectionHook` 回环全链路，并生成快照、网络与二进制帧 3 份契约夹具 | e2e | - |
| AC-02 | REQ-02 | 运行 `cargo test --workspace`（注入 Java→Rust 3 份契约夹具），离线验证 `inspector-protocol`、`inspector-adb`、`inspector-source`、`inspector-app` 全部新增高危单元测试与 Java→Rust 二进制帧反向解码 100% 通过 | e2e | - |
| AC-03 | REQ-03 | 使用 `clang -fsanitize=address,undefined -fno-omit-frame-pointer` 编译并运行 `agent-native/test_jvmti_loader_host.c` 零错误通过，同时 `./scripts/build-agent.sh` 重建的三架构 `.so` 与 `aui_agent.dex` 校验通过且 `.so` 维持 16KB 页对齐与零业务 `@plt` | e2e | - |
| AC-04 | REQ-01, REQ-02, REQ-03 | 运行全量项目门禁 `./scripts/check-project.sh` 一次通过（依次验证版本同步、LOC 基线、Host C ASan+UBSan、Host-JVM 自测、`rustfmt`、`clippy -D warnings` 与全工作区单测），且三端关键变异反证 100% 红灯拦截 | e2e | - |
