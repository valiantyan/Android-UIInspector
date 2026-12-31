//! Persistent `uid=2000 (shell)` `app_process` Helper client for sub-100ms Read-Only Fallback.
//!
//! Reuses `/data/local/tmp/aui_agent_<hash>.dex` (zero extra DEX, zero target-App intrusion,
//! zero Root), talks AUI Wire v2 over ADB Smart Socket `localabstract:<socket_name>`, and
//! provides two-tier seamless fallback:
//! 1. `VirtualDisplay` permission denied / all-black frame -> fast `screencap | gzip -1` (PNG) or
//!    `screencap -p` while preserving the fast `UiAutomation` tree;
//! 2. Helper launch failure or mid-session crash -> preserved legacy `uiautomator dump` +
//!    `screencap -p` path in `fallback.rs`.

use crate::WakeCallback;
use crate::adb_client;
use crate::agent_assets::{AGENT_DEX, short_hash};
use crate::fallback::{
    READONLY_REASON, capture_fallback_snapshot, capture_screencap_fast, ro_prop,
};
use crate::probe_deploy::dex_filename;
use crate::session::SessionEvent;
use crate::transport_v2::{ProgressiveSnapshot, ScreenshotUpdate};
use inspector_protocol::{
    FLAG_HIGH_PRIO, FragmentReassembler, MSG_JSON_REQ, MSG_JSON_RESP, MSG_PUSH_EVENT,
    MSG_SCREENSHOT_BIN, MSG_SNAPSHOT_BIN, PropertyGroup, PropertyItem, PropertyValue, Snapshot,
    decode_snapshot_bin, decode_v2_json_payload, read_v2_frame, write_v2_frame,
};
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const HELPER_CONNECT_POLL_MS: &[u64] = &[10, 15, 20, 25, 30, 40, 50];
const HELPER_LAUNCH_TIMEOUT: Duration = Duration::from_millis(3800);
const HELPER_RPC_TIMEOUT: Duration = Duration::from_secs(6);

static NEXT_SOCKET_SEQ: AtomicU32 = AtomicU32::new(1);

const FLAG_CLICKABLE: u8 = 1 << 0;
const FLAG_LONG_CLICKABLE: u8 = 1 << 1;
const FLAG_DISABLED: u8 = 1 << 2;
const FLAG_SELECTED: u8 = 1 << 3;
const FLAG_FOCUSABLE: u8 = 1 << 4;
const FLAG_CHECKED: u8 = 1 << 5;

/// Diagnostic telemetry describing which Read-Only Fallback execution path served a snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellSnapshotTelemetry {
    pub used_shell_helper: bool,
    pub used_virtual_display: bool,
    pub display_backend: String,
    pub screenshot_fallback: bool,
    pub fallback_reason: Option<String>,
}

type ScreencapFn = Arc<dyn Fn(&str) -> io::Result<Vec<u8>> + Send + Sync>;
type LegacyFallbackFn =
    Arc<dyn Fn(&str, &str, u32) -> io::Result<(Snapshot, Vec<u8>)> + Send + Sync>;

#[derive(Debug, Default)]
struct ShellPong {
    msg: String,
    protocol_version: u32,
    role: String,
    display_backend: String,
}

impl ShellPong {
    fn from_json(v: &JsonValue) -> Self {
        Self {
            msg: v
                .get("msg")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .into(),
            protocol_version: v
                .get("protocol_version")
                .and_then(JsonValue::as_u64)
                .unwrap_or(0) as u32,
            role: v
                .get("role")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .into(),
            display_backend: v
                .get("display_backend")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .into(),
        }
    }
}

#[derive(Debug, Default)]
struct ShellSnapshotMeta {
    node_flags_hex: String,
    window_packages: Vec<String>,
    node_pkg_overrides: HashMap<String, String>,
    screenshot_status: String,
    display_backend: String,
    fallback_reason: Option<String>,
}

impl ShellSnapshotMeta {
    fn from_json(v: &JsonValue) -> Self {
        let window_packages = v
            .get("window_packages")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let node_pkg_overrides = v
            .get("node_pkg_overrides")
            .and_then(JsonValue::as_object)
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, val)| val.as_str().map(|s| (k.clone(), s.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            node_flags_hex: v
                .get("node_flags_hex")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .into(),
            window_packages,
            node_pkg_overrides,
            screenshot_status: v
                .get("screenshot_status")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .into(),
            display_backend: v
                .get("display_backend")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .into(),
            fallback_reason: v
                .get("fallback_reason")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }
    }
}

enum HelperFrame {
    SnapshotBin(Vec<u8>),
    JsonResp {
        flags: u8,
        payload: Vec<u8>,
        has_followup: bool,
    },
    ScreenshotBin(Vec<u8>),
    Error(String),
}

