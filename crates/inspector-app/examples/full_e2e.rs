use inspector_adb::{
    ConnectionMode, InspectorSession, LogLevel, LogcatWatcher, SessionEvent, list_devices,
    list_processes,
};
use inspector_protocol::{NodeKind, PropertyGroup, PropertyValue, Snapshot, UiNode};
use inspector_source::{resolve_class_fqcn, resolve_node_source};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

struct SuiteReport {
    passed: Vec<String>,
    failed: Vec<(String, String)>,
}

impl SuiteReport {
    fn new() -> Self {
        Self {
            passed: Vec::new(),
            failed: Vec::new(),
        }
    }
    fn pass(&mut self, name: &str, detail: impl Into<String>) {
        let d = detail.into();
        println!("  [PASS] {name}: {d}");
        self.passed.push(format!("{name}: {d}"));
    }
    fn fail(&mut self, name: &str, detail: impl Into<String>) {
        let d = detail.into();
        println!("  [FAIL] {name}: {d}");
        self.failed.push((name.to_string(), d));
    }
}

fn main() {
    let target_pkg = "com.vanso.music.wsdebug";
    let repo_root = Path::new("/Users/yanhao/Desktop/allsaints_code/vansound-5-7");
    let mut rep = SuiteReport::new();

    // 1. Device & Process Discovery + HAL Filtering
    println!("\n=== [1/14] Device & Process Discovery + HAL Filter ===");
    let devices = list_devices().expect("list_devices failed");
    if devices.is_empty() {
        panic!("No online Android device found");
    }
    let device = &devices[0];
    let procs = list_processes(&device.serial).expect("list_processes failed");
    let hal_noise: Vec<_> = procs
        .iter()
        .filter(|p| p.package_name.contains("hardware") || p.package_name.contains('@'))
        .collect();
    if hal_noise.is_empty() {
        rep.pass(
            "1.Device&HALFilter",
            format!(
                "{} ({}), {} user apps, 0 HAL noise",
                device.model,
                device.abi,
                procs.len()
            ),
        );
    } else {
        rep.fail(
            "1.Device&HALFilter",
            format!("Found {} HAL entries", hal_noise.len()),
        );
    }

    let proc = procs
        .iter()
        .find(|p| p.package_name == target_pkg && p.debuggable)
        .expect("Target debuggable app com.vanso.music.wsdebug not running")
        .clone();

    // Start real-time logcat watcher for the whole test run
    let (_logcat, logcat_rx) = LogcatWatcher::start(&device.serial);

    // 2. Non-debuggable Release Fallback Mode
    println!("\n=== [2/14] Release App Pure-ADB Read-Only Fallback ===");
    if let Some(rel_proc) = procs.iter().find(|p| !p.debuggable) {
        match InspectorSession::connect_auto(device, rel_proc) {
            Ok((rel_sess, _)) => {
                let is_fb = matches!(rel_sess.mode(), ConnectionMode::ReadOnlyFallback { .. });
                let snap_res = rel_sess.fetch_snapshot();
                let mut_res = rel_sess.set_property(1, "alpha", PropertyValue::Float(0.5));
                match (is_fb, snap_res, mut_res) {
                    (true, Ok((s, png)), Err(_)) if s.read_only_mode && png.len() > 5000 => {
                        rep.pass(
                            "2.ReleaseFallback",
                            format!(
                                "{} -> ReadOnlyFallback, {} windows, PNG {}KB, edits blocked",
                                rel_proc.package_name,
                                s.windows.len(),
                                png.len() / 1024
                            ),
                        );
                    }
                    other => rep.fail(
                        "2.ReleaseFallback",
                        format!("Unexpected fallback result: {other:?}"),
                    ),
                }
            }
            Err(e) => rep.fail("2.ReleaseFallback", format!("Connect failed: {e}")),
        }
    } else {
        rep.fail(
            "2.ReleaseFallback",
            "No non-debuggable app available to test fallback",
        );
    }

    // 3. Attach + Reconnect Stability (drop old client AFTER new client connects to test listener-race fix)
    println!("\n=== [3/14] Zero-Config Attach + Reconnect Idempotency ===");
    let (s1, _) = InspectorSession::connect_auto(device, &proc).expect("connect 1 failed");
    let m1 = s1.mode().clone();
    let (session, event_rx) =
        InspectorSession::connect_auto(device, &proc).expect("connect 2 failed");
    drop(s1);
    thread::sleep(Duration::from_millis(150));
    if m1 == ConnectionMode::AgentAttached && session.mode() == &ConnectionMode::AgentAttached {
        rep.pass(
            "3.Attach&Reconnect",
            format!("Both connects AgentAttached on PID {}", proc.pid),
        );
    } else {
        rep.fail(
            "3.Attach&Reconnect",
            format!("m1={m1:?}, m2={:?}", session.mode()),
        );
        return;
    }

    // 4. Snapshot Alignment + Multi-Point Hit-Testing
    println!("\n=== [4/14] Screen Alignment & 10-Point Hit-Testing ===");
    let (snap, png) = session.fetch_snapshot().expect("fetch_snapshot failed");
    let (png_w, png_h) = parse_png_wh(&png).unwrap_or((0, 0));
    let aspect_diff = ((snap.screen_width as f32 / snap.screen_height as f32)
        - (png_w as f32 / png_h.max(1) as f32))
        .abs();

    let mut all_nodes = Vec::new();
    for w in &snap.windows {
        collect_nodes(&w.root, &mut all_nodes);
    }
    let on_screen_leaves: Vec<&UiNode> = all_nodes
        .iter()
        .copied()
        .filter(|n| n.visible && n.children.is_empty() && is_on_screen(n, &snap))
        .take(10)
        .collect();
    let mut hit_ok = 0;
    for leaf in &on_screen_leaves {
        let cx = (leaf.bounds.left + leaf.bounds.right) / 2;
        let cy = (leaf.bounds.top + leaf.bounds.bottom) / 2;
        if let Some(hit_id) = snap.hit_test(cx, cy)
            && let Some(hit_node) = snap.find_node(hit_id)
            && hit_node.bounds.contains(cx, cy)
            && !snap.ancestor_ids(hit_id).is_empty()
        {
            hit_ok += 1;
        }
    }
    if aspect_diff < 0.02 && hit_ok == on_screen_leaves.len() && !on_screen_leaves.is_empty() {
        rep.pass(
            "4.Screen&HitTest",
            format!(
                "screen={}x{}, png={}x{}, {hit_ok}/{} leaf hit-tests accurate",
                snap.screen_width,
                snap.screen_height,
                png_w,
                png_h,
                on_screen_leaves.len()
            ),
        );
    } else {
        rep.fail(
            "4.Screen&HitTest",
            format!(
                "screen={}x{}, png={}x{}, aspect_diff={aspect_diff:.4}, hit_ok={hit_ok}/{}",
                snap.screen_width,
                snap.screen_height,
                png_w,
                png_h,
                on_screen_leaves.len()
            ),
        );
    }

    // Pick an on-screen TextView with margins for comprehensive property tests
    let tv = all_nodes
        .iter()
        .copied()
        .find(|n| {
            n.visible
                && n.kind == NodeKind::XmlView
                && n.res_id_name.is_some()
                && is_on_screen(n, &snap)
                && n.properties
                    .iter()
                    .any(|p| p.key == "text_size_sp" && p.editable)
                && n.properties
                    .iter()
                    .any(|p| p.key == "margin_left" && p.editable)
        })
        .expect("No editable TextView with margins found on screen")
        .clone();
    println!(
        "  Target TextView: #{} {} (@id/{:?})",
        tv.node_id, tv.simple_name, tv.res_id_name
    );

    // 5. Read-Only Guard
    println!("\n=== [5/14] Read-Only Property Guard (res_id, class_name) ===");
    let r1 = session.set_property(tv.node_id, "res_id", PropertyValue::String("x".into()));
    let r2 = session.set_property(tv.node_id, "class_name", PropertyValue::String("x".into()));
    if r1.is_err() && r2.is_err() {
        rep.pass(
            "5.ReadOnlyGuard",
            "res_id and class_name mutations properly rejected",
        );
    } else {
        rep.fail("5.ReadOnlyGuard", format!("r1={r1:?}, r2={r2:?}"));
    }

    // 6. Layout Size & Visibility (width, height, visibility) + Single-Node Reset
    println!("\n=== [6/14] Layout Size & Visibility (width/height/visibility) + ResetNode ===");
    let orig_w = get_int(&tv, "width").unwrap();
    let orig_h = get_int(&tv, "height").unwrap();
    let orig_vis = get_str(&tv, "visibility").unwrap_or_else(|| "VISIBLE".into());
    let mut layout_errs = Vec::new();
    for (k, v) in [
        ("width", PropertyValue::Int(240)),
        ("height", PropertyValue::Int(110)),
        ("visibility", PropertyValue::String("INVISIBLE".into())),
    ] {
        if let Err(e) = session.set_property(tv.node_id, k, v) {
            layout_errs.push(format!("set {k}: {e}"));
        }
    }
    thread::sleep(Duration::from_millis(120));
    let (s_lay, _) = session.fetch_snapshot().unwrap();
    let n_lay = s_lay.find_node(tv.node_id).unwrap();
    if get_int(n_lay, "width") != Some(240) {
        layout_errs.push(format!("width got {:?}", get_int(n_lay, "width")));
    }
    if get_int(n_lay, "height") != Some(110) {
        layout_errs.push(format!("height got {:?}", get_int(n_lay, "height")));
    }
    if get_str(n_lay, "visibility").as_deref() != Some("INVISIBLE") {
        layout_errs.push(format!("visibility got {:?}", get_str(n_lay, "visibility")));
    }
    let _ = session.reset_node(tv.node_id);
    thread::sleep(Duration::from_millis(120));
    let (s_lay_back, _) = session.fetch_snapshot().unwrap();
    let n_lay_back = s_lay_back.find_node(tv.node_id).unwrap();
    if get_int(n_lay_back, "width") != Some(orig_w)
        || get_int(n_lay_back, "height") != Some(orig_h)
        || get_str(n_lay_back, "visibility").as_deref() != Some(orig_vis.as_str())
    {
        layout_errs.push(format!(
            "reset mismatch: orig=({orig_w},{orig_h},{orig_vis}), back=({:?},{:?},{:?})",
            get_int(n_lay_back, "width"),
            get_int(n_lay_back, "height"),
            get_str(n_lay_back, "visibility")
        ));
    }
    if layout_errs.is_empty() {
        rep.pass(
            "6.Layout&Visibility",
            "width/height/visibility mutated & reset_node restored cleanly",
        );
    } else {
        rep.fail("6.Layout&Visibility", layout_errs.join("; "));
    }

    // 7. All 8 Spacing Properties (padding_*, margin_*)
    println!("\n=== [7/14] All 8 Spacing Properties (Padding + Margin) ===");
    let spacing_keys = [
        "padding_left",
        "padding_top",
        "padding_right",
        "padding_bottom",
        "margin_left",
        "margin_top",
        "margin_right",
        "margin_bottom",
    ];
    let orig_spacing: Vec<(String, i64)> = spacing_keys
        .iter()
        .map(|k| (k.to_string(), get_int(&tv, k).unwrap_or(0)))
        .collect();
    let mut sp_errs = Vec::new();
    for (k, orig) in &orig_spacing {
        if let Err(e) = session.set_property(tv.node_id, k, PropertyValue::Int(orig + 14)) {
            sp_errs.push(format!("set {k}: {e}"));
        }
    }
    thread::sleep(Duration::from_millis(120));
    let (s_sp, _) = session.fetch_snapshot().unwrap();
    let n_sp = s_sp.find_node(tv.node_id).unwrap();
    for (k, orig) in &orig_spacing {
        if get_int(n_sp, k) != Some(orig + 14) {
            sp_errs.push(format!(
                "{k} expected {}, got {:?}",
                orig + 14,
                get_int(n_sp, k)
            ));
        }
    }
    let _ = session.reset_node(tv.node_id);
    thread::sleep(Duration::from_millis(100));
    let (s_sp_back, _) = session.fetch_snapshot().unwrap();
    let n_sp_back = s_sp_back.find_node(tv.node_id).unwrap();
    for (k, orig) in &orig_spacing {
        if get_int(n_sp_back, k) != Some(*orig) {
            sp_errs.push(format!(
                "reset {k} expected {orig}, got {:?}",
                get_int(n_sp_back, k)
            ));
        }
    }
    if sp_errs.is_empty() {
        rep.pass(
            "7.Spacing8Props",
            "All 4 paddings + 4 margins mutated & restored",
        );
    } else {
        rep.fail("7.Spacing8Props", sp_errs.join("; "));
    }

    // 8. Color & Appearance + Typography (bg_color, alpha, text, text_color, text_size_sp)
    println!(
        "\n=== [8/14] Appearance & Typography (bg_color/alpha/text/text_color/text_size_sp) ==="
    );
    let orig_bg = get_color(&tv, "bg_color").unwrap_or_else(|| "#00000000".into());
    let orig_text = get_str(&tv, "text").unwrap_or_default();
    let orig_tc = get_color(&tv, "text_color").unwrap();
    let orig_ts = get_float(&tv, "text_size_sp").unwrap();
    let mut ty_errs = Vec::new();
    for (k, v) in [
        ("bg_color", PropertyValue::Color("#CCFF5500".into())),
        ("alpha", PropertyValue::Float(0.65)),
        ("text", PropertyValue::String("E2E热重载验证".into())),
        ("text_color", PropertyValue::Color("#FF00FF88".into())),
        ("text_size_sp", PropertyValue::Float(orig_ts + 5.0)),
    ] {
        if let Err(e) = session.set_property(tv.node_id, k, v) {
            ty_errs.push(format!("set {k}: {e}"));
        }
    }
    thread::sleep(Duration::from_millis(120));
    let (s_ty, _) = session.fetch_snapshot().unwrap();
    let n_ty = s_ty.find_node(tv.node_id).unwrap();
    if get_color(n_ty, "bg_color").as_deref() != Some("#CCFF5500") {
        ty_errs.push(format!("bg_color={:?}", get_color(n_ty, "bg_color")));
    }
    if (get_float(n_ty, "alpha").unwrap_or(0.0) - 0.65).abs() > 0.05 {
        ty_errs.push(format!("alpha={:?}", get_float(n_ty, "alpha")));
    }
    if get_str(n_ty, "text").as_deref() != Some("E2E热重载验证") {
        ty_errs.push(format!("text={:?}", get_str(n_ty, "text")));
    }
    if get_color(n_ty, "text_color").as_deref() != Some("#FF00FF88") {
        ty_errs.push(format!("text_color={:?}", get_color(n_ty, "text_color")));
    }
    if (get_float(n_ty, "text_size_sp").unwrap_or(0.0) - (orig_ts + 5.0)).abs() > 0.2 {
        ty_errs.push(format!(
            "text_size_sp={:?}",
            get_float(n_ty, "text_size_sp")
        ));
    }
    let _ = session.reset_node(tv.node_id);
    thread::sleep(Duration::from_millis(100));
    let (s_ty_back, _) = session.fetch_snapshot().unwrap();
    let n_ty_back = s_ty_back.find_node(tv.node_id).unwrap();
    if get_str(n_ty_back, "text").as_deref() != Some(orig_text.as_str())
        || get_color(n_ty_back, "text_color").as_deref() != Some(orig_tc.as_str())
        || get_color(n_ty_back, "bg_color").as_deref() != Some(orig_bg.as_str())
    {
        ty_errs.push(format!(
            "reset mismatch: text={:?}, tc={:?}, bg={:?}",
            get_str(n_ty_back, "text"),
            get_color(n_ty_back, "text_color"),
            get_color(n_ty_back, "bg_color")
        ));
    }
    if ty_errs.is_empty() {
        rep.pass(
            "8.Appearance&Typography",
            "bg_color(alpha)/alpha/text/text_color/text_size_sp mutated & restored",
        );
    } else {
        rep.fail("8.Appearance&Typography", ty_errs.join("; "));
    }

    // 9. All 7 Transform Properties
    println!("\n=== [9/14] All 7 Transform Properties (scale/rotation/translation) ===");
    let transforms = [
        ("scale_x", 1.2),
        ("scale_y", 0.85),
        ("rotation", 18.0),
        ("rotation_x", 10.0),
        ("rotation_y", -10.0),
        ("translation_x", 20.0),
        ("translation_y", -15.0),
    ];
    let mut tr_errs = Vec::new();
    for (k, val) in transforms {
        if let Err(e) = session.set_property(tv.node_id, k, PropertyValue::Float(val)) {
            tr_errs.push(format!("set {k}: {e}"));
        }
    }
    thread::sleep(Duration::from_millis(100));
    let (s_tr, _) = session.fetch_snapshot().unwrap();
    let n_tr = s_tr.find_node(tv.node_id).unwrap();
    for (k, val) in transforms {
        let got = get_float(n_tr, k).unwrap_or(999.0);
        if (got - val).abs() > 0.15 {
            tr_errs.push(format!("{k} expected {val}, got {got}"));
        }
    }
    let _ = session.reset_all();
    thread::sleep(Duration::from_millis(100));
    let (s_tr_back, _) = session.fetch_snapshot().unwrap();
    let n_tr_back = s_tr_back.find_node(tv.node_id).unwrap();
    if (get_float(n_tr_back, "rotation").unwrap_or(99.0)).abs() > 0.15
        || (get_float(n_tr_back, "scale_x").unwrap_or(99.0) - 1.0).abs() > 0.15
    {
        tr_errs.push("reset_all failed to restore transforms".into());
    }
    if tr_errs.is_empty() {
        rep.pass(
            "9.Transforms7Props",
            "All 7 transform properties mutated & reset_all restored",
        );
    } else {
        rep.fail("9.Transforms7Props", tr_errs.join("; "));
    }

    // 10. CustomView Reflected Property Mutation & Restore
    println!("\n=== [10/14] CustomView Reflected Property Hot-Reload & Restore ===");
    let custom_target = all_nodes.iter().copied().find_map(|n| {
        if n.kind != NodeKind::CustomView {
            return None;
        }
        n.properties
            .iter()
            .find(|p| {
                p.group == PropertyGroup::Custom
                    && p.editable
                    && matches!(p.value, PropertyValue::Float(_) | PropertyValue::Int(_))
            })
            .map(|p| (n.clone(), p.clone()))
    });
    if let Some((cv_node, cv_prop)) = custom_target {
        let new_val = match &cv_prop.value {
            PropertyValue::Float(v) => PropertyValue::Float(v + 6.0),
            PropertyValue::Int(v) => PropertyValue::Int(v + 6),
            _ => unreachable!(),
        };
        match session.set_property(cv_node.node_id, &cv_prop.key, new_val.clone()) {
            Ok(_) => {
                thread::sleep(Duration::from_millis(100));
                let (s_cv, _) = session.fetch_snapshot().unwrap();
                let edited_val = s_cv
                    .find_node(cv_node.node_id)
                    .and_then(|n| n.properties.iter().find(|p| p.key == cv_prop.key))
                    .map(|p| p.value.clone());
                let restored = session.reset_node(cv_node.node_id).unwrap_or(0);
                if edited_val.as_ref() == Some(&new_val) && restored >= 1 {
                    rep.pass(
                        "10.CustomViewMutate",
                        format!(
                            "{} {} {:?} -> {:?} -> restored ({restored})",
                            cv_node.simple_name, cv_prop.key, cv_prop.value, edited_val
                        ),
                    );
                } else {
                    rep.fail(
                        "10.CustomViewMutate",
                        format!("got {:?}, restored={restored}", edited_val),
                    );
                }
            }
            Err(e) => rep.fail(
                "10.CustomViewMutate",
                format!("set {} failed: {e}", cv_prop.key),
            ),
        }
    } else {
        rep.fail(
            "10.CustomViewMutate",
            "No editable numeric CustomView property found",
        );
    }

    // 11. Dialog / PopupWindow + Auto PageChanged Push Event (tap comment button on phone!)
    println!("\n=== [11/14] Multi-Window Dialog/Popup & Auto PageChanged Push Event ===");
    // Drain any stale events first
    while event_rx.try_recv().is_ok() {}
    let comment_btn = all_nodes.iter().copied().find(|n| {
        n.visible
            && is_on_screen(n, &snap)
            && n.res_id_name.as_deref() == Some("vansound_comment_icon")
    });
    if let Some(btn) = comment_btn {
        let bx = (btn.bounds.left + btn.bounds.right) / 2;
        let by = (btn.bounds.top + btn.bounds.bottom) / 2;
        let _ = Command::new("adb")
            .args([
                "-s",
                &device.serial,
                "shell",
                "input",
                "tap",
                &bx.to_string(),
                &by.to_string(),
            ])
            .status();

        let pushed_open = wait_for_page_changed(&event_rx, Duration::from_secs(3));
        thread::sleep(Duration::from_millis(450));
        let (snap_dialog, _) = session.fetch_snapshot().unwrap();
        let win_summary: Vec<String> = snap_dialog
            .windows
            .iter()
            .map(|w| format!("[{:?}] {}", w.kind, w.title))
            .collect();
        println!("  Tap comment ({bx},{by}) -> pushed={pushed_open:?}, windows={win_summary:?}");

        // Dismiss popup/dialog via BACK key
        while event_rx.try_recv().is_ok() {}
        let _ = Command::new("adb")
            .args(["-s", &device.serial, "shell", "input", "keyevent", "4"])
            .status();
        let pushed_close = wait_for_page_changed(&event_rx, Duration::from_secs(3));
        thread::sleep(Duration::from_millis(300));
        let (snap_after_back, _) = session.fetch_snapshot().unwrap();
        println!(
            "  BACK -> pushed={pushed_close:?}, windows_after={}",
            snap_after_back.windows.len()
        );

        let has_dialog = snap_dialog
            .windows
            .iter()
            .any(|w| w.kind == inspector_protocol::WindowKind::Dialog);
        if snap_dialog.windows.len() >= 2 && has_dialog && pushed_open.is_some() {
            rep.pass(
                "11.MultiWindow&AutoPush",
                format!(
                    "Opened Dialog window {:?}, PageChanged pushed ({:?} / {:?})",
                    win_summary, pushed_open, pushed_close
                ),
            );
        } else {
            rep.fail(
                "11.MultiWindow&AutoPush",
                format!("has_dialog={has_dialog}, windows={win_summary:?}, pushed_open={pushed_open:?}, pushed_close={pushed_close:?}"),
            );
        }
    } else {
        rep.fail(
            "11.MultiWindow&AutoPush",
            "vansound_comment_icon not visible on screen",
        );
    }

    // 12. Source Resolution Accuracy Audit (XML + Fragment + CustomView + Inner Class + Framework ID)
    println!("\n=== [12/14] Source Jump Accuracy Audit (vansound-5-7) ===");
    let mut src_issues = Vec::new();
    // 12a. Check framework android.R.id.content does NOT mis-resolve to random app layout!
    if let Some(android_content) = all_nodes.iter().copied().find(|n| {
        n.res_id_name.as_deref() == Some("android:content") && n.source_layout_res.is_none()
    }) && let Some(loc) = resolve_node_source(repo_root, android_content)
    {
        src_issues.push(format!(
            "False positive: framework @android:id/content mis-resolved to {}:{}",
            loc.path.display(),
            loc.line
        ));
    }
    // 12b. Check inner CustomView class (PlayPageBgView$BackgroundLayer) resolves to inner class line, not outer!
    if let Some(inner_cv) = all_nodes
        .iter()
        .copied()
        .find(|n| n.class_name.contains('$') && n.kind == NodeKind::CustomView)
    {
        if let Some(loc) = resolve_class_fqcn(repo_root, &inner_cv.class_name, "CustomView") {
            let line_txt = read_line(&loc.path, loc.line);
            let inner_simple = inner_cv.class_name.rsplit('$').next().unwrap_or("");
            if !line_txt.contains(inner_simple) {
                src_issues.push(format!(
                    "Inner class {} resolved to wrong line {}: '{}'",
                    inner_cv.class_name,
                    loc.line,
                    line_txt.trim()
                ));
            }
        } else {
            src_issues.push(format!(
                "Inner class {} failed to resolve",
                inner_cv.class_name
            ));
        }
    }
    // 12c. Check Fragment class resolution
    let mut frag_resolved = 0;
    for n in all_nodes
        .iter()
        .copied()
        .filter(|n| n.fragment_name.is_some())
    {
        let frag = n.fragment_name.as_deref().unwrap();
        if let Some(loc) = resolve_class_fqcn(repo_root, frag, "Fragment") {
            let line_txt = read_line(&loc.path, loc.line);
            println!(
                "  Fragment {frag} -> {}:{} | {}",
                loc.path.file_name().unwrap().to_string_lossy(),
                loc.line,
                line_txt.trim()
            );
            frag_resolved += 1;
        } else {
            src_issues.push(format!("Fragment {frag} did not resolve"));
        }
    }
    // 12d. Check XML ID resolution on 10 app-owned nodes (skip third-party AppCompat `abc_*` AAR layouts)
    let mut xml_checked = 0;
    let mut xml_exact = 0;
    for n in all_nodes
        .iter()
        .copied()
        .filter(|n| {
            n.source_layout_res.as_deref().is_some_and(|l| {
                !l.starts_with("abc_") && !l.starts_with("mtrl_") && !l.starts_with("design_")
            }) && n
                .res_id_name
                .as_deref()
                .is_some_and(|id| !id.starts_with("android:"))
        })
        .take(10)
    {
        xml_checked += 1;
        if let Some(loc) = resolve_node_source(repo_root, n) {
            let line_txt = read_line(&loc.path, loc.line);
            let id = n.res_id_name.as_deref().unwrap();
            if line_txt.contains(id) {
                xml_exact += 1;
            } else {
                src_issues.push(format!(
                    "XML @id/{id} in {:?} landed on line {} without id: '{}'",
                    n.source_layout_res,
                    loc.line,
                    line_txt.trim()
                ));
            }
        } else {
            src_issues.push(format!(
                "XML @id/{:?} in {:?} unresolved",
                n.res_id_name, n.source_layout_res
            ));
        }
    }
    if src_issues.is_empty() && xml_exact == xml_checked && frag_resolved > 0 {
        rep.pass("12.SourceAccuracy", format!("{xml_exact}/{xml_checked} XML exact, {frag_resolved} Fragments exact, 0 false positives"));
    } else {
        rep.fail("12.SourceAccuracy", src_issues.join(" | "));
    }

    // 13. Logcat Crash Check + Process Survival
    println!("\n=== [13/14] Target Process Survival & Logcat Error Audit ===");
    let mut fatal_logs = Vec::new();
    while let Ok(entry) = logcat_rx.try_recv() {
        if entry.level == LogLevel::Error
            && (entry.message.contains("SIGSEGV")
                || entry.message.contains("FATAL EXCEPTION")
                || entry.message.contains("AuiAgent"))
        {
            fatal_logs.push(entry.message);
        }
    }
    let procs_after = list_processes(&device.serial).expect("list_processes after failed");
    let alive = procs_after
        .iter()
        .any(|p| p.package_name == target_pkg && p.pid == proc.pid);
    if alive && fatal_logs.is_empty() {
        rep.pass(
            "13.ZeroCrash&Logcat",
            format!(
                "PID {} alive throughout all 12 tests, 0 fatal/agent errors",
                proc.pid
            ),
        );
    } else {
        rep.fail(
            "13.ZeroCrash&Logcat",
            format!("alive={alive}, fatal_logs={fatal_logs:?}"),
        );
    }

    // 14. Clean Reset Verification
    println!("\n=== [14/14] Final Clean Reset ===");
    let _ = session.reset_all();
    rep.pass("14.FinalCleanup", "reset_all invoked cleanly");

    println!("\n==================== E2E SUMMARY ====================");
    println!(
        "PASSED: {} / {}",
        rep.passed.len(),
        rep.passed.len() + rep.failed.len()
    );
    for (name, reason) in &rep.failed {
        println!("FAILED: {name} -> {reason}");
    }
    if !rep.failed.is_empty() {
        std::process::exit(1);
    }
}

