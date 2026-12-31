- Task-ID: 0008-wp08-ux-features-and-doc-sync
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0008-wp08-ux-features-and-doc-sync` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02 | Rust 单元测试全部通过：覆盖属性 `16dp`/`48px`/`14sp`/`#FFF`/`#80F0` 解析换算、`format_diff_as_compose` 含 `Modifier.graphicsLayer` 5 项 Transform、`xml_attr_for` camelCase `scaleType` 与 XML 特殊字符转义、画布父子包含内边距标尺与 `use_dp_unit`、`is_tree_filtering()` 统一状态及日志筛选复制 | e2e | - |
| AC-02 | REQ-03 | Java `AgentPureSelfTest` 与 Rust 单元测试全部通过：覆盖 `WindowCollector` 浮窗保底预算与 `truncated` 标志、`ViewInspector` `@id/` 约束解析、`NetworkCaptureManager` 防抖重扫与 `hooked_okhttp_count` 协议契约、`fallback.rs` 补提 `interaction_state`/`content_desc`/`package`、`inspector-source` Compose 祖先回溯/同模块 `.kt` `testTag` 索引与新 IDE（IntelliJ IDEA/Windsurf/Trae/Antigravity）探测，且 `./scripts/build-agent.sh` 三架构 `.so` 与 `.dex` 构建通过 | e2e | - |
| AC-03 | REQ-04 | Rust 单元测试与文档零漂移校验通过：覆盖网络窗「仅失败」/`PATCH` 筛选、ADB 目录空格多词 AND 检索与控制台关键词过滤、无线连接参数校验，且全部 7 处审计文档/文案漂移已同步消除 | e2e | - |
| AC-04 | REQ-01, REQ-02, REQ-04 | 新增 `tests/wp08-ux-features.e2e.ts` 在在线模拟器实测通过：覆盖独立窗口快捷键（`⌘F`/`Esc`/`⌘W`）、Compose Diff 导出内容校验、网络窗「仅失败」筛选（基于 `sample-app` 本地 `/diagnostics/error` 500 流量）与展开 cURL 顶条收起、以及多窗存在时关闭主窗不强杀独立子窗 | e2e | - |
| AC-05 | REQ-05 | 既有全部 27 条桌面 E2E 回归用例（`desktop-inspector.e2e.ts`、`network-curl-window.e2e.ts`、`adb-command-center.e2e.ts`、`coverage-gaps.e2e.ts`、`wp02-desktop-fixes.e2e.ts`、`wp07-ui-chrome.e2e.ts`）在在线模拟器全绿零回归 | e2e | - |
| AC-06 | REQ-05 | 全量质量门禁 `./scripts/check-project.sh`（版本一致、LOC 基线、ELF 16KB/零 PLT、TS E2E 反作弊与 `tsc --noEmit`、`AgentPureSelfTest`、`fmt`、`clippy -D warnings`、`cargo test --workspace`）零警告零错误全绿通过 | e2e | - |
