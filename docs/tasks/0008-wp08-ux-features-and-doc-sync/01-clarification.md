- Task-ID: 0008-wp08-ux-features-and-doc-sync
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-30

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- 在全维度产品体验、功能能力与文档一致性审计中，继 WP-07 统一双主题视觉对比度与三窗口 Chrome 之后，仍存在四类高频调试摩擦与能力盲区：
  1. **快捷键与多窗口导航割裂**：网络窗与 ADB 窗缺乏 `track_focus` 与 `⌘F`/`⌘G`/`Esc`/`⌘W` 键盘支持，ADB 表单不支持回车直接执行；主窗控件树搜索按 `Enter`/`↓` 误选根容器而非首个命中节点；快捷筛选空态白屏、`Esc` 不退出取色模式也不清空快捷筛选且 `←` 污染折叠态；macOS 点击主窗红叉调用 `cx.hide()` 会连带隐藏正在抓包或执行命令的独立网络/ADB 子窗口。
  2. **画布、属性热改与 Diff 导出细节缺口**：画布放大超视口仍用 `items_center/justify_center` 裁切左上角且未展示实时缩放百分比；Hit Stack 硬截 `.take(10)` 且悬停不联动画布高亮；标尺写死 `dp` 且不支持父子包含内边距；属性输入框忽略 `InputEvent::Blur` 自动提交且不支持 `16dp`/`48px`/`14sp`/`#FFF` 自然输入；`format_diff_as_compose` 遗漏 `Modifier.graphicsLayer` 5 项 Transform；`xml_attr_for` 将 `scaleType` 输出为非法 snake_case 且缺 Transform/layout mode/XML 特殊字符转义；只读诊断值无法点击复制、控件树不支持横滚、日志「复制全部」忽略当前筛选。
  3. **端侧采集预算、诊断可读性与源码命中率盲区**：`WindowCollector` 1,500 节点预算从底到顶耗尽会静默丢弃顶层 `Dialog`/`PopupWindow` 且无 `truncated` 标识；`ViewInspector.extractConstraintSummary` 未解析 `@id/` 可读名；`fallback.rs` 漏提 `uiautomator` 现成的 `interaction_state`/`content_desc`/`package`；`ComposeNode` 源码直跳未做祖先回溯且 `testTag` 仅搜单文件；`ide.rs` 漏探测 `/Applications/IntelliJ IDEA*.app` 与 Windsurf/Trae/Antigravity；`GetNetworkHistory` 一旦已有 1 个 `OkHttpClient` 即跳过补扫导致懒建客户端永久漏抓且无手动重扫入口与 `hooked_okhttp_count` 展示。
  4. **网络/ADB 窗高频排障细节、连机流程与 7 处文档漂移**：网络窗缺「仅失败」与 `PATCH` 筛选、缺 JSON 叶子值/错误堆栈/响应头一键复制、展开态 cURL 误点正文即收起、`Pending` 态仍可点开空抽屉；ADB 窗缺控制台关键词过滤与单行复制、目录不支持空格多词检索、`screencap` 无默认 `~/Downloads` 目录及「在 Finder 中显示」、无在线设备未拦截 `Device` 命令；启动页/体检页缺无线连接与重启 ADB 服务入口；工作区进程下拉不刷新列表、拔线无主动断连感知、只读降级原因缺常驻入口；仓库存在 7 处文档/文案与实时实现漂移。

## 目标定义

- 完整交付 WP-08（高频调试交互完善、核心功能盲区补齐与文档零漂移）：
  1. 补齐三窗口键盘快捷键、表单回车提交、统一 `is_tree_filtering()` 与取色器 `Esc` 优先退出，并修复 macOS 主窗红叉在存在独立子窗时的多窗保护行为。
  2. 完善画布防裁切缩放与百分比显示、无截断悬停联动 Hit Stack、父子内边距与 `dp|px` 标尺、属性 Blur 提交与自然单位/短 Hex 解析、全量 Compose `graphicsLayer` 与 XML Diff 导出、只读诊断一键复制、控件树横滚及筛选日志复制。
  3. 补齐端侧浮窗保底节点预算与 `Snapshot.truncated`、约束 `@id/` 解析、纯 ADB 降级零开销字段、`ComposeNode` 祖先回溯 + 惰性 `.kt` `testTag` 索引、新 IDE 自动发现、`GetNetworkHistory` 防抖重扫与网络窗「重扫客户端」/`hooked_okhttp_count` 展示。
  4. 补齐网络/ADB 窗排障细节、启动页/体检页无线连接与重启 ADB 服务、工作区下拉刷新/拔线断连/常驻只读说明，并一次性清零全部 7 处文档与文案漂移，完成端侧重编、单测、Shift-Left 反证与全量实机桌面 E2E 闭环。

## 已确认决策

- 经维护者 `@valiantyan` 按总计划 WP-08 范围预先批准执行，直接进入需求冻结、计划实施与实机 E2E 验收闭环。
- 严格遵守全局红线：不修改 12 个 `AgentScaffold` 锁定脚本；不手改 `05-e2e-report.md`；不将 `verify: e2e` 降级为 `manual`；不升级应用版本号（保持 `3.4.1`）；零新增 crate 依赖；零外部私有包名。
- 严守 `scripts/check-project.sh` 生产代码 LOC 基线，对逼近基线的模块（如 `state/session.rs`、`views/hierarchy_tree.rs`）主动拆分或精简辅助逻辑。
- 修改 `agent-android/src/` 后必须运行 `./scripts/build-agent.sh` 重建并校验三架构 `.so` 与 `aui_agent.dex`。
- 兼容全部既有 27 条桌面 E2E 用例（尤其 macOS 主窗关闭回收与网络/ADB 窗既有选择器）。

## 范围边界与 Non-Goals

- 不进行 WP-09 的 `InspectorApp` 全量 `.cached()` 渲染防火墙重构或 `JsonTape` 重写。
- 不升级 `Cargo.toml`、`assets/Info.plist` 或 `CHANGELOG.md` 的发版版本号（留待统一发版阶段按 ADR-0007 执行）。
- 复用本地 `target/debug` 缓存，不在任务中途执行 `rm -rf target`。

## 待决问题

- 无
