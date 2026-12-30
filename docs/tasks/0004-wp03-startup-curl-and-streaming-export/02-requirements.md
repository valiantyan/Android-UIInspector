- Task-ID: 0004-wp03-startup-curl-and-streaming-export
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 冷启瘦身与消灭渲染期 `stat`：`crates/inspector-app/Cargo.toml` 将 `gpui_platform/runtime_shaders` 抽为可选 feature `runtime-shaders`，Release 构建脚本与 CI 门禁在存在 `xcrun -sdk macosx metal` 时自动通过 `--no-default-features` 预编译 `shaders.metallib`（无 Xcode 时安全回退并告警）；删除 `main.rs` 冗余 `apply_gpui_theme`；将 `detect_installed_ides()`（含 `SourceConfig::load_from` 启动扫描）与 `validate_source_root()` 迁至后台执行；引入 `source_root_valid` 异步刷新缓存，彻底消灭 `render()` 热路径全部 `path.is_dir()` 系统调用 | P0 |
| REQ-02 | 零 DOM 流式 JSON 美化器：在 `crates/inspector-protocol/src/network.rs` 实现零 DOM 流式 JSON 美化器（兼支持有界行/字节早停模式），替代 `serde_json::Value` 全量反序列化再序列化；严格校验 RFC 8259 语法并在畸形/截断 JSON 时安全回退原文；100% 保持 WP-02 `format_curl()` 原字节复现与安全转义契约 | P0 |
| REQ-03 | 2MB cURL 有界虚拟化预览与大包异步复制：`response_view.rs` 与 `store.rs` 对 `--data-raw > 16KB`（或整段超长 cURL）采用有界前缀生成（截断至上限 2,000 行并给明确截断提示）与固定视口 `uniform_list` 虚拟化渲染（主线程展开视图构建 `< 1 ms`，DOM 节点保持常数级 ~12–20 个，滚动句柄对称清理）；`request_card.rs` 对 `> 64KB` 请求体的「复制 cURL」交由 `background_executor` 异步生成后再写入剪贴板 | P0 |
| REQ-04 | 全流式多格式导出（零新增 crate 依赖）：废除 `build_export_items` 全量深拷贝；JSON/TXT 改用 64KB `BufWriter<File>` 基于记录引用逐条流式写出；Excel 启用 `rust_xlsxwriter/streaming`（零新增 crate），结合单遍早停 `sanitize_excel_cell_into`（满 32,767 UTF-16 code units 立即 `break`）与有界流式 cURL 生成写出原生 `.xlsx`；补齐默认导出目录 Windows `USERPROFILE` 回退路径；16×2MB 满载导出额外堆峰值满足 TXT `< 256 KB`、Excel `< 2 MiB`、JSON `< 6 MiB` | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | 在在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 复测 Release 构建 `tests/release-baseline.e2e.ts`，落盘冷/热启、工作区切屏、20× 快照与宿主 footprint/RSS 对比数据且验证宿主机 `config.json` 零污染 | e2e | - |
| AC-02 | REQ-02 | `inspector-protocol` 单元测试验证零 DOM 流式 JSON 美化器处理嵌套对象/数组、字符串特殊转义（引号/反斜杠/换行/Unicode）、大数字/精度保留、畸形/截断 JSON 安全回退、大包有界预览性能，且 `write_curl_to` 与 WP-02 `format_curl()` 100% 字节一致 | e2e | - |
| AC-03 | REQ-03 | Release 模式单元测试实测 2MB POST JSON 请求体构建有界 cURL 预览视图模型主线程耗时 `< 1 ms`、行数/字节上界与截断提示正确、视口固定高度对应常数级渲染行数（<=20），且验证 `>64KB` 请求体命中异步复制 cURL 路径及滚动句柄对称清理 | e2e | - |
| AC-04 | REQ-04 | 独立 `CountingAlloc` 全局分配器集成测试（Release）对 16×2MB 满载导出实测额外堆峰值满足 TXT `< 256 KB`、Excel `< 2 MiB`、JSON `< 6 MiB`，并校验导出 JSON 合法 5 字段数组与 WP-02 语义一致、解包校验 `.xlsx` 内 `xl/worksheets/sheet1.xml` 5 列表头与内容 100% 正确、校验单遍早停 `sanitize_excel_cell_into` 与 Windows `USERPROFILE` 下载目录回退 | e2e | - |
| AC-05 | REQ-01 | 运行 `./scripts/check-project.sh` 验证 `SourceRootValidityCache` 非渲染期缓存单测、全量 Rust 单测、Host-JVM 自测、LOC 基线、版本同步、`rustfmt` 与 `clippy -D warnings` 全绿通过 | e2e | - |
