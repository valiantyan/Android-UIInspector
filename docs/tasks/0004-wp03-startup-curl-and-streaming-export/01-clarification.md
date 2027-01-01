- Task-ID: 0004-wp03-startup-curl-and-streaming-export
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- **冷启冗余开销与渲染热路径同步 `stat(2)`**：
  - `crates/inspector-app/Cargo.toml` 无条件硬编码开启 `gpui_platform/runtime_shaders`，导致即使在具备完整 Xcode Metal 工具链的 macOS CI/Release 打包机上也无法预编译 `shaders.metallib`；经本机实查 `xcode-select -p` 为 `/Library/Developer/CommandLineTools`（无 `xcrun -sdk macosx metal`），因此需要最小安全特性开关：将 `runtime_shaders` 抽为可选 feature `runtime-shaders`，并在 Release 构建与 CI 门禁中按 `xcrun -sdk macosx --find metal` 自动启用 `--no-default-features` 预编译 `shaders.metallib`，本机仅装 CommandLineTools 时自动安全回退并告警，避免破坏本地 `cargo test`/`cargo run`。
  - `crates/inspector-app/src/main.rs` 在 `gpui_component::init(cx)` 后无条件调用冗余的 `apply_gpui_theme(GlassThemeMode::Dark, cx)`，而 `InspectorApp::new` 紧接着又按用户配置与窗口外观再次调用 `apply_gpui_theme`，造成重复主题初始化。
  - `InspectorApp::new` 与 `SourceConfig::load_from` 在主线程同步双次调用 `detect_installed_ides()` 扫描 `/Applications` 及 `~/Applications`；`set_project_root_dir` 在主线程同步执行 `validate_source_root()`（递归目录扫描与多次 `canonicalize`）；`toolbar.rs`、`launcher.rs`、`property_panel.rs`、`hierarchy_tree.rs` 在每次 `render()` 热路径反复调用 `path.is_dir()` 触发每帧 4–10+ 次文件系统 `stat(2)`。
- **2MB POST cURL 展开假死与主线程大包复制阻塞**：
  - `crates/inspector-protocol/src/network.rs` 的 `try_pretty_json` 使用 `serde_json::from_str::<serde_json::Value>` + `serde_json::to_string_pretty` 对大 JSON 构造完整 DOM（在 `serde_json/preserve_order` 下 `size_of::<Value>() == 80B`），2MB JSON 触发数万次分配。
  - `crates/inspector-app/src/views/network_window/response_view.rs` 展开含 2MB 请求体的 cURL 时在主线程对全量正文美化并直接构建数万个非虚拟化 `div`，导致界面假死；`request_card.rs` 点击「复制 cURL」对 `>64KB` 请求体在主线程同步拼接完整 cURL 阻塞渲染。
- **16×2MB 满载多格式导出内存峰值放大（+96 MiB）**：
  - `crates/inspector-app/src/views/network_window/export.rs` 导出 JSON/TXT/Excel 前统一调用 `build_export_items()` 将全部记录的 cURL、Headers、响应体全量深拷贝至 `Vec<ExportedNetworkItem>`，再构造完整大 `String` 落盘；
  - Excel 导出对 2MB 字符串全量过滤拷贝后再截断至 32,767 UTF-16 code units（丢弃 98.4% 拷贝），且未启用 `rust_xlsxwriter` 已自带的零额外依赖 `streaming` 特性（经实查 `~/.cargo/registry/.../rust_xlsxwriter-0.107.0/Cargo.toml`，`streaming = []` 不引入任何新 crate，`constant_memory` 依赖 `tempfile` 故不采用）；同时 `default_export_dir()` 缺少 Windows `USERPROFILE` 回退路径。

## 目标定义

- 在**零新增 crate 依赖**与不升级版本号（保持 `3.4.1`）的前提下，完整交付 WP-03：
  1. 完成冷启瘦身（Metal Shader 预编译可选 feature + 消除冗余主题初始化 + `detect_installed_ides`/`validate_source_root` 后台化 + `source_root_valid` 缓存彻底消灭渲染期 `path.is_dir()`）；
  2. 实现零 DOM 流式 JSON 美化器、2MB POST cURL 有界虚拟化预览（主线程 `< 1 ms`、DOM 常数级）以及 `>64KB`「复制 cURL」后台异步生成；
  3. 废除 `build_export_items` 全量深拷贝，实现 JSON/TXT/Excel（`rust_xlsxwriter/streaming` + 单遍早停 `sanitize_excel_cell_into` + 有界流式 cURL）全流式导出与 Windows `USERPROFILE` 下载目录回退，并以独立 `CountingAlloc` 集成测试验证 16×2MB 满载峰值额外堆分配（TXT `< 256 KB`、Excel `< 2 MiB`、JSON `< 6 MiB`），同时复测 Release 实机冷/热启基线。

## 已确认决策

- 按维护者预先批准范围（`remediation-and-optimization-plan.md` WP-03）在独立特性分支 `perf/wp03-startup-curl-and-streaming-export` 实施交付，保持版本号 `v3.4.1` 不变。
- `crates/inspector-app/Cargo.toml` 新增 `runtime-shaders = ["gpui_platform/runtime_shaders"]` 可选 feature（保留在 `default` 以兼容无完整 Xcode 的 CommandLineTools 本地开发环境；`scripts/build-desktop-app.sh --release`、`scripts/build-release-dmg.sh` 与 `scripts/check-project.sh` 在检测到 `xcrun -sdk macosx --find metal` 时自动传 `--no-default-features` 启用预编译 `shaders.metallib`，缺失时打印清晰告警并回退）。
- 启用 `rust_xlsxwriter = { version = "0.107", features = ["streaming"] }`，确保 `Cargo.lock` 零新增外部 crate 依赖。
- 严格遵守 WP-02 的 `format_curl()` 原字节复现与安全转义契约、`scripts/check-project.sh` 生产代码行数基线与 `docs/invariants.md` 零阻塞及缓存对称清理不变量。
- 所有桌面与基线 E2E 仅使用公开包 `com.google.samples.apps.nowinandroid.demo.debug`，严禁在任何代码、任务文档或 `evidence/*.log` 中出现外部私有包名。

## 范围边界与 Non-Goals

- 不引入任何新第三方 crate 依赖；不升级应用版本号（保持 `3.4.1`）。
- 不修改 12 个 `AgentScaffold` 上游锁定脚本；不手改 `05-e2e-report.md`；不涉及端侧 Java/C 探针源码。
- 不涉及 WP-09/WP-10（`.cached()` 全面板重构与 24B `JsonTape` 响应树替换）。

## 待决问题

无
