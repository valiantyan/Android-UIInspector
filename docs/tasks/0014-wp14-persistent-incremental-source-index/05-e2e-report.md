# 05 E2E 验收报告（0014-wp14-persistent-incremental-source-index）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 6 | Passed: 6 | Failed: 0 | Missing: 0
- Runner: `command+desktop+probe`
- Command: `./scripts/e2e-project.sh docs/tasks/0014-wp14-persistent-incremental-source-index`
- Executed-At: `2026-12-31T08:46:26Z`
- Acceptance-SHA256: `afecd76c973f813fc974c348c9386ffb9322c731003c83c6c5af6e8da821b8fc`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-05 | Release 模式 `AUI_BENCH_200K=1` 运行 `crates/inspector-source/tests/large_repo_bench.rs` 真实生成 200,000 文件合成 Android 多模块仓库并全绿：热启 `mmap` 加载 `< 2.0 ms`、XML ID 查询 `< 0.05 ms`、单文件增量更新 `< 3.0 ms`、索引常驻内存 `< 25 MB`，完成后临时仓库彻底清理 | e2e | PASS | `evidence/AC-01.log` | Release 200,000 文件真实合成 Android 多模块仓库基准全绿：热启 mmap < 2.0 ms、XML ID 查询 < 0.05 ms、单文件增量 < 3.0 ms、索引常驻内存 < 25 MiB，临时目录清理干净 |
| AC-02 | REQ-01, REQ-03, REQ-05 | 离线单测与快速 200K 二进制缓存验证全绿：同行 XML 注释后 `android:id="@+id/foo"` 准确索引、`app:layout_constraint*="@+id/bar"` 等非 `android:id` 属性排除、`file_declares_package` 仅读前 4 KiB、`FileMeta` 编译期断言 `<= 24B` 与 8B `Posting`、损坏/截断/版本错配缓存安全丢弃并无感重建（零 panic/UB），普通 Debug 单测 `< 3s` 通过 | e2e | PASS | `evidence/AC-02.log` | 离线正确性与快速 200K 二进制缓存验证全绿：同行注释后 ID、约束属性排除、4 KiB 包头读取、损坏/截断/版本错配安全恢复与 Debug 200K mmap 缓存全绿 |
| AC-03 | REQ-02, REQ-04, REQ-05 | 并发去重、LRU 淘汰与实时增量单测全绿：`in_flight` 10 线程并发仅建库 1 次、`LruCache(4)` 第 5 个根目录触发淘汰并停表、Git 指纹与目录 `mtime` 双校验增量合并生效、macOS 原生 FSEvents 单文件创建/修改/删除实时增量生效（索引应用 `< 3.0 ms`）且 Drop 后干净停止 | e2e | PASS | `evidence/AC-03.log` | 并发去重与增量监听全绿：10 线程 in_flight 仅建库 1 次、LruCache(4) 淘汰停表、Git/目录 mtime 双校验与 macOS FSEvents 增改删实时增量及干净停止全绿 |
| AC-04 | REQ-04, REQ-06 | Android 物理真机 `PFGM00`（`com.example.inspectordemo`）运行探针 E2E（`--pkg com.example.inspectordemo --repo sample-app`）全绿，验证真实页面节点在 `SourceIndex` 下准确解析并零回归 | e2e | PASS | `evidence/AC-04.log` | Android 物理真机 PFGM00（com.example.inspectordemo）探针 E2E 全绿，实机页面节点经 SourceIndex 在 sample-app 中准确解析 |
| AC-05 | REQ-04, REQ-06 | Android 物理真机 `PFGM00`（`com.example.inspectordemo`）运行核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts` 与 `tests/wp02-desktop-fixes.e2e.ts`）全绿，验证 `state/source.rs` 接入持久化缓存与并发去重后全部桌面主链路零回归 | e2e | PASS | `evidence/AC-05.log` | Android 物理真机 PFGM00（com.example.inspectordemo）核心桌面 E2E 回归（15/15：desktop-inspector + wp02-desktop-fixes）全绿零回归 |
| AC-06 | REQ-01, REQ-04, REQ-06 | `docs/architecture.md` 与 `docs/invariants.md` 同步更新且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：版本号保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓 Rust 生产文件 `< 1,000` 行 | e2e | PASS | `evidence/AC-06.log` | docs/architecture.md 与 docs/invariants.md 同步更新、Cargo.lock 零新增外部 crate、版本号 3.4.1、全仓 Rust 生产文件 < 1,000 行且 CI=true ./scripts/check-project.sh (--locked) 全绿 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 1161 | `9e348c2ad2828bffe4d0ad049e8e9e361a88ccb7c1a53ea575d7c6f3574f67f0` |
| AC-02 | `evidence/AC-02.log` | 3134 | `012ed9ed75fd640b3824c3d656aa75670209695325045f11172e9975204c33f8` |
| AC-03 | `evidence/AC-03.log` | 1936 | `934ab9cc5ca2b23aae170eb9c6394e76a0e49de3f45460acdad594a32a95ef25` |
| AC-04 | `evidence/AC-04.log` | 2204 | `25c63e49e8e27539dffc89fc30b3b72e28e63a9ab7ef420ed03a3c68811cb77c` |
| AC-05 | `evidence/AC-05.log` | 4532 | `bc6330d71cc698a03cc83609c3dda8d649ce41f0f4289a474de3943611a531e6` |
| AC-06 | `evidence/AC-06.log` | 24253 | `8c2ae79365d1a9838816c92db910d41377b3f0b9c9364b72a387d029fc26082f` |
