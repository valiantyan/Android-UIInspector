mod builder;
mod cache;
mod cache_image;
mod config;
mod ide;
mod incremental;
mod index;
mod pool;
mod resolve;
mod scanner;
mod watcher;

pub use builder::write_synthetic_scale_cache;
pub use cache::{
    DirMeta, FILE_FLAG_IS_LAYOUT_DIR, FILE_FLAG_IS_MAIN_SRC, FILE_FLAG_IS_PRIMARY_LAYOUT,
    FILE_FLAG_JAVA, FILE_FLAG_KOTLIN, FILE_FLAG_XML_LAYOUT, FILE_FLAG_XML_MENU, FileMeta, Posting,
    cache_file_path_for_root, default_cache_dir,
};
pub use config::{AdbFavoriteCommand, SourceConfig, validate_source_root};
pub use ide::{detect_default_ide, detect_installed_ides, open_in_ide};
pub use index::{FreshnessReport, FreshnessStrategy, SourceIndex};
pub use pool::{
    DEFAULT_INDEX_LRU_CAPACITY, SourceIndexPool, evict_source_index, get_or_load_source_index,
    rebuild_source_index,
};
pub use resolve::{
    SourceLocation, is_framework_class, normalize_fqcn, resolve_class_fqcn, resolve_node_source,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{
        PACKAGE_HEADER_READ_LIMIT, XmlScanFinders, file_declares_package, find_class_decl_line,
        find_xml_id_line_bytes, scan_code_symbols_bytes, scan_xml_ids_bytes,
    };
    use inspector_protocol::{NodeKind, NodeSourceInfo, NodeSourceRef};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier, Mutex};
    use std::time::{Duration, Instant};

    /// Global test lock for mutating process-wide `AUI_SOURCE_CACHE_DIR`.
    static CACHE_ENV_LOCK: Mutex<()> = Mutex::new(());

    struct ScopedCacheDir {
        dir: PathBuf,
        prev: Option<std::ffi::OsString>,
    }

    impl ScopedCacheDir {
        fn new(tag: &str) -> Self {
            let dir = unique_temp_dir(&format!("cache_{tag}"));
            fs::create_dir_all(&dir).unwrap();
            let prev = std::env::var_os("AUI_SOURCE_CACHE_DIR");
            // SAFETY: Serialized by `CACHE_ENV_LOCK` across all tests modifying this env var.
            unsafe {
                std::env::set_var("AUI_SOURCE_CACHE_DIR", &dir);
            }
            Self { dir, prev }
        }
    }

    impl Drop for ScopedCacheDir {
        fn drop(&mut self) {
            // SAFETY: Serialized by `CACHE_ENV_LOCK`.
            unsafe {
                if let Some(ref prev) = self.prev {
                    std::env::set_var("AUI_SOURCE_CACHE_DIR", prev);
                } else {
                    std::env::remove_var("AUI_SOURCE_CACHE_DIR");
                }
            }
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "aui_source_test_{}_{}_{}_{}",
            tag,
            std::process::id(),
            seq,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn make_temp_project(tag: &str) -> PathBuf {
        let dir = unique_temp_dir(tag);
        fs::create_dir_all(dir.join("app/src/main/res/layout")).unwrap();
        fs::create_dir_all(dir.join("app/src/main/res/layout-land")).unwrap();
        fs::create_dir_all(dir.join("app/src/main/res/menu")).unwrap();
        fs::create_dir_all(dir.join("app/src/androidTest/res/layout")).unwrap();
        fs::create_dir_all(dir.join("app/src/main/java/com/demo/shop/widget")).unwrap();
        fs::create_dir_all(dir.join("app/build/generated/res/layout")).unwrap();
        fs::create_dir_all(dir.join("feature-player/src/main/res/layout")).unwrap();
        fs::create_dir_all(dir.join("feature-player/src/main/java/com/demo/player")).unwrap();

        fs::write(
            dir.join("app/src/main/res/layout/activity_home.xml"),
            "<ConstraintLayout>\n  <View app:layout_constraintBottom_toTopOf=\"@id/tv_title\" />\n  <!--\n    android:id=\"@+id/tv_title\"\n  -->\n  <TextView\n      android:id=\"@+id/tv_title\" />\n</ConstraintLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/res/layout-land/activity_home.xml"),
            "<LinearLayout>\n  <TextView android:id=\"@+id/tv_title\" />\n</LinearLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/androidTest/res/layout/activity_home.xml"),
            "<FrameLayout android:id=\"@+id/tv_title\" />\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/build/generated/res/layout/activity_home.xml"),
            "<FrameLayout android:id=\"@+id/tv_title\" />\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/res/menu/bottom_nav.xml"),
            "<menu><item android:id=\"@+id/vs_nav_me\" /></menu>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/java/com/demo/shop/widget/PriceBadgeView.kt"),
            "package com.demo.shop.widget\n/* class PriceBadgeView\n   comment */\nclass PriceBadgeViewModel\nclass PriceBadgeView : View()\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/java/com/demo/shop/BuySection.kt"),
            "package com.demo.shop\n\n@Composable\nfun BuyNowButton() {}\n",
        )
        .unwrap();
        fs::write(
            dir.join("feature-player/src/main/java/com/demo/player/PlayerFragment.kt"),
            "package com.demo.player\nclass PlayerFragment\n",
        )
        .unwrap();
        fs::write(
            dir.join("feature-player/src/main/res/layout/item_row.xml"),
            "<LinearLayout><TextView android:id=\"@+id/tv_row\" /></LinearLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/res/layout/item_row.xml"),
            "<LinearLayout><TextView android:id=\"@+id/tv_row\" /></LinearLayout>\n",
        )
        .unwrap();
        dir
    }

    fn base_node() -> NodeSourceInfo {
        NodeSourceInfo {
            node_id: 1,
            kind: NodeKind::XmlView,
            class_name: "android.widget.TextView".into(),
            simple_name: "TextView".into(),
            res_id_name: None,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
        }
    }

    #[test]
    fn resolves_xml_id_menu_and_ignores_comments_test_and_build_dirs() {
        let root = make_temp_project("xml");
        let idx = SourceIndex::build(&root);
        let mut node = base_node();
        node.source_layout_res = Some("activity_home".into());
        node.res_id_name = Some("tv_title".into());

        let loc = idx
            .resolve_node_source(&node, None)
            .expect("should find layout");
        assert!(
            loc.path
                .ends_with("app/src/main/res/layout/activity_home.xml")
        );
        // Line 7 is the real `android:id="@+id/tv_title"`, ignoring line 2 constraint ref and multi-line comment
        assert_eq!(loc.line, 7);
        // Direct source_layout_res lookup must NOT eagerly scan all XML files
        assert!(!idx.is_xml_id_index_initialized());

        // Menu XML ID resolves via lazily built inverted index
        let mut nav_node = base_node();
        nav_node.res_id_name = Some("vs_nav_me".into());
        let menu_loc = idx
            .resolve_node_source(&nav_node, None)
            .expect("should find menu item");
        assert!(menu_loc.path.ends_with("res/menu/bottom_nav.xml"));
        assert!(idx.is_xml_id_index_initialized());

        // Missing third-party layout falls back to nearest local ancestor
        let mut aar_child = base_node();
        aar_child.source_layout_res = Some("design_bottom_navigation_item".into());
        aar_child.res_id_name = Some("navigation_bar_item_icon_view".into());
        let anc_loc = idx
            .resolve_node_source_with_ancestors(&aar_child, &[NodeSourceRef::from(&node)], None)
            .expect("should fall back to local ancestor");
        assert!(anc_loc.path.ends_with("activity_home.xml"));
        assert!(anc_loc.reason.contains("design_bottom_navigation_item.xml"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_custom_view_block_comment_multimodule_and_flavor_config() {
        let root = make_temp_project("custom_compose");
        let idx = SourceIndex::build(&root);

        let loc_custom = idx
            .resolve_class_fqcn("com.demo.shop.widget.PriceBadgeView$1", "Class")
            .expect("should resolve anonymous subclass");
        assert!(loc_custom.path.ends_with("PriceBadgeView.kt"));
        assert_eq!(loc_custom.line, 5);

        let loc_kt = idx
            .resolve_class_fqcn("com.demo.shop.BuySectionKt", "Class")
            .expect("should resolve *Kt top-level file");
        assert!(loc_kt.path.ends_with("BuySection.kt"));

        let mut row_node = base_node();
        row_node.source_layout_res = Some("item_row".into());
        row_node.res_id_name = Some("tv_row".into());
        let loc_mod = idx
            .resolve_node_source(&row_node, Some("com.demo.player.PlayerFragment"))
            .expect("should resolve in feature-player");
        assert!(
            loc_mod
                .path
                .ends_with("feature-player/src/main/res/layout/item_row.xml")
        );

        assert_eq!(
            normalize_fqcn("com.demo.shop/.MainActivity"),
            "com.demo.shop.MainActivity"
        );
        assert_eq!(
            normalize_fqcn("com.demo.shop/com.demo.shop.MainActivity"),
            "com.demo.shop.MainActivity"
        );

        let fake_app = root.join("FakeCode.app");
        let bin_dir = fake_app.join("Contents/Resources/app/bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join(".DS_Store"), "").unwrap();
        fs::write(bin_dir.join("code"), "#!/bin/sh\n").unwrap();
        let cli = ide::find_vscode_family_cli(&fake_app).unwrap();
        assert_eq!(cli.file_name().unwrap(), "code");

        // Package root prefix match for multi-flavor apps
        let mut cfg = SourceConfig::default();
        cfg.package_roots
            .insert("com.example.app.debug".into(), root.clone());
        assert_eq!(cfg.root_for_package("com.example.app.wsdebug"), Some(&root));

        // Missing IDE path fails instead of faking success
        let missing = root.join("DoesNotExist.app");
        assert!(open_in_ide(&missing, &loc_kt).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn validates_source_root_safety_guardrails() {
        let root = make_temp_project("guard");
        assert!(validate_source_root(&root).is_ok());

        let empty_dir = unique_temp_dir("empty_guard");
        fs::create_dir_all(&empty_dir).unwrap();
        assert!(validate_source_root(&empty_dir).is_err());
        let _ = fs::remove_dir_all(&empty_dir);

        assert!(validate_source_root(&PathBuf::from("/")).is_err());
        if let Some(home) = std::env::var_os("HOME") {
            assert!(validate_source_root(&PathBuf::from(home)).is_err());
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn persists_theme_mode_roundtrip_and_defaults_to_none() {
        let dir = unique_temp_dir("theme_cfg");
        let path = dir.join("config.json");
        let mut cfg = SourceConfig::default();
        assert_eq!(cfg.theme_mode, None);
        cfg.theme_mode = Some("light".into());
        cfg.save_to(&path).unwrap();

        let loaded = SourceConfig::load_from(&path);
        assert_eq!(loaded.theme_mode.as_deref(), Some("light"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_compose_source_test_tag_owner_fallback_and_multimodule_disambiguation() {
        let root = make_temp_project("compose_resolve");
        fs::write(
            root.join("app/src/main/java/com/demo/shop/Card.kt"),
            "package com.demo.shop\n@Composable\nfun Card() {}\n",
        )
        .unwrap();
        fs::write(
            root.join("feature-player/src/main/java/com/demo/player/Card.kt"),
            "package com.demo.player\n// line 2\n// line 3\n@Composable\nfun Card() {}\n",
        )
        .unwrap();
        fs::write(
            root.join("feature-player/src/main/java/com/demo/player/PlayerScreen.kt"),
            "package com.demo.player\nclass PlayerScreen {\n  fun body() {\n    val m = Modifier.testTag(\"play_cta\")\n  }\n}\n",
        )
        .unwrap();

        let idx = SourceIndex::build(&root);

        let mut c1 = base_node();
        c1.kind = NodeKind::ComposeNode;
        c1.compose_source = Some("Card.kt:4".into());
        let loc1 = idx
            .resolve_node_source(&c1, Some("com.demo.player.PlayerFragment"))
            .expect("compose_source should resolve in feature-player");
        assert!(
            loc1.path
                .ends_with("feature-player/src/main/java/com/demo/player/Card.kt")
        );
        assert_eq!(loc1.line, 4);
        assert!(loc1.reason.contains("Compose: Card.kt:4"));

        let mut c2 = base_node();
        c2.kind = NodeKind::ComposeNode;
        c2.res_id_name = Some("play_cta".into());
        let loc2 = idx
            .resolve_node_source(&c2, Some("com.demo.player.PlayerScreen"))
            .expect("compose testTag should resolve");
        assert!(loc2.path.ends_with("PlayerScreen.kt"));
        assert_eq!(loc2.line, 4);
        assert!(loc2.reason.contains("testTag(\"play_cta\")"));

        let mut c3 = base_node();
        c3.kind = NodeKind::ComposeNode;
        c3.res_id_name = Some("unmatched_tag".into());
        let loc3 = idx
            .resolve_node_source(&c3, Some("com.demo.player.PlayerFragment"))
            .expect("owner fallback should resolve");
        assert!(loc3.path.ends_with("PlayerFragment.kt"));
        assert_eq!(loc3.line, 2);

        assert!(
            idx.resolve_node_source(&c3, Some("androidx.activity.ComponentActivity"))
                .is_none()
        );
        assert!(!idx.is_xml_id_index_initialized());

        fs::write(
            root.join("app/src/main/java/com/demo/shop/ShopTags.kt"),
            "package com.demo.shop\n// Modifier.testTag(\"shared_cta\")\nval a = Modifier.testTag(\"shared_cta\")\n",
        )
        .unwrap();
        fs::write(
            root.join("feature-player/src/main/java/com/demo/player/PlayerControls.kt"),
            "package com.demo.player\n@Composable\nfun PlayerControls() {\n  Box(Modifier.testTag(tag = \"shared_cta\"))\n}\n",
        )
        .unwrap();
        let idx2 = SourceIndex::build(&root);
        assert!(!idx2.is_kt_test_tag_index_initialized());

        let mut child_tag = base_node();
        child_tag.kind = NodeKind::ComposeNode;
        child_tag.res_id_name = Some("shared_cta".into());
        let loc_tag = idx2
            .resolve_node_source_with_ancestors(
                &child_tag,
                &[],
                Some("com.demo.player.PlayerFragment"),
            )
            .expect("cross-file testTag should resolve via lazy .kt index");
        assert!(idx2.is_kt_test_tag_index_initialized());
        assert!(
            loc_tag
                .path
                .ends_with("feature-player/src/main/java/com/demo/player/PlayerControls.kt")
        );
        assert_eq!(loc_tag.line, 4);

        let mut leaf_compose = base_node();
        leaf_compose.kind = NodeKind::ComposeNode;
        let loc_anc_compose = idx2
            .resolve_node_source_with_ancestors(
                &leaf_compose,
                &[NodeSourceRef::from(&child_tag)],
                Some("com.demo.player.PlayerFragment"),
            )
            .expect("should backtrack to Compose ancestor testTag");
        assert!(loc_anc_compose.path.ends_with("PlayerControls.kt"));
        assert!(loc_anc_compose.reason.contains("祖先"));

        let mut compose_host = base_node();
        compose_host.kind = NodeKind::XmlView;
        compose_host.source_layout_res = Some("item_row".into());
        compose_host.res_id_name = Some("tv_row".into());
        let loc_outer_xml = idx2
            .resolve_node_source_with_ancestors(
                &leaf_compose,
                &[NodeSourceRef::from(&compose_host)],
                Some("com.demo.player.PlayerFragment"),
            )
            .expect("should backtrack to outer ComposeView XML layout");
        assert!(
            loc_outer_xml
                .path
                .ends_with("feature-player/src/main/res/layout/item_row.xml")
        );
        assert!(loc_outer_xml.reason.contains("外层 View"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parallel_xml_id_index_builds_cleanly_for_40_layout_files() {
        let dir = unique_temp_dir("parallel");
        let primary_dir = dir.join("app/src/main/res/layout");
        let land_dir = dir.join("app/src/main/res/layout-land");
        fs::create_dir_all(&primary_dir).unwrap();
        fs::create_dir_all(&land_dir).unwrap();

        for i in 0..40usize {
            fs::write(
                primary_dir.join(format!("screen_{i:02}.xml")),
                format!(
                    "<LinearLayout>\n  <!-- android:id=\"@+id/commented_{i:02}\" -->\n  <TextView android:id=\"@+id/item_{i:02}\" />\n</LinearLayout>\n"
                ),
            )
            .unwrap();
        }
        fs::write(
            land_dir.join("screen_00.xml"),
            "<FrameLayout><TextView android:id=\"@+id/item_00\" /></FrameLayout>\n",
        )
        .unwrap();

        let idx = SourceIndex::build(&dir);
        assert!(!idx.is_xml_id_index_initialized());

        for target_i in [0usize, 19, 39] {
            let mut node = base_node();
            node.res_id_name = Some(format!("item_{target_i:02}"));
            let loc = idx
                .resolve_node_source(&node, None)
                .unwrap_or_else(|| panic!("expected parallel index to find item_{target_i:02}"));
            assert!(
                loc.path
                    .ends_with(format!("res/layout/screen_{target_i:02}.xml")),
                "unexpected path: {}",
                loc.path.display()
            );
            assert_eq!(loc.line, 3);
        }
        assert!(idx.is_xml_id_index_initialized());

        let mut commented = base_node();
        commented.res_id_name = Some("commented_12".into());
        assert!(idx.resolve_node_source(&commented, None).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn xml_scanner_indexes_inline_comment_followed_by_id_and_excludes_constraint_refs() {
        let xml = concat!(
            "<ConstraintLayout>\n",
            "  <TextView <!-- note --> android:id=\"@+id/after_inline_comment\" />\n",
            "  <!-- leading --> <Button android:id=\"@+id/after_leading_comment\" /> <!-- mid --> <View android:id=\"@+id/second_on_line\" />\n",
            "  <View app:layout_constraintTop_toBottomOf=\"@+id/bar_constraint\" android:layout_toEndOf=\"@+id/bar_rel\" />\n",
            "  <View app:layout_constraintBottom_toTopOf=\"@+id/ref_only\" android:id=\"@+id/real_def\" />\n",
            "  <View custom_android:id=\"@+id/fake_prefix\" />\n",
            "  <!-- android:id=\"@+id/inside_comment\" -->\n",
            "</ConstraintLayout>\n",
        );
        let finders = XmlScanFinders::default();
        let mut hits: Vec<(String, u32)> = Vec::new();
        scan_xml_ids_bytes(xml.as_bytes(), &finders, |id, line| {
            hits.push((id.to_string(), line));
        });

        assert_eq!(
            hits,
            vec![
                ("after_inline_comment".to_string(), 2),
                ("after_leading_comment".to_string(), 3),
                ("second_on_line".to_string(), 3),
                ("real_def".to_string(), 5),
            ]
        );
        assert_eq!(
            find_xml_id_line_bytes(xml.as_bytes(), "after_inline_comment"),
            Some(2)
        );
        assert_eq!(
            find_xml_id_line_bytes(xml.as_bytes(), "second_on_line"),
            Some(3)
        );
        assert_eq!(
            find_xml_id_line_bytes(xml.as_bytes(), "bar_constraint"),
            None
        );
        assert_eq!(find_xml_id_line_bytes(xml.as_bytes(), "ref_only"), None);
        assert_eq!(find_xml_id_line_bytes(xml.as_bytes(), "real_def"), Some(5));
        assert_eq!(find_xml_id_line_bytes(xml.as_bytes(), "fake_prefix"), None);
    }

    #[test]
    fn file_declares_package_reads_only_first_4kb_and_code_scanner_extracts_symbols() {
        let dir = unique_temp_dir("pkg_4kb");
        fs::create_dir_all(&dir).unwrap();

        let near_file = dir.join("Near.kt");
        fs::write(&near_file, "// header\npackage com.demo.near\nclass Near\n").unwrap();
        assert!(file_declares_package(&near_file, "com.demo.near"));
        assert!(!file_declares_package(&near_file, "com.demo.other"));

        // Place `package com.demo.late` on line 2 at byte offset > 4096 (independent literal 5000)
        // so raising the 4 KiB read cap is caught red immediately.
        let late_file = dir.join("Late.kt");
        let mut late = String::with_capacity(5200);
        late.push_str("/* ");
        for _ in 0..5000 {
            late.push('x');
        }
        late.push_str(" */\npackage com.demo.late\nclass Late\n");
        fs::write(&late_file, late).unwrap();
        assert_eq!(PACKAGE_HEADER_READ_LIMIT, 4096);
        assert!(!file_declares_package(&late_file, "com.demo.late"));

        let sym_src = concat!(
            "package com.demo.ui\n",
            "/* class CommentedOut */\n",
            "class MainWidget {\n",
            "  interface Callback\n",
            "  object Defaults\n",
            "}\n",
            "@Composable\n",
            "fun FancyBanner(title: String) {\n",
            "  Box(Modifier.testTag(\"banner_cta\"))\n",
            "}\n",
        );
        let scanned = scan_code_symbols_bytes(sym_src.as_bytes(), "MainWidget", true);
        assert_eq!(scanned.primary_decl_line, 3);
        assert!(
            scanned
                .extra_symbols
                .iter()
                .any(|(s, l)| s == "Callback" && *l == 4)
        );
        assert!(
            scanned
                .extra_symbols
                .iter()
                .any(|(s, l)| s == "Defaults" && *l == 5)
        );
        assert!(
            scanned
                .extra_symbols
                .iter()
                .any(|(s, l)| s == "FancyBanner" && *l == 8)
        );
        assert!(
            !scanned
                .extra_symbols
                .iter()
                .any(|(s, _)| s == "CommentedOut")
        );
        assert_eq!(scanned.test_tags, vec![("banner_cta".to_string(), 9)]);

        let sym_file = dir.join("MainWidget.kt");
        fs::write(&sym_file, sym_src).unwrap();
        assert_eq!(find_class_decl_line(&sym_file, "MainWidget"), Some(3));
        assert_eq!(find_class_decl_line(&sym_file, "Callback"), Some(4));
        assert_eq!(find_class_decl_line(&sym_file, "Defaults"), Some(5));
        assert_eq!(find_class_decl_line(&sym_file, "CommentedOut"), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_truncated_and_version_mismatched_cache_recovers_cleanly_without_panic() {
        let _env_guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _scoped = ScopedCacheDir::new("corrupt");
        let root = make_temp_project("corrupt_repo");

        // 1. Cold build persists cache and maps it
        let idx1 = SourceIndex::open_or_build(&root);
        assert!(idx1.is_mmap_backed());
        let canonical = fs::canonicalize(&root).unwrap();
        let cache_path = cache_file_path_for_root(&canonical).unwrap();
        assert!(cache_path.is_file());
        assert!(
            idx1.resolve_symbol("BuyNowButton", None)
                .is_some_and(|l| l.path.ends_with("BuySection.kt") && l.line == 4)
        );
        drop(idx1);

        // 2. Corrupt body byte -> open_cached_only fails, open_or_build rebuilds cleanly
        let mut raw = fs::read(&cache_path).unwrap();
        let mid = raw.len() / 2;
        raw[mid] ^= 0xFF;
        fs::write(&cache_path, &raw).unwrap();
        assert!(SourceIndex::open_cached_only(&root).is_err());
        let recovered = SourceIndex::open_or_build(&root);
        assert!(recovered.is_mmap_backed());
        assert!(
            recovered
                .resolve_xml_by_id_direct("tv_title", None)
                .is_some_and(|l| l.line == 7)
        );
        drop(recovered);

        // 3. Version mismatch -> safely discarded and rebuilt
        let mut raw_ver = fs::read(&cache_path).unwrap();
        raw_ver[8..12].copy_from_slice(&99u32.to_le_bytes());
        fs::write(&cache_path, &raw_ver).unwrap();
        assert!(SourceIndex::open_cached_only(&root).is_err());
        let recovered_ver = SourceIndex::open_or_build(&root);
        assert!(recovered_ver.is_mmap_backed());
        drop(recovered_ver);

        // 4. Truncated cache -> safely discarded and rebuilt
        fs::write(&cache_path, b"AUISRC01short").unwrap();
        assert!(SourceIndex::open_cached_only(&root).is_err());
        let recovered_trunc = SourceIndex::open_or_build(&root);
        assert!(recovered_trunc.is_mmap_backed());
        assert!(
            recovered_trunc
                .resolve_xml_by_id_direct("vs_nav_me", None)
                .is_some()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn in_flight_deduplicates_10_concurrent_threads_and_lru_evicts_fifth_root() {
        let _env_guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _scoped = ScopedCacheDir::new("pool");

        let pool = Arc::new(SourceIndexPool::new(4));
        let roots: Vec<PathBuf> = (0..5)
            .map(|i| make_temp_project(&format!("lru_{i}")))
            .collect();

        // 10 threads concurrently request roots[0] -> loader must run EXACTLY once!
        let build_count = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(10));
        let mut handles = Vec::new();
        for _ in 0..10 {
            let pool_c = Arc::clone(&pool);
            let root_c = roots[0].clone();
            let count_c = Arc::clone(&build_count);
            let bar_c = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar_c.wait();
                pool_c.get_or_load_with(&root_c, |r| {
                    count_c.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(40));
                    Arc::new(SourceIndex::open_or_build(r))
                })
            }));
        }
        let results: Vec<Arc<SourceIndex>> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(
            build_count.load(Ordering::SeqCst),
            1,
            "10 concurrent requests for same root must execute build exactly once"
        );
        for other in &results[1..] {
            assert!(
                Arc::ptr_eq(&results[0], other),
                "all concurrent callers must share identical Arc<SourceIndex>"
            );
        }

        // Fill LRU with roots[1..=3] (total = 4), touch roots[0] so roots[1] becomes LRU,
        // then insert roots[4] -> roots[1] must be evicted and its watcher stopped!
        let idx1 = pool.get_or_load(&roots[1]);
        let _idx2 = pool.get_or_load(&roots[2]);
        let _idx3 = pool.get_or_load(&roots[3]);
        assert_eq!(pool.len(), 4);
        let _touch0 = pool.get_or_load(&roots[0]);
        let _idx4 = pool.get_or_load(&roots[4]);
        assert_eq!(pool.len(), 4);
        assert!(pool.contains(&roots[0]));
        assert!(!pool.contains(&roots[1]), "LRU root[1] must be evicted");
        assert!(pool.contains(&roots[4]));
        assert!(
            !idx1.is_watching(),
            "evicted index must cleanly stop its OS watcher"
        );

        pool.clear();
        for r in roots {
            let _ = fs::remove_dir_all(&r);
        }
    }

    #[test]
    fn freshness_dual_verification_uses_git_fast_path_and_dir_mtime_fallback() {
        let _env_guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _scoped = ScopedCacheDir::new("freshness");
        let root = make_temp_project("fresh_repo");

        // Create minimal fake `.git` metadata
        fs::create_dir_all(root.join(".git/refs/heads")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            root.join(".git/refs/heads/main"),
            "1111111111111111111111111111111111111111\n",
        )
        .unwrap();
        fs::write(root.join(".git/index"), b"DIRC0001").unwrap();

        let idx = SourceIndex::open_or_build(&root);
        let r1 = idx.verify_freshness();
        assert_eq!(r1.strategy, FreshnessStrategy::GitFastPath);
        assert_eq!(r1.changed_dirs, 0);

        // Advance git HEAD and add a new layout file -> triggers Layer 2 dir mtime scan
        std::thread::sleep(Duration::from_millis(20));
        fs::write(
            root.join(".git/refs/heads/main"),
            "2222222222222222222222222222222222222222\n",
        )
        .unwrap();
        fs::write(
            root.join("app/src/main/res/layout/newly_added.xml"),
            "<FrameLayout><TextView android:id=\"@+id/tv_fresh_added\" /></FrameLayout>\n",
        )
        .unwrap();

        let r2 = idx.verify_freshness();
        assert_eq!(r2.strategy, FreshnessStrategy::DirMtimeScan);
        assert!(r2.changed_dirs >= 1);
        assert!(r2.updated_files >= 1);
        assert!(
            idx.resolve_xml_by_id_direct("tv_fresh_added", None)
                .is_some_and(|l| l.path.ends_with("newly_added.xml") && l.line == 1)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_fsevents_incrementally_updates_create_modify_delete_and_stops_cleanly() {
        let _env_guard = CACHE_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _scoped = ScopedCacheDir::new("fsevents");
        let root = make_temp_project("fsevents_repo");

        let idx = SourceIndex::open_or_build(&root);
        assert!(idx.start_watching(), "macOS FSEvents watcher must start");
        assert!(idx.is_watching());
        // Let FSEvents kernel stream settle before issuing mutations
        std::thread::sleep(Duration::from_millis(120));

        let live_xml = root.join("app/src/main/res/layout/live_watch.xml");

        // 1. Create
        fs::write(
            &live_xml,
            "<LinearLayout>\n  <TextView android:id=\"@+id/tv_live_v1\" />\n</LinearLayout>\n",
        )
        .unwrap();
        let wait_until = |cond: &dyn Fn() -> bool| -> bool {
            let deadline = Instant::now() + Duration::from_secs(4);
            while Instant::now() < deadline {
                if cond() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            cond()
        };
        assert!(
            wait_until(&|| {
                idx.resolve_xml_by_id_direct("tv_live_v1", None)
                    .is_some_and(|l| l.line == 2)
            }),
            "FSEvents should index newly created XML ID"
        );

        // 2. Modify
        fs::write(
            &live_xml,
            "<LinearLayout>\n  <!-- moved -->\n  <TextView android:id=\"@+id/tv_live_v2\" />\n</LinearLayout>\n",
        )
        .unwrap();
        assert!(
            wait_until(&|| {
                idx.resolve_xml_by_id_direct("tv_live_v2", None)
                    .is_some_and(|l| l.line == 3)
                    && idx.resolve_xml_by_id_direct("tv_live_v1", None).is_none()
            }),
            "FSEvents should replace modified XML ID and drop removed ID"
        );

        // 3. Delete
        fs::remove_file(&live_xml).unwrap();
        assert!(
            wait_until(&|| idx.resolve_xml_by_id_direct("tv_live_v2", None).is_none()),
            "FSEvents should remove deleted XML file from index"
        );

        // 4. Stop watcher cleanly & verify no further updates after stop
        let gen_before_stop = idx.overlay_generation();
        idx.stop_watching();
        assert!(!idx.is_watching());
        fs::write(
            &live_xml,
            "<LinearLayout><TextView android:id=\"@+id/tv_after_stop\" /></LinearLayout>\n",
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(idx.overlay_generation(), gen_before_stop);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parallel_body_crc32_matches_single_threaded_reference_across_3mib() {
        let payload: Vec<u8> = (0usize..(3 * 1024 * 1024 + 137))
            .map(|i| ((i.wrapping_mul(31) ^ (i >> 7)) & 0xFF) as u8)
            .collect();
        assert_eq!(
            cache::compute_body_crc32(&payload),
            crc32fast::hash(&payload)
        );
    }
}
