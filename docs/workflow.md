# Android UI Inspector 开发、测试与协作标准工作流

本文件规定 `Android-UIInspector` 的 Issue 先行机制、四阶段任务文档与豁免门禁（接入 `AgentScaffold`）、分支与 PR 闭环、自动化 E2E 回归流程（证据契约与编写红线见 [`docs/e2e-testing.md`](./e2e-testing.md)）、GitHub Actions CI 门禁、ADR-0007 发版验收、`AgentScaffold` 上游问题回流及收尾清理规范。

---

## 1. Issue 先行原则与 PR 标题规范

- **Issue 先行（No Issue, No PR）**：除独立实验分支初始化外，所有业务工作在动手改代码前先在 GitHub 创建对应 Issue（通过 Web 模板或 `gh issue create`），并在 PR 正文使用 `Closes #<id>` 关联：
  - **Bug 修复**：`--label bug`，写明复现步骤、预期行为、实际现象与日志证据；
  - **自动化 E2E 发现的缺陷**：按 `docs/e2e-testing.md` 确认属于业务代码 Bug 后使用 `e2e_failure.yml` 模板或 `--label bug,e2e`，记录失败用例、命令、failure traces / 错误码与设备环境；
  - **新增功能 / 需求迭代**：`--label enhancement`，写明需求目标、变更范围与验收标准；
  - **工程规范 / 架构重构**：写明重构动机、拆分边界与验收标准。
- **PR 标题必须遵循 Conventional Commits**（CI `pr-policy` 强阻断）：
  - 格式：`^(feat|fix|perf|refactor|docs|style|test|build|ci|chore|revert)(\(<scope>\))?!?: .+`
  - 示例：`feat(app): 支持自定义过滤条件`、`fix(adb): 修复重复挂载竞态`、`chore(workflow): 同步 AgentScaffold 门禁脚本`
  - 推荐使用 **Squash and merge** 合入，确保提交历史与 PR 标题一致。

---

## 2. 三位版本号规则（`vX.Y.Z`，保留 ADR-0007，跳过 Release Please）

本仓库保留 [`docs/adr/0007-non-semver-versioning-and-adhoc-macos-release.md`](./adr/0007-non-semver-versioning-and-adhoc-macos-release.md)，**不启用** `AgentScaffold` 的 `release-please`（按其规范跳过 `release-please.yml` / `release-please-config.json` / `.release-please-manifest.json` / `version.txt`）。每次面向用户的代码变更，按改动性质决定版本号递增，同一轮迭代包含多类改动时取最高级别：

| 变更类型 | 版本号递增规则 | 示例（基于 `v3.4.1`） | 是否触发 GitHub Release |
| --- | --- | --- | --- |
| 架构调整 / 性能优化（`perf` / 架构重构） | 主版本 +1，中位与末位归零 | `v3.4.1 → v4.0.0` | 是 |
| 新增功能 / 需求迭代（`feat`） | 中间位 +1，末位归零 | `v3.4.1 → v3.5.0` | 是 |
| 修复缺陷（`fix`） | 末位 +1 | `v3.4.1 → v3.4.2` | 是 |
| 纯文档 / 工程规则 / CI 维护（`docs` / `chore` / `ci`） | 不变更版本号 | 保持 `v3.4.1` | 否 |

升版时必须在 PR 内同步更新以下 4 处，缺一不可（由 `scripts/check-project.sh` 机械校验）：
1. `Cargo.toml` 的 `version = "X.Y.Z"`（以及运行 `./scripts/check.sh` 自动同步的 `Cargo.lock`）；
2. `assets/Info.plist` 的 `CFBundleShortVersionString`（设为 `X.Y.Z`）与 `CFBundleVersion`（整数 +1）；
3. 根目录 `CHANGELOG.md` 顶部新增 `## vX.Y.Z` 章节，写清楚本次新增/修复/优化内容；
4. 若涉及用户可见交互或快捷键变更，同步更新 `README.md` 与 `docs/acceptance-checklist.md`。

---

## 3. 四阶段任务文档流与改动豁免边界

### 3.1 改动分级与豁免规则

