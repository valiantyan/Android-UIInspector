# Android UI Inspector 开发、测试与协作标准工作流

本文件规定 `Android-UIInspector` 的 Issue 先行机制、分支与 PR 闭环、自动化 E2E 回归、GitHub Actions CI 门禁与本地收尾清理规范。所有后续迭代（Bug 修复、自动化 E2E 缺陷、新需求、架构重构）均须按此流程执行。

---

## 1. Issue 先行原则（No Issue, No PR）

除仓库初始化外，以下所有工作在动手改代码前都必须先在 GitHub 创建对应 Issue（通过 Web 模板或 `gh issue create`）：
- **Bug 修复**：使用 Bug 模板或 `gh issue create --label bug`，写明复现步骤、预期行为、实际现象与日志证据；
- **自动化 E2E 发现的缺陷**：使用 E2E 模板或 `gh issue create --label bug,e2e`，记录失败用例、命令与设备环境；
- **新增功能 / 需求迭代**：使用 Feature 模板或 `gh issue create --label enhancement`，写明需求目标、变更范围与验收标准；
- **工程规范 / 架构重构**：写明重构动机、拆分边界与验收标准。

---

## 2. 端到端研发闭环（Issue → Branch → Check/E2E → PR → CI → Merge）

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

### Step 3：实机自动化 E2E 验证（缺陷自动提 Issue）
- 涉及端侧探针、ADB 会话、热重载、源码跳转或桌面 UI 交互的改动，连接实机 Debug App 执行 E2E 验证：
  ```bash
  # 链路级端到端验证
  cargo run -p inspector-app --example live_e2e -- <package_name> <android_repo_root>
  # 或完整回归套件
  cargo run -p inspector-app --example full_e2e
  ```
  涉及桌面窗口交互时，启动 `cargo run -p inspector-app` 对照 `docs/acceptance-checklist.md`（或配合 `cua-driver`）完成实机验证。
- **发现缺陷处理规程**：
  1. E2E 发现任何新缺陷时，立即通过 `gh issue create` 在 GitHub 建单（写明复现步骤、预期行为、实际现象与排查证据）；
  2. 在分支中完成根因修复，补充对应单元测试并重新跑通 `./scripts/check.sh` 与完整 E2E 回归，确认零缺陷；
  3. 在 PR 描述中通过 `Closes #<issue_number>` 关联全部已解决 Issue。

### Step 4：创建 PR、等待 CI 绿灯并合入 `main`
- 推送特性分支至远端并通过 `gh pr create` 创建 Pull Request，正文填写：
  - 变更摘要
  - `Closes #<issue_number>`（确保合并后自动关闭对应 Issue）
  - 验证记录（`./scripts/check.sh` 与 E2E 结果）
- 等待 GitHub Actions `CI`（`.github/workflows/ci.yml`）全绿：
  ```bash
  gh pr checks --watch
  ```
- CI 全部绿灯后执行 Squash 合并并删除远端特性分支，切回本地 `main` 同步最新代码：
  ```bash
  gh pr merge --squash --delete-branch
  git checkout main && git pull --ff-only origin main
  ```

---

## 3. 收尾清理本地 `target/` 目录

每次开发、E2E 测试与 PR 合入全部完成后，关闭测试启动的 `inspector-app` 进程并清理本地 Rust 编译产物目录，避免长期占用磁盘空间：

```bash
rm -rf target
```
