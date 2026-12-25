# Android UI Inspector Agent 指南

基于 Rust 2024 + GPUI 0.3 与零配置 Android JVMTI 探针的桌面端 Android 页面调试器。

## 常用命令
- 构建端侧探针：`./scripts/build-agent.sh`
- 全量质量门禁：`./scripts/check.sh`
- 启动桌面应用：`cargo run -p inspector-app`

## 全局红线（始终生效）
1. **门禁必过**：提交前通过 `./scripts/check.sh`；改动端侧探针须同步验证 `./scripts/build-agent.sh`。
2. **主线程零阻塞 I/O**：所有 ADB、Socket RPC、文件遍历与长耗时任务必须在后台执行（详见 `docs/invariants.md`）。
3. **零侵入与目标进程安全**：严禁修改目标 App 源码/APK，探针部署与复用须严格遵守 `docs/invariants.md`。
4. **Issue 先行、PR 闭环与按规升版发版**：所有缺陷、E2E 问题、新需求与重构一律先建 GitHub Issue，走特性分支 → 门禁/E2E → PR（`Closes #<id>`）→ CI 全绿合入，严禁直推 `main`；面向用户的变更须按 `docs/workflow.md` 三位版本号规则同步升版，合入 `main` 后推 `v*` tag 并用 `gh run watch` / `gh release view` 验收 Release（云端 macOS runner 排队失败时可用 `./scripts/publish-release.sh` 本地兜底；E2E 执行规范详见 `docs/e2e-testing.md`）。
5. **收尾清理**：任务与合入全部完成后执行 `rm -rf target`。

## 按需加载专题规范

按任务命中分支读取下表对应文档，未命中的保持未读：

| 触发场景 | 必读文档 |
| --- | --- |
| 修改底层探针/ADB/协议/网络 Hook/Compose 反射/GPUI 渲染隔离或重构升版 | 扫描 `docs/adr/` 文件名并只读命中 ADR（若新方案与既有 ADR 冲突须显式标注；决策变更时新建 ADR 并在 `Considered Options` 记旧方案，同时删除旧 ADR） |
| 设计功能、命名公开类型/字段或划分模块边界 | 根目录 `GLOSSARY.md`（统一领域词汇） |
| 评估新需求或排查非目标边界 | `.out-of-scope/` |
| 新增/拆分 crate 或模块、调整 `inspector-app` 状态与视图边界或端侧探针分层 | `docs/architecture.md` |
| 修改 JVMTI 挂载、属性热改/还原、纯 ADB 降级、源码跳转配置、主线程并发或渲染流畅度/内存安全（热路径、滚动列表、缓存、端侧常驻线程） | `docs/invariants.md` |
| 建 Issue、拉分支、升版发版、写提交信息、提 PR、等 CI 合入、性能与内存回归门禁或清理收尾 | `docs/workflow.md` |
| 编写、运行或排查自动化 E2E 测试 | `docs/e2e-testing.md` |
| 修改桌面 UI 交互/端侧采集能力，或执行实机回归（含流畅度与内存泄漏验收） | `docs/acceptance-checklist.md` |
