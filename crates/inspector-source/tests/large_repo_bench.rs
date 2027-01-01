use inspector_protocol::{NodeKind, NodeSourceInfo};
use inspector_source::{
    FileMeta, Posting, SourceIndex, cache_file_path_for_root, write_synthetic_scale_cache,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

static BENCH_ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "aui_wp14_bench_{}_{}_{}_{}",
            tag,
            std::process::id(),
            seq,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct ScopedCacheEnv {
    _dir: TempDirGuard,
    prev: Option<std::ffi::OsString>,
}

impl ScopedCacheEnv {
    fn new(tag: &str) -> Self {
        let dir = TempDirGuard::new(&format!("cache_{tag}"));
        let prev = std::env::var_os("AUI_SOURCE_CACHE_DIR");
        // SAFETY: Serialized by `BENCH_ENV_LOCK` across tests in this binary.
        unsafe {
            std::env::set_var("AUI_SOURCE_CACHE_DIR", dir.path());
        }
        Self { _dir: dir, prev }
    }
}

impl Drop for ScopedCacheEnv {
    fn drop(&mut self) {
        // SAFETY: Serialized by `BENCH_ENV_LOCK`.
        unsafe {
            if let Some(ref prev) = self.prev {
                std::env::set_var("AUI_SOURCE_CACHE_DIR", prev);
            } else {
                std::env::remove_var("AUI_SOURCE_CACHE_DIR");
            }
        }
    }
}

/// Fast CI-friendly verification (runs in `< 3s` even in Debug):
/// 1. Real small disk Android repo cold build -> persist -> warm `mmap` reload -> incremental edit.
/// 2. Full 200,000-entry binary cache (`idx-<hash>-v1.bin`) serialization -> `mmap` load ->
///    O(log N) XML ID / Kotlin symbol / Compose `testTag` lookup -> `< 25 MB` resident memory.
#[test]
fn debug_fast_200k_binary_cache_and_small_disk_repo_roundtrip() {
    let _lock = BENCH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _cache = ScopedCacheEnv::new("fast200k");

    // Compile-time / runtime record size guards
    assert!(std::mem::size_of::<FileMeta>() <= 24);
    assert_eq!(std::mem::size_of::<Posting>(), 8);

    // Part A: Real small disk repo roundtrip
    let small_repo = TempDirGuard::new("small_disk");
    let layout_dir = small_repo.path().join("app/src/main/res/layout");
    let code_dir = small_repo.path().join("app/src/main/java/com/demo/app");
    fs::create_dir_all(&layout_dir).unwrap();
    fs::create_dir_all(&code_dir).unwrap();
    fs::write(
        layout_dir.join("activity_main.xml"),
        concat!(
            "<ConstraintLayout>\n",
            "  <View app:layout_constraintTop_toBottomOf=\"@+id/fake_constraint_id\" />\n",
            "  <!-- inline --> <TextView android:id=\"@+id/tv_real_main\" />\n",
            "</ConstraintLayout>\n",
        ),
    )
    .unwrap();
    fs::write(
        code_dir.join("MainScreen.kt"),
        "package com.demo.app\n@Composable\nfun MainBanner() { Box(Modifier.testTag(\"banner_tag\")) }\nclass MainScreen\n",
    )
    .unwrap();

    let cold = SourceIndex::open_or_build(small_repo.path());
    assert!(cold.is_mmap_backed());
    drop(cold);

    let warm = SourceIndex::open_cached_only(small_repo.path()).expect("warm mmap must load");
    assert!(warm.is_mmap_backed());
    assert_eq!(
        warm.resolve_xml_by_id_direct("tv_real_main", None)
            .map(|l| l.line),
        Some(3)
    );
    assert!(
        warm.resolve_xml_by_id_direct("fake_constraint_id", None)
            .is_none()
    );
    assert_eq!(
        warm.resolve_symbol("MainBanner", None).map(|l| l.line),
        Some(3)
    );

    // Single-file incremental create & verify
    let added_xml = layout_dir.join("dialog_offer.xml");
    fs::write(
        &added_xml,
        "<LinearLayout>\n  <Button android:id=\"@+id/btn_claim\" />\n</LinearLayout>\n",
    )
    .unwrap();
    let t_inc = Instant::now();
    assert!(warm.apply_file_change(&added_xml));
    let inc_ms = t_inc.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(
        warm.resolve_xml_by_id_direct("btn_claim", None)
            .map(|l| l.line),
        Some(2)
    );
    assert!(
        inc_ms < 3.0,
        "single-file incremental update took {inc_ms:.3} ms >= 3.0 ms"
    );

    // Part B: 200,000-entry binary cache verification (fast in Debug, < 3s total)
    let scale_root = TempDirGuard::new("scale_200k_cache");
    let t_start = Instant::now();
    let cache_path = write_synthetic_scale_cache(scale_root.path(), 200_000).unwrap();
    let cache_bytes = fs::metadata(&cache_path).unwrap().len() as usize;

    let t_warm = Instant::now();
    let idx = SourceIndex::open_cached_only(scale_root.path()).expect("200K cache must mmap");
    let warm_ms = t_warm.elapsed().as_secs_f64() * 1_000.0;

    assert!(idx.is_mmap_backed());
    assert_eq!(idx.file_count(), 200_000);
    let mem_bytes = idx.estimated_memory_bytes();
    assert!(
        mem_bytes < 25 * 1024 * 1024,
        "200K index memory {:.2} MiB exceeded 25 MiB",
        mem_bytes as f64 / (1024.0 * 1024.0)
    );

    // Measure 200 XML ID queries across the 200,000-file index
    let t_q = Instant::now();
    for i in 0..200usize {
        let m = i % 100;
        let k = (i * 17) % 400;
        let id = format!("tv_m{m:03}_{k:04}");
        let loc = idx
            .resolve_xml_by_id_direct(&id, None)
            .unwrap_or_else(|| panic!("missing XML ID {id}"));
        assert_eq!(loc.line, 4);
    }
    let avg_query_ms = (t_q.elapsed().as_secs_f64() * 1_000.0) / 200.0;
    assert!(
        idx.resolve_symbol("CardM042P05", None)
            .is_some_and(|l| l.line == 5)
    );
    let mut compose_node = NodeSourceInfo {
        node_id: 1,
        kind: NodeKind::ComposeNode,
        class_name: "androidx.compose.ui.node.LayoutNode".into(),
        simple_name: "Box".into(),
        res_id_name: Some("tag_m042_p05".into()),
        source_layout_res: None,
        fragment_name: None,
        compose_source: None,
    };
    let tag_loc = idx
        .resolve_node_source(&compose_node, None)
        .expect("200K cache must resolve Compose testTag");
    assert_eq!(tag_loc.line, 6);
    compose_node.res_id_name = None;

    println!(
        "[WP-14 Debug 200K Cache] files=200000 cache={:.2}MiB mem={:.2}MiB warm_mmap={:.3}ms xml_query_avg={:.4}ms total={:.2}s",
        cache_bytes as f64 / (1024.0 * 1024.0),
        mem_bytes as f64 / (1024.0 * 1024.0),
        warm_ms,
        avg_query_ms,
        t_start.elapsed().as_secs_f64()
    );
}

/// Full real-disk 200,000-file Android multi-module monorepo benchmark (AC-01).
/// Gated by `AUI_BENCH_200K=1` so regular `cargo test` finishes in < 3s while Release E2E
/// executes the full 200,000-file real filesystem synthesis and hard SLO assertions.
#[test]
fn real_disk_200k_enterprise_android_monorepo_benchmark() {
    if std::env::var("AUI_BENCH_200K").as_deref() != Ok("1") {
        return;
    }
    let _lock = BENCH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _cache = ScopedCacheEnv::new("real200k");

    let repo = TempDirGuard::new("real_200k_repo");
    let root = repo.path().to_path_buf();

    const NUM_MODULES: usize = 100;
    const XML_PER_MODULE: usize = 400; // 40,000 XML layouts
    const PKGS_PER_MODULE: usize = 10;
    const CODE_PER_PKG: usize = 160; // 160,000 Kotlin/Java files (total = 200,000 files!)
    const TOTAL_FILES: usize = NUM_MODULES * (XML_PER_MODULE + PKGS_PER_MODULE * CODE_PER_PKG);
    assert_eq!(TOTAL_FILES, 200_000);

    // 1. Synthesize 200,000 real Android source files in parallel across worker threads.
    let t_gen = Instant::now();
    fs::write(
        root.join("settings.gradle.kts"),
        "rootProject.name = \"enterprise-200k\"\n",
    )
    .unwrap();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4);
    let mods_per_worker = NUM_MODULES.div_ceil(workers);
    std::thread::scope(|scope| {
        for w in 0..workers {
            let start_m = w * mods_per_worker;
            let end_m = (start_m + mods_per_worker).min(NUM_MODULES);
            let root_ref = &root;
            scope.spawn(move || {
                for m in start_m..end_m {
                    let layout_dir = root_ref.join(format!("modules/mod_{m:03}/src/main/res/layout"));
                    fs::create_dir_all(&layout_dir).unwrap();
                    for i in 0..XML_PER_MODULE {
                        let xml = format!(
                            "<ConstraintLayout>\n  <View app:layout_constraintTop_toBottomOf=\"@+id/ref_m{m:03}_{i:04}\" />\n  <!-- note --> <TextView android:id=\"@+id/tv_m{m:03}_{i:04}\" />\n</ConstraintLayout>\n"
                        );
                        fs::write(layout_dir.join(format!("lay_{m:03}_{i:04}.xml")), xml).unwrap();
                    }
                    for p in 0..PKGS_PER_MODULE {
                        let code_dir = root_ref.join(format!(
                            "modules/mod_{m:03}/src/main/java/com/corp/m{m:03}/p{p:02}"
                        ));
                        fs::create_dir_all(&code_dir).unwrap();
                        for i in 0..CODE_PER_PKG {
                            let is_java = i % 5 == 0;
                            if is_java {
                                let src = format!(
                                    "package com.corp.m{m:03}.p{p:02};\npublic class View{m:03}_{p:02}_{i:04} {{}}\n"
                                );
                                fs::write(
                                    code_dir.join(format!("View{m:03}_{p:02}_{i:04}.java")),
                                    src,
                                )
                                .unwrap();
                            } else if i == 1 {
                                let src = format!(
                                    "package com.corp.m{m:03}.p{p:02}\nclass Screen{m:03}_{p:02}_{i:04}\n@Composable\nfun BannerM{m:03}P{p:02}() {{ Box(Modifier.testTag(\"tag_m{m:03}_p{p:02}\")) }}\n"
                                );
                                fs::write(
                                    code_dir.join(format!("Screen{m:03}_{p:02}_{i:04}.kt")),
                                    src,
                                )
                                .unwrap();
                            } else {
                                let src = format!(
                                    "package com.corp.m{m:03}.p{p:02}\nclass Screen{m:03}_{p:02}_{i:04}\n"
                                );
                                fs::write(
                                    code_dir.join(format!("Screen{m:03}_{p:02}_{i:04}.kt")),
                                    src,
                                )
                                .unwrap();
                            }
                        }
                    }
                }
            });
        }
    });
    let gen_secs = t_gen.elapsed().as_secs_f64();

    // 2. Cold build + atomic persist of 200,000 real files
    let t_cold = Instant::now();
    let cold = SourceIndex::open_or_build(&root);
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(cold.file_count(), TOTAL_FILES);
    assert!(cold.is_mmap_backed());
    let canonical = fs::canonicalize(&root).unwrap();
    let cache_path = cache_file_path_for_root(&canonical).unwrap();
    let cache_size_bytes = fs::metadata(&cache_path).unwrap().len() as usize;
    drop(cold);

    // 3. Warm mmap reload benchmark (prime page cache with one run, measure steady warm loads)
    let mut warm_samples_ms = Vec::with_capacity(5);
    let mut warm_idx = None;
    for _ in 0..5 {
        let t = Instant::now();
        let idx = SourceIndex::open_cached_only(&root).expect("warm mmap reload must succeed");
        warm_samples_ms.push(t.elapsed().as_secs_f64() * 1_000.0);
        warm_idx = Some(idx);
    }
    warm_samples_ms.sort_by(f64::total_cmp);
    let warm_p50_ms = warm_samples_ms[warm_samples_ms.len() / 2];
    let warm_min_ms = warm_samples_ms[0];
    let idx = warm_idx.unwrap();
    assert!(idx.is_mmap_backed());
    assert_eq!(idx.file_count(), TOTAL_FILES);

    // 4. XML ID query latency across 1,000 random-spread lookups + bug-fix verification
    let t_query = Instant::now();
    for i in 0..1_000usize {
        let m = (i * 37) % NUM_MODULES;
        let k = (i * 113) % XML_PER_MODULE;
        let id = format!("tv_m{m:03}_{k:04}");
        let loc = idx
            .resolve_xml_by_id_direct(&id, None)
            .unwrap_or_else(|| panic!("expected XML ID {id}"));
        assert_eq!(loc.line, 3);
    }
    let xml_query_avg_ms = (t_query.elapsed().as_secs_f64() * 1_000.0) / 1_000.0;
    // Verify Bug 2 fix at 200K scale: constraint `@+id/ref_m...` must NOT be indexed
    assert!(
        idx.resolve_xml_by_id_direct("ref_m050_0200", None)
            .is_none()
    );
    // Verify persisted Compose @Composable symbol & testTag at 200K scale
    assert_eq!(
        idx.resolve_symbol("BannerM077P04", None).map(|l| l.line),
        Some(4)
    );

    // 5. Single-file incremental update latency (< 3.0 ms)
    let modified_xml = root.join("modules/mod_050/src/main/res/layout/lay_050_0123.xml");
    fs::write(
        &modified_xml,
        "<LinearLayout>\n  <!-- updated -->\n  <TextView android:id=\"@+id/tv_hot_edit_200k\" />\n</LinearLayout>\n",
    )
    .unwrap();
    let t_inc = Instant::now();
    assert!(idx.apply_file_change(&modified_xml));
    let inc_ms = t_inc.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(
        idx.resolve_xml_by_id_direct("tv_hot_edit_200k", None)
            .map(|l| l.line),
        Some(3)
    );
    assert!(
        idx.resolve_xml_by_id_direct("tv_m050_0123", None).is_none(),
        "old ID in modified file must be shadowed by tombstone + overlay"
    );

    // 6. Verify compact_and_persist merges incremental overlay to disk and survives warm reload
    idx.compact_and_persist()
        .expect("compact_and_persist must atomically update 200K cache");
    drop(idx);
    let t_post_compact = Instant::now();
    let idx = SourceIndex::open_cached_only(&root)
        .expect("post-compaction warm mmap reload must succeed");
    let post_compact_warm_ms = t_post_compact.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(
        idx.resolve_xml_by_id_direct("tv_hot_edit_200k", None)
            .map(|l| l.line),
        Some(3)
    );
    assert!(idx.resolve_xml_by_id_direct("tv_m050_0123", None).is_none());

    // 7. Resident memory check (< 25 MB)
    let mem_bytes = idx.estimated_memory_bytes();
    let mem_mib = mem_bytes as f64 / (1024.0 * 1024.0);
    let cache_mib = cache_size_bytes as f64 / (1024.0 * 1024.0);

    println!(
        "WP14_200K_BENCH_RESULT: files={} gen={:.2}s cold_build={:.1}ms warm_mmap_p50={:.3}ms warm_mmap_min={:.3}ms post_compact_warm={:.3}ms xml_query_avg={:.4}ms single_file_inc={:.3}ms mem={:.2}MiB cache_file={:.2}MiB",
        TOTAL_FILES,
        gen_secs,
        cold_ms,
        warm_p50_ms,
        warm_min_ms,
        post_compact_warm_ms,
        xml_query_avg_ms,
        inc_ms,
        mem_mib,
        cache_mib
    );

    assert!(
        warm_p50_ms < 2.0 && post_compact_warm_ms < 2.0,
        "AC-01 FAIL: warm mmap load p50={warm_p50_ms:.3}ms post_compact={post_compact_warm_ms:.3}ms >= 2.0 ms (samples={warm_samples_ms:?})"
    );
    assert!(
        xml_query_avg_ms < 0.05,
        "AC-01 FAIL: XML ID query avg {xml_query_avg_ms:.4} ms >= 0.05 ms"
    );
    assert!(
        inc_ms < 3.0,
        "AC-01 FAIL: single-file incremental update {inc_ms:.3} ms >= 3.0 ms"
    );
    assert!(
        mem_bytes < 25 * 1024 * 1024,
        "AC-01 FAIL: index resident memory {mem_mib:.2} MiB >= 25.00 MiB"
    );
}
