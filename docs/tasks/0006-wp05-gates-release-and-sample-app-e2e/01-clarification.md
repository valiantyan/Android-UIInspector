- Task-ID: 0006-wp05-gates-release-and-sample-app-e2e
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 在 WP-00～WP-04 完成后，仓库质量门禁、发布流水线与桌面/探针 E2E 仍存在以下关键缺口：
  1. **过期探针静默复用**：`scripts/build-desktop-app.sh`、`scripts/check-project.sh`、`scripts/e2e_project_runner.py` 与 `crates/inspector-adb/build.rs` 缺乏基于内容哈希的增量校验与过期告警，修改端侧 `.java`/`.c` 后运行桌面或探针 E2E 可能静默复用旧资产。
  2. **Shift-Left 门禁与 CI 漏项**：`scripts/check-project.sh` 未机械校验 `docs/tasks/*/e2e-plan.json` 覆盖率、三架构 `.so` ELF（16KB 页对齐、`Agent_OnAttach` 导出、业务函数零 `@plt`）、`tests/*.e2e.ts` 反作弊关键字与 TypeScript 类型检查、`CI=true` 下的 `cargo --locked`；`UrlConnectionHook.java` 仍处于 `EXEMPT` 豁免而非只降不增基线，且 `production_loc` 在存在前置 `#[cfg(test)]` 项或非尾置 `mod tests` 时统计失真；`.github/workflows/{ci,release}.yml` 的 `actions/checkout` 主版本不一致。
  3. **E2E 执行器与发布链路漏洞**：`scripts/e2e_project_runner.py` 未强制多 AC `desktop` 步骤提供 `pass_patterns`、未拦截 `-o`/`--grep`/`--only`、未解析 `report.json` 的 `skip.cause == "only"` / focus 过滤、且在写入 `[e2e-project]` 日志尾之后才执行 0 用例检测；`.github/workflows/release.yml` 缺少 `TAG == "v${VERSION}"` 硬校验；`scripts/publish-release.sh` 未前置执行 `./scripts/check.sh` 与 `gh auth status`，也未在打标推送前校验 `SHA256SUMS` 与 `lipo -archs`。
  4. **E2E 强耦合外部私有 App 且存在弱断言与覆盖空白**：`tests/desktop-inspector.e2e.ts` 与 `tests/network-curl-window.e2e.ts` 默认引用外部私有包名及私有 Header/固定 1080p 坐标/硬编码 `dev-0`/`proc-0`，包含 0 断言切换与失败静默归零的 `readPssKb()`；`crates/inspector-app/examples/e2e.rs` 的 `--tap-id` 未命中直接静默跳过且性能 SLO 与功能检查耦合；`tests/adb-command-center.e2e.ts` 过胖；缺失 `SetupGuide`、Release 只读降级、网络导出落盘文件校验与 ADB 流式中止 E2E。

## 目标定义

- 完成 WP-05 闭环加固：实现探针 SHA-256 增量构建与过期告警、补齐 `check-project.sh`/`e2e_project_runner.py`/发布流水线机械门禁，并将全套桌面与探针 E2E 彻底去私有化至内置 `sample-app`（debug + release），确保 `./scripts/e2e.sh` 与 `./scripts/check.sh` 全绿且不破坏历史归档任务 `0001`～`0005`。

## 已确认决策

- 经维护者 `@valiantyan` 按总计划 WP-05 范围预先批准执行，直接推进至实现与实机验收闭环。
- 严格遵守 `AgentScaffold` 零魔改红线：不触碰 12 个上游锁定脚本/模板文件，不改动历史归档 `docs/tasks/0001`～`0005` 文档与报告。
- 不升级应用版本号（保持 `v3.4.1`），不引入任何外部私有包名至代码、测试、文档或证据日志。
- `sample-app` 同时构建 `com.example.inspectordemo`（debuggable）与 `com.example.inspectordemo.release`（non-debuggable）双 APK，以 100% 自包含方式覆盖 JVMTI 附着、本地回环 HTTP 抓包（GET/POST/500）、Dialog、CustomView、隐藏节点与 Release 只读降级 E2E。
- 为支持网络导出真实落盘校验而不污染用户 `~/Downloads` 或受系统保存弹窗焦点干扰，为桌面应用新增仅在测试启动参数/环境变量显式传入时生效的 `--export-dir` / `AUI_EXPORT_DIR` 隔离机制（未设置时保持原生保存对话框不变）。

## 范围边界与 Non-Goals

- 不修改 12 个 `AgentScaffold` 锁定核心脚本（上游缺陷由 WP-06 另行回流）。
- 不调整应用版本号、不执行远端发版推送、不修改业务核心 UI 视觉设计（属 WP-07/WP-08）。
- 保留 `target/debug` 本地编译缓存以配合过夜无人值守流水线磁盘策略，不做破坏性全清。

## 待决问题

- 无
