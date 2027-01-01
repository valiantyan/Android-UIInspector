# 05 E2E 验收报告（0019-network-sticky-pin-dock）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 4 | Passed: 4 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0019-network-sticky-pin-dock`
- Executed-At: `2026-12-31T18:47:38Z`
- Acceptance-SHA256: `9b69e0b2e548b5d41eb5699ef10637f5fe92a5ffa87933207d342eaca4a0a409`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03, REQ-05 | `inspector-app` 离线单元测试全绿（`cargo test --locked -p inspector-app --lib`）：覆盖吸顶固定保留独立记录防缓冲淘汰、Pending 请求实时更新同步、下方列表保持实时流不冻结、固定自动展开响应、分栏拖拽比例钳位与一键放大还原、以及普通卡片随视口自适应响应高度计算 | e2e | PASS | `evidence/AC-01.log` | inspector-app 离线单元测试 102/102 全绿（覆盖吸顶固定防缓冲淘汰与 Pending 原地更新、下方实时流不冻结、分栏拖拽钳位与一键放大还原、以及普通卡片视口自适应响应高度） |
| AC-02 | REQ-01, REQ-02, REQ-03, REQ-04 | 桌面真机 E2E（`tests/network-sticky-pin-dock.e2e.ts`）全绿通过：验证点击「固定」后吸顶槽出现并自动展开响应区、响应区高度随一键「放大 ⤢ / 还原 ⤡」显著突破 380px 并可还原、触发新网络请求实时流入下方列表且固定槽位置静止不跳动、搜索筛选不隐藏吸顶固定项、点击另一条「固定」平滑替换、点击「取消固定」干净关闭槽位并弹出自动消退提示 | e2e | PASS | `evidence/AC-02.log` | 桌面真机 E2E 通过：吸顶槽自动展开响应、一键放大突破 380px 并可还原、下方新流量实时流入且吸顶不跳动、搜索不隐藏固定项、切换固定与取消固定全部实测通过 |
| AC-03 | REQ-04, REQ-05 | 既有桌面真机 E2E（`tests/network-curl-window.e2e.ts`）全绿回归：验证固定与导出、URL 检索高亮跳转、cURL 展开复制、JSON 树折叠/叶子复制与格式化复制全部通过 | e2e | PASS | `evidence/AC-03.log` | 既有网络请求窗口桌面 E2E 3/3 全绿回归：URL 检索高亮跳转、cURL 展开复制、JSON 树折叠与格式化复制、JSON/TXT/Excel 导出全部通过 |
| AC-04 | REQ-04, REQ-05 | 全量质量门禁 `CI=true ./scripts/check-project.sh` 退出码为 0（含 `store.rs` 行数不增反降基线校验、全仓生产代码 `< 1,000` 行、`AgentPureSelfTest`、`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | PASS | `evidence/AC-04.log` | CI=true ./scripts/check-project.sh 全绿（store.rs 仅减不增基线、全仓生产文件 < 1,000 行、AgentPureSelfTest、cargo fmt、cargo clippy -D warnings、cargo test --workspace） |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 12220 | `775fa6bb34fa5ecff8c39e257659ba5d3a0f890fbfba50847746575a97caad7e` |
| AC-02 | `evidence/AC-02.log` | 1667 | `e0f585c5e911fda4dc77058f67b30939eabfd3162e309bdfbb05490ded7f0624` |
| AC-03 | `evidence/AC-03.log` | 1584 | `fa7ddaa74faba0d81f06801cdb5d0f67db69d130df5d043bbf41f1fa4a5f86ba` |
| AC-04 | `evidence/AC-04.log` | 26299 | `4100d0e800be6481f8875266c3d1343d537c2372e415758ad61c48f544d929aa` |
