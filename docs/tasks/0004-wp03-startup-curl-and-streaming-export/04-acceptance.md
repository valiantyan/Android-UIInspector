- Task-ID: 0004-wp03-startup-curl-and-streaming-export
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0004-wp03-startup-curl-and-streaming-export` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | 在在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 复测 Release 构建 `tests/release-baseline.e2e.ts`，落盘冷/热启、工作区切屏、20× 快照与宿主 footprint/RSS 对比数据且验证宿主机 `config.json` 零污染 | e2e | - |
| AC-02 | REQ-02 | `inspector-protocol` 单元测试验证零 DOM 流式 JSON 美化器处理嵌套对象/数组、字符串特殊转义（引号/反斜杠/换行/Unicode）、大数字/精度保留、畸形/截断 JSON 安全回退、大包有界预览性能，且 `write_curl_to` 与 WP-02 `format_curl()` 100% 字节一致 | e2e | - |
| AC-03 | REQ-03 | Release 模式单元测试实测 2MB POST JSON 请求体构建有界 cURL 预览视图模型主线程耗时 `< 1 ms`、行数/字节上界与截断提示正确、视口固定高度对应常数级渲染行数（<=20），且验证 `>64KB` 请求体命中异步复制 cURL 路径及滚动句柄对称清理 | e2e | - |
| AC-04 | REQ-04 | 独立 `CountingAlloc` 全局分配器集成测试（Release）对 16×2MB 满载导出实测额外堆峰值满足 TXT `< 256 KB`、Excel `< 2 MiB`、JSON `< 6 MiB`，并校验导出 JSON 合法 5 字段数组与 WP-02 语义一致、解包校验 `.xlsx` 内 `xl/worksheets/sheet1.xml` 5 列表头与内容 100% 正确、校验单遍早停 `sanitize_excel_cell_into` 与 Windows `USERPROFILE` 下载目录回退 | e2e | - |
| AC-05 | REQ-01 | 运行 `./scripts/check-project.sh` 验证 `SourceRootValidityCache` 非渲染期缓存单测、全量 Rust 单测、Host-JVM 自测、LOC 基线、版本同步、`rustfmt` 与 `clippy -D warnings` 全绿通过 | e2e | - |