pub(crate) struct ShellHelperClient {
    serial: String,
    next_req_id: AtomicU32,
    writer: Mutex<BufWriter<TcpStream>>,
    pending: Arc<Mutex<HashMap<u32, mpsc::Sender<HelperFrame>>>>,
    shutdown_stream: TcpStream,
    launcher_stream: Option<TcpStream>,
    closed: Arc<AtomicBool>,
    screencap_fn: ScreencapFn,
}

impl ShellHelperClient {
    /// Launches `dev.aui.shell.ShellHelperEntry` via ADB Smart Socket reusing the content-addressed
    /// `/data/local/tmp/aui_agent_<hash>.dex` and connects directly over `localabstract:`.
    pub(crate) fn launch(
        serial: &str,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let dex_name = dex_filename();
        let dex_hash = short_hash(AGENT_DEX);
        let remote_dex = format!("/data/local/tmp/{dex_name}");
        adb_client::device_sync_push_if_missing_batch_at(
            adb_client::adb_server_addr(),
            serial,
            &[(&remote_dex, AGENT_DEX)],
            Duration::from_secs(10),
            false,
        )?;

        let seq = NEXT_SOCKET_SEQ.fetch_add(1, Ordering::Relaxed);
        let socket_name = format!("aui_shell_{}_{seq}", std::process::id());
        let launch_cmd = build_shell_helper_launch_cmd(&remote_dex, &socket_name, &dex_hash);
        let launcher_stream = adb_client::device_stream_at(
            adb_client::adb_server_addr(),
            serial,
            &format!("shell:{launch_cmd}"),
            Duration::from_secs(5),
            false,
        )?;
        let _ = launcher_stream.set_read_timeout(None);

        let stream = match wait_for_helper_socket(serial, &socket_name, HELPER_LAUNCH_TIMEOUT) {
            Ok(s) => s,
            Err(e) => {
                let _ = launcher_stream.shutdown(Shutdown::Both);
                return Err(e);
            }
        };

        let screencap_fn: ScreencapFn = Arc::new(capture_screencap_fast);
        let (client, event_rx) = Self::from_connected_stream(
            stream,
            Some(launcher_stream),
            serial.to_string(),
            wake,
            screencap_fn,
        )?;
        if let Err(e) = client.ping() {
            client.close_sync();
            return Err(e);
        }
        Ok((client, event_rx))
    }

