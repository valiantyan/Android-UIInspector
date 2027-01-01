- Task-ID: 0006-wp05-gates-release-and-sample-app-e2e

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-01 | 为 `scripts/build-agent.sh` 实现 `--if-needed` 内容 SHA-256 增量校验（状态落盘于 `target/agent-build/agent-inputs.sha256`），在 `scripts/check-project.sh`、`scripts/build-desktop-app.sh` 与 `scripts/e2e_project_runner.py` 统一接入；升级 `crates/inspector-adb/build.rs` 监控探针源码并输出过期 `cargo:warning` | `scripts/build-agent.sh`, `scripts/build-desktop-app.sh`, `scripts/check-project.sh`, `scripts/e2e_project_runner.py`, `crates/inspector-adb/build.rs` |
| TASK-02 | REQ-02 | 补强 `scripts/check-project.sh`：`docs/tasks/*/e2e-plan.json` 全量覆盖率校验、三架构 `.so` ELF（16KB 对齐 / `Agent_OnAttach` / 零业务 `@plt`）校验、`tests/*.e2e.ts` 反作弊扫描与 `tsc --noEmit`（新增 `tsconfig.json` 与 TS 依赖/类型修正）、`CI=true` 时 `cargo --locked`、`UrlConnectionHook.java` 迁入 `BASELINES` 并修复 `production_loc` 词法/括号深度统计；统一 `.github/workflows/{ci,release}.yml` 的 `actions/checkout` 版本 | `scripts/check-project.sh`, `tsconfig.json`, `package.json`, `package-lock.json`, `.github/workflows/ci.yml`, `.github/workflows/release.yml` |
| TASK-03 | REQ-03 | 加固 `scripts/e2e_project_runner.py`（多 AC `desktop` 强制 `pass_patterns`、禁 `-o`/`--grep`/`--only`、拦截 `report.json` `skip.cause == "only"` 与 `.only`/focus 过滤、先于日志尾检测 0 用例空跑、调用 `build-agent.sh --if-needed`）并扩充 `scripts/tests/test_e2e_project.py`；加固 `.github/workflows/release.yml`（硬校验 `TAG == "v${VERSION}"` 与产物检查）和 `scripts/publish-release.sh`（前置 `./scripts/check.sh` 与 `gh auth status`，打标推送前校验 `SHA256SUMS` 与 `lipo -archs`） | `scripts/e2e_project_runner.py`, `scripts/tests/test_e2e_project.py`, `.github/workflows/release.yml`, `scripts/publish-release.sh`, `scripts/build-release-dmg.sh` |
| TASK-04 | REQ-04 | 扩充 `sample-app/`（确定性本地 loopback GET/POST/500、Dialog、CustomView、隐藏节点、`onNewIntent` 触发流量）与 `scripts/build-sample-app.sh`（构建 debug + release 双 APK 并支持 `--install`）；为网络导出新增测试隔离 `--export-dir` / `AUI_EXPORT_DIR`；升级 `crates/inspector-app/examples/e2e.rs`（`--tap-id` 未命中返回错误、拆出 `--perf-slo`、默认兼容 `com.example.inspectordemo`）；重构与扩充 `tests/*.e2e.ts` 去私有化、修复弱断言/0 断言、`readPssKb()` 抛错 + 宿主 RSS、拆分 ADB 套件并补齐 `SetupGuide`/Release 降级/导出落盘/ADB 流式中止 E2E | `sample-app/`, `scripts/build-sample-app.sh`, `crates/inspector-app/src/views/network_window/export.rs`, `crates/inspector-app/examples/e2e.rs`, `e2e.config.ts`, `tests/` |
| TASK-05 | REQ-01, REQ-02, REQ-03, REQ-04 | 执行 Shift-Left 变异反证（`waitForTimeout` 注入、`--grep` 注入、坏 ELF/缺 `e2e-plan.json` 拦截、过期探针告警与 `--tap-id` 未命中报错后恢复），冻结 `04-acceptance.md` 与 `e2e-plan.json`，运行 `./scripts/e2e.sh` 生成 `05-e2e-report.md` 并通过 `./scripts/check.sh` | `docs/tasks/0006-wp05-gates-release-and-sample-app-e2e/` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（不引入新领域术语）。
- 是否需要新增或替换 `docs/adr/`：否（完全遵循既有 ADR-0001～ADR-0007 决策）。
- 是否触及 `docs/invariants.md`：否（通过 Shift-Left 机械门禁强化既有 16KB/零 PLT、主线程安全与 E2E 证据不变量）。

## 风险与回滚方案

- 风险 1：新增 `e2e-plan.json` 与 `production_loc` 校验误伤历史归档任务 `0001`～`0005` 或存量生产文件。应对：改动前已逐一核查 `0001`～`0005/e2e-plan.json` 与全部 `.rs` `#[cfg(test)]` 形态，改动后立即在全部历史目录运行 `./scripts/check.sh` 复验。
- 风险 2：桌面 E2E 在无外部私有 App 的模拟器上因网络或 UI 时序波动。应对：使用 `sample-app` 本地 loopback `127.0.0.1` 确定性 HTTP 响应、按 `serial`/`pkg` 精确选择设备与进程、按 `wm size` 动态算坐标，并用真实可观测 locator / `expect.poll` 等待。
- 风险 3：CI `macos-latest` 运行 `tsc --noEmit` 缺少 `node_modules`。应对：将 `typescript` 与 `@types/node` 纳入 `package.json` `devDependencies` 并在 `.github/workflows/ci.yml` 增加 `actions/setup-node` + `npm ci`。
- 回滚方案：本任务全部改动位于独立特性分支 `chore/wp05-gates-release-and-sample-app-e2e`，可通过 `git reset --hard 4f3b965` 一键回退至 WP-04 绿灯基线。
