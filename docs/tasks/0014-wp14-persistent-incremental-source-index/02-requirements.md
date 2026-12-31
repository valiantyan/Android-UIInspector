- Task-ID: 0014-wp14-persistent-incremental-source-index
- Status: Approved
- Approved-By: @valiantyan
- Approved-At: 2026-12-31

# 02 需求文档

> 人工确认冻结后将 `Status` 改为 `Approved`，填写 `Approved-By` 与 `Approved-At`。**冻结前禁止进入业务编码。**
> `验证方式` 仅允许 `e2e` 或 `manual`；默认全部使用 `e2e`，`manual` 必须经人工显式批准并在 `人工豁免理由` 列填写具体原因（禁止 `-`/`N/A`/`TBD`）。

## 需求清单

| REQ-ID | 需求描述 | 优先级 |
| --- | --- | --- |
| REQ-01 | 在 `inspector-source` 落地紧凑二进制持久化缓存 `idx-<hash>-v1.bin`（默认 `~/Library/Caches/Android-UIInspector/`，支持 `AUI_SOURCE_CACHE_DIR` 覆盖）：连续单块 `path_slab` 存放相对路径（零逐路径 `PathBuf`/`String` 堆分配）、`FileMeta` 编译期断言 `size_of::<FileMeta>() <= 24`（含路径偏移/长度、预计算排序优先级标志与目录/模块/扩展名元数据）、8 字节 XML ID 倒排记录 `(file_id: u32, line_no: u32)`（排序偏移表 O(log N) 查询 `< 0.05 ms`）及轻量 Kotlin/Java 符号表（类/接口/object、Compose `@Composable` / `testTag`）一并落盘；采用原子临时文件 + rename 落盘；启动 `mmap` 只读零 serde 加载（校验魔数、版本、CRC32/FNV 校验和、Footer 与全量边界，损坏/漂移安全丢弃并无感重建，绝不 panic/UB），热启加载 `< 2.0 ms` | P0 |
| REQ-02 | 实现后台双层新鲜度校验与 macOS 原生 FSEvents 实时增量更新：命中磁盘缓存后立即可查，后台优先对比 `.git/HEAD` + `.git/index` 指纹做快路径校验，非 Git 仓或指纹变化时并行 `stat` 目录 `mtime` 仅重扫变更目录并增量合并；macOS 启用原生 FSEvents（跨平台安全降级）实时监听单文件增/改/删，将增量应用控制在 `< 3.0 ms` 内并防抖异步回写磁盘缓存，切目录或 Drop 时干净停止释放（零线程/FD 泄漏） | P0 |
| REQ-03 | 重构扫描器为复用字节缓冲 + `memchr` NEON SIMD 引擎替代逐文件 `fs::read_to_string`；修复两处正确性缺陷：① 同行 XML 注释后紧跟 `android:id="@+id/foo"`（含多段注释）必须准确索引；② `app:layout_constraintTop_toBottomOf="@+id/bar"` 等非 `android:id` 属性中的 `@+id/` 必须排除；`file_declares_package` 仅读取文件前 4 KiB；`find_class_decl_line` 预拼模式置于行循环外消除每行 `format!` 堆分配 | P0 |
| REQ-04 | 在 `inspector-source` 内置按源码根目录缓存的 `LruCache(4)` + `in_flight` 并发去重（同一根目录并发 `prewarm` 与点击跳转共享同一构建任务不重复全扫），接入 `crates/inspector-app/src/state/source.rs` 并确保既有源码跳转、Compose 定位、最近目录、重建索引与目录失效检查零回归且全程后台执行不阻塞 GPUI 主线程 | P0 |
| REQ-05 | 新增 `crates/inspector-source/tests/large_repo_bench.rs` 与全量离线单元测试：Release + `AUI_BENCH_200K=1` 真实生成 200,000 文件合成 Android 多模块仓库，硬断言热启 `mmap` `< 2.0 ms`、XML ID 查 `< 0.05 ms`、单文件增量 `< 3.0 ms`、索引常驻内存 `< 25 MB` 且 Drop Guard 自动清理临时仓库；普通 Debug `cargo test` 快速完成（`< 3s`）并校验真实小仓与 200K 规模二进制缓存落盘/`mmap`/查询/`< 25 MB` 内存；离线单测覆盖同行注释、约束过滤、4 KiB 读取、损坏缓存自动恢复、`in_flight` 10 线程去重、`LruCache(4)` 淘汰、双校验与 macOS FSEvents 实时增改删 | P0 |
| REQ-06 | 在 Android 物理真机 `PFGM00`（`com.example.inspectordemo`）通过探针源码索引校验与核心桌面 E2E 回归；同步更新 `docs/architecture.md` 与 `docs/invariants.md`；执行 Shift-Left 变异反证；通过 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh`（`--locked`），保持版本 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓 Rust 生产文件 `< 1,000` 行 | P0 |

## 验收标准

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-05 | Release 模式 `AUI_BENCH_200K=1` 运行 `crates/inspector-source/tests/large_repo_bench.rs` 真实生成 200,000 文件合成 Android 多模块仓库并全绿：热启 `mmap` 加载 `< 2.0 ms`、XML ID 查询 `< 0.05 ms`、单文件增量更新 `< 3.0 ms`、索引常驻内存 `< 25 MB`，完成后临时仓库彻底清理 | e2e | - |
| AC-02 | REQ-01, REQ-03, REQ-05 | 离线单测与快速 200K 二进制缓存验证全绿：同行 XML 注释后 `android:id="@+id/foo"` 准确索引、`app:layout_constraint*="@+id/bar"` 等非 `android:id` 属性排除、`file_declares_package` 仅读前 4 KiB、`FileMeta` 编译期断言 `<= 24B` 与 8B `Posting`、损坏/截断/版本错配缓存安全丢弃并无感重建（零 panic/UB），普通 Debug 单测 `< 3s` 通过 | e2e | - |
| AC-03 | REQ-02, REQ-04, REQ-05 | 并发去重、LRU 淘汰与实时增量单测全绿：`in_flight` 10 线程并发仅建库 1 次、`LruCache(4)` 第 5 个根目录触发淘汰并停表、Git 指纹与目录 `mtime` 双校验增量合并生效、macOS 原生 FSEvents 单文件创建/修改/删除实时增量生效（索引应用 `< 3.0 ms`）且 Drop 后干净停止 | e2e | - |
| AC-04 | REQ-04, REQ-06 | Android 物理真机 `PFGM00`（`com.example.inspectordemo`）运行探针 E2E（`--pkg com.example.inspectordemo --repo sample-app`）全绿，验证真实页面节点在 `SourceIndex` 下准确解析并零回归 | e2e | - |
| AC-05 | REQ-04, REQ-06 | Android 物理真机 `PFGM00`（`com.example.inspectordemo`）运行核心桌面 E2E 回归（`tests/desktop-inspector.e2e.ts` 与 `tests/wp02-desktop-fixes.e2e.ts`）全绿，验证 `state/source.rs` 接入持久化缓存与并发去重后全部桌面主链路零回归 | e2e | - |
| AC-06 | REQ-01, REQ-04, REQ-06 | `docs/architecture.md` 与 `docs/invariants.md` 同步更新且 `CI=true ./scripts/check-project.sh`（`--locked`）全绿：版本号保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓 Rust 生产文件 `< 1,000` 行 | e2e | - |
