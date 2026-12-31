//! Real-device WP-15 Release Read-Only Fallback benchmark & fault-injection E2E.
//!
//! Strictly targets the public non-debuggable `com.example.inspectordemo.release` package:
//! 1. Connects in `ReadOnlyFallback` mode accelerated by `uid=2000 (shell)` `app_process` Helper.
//! 2. Captures >= 5 consecutive frames, verifying `shell-helper` + `VirtualDisplay`/`SurfaceControl`
//!    usage, multi-window tree nodes, valid JPEG screenshots, and hot-frame p50 < 100 ms.
//! 3. Exercises deterministic `force_display_denied` fault injection, verifying seamless `screencap`
//!    fallback returning valid tree + valid image bytes with 0 errors.
//! 4. Closes session and verifies 0 remaining zombie `ShellHelperEntry` `app_process` processes.

use inspector_adb::{ConnectionMode, InspectorSession, list_devices, list_processes, run_adb};
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_RELEASE_PKG: &str = "com.example.inspectordemo.release";
const SAMPLE_MAIN_ACTIVITY: &str = "com.example.inspectordemo.MainActivity";

struct Args {
    serial: Option<String>,
    pkg: String,
    frames: usize,
    only_denied_fault: bool,
}

impl Args {
    fn parse() -> Self {
        let mut serial = std::env::var("ANDROID_SERIAL")
            .ok()
            .filter(|s| !s.is_empty());
        let mut pkg = DEFAULT_RELEASE_PKG.to_string();
        let mut frames = 6usize;
        let mut only_denied_fault = false;

        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--serial" => serial = Some(it.next().expect("--serial requires value")),
                "--pkg" => pkg = it.next().expect("--pkg requires value"),
                "--frames" => {
                    frames = it
                        .next()
                        .expect("--frames requires value")
                        .parse::<usize>()
                        .expect("--frames must be positive integer");
                }
                "--force-display-denied" => only_denied_fault = true,
                other => {
                    eprintln!("error: unknown argument '{other}'");
                    std::process::exit(2);
                }
            }
        }
        Self {
            serial,
            pkg,
            frames: frames.max(5),
            only_denied_fault,
        }
    }
}

fn ensure_release_app_foreground(serial: &str, pkg: &str) -> u32 {
    let component = format!("{pkg}/{SAMPLE_MAIN_ACTIVITY}");
    run_adb(&["-s", serial, "shell", "am", "start", "-W", "-n", &component])
        .expect("failed to launch release demo app");
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(out) = run_adb(&["-s", serial, "shell", "pidof", pkg])
            && let Ok(pid) = String::from_utf8_lossy(&out)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .parse::<u32>()
        {
            return pid;
        }
        thread::sleep(Duration::from_millis(100));
    }
    panic!("Release app '{pkg}' failed to start on {serial}");
}

fn list_shell_helper_processes(serial: &str) -> Vec<String> {
    let out = run_adb(&["-s", serial, "shell", "ps -A -o PID,ARGS"]).unwrap_or_default();
    String::from_utf8_lossy(&out)
        .lines()
        .filter(|line| line.contains("ShellHelperEntry") && !line.contains("grep"))
        .map(|s| s.trim().to_string())
        .collect()
}

fn is_valid_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xFF\xD8\xFF") || bytes.starts_with(b"\x89PNG\r\n\x1A\n")
}

