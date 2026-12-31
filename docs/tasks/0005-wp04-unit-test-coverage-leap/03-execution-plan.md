- Task-ID: 0005-wp04-unit-test-coverage-leap

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 在 `ViewInspector.java` 做最小包内可见性调整（`layoutModeEnum`、`formatGravity`、`extractConstraintSummaryFromObject`、`collectCustomPropertiesFromObject`）；在 `AgentPureSelfTest.java` 补齐 `FrameIo`（`1023B`/`1024B` 边界、`>64MB`/负长度/EOF 拒收、写出第 3 份二进制互操作夹具 `frame_contract.bin`）、`ViewInspector` 纯函数、`NodeRegistry` 弱引用 GC + `expungeStale()` + 二次分配、`PropertyMutator` 只读/非法/多次修改基线/RTL 双水平边距/`resetNode`/`resetAll`/`purgeDeadBaselines()`、`NetworkCaptureManager` 容量+字节淘汰与 `capturing=false`、`UrlConnectionHook` 回环 GET/Chunked/GZIP/304/500 覆盖 | `agent-android/src/dev/aui/agent/ViewInspector.java`、`agent-android/test/AgentPureSelfTest.java` |
| TASK-02 | REQ-02 | 补齐 `inspector-protocol/src/{lib,network}.rs` 单测：`>64MB` 读写帧拒收、zlib 解压炸弹拦截（验证生产 `take(MAX_FRAME_LEN + 1)` 守卫）、损坏 zlib 与非 JSON 帧拒收、Java→Rust `FrameIo` 二进制夹具反向解码、控制字符与非 ASCII/CJK/Emoji shell 转义、header CR/LF/NUL 清洗与 `format_byte_size` 边界 | `crates/inspector-protocol/src/lib.rs`、`crates/inspector-protocol/src/network.rs` |
| TASK-03 | REQ-02 | 补齐 `inspector-adb/src/{logcat,session,fallback}.rs` 单测并加固 `session.rs` 包名校验：补 `logcat -v time` 全 6 级（V/D/I/W/E/F）+ `extract_stack_fqcn`；`session.rs` 增 `<=255` 长度与禁 `..`/首尾 `.` 校验，抽出原子部署脚本生成纯函数并测试 `run-as`/`--user`/`chmod 555`/`chmod 444`/单引号转义及离线 `connect_auto` API<26 与 Release 降级判定；`fallback.rs` 补畸形 XML、越界/反转/溢出 bounds、XML 实体转义、空/多窗/深层层级与 PNG 头解析 | `crates/inspector-adb/src/logcat.rs`、`crates/inspector-adb/src/session.rs`、`crates/inspector-adb/src/fallback.rs` |
| TASK-04 | REQ-02 | 补齐 `inspector-source/src/{config,resolve,index,ide}.rs` 与 `lib.rs` 单测：`SourceConfig "{}"` 空 JSON 全默认反序列化 + `push_recent_root`/`ide_display_name`/`load_from` 回退；`resolve.rs` + `index.rs` Compose 节点多路径源码解析（含多模块、`testTag`、Owner 回退）及 `>=32` 布局文件多线程并行索引路径；`ide.rs` 抽出纯 `build_ide_launch_spec` 测试全部 IDE 家族及含空格/Unicode 路径 | `crates/inspector-source/src/config.rs`、`crates/inspector-source/src/ide.rs`、`crates/inspector-source/src/lib.rs` |
| TASK-05 | REQ-02 | 补齐 `inspector-app` 高危纯逻辑单测：`state/mod.rs` + `state/session.rs` 新增并调用 `PendingRefresh::merge`；`state/events.rs` 补 `bridge_with_wake` 与日志缓冲 250 条上限/未读错误过滤单测；在 `state/adb_commands.rs` 抽出并接入 `AdbOutputBuffer`（供 `views/adb_window/` 复用，缩减 `adb_window/mod.rs` 行数）覆盖 5,000 行 / 512 KiB 淘汰边界；`state/properties.rs` 补全 `format_diff_as_compose`；`views/screen_canvas.rs` 补裁剪/标尺/BGRA 采样单测；`views/hierarchy_tree.rs` 补快捷筛选与折叠/隐藏单测 | `crates/inspector-app/src/state/{mod,events,session,properties,adb_commands}.rs`、`crates/inspector-app/src/views/adb_window/{mod,runner_pane}.rs`、`crates/inspector-app/src/views/{screen_canvas,hierarchy_tree}.rs` |
| TASK-06 | REQ-03 | 为 `agent-native/jvmti_loader.c` 补最小 `#ifdef __ANDROID__` 跨平台 `AttachCurrentThread` 签名兼容；编写 `agent-native/test_jvmti_loader_host.c`（mock JNI/JVMTI + pthread 并发自旋锁验证 + 全边界覆盖，<=1000 行）；接入 `scripts/check-project.sh`（自动执行 Host C ASan+UBSan 测试与传递 `AUI_JAVA_FRAME_CONTRACT_BIN`）；运行 `./scripts/build-agent.sh` 重建三架构 `.so` 与 `.dex` 并验证 `.so` 16KB 页对齐与零业务 `@plt` | `agent-native/jvmti_loader.c`、`agent-native/test_jvmti_loader_host.c`、`scripts/check-project.sh`、`assets/agent/*` |
| TASK-07 | REQ-01, REQ-02, REQ-03 | 执行 Java/Rust/C 三端 Shift-Left 变异反证矩阵（确认破坏生产代码 100% 变红拦截并恢复）；冻结 `04-acceptance.md`、编写 `e2e-plan.json`、运行 `./scripts/e2e.sh docs/tasks/0005-wp04-unit-test-coverage-leap` 产出 `05-e2e-report.md` 并运行 `./scripts/check.sh` 全绿验收 | `docs/tasks/0005-wp04-unit-test-coverage-leap/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（不新增领域概念或公开协议术语）。
- 是否需要新增或替换 `docs/adr/`：否（延续现有零 PLT 探针、Smart Socket 与渲染隔离架构）。
- 是否触及 `docs/invariants.md`：否（严格守护既有零阻塞、容量上限与零 PLT 不变量，并将全部边界固化为自动测试门禁）。

## 风险与回滚方案

- **Host C ASan+UBSan 跨平台（macOS / Linux CI）头文件定位风险**：macOS 使用 `include/darwin`、Linux 使用 `include/linux`；`scripts/check-project.sh` 自动探测 `JAVA_HOME` / `/usr/libexec/java_home` / `javac` 相对路径及 `darwin`/`linux` 子目录，并在缺失 `clang`/`cc` 或 `jvmti.h` 时明确失败不静默跳过。
- **Java WeakReference GC 测试偶发抖动风险**：`NodeRegistry` / `PropertyMutator` 弱引用 GC 测试使用有界分配压力 + `System.gc()` + `ReferenceQueue` 轮询循环（超时上限 3 秒），避免单次 `System.gc()` 未完成回收造成假失败。
- **Android 探针 `.so`/`.dex` 回归风险**：修改 `jvmti_loader.c` 与 `ViewInspector.java` 后强制执行 `./scripts/build-agent.sh` 并检查 `readelf`/`llvm-readelf`/`llvm-objdump` 确认 16KB 页对齐与零业务 `@plt`。
