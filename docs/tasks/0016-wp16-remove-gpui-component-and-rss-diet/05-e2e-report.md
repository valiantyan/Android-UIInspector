# 05 E2E 验收报告（0016-wp16-remove-gpui-component-and-rss-diet）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 5 | Passed: 5 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0016-wp16-remove-gpui-component-and-rss-diet`
- Executed-At: `2026-12-31T10:25:17Z`
- Acceptance-SHA256: `77b00114f5da75da0e9d16d3aa288d513b3a7c02d7f4b6eaf3713d951df0a95f`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-06 | 依赖剥离与架构规范检查通过：`Cargo.toml`/`Cargo.lock` 与全仓源码中 0 处引用 `gpui-component`/`gpui_component`，`Cargo.lock` 净减少 `>= 65` 个包且 0 新增外部 crate，`docs/architecture.md` 与 `docs/adr/0005-gpui-render-isolation-and-nested-scroll-handoff.md` 已同步记录原生 GPUI 原语替代方案，`CI=true ./scripts/check-project.sh`（`--locked`）全绿且所有生产文件 `< 1,000` 行 | e2e | PASS | `evidence/AC-01.log` | 彻底剥离 gpui-component 1.1.0（源码/Cargo.toml/Cargo.lock 0 引用，Cargo.lock 662->593 净减 69 包且 0 新增），architecture.md 与 ADR-0005 已同步，CI=true ./scripts/check-project.sh (--locked) 全绿且全仓 Rust 文件 < 1,000 行 |
| AC-02 | REQ-02, REQ-03, REQ-06 | 原生 UI 原语离线单测全绿：覆盖单行 `TextInput` 中文拼音 IME 组合态（`marked_text_range` → 候选词上屏 `replace_text_in_range` → 取消组合 `unmark_text`）、中英文/Emoji UTF-8 边界光标与选区、复制/剪切/粘贴、有界 Undo/Redo 栈、`PressEnter`/`Blur`/`Change` 事件；分栏拖拽器最小/最大宽度夹紧与零宽/极窄保护；滚动条 thumb 位置与尺寸边界计算；双主题 `GlassPalette` WCAG AA 全绿 | e2e | PASS | `evidence/AC-02.log` | 原生 GPUI 原语离线单测全绿：中文拼音 IME 组合态/上屏/取消与单步撤销、UTF-8/UTF-16 混排安全选区、剪贴板与有界 Undo/Redo、Enter/Blur/Change 事件、分栏最小/最大宽度夹紧与零宽保护、滚动条几何及双主题 WCAG AA 全部通过 |
| AC-03 | REQ-04 | 真实 macOS GPUI Metal 窗口渲染隔离反证通过（`cargo run --locked -p inspector-app --example verify_render_isolation`）：在剥离 `gpui-component::Root` 与使用原生 `h_resizable`/`TextInput`/`Scrollbar` 后，四阶段高频交互期间非活跃 `.cached()` 防火墙面板重绘精确为 `0` / `0.00 ms` | e2e | PASS | `evidence/AC-03.log` | 剥离 gpui-component::Root 改用原生原语后，真实 macOS GPUI Metal 窗口 500 节点工作区四阶段验证通过，非活跃 .cached() 防火墙面板重绘仍精确为 0 / 0.00 ms |
| AC-04 | REQ-02, REQ-03, REQ-04 | 在线 Android 设备（`com.example.inspectordemo` / `.release`）运行全部 10 套核心桌面 E2E 套件（`desktop-inspector`、`wp02-desktop-fixes`、`wp07-ui-chrome`、`wp08-ux-features`、`wp09-render-isolation`、`wp11-registry-and-self-healing`、`wp13-optimistic-overlay`、`network-curl-window`、`adb-command-center`、`coverage-gaps`）100% 回归通过（0 fail / 0 skip / 0 flaky） | e2e | PASS | `evidence/AC-04.log` | 在线 Android 设备（com.example.inspectordemo / .release）10 套核心桌面 E2E 全部 36/36 通过（0 fail / 0 skip / 0 flaky） |
| AC-05 | REQ-05 | Release 构建（`./scripts/build-desktop-app.sh --release`）在在线 Android 设备 + `com.example.inspectordemo` 运行 `tests/release-baseline.e2e.ts` 通过，真实采集 Release 二进制体积、启动页与工作区 `footprint`/RSS，验证较 WP-00 基线二进制与宿主内存显著瘦身（稳态/非驱动瞬态压降 `>= 25%`）且不触碰宿主机真实 `config.json` | e2e | PASS | `evidence/AC-05.log` | Release 基线实测通过：二进制 17.73MB（较 WP-00 31.98MB 降 44.6%），冷启/切屏/20x p95 全面加速，剔除 runtime-shaders 49MB 瞬态池后活跃工作区 footprint 降 35% 且稳态空闲 footprint 41MB/55MB（较 WP-00 降 57%/60%），零触碰宿主机 config.json |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 26604 | `e4093d67b459b9da42a98f24bd2d5bcb00077af79aee620614b75e95ef2b78f6` |
| AC-02 | `evidence/AC-02.log` | 2990 | `61ff729d1193e1893d34d53b940021da1a4fc0eb50d2f7db68b4697f852f50bd` |
| AC-03 | `evidence/AC-03.log` | 4007 | `190ef9d6850dd3fd4cea01f8f028bb50857bcb9a8ad98344618474d3dd0bddc5` |
| AC-04 | `evidence/AC-04.log` | 11851 | `75cb4bf2285fd087e03c17d86e572c8128c07ccecd98589fd65c70831838ad2c` |
| AC-05 | `evidence/AC-05.log` | 1935 | `97280eb6c21855dac402d3ddfd75d5b3091feab83d3850a1d86320305afa4812` |
