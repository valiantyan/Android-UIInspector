//! Parameterized real-device E2E verification suite for Android UI Inspector.
//!
//! Usage:
//!   cargo run -p inspector-app --example e2e -- [--pkg <package>] [--repo <android_repo>] [--tap-id <res_id>] [--quick]
//!
//! Environment fallbacks: `AUI_E2E_PKG`, `AUI_E2E_REPO`, `AUI_E2E_TAP_ID`.
//! Never mutates the user's host `config.json`.

use inspector_adb::{
    ConnectionMode, InspectorSession, ProcessInfo, SessionEvent, list_devices, list_processes,
    run_adb,
};
use inspector_protocol::{NodeKind, PropertyValue, Snapshot, UiNode};
use inspector_source::{SourceIndex, is_framework_class};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

struct Args {
    pkg: Option<String>,
    repo: Option<PathBuf>,
    tap_id: Option<String>,
    quick: bool,
}

impl Args {
    fn parse() -> Self {
        let mut pkg = std::env::var("AUI_E2E_PKG").ok().filter(|s| !s.is_empty());
        let mut repo = std::env::var("AUI_E2E_REPO")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut tap_id = std::env::var("AUI_E2E_TAP_ID")
            .ok()
            .filter(|s| !s.is_empty());
        let mut quick = false;

        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--pkg" => pkg = it.next(),
                "--repo" => repo = it.next().map(PathBuf::from),
                "--tap-id" => tap_id = it.next(),
                "--quick" => quick = true,
                other if !other.starts_with('-') && pkg.is_none() => pkg = Some(other.to_string()),
                other if !other.starts_with('-') && repo.is_none() => {
                    repo = Some(PathBuf::from(other))
                }
                _ => {}
            }
        }
        Self {
            pkg,
            repo,
            tap_id,
            quick,
        }
    }
}