| 改动类型 | 是否需要任务目录（`docs/tasks/<id>-<slug>/`） | CI `pr-policy` 门禁行为 |
| --- | --- | --- |
| 功能需求（`feat`）、架构变更、非平凡缺陷修复（`fix`） | **必须** | 强校验 `01`～`05` + `evidence/` 全通过 |
| 命中 `verify-tasks.py` 原生白名单的纯文档/治理文件（`README.md`、`AGENTS.md`、`CLAUDE.md`、`GLOSSARY.md`、`CODING_STANDARDS.md`、`CHANGELOG.md`、`docs/architecture.md`、`docs/invariants.md`、`docs/workflow.md`、`docs/e2e-testing.md`、`docs/adr/`、`.out-of-scope/`、`.github/ISSUE_TEMPLATE/` 等） | 免建 | 路径命中豁免白名单，自动放行 |
| 极小单行/笔误/杂项修复，或仅改动未入上游白名单的纯项目文档（如 `docs/acceptance-checklist.md`、`docs/screenshots/`） | 免建（须在 PR 正文写明豁免理由） | 添加 `skip-task-docs` 标签放行 |

> 注意：修改 `scripts/`、`.github/workflows/` 或任意 `crates/`、`agent-android/`、`agent-native/` 业务源码均**不在**默认路径豁免范围内。

### 3.2 四阶段执行与人工审批节奏

1. **创建任务目录**：运行 `./scripts/new-task.sh <id> <slug>` 创建 `docs/tasks/<id>-<slug>/`。
2. **需求澄清（`01-clarification.md`）**：明确背景、目标、已确认决策与 Non-Goals，清空待决问题。须经维护者在对话中明确批准后，由 Agent 写入 `Status: Confirmed`、`Confirmed-By: @valiantyan` 与 `Confirmed-At: YYYY-MM-DD`。
3. **需求冻结（`02-requirements.md`）**：列出稳定 `REQ-xx` 与覆盖全部 `REQ-xx` 的 `AC-xx`（默认 `verify: e2e`，`manual` 必须经人工显式批准并写明非占位豁免理由）。须经维护者在对话中明确批准后，写入 `Status: Approved`、`Approved-By: @valiantyan` 与 `Approved-At: YYYY-MM-DD`。**冻结前严禁进入业务编码。**
   - **清晰小 Bug 提速规则**：对于范围清晰、根因明确的非平凡小 Bug，经维护者同意可在同一轮对话中同时确认 `01-clarification.md` 与 `02-requirements.md`，但两个文件的审批元数据仍须分别完整落盘。
4. **执行计划与实施（`03-execution-plan.md`）**：拆解 `TASK-xx` 并确保每条 `REQ-xx` 至少被一个 `TASK-xx` 覆盖；按计划实施编码并补齐单元测试。
5. **冻结验收与 E2E 证据链（`04-acceptance.md` + `e2e-plan.json` + `05-e2e-report.md`）**：
   - 将 `04-acceptance.md` 设为 `Status: Frozen`，验收清单与 `02-requirements.md` 保持 100% 一致；
   - 按 [`docs/e2e-testing.md`](./e2e-testing.md) 编写 `e2e-plan.json`（如有经批准的 `manual` 项，先补齐 `evidence/manual-signoff.json` 及非空证据文件）；
   - 运行 `./scripts/e2e.sh docs/tasks/<id>-<slug>` 执行真实 E2E 并确定性生成带 SHA-256 的 `05-e2e-report.md`（**严禁手改 `05-e2e-report.md`**）。
6. **任务归档**：任务目录随 PR 合并长期归档保留，后续每次 `./scripts/check.sh` 都会全量复验历史归档目录一致性。

---

## 4. 端到端研发闭环

### Step 1：拉取特性分支
- 从当前基准分支（日常迭代为 `main`；`AgentScaffold` 专项验证轨为独立基线分支 `valiantyan/feat-integrate-agent-scaffold`）创建独立特性分支，前缀遵循 `feat/`、`fix/`、`refactor/`、`perf/`、`chore/`、`docs/`。
- 提交信息遵循 Conventional Commits，例如：`feat(app): ...`、`fix(adb): ...`、`refactor(app): ...`、`chore(ci): ...`。

