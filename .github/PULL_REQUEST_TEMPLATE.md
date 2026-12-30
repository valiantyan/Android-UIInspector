## 变更摘要
<!-- 用 1–3 句话说明改动了什么、解决了什么问题 -->

## 关联 Issue
- Closes #（必须关联前置 GitHub Issue；若属实验分支初始化请说明原因）

## 任务目录 / 豁免说明
- 任务目录：`docs/tasks/<id>-<slug>/`
- 若本次免建任务目录，请勾选并说明原因：
  - [ ] 纯文档 / 治理文件改动（命中 `verify-tasks.py` 原生路径豁免白名单）
  - [ ] 极小改动或未入白名单纯项目文档改动，已添加 `skip-task-docs` 标签，原因：

## 架构与不变量自查
- [ ] 遵守 `docs/architecture.md` 单向 crate/模块依赖、视图与状态边界及文件体量上限
- [ ] 遵守 `docs/invariants.md`（主线程零阻塞 ADB/I/O、探针零侵入原子部署、内存热改可还原、只读降级安全、渲染与内存安全）

## 验收与 E2E 证据核对
- [ ] `01-clarification.md` 已人工确认（`Status: Confirmed`）
- [ ] `02-requirements.md` 已人工冻结（`Status: Approved`），且 `REQ-xx` 全覆盖
- [ ] `03-execution-plan.md` 已覆盖全部 `REQ-xx`，`04-acceptance.md` 已冻结且与 `02` 一致
- [ ] 已在本地运行 `./scripts/e2e.sh` 生成 `05-e2e-report.md` 与 `evidence/`（未手改报告），并按需对照 `docs/acceptance-checklist.md` 完成实机回归
- [ ] 已运行 `./scripts/check.sh`（脚手架门禁 + 探针自测 + rustfmt / clippy / workspace unit tests 全绿）

## Merge 风险评估
- **变更性质**：双向门（易回滚） / 单向门（难逆转，需重点审查）
- **爆炸半径**：影响范围说明
- **回滚方式**：`git revert` 或具体回滚步骤

## AgentScaffold 检验记录
- [ ] 本次任务流程顺畅，未发现 `AgentScaffold` 缺陷或高摩擦点
- [ ] 发现 `AgentScaffold` 问题/优化点，已向 `valiantyan/AgentScaffold` 提交 Issue：`valiantyan/AgentScaffold#`（简述问题与复现依据）