fn main() {
    let args = Args::parse();
    println!("=== Android UI Inspector E2E ===");

    // 1. Device & Debug Process Discovery
    let devices = list_devices().expect("list_devices failed");
    let dev = devices
        .iter()
        .find(|d| d.is_online())
        .expect("No online ADB device connected")
        .clone();
    println!("[1] Device: {}", dev.display_label());

    let procs = list_processes(&dev.serial).expect("list_processes failed");
    let debug_procs: Vec<ProcessInfo> = procs.into_iter().filter(|p| p.debuggable).collect();
    assert!(
        !debug_procs.is_empty(),
        "No running debuggable app found on {}",
        dev.serial
    );
    let target = match &args.pkg {
        Some(pkg) => debug_procs
            .iter()
            .find(|p| p.package_name == *pkg)
            .unwrap_or_else(|| panic!("Debuggable process '{pkg}' not running"))
            .clone(),
        None => debug_procs[0].clone(),
    };
    println!(
        "[2] Target: {} (PID {}, user {})",
        target.package_name, target.pid, target.user_id
    );

    // 2. Zero-config JVMTI Attach + Probe Reuse
    let (session1, _rx1) = InspectorSession::connect_auto(&dev, &target).expect("connect #1");
    assert_eq!(
        *session1.mode(),
        ConnectionMode::AgentAttached,
        "Expected AgentAttached, got {:?}",
        session1.mode()
    );
    drop(session1);
    thread::sleep(Duration::from_millis(120));

    let (session, event_rx) = InspectorSession::connect_auto(&dev, &target).expect("connect #2");
    assert_eq!(
        *session.mode(),
        ConnectionMode::AgentAttached,
        "Reconnect probe reuse failed"
    );
    println!("[3] JVMTI attach + probe reuse verified");

    // 3. Snapshot Skeleton, Screenshot Format (JPEG or PNG), On-Demand Props, and Hit-Test
    let t_disc = Instant::now();
    let _ = list_devices().expect("perf list_devices");
    let _ = list_processes(&dev.serial).expect("perf list_processes");
    let disc_ms = t_disc.elapsed().as_secs_f64() * 1000.0;
    println!("[Perf] Discovery (devices + processes + track-jdwp): {disc_ms:.1}ms");
    assert!(
        disc_ms < 150.0,
        "Discovery SLO violated: {disc_ms:.1}ms >= 150.0ms"
    );

    let t_reuse = Instant::now();
    let (session_reuse, _) = InspectorSession::connect_auto(&dev, &target).expect("perf reuse");
    let reuse_ms = t_reuse.elapsed().as_secs_f64() * 1000.0;
    drop(session_reuse);
    println!("[Perf] Direct localabstract reconnect (zero adb forward): {reuse_ms:.1}ms");
    assert!(
        reuse_ms < 25.0,
        "Reconnect SLO violated: {reuse_ms:.1}ms >= 25.0ms"
    );

    let t_snap = Instant::now();
    let (snap, shot) = session.fetch_snapshot().expect("fetch_snapshot");
    let first_snap_ms = t_snap.elapsed().as_secs_f64() * 1000.0;
    assert!(!snap.windows.is_empty(), "Snapshot has 0 windows");
    assert!(
        is_valid_image(&shot),
        "Screenshot is neither valid JPEG nor PNG ({} bytes)",
        shot.len()
    );
    let mut nodes = Vec::new();
    for w in &snap.windows {
        collect_nodes(&w.root, &mut nodes);
    }
    assert!(
        nodes.iter().all(|n| n.properties.is_empty()),
        "Skeleton GetSnapshot should omit properties on all nodes when property_node_id is None"
    );
    println!(
        "[4] Skeleton Snapshot OK in {first_snap_ms:.1}ms: {} windows, {} nodes, screen {}x{} @{}x, shot={}KB",
        snap.windows.len(),
        nodes.len(),
        snap.screen_width,
        snap.screen_height,
        snap.density,
        shot.len() / 1024
    );

    let compose_nodes: Vec<&&UiNode> = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ComposeNode)
        .collect();
    if !compose_nodes.is_empty() {
        let named = compose_nodes
            .iter()
            .filter(|n| n.simple_name != "ComposeNode")
            .count();
        let with_text = compose_nodes
            .iter()
            .filter(|n| n.text_preview.is_some())
            .count();
        let with_tag = compose_nodes
            .iter()
            .filter(|n| n.res_id_name.is_some())
            .count();
        println!(
            "[4b] Compose nodes: total={}, named={}, with_text={}, with_test_tag={}",
            compose_nodes.len(),
            named,
            with_text,
            with_tag
        );
        for n in compose_nodes.iter().take(25) {
            println!(
                "     compose: {} id={:?} text={:?} src={:?}",
                n.simple_name, n.res_id_name, n.text_preview, n.compose_source
            );
        }
        assert!(
            named > 0,
            "All {} Compose nodes degraded to 'ComposeNode'",
            compose_nodes.len()
        );
    }

    // Check zero leaked `aui_` adb forward entries
    let fwd_out = String::from_utf8_lossy(
        &run_adb(&["-s", &dev.serial, "forward", "--list"]).unwrap_or_default(),
    )
    .to_string();
    assert!(
        !fwd_out.contains("aui_"),
        "Found leaked adb forward entries: {fwd_out}"
    );
    println!("[Perf] Zero leaked adb forward entries verified");

    // On-demand GetNodeProperties latency
    let t_props = Instant::now();
    let sample_props = session
        .fetch_node_properties(nodes[0].node_id)
        .expect("fetch_node_properties");
    let props_ms = t_props.elapsed().as_secs_f64() * 1000.0;
    assert!(
        !sample_props.is_empty(),
        "Expected non-empty node properties"
    );
    println!(
        "[Perf] On-demand GetNodeProperties: {props_ms:.1}ms ({} props)",
        sample_props.len()
    );
    assert!(
        props_ms < 25.0,
        "GetNodeProperties SLO violated: {props_ms:.1}ms >= 25.0ms"
    );

    // 20 consecutive skeleton snapshots WITHOUT screenshot (tree walk + FastJson + zlib)
    let mut tree_times = Vec::with_capacity(20);
    for _ in 0..20 {
        let t0 = Instant::now();
        let (s, _) = session
            .fetch_snapshot_with_options(None, false)
            .expect("bench tree snapshot");
        assert!(!s.windows.is_empty());
        tree_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    tree_times.sort_by(|a, b| a.total_cmp(b));
    let tree_p50 = tree_times[tree_times.len() / 2];
    let tree_p95 = tree_times[(tree_times.len() * 95 / 100).min(tree_times.len() - 1)];
    println!("[Perf] 20x GetSnapshot (NO screenshot): p50={tree_p50:.1}ms, p95={tree_p95:.1}ms");
    assert!(
        tree_p50 < 25.0,
        "GetSnapshot (no shot) p50 SLO violated: {tree_p50:.1}ms >= 25.0ms"
    );

    // 20 consecutive skeleton snapshots WITH pipelined PixelCopy+JPEG
    let mut snap_times = Vec::with_capacity(20);
    for _ in 0..20 {
        let t0 = Instant::now();
        let (s, _) = session.fetch_snapshot().expect("bench snapshot");
        assert!(!s.windows.is_empty());
        snap_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    snap_times.sort_by(|a, b| a.total_cmp(b));
    let p50 = snap_times[snap_times.len() / 2];
    let p95 = snap_times[(snap_times.len() * 95 / 100).min(snap_times.len() - 1)];
    println!("[Perf] 20x GetSnapshot (with PixelCopy+JPEG): p50={p50:.1}ms, p95={p95:.1}ms");
    assert!(
        p50 < 50.0 && p95 < 80.0,
        "GetSnapshot (with shot) SLO violated: p50={p50:.1}ms (limit 50), p95={p95:.1}ms (limit 80)"
    );

    let pick_target = nodes
        .iter()
        .find(|n| is_on_screen(n, &snap) && n.res_id_name.is_some() && n.children.is_empty())
        .or_else(|| nodes.iter().find(|n| is_on_screen(n, &snap)))
        .expect("No visible on-screen node found");
    let cx = (pick_target.bounds.left + pick_target.bounds.right) / 2;
    let cy = (pick_target.bounds.top + pick_target.bounds.bottom) / 2;
    assert!(
        snap.hit_test(cx, cy).is_some(),
        "hit_test({cx}, {cy}) returned None"
    );
    println!("[5] Hit-test verified at ({cx}, {cy})");

    // 4. Read-only Guard (`res_id`)
    let ro_err = session.set_property(
        pick_target.node_id,
        "res_id",
        PropertyValue::String("hacked".into()),
    );
    assert!(ro_err.is_err(), "res_id must reject edits");
    println!("[6] Read-only guard verified");

    // 4b. Network Capture Control & History RPC
    session
        .set_network_capture(true)
        .expect("set_network_capture(true) failed");
    let t_net = Instant::now();
    let (net_history, capturing) = session
        .fetch_network_history()
        .expect("fetch_network_history failed");
    let net_ms = t_net.elapsed().as_secs_f64() * 1000.0;
    assert!(capturing, "Expected network capture to be enabled");
    let completed_with_body = net_history
        .iter()
        .filter(|r| r.response_body.as_ref().is_some_and(|b| !b.is_empty()))
        .count();
    println!(
        "[6b] Network RPC OK in {net_ms:.1}ms: capturing={capturing}, buffered_records={}, with_text_body={completed_with_body}",
        net_history.len()
    );
    if let Some(first) = net_history
        .iter()
        .find(|r| r.response_body.as_ref().is_some_and(|b| !b.is_empty()))
        .or_else(|| net_history.first())
    {
        println!(
            "     sample [{} {} {}ms, resp={}B]: {}",
            first.method,
            first
                .status_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "PENDING".into()),
            first.duration_ms.unwrap_or(0),
            first.response_body_bytes,
            first.format_curl().chars().take(100).collect::<String>()
        );
    }

    if !args.quick {
        // 5. Live Property Mutation & Exact Reset (XML View)
        let mut_target = nodes
            .iter()
            .find(|n| {
                is_on_screen(n, &snap)
                    && n.kind != NodeKind::ComposeNode
                    && session
                        .fetch_node_properties(n.node_id)
                        .ok()
                        .is_some_and(|ps| ps.iter().any(|p| p.key == "alpha" && p.editable))
            })
            .expect("No mutable View node found");
        verify_mutations_and_reset(
            &session,
            mut_target.node_id,
            &[
                ("alpha", PropertyValue::Float(0.45)),
                ("padding_left", PropertyValue::Int(24)),
                ("translation_x", PropertyValue::Float(18.0)),
            ],
        );
        println!("[7] Live mutation + single-node reset verified");

        // 6. Optional CustomView Mutation
        if let Some(custom) = nodes
            .iter()
            .find(|n| n.kind == NodeKind::CustomView && is_on_screen(n, &snap))
        {
            verify_mutations_and_reset(
                &session,
                custom.node_id,
                &[("scale_x", PropertyValue::Float(1.08))],
            );
            println!(
                "[8] CustomView mutation + reset verified ({})",
                custom.simple_name
            );
        }

        // 7. Optional Live Page Transition via `--tap-id`
        if let Some(tap_id) = &args.tap_id
            && let Some(btn) = nodes.iter().find(|n| {
                n.res_id_name.as_deref() == Some(tap_id.as_str()) && is_on_screen(n, &snap)
            })
        {
            while event_rx.try_recv().is_ok() {}
            let tx = (btn.bounds.left + btn.bounds.right) / 2;
            let ty = (btn.bounds.top + btn.bounds.bottom) / 2;
            run_adb(&[
                "-s",
                &dev.serial,
                "shell",
                "input",
                "tap",
                &tx.to_string(),
                &ty.to_string(),
            ])
            .expect("adb input tap");
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut got_event = false;
            while Instant::now() < deadline {
                if let Ok(SessionEvent::PageChanged { reason }) =
                    event_rx.recv_timeout(Duration::from_millis(200))
                {
                    println!("[9] Received PageChanged push: {reason}");
                    got_event = true;
                    break;
                }
            }
            assert!(
                got_event,
                "Expected PageChanged event after tapping {tap_id}"
            );
            let _ = run_adb(&["-s", &dev.serial, "shell", "input", "keyevent", "4"]);
        }

        // 8. Optional Local Source Index Resolution
        if let Some(repo) = &args.repo {
            assert!(
                repo.is_dir(),
                "Repo path does not exist: {}",
                repo.display()
            );
            let t_idx = Instant::now();
            let idx = SourceIndex::build(repo);
            let idx_ms = t_idx.elapsed().as_secs_f64() * 1000.0;
            let t_res = Instant::now();
            let mut resolved = 0usize;
            for n in nodes
                .iter()
                .filter(|n| n.res_id_name.is_some() || !is_framework_class(&n.class_name))
                .take(10)
            {
                if idx.resolve_node_source(n, None).is_some() {
                    resolved += 1;
                }
            }
            let res_ms = t_res.elapsed().as_secs_f64() * 1000.0;
            assert!(
                resolved > 0,
                "SourceIndex resolved 0 nodes under {}",
                repo.display()
            );
            println!(
                "[10] SourceIndex verified (build={idx_ms:.1}ms, 10-node resolve={res_ms:.1}ms): resolved {resolved} sample nodes under {}",
                repo.display()
            );
        }
    }

    // 9. Target Process Survival Check
    let alive = list_processes(&dev.serial)
        .expect("re-check processes")
        .iter()
        .any(|p| p.pid == target.pid);
    assert!(alive, "Target process PID {} died during E2E!", target.pid);
    println!("=== E2E PASSED (target PID {} alive) ===", target.pid);
}