### Step 2：本地全量质量门禁与单元测试
- 每次提交前必须执行：
  ```bash
  ./scripts/check.sh
  ```
  依次通过：`[1/5]` Shell 语法 → `[2/5]` Python 语法 → `[3/5]` 脚手架与 `e2e-project` 单元测试 → `[4/5]` `verify-tasks.py --all` → `[5/5]` `scripts/check-project.sh`（版本同步、生产代码行数基线、探针产物校验、`AgentPureSelfTest`、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`）。
- 若修改了 `agent-native/` 或 `agent-android/`，显式重新运行 `./scripts/build-agent.sh` 验证三架构 `.so` 与 `aui_agent.dex`。
- 新增非平凡逻辑（协议解析、ADB 输出解析、属性解析、源码匹配、状态机边界）必须附带可脱离设备与窗口运行的单元测试。
- **逃逸缺陷 Shift Left 与临时撤销反证**：修复用户反馈或真机逃逸的 Bug 时，必须将最小可脱离真机运行的回归检查前移至 `./scripts/check.sh`（如 `AgentPureSelfTest` 的 Host-JVM 反射仿真 + Java→Rust 契约夹具或 Rust 单元测试），并通过「临时撤销核心修复 → 运行 `./scripts/check.sh` / 目标单测确认红灯捕获 → 恢复修复并全量复验」证明检查真实有效。
- **性能与内存回归门禁（按命中范围强制触发）**：当改动涉及桌面渲染热路径 / 滚动列表 / 高频事件循环（`crates/inspector-app/src/views/`、`state/events.rs`）、缓存/队列/大对象持有逻辑，或端侧探针 Hook / 采集与常驻线程（`agent-android/`、`agent-native/`）时，提交前必须完成以下验证（纯文档、配置或静态文案改动跳过）：
  1. **卡顿与流畅度**：对照 `docs/invariants.md` 第 6 节核查热路径无全量深拷贝、无折叠项重复解析与无关高频重绘，并为大负载边界（如大列表同步、预算淘汰、长响应截断/软换行）补充单元测试；实机在大量数据下连续快速滑动、展开/收起及搜索跳转无明显掉帧或卡死。
  2. **内存泄漏与资源回收**：核查新增缓存、队列与按项 Map 在收起/清空/淘汰/断连时全部对称释放；实机在连续刷新/抓包、反复开关窗口与清空前后分别采样宿主 RSS（`ps -o rss= -p <pid>`）与目标进程内存（`adb shell dumpsys meminfo <pkg>`），确认内存回落稳定、无单调上涨及线程/FD 泄漏。

### Step 3：实机自动化 E2E 与缺陷处理
- 通过 `./scripts/e2e.sh docs/tasks/<id>-<slug>` 调度 `e2e-plan.json` 完成真机/桌面 E2E 验证并生成 `05-e2e-report.md`；需要单独调试时也可直接运行 `npx e2e run <文件路径>` 或 `cargo run -p inspector-app --example e2e -- --pkg <pkg> --repo <repo>`。
- 涉及桌面窗口交互时，结合 `docs/e2e-testing.md` 与 `docs/acceptance-checklist.md` 完成实机回归。
- **发现缺陷处理规程**：按 `docs/e2e-testing.md` 失败处理与红线执行，严禁删用例、`skip`、放宽断言、改预期值、盲目加超时/重试或引入固定 `sleep`；重试才通过不算修复完成。

### Step 4：创建 PR、等待 CI 绿灯、合入与发版
- 推送分支并创建 PR（标题必须符合 Conventional Commits），填写 `.github/PULL_REQUEST_TEMPLATE.md`（含 `Closes #<id>`、`check.sh` 与 E2E 验证记录及「AgentScaffold 检验记录」）。
- 等待 `.github/workflows/ci.yml` 的 `pr-policy`（`ubuntu-latest`）与 `check-macos`（`macos-latest`）全部绿灯：
  ```bash
  gh pr checks --watch
  ```
