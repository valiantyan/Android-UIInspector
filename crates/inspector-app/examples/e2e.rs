//! Parameterized real-device E2E verification suite for Android UI Inspector.
//!
//! Usage:
//!   cargo run -p inspector-app --example e2e -- [--serial <serial>] [--pkg <package>] [--repo <android_repo>] [--tap-id <res_id>] [--quick] [--perf-slo] [--reconnect-stress <N>]
//!
//! Environment fallbacks: `ANDROID_SERIAL`, `AUI_E2E_PKG`, `AUI_E2E_REPO`, `AUI_E2E_TAP_ID`.
//! Never mutates the user's host `config.json`.

use inspector_adb::{
    ConnectionMode, InspectorSession, ProcessInfo, ScreenshotUpdate, SessionEvent, list_devices,
    list_processes, run_adb,
};
use inspector_app::state::screenshot::{apply_dirty_patch_or_create, decode_screenshot_surface};
use inspector_protocol::{NodeKind, NodeRef, PROTOCOL_VERSION, PropertyValue, Snapshot};
use inspector_source::{SourceIndex, is_framework_class};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_SAMPLE_PKG: &str = "com.example.inspectordemo";

struct Args {
    serial: Option<String>,
    pkg: Option<String>,
    repo: Option<PathBuf>,
    tap_id: Option<String>,
    quick: bool,
    perf_slo: bool,
    reconnect_stress: usize,
    hold_secs: u64,
}

impl Args {
    fn parse() -> Self {
        let mut serial = std::env::var("ANDROID_SERIAL")
            .ok()
            .filter(|s| !s.is_empty());
        let mut pkg = std::env::var("AUI_E2E_PKG").ok().filter(|s| !s.is_empty());
        let mut repo = std::env::var("AUI_E2E_REPO")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut tap_id = std::env::var("AUI_E2E_TAP_ID")
            .ok()
            .filter(|s| !s.is_empty());
        let mut quick = false;
        let mut perf_slo = false;
        let mut reconnect_stress = 0usize;
        let mut hold_secs = 0u64;

        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--serial" => {
                    serial = Some(it.next().expect("--serial requires a value"));
                }
                "--pkg" => {
                    pkg = Some(it.next().expect("--pkg requires a value"));
                }
                "--repo" => {
                    repo = Some(PathBuf::from(it.next().expect("--repo requires a value")));
                }
                "--tap-id" => {
                    tap_id = Some(it.next().expect("--tap-id requires a value"));
                }
                "--quick" => quick = true,
                "--perf-slo" => perf_slo = true,
                "--reconnect-stress" => {
                    reconnect_stress = it
                        .next()
                        .expect("--reconnect-stress requires a count")
                        .parse::<usize>()
                        .expect("--reconnect-stress count must be a positive integer");
                }
                "--hold-secs" => {
                    hold_secs = it
                        .next()
                        .expect("--hold-secs requires seconds")
                        .parse()
                        .expect("u64");
                }
                other if !other.starts_with('-') && pkg.is_none() => pkg = Some(other.to_string()),
                other if !other.starts_with('-') && repo.is_none() => {
                    repo = Some(PathBuf::from(other))
                }
                unknown => {
                    eprintln!("error: unknown argument '{unknown}'");
                    std::process::exit(2);
                }
            }
        }
        Self {
            serial,
            pkg,
            repo,
            tap_id,
            quick,
            perf_slo,
            reconnect_stress,
            hold_secs,
        }
    }
}