fn verify_mutations_and_reset(
    session: &InspectorSession,
    node_id: u64,
    edits: &[(&str, PropertyValue)],
) {
    let before_props = session
        .fetch_node_properties(node_id)
        .expect("props before edit");
    assert!(!before_props.is_empty(), "node missing before edit");
    let originals: Vec<(&str, PropertyValue)> = edits
        .iter()
        .filter_map(|(k, _)| {
            before_props
                .iter()
                .find(|p| p.key == *k)
                .map(|p| (*k, p.value.clone()))
        })
        .collect();

    for (k, v) in edits {
        session
            .set_property(node_id, k, v.clone())
            .unwrap_or_else(|e| panic!("set_property({k}) failed: {e}"));
    }
    let after_props = session
        .fetch_node_properties(node_id)
        .expect("props after edit");
    for (k, expected) in edits {
        let actual = after_props.iter().find(|p| p.key == *k).map(|p| &p.value);
        assert_eq!(actual, Some(expected), "Mutation {k} did not take effect");
    }

    let restored = session.reset_node(node_id).expect("reset_node");
    assert!(
        restored >= originals.len(),
        "Expected >= {} restored",
        originals.len()
    );
    let reset_props = session
        .fetch_node_properties(node_id)
        .expect("props after reset");
    for (k, orig) in originals {
        let actual = reset_props.iter().find(|p| p.key == k).map(|p| &p.value);
        assert_eq!(actual, Some(&orig), "Property {k} did not restore exactly");
    }
}

fn is_valid_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xFF\xD8\xFF") || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

fn collect_nodes<'a>(node: &'a UiNode, out: &mut Vec<&'a UiNode>) {
    out.push(node);
    for c in &node.children {
        collect_nodes(c, out);
    }
}

fn is_on_screen(n: &UiNode, snap: &Snapshot) -> bool {
    n.visible
        && n.bounds.width() > 20
        && n.bounds.height() > 20
        && n.bounds.left >= 0
        && n.bounds.top >= 0
        && n.bounds.right <= snap.screen_width
        && n.bounds.bottom <= snap.screen_height
}
