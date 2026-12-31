//! Real macOS GPUI Metal window verification for WP-09 `.cached()` render firewalls.
//!
//! Opens a live 1380x860 GPUI Metal window populated with a 500-node Android hierarchy and a real
//! NV12 IOSurface `CVPixelBuffer` (864x1920 JPEG decoded zero-copy), then drives:
//!   1. 20x canvas hover updates (`CanvasHoverState::hover_node_id`)
//!   2. 20x hierarchy tree hover updates (`CanvasHoverState::hover_node_id`)
//!   3. 10x color picker pixel samples (`CanvasHoverState::picked_color_hex`)
//!   4. 5x status-bar-only updates (`PanelMask::STATUS`)
//!
//! Asserts that during all hover and color-picker phases, `ToolbarPanel`, `PropertyPanel`, and
//! `StatusBarPanel` incur EXACTLY `0` renders, `0` Prepaint calls (`0.00 ms`), and `0` Paint calls
//! (`0.00 ms`), proving GPUI's `Entity::cached(StyleRefinement)` firewall is truly active.

use gpui::{AppContext as _, QuitMode};
use gpui_component::Root;
use image::{Rgb, RgbImage};
use inspector_app::platform;
use inspector_app::state::render_profiler::{
    PanelId, PanelRenderStats, reset_all_panel_stats, set_profiling_enabled,
    snapshot_all_panel_stats,
};
use inspector_app::state::screenshot::decode_screenshot_surface;
use inspector_app::state::{InspectorApp, PanelMask, StatusLevel};
use inspector_protocol::{
    NO_IDX, NodeBuildInput, NodeKind, PropertyGroup, PropertyItem, PropertyValue, Rect, Snapshot,
    SnapshotBuilder, WindowKind,
};
use std::sync::Arc;
use std::time::Duration;

fn build_500_node_snapshot() -> (Snapshot, Vec<u64>) {
    let mut node_ids = Vec::with_capacity(500);
    let mut next_id = 10u64;

    let mut b = SnapshotBuilder::new("com.example.inspectordemo", 4242, 1080, 2400, 3.0);
    let w = b.begin_window(
        1,
        WindowKind::Activity,
        "com.example.inspectordemo.MainActivity",
        Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        },
    );
    let decor = b.push_node(
        w,
        NO_IDX,
        0,
        NodeBuildInput {
            node_id: 1,
            kind: NodeKind::XmlView,
            class_name: "com.android.internal.policy.DecorView",
            simple_name: "DecorView",
            res_id_name: None,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
        },
        Vec::new(),
    );
    let content = b.push_node(
        w,
        decor,
        1,
        NodeBuildInput {
            node_id: 2,
            kind: NodeKind::XmlView,
            class_name: "androidx.appcompat.widget.ContentFrameLayout",
            simple_name: "ContentFrameLayout",
            res_id_name: Some("android:content"),
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
        },
        Vec::new(),
    );
    let root_container = b.push_node(
        w,
        content,
        2,
        NodeBuildInput {
            node_id: 3,
            kind: NodeKind::XmlView,
            class_name: "android.widget.FrameLayout",
            simple_name: "FrameLayout",
            res_id_name: Some("bench_root"),
            source_layout_res: Some("activity_bench"),
            fragment_name: Some("com.example.BenchFragment"),
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
        },
        Vec::new(),
    );

    for row in 0..124usize {
        let top = (row as i32) * 18;
        let bottom = (top + 16).min(2400);
        let container_id = next_id;
        next_id += 1;
        node_ids.push(container_id);
        let row_res = format!("row_{row}");
        let row_idx = b.push_node(
            w,
            root_container,
            3,
            NodeBuildInput {
                node_id: container_id,
                kind: NodeKind::XmlView,
                class_name: "android.widget.LinearLayout",
                simple_name: "LinearLayout",
                res_id_name: Some(&row_res),
                source_layout_res: Some("activity_bench"),
                fragment_name: None,
                compose_source: None,
                text_preview: None,
                content_desc: None,
                transparent_bg: false,
                bounds: Rect {
                    left: 0,
                    top,
                    right: 1080,
                    bottom,
                },
                visible: true,
            },
            Vec::new(),
        );
        for col in 0..3usize {
            let id = next_id;
            next_id += 1;
            node_ids.push(id);
            let left = (col as i32) * 340 + 16;
            let right = left + 310;
            let props = if id == 11 {
                vec![
                    PropertyItem {
                        key: "width".into(),
                        label: "Width (px)".into(),
                        group: PropertyGroup::Layout,
                        value: PropertyValue::Int(310),
                        editable: true,
                        readonly_reason: None,
                    },
                    PropertyItem {
                        key: "padding_left".into(),
                        label: "Padding Left".into(),
                        group: PropertyGroup::Spacing,
                        value: PropertyValue::Int(24),
                        editable: true,
                        readonly_reason: None,
                    },
                    PropertyItem {
                        key: "alpha".into(),
                        label: "Alpha".into(),
                        group: PropertyGroup::Appearance,
                        value: PropertyValue::Float(1.0),
                        editable: true,
                        readonly_reason: None,
                    },
                    PropertyItem {
                        key: "text".into(),
                        label: "Text".into(),
                        group: PropertyGroup::Typography,
                        value: PropertyValue::String("WP-09 Benchmark".into()),
                        editable: true,
                        readonly_reason: None,
                    },
                ]
            } else {
                Vec::new()
            };
            let cls = format!("com.example.widget.CellView{col}");
            let smp = format!("CellView{col}");
            let res_id = format!("cell_{row}_{col}");
            let txt = format!("Row {row} Col {col}");
            let c_idx = b.push_node(
                w,
                row_idx,
                4,
                NodeBuildInput {
                    node_id: id,
                    kind: match col {
                        1 => NodeKind::CustomView,
                        2 => NodeKind::ComposeNode,
                        _ => NodeKind::XmlView,
                    },
                    class_name: &cls,
                    simple_name: &smp,
                    res_id_name: Some(&res_id),
                    source_layout_res: Some("activity_bench"),
                    fragment_name: None,
                    compose_source: (col == 2).then_some("BenchScreen.kt:42"),
                    text_preview: Some(&txt),
                    content_desc: None,
                    transparent_bg: false,
                    bounds: Rect {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    visible: true,
                },
                props,
            );
            b.finish_node(c_idx);
        }
        b.finish_node(row_idx);
    }

    b.finish_node(root_container);
    b.finish_node(content);
    b.finish_node(decor);
    b.end_window(w);
    (b.build(), node_ids)
}

