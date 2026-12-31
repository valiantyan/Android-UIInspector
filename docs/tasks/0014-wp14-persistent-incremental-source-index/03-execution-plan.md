- Task-ID: 0014-wp14-persistent-incremental-source-index

# 03 执行计划

> `02-requirements.md` 中的每条 `REQ-xx` 必须至少被下方一个 `TASK-xx` 覆盖。

## 执行步骤

| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |
| --- | --- | --- | --- |
| TASK-01 | REQ-03 | 在 `crates/inspector-source/Cargo.toml` 复用 `Cargo.lock` 已有 `memchr`、`crc32fast` 与 Unix `libc`（零新增外部包）；新建 `scanner.rs` 实现复用字节缓冲 + `memchr` NEON SIMD 扫描器：修复同行 XML 注释后 `android:id="@+id/foo"` 漏扫与 `app:layout_constraint*="@+id/bar"` 误索引，提取 Kotlin/Java 类/接口/object 与 Compose `@Composable` / `testTag` 符号，改写 `file_declares_package` 仅读前 4 KiB，并将 `find_class_decl_line` 模式预拼至循环外 | `crates/inspector-source/Cargo.toml`, `crates/inspector-source/src/scanner.rs`, `crates/inspector-source/src/resolve.rs` |
| TASK-02 | REQ-01 | 新建 `cache.rs` 实现紧凑二进制持久化格式 `idx-<hash>-v1.bin`（支持 `AUI_SOURCE_CACHE_DIR` 覆盖，默认 `~/Library/Caches/Android-UIInspector/`）：单块连续 `path_slab` + `DirMeta` + `FileMeta`（编译期断言 `size_of::<FileMeta>() <= 24`）+ 8 字节 `Posting(file_id: u32, line_no: u32)` + 排序偏移字典（文件名、包目录、XML ID、Compose `testTag` 与 Kotlin/Java 符号表）+ 原子临时文件 rename 落盘 + Unix 只读 `mmap` 加载（魔数/版本/Header+Body 校验和/Footer/全量边界校验，损坏自动安全丢弃） | `crates/inspector-source/src/cache.rs` |
| TASK-03 | REQ-02 | 新建 `watcher.rs` 实现 macOS 原生 FSEvents 实时监听（`FSEventStreamCreate` + `FSEventStreamSetDispatchQueue` + `dispatch_sync_f` 干净释放屏障，非 macOS 安全降级）与防抖异步回写调度；实现 `.git/HEAD` + `.git/index` 指纹与并行目录 `mtime` 双层后台新鲜度校验及增量叠加层合并 | `crates/inspector-source/src/watcher.rs`, `crates/inspector-source/src/index.rs` |
| TASK-04 | REQ-01, REQ-02, REQ-04 | 重构 `index.rs` / `resolve.rs` / `lib.rs` 为 `Base IndexImage(mmap/owned)` + 轻量 `OverlayDelta` 双层结构，内置 `SourceIndexPool`（`LruCache(4)` + `in_flight` Condvar 并发去重 + 自动 FSEvents 启停与防抖回写），并接入 `crates/inspector-app/src/state/source.rs` 替换单槽重建逻辑，保持全程后台非阻塞 | `crates/inspector-source/src/{index,resolve,lib}.rs`, `crates/inspector-app/src/state/source.rs` |
| TASK-05 | REQ-05, REQ-06 | 新增 `crates/inspector-source/tests/large_repo_bench.rs`（`AUI_BENCH_200K=1` 实盘 200K 文件基准含 Drop Guard 清理 + Debug 快速 200K 缓存测试）及全量离线单元测试；运行 >= 4 项 Shift-Left 变异反证；更新 `docs/architecture.md` 与 `docs/invariants.md`；在真机 `PFGM00` 跑通核心 E2E、冻结 `04-acceptance.md`、编写 `e2e-plan.json`、运行 `./scripts/e2e.sh` 与 `CI=true ./scripts/check.sh` | `crates/inspector-source/tests/large_repo_bench.rs`, `crates/inspector-source/src/lib.rs`, `docs/architecture.md`, `docs/invariants.md`, `docs/tasks/0014-wp14-persistent-incremental-source-index/{04-acceptance.md,e2e-plan.json}` |

## 架构与领域影响

- 是否需要更新 `GLOSSARY.md`：否（无新增对外领域术语）。
- 是否需要新增或替换 `docs/adr/`：否（属于 `inspector-source` 内部持久化索引与增量扫描升级，不与既有 ADR 冲突）。
- 是否触及 `docs/invariants.md`：是（补充持久化索引缓存损坏安全降级、200K 缓存内存有界与 `LruCache(4)`/FSEvents 清理不变量）。

## 风险与回滚方案

- **风险 1（缓存文件损坏、截断或跨进程半写导致崩溃/UB）**：写盘强制使用唯一临时文件 + 原子 `rename`；`mmap` 加载严格校验魔数、版本、头尾校验和及所有段偏移与边界，解码统一使用纯安全 Rust `from_le_bytes` 无未对齐指针强转；任一校验失败安全删除缓存并回退重建。
- **风险 2（macOS FSEvents 回调竞态或 Drop 后 UAF/FD 泄漏）**：在 `Drop` 中严格按 `FSEventStreamStop` → `FSEventStreamInvalidate` → `dispatch_sync_f` 串行队列屏障 → `FSEventStreamRelease` → `dispatch_release` → 释放上下文顺序同步回收，确保零回调悬垂、零线程与 FD 泄漏。
- **风险 3（200K 实盘基准残留大目录或污染用户缓存）**：使用 `Drop` Guard 清理临时仓库，并通过 `AUI_SOURCE_CACHE_DIR` 将所有测试与基准缓存隔离至临时目录，不触碰用户 `~/Library/Caches/Android-UIInspector/`。
- **回滚方案**：全部变更隔离在特性分支 `perf/wp14-persistent-incremental-source-index`，可直接回退至 `c3c4b73`，保持版本 `3.4.1` 与 `Cargo.lock` 零新增外部 crate。
