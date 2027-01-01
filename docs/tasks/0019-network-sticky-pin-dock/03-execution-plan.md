- Task-ID: 0019-network-sticky-pin-dock

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-02, REQ-03 | 重构 `NetworkWindowStore` 固定模型：用单条防淘汰引用 `pinned_record: Option<Arc<NetworkRecord>>` 替代旧全表冻结 `frozen_records`；同步期间若 `live_records` 中存在同 `request_id` 的更新记录则原地刷新 `pinned_record`，否则保留原引用防 500 条/32MB 淘汰；固定时若已有响应且未展开自动加入 `expanded_resp_ids`；删除旧 `resolve_source_records` 冻结逻辑并同步更新 `store.rs` 单元测试（确保 `store.rs` 行数净减少） | `crates/inspector-app/src/views/network_window/store.rs` |
| TASK-02 | REQ-01, REQ-03 | 升级响应高度计算与渲染支持：在 `json_tree.rs` 将普通卡片响应上限改为随窗口视口高度自适应（`compute_adaptive_response_max_height` / `compute_response_viewport_height_with_max`），在 `response_view.rs` 暴露支持 `fill_height: bool`（`flex_1` 撑满容器）的响应渲染选项与独立滚轮句柄 | `crates/inspector-app/src/views/network_window/json_tree.rs`, `crates/inspector-app/src/views/network_window/response_view.rs`, `crates/inspector-app/src/views/network_window/request_card.rs` |
| TASK-03 | REQ-01, REQ-03, REQ-04 | 新增 `pin_dock.rs` 实现吸顶固定槽与可拖拽垂直分隔条：含 `StickyDockHeightState` 纯计算与单测（默认 55%、拖拽区间 30%~85%、一键放大 84%/还原）、吸顶头部（`net-pin-banner`、`● 已固定`、方法/状态/URL、切换紧凑 cURL、「放大 ⤢ / 还原 ⤡」、复制 cURL、`btn-net-unpin-banner`）、`flex_1` 撑满槽高的响应查看区与垂直鼠标拖拽分隔手柄，并接入 `network_window/mod.rs`（含独立 `pinned_resp_scroll` / `pinned_curl_scroll` 句柄） | `crates/inspector-app/src/views/network_window/pin_dock.rs`, `crates/inspector-app/src/views/network_window/mod.rs` |
| TASK-04 | REQ-04, REQ-05 | 执行 Shift-Left 单元测试反证；新增 `tests/network-sticky-pin-dock.e2e.ts` 覆盖吸顶槽、实时流不冻结、一键放大突破 380px、搜索不隐藏固定项、点击替换与取消固定；核查并适配 `tests/network-curl-window.e2e.ts` 兼容新契约；冻结 `04-acceptance.md`、编写 `e2e-plan.json`，运行 `./scripts/e2e.sh` 与 `./scripts/check.sh` 全绿并编译启动实机复验 | `tests/network-sticky-pin-dock.e2e.ts`, `tests/network-curl-window.e2e.ts`, `docs/tasks/0019-network-sticky-pin-dock/{04-acceptance.md,e2e-plan.json}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否
- 是否需要新增或替换 `docs/adr/`：否
- 是否触及 `docs/invariants.md`：否（零阻塞 I/O，取消固定/清空/换会话时全部滚动句柄与缓存对称回收）

## 风险与回滚方案

- 风险 1：`store.rs` 为 shrink-only 行数基线文件，必须确保本次重构后总行数严格小于等于原基线（1,352 行）；`response_view.rs`（993 行）接近 1,000 行阈值，吸顶槽渲染独立拆至 `pin_dock.rs` 避免超线。
- 风险 2：固定槽与下方列表可能同时渲染同一 `request_id` 的卡片，必须为吸顶槽内交互控件使用独立 ID 前缀（如 `pin-dock-*`）与独立 `UniformListScrollHandle`，避免 GPUI 元素 ID 冲突与滚动句柄争抢。
- 回滚方案：所有改动均在独立特性分支 `feat/network-sticky-pin-dock` 上，可随时回退或丢弃分支。