    pub(crate) fn from_connected_stream(
        stream: TcpStream,
        launcher_stream: Option<TcpStream>,
        serial: String,
        wake: Option<WakeCallback>,
        screencap_fn: ScreencapFn,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));
        let reader_sock = stream.try_clone()?;
        let shutdown_stream = stream.try_clone()?;

        let pending: Arc<Mutex<HashMap<u32, mpsc::Sender<HelperFrame>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let (event_tx, event_rx) = mpsc::channel();

        let pending_r = pending.clone();
        let closed_r = closed.clone();
        thread::Builder::new()
            .name("aui-shell-reader".into())
            .spawn(move || {
                let mut reader = BufReader::with_capacity(64 * 1024, reader_sock);
                let mut reassembler = FragmentReassembler::new();
                let err_reason: String = loop {
                    let (hdr, chunk) = match read_v2_frame(&mut reader) {
                        Ok(v) => v,
                        Err(e) => break e.to_string(),
                    };
                    let frame = match reassembler.push(hdr, chunk) {
                        Ok(Some(f)) => f,
                        Ok(None) => continue,
                        Err(e) => break e.to_string(),
                    };
                    match frame.msg_type {
                        MSG_PUSH_EVENT => {
                            if let Ok(env) =
                                decode_v2_json_payload::<JsonValue>(frame.flags, &frame.payload)
                                && env.get("msg").and_then(JsonValue::as_str) == Some("PageChanged")
                                && event_tx
                                    .send(SessionEvent::PageChanged {
                                        reason: env
                                            .get("reason")
                                            .and_then(JsonValue::as_str)
                                            .unwrap_or("accessibility")
                                            .to_string(),
                                    })
                                    .is_ok()
                                && let Some(cb) = &wake
                            {
                                cb();
                            }
                        }
                        MSG_SNAPSHOT_BIN => {
                            let has_more =
                                (frame.flags & inspector_protocol::FLAG_HAS_FOLLOWUP) != 0;
                            let tx = pending_r.lock().ok().and_then(|mut m| {
                                if has_more {
                                    m.get(&frame.req_id).cloned()
                                } else {
                                    m.remove(&frame.req_id)
                                }
                            });
                            if let Some(tx) = tx {
                                let _ = tx.send(HelperFrame::SnapshotBin(frame.payload));
                            }
                        }
                        MSG_JSON_RESP => {
                            let has_followup =
                                (frame.flags & inspector_protocol::FLAG_HAS_FOLLOWUP) != 0;
                            let tx = pending_r.lock().ok().and_then(|mut m| {
                                if has_followup {
                                    m.get(&frame.req_id).cloned()
                                } else {
                                    m.remove(&frame.req_id)
                                }
                            });
                            if let Some(tx) = tx {
                                let _ = tx.send(HelperFrame::JsonResp {
                                    flags: frame.flags,
                                    payload: frame.payload,
                                    has_followup,
                                });
                            }
                        }
                        MSG_SCREENSHOT_BIN => {
                            let tx = pending_r
                                .lock()
                                .ok()
                                .and_then(|mut m| m.remove(&frame.req_id));
                            if let Some(tx) = tx {
                                let _ = tx.send(HelperFrame::ScreenshotBin(frame.payload));
                            }
                        }
                        _ => {}
                    }
                };
                closed_r.store(true, Ordering::Release);
                if let Ok(mut map) = pending_r.lock() {
                    for (_, tx) in map.drain() {
                        let _ = tx.send(HelperFrame::Error(err_reason.clone()));
                    }
                }
            })?;

        Ok((
            Self {
                serial,
                next_req_id: AtomicU32::new(1),
                writer: Mutex::new(BufWriter::with_capacity(16 * 1024, stream)),
                pending,
                shutdown_stream,
                launcher_stream,
                closed,
                screencap_fn,
            },
            event_rx,
        ))
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn alloc_req_id(&self) -> u32 {
        loop {
            let id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                return id;
            }
        }
    }

    fn send_json_request(
        &self,
        flags: u8,
        payload: &[u8],
    ) -> io::Result<(u32, mpsc::Receiver<HelperFrame>)> {
        if self.is_closed() {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "ShellHelper connection closed",
            ));
        }
        let req_id = self.alloc_req_id();
        let (tx, rx) = mpsc::channel();
        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| io::Error::other("shell helper pending lock poisoned"))?;
            map.insert(req_id, tx);
        }
        let write_res = {
            let mut w = self
                .writer
                .lock()
                .map_err(|_| io::Error::other("shell helper writer lock poisoned"))?;
            write_v2_frame(&mut *w, flags, MSG_JSON_REQ, req_id, payload)
        };
        if let Err(e) = write_res {
            if let Ok(mut map) = self.pending.lock() {
                map.remove(&req_id);
            }
            self.closed.store(true, Ordering::Release);
            return Err(e);
        }
        Ok((req_id, rx))
    }

    pub(crate) fn ping(&self) -> io::Result<()> {
        let (req_id, rx) = self.send_json_request(FLAG_HIGH_PRIO, br#"{"cmd":"Ping"}"#)?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(HelperFrame::JsonResp { flags, payload, .. }) => {
                let raw: JsonValue = decode_v2_json_payload(flags, &payload)?;
                let pong = ShellPong::from_json(&raw);
                if pong.msg != "Pong" || pong.role != "shell_helper" || pong.protocol_version < 2 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "unexpected ShellHelper Pong: msg={} role={} v={} backend={}",
                            pong.msg, pong.role, pong.protocol_version, pong.display_backend
                        ),
                    ));
                }
                Ok(())
            }
            Ok(HelperFrame::Error(e)) => Err(io::Error::other(e)),
            Ok(_) => Err(io::Error::other("unexpected frame for ShellHelper Ping")),
            Err(e) => {
                if let Ok(mut m) = self.pending.lock() {
                    m.remove(&req_id);
                }
                Err(io::Error::new(io::ErrorKind::TimedOut, e.to_string()))
            }
        }
    }

    pub(crate) fn set_auto_sync(&self, enabled: bool) -> io::Result<()> {
        let body = format!(r#"{{"cmd":"SetAutoSync","enabled":{enabled}}}"#);
        let (req_id, rx) = self.send_json_request(FLAG_HIGH_PRIO, body.as_bytes())?;
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(HelperFrame::JsonResp { .. }) => Ok(()),
            Ok(HelperFrame::Error(e)) => Err(io::Error::other(e)),
            Ok(_) => Err(io::Error::other("unexpected SetAutoSync reply")),
            Err(e) => {
                if let Ok(mut m) = self.pending.lock() {
                    m.remove(&req_id);
                }
                Err(io::Error::new(io::ErrorKind::TimedOut, e.to_string()))
            }
        }
    }

    pub(crate) fn fetch_snapshot(
        &self,
        package_name: &str,
        pid: u32,
        include_screenshot: bool,
        force_display_denied: bool,
    ) -> io::Result<(Snapshot, Vec<u8>, ShellSnapshotTelemetry)> {
        let req_json = serde_json::json!({
            "cmd": "GetShellSnapshot",
            "package_name": package_name,
            "pid": pid,
            "include_screenshot": include_screenshot,
            "force_display_denied": force_display_denied,
        });
        let req_bytes = serde_json::to_vec(&req_json)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let (req_id, rx) = self.send_json_request(0, &req_bytes)?;

        let recv_step = |label: &str| -> io::Result<HelperFrame> {
            match rx.recv_timeout(HELPER_RPC_TIMEOUT) {
                Ok(HelperFrame::Error(e)) => {
                    Err(io::Error::other(format!("ShellHelper {label}: {e}")))
                }
                Ok(frame) => Ok(frame),
                Err(e) => {
                    if let Ok(mut m) = self.pending.lock() {
                        m.remove(&req_id);
                    }
                    Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("ShellHelper {label} timed out: {e}"),
                    ))
                }
            }
        };

        let tree_bin = match recv_step("tree")? {
            HelperFrame::SnapshotBin(b) => b,
            HelperFrame::JsonResp { flags, payload, .. } => {
                let text = String::from_utf8_lossy(&payload);
                return Err(io::Error::other(format!(
                    "ShellHelper returned JSON error (flags={flags}): {text}"
                )));
            }
            _ => return Err(io::Error::other("unexpected frame before SnapshotBin")),
        };
        let (mut snapshot, _) = decode_snapshot_bin(&tree_bin)?;

        let (meta, has_shot_frame) = match recv_step("meta")? {
            HelperFrame::JsonResp {
                flags,
                payload,
                has_followup,
            } => {
                let raw: JsonValue = decode_v2_json_payload(flags, &payload)?;
                (ShellSnapshotMeta::from_json(&raw), has_followup)
            }
            _ => {
                return Err(io::Error::other(
                    "expected ShellSnapshotMeta after SnapshotBin",
                ));
            }
        };

        populate_readonly_node_properties(&mut snapshot, &meta);

        let mut shot_bytes = Vec::new();
        let mut used_virtual_display = false;
        let mut screenshot_fallback = false;
        let fallback_reason = meta.fallback_reason.clone();

        if has_shot_frame {
            match recv_step("screenshot")? {
                HelperFrame::ScreenshotBin(b) => {
                    shot_bytes = b;
                    used_virtual_display = !shot_bytes.is_empty();
                }
                _ => return Err(io::Error::other("expected ScreenshotBin followup")),
            }
        }

        if include_screenshot && (!used_virtual_display || meta.screenshot_status == "fallback") {
            screenshot_fallback = true;
            used_virtual_display = false;
            shot_bytes = (self.screencap_fn)(&self.serial).unwrap_or_default();
        }

        let telemetry = ShellSnapshotTelemetry {
            used_shell_helper: true,
            used_virtual_display,
            display_backend: if meta.display_backend.is_empty() {
                "unknown".into()
            } else {
                meta.display_backend
            },
            screenshot_fallback,
            fallback_reason,
        };
        Ok((snapshot, shot_bytes, telemetry))
    }

    pub(crate) fn close_sync(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        // Best-effort graceful Shutdown frame so ShellHelperEntry releases UiAutomation & VirtualDisplay
        if let Ok(mut w) = self.writer.lock() {
            let _ = self
                .shutdown_stream
                .set_write_timeout(Some(Duration::from_millis(150)));
            let req_id = self.alloc_req_id();
            let _ = write_v2_frame(
                &mut *w,
                FLAG_HIGH_PRIO,
                MSG_JSON_REQ,
                req_id,
                br#"{"cmd":"Shutdown"}"#,
            );
            let _ = w.flush();
        }
        let _ = self.shutdown_stream.shutdown(Shutdown::Both);
        if let Some(launcher) = &self.launcher_stream {
            let _ = launcher.shutdown(Shutdown::Both);
        }
    }
}

