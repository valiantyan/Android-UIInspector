- Task-ID: 0016-wp16-remove-gpui-component-and-rss-diet
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0016-wp16-remove-gpui-component-and-rss-diet` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-06 | 依赖剥离与架构规范检查通过：`Cargo.toml`/`Cargo.lock` 与全仓源码中 0 处引用 `gpui-component`/`gpui_component`，`Cargo.lock` 净减少 `>= 65` 个包且 0 新增外部 crate，`docs/architecture.md` 与 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 已同步记录原生 GPUI 原语替代方案，`CI=true ./scripts/check-project.sh`（`--locked`）全绿且所有生产文件 `< 1,000` 行 | e2e | - |
| AC-02 | REQ-02, REQ-03, REQ-06 | 原生 UI 原语离线单测全绿：覆盖单行 `TextInput` 中文拼音 IME 组合态（`marked_text_range` → 候选词上屏 `replace_text_in_range` → 取消组合 `unmark_text`）、中英文/Emoji UTF-8 边界光标与选区、复制/剪切/粘贴、有界 Undo/Redo 栈、`PressEnter`/`Blur`/`Change` 事件；分栏拖拽器最小/最大宽度夹紧与零宽/极窄保护；滚动条 thumb 位置与尺寸边界计算；双主题 `GlassPalette` WCAG AA 全绿 | e2e | - |
| AC-03 | REQ-04 | 真实 macOS GPUI Metal 窗口渲染隔离反证通过（`cargo run --locked -p inspector-app --example verify_render_isolation`）：在剥离 `gpui-component::Root` 与使用原生 `h_resizable`/`TextInput`/`Scrollbar` 后，四阶段高频交互期间非活跃 `.cached()` 防火墙面板重绘精确为 `0` / `0.00 ms` | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-04 | 在线 Android 设备（`com.example.inspectordemo` / `.release`）运行全部 10 套核心桌面 E2E 套件（`desktop-inspector`、`wp02-desktop-fixes`、`wp07-ui-chrome`、`wp08-ux-features`、`wp09-render-isolation`、`wp11-registry-and-self-healing`、`wp13-optimistic-overlay`、`network-curl-window`、`adb-command-center`、`coverage-gaps`）100% 回归通过（0 fail / 0 skip / 0 flaky） | e2e | - |
| AC-05 | REQ-05 | Release 构建（`./scripts/build-desktop-app.sh --release`）在在线 Android 设备 + `com.example.inspectordemo` 运行 `tests/release-baseline.e2e.ts` 通过，真实采集 Release 二进制体积、启动页与工作区 `footprint`/RSS，验证较 WP-00 基线二进制与宿主内存显著瘦身（稳态/非驱动瞬态压降 `>= 25%`）且不触碰宿主机真实 `config.json` | e2e | - |
