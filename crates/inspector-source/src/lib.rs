mod config;
mod ide;
mod index;
mod resolve;

pub use config::{AdbFavoriteCommand, SourceConfig, validate_source_root};
pub use ide::{detect_default_ide, detect_installed_ides, open_in_ide};
pub use index::SourceIndex;
pub use resolve::{
    SourceLocation, is_framework_class, normalize_fqcn, resolve_class_fqcn, resolve_node_source,
};

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NodeKind, Rect, UiNode};
    use std::fs;
    use std::path::PathBuf;

    fn make_temp_project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aui_source_test_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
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

    fn base_node() -> UiNode {
        UiNode {
            node_id: 1,
            kind: NodeKind::XmlView,
            class_name: "android.widget.TextView".into(),
            simple_name: "TextView".into(),
            res_id_name: None,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect::default(),
            visible: true,
            properties: vec![],
            children: vec![],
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
            .resolve_node_source_with_ancestors(&aar_child, &[&node], None)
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

        let empty_dir = std::env::temp_dir().join(format!(
            "aui_empty_guard_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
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
        let dir = std::env::temp_dir().join(format!(
            "aui_theme_cfg_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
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
        // Duplicate filename Card.kt across two modules to verify module_hint disambiguation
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

        // 1. ComposeNode with compose_source resolves to exact line and prefers owner's module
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

        // 2. Missing compose_source falls back to Modifier.testTag(...) inside owner_fqcn file
        let mut c2 = base_node();
        c2.kind = NodeKind::ComposeNode;
        c2.res_id_name = Some("play_cta".into());
        let loc2 = idx
            .resolve_node_source(&c2, Some("com.demo.player.PlayerScreen"))
            .expect("compose testTag should resolve");
        assert!(loc2.path.ends_with("PlayerScreen.kt"));
        assert_eq!(loc2.line, 4);
        assert!(loc2.reason.contains("testTag(\"play_cta\")"));

        // 3. Missing compose_source and unmatched testTag falls back to non-framework owner class
        let mut c3 = base_node();
        c3.kind = NodeKind::ComposeNode;
        c3.res_id_name = Some("unmatched_tag".into());
        let loc3 = idx
            .resolve_node_source(&c3, Some("com.demo.player.PlayerFragment"))
            .expect("owner fallback should resolve");
        assert!(loc3.path.ends_with("PlayerFragment.kt"));
        assert_eq!(loc3.line, 2);

        // 4. Framework owner returns None and Compose resolution NEVER eagerly scans XML layouts
        assert!(
            idx.resolve_node_source(&c3, Some("androidx.activity.ComponentActivity"))
                .is_none()
        );
        assert!(!idx.is_xml_id_index_initialized());

        // 5. Lazy cross-file same-module .kt testTag index + Compose ancestor backtracking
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

        // Direct testTag in another .kt file resolves lazily and prefers owner's module (feature-player)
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

        // Leaf ComposeNode with neither compose_source nor testTag backtracks to Compose parent!
        let mut leaf_compose = base_node();
        leaf_compose.kind = NodeKind::ComposeNode;
        let loc_anc_compose = idx2
            .resolve_node_source_with_ancestors(
                &leaf_compose,
                &[&child_tag],
                Some("com.demo.player.PlayerFragment"),
            )
            .expect("should backtrack to Compose ancestor testTag");
        assert!(loc_anc_compose.path.ends_with("PlayerControls.kt"));
        assert!(loc_anc_compose.reason.contains("祖先"));

        // ComposeNode with no Compose ancestor match backtracks to outer ComposeView XML layout
        let mut compose_host = base_node();
        compose_host.kind = NodeKind::XmlView;
        compose_host.source_layout_res = Some("item_row".into());
        compose_host.res_id_name = Some("tv_row".into());
        let loc_outer_xml = idx2
            .resolve_node_source_with_ancestors(
                &leaf_compose,
                &[&compose_host],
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
        let dir = std::env::temp_dir().join(format!(
            "aui_source_parallel_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let primary_dir = dir.join("app/src/main/res/layout");
        let land_dir = dir.join("app/src/main/res/layout-land");
        fs::create_dir_all(&primary_dir).unwrap();
        fs::create_dir_all(&land_dir).unwrap();

        // Create 40 layout files (>= 32 threshold) to exercise multi-threaded build_xml_id_index_parallel
        for i in 0..40usize {
            fs::write(
                primary_dir.join(format!("screen_{i:02}.xml")),
                format!(
                    "<LinearLayout>\n  <!-- android:id=\"@+id/commented_{i:02}\" -->\n  <TextView android:id=\"@+id/item_{i:02}\" />\n</LinearLayout>\n"
                ),
            )
            .unwrap();
        }
        // Also put a competing layout-land file for item_00 to verify canonical layout/ still wins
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

        // Commented-out ID must not be indexed
        let mut commented = base_node();
        commented.res_id_name = Some("commented_12".into());
        assert!(idx.resolve_node_source(&commented, None).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
