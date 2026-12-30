- Task-ID: 0006-wp05-gates-release-and-sample-app-e2e
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 探针增量构建与源码过期告警：`scripts/build-agent.sh` 支持 `--if-needed` 基于探针源码与脚本 SHA-256 哈希增量判断是否重建（缓存落在 `target/` 不污染 `git status`）；`scripts/check-project.sh`、`scripts/build-desktop-app.sh` 与 `scripts/e2e_project_runner.py`（`desktop`/`probe` 运行前）统一调用 `--if-needed`；`crates/inspector-adb/build.rs` 监控探针源码变动并在源码新于已嵌入资产时发出 `cargo:warning` | P0 |
| REQ-02 | `scripts/check-project.sh` Shift-Left 门禁加固与 CI 统一：校验全部 `docs/tasks/*/e2e-plan.json` 覆盖率、三架构 `.so` ELF（`PT_LOAD p_align == 0x4000` / 导出 `Agent_OnAttach` / 业务函数零 `@plt`）、`tests/*.e2e.ts` 禁 `test.only`/`describe.only`/`test.skip`/`describe.skip`/`waitForTimeout` 与 `tsc --noEmit` 零类型错误、CI 启用 `cargo --locked`、`UrlConnectionHook.java` 移入只降不增 `BASELINES` 并修复 `production_loc` 统计逻辑，且统一 `.github/workflows/{ci,release}.yml` 的 `actions/checkout` 主版本 | P0 |
| REQ-03 | `scripts/e2e_project_runner.py` 与发布链路加固：多 AC `desktop` 步骤强要求 `pass_patterns`、禁 `-o`/`--grep`/`--only`、解析 `report.json` 拦截 `skip.cause == "only"` 与 focus 过滤、先做 0 用例检测再写 `[e2e-project]` 日志尾（配套补齐 `scripts/tests/test_e2e_project.py`）；`.github/workflows/release.yml` 硬校验 `TAG == "v${VERSION}"`；`scripts/publish-release.sh` 前置 `./scripts/check.sh` 与 `gh auth status` 并在打标推送前校验 `SHA256SUMS` 与 `lipo -archs` | P0 |
| REQ-04 | `sample-app` 扩充与桌面/探针 E2E 去私有化：扩充 `sample-app`（确定性本地 loopback HTTP GET/POST/500、Dialog、CustomView、隐藏节点及 debug/release 双 APK 构建）成为 E2E 默认目标（保留 `AUI_E2E_PKG` 覆盖）；按 `wm size` 动态算滑动、按 `serial`/`pkg` 精确匹配、消除 0 断言用例、修 `readPssKb()` 失败抛错并补宿主 RSS 采样、`examples/e2e.rs` `--tap-id` 未命中即返回错误并拆出 `--perf-slo`、拆分 `adb-command-center.e2e.ts`，并补齐 `SetupGuide`、Release 只读降级、网络导出落盘校验与 ADB 流式中止桌面 E2E | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `./scripts/build-agent.sh --if-needed` 在资产与源码 SHA-256 一致时跳过重建、源码或资产变更时自动重建且不污染工作区；`crates/inspector-adb/build.rs` 监控探针源码变动并在源码新于嵌入资产时输出 `cargo:warning` | e2e | - |
| AC-02 | REQ-02 | `./scripts/check-project.sh` 机械校验全量 `docs/tasks/*/e2e-plan.json`（兼容历史 `0001`～`0005`）、三架构 `.so` ELF（`p_align == 0x4000` / `Agent_OnAttach` / 零业务 `@plt`）、`tests/*.e2e.ts` 反作弊与 `tsc --noEmit` 零类型错误、CI `--locked` 参数、`UrlConnectionHook.java` 只降不增基线与修复后的 `production_loc` 逻辑，且 workflow 统一 `actions/checkout` 主版本 | e2e | - |
| AC-03 | REQ-03 | `python3 -m unittest scripts/tests/test_e2e_project.py` 全绿覆盖多 AC `desktop` `pass_patterns`、禁 `-o`/`--grep`/`--only`、`skip.cause == "only"` / focus 拦截、先检 0 用例再写尾与探针增量构建；`release.yml` 与 `publish-release.sh` 通过发布前门禁、Tag 一致性与产物完整性校验 | e2e | - |
| AC-04 | REQ-04 | 内置 `sample-app`（debug 与 release 双 APK）确定性编译安装至在线模拟器；`examples/e2e.rs` 在 `com.example.inspectordemo` 上通过默认模式、`--tap-id` 命中模式与 `--perf-slo` 模式，且 `--tap-id` 未命中返回非零失败 | e2e | - |
| AC-05 | REQ-04 | 无需设置私有 `AUI_E2E_PKG`，`tests/desktop-inspector.e2e.ts` 与 `tests/network-curl-window.e2e.ts` 仅依赖内置 `sample-app` 在在线模拟器全绿，包含精确设备/进程匹配、真实状态/数值断言、失败即抛错的 `readPssKb()` + 宿主 RSS 采样、动态 `wm size` 与网络导出 JSON/TXT/Excel 真实落盘校验 | e2e | - |
| AC-06 | REQ-04 | 拆分后的 ADB 命令中心套件（含流式执行中止）与覆盖空白套件（`SetupGuide` 环境体检、Release 只读降级）仅依赖内置 `sample-app`（debug + release）在在线模拟器全绿，且全量 `./scripts/check.sh` 退出码 0 | e2e | - |
