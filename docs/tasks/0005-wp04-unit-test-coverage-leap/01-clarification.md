- Task-ID: 0005-wp04-unit-test-coverage-leap
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

经过 WP-00～WP-03 的止血修复与基础测试去伪，仓库核心模块仍存在以下离线单元测试覆盖盲区与未发现的边界漏洞：
1. **Java 端侧探针 Host-JVM 测试缺口**：
   - `FrameIo` 缺少精确 `1024B`（1KB）压缩阈值边界（`1023B` vs `1024B`）、`>64MB` 与负帧长拒收、EOF/截断处理，以及由 Java `FrameIo` 产出并由 Rust `inspector-protocol` 反向解码验证的真实二进制帧互操作夹具；
   - `ViewInspector` 纯函数（框架类判定、`classMeta`、颜色解析/格式化、可见性、`layoutModeEnum`、`formatGravity`、约束摘要与自定义 View 反射属性抽取）仍为 0 测；
   - `NodeRegistry` 缺少弱引用 GC 回收后 `expungeStale()` 清理与递增二次分配验证；
   - `PropertyMutator` 缺少只读属性守卫（`res_id`/`class_name`）、非法/非有限参数拒绝、连续编辑保留首次基线、双水平边距 RTL 联动还原、`resetNode`/`resetAll` 与 `purgeDeadBaselines()` GC 回收完整路径验证；
   - `NetworkCaptureManager` 缺少 `>500` 条容量淘汰、`>32MB` 字节预算淘汰与 `capturing=false` 抑制验证；`UrlConnectionHook` 回环缺少 GET 多头、Chunked、GZIP 响应解压、304 与 500 错误链路覆盖。
2. **Rust 全工作区高危单测盲区与待加固边界**：
   - `inspector-protocol` 缺少 `>64MB` 读写拒收、zlib 解压炸弹（`>64MB` 膨胀拦截）实测、控制字符与非 ASCII/CJK/Emoji shell 转义全覆盖；
   - `inspector-adb/src/logcat.rs` 缺少 `logcat -v time` 全 6 级（V/D/I/W/E/F）及 `extract_stack_fqcn` 堆栈提取测试；
   - `inspector-adb/src/session.rs` 缺少原子部署脚本生成验证与离线 API < 26 / Release 包降级判定，且生产 `validate_package_name` 尚未拒绝 `>255` 超长包名与 `..` / 首尾 `.` 非法包名；
   - `inspector-adb/src/fallback.rs` 缺少畸形 XML、越界/反转/溢出 bounds、XML 实体转义属性与空/多窗/深层异常层级边界测试；
   - `inspector-source` 缺少 `SourceConfig "{}"` 空 JSON 全默认反序列化、Compose 节点多路径源码解析、`>=32` 布局文件多线程并行索引以及 `ide.rs` 全 IDE 家族与含空格路径的纯命令构造测试；
   - `inspector-app` 缺少 `events.rs`（`bridge_with_wake` 与日志缓冲/未读错误计数）、`PendingRefresh::merge`、`AdbOutputBuffer`（从 `adb_window` 拆出 5,000 行 / 512 KiB 输出淘汰纯结构）、`format_diff_as_compose`、`screen_canvas` 几何/坐标/采色及 `hierarchy_tree` 快捷筛选单测。
3. **C Native Loader 零自动测试与无 ASan/UBSan 门禁**：
   - `agent-native/jvmti_loader.c` 至今无离线单元测试，参数解析边界、`AddCapabilities` 失败释放、`Agent_OnAttach` 重复/并发幂等与 `native_find_instances_of_class` 自旋锁并发均未受 ASan/UBSan 验证，且 `scripts/check-project.sh` 尚未接入 Host C 编译测试。

## 目标定义

在不升级应用版本号（保持 `3.4.1`）且不引入任何新第三方依赖的前提下，完整交付 WP-04：
1. 补全 Java Host-JVM 单元测试（覆盖 `FrameIo`、`ViewInspector`、`NodeRegistry`、`PropertyMutator`、`NetworkCaptureManager`、`UrlConnectionHook`）并建立 Java→Rust `FrameIo` 二进制帧互操作契约；
2. 补全 Rust 四个 crate（`inspector-protocol`/`inspector-adb`/`inspector-source`/`inspector-app`）全部高危离线单测，并对查证发现的生产边界缺陷（如 `validate_package_name` 缺超长与 `..` 校验）做最小充分修复；
3. 新增 Host-side C mock-JNI/JVMTI 测试 `agent-native/test_jvmti_loader_host.c`，在 `clang -fsanitize=address,undefined -fno-omit-frame-pointer` 下验证全部高危路径并接入 `scripts/check-project.sh`；
4. 完成 Java / Rust / C 三端 Shift-Left 变异反证、探针产物校验（若改动探针源码则重编 `.so`/`.dex` 并核验零 `@plt`）、`./scripts/e2e.sh` 证据落盘与 `./scripts/check.sh` 全绿通过。

## 已确认决策

- 按维护者预先批准范围（`remediation-and-optimization-plan.md` WP-04）在独立特性分支 `test/wp04-unit-test-coverage-leap` 实施交付，保持版本号 `v3.4.1` 不变。
- 允许为真实生产函数可测性做最小必要调整（如 `ViewInspector` 纯函数包内可见、`session.rs`/`ide.rs`/`adb_window` 抽出零副作用纯辅助函数/结构、`jvmti_loader.c` 补 `#ifdef __ANDROID__` 适配桌面 JDK `AttachCurrentThread` `void **` 签名），但严禁向 `aui_agent.dex` 或 Android `.so` 混入测试代码，严禁放宽生产代码行数基线。
- 每条新增测试必须直接调用真实生产函数，禁止复制生产逻辑写假绿灯单测；所有代码与文档严禁引入外部私有包名。

## 范围边界与 Non-Goals

- 不升级应用版本号（保持 `3.4.1`）；不修改 12 个 `AgentScaffold` 上游锁定脚本；不手改 `05-e2e-report.md`；不将 `verify: e2e` 降级为 `manual`。
- 不引入新第三方 Rust/Java/C 依赖；不涉及真机 UI 视觉改造或 WP-05 的 E2E 去私有化/CI 流水线重构。

## 待决问题

无