fn main() {
    let args = Args::parse();
    println!("=== Android UI Inspector E2E ===");

    // 1. Device & Debug Process Discovery
    let devices = list_devices().expect("list_devices failed");
    let dev = match &args.serial {
        Some(serial) => devices
            .iter()
            .find(|d| d.is_online() && d.serial == *serial)
            .unwrap_or_else(|| panic!("Requested online ADB device '{serial}' not found"))
            .clone(),
        None => devices
            .iter()
            .find(|d| d.is_online())
            .expect("No online ADB device connected")
            .clone(),
    };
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
        None => debug_procs
            .iter()
            .find(|p| p.package_name == DEFAULT_SAMPLE_PKG)
            .cloned()
            .unwrap_or_else(|| debug_procs[0].clone()),
    };
    println!(
        "[2] Target: {} (PID {}, user {})",
        target.package_name, target.pid, target.user_id
    );

    // 2. Zero-config JVMTI Attach + Probe Reuse + Single-Client Preemption + Pong Handshake
    let (session1, rx1) = InspectorSession::connect_auto(&dev, &target).expect("connect #1");
    assert_eq!(
        *session1.mode(),
        ConnectionMode::AgentAttached,
        "Expected AgentAttached, got {:?}",
        session1.mode()
    );
    if args.hold_secs > 0 {
        let _ = session1.set_auto_sync(true);
        println!(
            "AUI_HOLD_READY pid={} wire_v2={}",
            target.pid,
            session1.is_wire_v2()
        );
        let deadline = Instant::now() + Duration::from_secs(args.hold_secs);
        let mut page_events = 0usize;
        while Instant::now() < deadline {
            if matches!(
                rx1.recv_timeout(Duration::from_millis(100)),
                Ok(SessionEvent::PageChanged { .. })
            ) {
                page_events += 1;
            }
        }
        println!("AUI_HOLD_DONE page_events={page_events}");
        return;
    }
    let hs = session1
        .probe_handshake()
        .expect("Pong handshake missing on attached session")
        .clone();
    let expected_hash = InspectorSession::expected_probe_hash();
    assert_eq!(
        hs.protocol_version, PROTOCOL_VERSION,
        "Pong protocol_version mismatch"
    );
    assert_eq!(
        hs.probe_hash.as_deref(),
        Some(expected_hash.as_str()),
        "Pong probe_hash mismatch"
    );
    assert_eq!(
        session1.probe_mismatch(),
        None,
        "Fresh probe should have no mismatch warning"
    );

    // Measure direct localabstract reconnect while simultaneously verifying single-client preemption:
    // connecting session_reuse must cleanly close superseded session1.
    let t_reuse = Instant::now();
    let (session_reuse, _rx_reuse) =
        InspectorSession::connect_auto(&dev, &target).expect("perf reuse");
    let reuse_ms = t_reuse.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        *session_reuse.mode(),
        ConnectionMode::AgentAttached,
        "Reconnect probe reuse failed"
    );
    // Superseded session1 should fail once AgentEntry closes its socket
    thread::sleep(Duration::from_millis(60));
    assert!(
        session1.fetch_snapshot_with_options(None, false).is_err(),
        "Superseded client socket should be preemptively closed by AgentEntry"
    );
    drop(session1);
    drop(session_reuse);
    thread::sleep(Duration::from_millis(80));

    let (session, event_rx) = InspectorSession::connect_auto(&dev, &target).expect("connect #3");
    assert_eq!(
        *session.mode(),
        ConnectionMode::AgentAttached,
        "Active session attach failed"
    );
    println!(
        "[3] JVMTI attach + Pong handshake (v{}, hash={}) + single-client preemption verified",
        hs.protocol_version, expected_hash
    );

    // 3. Snapshot Skeleton, Screenshot Format (JPEG or PNG), On-Demand Props, and Hit-Test
    let t_disc = Instant::now();
    let _ = list_devices().expect("perf list_devices");
    let _ = list_processes(&dev.serial).expect("perf list_processes");
    let disc_ms = t_disc.elapsed().as_secs_f64() * 1000.0;
    println!("[Perf] Discovery (devices + processes + track-jdwp): {disc_ms:.1}ms");
    if args.perf_slo {
        assert!(
            disc_ms < 150.0,
            "Discovery SLO violated: {disc_ms:.1}ms >= 150.0ms"
        );
    }

    println!("[Perf] Direct localabstract reconnect (zero adb forward): {reuse_ms:.1}ms");
    if args.perf_slo {
        assert!(
            reuse_ms < 25.0,
            "Reconnect SLO violated: {reuse_ms:.1}ms >= 25.0ms"
        );
    }

    let t_snap = Instant::now();
    let prog1 = session
        .fetch_snapshot_progressive(None, true)
        .expect("fetch_snapshot_progressive #1");
    let tree1_ms = t_snap.elapsed().as_secs_f64() * 1000.0;
    let first_wire_bytes = prog1.wire_bytes;
    let (snap, shot) = prog1
        .into_complete(Duration::from_secs(8))
        .expect("progressive screenshot #1");
    let first_snap_ms = t_snap.elapsed().as_secs_f64() * 1000.0;
    assert!(!snap.windows.is_empty(), "Snapshot has 0 windows");
    assert!(
        is_valid_image(&shot),
        "Screenshot is neither valid JPEG nor PNG ({} bytes)",
        shot.len()
    );
    let nodes: Vec<NodeRef<'_>> = snap.iter_nodes().collect();
    assert!(
        nodes.iter().all(|n| n.properties().is_empty()),
        "Skeleton GetSnapshot should omit properties on all nodes when property_node_id is None"
    );
    println!(
        "[4] Wire v2 Progressive Snapshot OK (wire_v2={}): tree={tree1_ms:.1}ms ({first_wire_bytes}B), full={first_snap_ms:.1}ms, {} windows, {} nodes, screen {}x{} @{}x, shot={}KB",
        session.is_wire_v2(),
        snap.windows.len(),
        nodes.len(),
        snap.screen_width,
        snap.screen_height,
        snap.density,
        shot.len() / 1024
    );

    // 3b. Verify DeltaSnapshot on 2nd consecutive Wire v2 snapshot
    if session.is_wire_v2() {
        let t_delta = Instant::now();
        let prog_delta = session
            .fetch_snapshot_progressive(None, false)
            .expect("fetch_snapshot_progressive delta");
        let delta_ms = t_delta.elapsed().as_secs_f64() * 1000.0;
        println!(
            "[4a] Wire v2 DeltaSnapshot OK in {delta_ms:.1}ms: used_delta={}, wire_bytes={}B (vs full {}B), nodes={}",
            prog_delta.used_delta,
            prog_delta.wire_bytes,
            first_wire_bytes,
            prog_delta.snapshot.nodes.len()
        );
        assert!(
            prog_delta.used_delta,
            "Expected second Wire v2 snapshot to use DeltaSnapshot"
        );
        assert_eq!(
            prog_delta.snapshot.windows.len(),
            snap.windows.len(),
            "DeltaSnapshot window count mismatch"
        );
    }

    let compose_nodes: Vec<NodeRef<'_>> = nodes
        .iter()
        .copied()
        .filter(|n| n.kind() == NodeKind::ComposeNode)
        .collect();
    if !compose_nodes.is_empty() {
        let named = compose_nodes
            .iter()
            .filter(|n| n.simple_name() != "ComposeNode")
            .count();
        let with_text = compose_nodes
            .iter()
            .filter(|n| n.text_preview().is_some())
            .count();
        let with_tag = compose_nodes
            .iter()
            .filter(|n| n.res_id_name().is_some())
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
                n.simple_name(),
                n.res_id_name(),
                n.text_preview(),
                n.compose_source()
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
        .fetch_node_properties(nodes[0].node_id())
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
    if args.perf_slo {
        assert!(
            props_ms < 25.0,
            "GetNodeProperties SLO violated: {props_ms:.1}ms >= 25.0ms"
        );
    }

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
    if args.perf_slo {
        assert!(
            tree_p50 < 25.0,
            "GetSnapshot (no shot) p50 SLO violated: {tree_p50:.1}ms >= 25.0ms"
        );
    }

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
    if args.perf_slo {
        assert!(
            p50 < 50.0 && p95 < 80.0,
            "GetSnapshot (with shot) SLO violated: p50={p50:.1}ms (limit 50), p95={p95:.1}ms (limit 80)"
        );
    }

    let pick_target = nodes
        .iter()
        .copied()
        .find(|&n| is_on_screen(n, &snap) && n.res_id_name().is_some() && !n.has_children())
        .or_else(|| nodes.iter().copied().find(|&n| is_on_screen(n, &snap)))
        .expect("No visible on-screen node found");
    let pb = pick_target.bounds();
    let cx = (pb.left + pb.right) / 2;
    let cy = (pb.top + pb.bottom) / 2;
    assert!(
        snap.hit_test(cx, cy).is_some(),
        "hit_test({cx}, {cy}) returned None"
    );
    println!("[5] Hit-test verified at ({cx}, {cy})");

    // 4. Read-only Guard (`res_id`)
    let ro_err = session.set_property(
        pick_target.node_id(),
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
    let (net_history, capturing, hooked_okhttp_count) = session
        .fetch_network_history()
        .expect("fetch_network_history failed");
    let net_ms = t_net.elapsed().as_secs_f64() * 1000.0;
    assert!(capturing, "Expected network capture to be enabled");
    let completed_with_body = net_history
        .iter()
        .filter(|r| r.response_body.as_ref().is_some_and(|b| !b.is_empty()))
        .count();
    println!(
        "[6b] Network RPC OK in {net_ms:.1}ms: capturing={capturing}, hooked_okhttp={hooked_okhttp_count}, buffered_records={}, with_text_body={completed_with_body}",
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
        // 5. Live Property Mutation & Exact Reset (XML View) + Compound SetPropertyAndSync
        let mut_target = nodes
            .iter()
            .copied()
            .find(|&n| {
                is_on_screen(n, &snap)
                    && n.kind() != NodeKind::ComposeNode
                    && session
                        .fetch_node_properties(n.node_id())
                        .ok()
                        .is_some_and(|ps| ps.iter().any(|p| p.key == "alpha" && p.editable))
            })
            .expect("No mutable View node found");
        verify_mutations_and_reset(
            &session,
            mut_target.node_id(),
            &[
                ("alpha", PropertyValue::Float(0.45)),
                ("padding_left", PropertyValue::Int(24)),
                ("translation_x", PropertyValue::Float(18.0)),
            ],
        );
        println!("[7] Live mutation + single-node reset verified");

        // 5a. Compound SetPropertyAndSync (single Wire v2 round-trip edit + Delta/Full tree + shot)
        let t_sync_edit = Instant::now();
        let (sync_snap, sync_shot, sync_delta) = session
            .set_property_and_sync(
                mut_target.node_id(),
                "alpha",
                PropertyValue::Float(0.65),
                true,
            )
            .expect("set_property_and_sync");
        let sync_edit_ms = t_sync_edit.elapsed().as_secs_f64() * 1000.0;
        assert!(
            is_valid_image(&sync_shot),
            "SetPropertyAndSync screenshot invalid"
        );
        let synced_alpha = sync_snap
            .node_properties(mut_target.node_id())
            .iter()
            .find(|p| p.key == "alpha")
            .map(|p| &p.value);
        assert_eq!(
            synced_alpha,
            Some(&PropertyValue::Float(0.65)),
            "SetPropertyAndSync must return updated node properties in the same round-trip"
        );
        assert_eq!(
            session
                .reset_property(mut_target.node_id(), "alpha")
                .expect("reset alpha after SetPropertyAndSync"),
            1
        );
        println!(
            "[7a] Compound SetPropertyAndSync verified in {sync_edit_ms:.1}ms (delta={sync_delta}, shot={}KB)",
            sync_shot.len() / 1024
        );

        // 5b. Native Single-Property Reset (`ResetProperty`) preserving sibling edits
        verify_single_property_reset(&session, mut_target.node_id());
        println!("[7b] Native ResetProperty single-property restore verified");

        // 5c. WP-13 Dirty-Rect Lossless Pixel Proof (`#00FF00`, ΔRGB = 0) & 0B FrameUnchanged
        if session.is_wire_v2() {
            let swatch = nodes
                .iter()
                .copied()
                .find(|&n| is_on_screen(n, &snap) && n.res_id_name() == Some("color_swatch_accent"))
                .or_else(|| {
                    nodes.iter().copied().find(|&n| {
                        is_on_screen(n, &snap)
                            && !n.has_children()
                            && n.class_name() == "android.view.View"
                            && n.bounds().width() >= 40
                            && n.bounds().height() >= 20
                    })
                })
                .unwrap_or(mut_target);

            let t_dirty = Instant::now();
            let (_, dirty_update) = session
                .set_property_and_sync_progressive_opts(
                    swatch.node_id(),
                    "bg_color",
                    PropertyValue::Color("#FF00FF00".into()),
                    true,
                    true,
                )
                .expect("SetPropertyAndSync(bg_color=#00FF00)")
                .into_complete_update(Duration::from_secs(8))
                .expect("dirty screenshot update");
            let dirty_ms = t_dirty.elapsed().as_secs_f64() * 1000.0;
            let Some(ScreenshotUpdate::DirtyRect(patch)) = dirty_update else {
                panic!("Expected ScreenshotUpdate::DirtyRect, got {dirty_update:?}");
            };
            let patch_rgba =
                image::load_from_memory_with_format(&patch.data, image::ImageFormat::Png)
                    .expect("decode dirty PNG")
                    .into_rgba8();
            let px = patch_rgba
                .get_pixel(patch_rgba.width() / 2, patch_rgba.height() / 2)
                .0;
            let center_hex = format!("#{:02X}{:02X}{:02X}", px[0], px[1], px[2]);
            assert_eq!(center_hex, "#00FF00", "Dirty center mismatch: {center_hex}");
            let base_surf = decode_screenshot_surface(shot.clone()).expect("decode base shot");
            let composited = apply_dirty_patch_or_create(Some(base_surf.as_ref()), &patch)
                .expect("composite dirty patch");
            let sampled_hex = composited
                .sample_pixel_hex(
                    (patch.x as f32 + patch.width as f32 * 0.5) / patch.full_width as f32,
                    (patch.y as f32 + patch.height as f32 * 0.5) / patch.full_height as f32,
                )
                .expect("sample composited center");
            assert_eq!(
                sampled_hex, "#00FF00",
                "Composited ΔRGB != 0: {sampled_hex}"
            );
            assert!(
                patch.data.len() * 4 < shot.len(),
                "Dirty PNG not << full JPEG"
            );
            assert_eq!(
                session
                    .reset_property(swatch.node_id(), "bg_color")
                    .expect("reset"),
                1
            );
            println!(
                "[7c] WP-13 Dirty-Rect PixelCopy(srcRect) verified in {dirty_ms:.1}ms: rect=({},{} {}x{}), bytes={}B vs full={}B ({:.1}x smaller), center={center_hex}, surface_pick={sampled_hex} (ΔRGB=0)",
                patch.x,
                patch.y,
                patch.width,
                patch.height,
                patch.data.len(),
                shot.len(),
                shot.len() as f64 / patch.data.len().max(1) as f64
            );
            let (_, u1) = session
                .fetch_snapshot_progressive(None, true)
                .expect("s1")
                .into_complete_update(Duration::from_secs(8))
                .expect("shot1");
            assert!(matches!(u1, Some(ScreenshotUpdate::Full(ref b)) if !b.is_empty()));
            let t_u = Instant::now();
            let (_, u2) = session
                .fetch_snapshot_progressive(None, true)
                .expect("s2")
                .into_complete_update(Duration::from_secs(8))
                .expect("shot2");
            assert_eq!(
                u2,
                Some(ScreenshotUpdate::Unchanged),
                "Expected 0B FrameUnchanged"
            );
            println!(
                "[7d] WP-13 FrameUnchanged (0B static skip) verified in {:.1}ms",
                t_u.elapsed().as_secs_f64() * 1000.0
            );
        }

        // 6. Optional CustomView Mutation
        if let Some(custom) = nodes
            .iter()
            .copied()
            .find(|&n| n.kind() == NodeKind::CustomView && is_on_screen(n, &snap))
        {
            verify_mutations_and_reset(
                &session,
                custom.node_id(),
                &[("scale_x", PropertyValue::Float(1.08))],
            );
            println!(
                "[8] CustomView mutation + reset verified ({})",
                custom.simple_name()
            );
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
            for &n in nodes
                .iter()
                .filter(|n| n.res_id_name().is_some() || !is_framework_class(n.class_name()))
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

    // 7. Strict Live Page Transition via `--tap-id` (always enforced when explicitly requested)
    if let Some(tap_id) = &args.tap_id {
        let btn = nodes
            .iter()
            .copied()
            .find(|&n| n.res_id_name() == Some(tap_id.as_str()) && is_on_screen(n, &snap))
            .unwrap_or_else(|| {
                eprintln!(
                    "error: --tap-id '{tap_id}' not found among {} visible on-screen nodes",
                    nodes.iter().filter(|&&n| is_on_screen(n, &snap)).count()
                );
                std::process::exit(1);
            });
        while event_rx.try_recv().is_ok() {}
        let bb = btn.bounds();
        let tx = (bb.left + bb.right) / 2;
        let ty = (bb.top + bb.bottom) / 2;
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
                println!("[9] Received PageChanged push after tapping '{tap_id}': {reason}");
                got_event = true;
                break;
            }
        }
        assert!(
            got_event,
            "Expected PageChanged event after tapping '{tap_id}'"
        );
        thread::sleep(Duration::from_millis(200));
        let _ = run_adb(&["-s", &dev.serial, "shell", "input", "keyevent", "4"]);
    }

    // 8b. Verify WindowCollector O(1) coordinate fast-path parity & AuiAgentNet logcat visibility
    let agent_logcat = String::from_utf8_lossy(
        &run_adb(&[
            "-s",
            &dev.serial,
            "logcat",
            "-d",
            "-s",
            "AuiAgent:V",
            "AuiAgentNet:V",
        ])
        .unwrap_or_default(),
    )
    .to_string();
    let fast_line = agent_logcat
        .lines()
        .rev()
        .find(|l| l.contains("Snapshot fastPath="))
        .expect("Expected 'Snapshot fastPath=' telemetry in AuiAgent logcat");
    let (hits, total, mismatches) = parse_fast_path_log(fast_line)
        .unwrap_or_else(|| panic!("Failed to parse fastPath log line: {fast_line}"));
    let fast_pct = (hits * 100).checked_div(total).unwrap_or(0);
    println!(
        "[Perf] WindowCollector fastPath={hits}/{total} ({fast_pct}%), verifyMismatches={mismatches}"
    );
    assert!(
        total > 0 && fast_pct >= 80,
        "Expected fastPathHits/totalNodes >= 80%, got {hits}/{total} ({fast_pct}%)"
    );
    assert_eq!(
        mismatches, 0,
        "WindowCollector O(1) fastPath had {mismatches} coordinate mismatches vs getLocationOnScreen"
    );
    assert!(
        agent_logcat.contains("AuiAgentNet"),
        "Expected AuiAgentNet tag output in logcat"
    );
    println!("[8b] AuiAgentNet logcat tag visibility verified");

    // 8c. Optional reconnect stability + meminfo / FD leak verification (`--reconnect-stress N`)
    if args.reconnect_stress > 0 {
        drop(session);
        thread::sleep(Duration::from_millis(120));
        let fd_before = sample_proc_fd_count(&dev.serial, &target.package_name, target.pid);
        let pss_before = sample_proc_total_pss_kb(&dev.serial, target.pid);
        for i in 0..args.reconnect_stress {
            let (s, _rx) = InspectorSession::connect_auto(&dev, &target)
                .unwrap_or_else(|e| panic!("reconnect #{i} failed: {e}"));
            assert_eq!(*s.mode(), ConnectionMode::AgentAttached);
            if i % 10 == 0 {
                let (sn, _) = s.fetch_snapshot().expect("stress fetch_snapshot");
                assert!(!sn.windows.is_empty());
            }
            drop(s);
        }
        thread::sleep(Duration::from_millis(250));
        let fd_after = sample_proc_fd_count(&dev.serial, &target.package_name, target.pid);
        let pss_after = sample_proc_total_pss_kb(&dev.serial, target.pid);
        let fd_delta = fd_after as i64 - fd_before as i64;
        let pss_delta_kb = pss_after as i64 - pss_before as i64;
        println!(
            "[Stress] {}x reconnects: fd {} -> {} (delta={:+}), pss {}KB -> {}KB (delta={:+}KB)",
            args.reconnect_stress,
            fd_before,
            fd_after,
            fd_delta,
            pss_before,
            pss_after,
            pss_delta_kb
        );
        assert!(
            fd_delta <= 15,
            "FD leak detected across {} reconnects: {fd_before} -> {fd_after} (delta={fd_delta:+})",
            args.reconnect_stress
        );
    }

    // 9. Target Process Survival Check
    let alive = list_processes(&dev.serial)
        .expect("re-check processes")
        .iter()
        .any(|p| p.pid == target.pid);
    assert!(alive, "Target process PID {} died during E2E!", target.pid);
    println!("=== E2E PASSED (target PID {} alive) ===", target.pid);
}

fn verify_single_property_reset(session: &InspectorSession, node_id: u64) {
    let before = session
        .fetch_node_properties(node_id)
        .expect("props before single reset");
    let orig_alpha = before
        .iter()
        .find(|p| p.key == "alpha")
        .map(|p| p.value.clone())
        .expect("alpha prop missing");
    let orig_pad = before
        .iter()
        .find(|p| p.key == "padding_left")
        .map(|p| p.value.clone())
        .expect("padding_left prop missing");

    session
        .set_property(node_id, "alpha", PropertyValue::Float(0.35))
        .expect("mutate alpha");
    session
        .set_property(node_id, "padding_left", PropertyValue::Int(28))
        .expect("mutate padding_left");

    // Reset ONLY alpha; padding_left must stay 28
    assert_eq!(
        session
            .reset_property(node_id, "alpha")
            .expect("reset_property alpha"),
        1
    );
    let mid = session
        .fetch_node_properties(node_id)
        .expect("props after alpha reset");
    assert_eq!(
        mid.iter().find(|p| p.key == "alpha").map(|p| &p.value),
        Some(&orig_alpha),
        "alpha should be restored by ResetProperty"
    );
    assert_eq!(
        mid.iter()
            .find(|p| p.key == "padding_left")
            .map(|p| &p.value),
        Some(&PropertyValue::Int(28)),
        "sibling padding_left should remain mutated after ResetProperty(alpha)"
    );

    // Reset padding_left as well
    assert_eq!(
        session
            .reset_property(node_id, "padding_left")
            .expect("reset_property padding_left"),
        1
    );
    let after = session
        .fetch_node_properties(node_id)
        .expect("props after padding_left reset");
    assert_eq!(
        after
            .iter()
            .find(|p| p.key == "padding_left")
            .map(|p| &p.value),
        Some(&orig_pad),
        "padding_left should be restored by ResetProperty"
    );
}

fn parse_fast_path_log(line: &str) -> Option<(usize, usize, usize)> {
    let after_fp = line.split("Snapshot fastPath=").nth(1)?;
    let ratio = after_fp.split_whitespace().next()?;
    let (h, t) = ratio.split_once('/')?;
    let after_mm = line.split("verifyMismatches=").nth(1)?;
    let mm_str = after_mm.split_whitespace().next()?;
    Some((h.parse().ok()?, t.parse().ok()?, mm_str.parse().ok()?))
}

fn sample_proc_fd_count(serial: &str, pkg: &str, pid: u32) -> usize {
    let base_pkg = pkg.split(':').next().unwrap_or(pkg);
    let cmd = format!("run-as {base_pkg} ls /proc/{pid}/fd 2>/dev/null | wc -l");
    let out = String::from_utf8_lossy(
        &run_adb(&["-s", serial, "shell", &cmd]).expect("sample /proc/<pid>/fd"),
    )
    .trim()
    .to_string();
    out.parse::<usize>()
        .unwrap_or_else(|e| panic!("failed to parse fd count from '{out}': {e}"))
}

fn sample_proc_total_pss_kb(serial: &str, pid: u32) -> usize {
    let out = String::from_utf8_lossy(
        &run_adb(&[
            "-s",
            serial,
            "shell",
            "dumpsys",
            "meminfo",
            &pid.to_string(),
        ])
        .expect("sample dumpsys meminfo"),
    )
    .to_string();
    for line in out.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("TOTAL PSS:")
            && let Some(tok) = rest.split_whitespace().next()
            && let Ok(kb) = tok.parse::<usize>()
        {
            return kb;
        }
    }
    panic!("TOTAL PSS not found in dumpsys meminfo for PID {pid}");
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

fn is_on_screen(n: NodeRef<'_>, snap: &Snapshot) -> bool {
    let b = n.bounds();
    n.visible()
        && b.width() > 20
        && b.height() > 20
        && b.left >= 0
        && b.top >= 0
        && b.right <= snap.screen_width
        && b.bottom <= snap.screen_height
}