fn build_synthetic_nv12_surface() -> Arc<inspector_app::state::screenshot::ScreenshotSurface> {
    let mut img = RgbImage::new(864, 1920);
    for y in 0..1920u32 {
        for x in 0..864u32 {
            let px = match (x < 432, y < 960) {
                (true, true) => Rgb([220, 48, 48]),
                (false, true) => Rgb([48, 190, 88]),
                (true, false) => Rgb([52, 118, 232]),
                (false, false) => Rgb([240, 178, 42]),
            };
            img.put_pixel(x, y, px);
        }
    }
    let mut jpeg = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85);
    enc.encode_image(&img).expect("encode synthetic jpeg");
    decode_screenshot_surface(jpeg).expect("decode synthetic screenshot surface")
}

fn print_phase_table(
    phase: &str,
    before: &[PanelRenderStats; PanelId::COUNT],
    after: &[PanelRenderStats; PanelId::COUNT],
) {
    println!("\n=== {phase} ===");
    println!(
        "{:<22} {:>8} {:>10} {:>12} {:>10} {:>12}",
        "Panel", "Renders", "Prepaint#", "Prepaint(ms)", "Paint#", "Paint(ms)"
    );
    for panel in PanelId::ALL {
        let d = after[panel as usize].delta_since(before[panel as usize]);
        println!(
            "{:<22} {:>8} {:>10} {:>12.2} {:>10} {:>12.2}",
            panel.name(),
            d.renders,
            d.prepaint_calls,
            d.prepaint_ms(),
            d.paint_calls,
            d.paint_ms()
        );
    }
}

fn assert_zero_redraw(
    phase: &str,
    panel: PanelId,
    before: &[PanelRenderStats; PanelId::COUNT],
    after: &[PanelRenderStats; PanelId::COUNT],
) {
    let d = after[panel as usize].delta_since(before[panel as usize]);
    assert_eq!(
        d.renders,
        0,
        "[{phase}] {} unexpectedly re-rendered ({} times)",
        panel.name(),
        d.renders
    );
    assert_eq!(
        d.prepaint_calls,
        0,
        "[{phase}] {} unexpectedly ran Prepaint ({} calls, {:.2} ms)",
        panel.name(),
        d.prepaint_calls,
        d.prepaint_ms()
    );
    assert_eq!(
        d.paint_calls,
        0,
        "[{phase}] {} unexpectedly ran Paint ({} calls, {:.2} ms)",
        panel.name(),
        d.paint_calls,
        d.paint_ms()
    );
    assert_eq!(d.prepaint_ns, 0);
    assert_eq!(d.paint_ns, 0);
}

