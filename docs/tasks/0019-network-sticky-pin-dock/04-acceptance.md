- Task-ID: 0019-network-sticky-pin-dock
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0019-network-sticky-pin-dock` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-03, REQ-05 | `inspector-app` 离线单元测试全绿（`cargo test --locked -p inspector-app --lib`）：覆盖吸顶固定保留独立记录防缓冲淘汰、Pending 请求实时更新同步、下方列表保持实时流不冻结、固定自动展开响应、分栏拖拽比例钳位与一键放大还原、以及普通卡片随视口自适应响应高度计算 | e2e | - |
| AC-02 | REQ-01, REQ-02, REQ-03, REQ-04 | 桌面真机 E2E（`tests/network-sticky-pin-dock.e2e.ts`）全绿通过：验证点击「固定」后吸顶槽出现并自动展开响应区、响应区高度随一键「放大 ⤢ / 还原 ⤡」显著突破 380px 并可还原、触发新网络请求实时流入下方列表且固定槽位置静止不跳动、搜索筛选不隐藏吸顶固定项、点击另一条「固定」平滑替换、点击「取消固定」干净关闭槽位并弹出自动消退提示 | e2e | - |
| AC-03 | REQ-04, REQ-05 | 既有桌面真机 E2E（`tests/network-curl-window.e2e.ts`）全绿回归：验证固定与导出、URL 检索高亮跳转、cURL 展开复制、JSON 树折叠/叶子复制与格式化复制全部通过 | e2e | - |
| AC-04 | REQ-04, REQ-05 | 全量质量门禁 `CI=true ./scripts/check-project.sh` 退出码为 0（含 `store.rs` 行数不增反降基线校验、全仓生产代码 `< 1,000` 行、`AgentPureSelfTest`、`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`） | e2e | - |