fn main() {
    let args = Args::parse();
    println!("=== WP-15 Shell Helper Release Fallback E2E ===");

    let devices = list_devices().expect("list_devices failed");
    let dev = match &args.serial {
        Some(serial) => devices
            .iter()
            .find(|d| d.is_online() && d.serial == *serial)
            .unwrap_or_else(|| panic!("Online device '{serial}' not found"))
            .clone(),
        None => devices
            .iter()
            .find(|d| d.is_online())
            .expect("No online ADB device connected")
            .clone(),
    };
    println!("[1] Device: {}", dev.display_label());

    let release_pid = ensure_release_app_foreground(&dev.serial, &args.pkg);
    // Allow initial window focus to settle briefly
    thread::sleep(Duration::from_millis(250));

    let procs = list_processes(&dev.serial).expect("list_processes failed");
    let target = procs
        .into_iter()
        .find(|p| p.package_name == args.pkg)
        .unwrap_or_else(|| panic!("Release process '{}' not found in process list", args.pkg));
    assert!(
        !target.debuggable,
        "Target '{}' must be non-debuggable Release package",
        target.package_name
    );
    println!(
        "[2] Release Target: {} (PID {}, debuggable={})",
        target.package_name, target.pid, target.debuggable
    );

    let t_conn = Instant::now();
    let (session, _rx) = InspectorSession::connect_auto(&dev, &target).expect("connect_auto");
    let cold_connect_ms = t_conn.elapsed().as_secs_f64() * 1000.0;
    assert!(
        matches!(session.mode(), ConnectionMode::ReadOnlyFallback { .. }),
        "Expected ReadOnlyFallback mode, got {:?}",
        session.mode()
    );
    assert!(
        session.is_shell_helper_active(),
        "Expected ShellHelper to be active on API {} device",
        dev.sdk_int
    );
    println!(
        "[3] Connected ReadOnlyFallback (shell_helper=true, cold_connect={cold_connect_ms:.1}ms, auto_sync_supported={})",
        session.supports_auto_sync()
    );

    if !args.only_denied_fault {
        let mut all_ms = Vec::with_capacity(args.frames);
        let mut hot_ms = Vec::with_capacity(args.frames.saturating_sub(1));
        for i in 0..args.frames {
            let t0 = Instant::now();
            let (snap, shot, tel) = session
                .fetch_fallback_snapshot_with_fault_injection(true, false)
                .unwrap_or_else(|e| panic!("frame #{i} failed: {e}"));
            let dt_ms = t0.elapsed().as_secs_f64() * 1000.0;
            assert!(snap.read_only_mode, "snapshot must set read_only_mode=true");
            assert!(!snap.windows.is_empty(), "frame #{i} has 0 windows");
            assert!(!snap.nodes.is_empty(), "frame #{i} has 0 nodes");
            assert!(
                is_valid_image(&shot),
                "frame #{i} screenshot invalid ({} bytes)",
                shot.len()
            );
            assert!(tel.used_shell_helper, "frame #{i} did not hit shell-helper");
            assert!(
                tel.used_virtual_display,
                "frame #{i} did not hit VirtualDisplay/SurfaceControl (backend={}, reason={:?})",
                tel.display_backend, tel.fallback_reason
            );
            assert!(
                !tel.screenshot_fallback,
                "frame #{i} unexpectedly fell back"
            );

            // Confirm read-only node properties are populated on nodes
            let has_ro_props = snap
                .nodes
                .iter()
                .any(|n| !snap.node_properties(n.node_id).is_empty());
            assert!(has_ro_props, "frame #{i} missing read-only node properties");

            println!(
                "  [Frame {i}] {dt_ms:.1}ms | windows={} | nodes={} | shot={}B (jpeg={}) | shell_helper={} | virtual_display={} ({})",
                snap.windows.len(),
                snap.nodes.len(),
                shot.len(),
                shot.starts_with(b"\xFF\xD8\xFF"),
                tel.used_shell_helper,
                tel.used_virtual_display,
                tel.display_backend
            );
            all_ms.push(dt_ms);
            if i > 0 {
                hot_ms.push(dt_ms);
            }
        }

        let mut sorted_hot = hot_ms.clone();
        sorted_hot.sort_by(|a, b| a.total_cmp(b));
        let p50 = sorted_hot[sorted_hot.len() / 2];
        let p95 = sorted_hot[(sorted_hot.len() * 95 / 100).min(sorted_hot.len() - 1)];
        let mut sorted_all = all_ms.clone();
        sorted_all.sort_by(|a, b| a.total_cmp(b));
        let all_p50 = sorted_all[sorted_all.len() / 2];
        println!(
            "[4] WP15_RELEASE_BENCH: frames={} cold_connect_ms={cold_connect_ms:.1} all_p50_ms={all_p50:.1} hot_p50_ms={p50:.1} hot_p95_ms={p95:.1}",
            args.frames
        );
        assert!(
            p50 < 100.0,
            "WP-15 SLO violated: hot frame p50={p50:.1}ms >= 100.0ms"
        );
    }

    // Deterministic VirtualDisplay permission-denial fault injection -> seamless screencap fallback
    let t_denied = Instant::now();
    let (denied_snap, denied_shot, denied_tel) = session
        .fetch_fallback_snapshot_with_fault_injection(true, true)
        .expect("force_display_denied snapshot must succeed seamlessly without error");
    let denied_ms = t_denied.elapsed().as_secs_f64() * 1000.0;
    assert!(denied_snap.read_only_mode);
    assert!(
        !denied_snap.windows.is_empty(),
        "denied fallback has 0 windows"
    );
    assert!(!denied_snap.nodes.is_empty(), "denied fallback has 0 nodes");
    assert!(
        is_valid_image(&denied_shot),
        "denied fallback screenshot invalid ({} bytes)",
        denied_shot.len()
    );
    assert!(
        denied_tel.used_shell_helper,
        "denied fallback must retain ShellHelper UiAutomation tree"
    );
    assert!(
        !denied_tel.used_virtual_display,
        "denied fallback must NOT report virtual_display=true"
    );
    assert!(
        denied_tel.screenshot_fallback,
        "denied fallback must report screenshot_fallback=true"
    );
    println!(
        "[5] WP15_DENIED_FALLBACK_OK: {denied_ms:.1}ms | windows={} | nodes={} | shot={}B (png={}) | backend={} | reason={:?}",
        denied_snap.windows.len(),
        denied_snap.nodes.len(),
        denied_shot.len(),
        denied_shot.starts_with(b"\x89PNG\r\n\x1A\n"),
        denied_tel.display_backend,
        denied_tel.fallback_reason
    );

    // Close session and verify 0 zombie ShellHelperEntry app_process processes remain
    session.close_sync();
    drop(session);
    let mut zombies = Vec::new();
    let clean_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < clean_deadline {
        zombies = list_shell_helper_processes(&dev.serial);
        if zombies.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(80));
    }
    assert!(
        zombies.is_empty(),
        "Zombie ShellHelperEntry process(es) left on device after session close: {zombies:?}"
    );
    println!("[6] WP15_ZOMBIE_CHECK_OK: remaining_shell_helpers=0");

    let alive = list_processes(&dev.serial)
        .expect("re-check processes")
        .iter()
        .any(|p| p.pid == release_pid);
    assert!(alive, "Release process PID {release_pid} died during E2E");
    println!("=== E2E PASSED (target PID {release_pid} alive) ===");
}