impl Drop for ShellHelperClient {
    fn drop(&mut self) {
        self.close_sync();
    }
}

/// Manages `SessionInner::Fallback`: prefers persistent `ShellHelperClient` for sub-100ms
/// snapshots and seamlessly degrades to legacy `uiautomator dump` + `screencap -p` on launch
/// failure or mid-session crash.
pub(crate) struct FallbackController {
    serial: String,
    package_name: String,
    pid: u32,
    helper: Mutex<Option<ShellHelperClient>>,
    last_telemetry: Mutex<ShellSnapshotTelemetry>,
    legacy_fn: LegacyFallbackFn,
}

impl FallbackController {
    pub(crate) fn connect(
        serial: String,
        sdk_int: u32,
        package_name: String,
        pid: u32,
        wake: Option<WakeCallback>,
    ) -> (Self, mpsc::Receiver<SessionEvent>) {
        // `aui_agent.dex` targets min-api 26; skip Helper on API < 26 devices.
        if (sdk_int == 0 || sdk_int >= 26)
            && let Ok((client, rx)) = ShellHelperClient::launch(&serial, wake)
        {
            return (
                Self {
                    serial,
                    package_name,
                    pid,
                    helper: Mutex::new(Some(client)),
                    last_telemetry: Mutex::new(ShellSnapshotTelemetry {
                        used_shell_helper: true,
                        display_backend: "initializing".into(),
                        ..Default::default()
                    }),
                    legacy_fn: Arc::new(capture_fallback_snapshot),
                },
                rx,
            );
        }
        let (_tx, rx) = mpsc::channel();
        (
            Self {
                serial,
                package_name,
                pid,
                helper: Mutex::new(None),
                last_telemetry: Mutex::new(ShellSnapshotTelemetry {
                    used_shell_helper: false,
                    display_backend: "legacy_cli".into(),
                    screenshot_fallback: true,
                    ..Default::default()
                }),
                legacy_fn: Arc::new(capture_fallback_snapshot),
            },
            rx,
        )
    }

