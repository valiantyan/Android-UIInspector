- Task-ID: 0008-wp08-ux-features-and-doc-sync
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-30

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 快捷键、主树导航与多窗口关闭保护：为网络窗与 ADB 窗补齐 `track_focus` 及 `⌘F`/`⌘G`/`Esc`/`⌘W` 快捷键，ADB 参数表单支持 `PressEnter` 直接提交；主树搜索 `Enter`/`↓` 优先选中 `matching_node_ids.first()`；抽出统一 `is_tree_filtering()` 协调空态提示、`Esc` 清空与 `←`/`→` 折叠守卫；`Esc` 优先退出吸色器；macOS 主窗红叉在存在其他可见独立子窗（网络窗/ADB 窗）时仅最小化保活主窗而不隐藏/误杀独立子窗，单窗时保持正常关闭退出 | P0 |
| REQ-02 | 画布交互、属性编辑与 Diff 导出补齐：画布放大超出容器视口时切换 `items_start`/`justify_start` 消灭左上角裁切并展示实时缩放百分比；Hit Stack 去除 `.take(10)` 截断并支持悬停联动画布高亮；标尺支持父子包含关系内边距测量并统一跟随 `use_dp_unit` 显示 `dp`/`px`；属性输入框支持 `InputEvent::Blur` 失焦自动提交与 `16dp`/`48px`/`14sp`/`#FFF`/`#80F0` 解析换算；`format_diff_as_compose` 补齐 `Modifier.graphicsLayer { ... }` 5 项 Transform；`xml_attr_for` 修复 `scaleType` camelCase 并补齐 Transform/layout mode/XML 特殊字符转义；只读诊断值支持点击一键复制、控件树支持水平滚动、日志抽屉「复制全部」遵循当前筛选条件 | P0 |
| REQ-03 | 端侧采集预算/诊断与源码命中率补齐：`WindowCollector` 为非底层可见浮窗预留保底节点预算并在 `Snapshot` 新增向后兼容 `#[serde(default)] truncated: bool`（桌面树头部显式提示）；`ViewInspector.extractConstraintSummary` 复用 `RES_ENTRY_CACHE` 解析 `@id/` 可读名；`fallback.rs` 零额外开销补提 `interaction_state`/`content_desc`/`package`；`inspector-source` 为 `ComposeNode` 启用祖先回溯并新增惰性同模块 `.kt` `testTag` 索引；`ide.rs` 补全 `/Applications/IntelliJ IDEA*.app` 及 Windsurf/Trae/Antigravity 自动发现；`GetNetworkHistory` 升级为防抖重扫并在网络窗新增「重扫客户端」按钮与 `hooked_okhttp_count` 展示（协议字段 `#[serde(default)]` 向后兼容） | P0 |
| REQ-04 | 网络/ADB 窗排障细节、连机体验完善与 7 处文档零漂移：网络窗补「仅失败」与 `PATCH` 筛选、JSON 叶子值/错误堆栈/响应头一键复制、展开 cURL 仅点顶条收起、`Pending` 请求禁点展开；ADB 控制台补关键词过滤与单行点击复制、目录搜索改空格多词 AND 检索、`screencap` 默认 `~/Downloads` 并提供「在 Finder 中显示」、无在线设备拦截 `Device` 命令；启动页/体检页补无线连接（`adb connect host:port`）入口与「重启 ADB 服务」按钮；工作区展开进程切换下拉自动后台刷新列表、拔线/设备掉线主动标断连、只读降级态提供常驻原因入口说明；一次性清零全部 7 处文档与文案漂移 | P1 |
| REQ-05 | 完整自动化测试、Shift-Left 反证与实机桌面 E2E 零回归门禁：补齐全部新增功能的 Rust 与 Java Host-JVM 单元测试，执行关键变异反证并恢复，重建并校验端侧三架构 `.so` 与 `.dex`，新增 `tests/wp08-ux-features.e2e.ts` 实测核心交互且复跑既有 27 条桌面 E2E 全绿，通过 `./scripts/e2e.sh` 与 `./scripts/check.sh` 完整门禁 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02 | Rust 单元测试全部通过：覆盖属性 `16dp`/`48px`/`14sp`/`#FFF`/`#80F0` 解析换算、`format_diff_as_compose` 含 `Modifier.graphicsLayer` 5 项 Transform、`xml_attr_for` camelCase `scaleType` 与 XML 特殊字符转义、画布父子包含内边距标尺与 `use_dp_unit`、`is_tree_filtering()` 统一状态及日志筛选复制 | e2e | - |
| AC-02 | REQ-03 | Java `AgentPureSelfTest` 与 Rust 单元测试全部通过：覆盖 `WindowCollector` 浮窗保底预算与 `truncated` 标志、`ViewInspector` `@id/` 约束解析、`NetworkCaptureManager` 防抖重扫与 `hooked_okhttp_count` 协议契约、`fallback.rs` 补提 `interaction_state`/`content_desc`/`package`、`inspector-source` Compose 祖先回溯/同模块 `.kt` `testTag` 索引与新 IDE（IntelliJ IDEA/Windsurf/Trae/Antigravity）探测，且 `./scripts/build-agent.sh` 三架构 `.so` 与 `.dex` 构建通过 | e2e | - |
| AC-03 | REQ-04 | Rust 单元测试与文档零漂移校验通过：覆盖网络窗「仅失败」/`PATCH` 筛选、ADB 目录空格多词 AND 检索与控制台关键词过滤、无线连接参数校验，且全部 7 处审计文档/文案漂移已同步消除 | e2e | - |
| AC-04 | REQ-01, REQ-02, REQ-04 | 新增 `tests/wp08-ux-features.e2e.ts` 在在线模拟器实测通过：覆盖独立窗口快捷键（`⌘F`/`Esc`/`⌘W`）、Compose Diff 导出内容校验、网络窗「仅失败」筛选（基于 `sample-app` 本地 `/diagnostics/error` 500 流量）与展开 cURL 顶条收起、以及多窗存在时关闭主窗不强杀独立子窗 | e2e | - |
| AC-05 | REQ-05 | 既有全部 27 条桌面 E2E 回归用例（`desktop-inspector.e2e.ts`、`network-curl-window.e2e.ts`、`adb-command-center.e2e.ts`、`coverage-gaps.e2e.ts`、`wp02-desktop-fixes.e2e.ts`、`wp07-ui-chrome.e2e.ts`）在在线模拟器全绿零回归 | e2e | - |
| AC-06 | REQ-05 | 全量质量门禁 `./scripts/check-project.sh`（版本一致、LOC 基线、ELF 16KB/零 PLT、TS E2E 反作弊与 `tsc --noEmit`、`AgentPureSelfTest`、`fmt`、`clippy -D warnings`、`cargo test --workspace`）零警告零错误全绿通过 | e2e | - |
