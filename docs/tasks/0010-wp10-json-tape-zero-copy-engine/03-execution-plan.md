- Task-ID: 0010-wp10-json-tape-zero-copy-engine

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 在 `crates/inspector-protocol/src/network.rs` 引入轻量 `serde_opt_arc_str` 模块，将 `NetworkRecord.request_body` 与 `NetworkRecord.response_body` 升级为 `Option<Arc<str>>`（零新增外部 crate、不改 `serde` features）；同步适配 `inspector-adb`、`inspector-app`（`state/network.rs`、`state/network_export*.rs`、`views/network_window/*`、`examples/e2e.rs`、`tests/streaming_export_alloc.rs`）全部调用点，并在 `state/network.rs` 新增 `Arc::ptr_eq` 单测验证 `merge_delta_record` 零 2 MiB 深拷贝 | `crates/inspector-protocol/src/network.rs`, `crates/inspector-adb/src/session.rs`, `crates/inspector-app/src/state/{network,network_export,network_export_stream}.rs`, `crates/inspector-app/examples/e2e.rs`, `crates/inspector-app/tests/streaming_export_alloc.rs` |
| TASK-02 | REQ-02, REQ-03, REQ-04 | 新增零 GPUI 依赖引擎模块 `crates/inspector-app/src/views/network_window/json_tape.rs`：实现编译期锁死尺寸的 24B `JsonTapeNode` 与 8B `VisibleTapeRow`、显式栈 RFC 8259 单遍字节扫描器（含 4 窗口分层密度预估实现 `<= 2` 次堆分配、`next_or_end` O(1) 折叠跳过与 UTF-16 代理对校验）、无递归 `build_visible_rows` 与 `collect_expandable_nodes`、RFC 8259 字符串反转义器（叶子一键复制）、线性遍历流式缩进格式化 `format_pretty`、`Plain` 模式 `split_plain_line_ranges`（`Vec<(u32, u32)>` 零 `String` 分配）及全面边界单元测试 | `crates/inspector-app/src/views/network_window/json_tape.rs` |
| TASK-03 | REQ-02, REQ-03, REQ-04 | 重构 `views/network_window/{mod,json_tree,store,response_view,request_card}.rs`：彻底移除 `serde_json::Value` DOM 与 `String` 路径树，切换为 `Arc<JsonTape>` + `Arc<Vec<VisibleTapeRow>>` 与 `Plain { raw: Arc<str>, line_ranges: Arc<Vec<(u32, u32)>> }`；渲染期直接切片 `&raw[start..end]` 并完整保留无冒号前空格、缩进着色与叶子值复制交互；将「复制结果」改为 `cx.background_executor()` 线性遍历 `JsonTape` 流式缩进写出后回主线程写剪贴板并弹 3s 底栏 Toast；确保全仓单文件生产代码严格 `< 1,000` 行 | `crates/inspector-app/src/views/network_window/{mod,json_tree,store,response_view,request_card}.rs` |
| TASK-04 | REQ-05 | 编写独立 `CountingAlloc` 基准集成测试 `crates/inspector-app/tests/json_tape_bench.rs`（Release 实测 2 MiB 嵌套 API JSON、2 MiB 数值数组与 2 MiB `Plain` 行索引对比 `serde_json::Value` / `Vec<String>`）；同步更新 `docs/architecture.md` 网络窗口零拷贝引擎说明 | `crates/inspector-app/tests/json_tape_bench.rs`, `docs/architecture.md` |
| TASK-05 | REQ-05 | 执行 4 项 Shift-Left 变异反证（破坏 `next_or_end` 折叠跳过、破坏数字原始切片、破坏畸形尾逗号拒绝、破坏 `Plain` 软换行字节边界）确认必红后恢复；在在线物理真机安装 `sample-app` 并跑通 `tests/network-curl-window.e2e.ts` 与 `tests/wp08-ux-features.e2e.ts`；冻结 `04-acceptance.md` 与 `e2e-plan.json`，运行 `./scripts/e2e.sh` 产出 `05-e2e-report.md`，运行 `CI=true ./scripts/check.sh` 验证全绿 | `docs/tasks/0010-wp10-json-tape-zero-copy-engine/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（领域核心词汇保持不变）
- 是否需要新增或替换 `docs/adr/`：否（遵守既有 ADR-0005 渲染流畅度与嵌套滚动不变量，不改变跨端协议）
- 是否触及 `docs/invariants.md`：严格遵守第 1 节（主线程零阻塞 I/O）与第 6 节（热路径零冗余拷贝、有界缓存对称回收）

## 风险与回滚方案

- **主要风险**：
  1. `JsonTape` 容量预估若偏低会导致 `Vec::push` 触发多次 `realloc` 突破 `<= 2` 次分配目标，若过度预估则会削弱索引内存降幅（目标 `>= 6×`）：采用 4 中点分层采样公式 `2 * opens + commas` 精准估算节点密度，并经 `CountingAlloc` 在 2 MiB API JSON 与 2 MiB 数值数组双载荷下实测锁定。
  2. RFC 8259 边界情况（代理对 `\uD83D\uDE00`、非法控制字符、尾逗号、深嵌套、截断 JSON）必须 100% 精确验证，避免把畸形响应误判为合法 JSON 或渲染越界：以单测全量覆盖并配合变异反证验证。
  3. 后台「复制结果」异步写入剪贴板需保证与既有交互体验一致且触发 3s 底栏 Toast：复用既有 `copy_text` + `show_toast` 链路并由桌面 E2E 回归验证。
- **回滚方案**：全部改动位于独立特性分支 `perf/wp10-json-tape-zero-copy-engine`，任一检查失败可按文件或整分支回退至基线 `cfd90fb`。
