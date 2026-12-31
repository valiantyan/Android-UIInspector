- Task-ID: 0007-wp07-liquid-glass-a11y-and-chrome
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0007-wp07-liquid-glass-a11y-and-chrome` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `views/theme.rs` WCAG 2.1 自动化单测验证 `GlassPalette::dark()` 与 `GlassPalette::light()` 全部核心前景/背景（含主表面、卡片、底栏、输入框、Primary/Tint 正常及 Hover 态、Canvas 叠加徽标，以及最差深/浅壁纸 alpha 合成）对比度均 `>= 4.5:1`，且源码零散落硬编码 `"Menlo"` | e2e | - |
| AC-02 | REQ-03 | `glass_chrome.rs`、`response_view.rs`、`property_panel.rs` 与 `AgentPureSelfTest` 单元测试通过：验证 3s 自动消退 `ToastState` 代际隔离逻辑、JSON 树格式化无冒号前空格、`LayoutGravity` `-1`/`0xffffffff` 映射为 `NONE (-1)` 且 `./scripts/build-agent.sh` 三架构 `.so` 与 `.dex` 构建干净 | e2e | - |
| AC-03 | REQ-02 | 新增 `tests/wp07-ui-chrome.e2e.ts` 在在线模拟器实测通过：验证主窗最小尺寸 `960×640` 下工作区顶栏严格单行（零折行、高度锁定 44px）、目标胶囊 `Role::Button` 可点击、`btn-reset-all` 净态隐藏脏态出现、`IDE ▾` 位于二级条右侧、`spacing_grid` 窄栏零横向溢出；ADB 窗最小尺寸 `720×480` 下弹性分栏零坍塌、标题栏无 96px 双缩进且底栏 Toast 可见，并落盘实机截图至任务 `evidence/` | e2e | - |
| AC-04 | REQ-04 | `tests/wp07-ui-chrome.e2e.ts` 验证网络窗与 ADB 窗均提供主题切换按钮并跨三窗口实时同步深浅主题、网络窗固定态无重复底栏提示、无彩色 Emoji/误导 `⌘`、启动页切换 Release 显示「只读」徽标与准确计数文案 | e2e | - |
| AC-05 | REQ-05 | 既有全部桌面 E2E 回归套件（`desktop-inspector.e2e.ts`、`network-curl-window.e2e.ts`、`adb-command-center.e2e.ts`、`coverage-gaps.e2e.ts`、`wp02-desktop-fixes.e2e.ts`）在在线模拟器全绿通过 | e2e | - |
| AC-06 | REQ-05 | 全量质量门禁 `./scripts/check-project.sh`（含 LOC 基线、ELF 16KB/零 PLT、TS 反作弊与 `tsc --noEmit`、`AgentPureSelfTest`、`fmt`、`clippy -D warnings`、`cargo test --workspace`）零警告零错误全绿通过 | e2e | - |
