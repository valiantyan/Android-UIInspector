# Android UI Inspector 开发、测试与协作标准工作流

本文件规定 `Android-UIInspector` 的 Issue 先行机制、分支与 PR 闭环、自动化 E2E 回归流程（E2E 用例编写、等待、断言、失败处理与红线见 `docs/e2e-testing.md`）、GitHub Actions CI 门禁、发版验收与本地兜底发布及收尾清理规范。所有后续迭代（Bug 修复、自动化 E2E 缺陷、新需求、架构重构）均须按此流程执行。

---

## 1. Issue 先行原则（No Issue, No PR）

除仓库初始化外，以下所有工作在动手改代码前都必须先在 GitHub 创建对应 Issue（通过 Web 模板或 `gh issue create`）：
- **Bug 修复**：使用 Bug 模板或 `gh issue create --label bug`，写明复现步骤、预期行为、实际现象与日志证据；
- **自动化 E2E 发现的缺陷**：按 `docs/e2e-testing.md` 第 5 节确认属于业务代码 Bug 后，使用 E2E 模板或 `gh issue create --label bug,e2e`，记录失败用例、命令、failure traces / 错误码与设备环境；
- **新增功能 / 需求迭代**：使用 Feature 模板或 `gh issue create --label enhancement`，写明需求目标、变更范围与验收标准；
- **工程规范 / 架构重构**：写明重构动机、拆分边界与验收标准。

---

## 2. 三位版本号规则（`vX.Y.Z`）

每次面向用户的代码变更，按改动性质决定版本号递增，同一轮迭代包含多类改动时取最高级别：

| 变更类型 | 版本号递增规则 | 示例（基于 `v1.1.1`） | 是否触发 GitHub Release |
| --- | --- | --- | --- |
| 架构调整 / 性能优化（`perf` / 架构重构） | 主版本 +1，中位与末位归零 | `v1.1.1 → v2.0.0` | 是 |
| 新增功能 / 需求迭代（`feat`） | 中间位 +1，末位归零 | `v1.1.1 → v1.2.0` | 是 |
| 修复缺陷（`fix`） | 末位 +1 | `v1.1.1 → v1.1.2` | 是 |
| 纯文档 / 工程规则 / CI 维护（`docs` / `chore` / `ci`） | 不变更版本号 | 保持 `v1.1.1` | 否 |

升版时必须在 PR 内同步更新以下 4 处，缺一不可：
1. `Cargo.toml` 的 `version = "X.Y.Z"`（以及运行 `./scripts/check.sh` 自动同步的 `Cargo.lock`）；
2. `assets/Info.plist` 的 `CFBundleShortVersionString`（设为 `X.Y.Z`）与 `CFBundleVersion`（整数 +1）；
3. 根目录 `CHANGELOG.md` 顶部新增 `## vX.Y.Z` 章节，写清楚本次新增/修复/优化内容；
4. 若涉及用户可见交互或快捷键变更，同步更新 `README.md` 与 `docs/acceptance-checklist.md`。

---

## 3. 端到端研发闭环（Issue → Branch → Check/E2E → PR → CI → Merge → Release）

### Step 1：从最新 `origin/main` 拉取特性分支
- 同步最新主干后创建独立特性分支，前缀遵循：
  - `feat/`（新功能）
  - `fix/`（Bug / E2E 缺陷修复）
  - `refactor/`（架构重构）
  - `perf/`（性能优化）
  - `chore/` / `docs/`（工程配置、CI、文档）
- 禁止直接向 `main` 推送未走 PR 的提交。
- 提交信息遵循 Conventional Commits，例如：`feat(app): ...`、`fix(adb): ...`、`refactor(app): ...`、`chore(ci): ...`。

