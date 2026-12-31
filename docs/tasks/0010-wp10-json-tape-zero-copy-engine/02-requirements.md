- Task-ID: 0010-wp10-json-tape-zero-copy-engine
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | `NetworkRecord` 零深拷贝文本体：将 `crates/inspector-protocol/src/network.rs` 中 `NetworkRecord.request_body` 与 `NetworkRecord.response_body` 改为 `Option<Arc<str>>`（采用轻量自定义 `serde_opt_arc_str` 模块序列化/反序列化，不修改 `serde` features、零新增外部 crate，与既有 JSON 线协议及 `network_contract.json` 100% 兼容）；确保 `merge_delta_record`（`state/network.rs`）与网络窗缓存同步完全复用 `Arc::clone` 零 2 MiB 深拷贝，并以 `Arc::ptr_eq` 单测实证 | P0 |
| REQ-02 | 24B `JsonTapeNode` + 8B `VisibleTapeRow` 零拷贝响应引擎：在 `crates/inspector-app/src/views/network_window/json_tape.rs` 实现编译期锁死尺寸的 `JsonTapeNode`（24B）与 `VisibleTapeRow`（8B），以显式栈严格 RFC 8259 单遍字节扫描器解析顶层对象/数组生成连续 `Vec<JsonTapeNode>`（含 `child_count` 与 `next_or_end` O(1) 折叠跳过、预估容量实现解析堆分配 `<= 2 次`）；重建可见行支持初始全折叠、按节点索引 `u32` 展开/收起、全部展开/收起与行上限保护；渲染期直接切片 `&raw[start..end]`，彻底淘汰 `views/network_window/` 中 `serde_json::Value` 响应树解析，完整保留既有交互（JSON 叶子一键复制、无冒号前多余空格、缩进与着色语义） | P0 |
| REQ-03 | `Plain` 模式零 `String` 分配：将非 JSON 或截断响应体的 `Plain` 模式缓存改存共享 `Arc<str>` + `Vec<(u32, u32)>` 字节行偏移索引（保留既有软换行与行上限行为），渲染时仅对当前可见行切片 `&raw[start..end]` | P0 |
| REQ-04 | 「复制结果」后台流式缩进写出：将网络响应卡片「复制结果」按钮改为在 `cx.background_executor()` 上线性遍历已有 `JsonTape` + `Arc<str>` 流式缩进格式化（不阻塞主线程、无需主线程重解析 JSON、保尾零与 64-bit 大整数精度且与 `serde_json::to_string_pretty` 等价），写完后回到主线程写入剪贴板并弹 3s 底栏 Toast | P0 |
| REQ-05 | 量化基准、全面单测、变异反证与全套门禁闭环：新增独立 `CountingAlloc` 基准集成测试 `crates/inspector-app/tests/json_tape_bench.rs` 在 Release 构建下对比 2 MiB 嵌套 API JSON 与 2 MiB 数值数组（`JsonTape` malloc `<= 2 次`、首次解析 `< 2.0 ms`、展开/收起 `< 0.2 ms`、索引内存降 `>= 6×`，并实测 `Plain` 2 MiB 行索引内存与分配次数）；补齐全面边界单元测试与 >= 4 项 Shift-Left 变异反证；在物理真机跑通网络窗桌面 E2E 零回归，并通过 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh`（全仓 Rust 生产文件 `< 1,000` 行、版本号 `3.4.1`、零新增 crate） | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `NetworkRecord` `Option<Arc<str>>` 零深拷贝与协议兼容性验证通过：`inspector-protocol`（含 Java `network_contract.json` 契约反序列化与 `Option<Arc<str>>` 往返兼容）、`inspector-app` `state::network::tests`（`Arc::ptr_eq` 验证 `merge_delta_record` 零 2 MiB 深拷贝）及 `streaming_export_alloc` 全部通过 | e2e | - |
| AC-02 | REQ-02, REQ-03, REQ-04 | 24B `JsonTapeNode` + 8B `VisibleTapeRow` + `Plain` 字节偏移 + 流式缩进格式化单元测试全绿：覆盖编译期 24B/8B 断言、键序 100% 保留、64-bit 大整数与尾零小数原始文本无损、字符串转义与 UTF-16 代理对 Emoji、空容器、128 层深嵌套不栈溢出、畸形/截断 JSON 安全拒绝并回退 `Plain`、流式缩进与 `serde_json::to_string_pretty` 等价、以及 `views/network_window/` 生产代码零 `serde_json::Value` DOM 残留 | e2e | - |
| AC-03 | REQ-02, REQ-03, REQ-05 | Release 构建运行独立 `CountingAlloc` 基准集成测试 `crates/inspector-app/tests/json_tape_bench.rs` 通过：在 2 MiB 嵌套 API JSON 与 2 MiB 数值数组两组大载荷下，`JsonTape` 解析堆分配 `<= 2 次`、首次解析 `< 2.0 ms`、节点展开/收起重建可见行 `< 0.2 ms`、索引内存较 `serde_json::Value` DOM 下降 `>= 6×`，并记录 `Plain` 2 MiB `Vec<(u32, u32)>` 行索引内存与分配实测数据 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-04, REQ-05 | 在在线物理真机（`com.example.inspectordemo`）实测通过 `tests/network-curl-window.e2e.ts` 与 `tests/wp08-ux-features.e2e.ts`，确认 JSON 树折叠/展开/全部展开/全部收起、叶子值一键复制、后台「复制结果」与 Toast、仅失败筛选与快捷键交互 100% 绿灯无回归 | e2e | - |
| AC-05 | REQ-01, REQ-05 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：全仓 Rust 生产文件 `< 1,000` 行、`Cargo.lock` 零新增外部第三方 crate、版本号保持 `3.4.1`、`views/network_window/` 生产代码无 `serde_json::Value` 残留、全部冻结任务与 E2E 校验通过 | e2e | - |