- **云端 CI 排队拥堵处理**：若 `check-macos`（`macOS scaffold / agent / fmt / clippy / test`）因 GitHub hosted `macos-latest` runner 容量紧张连续 2 次排队满 10 分钟仍未启动或被取消（`steps: []`），**严禁静默绕过 CI 直接合入**；必须如实报告排队超时状态，由用户明确选择「继续等待/重试云端 CI」或「基于本机全量 `./scripts/build-agent.sh` + `./scripts/check.sh` + E2E 绿灯合入并执行 `./scripts/publish-release.sh` 本地兜底发版」。
- CI 全部绿灯后执行 Squash 合并并删除远端特性分支（注意：专项验证轨的 PR 合入专项基线分支，不合入 `main`）。
- 仅当合入 `main` 且按第 2 节规则需要发布 GitHub Release 时，在最新 `main` 上打 `vX.Y.Z` 标签推送触发 `.github/workflows/release.yml` 并跟踪验收：
  ```bash
  git tag -a vX.Y.Z -m "Release vX.Y.Z"
  git push origin vX.Y.Z
  gh run watch --exit-status
  gh release view vX.Y.Z
  ```
- **云端 macOS Runner 排队超时 / 抢占失败兜底**：可在最新 `main` 的 Apple Silicon 本机执行 `./scripts/publish-release.sh`（自动校验 `main` 与 `CHANGELOG.md`、打包签名 DMG 与 `SHA256SUMS`、上传 Release 并核验）。无论走云端还是本机兜底，必须确认 `gh release view vX.Y.Z` 同时包含非空更新日志、`Android-UI-Inspector-X.Y.Z-macos-arm64.dmg` 与 `SHA256SUMS`。

---

## 5. `AgentScaffold` 同步基线与上游问题回流规程

- **当前同步基线**：`https://github.com/valiantyan/AgentScaffold` `@ b044449`（`main`）。
- **核心文件零魔改约定**：以下 12 个文件保持与 `AgentScaffold` 上游逐字节一致，所有项目定制逻辑统一收敛到 `scripts/check-project.sh`、`scripts/e2e-project.sh` / `scripts/e2e_project_runner.py` 及项目文档：
  - `docs/tasks/.gitkeep`
  - `docs/tasks/.templates/01-clarification.md` ～ `04-acceptance.md`
  - `scripts/check.sh`、`scripts/e2e.sh`、`scripts/new-task.sh`
  - `scripts/task_contract.py`、`scripts/generate-e2e-report.py`、`scripts/verify-tasks.py`
  - `scripts/tests/test_task_gates.py`
- **实战检验与上游回流闭环**：
  1. 每次在 `Android-UIInspector` 完成新需求或 Bug 修复的验收后，在 PR 模板「AgentScaffold 检验记录」中显式评估：四阶段文档流、`verify-tasks.py`、`generate-e2e-report.py`、`e2e.sh`、`check.sh` 或 `pr-policy` 是否存在 Bug、误报、漏检或高摩擦点。
  2. 一旦在真实任务中复现问题，**不要在本仓库直接魔改上述 12 个锁定文件**；直接向 `valiantyan/AgentScaffold` 提交 GitHub Issue（注明来源任务编号、触发命令、实际现象、期望改进与最小复现证据）。
  3. 优先在 `valiantyan/AgentScaffold` 完成修复并合入 `main`，再将更新后的核心文件逐字节同步回本仓库，并更新本节基线 commit SHA。
- **独立验证分支说明**：当前独立分支 `valiantyan/feat-integrate-agent-scaffold` 从 `main` 切出专门用于承载 `AgentScaffold` 接入与持续实战检验，**不合并回 `main`**；后续用于验收检验的新需求/Bug 分支可基于该分支切出，并以该分支作为 PR 目标分支触发完整 `pr-policy` + `check-macos` 门禁。

---

## 6. 收尾清理本地 `target/` 目录

每次开发、E2E 测试与合入全部完成后，关闭测试启动的 `inspector-app` 进程并清理本地 Rust 编译产物目录，避免长期占用磁盘空间：

```bash
rm -rf target
```
