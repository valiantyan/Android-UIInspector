# 05 E2E 验收报告（0004-wp03-startup-curl-and-streaming-export）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 5 | Passed: 5 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0004-wp03-startup-curl-and-streaming-export`
- Executed-At: `2026-12-30T13:32:42Z`
- Acceptance-SHA256: `20eae3099cea8affd6748f6197e9e3bad6bdea6508401aaac325e30b4a06472c`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | 在在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 复测 Release 构建 `tests/release-baseline.e2e.ts`，落盘冷/热启、工作区切屏、20× 快照与宿主 footprint/RSS 对比数据且验证宿主机 `config.json` 零污染 | e2e | PASS | `evidence/AC-01.log` | Release 实机基线复测通过（在线模拟器公开包 NowInAndroid 冷/热启、工作区切屏、20×快照与宿主 footprint/RSS 全部落盘且宿主机 config.json 零污染） |
| AC-02 | REQ-02 | `inspector-protocol` 单元测试验证零 DOM 流式 JSON 美化器处理嵌套对象/数组、字符串特殊转义（引号/反斜杠/换行/Unicode）、大数字/精度保留、畸形/截断 JSON 安全回退、大包有界预览性能，且 `write_curl_to` 与 WP-02 `format_curl()` 100% 字节一致 | e2e | PASS | `evidence/AC-02.log` | 零 DOM 流式 JSON 美化器与零分配 write_curl_to 单元测试全绿（含嵌套/转义/Unicode/畸形回退/2MB 有界预览与 WP-02 字节一致校验） |
| AC-03 | REQ-03 | Release 模式单元测试实测 2MB POST JSON 请求体构建有界 cURL 预览视图模型主线程耗时 `< 1 ms`、行数/字节上界与截断提示正确、视口固定高度对应常数级渲染行数（<=20），且验证 `>64KB` 请求体命中异步复制 cURL 路径及滚动句柄对称清理 | e2e | PASS | `evidence/AC-03.log` | Release 模式 2MB POST JSON cURL 有界虚拟化预览主线程构建耗时 < 1 ms、行数/常数 DOM 上界及 >64KB 异步复制判断全绿 |
| AC-04 | REQ-04 | 独立 `CountingAlloc` 全局分配器集成测试（Release）对 16×2MB 满载导出实测额外堆峰值满足 TXT `< 256 KB`、Excel `< 2 MiB`、JSON `< 6 MiB`，并校验导出 JSON 合法 5 字段数组与 WP-02 语义一致、解包校验 `.xlsx` 内 `xl/worksheets/sheet1.xml` 5 列表头与内容 100% 正确、校验单遍早停 `sanitize_excel_cell_into` 与 Windows `USERPROFILE` 下载目录回退 | e2e | PASS | `evidence/AC-04.log` | 独立 CountingAlloc 全局分配器 16×2MB 满载流式导出实测 TXT < 256 KiB、Excel < 2 MiB、JSON < 6 MiB，且 .xlsx sheet1.xml 5 列表头/内容、JSON 5 字段与 USERPROFILE 回退全绿 |
| AC-05 | REQ-01 | 运行 `./scripts/check-project.sh` 验证 `SourceRootValidityCache` 非渲染期缓存单测、全量 Rust 单测、Host-JVM 自测、LOC 基线、版本同步、`rustfmt` 与 `clippy -D warnings` 全绿通过 | e2e | PASS | `evidence/AC-05.log` | 全量项目质量门禁（SourceRootValidityCache 非渲染期缓存单测、全量 Rust 单测、Host-JVM 自测、LOC 基线、版本同步、rustfmt、clippy）全部通过 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 1912 | `b5c8ce3fe507c2abb0157a0f604a0cb37fec74042721e54b6573675a0b41b97e` |
| AC-02 | `evidence/AC-02.log` | 1930 | `2e1bed042b1ed00dc9a19d8069553282bab491bb0c0f5431b536ba30b4531b00` |
| AC-03 | `evidence/AC-03.log` | 876 | `f56ec69058ddc5422d9090edea7c9c766c9c89ee8d7ac349b800d7a97cc9fec2` |
| AC-04 | `evidence/AC-04.log` | 1056 | `412ac2c36ae11fd8ed94909aeb5c983293980cfa879dde023137c8c22f154e47` |
| AC-05 | `evidence/AC-05.log` | 12913 | `d9b6d9d33e54c80dd448360527a9da968ad59d7c1baf8cafa5c2507aa07d10e5` |