fn main() {
    set_profiling_enabled(true);
    reset_all_panel_stats();

    let (snap, node_ids) = build_500_node_snapshot();
    assert!(
        node_ids.len() >= 496,
        "expected ~500 nodes, got {}",
        node_ids.len()
    );
    let surface = build_synthetic_nv12_surface();
    let resident_mb = surface.resident_bytes() as f64 / (1024.0 * 1024.0);
    println!(
        "[WP-09 Verify] Synthetic workspace ready: nodes={}, surface_dims={:?}, resident={:.2} MB",
        node_ids.len() + 3,
        surface.dimensions(),
        resident_mb
    );

    let app = gpui_platform::application().with_quit_mode(QuitMode::Default);
    app.run(move |cx| {
        gpui_component::init(cx);
        let mut options = platform::main_window_options(cx);
        options.kind = gpui::WindowKind::PopUp;
        options.focus = false;
        let snap_for_win = snap.clone();
        let surf_for_win = surface.clone();
        let ids_for_win = node_ids.clone();

        let opening = cx.open_window(options, move |window, cx| {
            let app_view = cx.new(|cx| InspectorApp::new_offline(window, cx));
            app_view.update(cx, |this, cx| {
                this.install_synthetic_workspace(snap_for_win, Some(surf_for_win.clone()), window, cx);
                this.select_node(11, window, cx);
            });

            let root = cx.new(|cx| Root::new(app_view.clone(), window, cx));

            // Spawn real-frame verification driver on this live Metal window
            let hover_entity = app_view.read(cx).canvas_hover.clone();
            let app_for_driver = app_view.clone();
            let surf_for_picker = surf_for_win.clone();
            window.spawn(cx, async move |cx| {
                // Wait until initial Metal frames warm up all 5 `.cached()` panels and settle
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                for _ in 0..10 {
                    let s0 = snapshot_all_panel_stats();
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    let s1 = snapshot_all_panel_stats();
                    let all_warmed = [
                        PanelId::Toolbar,
                        PanelId::ScreenCanvas,
                        PanelId::HierarchyTree,
                        PanelId::Property,
                        PanelId::StatusBar,
                    ]
                    .iter()
                    .all(|&p| {
                        let st = s1[p as usize];
                        st.renders >= 1 && st.prepaint_calls >= 1 && st.paint_calls >= 1
                    });
                    let quiet = s0 == s1;
                    if all_warmed && quiet {
                        break;
                    }
                }

                let a11y_active = cx
                    .update(|window, _| window.is_a11y_active())
                    .unwrap_or(false);
                println!("[WP-09 Verify] window.is_a11y_active() = {a11y_active}");
                assert!(
                    !a11y_active,
                    "a11y must be inactive during Metal profiler check so .cached() is engaged"
                );

                let warmup = snapshot_all_panel_stats();
                for panel in [
                    PanelId::Toolbar,
                    PanelId::ScreenCanvas,
                    PanelId::HierarchyTree,
                    PanelId::Property,
                    PanelId::StatusBar,
                ] {
                    let s = warmup[panel as usize];
                    assert!(
                        s.renders >= 1 && s.prepaint_calls >= 1 && s.paint_calls >= 1,
                        "warm-up must have rendered and painted {}: got {:?}",
                        panel.name(),
                        s
                    );
                }

                // Phase 1: 20x Canvas Hover
                let before_canvas = snapshot_all_panel_stats();
                for &nid in ids_for_win.iter().take(20) {
                    let _ = cx.update(|_, cx| {
                        hover_entity.update(cx, |s, cx| {
                            s.hover_node_id = Some(nid);
                            cx.notify();
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let after_canvas = snapshot_all_panel_stats();
                print_phase_table("Phase 1: 20x Canvas Hover", &before_canvas, &after_canvas);
                let ov_delta = after_canvas[PanelId::CanvasHoverOverlay as usize]
                    .delta_since(before_canvas[PanelId::CanvasHoverOverlay as usize]);
                assert!(
                    ov_delta.renders >= 10 && ov_delta.paint_calls >= 10,
                    "CanvasHoverOverlay must actually draw during 20x canvas hover, got {:?}",
                    ov_delta
                );
                for panel in [
                    PanelId::Toolbar,
                    PanelId::HierarchyTree,
                    PanelId::Property,
                    PanelId::StatusBar,
                ] {
                    assert_zero_redraw("20x Canvas Hover", panel, &before_canvas, &after_canvas);
                }

                // Phase 2: 20x Tree Hover (both tree row highlight + canvas hover overlay)
                let before_tree = snapshot_all_panel_stats();
                for &nid in ids_for_win.iter().skip(20).take(20) {
                    let _ = cx.update(|_, cx| {
                        hover_entity.update(cx, |s, cx| {
                            s.hover_node_id = Some(nid);
                            cx.notify();
                        });
                        app_for_driver.update(cx, |this, cx| {
                            this.notify_panels(PanelMask::TREE, cx);
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let after_tree = snapshot_all_panel_stats();
                print_phase_table("Phase 2: 20x Tree Hover", &before_tree, &after_tree);
                let tree_delta = after_tree[PanelId::HierarchyTree as usize]
                    .delta_since(before_tree[PanelId::HierarchyTree as usize]);
                let ov_tree_delta = after_tree[PanelId::CanvasHoverOverlay as usize]
                    .delta_since(before_tree[PanelId::CanvasHoverOverlay as usize]);
                assert!(
                    tree_delta.renders >= 10 && tree_delta.paint_calls >= 10,
                    "HierarchyTreePanel must actually draw during 20x tree hover, got {:?}",
                    tree_delta
                );
                assert!(
                    ov_tree_delta.renders >= 10 && ov_tree_delta.paint_calls >= 10,
                    "CanvasHoverOverlay must actually draw during 20x tree hover, got {:?}",
                    ov_tree_delta
                );
                for panel in [PanelId::Toolbar, PanelId::Property, PanelId::StatusBar] {
                    assert_zero_redraw("20x Tree Hover", panel, &before_tree, &after_tree);
                }

                // Phase 3: 10x Color Picker Move
                let _ = cx.update(|_, cx| {
                    app_for_driver.update(cx, |this, cx| {
                        this.selection.color_picker_active = true;
                        this.canvas_hover.update(cx, |s, cx| {
                            s.color_picker_active = true;
                            cx.notify();
                        });
                        this.notify_panels(PanelMask::CANVAS, cx);
                    });
                });
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;

                let before_picker = snapshot_all_panel_stats();
                let sample_coords = [
                    (0.15f32, 0.15f32),
                    (0.85, 0.15),
                    (0.15, 0.85),
                    (0.85, 0.85),
                    (0.25, 0.25),
                    (0.75, 0.25),
                    (0.25, 0.75),
                    (0.75, 0.75),
                    (0.20, 0.20),
                    (0.80, 0.80),
                ];
                for (idx, (nx, ny)) in sample_coords.into_iter().enumerate() {
                    let hex = surf_for_picker
                        .sample_pixel_hex(nx, ny)
                        .unwrap_or_else(|| format!("#{:02X}8040", (idx * 25) as u8));
                    let _ = cx.update(|_, cx| {
                        hover_entity.update(cx, |s, cx| {
                            s.picked_color_hex = Some(hex);
                            cx.notify();
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let after_picker = snapshot_all_panel_stats();
                print_phase_table(
                    "Phase 3: 10x Color Picker Move",
                    &before_picker,
                    &after_picker,
                );
                let badge_delta = after_picker[PanelId::ColorReadoutBadge as usize]
                    .delta_since(before_picker[PanelId::ColorReadoutBadge as usize]);
                assert!(
                    badge_delta.renders >= 6 && badge_delta.paint_calls >= 6,
                    "ColorReadoutBadge must actually render during 10x color picker moves, got {:?}",
                    badge_delta
                );
                for panel in [
                    PanelId::Toolbar,
                    PanelId::HierarchyTree,
                    PanelId::Property,
                    PanelId::StatusBar,
                ] {
                    assert_zero_redraw(
                        "10x Color Picker Move",
                        panel,
                        &before_picker,
                        &after_picker,
                    );
                }

                // Phase 4: 5x StatusBar-only updates (simulating logcat/clipboard/status updates)
                let before_status = snapshot_all_panel_stats();
                for i in 1..=5 {
                    let _ = cx.update(|_, cx| {
                        app_for_driver.update(cx, |this, cx| {
                            this.status_log.unread_error_count = i;
                            this.set_status(StatusLevel::Info, format!("状态条隔离校验 #{i}"));
                            this.notify_panels(PanelMask::STATUS, cx);
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let after_status = snapshot_all_panel_stats();
                print_phase_table(
                    "Phase 4: 5x StatusBar-Only Updates",
                    &before_status,
                    &after_status,
                );
                let status_delta = after_status[PanelId::StatusBar as usize]
                    .delta_since(before_status[PanelId::StatusBar as usize]);
                assert!(
                    status_delta.renders >= 4 && status_delta.paint_calls >= 4,
                    "StatusBarPanel must render during status updates, got {:?}",
                    status_delta
                );
                for panel in [
                    PanelId::Toolbar,
                    PanelId::ScreenCanvas,
                    PanelId::HierarchyTree,
                    PanelId::Property,
                ] {
                    assert_zero_redraw(
                        "5x StatusBar-Only Updates",
                        panel,
                        &before_status,
                        &after_status,
                    );
                }

                println!("\n[WP-09 Verify] PASS: all .cached() render firewalls verified at exact 0.00 ms!");
                let _ = cx.update(|_, cx| cx.quit());
            })
            .detach();

            root
        });

        cx.spawn(async move |cx| {
            if let Err(err) = opening.await {
                eprintln!("[WP-09 Verify] failed to open window: {err:#}");
                cx.update(|cx| cx.quit());
                std::process::exit(1);
            }
        })
        .detach();
    });
}
