## 变更摘要
<!-- 用 1–3 句话说明改动了什么、解决了什么问题 -->

## 关联 Issue
<!-- 必须关联前置 GitHub Issue，例如 Closes #12 -->

## 架构与不变量自查
- [ ] 遵守 `docs/architecture.md` 单向 crate/模块依赖、视图与状态边界及文件体量上限
- [ ] 遵守 `docs/invariants.md`（主线程零阻塞 ADB/I/O、探针零侵入原子部署、内存热改可还原、只读降级安全）

## 验证记录
- [ ] 已运行 `./scripts/check.sh`（shell 语法 / rustfmt / clippy -D warnings / workspace unit tests 全绿）
- [ ] 如涉及端侧探针或 UI/交互改动，已按 `docs/e2e-testing.md` 执行自动化 E2E 或对照 `docs/acceptance-checklist.md` 完成实机回归验证
