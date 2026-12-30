# Android UI Inspector Agent 指南

基于 Rust 2024 + GPUI 0.3 与零配置 Android JVMTI 探针的桌面端 Android 页面调试器，接入 `AgentScaffold` 四阶段防偏移任务流与确定性 E2E 证据门禁。

## 常用命令
- 新建任务目录：`./scripts/new-task.sh <id> <slug>`（示例：`./scripts/new-task.sh 0001 fix-hit-test`）
- 构建端侧探针：`./scripts/build-agent.sh`
- 生成 E2E 验收报告：`./scripts/e2e.sh docs/tasks/<id>-<slug>`
- 全量质量门禁：`./scripts/check.sh`（自动联动 `scripts/check-project.sh`）
- 启动桌面应用：`cargo run -p inspector-app`

## 全局红线（始终生效）
1. **门禁必过**：提交或发起 PR 前必须通过 `./scripts/check.sh`（退出码 0）；改动端侧探针须同步验证 `./scripts/build-agent.sh`。
2. **四阶段任务文档与冻结卡点**：所有 `feat`、架构变更与非平凡 `fix` 必须创建 `docs/tasks/<id>-<slug>/`，按顺序完成 `01-clarification.md`（`Status: Confirmed`）→ `02-requirements.md`（`Status: Approved`）→ `03-execution-plan.md` → 编码 → `04-acceptance.md`（`Status: Frozen`）→ `e2e-plan.json` + `./scripts/e2e.sh` 产出 `05-e2e-report.md`。`01` 确认与 `02` 冻结均须经人工在对话中明确批准后再写入 `@valiantyan`；**严禁未确认需求先编码，严禁手改 `05-e2e-report.md`，严禁未经人工批准擅自将 `e2e` 降级为 `manual`**。极小改动或仅改动未入白名单的纯文档时按 `docs/workflow.md` 使用 `skip-task-docs` 标签。
3. **主线程零阻塞 I/O**：所有 ADB、Socket RPC、文件遍历与长耗时任务必须在后台执行（详见 `docs/invariants.md`）。
4. **零侵入与目标进程安全**：严禁修改目标 App 源码/APK，探针部署与复用须严格遵守 `docs/invariants.md`。
5. **Issue 先行、PR 闭环、Conventional Commits 与按规发版**：PR 标题必须遵循 Conventional Commits（CI 强阻断）；默认按 `docs/workflow.md` 走 Issue 先行、特性分支 → 门禁/E2E → PR（`Closes #<id>`）→ CI 全绿合入；面向用户的变更按 ADR-0007 三位版本号规则同步升版与发版（本仓库跳过 Release Please）；且原样引入的 `AgentScaffold` 核心脚本严禁本地魔改，发现缺陷须按 `docs/workflow.md` 回流上游 `valiantyan/AgentScaffold`。
6. **收尾清理**：任务与合入全部完成后执行 `rm -rf target`。

## 按需加载专题规范

按任务命中分支读取下表对应文档，未命中的保持未读：

| 触发场景 | 必读文档 |
| --- | --- |
| 修改底层探针/ADB/协议/网络 Hook/Compose 反射/GPUI 渲染隔离或重构升版 | 扫描 `docs/adr/` 文件名并只读命中 ADR（若新方案与既有 ADR 冲突须显式标注；决策变更时新建 ADR 并在 `Considered Options` 记旧方案，同时删除旧 ADR） |
| 设计功能、命名公开类型/字段或划分模块边界 | 根目录 `GLOSSARY.md`（统一领域词汇） |
| 评估新需求或排查非目标边界 | `.out-of-scope/` |
| 编写或评审业务代码（工程判断类规范与规则升级阶梯） | `CODING_STANDARDS.md` |
| 新增/拆分 crate 或模块、调整 `inspector-app` 状态与视图边界或端侧探针分层 | `docs/architecture.md` |
| 修改 JVMTI 挂载、属性热改/还原、纯 ADB 降级、源码跳转配置、主线程并发或渲染流畅度/内存安全（热路径、滚动列表、缓存、端侧常驻线程） | `docs/invariants.md` |
| 建任务/Issue、四阶段审批与豁免、PR 标题门禁、升版发版、性能/内存回归、上游 `AgentScaffold` 问题回流或收尾清理 | `docs/workflow.md` |
| 编写 `e2e-plan.json`、运行 `./scripts/e2e.sh`、证据防伪契约或排查自动化 E2E 测试 | `docs/e2e-testing.md` |
| 修改桌面 UI 交互/端侧采集能力，或执行实机回归（含流畅度与内存泄漏验收） | `docs/acceptance-checklist.md` |
