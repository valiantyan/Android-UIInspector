- Task-ID: 0019-network-sticky-pin-dock
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2027-01-01

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 网络窗口吸顶固定分栏（Sticky Split Dock）：单条固定请求独立停靠在筛选栏下方、请求流列表上方的固定槽内，滚动下方列表或新请求持续涌入时固定槽始终吸顶可见且不跳动；点击新请求的「固定」直接替换当前吸顶项；固定槽提供可上下拖拽的水平分隔条（默认占比 ~55%，可拖拽区间 `30%~85%` 并按视口高度安全钳位）与一键「放大 ⤢ / 还原 ⤡」切换按钮 | P0 |
| REQ-02 | 解耦固定与列表实时流 + 防淘汰保护：移除旧全表快照冻结机制（`frozen_records`），固定后下方列表保持实时更新与时间线上下文（该记录在下方保留并高亮 `● 已固定`），上方吸顶槽独立持有 `Arc<NetworkRecord>` 引用不受 500 条 / 32MB 环形缓冲淘汰影响，若固定项在 `live_records` 中收到新响应/Delta 更新则同步刷新；仅在手动「取消固定」、「清空」或切换 App 会话时释放 | P0 |
| REQ-03 | 大响应体阅读视野升级：点击「固定」时若该请求已有响应体且未展开，自动展开其响应结果区；固定槽内响应区取消 `380px` 硬上限，改为 `flex_1` 撑满固定槽全部剩余高度（支持独立 `UniformListScrollHandle` 与 cURL / Headers / JSON 树切换）；下方未固定普通卡片的响应区最大高度改为随窗口视口高度自适应（`380px ~ 560px`），解决多数据结果框过小问题 | P0 |
| REQ-04 | 保持筛选独立与既有 AccessKit / 导出契约兼容：上方吸顶槽不受下方搜索词或方法筛选隐藏，保留 `net-pin-banner`、`btn-net-unpin-banner` 等关键语义锚点与无冗余 Toast 约定，新增吸顶槽、拖拽分隔条与「放大/还原」按钮语义 ID；严守 `store.rs` 仅减不增基线及全仓生产文件 `< 1,000` 行上限 | P0 |
| REQ-05 | 离线单元测试、Shift-Left 反证、桌面真机 E2E 覆盖与全量门禁：补齐覆盖吸顶防淘汰、实时更新、自动展开响应、分栏拖拽高度钳位与普通卡片自适应高度的离线单测并做临时撤销反证；更新并扩展桌面 E2E 覆盖吸顶分栏、实时流入不顶走、一键放大/还原、点击切换固定与 `network-curl-window.e2e.ts` / `wp07-ui-chrome.e2e.ts` 回归；通过 `./scripts/e2e.sh` 与 `./scripts/check.sh` 全绿 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03, REQ-05 | `inspector-app` 离线单元测试全绿（`cargo test --locked -p inspector-app --lib`）：覆盖吸顶固定保留独立记录防缓冲淘汰、Pending 请求实时更新同步、下方列表保持实时流不冻结、固定自动展开响应、分栏拖拽比例钳位与一键放大还原、以及普通卡片随视口自适应响应高度计算 | e2e | - |
| AC-02 | REQ-01, REQ-02, REQ-03, REQ-04 | 桌面真机 E2E（`tests/network-sticky-pin-dock.e2e.ts`）全绿通过：验证点击「固定」后吸顶槽出现并自动展开响应区、响应区高度随一键「放大 ⤢ / 还原 ⤡」显著突破 380px 并可还原、触发新网络请求实时流入下方列表且固定槽位置静止不跳动、搜索筛选不隐藏吸顶固定项、点击另一条「固定」平滑替换、点击「取消固定」干净关闭槽位并弹出自动消退提示 | e2e | - |
| AC-03 | REQ-04, REQ-05 | 既有桌面真机 E2E（`tests/network-curl-window.e2e.ts`）全绿回归：验证固定与导出、URL 检索高亮跳转、cURL 展开复制、JSON 树折叠/叶子复制与格式化复制全部通过 | e2e | - |
| AC-04 | REQ-04, REQ-05 | 全量质量门禁 `CI=true ./scripts/check-project.sh` 退出码为 0（含 `store.rs` 行数不增反降基线校验、全仓生产代码 `< 1,000` 行、`AgentPureSelfTest`、`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | - |
