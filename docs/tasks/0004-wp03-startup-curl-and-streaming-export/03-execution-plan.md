- Task-ID: 0004-wp03-startup-curl-and-streaming-export

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 将 `gpui_platform/runtime_shaders` 移入 `inspector-app` 可选 feature `runtime-shaders`（默认保留兼容仅装 CLT 的本机开发），并在 `scripts/build-desktop-app.sh`、`scripts/build-release-dmg.sh`、`scripts/check-project.sh` 中按 `xcrun -sdk macosx --find metal` 自动切换 `--no-default-features` 预编译 `shaders.metallib`；删除 `main.rs` 冗余 `apply_gpui_theme` | `crates/inspector-app/Cargo.toml`、`crates/inspector-app/src/main.rs`、`scripts/build-desktop-app.sh`、`scripts/build-release-dmg.sh`、`scripts/check-project.sh` |
| TASK-02 | REQ-01 | 移除 `SourceConfig::load_from` 同步 `detect_default_ide()`，在 `InspectorApp::new` 改为后台单次 `detect_installed_ides()` 并回填默认 IDE；将 `set_project_root_dir` 的 `validate_source_root()` 迁至后台带代际校验执行；在 `state/source.rs` 新增 `SourceRootValidityCache` 状态机缓存 `source_root_valid` 与 `is_source_root_missing`，更新 `toolbar.rs`、`launcher.rs`、`property_panel.rs`、`hierarchy_tree.rs`、`state/session.rs`、`state/mod.rs` 彻底消灭渲染热路径 `path.is_dir()` | `crates/inspector-source/src/config.rs`、`crates/inspector-app/src/state/{mod,source,session}.rs`、`crates/inspector-app/src/views/{toolbar,launcher,property_panel,hierarchy_tree}.rs` |
| TASK-03 | REQ-02 | 在 `inspector-protocol/src/network.rs` 实现零 DOM 流式 JSON 美化器（支持全量严格校验模式与有界行/字节早停预览模式）以及零分配 `write_curl_to` / `write_curl_fmt` 流式输出（`format_curl()` 直接复用保证逐字节一致），补齐覆盖特殊字符、Unicode、畸形/截断回退与大包性能单测 | `crates/inspector-protocol/src/network.rs`、`crates/inspector-protocol/src/lib.rs` |
| TASK-04 | REQ-03 | 在 `store.rs`、`response_view.rs`、`request_card.rs`、`network_window/mod.rs` 实现大请求体（`>16KB` 或超长）cURL 有界前缀虚拟化预览（固定视口 `uniform_list`、上限 2,000 行截断提示、常数级 DOM、对称清理 `curl_scroll_handles`）与 `>64KB`「复制 cURL」后台异步生成写入剪贴板，并补充 `<1ms` 2MB 预览单测 | `crates/inspector-app/src/views/network_window/{mod,store,response_view,request_card}.rs` |
| TASK-05 | REQ-04 | 开启 `rust_xlsxwriter` 的 `streaming` feature（零新增 crate 依赖），拆出纯 Rust 流式导出引擎 `export_stream.rs`：JSON/TXT 改 64KB `BufWriter<File>` 基于引用逐条流式写出（含流式 JSON 字符串转义 `write_curl_to`），Excel 改单遍早停 `sanitize_excel_cell_into` + 有界流式 cURL + `add_worksheet_with_streaming`，补齐 Windows `USERPROFILE` 下载目录回退；新增独立 `CountingAlloc` 集成测试 `crates/inspector-app/tests/streaming_export_alloc.rs` 实测 16×2MB 峰值内存并解包校验 `.xlsx` `sheet1.xml` | `crates/inspector-app/Cargo.toml`、`crates/inspector-app/src/views/network_window/{export,export_stream}.rs`、`crates/inspector-app/tests/streaming_export_alloc.rs` |
| TASK-06 | REQ-01, REQ-02, REQ-03, REQ-04 | 执行 Shift-Left 关键变异反证、冻结 `04-acceptance.md`、编写 `e2e-plan.json`、在在线模拟器公开包复测 Release 基线、运行 `./scripts/e2e.sh` 产出 `05-e2e-report.md` 并确保 `./scripts/check.sh` 全绿 | `docs/tasks/0004-wp03-startup-curl-and-streaming-export/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（不新增领域概念或公开协议术语）。
- 是否需要新增或替换 `docs/adr/`：否（延续 ADR-0005 渲染隔离与嵌套滚动约定，不改变底层通信/探针决策）。
- 是否触及 `docs/invariants.md`：是（进一步落实 §1 主线程零阻塞 I/O 与 §6 热路径零深拷贝/虚拟化/滚动句柄对称清理不变量）。

## 风险与回滚方案

- **本机缺少 Xcode `metal` 工具链风险**：本机仅安装 `/Library/Developer/CommandLineTools`，无 `xcrun -sdk macosx metal`。通过保留 `default = ["runtime-shaders"]` 并在 Release 打包脚本与 `check-project.sh` 中按 `xcrun -sdk macosx --find metal` 自动切 `--no-default-features`，确保具备 Xcode 的 CI/发布机默认预编译 `shaders.metallib`，本机 CLT 环境不阻塞开发与测试；若需回滚仅恢复 `Cargo.toml` 及脚本条件判断即可。
- **零 DOM JSON 美化器严格性风险**：若状态机遗漏 RFC 8259 边界可能误格式化畸形 JSON 或漏转义；通过全面单测（含与 `serde_json` 交叉比对及 Shift-Left 变异反证）兜底。
- **`rust_xlsxwriter` `streaming` 模式调用顺序风险**：流式工作表要求列宽/冻结/表名在写单元格前完成；通过解包校验真实 `.xlsx` 内 `xl/worksheets/sheet1.xml` 5 列表头与内容及 16×2MB `CountingAlloc` 集成测试闭环验证。
