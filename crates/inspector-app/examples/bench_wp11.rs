//! Real-device WP-11 benchmark & integration verifier:
//!   1. `check_adb_health` Smart Socket `host:version` (< 1 ms p50)
//!   2. Persistent `DeviceRegistry` (`host:track-devices-l` + cached `getprop` + `track-jdwp`)
//!      hot discovery (< 0.2 ms p50)
//!   3. Single-`sync:` background pre-push idempotency + genuine cold single-`shell:` deploy breakdown
//!      (verifying zero `rm -f` on `/data/local/tmp` and zero fallback `sync:`)
//!   4. Live-process single-client preemption disconnect + `try_reconnect_existing` fast self-heal
//!   5. `command_runner` Smart Socket direct `devices -l` and `shell` streaming
//!
//! Usage:
//!   cargo run -p inspector-app --example bench_wp11 -- [--serial <serial>] [--pkg <pkg>]

use inspector_adb::{
    AdbRunEvent, ConnectionMode, DeviceRegistry, InspectorSession, SessionEvent, check_adb_health,
    prepush_probe_for_device, run_adb, spawn_adb_command,
};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_SAMPLE_PKG: &str = "com.example.inspectordemo";
const SAMPLE_MAIN_ACTIVITY: &str = "com.example.inspectordemo.MainActivity";

fn parse_args() -> (Option<String>, String) {
    let mut serial = std::env::var("ANDROID_SERIAL")
        .ok()
        .filter(|s| !s.is_empty());
    let mut pkg = std::env::var("AUI_E2E_PKG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SAMPLE_PKG.to_string());
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--serial" => serial = Some(it.next().expect("--serial requires a value")),
            "--pkg" => pkg = it.next().expect("--pkg requires a value"),
            other => panic!("unknown argument: {other}"),
        }
    }
    (serial, pkg)
}

