- Task-ID: 0008-wp08-ux-features-and-doc-sync

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-03 | 升级跨端协议与端侧探针：`inspector-protocol/src/lib.rs` 为 `Snapshot` 增 `#[serde(default)] truncated: bool`、为 `NetworkHistory` 增 `#[serde(default)] hooked_okhttp_count: u32` 并新增 `AgentRequest::RescanNetworkClients`；`WindowCollector.java` 为非底层可见浮窗预留保底预算并流式输出 `truncated`；`ViewInspector.java` 用 `RES_ENTRY_CACHE` 解析约束 `@id/`；`ComposeInspector.java` 缓存节点源码线索供按需拉取；`NetworkCaptureManager.java` 与 `AgentEntry.java` 实现 `GetNetworkHistory` 防抖重扫、`RescanNetworkClients` 及 `hooked_okhttp_count` 序列化；在 `AgentPureSelfTest.java` 补齐单测并运行 `./scripts/build-agent.sh` 重建产物 | `crates/inspector-protocol/src/lib.rs`, `agent-android/src/dev/aui/agent/{WindowCollector,ViewInspector,ComposeInspector,NetworkCaptureManager,AgentEntry}.java`, `agent-android/test/AgentPureSelfTest.java`, `assets/agent/*` |
| TASK-02 | REQ-03, REQ-04 | 升级 `inspector-adb` 与 `inspector-source`：`fallback.rs` 零开销补提 `interaction_state`/`content_desc`/`package` 并补单测；`discovery.rs` 新增 `connect_wireless_device` 与 `restart_adb_server`；`session.rs` 适配 `hooked_okhttp_count` 与 `rescan_network_clients`；`inspector-source/src/{index,resolve,ide,config}.rs` 实现惰性并行 `.kt` `testTag` 索引、`ComposeNode` 祖先回溯、IntelliJ IDEA/Windsurf/Trae/Antigravity 自动发现及 `window_width`/`window_height` 保留字段说明，补齐全部单测 | `crates/inspector-adb/src/{fallback,discovery,session,lib}.rs`, `crates/inspector-source/src/{index,resolve,ide,config,lib}.rs` |
| TASK-03 | REQ-01, REQ-02 | 落地主窗快捷键、多窗保护、画布与属性/Diff/树/日志完善：`main.rs` 修复 macOS 主窗红叉多窗保护（多窗仅最小化保活主窗，单窗正常关闭）；`state/mod.rs` 抽出 `is_tree_filtering()`、修 `Enter`/`↓` 优先 `matching_node_ids.first()`、`Esc` 优先退出吸色器与清空快捷筛选；`state/properties.rs` 补 `InputEvent::Blur` 自动提交、`16dp`/`48px`/`14sp`/`#FFF`/`#80F0` 解析、`format_diff_as_compose` `Modifier.graphicsLayer` 5 项、`xml_attr_for` camelCase `scaleType` + Transform/mode/XML 转义；`views/screen_canvas.rs` 修复放大左上角裁切 + 实时缩放百分比、Hit Stack 去 `.take(10)` + 悬停联动、父子标尺内边距 + `use_dp_unit`；`views/property_panel.rs` 只读值点击复制与文案修复；`views/hierarchy_tree.rs` 支持水平滚动、截断告警与统一过滤空态；`views/diff_drawer.rs` 跟随 `dp\|px`；`views/log_panel.rs` 复制遵循当前筛选 | `crates/inspector-app/src/main.rs`, `crates/inspector-app/src/state/{mod,properties,source}.rs`, `crates/inspector-app/src/views/{screen_canvas,property_panel,hierarchy_tree,diff_drawer,log_panel}.rs` |
| TASK-04 | REQ-01, REQ-04 | 落地网络窗、ADB 窗与连机/工作区排障完善：新建 `state/connection_ops.rs` 承载无线连接、重启 ADB、工作区进程下拉后台刷新与拔线断连检测（严守 `state/session.rs` LOC 基线）；`state/events.rs` 接入工作区热插拔断连感知；`views/launcher.rs` 与 `views/setup_guide.rs` 补无线连接与重启 ADB 按钮；`views/toolbar.rs` 展开进程下拉自动刷新并为只读降级态提供常驻原因弹窗；`views/network_window/{mod,store,json_tree,request_card,response_view}.rs` 补快捷键（`⌘F`/`⌘G`/`Esc`/`⌘W`）、重扫客户端与 `hooked_okhttp_count`、「仅失败」+ `PATCH` 筛选、JSON 叶子值/错误堆栈/响应头一键复制、展开 cURL 仅点顶条收起与 `Pending` 禁点；`views/adb_window/{mod,catalog_pane,runner_pane}.rs` 与 `state/adb_commands.rs` 补快捷键与表单 `PressEnter` 提交、空格多词目录检索、控制台关键词过滤与单行复制、`screencap` 默认 `~/Downloads` + 「在 Finder 中显示」、无在线设备拦截 `Device` 命令 | `crates/inspector-app/src/state/{connection_ops,events,network,adb_commands}.rs`, `crates/inspector-app/src/views/{launcher,setup_guide,toolbar}.rs`, `crates/inspector-app/src/views/network_window/*.rs`, `crates/inspector-app/src/views/adb_window/*.rs` |
| TASK-05 | REQ-04 | 一次性清零全部 7 处文档漂移，同步更新 `README.md`、`docs/architecture.md`、`docs/invariants.md`、`GLOSSARY.md` 与 `docs/acceptance-checklist.md`，确保与实时源码 100% 对齐（保持版本号 `3.4.1` 不变） | `README.md`, `docs/architecture.md`, `docs/invariants.md`, `GLOSSARY.md`, `docs/acceptance-checklist.md` |
| TASK-06 | REQ-05 | 执行 Shift-Left 关键变异反证并恢复；编写 `tests/wp08-ux-features.e2e.ts` 并在在线模拟器实测通过 + 复跑既有 27 条桌面 E2E 全绿；冻结 `04-acceptance.md` 与 `e2e-plan.json`，执行 `./scripts/e2e.sh docs/tasks/0008-wp08-ux-features-and-doc-sync` 产出 `05-e2e-report.md`，并通过 `./scripts/check.sh` 全绿门禁 | `tests/wp08-ux-features.e2e.ts`, `docs/tasks/0008-wp08-ux-features-and-doc-sync/{04-acceptance.md,e2e-plan.json,05-e2e-report.md,evidence/}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：是（同步 `Session Epoch` 说明 `session_gen` 与 `network_session_epoch` 的分离语义，核实 `UrlConnectionHook` 的 `Application Request Headers` 阶段对齐）
- 是否需要新增或替换 `docs/adr/`：否（全部改动严格遵循 ADR-0001～ADR-0007 既有架构约束）
- 是否触及 `docs/invariants.md`：是（清理 §1 过时的 `adb forward` 提法、同步 §2 握手约束，并遵守主线程零阻塞与渲染流畅度/有界缓存不变量）

## 风险与回滚方案

- **主要风险**：
  1. `state/session.rs`（余 10 行）与 `views/hierarchy_tree.rs`（余 11 行）接近 `check-project.sh` LOC 基线：新建 `state/connection_ops.rs` 分流连机与刷新逻辑，精简 `hierarchy_tree.rs` 保证稳居基线以下。
  2. macOS 主窗红叉多窗保护需确保单窗关闭时仍可被 `@e2e-dev/desktop` 正常关闭/回收，多窗存在时使用 `window.minimize_window()` 保持主窗事件泵存活且不隐藏独立子窗。
  3. 展开态 cURL 改为仅点顶条收起时保留 `net-curl-trigger-{req_id}` 的 `Role::Button` 与 `aria_label`，确保既有 `network-curl-window.e2e.ts` 零回归。
- **回滚方案**：全部改动位于独立特性分支 `feat/wp08-ux-features-and-doc-sync`，任一门禁不通过均可按文件精准回退至基线 `837d9a8`。
