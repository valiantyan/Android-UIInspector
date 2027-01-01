- Task-ID: 0014-wp14-persistent-incremental-source-index
- Status: Confirmed
- Confirmed-By: @valiantyan
- Confirmed-At: 2026-12-31

# 01 需求澄清

> 人工确认后将 `Status` 改为 `Confirmed`，填写 `Confirmed-By`（如 `@username`）与 `Confirmed-At`（`YYYY-MM-DD`），方可进入需求冻结。

## 背景与核心问题

- **20 万文件企业级大仓冷启与首次跳转瓶颈**：现有 `inspector-source` 无持久化磁盘缓存，每次重启应用或切换源码目录均需全仓遍历目录树（200K 文件冷扫 1.5–8 s），逐路径分配 `PathBuf` 与多个 `HashMap<String, Vec<usize>>`（内存膨胀至 60–90 MB）；首次 XML `@+id/` 或 Kotlin `testTag` 查表还需逐文件 `fs::read_to_string` 扫描。
- **并发重复全扫与切包重扫**：`prewarm_source_index` 与 `jump_to_code` / `jump_to_fqcn` 在首建期间缺乏 `in_flight` 并发去重，且 `SourceConfigStore` 仅缓存单个根目录，多 App 切换时反复丢弃重建。
- **XML 扫描正确性缺陷与解析冗余分配**：
  1. `strip_xml_comments` 遇到同行注释后紧跟 `android:id="@+id/foo"`（或同行多段注释）时存在漏扫缺陷；
  2. `index_xml_ids` 直接搜索任意 `@+id/`，会将 `app:layout_constraintTop_toBottomOf="@+id/bar"` 等非 `android:id` 引用属性误索引为 ID 定义；
  3. `file_declares_package` 读取整文件而非仅前 4 KiB；`find_class_decl_line` 在行循环内每行重复 `format!` 产生大量临时堆分配。

## 目标定义

- 完成 Phase 6 工作包 **WP-14**，将 `inspector-source` 升级为面向 20 万文件企业级大仓的持久化 `mmap` 增量源码索引引擎，实现热启 `mmap` 加载 `< 2.0 ms`、XML ID 查询 `< 0.05 ms`、单文件实时增量更新 `< 3.0 ms` 与索引常驻内存 `< 25 MB`，并修复上述扫描正确性与并发去重缺陷。

## 已确认决策

- **紧凑二进制持久化与零拷贝 `mmap`（`idx-<hash>-v1.bin`）**：默认存放在 `~/Library/Caches/Android-UIInspector/`（支持 `AUI_SOURCE_CACHE_DIR` 覆盖以保证单测与基准隔离）；相对路径按目录去重连续压入单块 `path_slab`（零逐路径 `PathBuf`/`String` 堆分配），`FileMeta` 编译期断言 `size_of::<FileMeta>() <= 24`，XML ID 倒排采用 8 字节 `(file_id: u32, line_no: u32)` + 排序偏移字典，轻量 Kotlin/Java 符号表（类/接口/object、Compose `@Composable`、`testTag`）一并落盘；原子写临时文件 + rename；启动以只读 `mmap` 加载（校验魔数、版本、CRC32/FNV 校验和、Footer 与全量边界检查；损坏或版本漂移时安全丢弃并无感重建，零 panic/UB）。
- **后台双校验与 macOS 原生 FSEvents 实时增量**：命中磁盘缓存立即可查，后台优先对比 `.git/HEAD` + `.git/index` 指纹快路径，非 Git 仓或指纹变化时并行 `stat` 目录 `mtime` 仅重扫变更目录并增量合入叠加层；macOS 启用原生 FSEvents（`FSEventStreamSetDispatchQueue` + 干净 `Drop` 屏障，零常驻线程/FD 泄漏）实时应用单文件增/改/删（`< 3.0 ms`）并防抖异步回写磁盘缓存。
- **`memchr` NEON SIMD 扫描与正确性修复**：复用字节缓冲区 + `memchr` SIMD 替代逐文件 `fs::read_to_string`；修复同行注释后 `android:id="@+id/foo"` 漏扫与 `layout_constraint*="@+id/"` 误索引；`file_declares_package` 仅读前 4 KiB；`find_class_decl_line` 预拼模式置于行循环外。
- **内存 `LruCache(4)` + `in_flight` 并发去重与桌面集成**：`inspector-source` 内置按源码根目录缓存的 `LruCache(4)` + `in_flight` 并发去重并接入 `inspector-app/src/state/source.rs`，全链路后台执行不阻塞 GPUI 主线程。
- **约束红线**：保持版本号 `3.4.1`；严禁新增 `Cargo.lock` 尚不存在的外部第三方 crate（仅复用 `Cargo.lock` 既有 `memchr`、`crc32fast` 与 Unix `libc`，绝不绑定 `gpui-component` 专属依赖 `notify`）；全仓 Rust 生产文件 `< 1,000` 行；严禁修改 12 个 `AgentScaffold` 锁定脚本；严禁出现外部私有包名。

## 范围边界与 Non-Goals

- 不包含 WP-15（`shell` UID `app_process` 只读降级 Helper）或 WP-16（剥离 `gpui-component`）。
- 不修改版本号（保持 `3.4.1`），不碰 `main`，不打 Tag，不引入任何新外部第三方 crate。

## 待决问题

- 无
