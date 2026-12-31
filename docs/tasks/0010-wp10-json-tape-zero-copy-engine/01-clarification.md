- Task-ID: 0010-wp10-json-tape-zero-copy-engine
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 在完成 WP-09（`cfd90fb`）渲染真隔离与全仓 Rust 生产文件 `< 1,000` 行治理后，桌面端网络请求窗口的大响应体查看与复制路径仍存在四项结构性性能瓶颈：
  1. **`NetworkRecord` 文本体深拷贝**：`request_body` / `response_body` 使用 `Option<String>`，在 `merge_delta_record`（`state/network.rs`）合并增量更新时对最高 2 MiB 的请求体执行整块堆深拷贝，且网络窗缓存与后台任务之间无法零拷贝共享原始响应文本。
  2. **`serde_json::Value` DOM 严重内存膨胀与卡顿**：`gpui` 传递启用了 `serde_json/preserve_order`，导致 `size_of::<serde_json::Value>() == 80 B`、对象单字段达 `112 B`。2 MiB JSON 响应解析后膨胀至 20–54 MiB 并触发数万至数十万次 `malloc`；展开/收起节点需递归重建带 `String` 路径的 `Vec<JsonTreeRow>` 并重复调用 `serde_json::to_string`，在主线程卡顿 10–40 ms。
  3. **`Plain` 模式分配数千 `String`**：`split_plain_display_lines` 将非 JSON 或截断的 2 MiB 响应按 240 字符软换行拆分为约 8,738 个独立堆 `String`（额外占用 ~2.3 MiB 与数千次 `malloc`）。
  4. **「复制结果」主线程阻塞重解析**：点击网络响应卡片的「复制结果」按钮时，在 GPUI 主线程同步调用 `rec.pretty_response_body()` 重新扫描与格式化 2 MiB JSON，导致主线程卡顿 50–150 ms。

## 目标定义

- 完整闭环交付 **WP-10（桌面 24B `JsonTape` 零拷贝响应引擎）**：
  1. **`NetworkRecord` 零深拷贝文本体**：将 `crates/inspector-protocol/src/network.rs` 中 `NetworkRecord.request_body` 与 `NetworkRecord.response_body` 升级为 `Option<Arc<str>>`（通过轻量自定义 `serde_opt_arc_str` 保持与既有 JSON 线协议及 `network_contract.json` 100% 兼容，不改 `serde` feature、零新增外部 crate），确保 `merge_delta_record` 与网络窗缓存同步完全走 `Arc::clone` 零 2 MiB 深拷贝（以 `Arc::ptr_eq` 单测实证）。
  2. **24B `JsonTapeNode` + 8B `VisibleTapeRow` 零拷贝响应引擎**：新增独立零 GPUI 依赖模块 `crates/inspector-app/src/views/network_window/json_tape.rs`，编译期静态断言锁死 `size_of::<JsonTapeNode>() == 24` 与 `size_of::<VisibleTapeRow>() == 8`；实现严格 RFC 8259 单遍字节扫描器（显式栈无递归栈溢出风险、通过分层容量预估做到 2 MiB 解析堆分配 `<= 2 次`、`next_or_end` 实现 O(1) 折叠跳过）；渲染期直接切片 `&raw[start..end]`，彻底淘汰 `views/network_window/` 中全部 `serde_json::Value` 响应树解析，完整保留既有 JSON 树交互、叶子一键复制、无冒号前多余空格与着色缩进语义。
  3. **`Plain` 模式零 `String` 分配**：将 `Plain` 响应缓存改为共享 `raw: Arc<str>` + `Vec<(u32, u32)>` 字节行偏移索引（保留既有软换行与行上限行为），渲染时仅对当前视口可见行直接切片 `&raw[start..end]`。
  4. **「复制结果」后台流式缩进写出**：点击「复制结果」时直接复用已缓存 `Arc<JsonTape>` + `Arc<str>` 在 `cx.background_executor()` 上线性遍历 `JsonTape` 流式缩进格式化（不阻塞主线程、不重解析 JSON、保尾零与 64-bit 大整数精度），完成后回主线程写入剪贴板并弹 3s 底栏 Toast。
  5. **量化基准、全面单测、变异反证与实机桌面 E2E 闭环**：新增独立 `CountingAlloc` 基准集成测试 `crates/inspector-app/tests/json_tape_bench.rs`（Release 实测 2 MiB 嵌套 API JSON 与 2 MiB 数值数组达标）、补齐全面边界单元测试、完成 >= 4 项 Shift-Left 变异反证、在在线物理真机跑通网络窗桌面 E2E 零回归，并通过 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh`。

## 已确认决策

- 经维护者 `@valiantyan` 按 Phase 4 WP-10 范围预先批准执行，直接落盘四阶段文档、代码实施、量化基准、变异反证与实机 E2E 验收。
- 严格遵守全局红线：不修改 12 个 `AgentScaffold` 锁定脚本；不手改 `05-e2e-report.md`；不将 `verify: e2e` 降级为 `manual`；保持版本号 `3.4.1`；零新增外部第三方 crate（`Cargo.lock` 零新增外部包且 `CI=true ./scripts/check-project.sh` `--locked` 必过）；严守全仓 Rust 生产文件 `< 1,000` 行；禁止任何外部私有包名进入代码、文档、测试或证据日志。
- 保留 `target/debug` 供后续 WP-11 复用。

## 范围边界与 Non-Goals

- 不修改 Android 端侧 Java/C 探针源码，不改动跨端 JSON 线协议格式。
- 不实施 WP-11 的常驻 `DeviceRegistry`、单 Shell 冷部署或自动自愈。
- 不升级版本号（保持 `3.4.1`）。

## 待决问题

- 无
