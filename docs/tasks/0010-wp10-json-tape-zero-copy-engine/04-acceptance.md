- Task-ID: 0010-wp10-json-tape-zero-copy-engine
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0010-wp10-json-tape-zero-copy-engine` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `NetworkRecord` `Option<Arc<str>>` 零深拷贝与协议兼容性验证通过：`inspector-protocol`（含 Java `network_contract.json` 契约反序列化与 `Option<Arc<str>>` 往返兼容）、`inspector-app` `state::network::tests`（`Arc::ptr_eq` 验证 `merge_delta_record` 零 2 MiB 深拷贝）及 `streaming_export_alloc` 全部通过 | e2e | - |
| AC-02 | REQ-02, REQ-03, REQ-04 | 24B `JsonTapeNode` + 8B `VisibleTapeRow` + `Plain` 字节偏移 + 流式缩进格式化单元测试全绿：覆盖编译期 24B/8B 断言、键序 100% 保留、64-bit 大整数与尾零小数原始文本无损、字符串转义与 UTF-16 代理对 Emoji、空容器、128 层深嵌套不栈溢出、畸形/截断 JSON 安全拒绝并回退 `Plain`、流式缩进与 `serde_json::to_string_pretty` 等价、以及 `views/network_window/` 生产代码零 `serde_json::Value` DOM 残留 | e2e | - |
| AC-03 | REQ-02, REQ-03, REQ-05 | Release 构建运行独立 `CountingAlloc` 基准集成测试 `crates/inspector-app/tests/json_tape_bench.rs` 通过：在 2 MiB 嵌套 API JSON 与 2 MiB 数值数组两组大载荷下，`JsonTape` 解析堆分配 `<= 2 次`、首次解析 `< 2.0 ms`、节点展开/收起重建可见行 `< 0.2 ms`、索引内存较 `serde_json::Value` DOM 下降 `>= 6×`，并记录 `Plain` 2 MiB `Vec<(u32, u32)>` 行索引内存与分配实测数据 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-04, REQ-05 | 在在线物理真机（`com.example.inspectordemo`）实测通过 `tests/network-curl-window.e2e.ts` 与 `tests/wp08-ux-features.e2e.ts`，确认 JSON 树折叠/展开/全部展开/全部收起、叶子值一键复制、后台「复制结果」与 Toast、仅失败筛选与快捷键交互 100% 绿灯无回归 | e2e | - |
| AC-05 | REQ-01, REQ-05 | `CI=true ./scripts/check-project.sh`（`--locked`）全绿通过：全仓 Rust 生产文件 `< 1,000` 行、`Cargo.lock` 零新增外部第三方 crate、版本号保持 `3.4.1`、`views/network_window/` 生产代码无 `serde_json::Value` 残留、全部冻结任务与 E2E 校验通过 | e2e | - |