### Step 2：本地全量质量门禁与单元测试
- 每次提交前必须执行：
  ```bash
  ./scripts/check.sh
  ```
  确保 `bash -n`、探针产物校验、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace` 全部通过（退出码为 0）。
- 若修改了 `agent-native/` 或 `agent-android/`，必须显式重新运行 `./scripts/build-agent.sh` 验证三架构 `.so` 与 `aui_agent.dex` 均编译无误。
- 新增非平凡逻辑（协议解析、ADB 输出解析、属性解析、源码匹配、状态机边界）必须附带可脱离设备与窗口运行的单元测试。
- **逃逸缺陷 Shift Left 与临时撤销反证**：修复用户反馈或真机逃逸的 Bug 时，必须将最小可脱离真机运行的回归检查前移至 `./scripts/check.sh`（如 `AgentPureSelfTest` 的 Host-JVM 反射仿真 + Java→Rust 契约夹具或 Rust 单元测试），并通过「临时撤销核心修复 → 运行 `./scripts/check.sh` / 目标单测确认红灯捕获 → 恢复修复并全量复验」证明检查真实有效。
- **性能与内存回归门禁（按命中范围强制触发）**：当改动涉及桌面渲染热路径 / 滚动列表 / 高频事件循环（`crates/inspector-app/src/views/`、`state/events.rs`）、缓存/队列/大对象持有逻辑，或端侧探针 Hook / 采集与常驻线程（`agent-android/`、`agent-native/`）时，提交前必须完成以下验证（纯文档、配置或静态文案改动跳过）：
  1. **卡顿与流畅度**：对照 `docs/invariants.md` 第 6 节核查热路径无全量深拷贝、无折叠项重复解析与无关高频重绘，并为大负载边界（如大列表同步、预算淘汰、长响应截断/软换行）补充单元测试；实机在大量数据下连续快速滑动、展开/收起及搜索跳转无明显掉帧或卡死。
  2. **内存泄漏与资源回收**：核查新增缓存、队列与按项 Map 在收起/清空/淘汰/断连时全部对称释放；实机在连续刷新/抓包、反复开关窗口与清空前后分别采样宿主 RSS（`ps -o rss= -p <pid>`）与目标进程内存（`adb shell dumpsys meminfo <pkg>`），确认内存回落稳定、无单调上涨及线程/FD 泄漏。

### Step 3：实机自动化 E2E 验证（遵循 `docs/e2e-testing.md`，缺陷自动提 Issue）
- 涉及端侧探针、ADB 会话、热重载、源码跳转或桌面 UI 交互的改动，所有 E2E 测试的编写、执行、等待、断言、失败处理与红线均须严格遵循 [`docs/e2e-testing.md`](./e2e-testing.md)：
  ```bash
  # 按 docs/e2e-testing.md 执行 e2e 测试（先单跑当前文件，通过后再跑相关套件）
  npx e2e run <文件路径>

  # 端侧探针参数化实机冒烟（支持 --quick 与可选 --tap-id 切页验证）
  cargo run -p inspector-app --example e2e -- --pkg <package_name> --repo <android_repo_root>
  ```
  涉及桌面窗口交互时，结合 `docs/e2e-testing.md` 与 `docs/acceptance-checklist.md` 完成实机回归验证。
- **发现缺陷处理规程**：
  1. 先按 `docs/e2e-testing.md` 第 5 节读取 failure traces 与错误码并分类（测试脚本问题 / 业务代码 Bug / 环境、模型或造数问题），严禁触犯第 6 节红线（删用例、`skip`、放宽断言、改预期值、盲目加大超时/重试、引入固定 `sleep`）；
  2. 确认为业务代码 Bug 时，保留失败用例并立即通过 `gh issue create` 在 GitHub 建单（写明复现命令、failure traces / 错误码、预期行为与实际现象）；
  3. 获准修复后在分支中完成根因修复，补充对应单元测试并重新跑通 `./scripts/check.sh` 与完整 E2E 回归，确认稳定通过（重试才通过不算修复完成）；
  4. 在 PR 描述中通过 `Closes #<issue_number>` 关联全部已解决 Issue。

### Step 4：创建 PR、等待 CI 绿灯并合入 `main`
- 推送特性分支至远端并通过 `gh pr create` 创建 Pull Request，正文填写：
  - 变更摘要
  - `Closes #<issue_number>`（确保合并后自动关闭对应 Issue）
  - 验证记录（`./scripts/check.sh` 与 E2E 结果）
- 等待 GitHub Actions `CI`（`.github/workflows/ci.yml`）全绿：
  ```bash
  gh pr checks --watch
  ```
- **云端 CI 排队拥堵处理**：若 `macOS agent / fmt / clippy / test` 因 GitHub hosted `macos-latest` runner 容量紧张连续 2 次排队满 10 分钟仍未启动或被取消（`steps: []`），**严禁静默绕过 CI 直接合入**；必须如实报告排队超时状态，由用户明确选择「继续等待/重试云端 CI」或「基于本机全量 `./scripts/build-agent.sh` + `./scripts/check.sh` + E2E 绿灯合入并执行 `./scripts/publish-release.sh` 本地兜底发版」。
- CI 全部绿灯后执行 Squash 合并并删除远端特性分支，切回本地 `main` 同步最新代码：
  ```bash
  gh pr merge --squash --delete-branch
  git checkout main && git pull --ff-only origin main
  ```
- 若本次变更按第 2 节规则需要发布 GitHub Release，合入 `main` 后立即在最新 `main` 上打 `vX.Y.Z` 标签并推送，触发 `.github/workflows/release.yml` 自动打包 DMG、校验 `CHANGELOG.md` 并发布 Release，**且必须跟踪验收直至资产上线**：
  ```bash
  git tag -a vX.Y.Z -m "Release vX.Y.Z"
  git push origin vX.Y.Z
  gh run watch --exit-status
  gh release view vX.Y.Z
  ```
- **云端 macOS Runner 排队超时 / 抢占失败兜底**：若 GitHub hosted `macos-latest` runner 因容量紧张长时间排队或失败（如 `The job was not acquired by Runner`），可取消/重试云端任务，或直接在最新 `main` 的 Apple Silicon 本机执行一键兜底发版脚本（自动校验 `main` 与 `CHANGELOG.md`、打包签名 DMG 与 `SHA256SUMS`、上传 Release 并执行 `gh release view` 核验）：
  ```bash
  ./scripts/publish-release.sh
  ```
  **验收要求**：无论走云端还是本机兜底，必须确认 `gh release view vX.Y.Z` 输出中同时包含非空更新日志、`Android-UI-Inspector-X.Y.Z-macos-arm64.dmg` 与 `SHA256SUMS`，方可视为发版完成。

---

## 4. 收尾清理本地 `target/` 目录

每次开发、E2E 测试与 PR 合入全部完成后，关闭测试启动的 `inspector-app` 进程并清理本地 Rust 编译产物目录，避免长期占用磁盘空间：

```bash
rm -rf target
```