    #[cfg(test)]
    pub(crate) fn from_parts_for_test(
        serial: String,
        package_name: String,
        pid: u32,
        helper: Option<ShellHelperClient>,
        legacy_fn: LegacyFallbackFn,
    ) -> Self {
        Self {
            serial,
            package_name,
            pid,
            helper: Mutex::new(helper),
            last_telemetry: Mutex::new(ShellSnapshotTelemetry::default()),
            legacy_fn,
        }
    }

    pub(crate) fn is_helper_active(&self) -> bool {
        self.helper
            .lock()
            .ok()
            .is_some_and(|g| g.as_ref().is_some_and(|c| !c.is_closed()))
    }

    pub(crate) fn last_telemetry(&self) -> ShellSnapshotTelemetry {
        self.last_telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub(crate) fn set_auto_sync(&self, enabled: bool) -> io::Result<()> {
        if let Ok(guard) = self.helper.lock()
            && let Some(client) = guard.as_ref()
            && !client.is_closed()
        {
            return client.set_auto_sync(enabled);
        }
        Ok(())
    }

    pub(crate) fn fetch_snapshot(
        &self,
        include_screenshot: bool,
        force_display_denied: bool,
    ) -> io::Result<(Snapshot, Vec<u8>, ShellSnapshotTelemetry)> {
        let env_force_denied = std::env::var("AUI_SHELL_FORCE_DISPLAY_DENIED")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let effective_force = force_display_denied || env_force_denied;

        let helper_attempt = {
            let mut guard = self
                .helper
                .lock()
                .map_err(|_| io::Error::other("fallback helper lock poisoned"))?;
            if let Some(client) = guard.as_ref() {
                match client.fetch_snapshot(
                    &self.package_name,
                    self.pid,
                    include_screenshot,
                    effective_force,
                ) {
                    Ok(res) => Some(res),
                    Err(_) => {
                        // Helper crashed or socket broke: clean up handle and degrade seamlessly to legacy CLI
                        if let Some(dead) = guard.take() {
                            dead.close_sync();
                        }
                        None
                    }
                }
            } else {
                None
            }
        };

        if let Some((snap, shot, telemetry)) = helper_attempt {
            if let Ok(mut t) = self.last_telemetry.lock() {
                *t = telemetry.clone();
            }
            return Ok((snap, shot, telemetry));
        }

        let (snap, shot) = (self.legacy_fn)(&self.serial, &self.package_name, self.pid)?;
        let shot_out = if include_screenshot { shot } else { Vec::new() };
        let telemetry = ShellSnapshotTelemetry {
            used_shell_helper: false,
            used_virtual_display: false,
            display_backend: "legacy_cli".into(),
            screenshot_fallback: true,
            fallback_reason: Some(
                "ShellHelper unavailable; used legacy uiautomator + screencap".into(),
            ),
        };
        if let Ok(mut t) = self.last_telemetry.lock() {
            *t = telemetry.clone();
        }
        Ok((snap, shot_out, telemetry))
    }

    pub(crate) fn fetch_snapshot_progressive(
        &self,
        include_screenshot: bool,
    ) -> io::Result<ProgressiveSnapshot> {
        let (snapshot, shot, _) = self.fetch_snapshot(include_screenshot, false)?;
        let screenshot_rx = (!shot.is_empty()).then(|| {
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(Ok(ScreenshotUpdate::Full(shot)));
            rx
        });
        Ok(ProgressiveSnapshot {
            snapshot,
            used_delta: false,
            wire_bytes: 0,
            req_id: 0,
            screenshot_rx,
        })
    }

    pub(crate) fn close_sync(&self) {
        if let Ok(mut guard) = self.helper.lock()
            && let Some(client) = guard.take()
        {
            client.close_sync();
        }
    }
}

impl Drop for FallbackController {
    fn drop(&mut self) {
        self.close_sync();
    }
}

pub(crate) fn build_shell_helper_launch_cmd(
    remote_dex: &str,
    socket_name: &str,
    dex_hash: &str,
) -> String {
    format!(
        "chmod 444 {remote_dex} 2>/dev/null || true; \
         CLASSPATH={remote_dex} exec app_process -Xnoimage-dex2oat / dev.aui.shell.ShellHelperEntry \
         {socket_name} --connect-timeout-ms=8000 --idle-timeout-ms=120000 --dex-hash={dex_hash}"
    )
}

fn wait_for_helper_socket(
    serial: &str,
    socket_name: &str,
    timeout: Duration,
) -> io::Result<TcpStream> {
    let service = format!("localabstract:{socket_name}");
    let deadline = Instant::now() + timeout;
    let mut attempt = 0usize;
    loop {
        match adb_client::device_stream_at(
            adb_client::adb_server_addr(),
            serial,
            &service,
            Duration::from_millis(400),
            false,
        ) {
            Ok(stream) => return Ok(stream),
            Err(e) => {
                if Instant::now() >= deadline {
                    return Err(e);
                }
                let wait = HELPER_CONNECT_POLL_MS[attempt.min(HELPER_CONNECT_POLL_MS.len() - 1)];
                attempt += 1;
                thread::sleep(Duration::from_millis(wait));
            }
        }
    }
}

fn decode_hex_flags(hex: &str) -> Vec<u8> {
    let bytes = hex.as_bytes();
    let pairs = bytes.len() / 2;
    let mut out = Vec::with_capacity(pairs);
    for i in 0..pairs {
        let hi = (bytes[i * 2] as char).to_digit(16);
        let lo = (bytes[i * 2 + 1] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => out.push(((h << 4) | l) as u8),
            _ => out.push(0),
        }
    }
    out
}

fn populate_readonly_node_properties(snapshot: &mut Snapshot, meta: &ShellSnapshotMeta) {
    let flags = decode_hex_flags(&meta.node_flags_hex);
    let node_count = snapshot.nodes.len();
    let mut map = HashMap::with_capacity(node_count);

    for idx in 0..node_count {
        let n = snapshot.nodes[idx];
        let mut props: Vec<PropertyItem> = Vec::with_capacity(6);
        let f = flags.get(idx).copied().unwrap_or(0);
        let mut state_tokens = Vec::new();
        if (f & FLAG_CLICKABLE) != 0 {
            state_tokens.push("clickable");
        }
        if (f & FLAG_LONG_CLICKABLE) != 0 {
            state_tokens.push("longClick");
        }
        if (f & FLAG_DISABLED) != 0 {
            state_tokens.push("disabled");
        }
        if (f & FLAG_SELECTED) != 0 {
            state_tokens.push("selected");
        }
        if (f & FLAG_FOCUSABLE) != 0 {
            state_tokens.push("focusable");
        }
        if (f & FLAG_CHECKED) != 0 {
            state_tokens.push("checked");
        }
        if !state_tokens.is_empty() {
            props.push(ro_prop(
                "interaction_state",
                "State",
                PropertyGroup::Identity,
                PropertyValue::String(state_tokens.join(" ")),
            ));
        }
        if let Some(desc) = snapshot.opt_str_at(n.content_desc)
            && !desc.is_empty()
        {
            props.push(ro_prop(
                "content_desc",
                "ContentDesc",
                PropertyGroup::Identity,
                PropertyValue::String(desc.to_string()),
            ));
        }
        let pkg = meta
            .node_pkg_overrides
            .get(&idx.to_string())
            .map(String::as_str)
            .or_else(|| {
                meta.window_packages
                    .get(n.window_idx as usize)
                    .map(String::as_str)
            });
        if let Some(p) = pkg
            && !p.is_empty()
        {
            props.push(ro_prop(
                "package",
                "Package",
                PropertyGroup::Identity,
                PropertyValue::String(p.to_string()),
            ));
        }
        props.push(ro_prop(
            "width",
            "Width (px)",
            PropertyGroup::Layout,
            PropertyValue::Int(n.bounds.width() as i64),
        ));
        props.push(ro_prop(
            "height",
            "Height (px)",
            PropertyGroup::Layout,
            PropertyValue::Int(n.bounds.height() as i64),
        ));
        if let Some(text) = snapshot.opt_str_at(n.text_preview)
            && !text.is_empty()
        {
            props.push(ro_prop(
                "text",
                "Text",
                PropertyGroup::Typography,
                PropertyValue::String(text.to_string()),
            ));
        }
        // Keep READONLY_REASON linked consistently
        debug_assert!(
            props
                .iter()
                .all(|p| !p.editable && p.readonly_reason.as_deref() == Some(READONLY_REASON))
        );
        map.insert(n.node_id, props);
    }

    snapshot.read_only_mode = true;
    snapshot.node_properties = map;
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{
        FLAG_HAS_FOLLOWUP, NO_IDX, NodeBuildInput, NodeKind, Rect, SnapshotBuilder, WindowKind,
        encode_snapshot_bin,
    };
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    fn sample_shell_snapshot(pkg: &str, pid: u32, title_text: &str) -> Snapshot {
        let mut b = SnapshotBuilder::new(pkg, pid, 1080, 2400, 3.0).read_only_mode(true);
        let w = b.begin_window(
            1,
            WindowKind::Activity,
            pkg,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
        );
        let root = b.push_node(
            w,
            NO_IDX,
            0,
            NodeBuildInput {
                node_id: 1,
                kind: NodeKind::XmlView,
                class_name: "android.widget.FrameLayout",
                simple_name: "FrameLayout",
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
            vec![],
        );
        let btn = b.push_node(
            w,
            root,
            1,
            NodeBuildInput {
                node_id: 2,
                kind: NodeKind::XmlView,
                class_name: "android.widget.Button",
                simple_name: "Button",
                res_id_name: Some("btn_action"),
                source_layout_res: None,
                fragment_name: None,
                compose_source: None,
                text_preview: Some(title_text),
                content_desc: Some("Action Button"),
                transparent_bg: false,
                bounds: Rect {
                    left: 40,
                    top: 200,
                    right: 440,
                    bottom: 320,
                },
                visible: true,
            },
            vec![],
        );
        b.finish_node(btn);
        b.finish_node(root);
        b.end_window(w);
        b.build()
    }

    #[test]
    fn shell_helper_client_loopback_roundtrip_page_push_display_denial_and_shutdown() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let saw_shutdown = Arc::new(AtomicBool::new(false));
        let saw_shutdown_s = saw_shutdown.clone();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let snap =
                sample_shell_snapshot("com.example.inspectordemo.release", 777, "Hello Release");
            let snap_bin = encode_snapshot_bin(&snap, true);
            let fake_jpeg = b"\xFF\xD8\xFF\xE0mock-jpeg-payload\xFF\xD9";

            while let Ok((hdr, payload)) = read_v2_frame(&mut sock) {
                let req: serde_json::Value = serde_json::from_slice(&payload).unwrap();
                match req["cmd"].as_str().unwrap_or("") {
                    "Ping" => {
                        let pong = br#"{"msg":"Pong","protocol_version":2,"role":"shell_helper","display_ready":true,"display_backend":"surface_control"}"#;
                        write_v2_frame(&mut sock, FLAG_HIGH_PRIO, MSG_JSON_RESP, hdr.req_id, pong)
                            .unwrap();
                    }
                    "SetAutoSync" => {
                        let ack = br#"{"msg":"ResetDone","ok":true,"restored_count":0}"#;
                        write_v2_frame(&mut sock, FLAG_HIGH_PRIO, MSG_JSON_RESP, hdr.req_id, ack)
                            .unwrap();
                        let push = br#"{"msg":"PageChanged","reason":"window_state_changed"}"#;
                        write_v2_frame(&mut sock, 0, MSG_PUSH_EVENT, 0, push).unwrap();
                    }
                    "GetShellSnapshot" => {
                        let denied = req["force_display_denied"].as_bool().unwrap_or(false);
                        write_v2_frame(
                            &mut sock,
                            FLAG_HAS_FOLLOWUP,
                            MSG_SNAPSHOT_BIN,
                            hdr.req_id,
                            &snap_bin,
                        )
                        .unwrap();
                        if denied {
                            let meta = br#"{"msg":"ShellSnapshotMeta","node_flags_hex":"0035","window_packages":["com.example.inspectordemo.release"],"node_pkg_overrides":{},"screenshot_status":"fallback","display_backend":"denied","fallback_reason":"SecurityException: VirtualDisplay denied"}"#;
                            write_v2_frame(&mut sock, 0, MSG_JSON_RESP, hdr.req_id, meta).unwrap();
                        } else {
                            let meta = br#"{"msg":"ShellSnapshotMeta","node_flags_hex":"0035","window_packages":["com.example.inspectordemo.release"],"node_pkg_overrides":{},"screenshot_status":"ok","display_backend":"surface_control"}"#;
                            write_v2_frame(
                                &mut sock,
                                FLAG_HAS_FOLLOWUP,
                                MSG_JSON_RESP,
                                hdr.req_id,
                                meta,
                            )
                            .unwrap();
                            write_v2_frame(&mut sock, 0, MSG_SCREENSHOT_BIN, hdr.req_id, fake_jpeg)
                                .unwrap();
                        }
                    }
                    "Shutdown" => {
                        saw_shutdown_s.store(true, Ordering::SeqCst);
                        let ack = br#"{"msg":"ResetDone","ok":true,"restored_count":0}"#;
                        let _ = write_v2_frame(
                            &mut sock,
                            FLAG_HIGH_PRIO,
                            MSG_JSON_RESP,
                            hdr.req_id,
                            ack,
                        );
                        break;
                    }
                    other => panic!("unexpected cmd: {other}"),
                }
            }
        });