fn main() {
    let (wanted_serial, pkg) = parse_args();
    println!("=== WP-11 Real-Device Benchmark & Verification ===");

    // 1. `check_adb_health` Smart Socket first (< 1 ms p50)
    let t_first_health = Instant::now();
    let first_health = check_adb_health();
    let first_health_ms = t_first_health.elapsed().as_secs_f64() * 1000.0;
    assert!(
        first_health.is_ready(),
        "ADB health check not ready: {first_health:?}"
    );
    let mut health_samples_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let t0 = Instant::now();
        let rep = check_adb_health();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(rep.is_ready());
        health_samples_ms.push(ms);
    }
    health_samples_ms.sort_by(|a, b| a.total_cmp(b));
    let health_p50 = health_samples_ms[health_samples_ms.len() / 2];
    let health_p95 = health_samples_ms[(health_samples_ms.len() * 95 / 100).min(19)];
    println!(
        "[1] check_adb_health (Smart Socket): first={first_health_ms:.3}ms, p50={health_p50:.3}ms, p95={health_p95:.3}ms, version={:?}",
        first_health.version_text
    );
    assert!(
        health_p50 < 1.0,
        "check_adb_health p50 violated < 1.0 ms target: {health_p50:.3}ms"
    );

    // 2. Persistent DeviceRegistry: initial sync + hot discovery (< 0.2 ms p50)
    let t_reg_start = Instant::now();
    let (registry, _reg_rx) = DeviceRegistry::start(None);
    assert!(
        registry.wait_until_devices_ready(Duration::from_secs(5)),
        "DeviceRegistry failed to sync initial devices"
    );
    let devs = registry.devices();
    let dev = match &wanted_serial {
        Some(s) => devs
            .iter()
            .find(|d| d.is_online() && d.serial == *s)
            .unwrap_or_else(|| panic!("Requested online device '{s}' not found"))
            .clone(),
        None => devs
            .iter()
            .find(|d| d.is_online())
            .expect("No online ADB device connected")
            .clone(),
    };
    assert!(
        registry.wait_until_processes_ready(&dev.serial, Duration::from_secs(5)),
        "DeviceRegistry failed to sync initial processes for {}",
        dev.serial
    );
    let reg_ready_ms = t_reg_start.elapsed().as_secs_f64() * 1000.0;

    let mut hot_us_samples = Vec::with_capacity(500);
    for _ in 0..500 {
        let t0 = Instant::now();
        let d = registry.devices();
        let p = registry.processes(&dev.serial);
        let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
        assert!(!d.is_empty());
        let _ = p.len();
        hot_us_samples.push(us);
    }
    hot_us_samples.sort_by(|a, b| a.total_cmp(b));
    let hot_p50_us = hot_us_samples[hot_us_samples.len() / 2];
    let hot_p95_us = hot_us_samples[(hot_us_samples.len() * 95 / 100).min(499)];
    println!(
        "[2] DeviceRegistry ({}): initial_sync={reg_ready_ms:.1}ms, hot_read p50={hot_p50_us:.2}us ({:.4}ms), p95={hot_p95_us:.2}us, jdwp_workers={}",
        dev.display_label(),
        hot_p50_us / 1000.0,
        registry.active_jdwp_worker_count()
    );
    assert!(
        hot_p50_us < 200.0,
        "DeviceRegistry hot discovery p50 violated < 0.2ms target: {hot_p50_us:.2}us"
    );

    // 3. Single-sync pre-push idempotency + genuine cold single-shell deploy breakdown
    let t_pre1 = Instant::now();
    let pre1 = prepush_probe_for_device(&dev.serial, &dev.abi).expect("prepush #1");
    let pre1_ms = t_pre1.elapsed().as_secs_f64() * 1000.0;
    let t_pre2 = Instant::now();
    let pre2 = prepush_probe_for_device(&dev.serial, &dev.abi).expect("prepush #2");
    let pre2_ms = t_pre2.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        pre2.pushed, 0,
        "second prepush must skip all already-present files"
    );
    assert!(
        pre2.skipped >= 2,
        "expected >= 2 skipped files on prepush #2"
    );
    println!(
        "[3] Single-sync prepush: pass1={pre1_ms:.2}ms (pushed={}, skipped={}), pass2_idempotent={pre2_ms:.2}ms (pushed={}, skipped={})",
        pre1.pushed, pre1.skipped, pre2.pushed, pre2.skipped
    );

    // Force genuine cold deploy: stop sample app, clear code_cache probe files, restart fresh PID
    let _ = run_adb(&["-s", &dev.serial, "shell", "am", "force-stop", &pkg]);
    let _ = run_adb(&[
        "-s",
        &dev.serial,
        "shell",
        &format!(
            "run-as '{pkg}' sh -c 'rm -f code_cache/libaui_loader_* code_cache/aui_agent_*' 2>/dev/null || true"
        ),
    ]);
    let component = format!("{pkg}/{SAMPLE_MAIN_ACTIVITY}");
    let _ = run_adb(&[
        "-s",
        &dev.serial,
        "shell",
        "am",
        "start",
        "-W",
        "-n",
        &component,
    ]);

    // Wait for persistent `track-jdwp` in DeviceRegistry to surface the fresh PID
    let t_jdwp_detect = Instant::now();
    let fresh_proc = loop {
        if let Some(p) = registry
            .processes(&dev.serial)
            .into_iter()
            .find(|p| p.debuggable && p.package_name == pkg)
        {
            break p;
        }
        assert!(
            t_jdwp_detect.elapsed() < Duration::from_secs(10),
            "Timed out waiting for DeviceRegistry track-jdwp to detect fresh PID for {pkg}"
        );
        thread::sleep(Duration::from_millis(10));
    };
    println!(
        "[4] Fresh cold process detected via persistent track-jdwp: {} (PID {}) in {:.1}ms",
        fresh_proc.package_name,
        fresh_proc.pid,
        t_jdwp_detect.elapsed().as_secs_f64() * 1000.0
    );

    let (session1, rx1, breakdown) =
        InspectorSession::connect_auto_with_breakdown(&dev, &fresh_proc, None)
            .expect("cold single-shell connect");
    assert_eq!(
        *session1.mode(),
        ConnectionMode::AgentAttached,
        "Cold deploy failed to attach: {:?}",
        session1.mode()
    );
    assert!(
        !breakdown.reused_existing,
        "Expected genuine cold deploy on fresh PID, got reuse"
    );
    assert!(
        breakdown.prepush_hit,
        "Expected pre-push hit on single-shell cold deploy"
    );
    assert_eq!(
        breakdown.fallback_sync_ms, 0.0,
        "Expected 0 fallback sync on pre-push hit"
    );
    println!(
        "[5] Cold Single-Shell Deploy Breakdown: total={:.2}ms (direct_probe={:.2}ms, single_shell_deploy={:.2}ms, fallback_sync={:.2}ms, wait_ready={:.2}ms, prepush_hit={})",
        breakdown.total_ms,
        breakdown.direct_probe_ms,
        breakdown.single_shell_deploy_ms,
        breakdown.fallback_sync_ms,
        breakdown.wait_ready_ms,
        breakdown.prepush_hit
    );

    // Verify /data/local/tmp staging files are preserved (NO rm -f -> cross-App reuse intact)
    let post_prepush = prepush_probe_for_device(&dev.serial, &dev.abi).expect("post-deploy stat");
    assert_eq!(
        post_prepush.pushed, 0,
        "/data/local/tmp probe files were unexpectedly removed after cold deploy"
    );
    println!(
        "[5b] /data/local/tmp cross-App reuse verified intact (pushed=0, skipped={})",
        post_prepush.skipped
    );

    // 4. Live-process preemption disconnect + fast direct self-heal (`try_reconnect_existing`)
    let (preempt_session, _preempt_rx) =
        InspectorSession::try_reconnect_existing(&dev, fresh_proc.pid, None)
            .expect("preempt connection");
    drop(preempt_session);

    let disc = rx1
        .recv_timeout(Duration::from_secs(3))
        .expect("expected Disconnected event on preempted session1");
    assert!(
        matches!(disc, SessionEvent::Disconnected { .. }),
        "expected SessionEvent::Disconnected, got {disc:?}"
    );
    drop(session1);

    let t_heal_reconnect = Instant::now();
    let (healed_session, _rx_healed) =
        InspectorSession::try_reconnect_existing(&dev, fresh_proc.pid, None)
            .expect("try_reconnect_existing self-heal");
    let reconnect_ms = t_heal_reconnect.elapsed().as_secs_f64() * 1000.0;
    let t_heal_snap = Instant::now();
    let (snap, shot) = healed_session
        .fetch_snapshot()
        .expect("fetch_snapshot after self-heal");
    let snap_ms = t_heal_snap.elapsed().as_secs_f64() * 1000.0;
    assert!(!snap.windows.is_empty());
    assert!(!shot.is_empty());
    let projected_supervisor_ms = 200.0 + reconnect_ms + snap_ms;
    println!(
        "[6] Live-Process Self-Heal: reconnect={reconnect_ms:.2}ms, snapshot={snap_ms:.2}ms (windows={}, shot={}KB), projected_with_200ms_backoff={projected_supervisor_ms:.2}ms",
        snap.windows.len(),
        shot.len() / 1024
    );
    assert!(
        reconnect_ms < 50.0,
        "Direct probe reconnect too slow: {reconnect_ms:.2}ms"
    );
    drop(healed_session);

    // 5. `command_runner` Smart Socket direct execution smoke
    let t_cmd = Instant::now();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let _cmd_handle = spawn_adb_command(
        vec![
            "-s".into(),
            dev.serial.clone(),
            "shell".into(),
            "echo WP11_SOCKET_OK".into(),
        ],
        move |ev| {
            let _ = cmd_tx.send(ev);
        },
    )
    .expect("spawn_adb_command smart socket");
    let mut saw_marker = false;
    let mut exit_code = None;
    for ev in cmd_rx {
        match ev {
            AdbRunEvent::Lines(lines) => {
                if lines.iter().any(|l| l.text.contains("WP11_SOCKET_OK")) {
                    saw_marker = true;
                }
            }
            AdbRunEvent::Finished {
                exit_code: ec,
                error,
                ..
            } => {
                assert!(error.is_none(), "command_runner socket error: {error:?}");
                exit_code = ec;
                break;
            }
        }
    }
    let cmd_ms = t_cmd.elapsed().as_secs_f64() * 1000.0;
    assert!(saw_marker, "missing WP11_SOCKET_OK from Smart Socket shell");
    assert_eq!(exit_code, Some(0));
    println!("[7] command_runner Smart Socket shell OK in {cmd_ms:.2}ms (exit 0)");

    registry.stop();
    assert_eq!(registry.active_jdwp_worker_count(), 0);
    println!("=== WP-11 BENCH PASSED ===");
}
