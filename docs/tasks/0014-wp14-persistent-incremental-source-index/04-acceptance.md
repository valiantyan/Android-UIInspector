- Task-ID: 0014-wp14-persistent-incremental-source-index
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0014-wp14-persistent-incremental-source-index` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-05 | Release 模式 `AUI_BENCH_200K=1` 运行 `crates/inspector-source/tests/large_repo_bench.rs` 真实生成 200,000 文件合成 Android 多模块仓库并全绿：热启 `mmap` 加载 `< 2.0 ms`、XML ID 查询 `< 0.05 ms`、单文件增量更新 `< 3.0 ms`、索引常驻内存 `< 25 MB`，完成后临时仓库彻底清理 | e2e | - |
| AC-02 | REQ-01, REQ-03, REQ-05 | 离线单测与快速 200K 二进制缓存验证全绿：同行 XML 注释后 `android:id="@+id/foo"` 准确索引、`app:layout_constraint*="@+id/bar"` 等非 `android:id` 属性排除、`file_declares_package` 仅读前 4 KiB、`FileMeta` 编译期断言 `<= 24B` 与 8B `Posting`、损坏/截断/版本错配缓存安全丢弃并无感重建（零 panic/UB），普通 Debug 单测 `< 3s` 通过 | e2e | - |
| AC-03 | REQ-02, REQ-04, REQ-05 | 并发去重、LRU 淘汰与实时增量单测全绿：`in_flight` 10 线程并发仅建库 1 次、`LruCache(4)` 第 5 个根目录触发淘汰并停表、Git 指纹与目录 `mtime` 双校验增量合并生效、macOS 原生 FSEvents 单文件创建/修改/删除实时增量生效（索引应用 `< 3.0 ms`）且 Drop 后干净停止 | e2e | - |
| AC-04 | REQ-04, REQ-06 | Android 物理真机 `PFGM00`（`com.example.inspectordemo`）运行探针 E2E（`--pkg com.example.inspectordemo --repo sample-app`）全绿，验证真实页面节点在 `SourceIndex` 下准确解析并零回归 | e2e | - |
| AC-05 | REQ-04, REQ-06 | Android 物理真机 `PFGM00`（`com.example.inspectordemo`）运行核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts` 与 `tests/wp02-desktop-fixes.e2e.ts`）全绿，验证 `state/source.rs` 接入持久化缓存与并发去重后全部桌面主链路零回归 | e2e | - |
| AC-06 | REQ-01, REQ-04, REQ-06 | `docs/architecture.md` 与 `docs/invariants.md` 同步更新且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：版本号保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓 Rust 生产文件 `< 1,000` 行 | e2e | - |