        let screencap_calls = Arc::new(AtomicUsize::new(0));
        let sc_calls_cb = screencap_calls.clone();
        let mock_png = b"\x89PNG\r\n\x1a\nfallback-png".to_vec();
        let mock_png_ret = mock_png.clone();
        let screencap_fn: ScreencapFn = Arc::new(move |_serial| {
            sc_calls_cb.fetch_add(1, Ordering::SeqCst);
            Ok(mock_png_ret.clone())
        });

        let wake_hits = Arc::new(AtomicUsize::new(0));
        let wake_hits_cb = wake_hits.clone();
        let wake: WakeCallback = Arc::new(move || {
            wake_hits_cb.fetch_add(1, Ordering::SeqCst);
        });

        let stream = TcpStream::connect(addr).unwrap();
        let (client, event_rx) = ShellHelperClient::from_connected_stream(
            stream,
            None,
            "loopback-dev".into(),
            Some(wake),
            screencap_fn,
        )
        .unwrap();
        client.ping().unwrap();

        // 1. Normal fast VirtualDisplay snapshot
        let (snap1, shot1, tel1) = client
            .fetch_snapshot("com.example.inspectordemo.release", 777, true, false)
            .unwrap();
        assert!(snap1.read_only_mode);
        assert!(tel1.used_shell_helper);
        assert!(tel1.used_virtual_display);
        assert!(!tel1.screenshot_fallback);
        assert_eq!(tel1.display_backend, "surface_control");
        assert!(shot1.starts_with(b"\xFF\xD8\xFF"));
        assert_eq!(screencap_calls.load(Ordering::SeqCst), 0);

