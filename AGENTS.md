# Android UI Inspector Agent 指南（渐进式加载入口）

Android UI Inspector 是基于 Rust 2024 + GPUI 0.3 构建的桌面端 Android 页面调试器，配合零配置 JVMTI 探针（C + Java DEX）实现对目标 Debug App 的零代码侵入调试。

## 常用命令
- 编译端侧探针（`.so + .dex`）：`./scripts/build-agent.sh`
- 全量质量门禁（提交前必跑）：`./scripts/check.sh`（`bash -n` + 探针产物检查 + `rustfmt --check` + `clippy -D warnings` + `cargo test --workspace`）
- 启动桌面应用：`cargo run -p inspector-app`

## 全局红线（始终生效）
1. **质量门禁**：提交前必须通过 `./scripts/check.sh`（退出码为 0）；改动端侧探针（`agent-native/`、`agent-android/`）必须同步执行 `./scripts/build-agent.sh` 验证编译无报错。
2. **主线程零阻塞 I/O**：严禁在 GPUI UI 主线程执行同步 `adb` 子进程调用、Socket RPC、文件遍历或长耗时操作，必须放入后台执行器并通过异步任务/通道回传刷新。
3. **零侵入与目标进程安全**：严禁修改目标 App 源码或 APK；严禁就地覆盖正在映射的 `.so`（必须内容寻址命名 + `code_cache` 原子 `cp && chmod && mv`）；重复连接同一 PID 时优先复用 `localabstract:aui_<pid>` 已有探针，防止重复 `attach-agent` 引发闪退。
4. **Issue → Branch → E2E → PR → CI → Merge 闭环**：
   - 所有 Bug 修复、自动化 E2E 发现的缺陷、新需求或架构重构，**一律先在 GitHub 创建 Issue**（`gh issue create`），再从最新 `origin/main` 拉取独立特性分支开发，禁止直接向 `main` 推送未走 PR 的提交；
   - 涉及交互、探针或跨端链路改动时，在分支完成本地实机 E2E 验证，发现新缺陷立即自动 `gh issue create` 建单、在分支修复并复测；
   - PR 描述中通过 `Closes #<id>` 关联全部对应 Issue，等待 GitHub Actions `CI` 全绿后执行 `gh pr merge --squash --delete-branch` 合入 `main`。
5. **收尾清理 `target/`**：每次开发、验证与 PR 合入完成后，必须执行 `rm -rf target` 清理本地编译产物，避免长期占用磁盘空间。

## 按需加载专题规范（Progressive Disclosure）

**不要在每次任务一开始全量读取以下文档**；仅当任务涉及对应领域时按需加载：

| 触发场景 | 必读文档 |
| --- | --- |
| 新增 crate/模块、拆分文件、调整 `inspector-app` 状态与视图边界或探针分层 | `docs/architecture.md` |
| 修改 JVMTI 挂载、属性热改/还原、纯 ADB 降级、源码跳转配置或主线程并发模型 | `docs/invariants.md` |
| 建 Issue、拉分支、写提交信息、跑自动化 E2E、提 PR、等 CI 合入或清理收尾 | `docs/workflow.md` |
| 修改桌面 UI 交互/端侧采集能力，或执行实机回归验收 | `docs/acceptance-checklist.md` |