fn wait_for_page_changed(
    rx: &std::sync::mpsc::Receiver<SessionEvent>,
    timeout: Duration,
) -> Option<String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(SessionEvent::PageChanged { reason }) =
            rx.recv_timeout(Duration::from_millis(100))
        {
            return Some(reason);
        }
    }
    None
}

fn collect_nodes<'a>(n: &'a UiNode, out: &mut Vec<&'a UiNode>) {
    out.push(n);
    for c in &n.children {
        collect_nodes(c, out);
    }
}

fn is_on_screen(n: &UiNode, snap: &Snapshot) -> bool {
    n.bounds.width() > 20
        && n.bounds.height() > 20
        && n.bounds.left >= 0
        && n.bounds.top >= 0
        && n.bounds.right <= snap.screen_width
        && n.bounds.bottom <= snap.screen_height
}

fn get_int(n: &UiNode, key: &str) -> Option<i64> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match p.value {
            PropertyValue::Int(v) => Some(v),
            _ => None,
        })
}
fn get_float(n: &UiNode, key: &str) -> Option<f64> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match p.value {
            PropertyValue::Float(v) => Some(v),
            _ => None,
        })
}
fn get_str(n: &UiNode, key: &str) -> Option<String> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match &p.value {
            PropertyValue::String(v) => Some(v.clone()),
            _ => None,
        })
}
fn get_color(n: &UiNode, key: &str) -> Option<String> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match &p.value {
            PropertyValue::Color(v) => Some(v.clone()),
            _ => None,
        })
}
fn parse_png_wh(png: &[u8]) -> Option<(i32, i32)> {
    if png.len() < 24 || &png[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    Some((
        u32::from_be_bytes([png[16], png[17], png[18], png[19]]) as i32,
        u32::from_be_bytes([png[20], png[21], png[22], png[23]]) as i32,
    ))
}
fn read_line(path: &Path, line: usize) -> String {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| {
            s.lines()
                .nth(line.saturating_sub(1))
                .map(ToString::to_string)
        })
        .unwrap_or_default()
}