        // Verify read-only node properties reconstructed from compact flags_hex (0x35 = clickable|disabled|focusable|checked)
        let btn_props = snap1.node_properties(2);
        let state_prop = btn_props
            .iter()
            .find(|p| p.key == "interaction_state")
            .unwrap();
        assert_eq!(
            state_prop.value.display_text(),
            "clickable disabled focusable checked"
        );
        assert!(btn_props.iter().all(|p| !p.editable));

        // 2. Simulated VirtualDisplay permission denied -> seamless fallback to screencap (0 error!)
        let (snap2, shot2, tel2) = client
            .fetch_snapshot("com.example.inspectordemo.release", 777, true, true)
            .unwrap();
        assert!(tel2.used_shell_helper);
        assert!(!tel2.used_virtual_display);
        assert!(tel2.screenshot_fallback);
        assert_eq!(tel2.display_backend, "denied");
        assert!(
            tel2.fallback_reason
                .as_deref()
                .is_some_and(|r| r.contains("SecurityException"))
        );
        assert_eq!(shot2, mock_png);
        assert_eq!(screencap_calls.load(Ordering::SeqCst), 1);
        assert_eq!(snap2.nodes.len(), 2);

        // 3. AutoSync PageChanged push triggers WakeCallback
        client.set_auto_sync(true).unwrap();
        let ev = event_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            ev,
            SessionEvent::PageChanged { reason } if reason == "window_state_changed"
        ));
        assert!(wake_hits.load(Ordering::SeqCst) >= 1);

        // 4. Clean Shutdown frame delivered on close_sync
        client.close_sync();
        assert!(client.is_closed());
        server.join().unwrap();
        assert!(
            saw_shutdown.load(Ordering::SeqCst),
            "close_sync must send graceful Shutdown frame before closing socket"
        );
    }

    #[test]
    fn fallback_controller_degrades_seamlessly_to_legacy_uiautomator_when_helper_crashes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            // Simulate abrupt ShellHelper process crash right after connect
            drop(sock);
        });

        let stream = TcpStream::connect(addr).unwrap();
        let (client, _rx) = ShellHelperClient::from_connected_stream(
            stream,
            None,
            "crash-dev".into(),
            None,
            Arc::new(|_| Ok(Vec::new())),
        )
        .unwrap();
        server.join().unwrap();
        // Give reader thread a brief moment to observe EOF
        thread::sleep(Duration::from_millis(20));

        let legacy_calls = Arc::new(AtomicUsize::new(0));
        let legacy_calls_cb = legacy_calls.clone();
        let legacy_fn: LegacyFallbackFn = Arc::new(move |_serial, pkg, pid| {
            legacy_calls_cb.fetch_add(1, Ordering::SeqCst);
            Ok((
                sample_shell_snapshot(pkg, pid, "Legacy Fallback Root"),
                b"\x89PNG\r\n\x1a\nlegacy".to_vec(),
            ))
        });

        let ctrl = FallbackController::from_parts_for_test(
            "crash-dev".into(),
            "com.example.inspectordemo.release".into(),
            888,
            Some(client),
            legacy_fn,
        );

        let (snap, shot, tel) = ctrl.fetch_snapshot(true, false).unwrap();
        assert!(!tel.used_shell_helper);
        assert!(!tel.used_virtual_display);
        assert!(tel.screenshot_fallback);
        assert_eq!(tel.display_backend, "legacy_cli");
        assert_eq!(shot, b"\x89PNG\r\n\x1a\nlegacy");
        assert_eq!(
            snap.get_node(2).unwrap().text_preview(),
            Some("Legacy Fallback Root")
        );
        assert_eq!(legacy_calls.load(Ordering::SeqCst), 1);
        assert!(!ctrl.is_helper_active());
    }
}
