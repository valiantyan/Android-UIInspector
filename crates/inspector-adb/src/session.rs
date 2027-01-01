use crate::WakeCallback;
use crate::adb_client;
use crate::agent_assets::{AGENT_DEX, LOADER_ARM64, LOADER_ARMV7, loader_for_abi, short_hash};
use crate::discovery::{DeviceInfo, ProcessInfo};
use crate::probe_deploy::{
    SingleShellAbiMode, agent_poll_backoff_ms, build_run_as_prefix,
    build_single_shell_deploy_and_attach_cmd, dex_filename, format_attach_agent_invocation,
    loader_filename, parse_need_push_abi, push_probe_pair_for_abi, validate_package_name,
    validate_process_name,
};
use crate::shell_helper::{FallbackController, ShellSnapshotTelemetry};
use crate::transport_v1::LegacyV1Client;
use crate::transport_v2::{MuxClient, NodePropsHandle, ProgressiveSnapshot, ScreenshotUpdate};
use inspector_protocol::{
    AgentMessage, AgentRequest, FRAME_JSON, LegacyUiNode, NetworkRecord, PROTOCOL_VERSION,
    PropertyItem, PropertyValue, Rect, Snapshot, read_json_frame, write_frame,
};
use std::io;
use std::net::TcpStream;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum SessionEvent {
    PageChanged {
        reason: String,
    },
    NetworkEvent(Box<NetworkRecord>),
    NetworkBodyReady {
        request_id: u64,
        is_response: bool,
        body: Arc<str>,
    },
    Disconnected {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionMode {
    AgentAttached,
    ReadOnlyFallback { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeHandshake {
    pub protocol_version: u32,
    pub probe_hash: Option<String>,
}

pub fn check_probe_mismatch(
    handshake: &ProbeHandshake,
    expected_proto: u32,
    expected_dex_hash: &str,
) -> Option<String> {
    if handshake.protocol_version != expected_proto {
        return Some(format!(
            "探针协议版本不一致 (端侧 v{}, 桌面 v{expected_proto})，建议重启目标 App 以加载最新探针",
            handshake.protocol_version
        ));
    }
    if handshake.probe_hash.as_deref() != Some(expected_dex_hash) {
        let remote = handshake.probe_hash.as_deref().unwrap_or("legacy");
        return Some(format!(
            "探针构建版本不一致 (端侧 {remote}, 桌面 {expected_dex_hash})，建议重启目标 App 以更新探针"
        ));
    }
    None
}

/// Phase timing breakdown captured during `connect_auto_with_breakdown` for WP-11 benchmarking.
#[derive(Debug, Clone, Default)]
pub struct AttachPhaseBreakdown {
    pub reused_existing: bool,
    pub prepush_hit: bool,
    pub direct_probe_ms: f64,
    pub single_shell_deploy_ms: f64,
    pub fallback_sync_ms: f64,
    pub wait_ready_ms: f64,
    pub total_ms: f64,
}

enum AgentClient {
    V1(LegacyV1Client),
    V2(MuxClient),
}

impl AgentClient {
    fn from_negotiated_stream(
        stream: TcpStream,
        handshake: &ProbeHandshake,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        if handshake.protocol_version >= PROTOCOL_VERSION {
            let (mux, rx) = MuxClient::from_connected_stream(stream, wake)?;
            Ok((Self::V2(mux), rx))
        } else {
            let (v1, rx) = LegacyV1Client::from_connected_stream(stream, wake)?;
            Ok((Self::V1(v1), rx))
        }
    }

    fn is_v2(&self) -> bool {
        matches!(self, Self::V2(_))
    }

    fn attach(
        device: &DeviceInfo,
        proc: &ProcessInfo,
        wake: Option<WakeCallback>,
    ) -> io::Result<(
        Self,
        mpsc::Receiver<SessionEvent>,
        ProbeHandshake,
        AttachPhaseBreakdown,
    )> {
        let t_total = Instant::now();
        let mut breakdown = AttachPhaseBreakdown::default();

        validate_process_name(&proc.package_name)?;
        let base_pkg = proc
            .package_name
            .split(':')
            .next()
            .unwrap_or(&proc.package_name);
        validate_package_name(base_pkg)?;
        let socket_name = format!("aui_{}", proc.pid);

        // Fast direct reuse over ADB smart-socket (`localabstract:`): zero `adb forward`, ~2-4ms
        let t_direct = Instant::now();
        if let Ok((stream, handshake)) = connect_and_ping_direct(&device.serial, &socket_name) {
            breakdown.direct_probe_ms = t_direct.elapsed().as_secs_f64() * 1000.0;
            breakdown.reused_existing = true;
            breakdown.prepush_hit = true;
            breakdown.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            let (client, rx) = Self::from_negotiated_stream(stream, &handshake, wake)?;
            return Ok((client, rx, handshake, breakdown));
        }
        breakdown.direct_probe_ms = t_direct.elapsed().as_secs_f64() * 1000.0;

        let run_as_prefix = build_run_as_prefix(base_pkg, proc.user_id)?;
        let attach_invocation = format_attach_agent_invocation(proc.pid, &proc.package_name)?;
        let dex_name = dex_filename();

        let is_arm64_device = device.abi.trim().starts_with("arm64");
        let so64 = loader_filename("arm64-v8a", LOADER_ARM64);
        let so32 = loader_filename("armeabi-v7a", LOADER_ARMV7);

        let primary_res = if is_arm64_device {
            Self::single_shell_deploy_and_attach(
                device,
                proc,
                &run_as_prefix,
                SingleShellAbiMode::AutoArm64OrArmv7 {
                    so64: &so64,
                    so32: &so32,
                },
                &dex_name,
                &socket_name,
                &attach_invocation,
                &mut breakdown,
            )
        } else {
            let Some((abi_name, loader_bytes)) = loader_for_abi(&device.abi) else {
                return Err(io::Error::other(format!(
                    "Unsupported device ABI: '{}'",
                    device.abi
                )));
            };
            let so_name = loader_filename(abi_name, loader_bytes);
            Self::single_shell_deploy_and_attach(
                device,
                proc,
                &run_as_prefix,
                SingleShellAbiMode::Fixed {
                    abi: abi_name,
                    so_name: &so_name,
                },
                &dex_name,
                &socket_name,
                &attach_invocation,
                &mut breakdown,
            )
        };

        let mut first_err: Option<io::Error> = None;
        if let Err(err) = primary_res {
            first_err = Some(err);
            // Rare fallback on strict SELinux ROMs where `readlink /proc/<pid>/exe` is empty
            // for a 32-bit process running on an arm64-v8a device.
            if is_arm64_device {
                match Self::single_shell_deploy_and_attach(
                    device,
                    proc,
                    &run_as_prefix,
                    SingleShellAbiMode::Fixed {
                        abi: "armeabi-v7a",
                        so_name: &so32,
                    },
                    &dex_name,
                    &socket_name,
                    &attach_invocation,
                    &mut breakdown,
                ) {
                    Ok(()) => first_err = None,
                    Err(e2) => {
                        first_err.get_or_insert(e2);
                    }
                }
            }
        }

        if let Some(err) = first_err {
            return Err(err);
        }

        let t_wait = Instant::now();
        let (stream, handshake) =
            Self::wait_for_agent(&device.serial, &socket_name, Duration::from_millis(2400))?;
        breakdown.wait_ready_ms = t_wait.elapsed().as_secs_f64() * 1000.0;
        breakdown.total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
        let (client, rx) = Self::from_negotiated_stream(stream, &handshake, wake)?;
        Ok((client, rx, handshake, breakdown))
    }

    #[allow(clippy::too_many_arguments)]
    fn single_shell_deploy_and_attach(
        device: &DeviceInfo,
        proc: &ProcessInfo,
        run_as_prefix: &str,
        abi_mode: SingleShellAbiMode<'_>,
        dex_name: &str,
        socket_name: &str,
        attach_invocation: &str,
        breakdown: &mut AttachPhaseBreakdown,
    ) -> io::Result<()> {
        let cmd = build_single_shell_deploy_and_attach_cmd(
            proc.pid,
            run_as_prefix,
            abi_mode,
            dex_name,
            socket_name,
            attach_invocation,
        );

        let t_shell = Instant::now();
        let out = adb_client::device_shell_text(&device.serial, &cmd, Duration::from_secs(18))?;
        let shell_ms = t_shell.elapsed().as_secs_f64() * 1000.0;

        if out.contains("__AUI_ATTACHED__") {
            breakdown.prepush_hit = true;
            breakdown.single_shell_deploy_ms += shell_ms;
            return Ok(());
        }

        // Pre-push miss (e.g., standalone `connect_auto` without `DeviceRegistry` or cleared `/data/local/tmp`):
        // push only the missing pair over a single `sync:` stream and execute the single-shell attach.
        if let Some(missing_abi) = parse_need_push_abi(&out) {
            let Some((abi_name, loader_bytes)) = loader_for_abi(missing_abi) else {
                return Err(io::Error::other(format!(
                    "Unsupported detected ABI for on-demand push: '{missing_abi}'"
                )));
            };
            let t_sync = Instant::now();
            push_probe_pair_for_abi(&device.serial, abi_name, loader_bytes)?;
            breakdown.fallback_sync_ms += t_sync.elapsed().as_secs_f64() * 1000.0;

            let t_shell2 = Instant::now();
            let out2 =
                adb_client::device_shell_text(&device.serial, &cmd, Duration::from_secs(18))?;
            breakdown.single_shell_deploy_ms +=
                shell_ms + t_shell2.elapsed().as_secs_f64() * 1000.0;
            if out2.contains("__AUI_ATTACHED__") {
                return Ok(());
            }
            let detail = extract_abs_dir(&out2).unwrap_or_else(|| out2.trim().to_string());
            return Err(io::Error::other(format!("attach-agent failed: {detail}")));
        }

        breakdown.single_shell_deploy_ms += shell_ms;
        let detail = extract_abs_dir(&out).unwrap_or_else(|| out.trim().to_string());
        Err(io::Error::other(format!("attach-agent failed: {detail}")))
    }

    fn wait_for_agent(
        serial: &str,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<(TcpStream, ProbeHandshake)> {
        let deadline = Instant::now() + timeout;
        let mut attempt = 0usize;
        loop {
            match connect_and_ping_direct(serial, socket_name) {
                Ok(res) => return Ok(res),
                Err(e) => {
                    if Instant::now() >= deadline {
                        return Err(e);
                    }
                    let wait_ms = agent_poll_backoff_ms(attempt);
                    attempt += 1;
                    thread::sleep(Duration::from_millis(wait_ms));
                }
            }
        }
    }

    fn request(&self, req: &AgentRequest) -> io::Result<(AgentMessage, Option<Vec<u8>>)> {
        self.request_with_timeout(req, Duration::from_secs(8))
    }

    fn request_with_timeout(
        &self,
        req: &AgentRequest,
        timeout: Duration,
    ) -> io::Result<(AgentMessage, Option<Vec<u8>>)> {
        match self {
            Self::V1(v1) => v1.request_with_timeout(req, timeout),
            Self::V2(v2) => {
                let high_prio = !matches!(
                    req,
                    AgentRequest::GetSnapshot { .. }
                        | AgentRequest::GetNetworkHistory
                        | AgentRequest::RescanNetworkClients
                );
                let msg = v2.request_json(req, high_prio, timeout)?;
                Ok((msg, None))
            }
        }
    }

    fn close_sync(&self) {
        match self {
            Self::V1(v1) => v1.close_sync(),
            Self::V2(v2) => v2.close_sync(),
        }
    }
}

fn extract_abs_dir(output: &str) -> Option<String> {
    output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with('/'))
        .map(str::to_string)
}

fn ping_stream(mut stream: TcpStream) -> io::Result<(TcpStream, ProbeHandshake)> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
    // Advertise Wire v2 support inside the v1 Ping handshake so v2 probes upgrade atomically
    // before registering push listeners, while legacy v1 probes ignore the extra key.
    write_frame(&mut stream, FRAME_JSON, br#"{"cmd":"Ping","wire_v2":true}"#)?;
    // Skip any interleaved PageChanged / NetworkEvent notifications before Pong arrives
    for _ in 0..8 {
        match read_json_frame::<_, AgentMessage>(&mut stream)? {
            AgentMessage::Pong {
                protocol_version,
                probe_hash,
            } => {
                let _ = stream.set_read_timeout(None);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                return Ok((
                    stream,
                    ProbeHandshake {
                        protocol_version,
                        probe_hash,
                    },
                ));
            }
            AgentMessage::PageChanged { .. } | AgentMessage::NetworkEvent { .. } => continue,
            other => {
                return Err(io::Error::other(format!(
                    "Unexpected ping reply: {other:?}"
                )));
            }
        }
    }
    Err(io::Error::other(
        "Timed out waiting for Pong past interleaved events",
    ))
}

fn connect_and_ping_direct(
    serial: &str,
    socket_name: &str,
) -> io::Result<(TcpStream, ProbeHandshake)> {
    let stream = adb_client::device_stream(
        serial,
        &format!("localabstract:{socket_name}"),
        Duration::from_millis(800),
    )?;
    ping_stream(stream)
}

enum SessionInner {
    Agent(AgentClient),
    Fallback(Box<FallbackController>),
}

pub struct InspectorSession {
    mode: ConnectionMode,
    probe_handshake: Option<ProbeHandshake>,
    probe_mismatch: Option<String>,
    inner: SessionInner,
}

impl InspectorSession {
    fn fallback_session(
        device: &DeviceInfo,
        proc: &ProcessInfo,
        reason: String,
        wake: Option<WakeCallback>,
    ) -> (Self, mpsc::Receiver<SessionEvent>) {
        let (controller, rx) = FallbackController::connect(
            device.serial.clone(),
            device.sdk_int,
            proc.package_name.clone(),
            proc.pid,
            wake,
        );
        (
            Self {
                mode: ConnectionMode::ReadOnlyFallback { reason },
                probe_handshake: None,
                probe_mismatch: None,
                inner: SessionInner::Fallback(Box::new(controller)),
            },
            rx,
        )
    }

    /// Connects using zero-config JVMTI attach for debuggable processes over direct ADB TCP,
    /// falling back automatically to pure-ADB read-only mode if unavailable.
    pub fn connect_auto(
        device: &DeviceInfo,
        proc: &ProcessInfo,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        Self::connect_auto_with_wake(device, proc, None)
    }

    /// Like [`connect_auto`], invoking `wake` directly on the socket reader thread whenever a
    /// `SessionEvent` is enqueued so desktop callers need no forwarding OS thread.
    pub fn connect_auto_with_wake(
        device: &DeviceInfo,
        proc: &ProcessInfo,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let (session, rx, _) = Self::connect_auto_with_breakdown(device, proc, wake)?;
        Ok((session, rx))
    }

    /// Connects and returns the attach phase timing breakdown (used by WP-11 real-device benchmarks).
    pub fn connect_auto_with_breakdown(
        device: &DeviceInfo,
        proc: &ProcessInfo,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>, AttachPhaseBreakdown)> {
        if device.sdk_int > 0 && device.sdk_int < 26 {
            let (s, rx) = Self::fallback_session(
                device,
                proc,
                format!(
                    "Android API {} 低于 8.0 (API 26)，不支持 JVMTI 探针，已自动降级为只读模式",
                    device.sdk_int
                ),
                wake,
            );
            return Ok((s, rx, AttachPhaseBreakdown::default()));
        }
        if proc.debuggable {
            match AgentClient::attach(device, proc, wake.clone()) {
                Ok((client, rx, handshake, breakdown)) => {
                    let expected_hash = short_hash(AGENT_DEX);
                    let probe_mismatch =
                        check_probe_mismatch(&handshake, PROTOCOL_VERSION, &expected_hash);
                    return Ok((
                        Self {
                            mode: ConnectionMode::AgentAttached,
                            probe_handshake: Some(handshake),
                            probe_mismatch,
                            inner: SessionInner::Agent(client),
                        },
                        rx,
                        breakdown,
                    ));
                }
                Err(err) => {
                    let (s, rx) = Self::fallback_session(
                        device,
                        proc,
                        format!("自动挂载失败已降级只读: {err}"),
                        wake,
                    );
                    return Ok((s, rx, AttachPhaseBreakdown::default()));
                }
            }
        }

        let (s, rx) = Self::fallback_session(
            device,
            proc,
            "非 Debug 包，已自动启用纯 ADB 只读模式".to_string(),
            wake,
        );
        Ok((s, rx, AttachPhaseBreakdown::default()))
    }

    /// Fast non-deploying direct reconnect to an already-attached probe (`localabstract:aui_<pid>`).
    /// Fails fast (~2ms) if the process has exited instead of triggering cold deploy or fallback.
    pub fn try_reconnect_existing(
        device: &DeviceInfo,
        pid: u32,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let socket_name = format!("aui_{pid}");
        let (stream, handshake) = connect_and_ping_direct(&device.serial, &socket_name)?;
        let (client, rx) = AgentClient::from_negotiated_stream(stream, &handshake, wake)?;
        let expected_hash = short_hash(AGENT_DEX);
        let probe_mismatch = check_probe_mismatch(&handshake, PROTOCOL_VERSION, &expected_hash);
        Ok((
            Self {
                mode: ConnectionMode::AgentAttached,
                probe_handshake: Some(handshake),
                probe_mismatch,
                inner: SessionInner::Agent(client),
            },
            rx,
        ))
    }

    pub fn is_wire_v2(&self) -> bool {
        matches!(&self.inner, SessionInner::Agent(c) if c.is_v2())
    }

    pub fn is_shell_helper_active(&self) -> bool {
        matches!(&self.inner, SessionInner::Fallback(fb) if fb.is_helper_active())
    }

    pub fn supports_auto_sync(&self) -> bool {
        matches!(&self.inner, SessionInner::Agent(_)) || self.is_shell_helper_active()
    }

    pub fn last_shell_telemetry(&self) -> Option<ShellSnapshotTelemetry> {
        match &self.inner {
            SessionInner::Fallback(fb) => Some(fb.last_telemetry()),
            SessionInner::Agent(_) => None,
        }
    }

    /// Fetches a Read-Only Fallback snapshot with deterministic `force_display_denied` fault
    /// injection for automated OEM VirtualDisplay denial verification.
    pub fn fetch_fallback_snapshot_with_fault_injection(
        &self,
        include_screenshot: bool,
        force_display_denied: bool,
    ) -> io::Result<(Snapshot, Vec<u8>, ShellSnapshotTelemetry)> {
        match &self.inner {
            SessionInner::Fallback(fb) => {
                fb.fetch_snapshot(include_screenshot, force_display_denied)
            }
            SessionInner::Agent(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "fault injection is only valid on ReadOnlyFallback sessions",
            )),
        }
    }

    /// Sends a 12-byte high-priority `CancelReq(req_id)` on Wire v2 sessions without closing
    /// the socket (no-op on legacy v1 or fallback sessions).
    pub fn cancel_request(&self, req_id: u32) {
        if let SessionInner::Agent(AgentClient::V2(mux)) = &self.inner {
            mux.cancel_request(req_id);
        }
    }

    /// Starts a cancellable `GetNodeProperties` request (used by desktop single-slot Latest-Wins).
    pub fn start_node_properties_request(&self, node_id: u64) -> io::Result<NodePropsHandle> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => mux.start_node_properties_request(node_id),
            SessionInner::Agent(AgentClient::V1(_)) => {
                let props = self.fetch_node_properties(node_id)?;
                Ok(NodePropsHandle::immediate(props))
            }
            SessionInner::Fallback(_) => Ok(NodePropsHandle::immediate(Vec::new())),
        }
    }

    pub fn mode(&self) -> &ConnectionMode {
        &self.mode
    }

    pub fn probe_handshake(&self) -> Option<&ProbeHandshake> {
        self.probe_handshake.as_ref()
    }

    pub fn probe_mismatch(&self) -> Option<&str> {
        self.probe_mismatch.as_deref()
    }

    pub fn expected_probe_hash() -> String {
        short_hash(AGENT_DEX)
    }

    pub fn fetch_snapshot(&self) -> io::Result<(Snapshot, Vec<u8>)> {
        self.fetch_snapshot_for(None)
    }

    /// Fetches a lightweight tree skeleton snapshot (+ screenshot) and optionally embeds full
    /// properties ONLY for `property_node_id` in the same roundtrip.
    pub fn fetch_snapshot_for(
        &self,
        property_node_id: Option<u64>,
    ) -> io::Result<(Snapshot, Vec<u8>)> {
        self.fetch_snapshot_with_options(property_node_id, true)
    }

    /// Fetches a snapshot progressively: on Wire v2, returns the binary skeleton/delta tree
    /// immediately (~4-6ms) while the optional screenshot streams asynchronously on `screenshot_rx`.
    pub fn fetch_snapshot_progressive(
        &self,
        property_node_id: Option<u64>,
        include_screenshot: bool,
    ) -> io::Result<ProgressiveSnapshot> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => mux.fetch_snapshot_progressive(
                property_node_id,
                include_screenshot,
                true,
                Duration::from_secs(8),
            ),
            SessionInner::Agent(AgentClient::V1(v1)) => {
                let (msg, png) = v1.request_with_timeout(
                    &AgentRequest::GetSnapshot {
                        include_screenshot,
                        include_properties: false,
                        property_node_id,
                        base_snapshot_gen: None,
                    },
                    Duration::from_secs(8),
                )?;
                match msg {
                    AgentMessage::Snapshot { snapshot, .. } => {
                        let screenshot_rx = png.map(|bytes| {
                            let (tx, rx) = mpsc::channel();
                            let _ = tx.send(Ok(ScreenshotUpdate::Full(bytes)));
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
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(fb) => fb.fetch_snapshot_progressive(include_screenshot),
        }
    }

    pub fn fetch_snapshot_with_options(
        &self,
        property_node_id: Option<u64>,
        include_screenshot: bool,
    ) -> io::Result<(Snapshot, Vec<u8>)> {
        let prog = self.fetch_snapshot_progressive(property_node_id, include_screenshot)?;
        prog.into_complete(Duration::from_secs(8))
    }

    /// Compound Wire v2 `SetPropertyAndSync`: applies the edit and returns the updated Delta/Full
    /// tree (+ selected node properties) in a single round-trip while screenshot streams async.
    /// Automatically falls back to `SetProperty` + `GetSnapshot` on legacy v1 probes.
    pub fn set_property_and_sync_progressive(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
        include_screenshot: bool,
    ) -> io::Result<ProgressiveSnapshot> {
        self.set_property_and_sync_progressive_opts(node_id, key, value, include_screenshot, false)
    }

    pub fn set_property_and_sync_progressive_opts(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
        include_screenshot: bool,
        prefer_dirty_rect: bool,
    ) -> io::Result<ProgressiveSnapshot> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => mux.set_property_and_sync_progressive(
                node_id,
                key,
                value,
                include_screenshot,
                prefer_dirty_rect,
                Duration::from_secs(8),
            ),
            SessionInner::Agent(AgentClient::V1(_)) => {
                let _ = self.set_property(node_id, key, value)?;
                self.fetch_snapshot_progressive(Some(node_id), include_screenshot)
            }
            SessionInner::Fallback(_) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "纯 ADB 只读模式下不支持内存热修改属性",
            )),
        }
    }

    /// Captures a lossless PNG dirty-rect patch around `node_id` / `dirty_rect` on Wire v2.
    pub fn fetch_dirty_screenshot(
        &self,
        node_id: u64,
        dirty_rect: Option<Rect>,
        await_frame: bool,
    ) -> io::Result<ScreenshotUpdate> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => {
                mux.fetch_dirty_screenshot(node_id, dirty_rect, await_frame, Duration::from_secs(5))
            }
            SessionInner::Agent(AgentClient::V1(_)) => {
                let (_, bytes) = self.fetch_snapshot_with_options(None, true)?;
                Ok(ScreenshotUpdate::Full(bytes))
            }
            SessionInner::Fallback(_) => Ok(ScreenshotUpdate::Unchanged),
        }
    }

    /// High-priority body promotion for a deferred (>256 KiB) network record clicked by the user.
    pub fn fetch_network_body(&self, request_id: u64) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => {
                let msg = mux.request_json(
                    &AgentRequest::FetchNetworkBody { request_id },
                    true,
                    Duration::from_secs(5),
                )?;
                Self::expect_control_ok(msg)
            }
            _ => Ok(()),
        }
    }

    /// Resets the device-side `ProbeCircuitBreaker` manually after a trip.
    pub fn reset_circuit_breaker(&self) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => {
                let msg = mux.request_json(
                    &AgentRequest::ResetCircuitBreaker,
                    true,
                    Duration::from_secs(5),
                )?;
                Self::expect_control_ok(msg)
            }
            _ => Ok(()),
        }
    }

    pub fn set_property_and_sync(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
        include_screenshot: bool,
    ) -> io::Result<(Snapshot, Vec<u8>, bool)> {
        let prog =
            self.set_property_and_sync_progressive(node_id, key, value, include_screenshot)?;
        let used_delta = prog.used_delta;
        let (snap, shot) = prog.into_complete(Duration::from_secs(8))?;
        Ok((snap, shot, used_delta))
    }

    pub fn fetch_node_properties(&self, node_id: u64) -> io::Result<Vec<PropertyItem>> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::GetNodeProperties { node_id })?;
                match msg {
                    AgentMessage::NodeProperties { properties, .. } => Ok(properties),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Ok(Vec::new()),
        }
    }

    pub fn set_property(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
    ) -> io::Result<Option<LegacyUiNode>> {
        self.set_property_with_frame_wait(node_id, key, value, true)
    }

    pub fn set_property_with_frame_wait(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
        await_frame: bool,
    ) -> io::Result<Option<LegacyUiNode>> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::SetProperty {
                    node_id,
                    key: key.to_string(),
                    value,
                    await_frame,
                })?;
                match msg {
                    AgentMessage::PropertyUpdated { ok: true, node, .. } => Ok(node),
                    AgentMessage::PropertyUpdated {
                        ok: false, error, ..
                    } => Err(io::Error::other(
                        error.unwrap_or_else(|| "Property update failed".into()),
                    )),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "纯 ADB 只读模式下不支持内存热修改属性",
            )),
        }
    }

    pub fn reset_property(&self, node_id: u64, key: &str) -> io::Result<usize> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::ResetProperty {
                    node_id,
                    key: key.to_string(),
                })?;
                match msg {
                    AgentMessage::ResetDone { restored_count, .. } => Ok(restored_count),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Ok(0),
        }
    }

    pub fn reset_node(&self, node_id: u64) -> io::Result<usize> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::ResetNode { node_id })?;
                match msg {
                    AgentMessage::ResetDone { restored_count, .. } => Ok(restored_count),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Ok(0),
        }
    }

    pub fn reset_all(&self) -> io::Result<usize> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::ResetAll)?;
                match msg {
                    AgentMessage::ResetDone { restored_count, .. } => Ok(restored_count),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Ok(0),
        }
    }

    fn expect_control_ok(msg: AgentMessage) -> io::Result<()> {
        match msg {
            AgentMessage::ResetDone { ok: true, .. } => Ok(()),
            AgentMessage::ResetDone { ok: false, .. } => {
                Err(io::Error::other("Agent control command rejected"))
            }
            AgentMessage::Error { message } => Err(io::Error::other(message)),
            other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
        }
    }

    pub fn set_auto_sync(&self, enabled: bool) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::SetAutoSync { enabled })?;
                Self::expect_control_ok(msg)
            }
            SessionInner::Fallback(fb) => fb.set_auto_sync(enabled),
        }
    }

    pub fn set_network_capture(&self, enabled: bool) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::SetNetworkCapture { enabled })?;
                Self::expect_control_ok(msg)
            }
            SessionInner::Fallback(_) => Ok(()),
        }
    }

    pub fn fetch_network_history(&self) -> io::Result<(Vec<NetworkRecord>, bool, u32)> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => mux
                .request_network_history(&AgentRequest::GetNetworkHistory, Duration::from_secs(8)),
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::GetNetworkHistory)?;
                match msg {
                    AgentMessage::NetworkHistory {
                        records,
                        capturing,
                        hooked_okhttp_count,
                    } => Ok((records, capturing, hooked_okhttp_count)),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Ok((Vec::new(), false, 0)),
        }
    }

    pub fn rescan_network_clients(&self) -> io::Result<(Vec<NetworkRecord>, bool, u32)> {
        match &self.inner {
            SessionInner::Agent(AgentClient::V2(mux)) => mux.request_network_history(
                &AgentRequest::RescanNetworkClients,
                Duration::from_secs(8),
            ),
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::RescanNetworkClients)?;
                match msg {
                    AgentMessage::NetworkHistory {
                        records,
                        capturing,
                        hooked_okhttp_count,
                    } => Ok((records, capturing, hooked_okhttp_count)),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback(_) => Ok((Vec::new(), false, 0)),
        }
    }

    pub fn clear_network_history(&self) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::ClearNetworkHistory)?;
                Self::expect_control_ok(msg)
            }
            SessionInner::Fallback(_) => Ok(()),
        }
    }

    /// Synchronously shuts down the direct ADB socket tunnel or `shell` Helper (0ms, no `adb forward` cleanup).
    pub fn close_sync(&self) {
        match &self.inner {
            SessionInner::Agent(client) => client.close_sync(),
            SessionInner::Fallback(fb) => fb.close_sync(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{read_frame, write_compressed_json_frame, write_json_frame};
    use std::net::TcpListener;

    #[test]
    fn validates_package_names_and_extracts_abs_dir() {
        assert!(validate_package_name("com.example.app_1").is_ok());
        assert!(validate_package_name("com.foo; rm -rf /").is_err());
        assert!(validate_package_name("").is_err());

        assert!(validate_process_name("com.example.app").is_ok());
        assert!(validate_process_name("com.example.app:remote").is_ok());
        assert!(validate_process_name("com.example.app:sandboxed_process0:0").is_ok());
        assert!(validate_process_name("com.example.app:remote; id").is_err());
        assert!(validate_process_name("com.example.app:$(whoami)").is_err());
        assert!(validate_process_name("com.example.app:").is_err());
        assert!(validate_process_name(":remote").is_err());

        let cmd = format_attach_agent_invocation(42, "com.example.app:push").unwrap();
        assert!(cmd.contains("am attach-agent 'com.example.app:push' \"$ARG\""));
        assert!(format_attach_agent_invocation(42, "com.example.app:push; id").is_err());

        assert_eq!(
            extract_abs_dir("WARNING: linker noise\n/data/user/0/com.demo.app\n"),
            Some("/data/user/0/com.demo.app".to_string())
        );
    }

    #[test]
    fn rpc_distinguishes_disconnected_from_timed_out() {
        // 1. Silent peer triggers TimedOut
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (_sock, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(250));
        });
        let stream = TcpStream::connect(addr).unwrap();
        let (client, _rx) = LegacyV1Client::from_connected_stream(stream, None).unwrap();
        let err = client
            .request_with_timeout(&AgentRequest::ResetAll, Duration::from_millis(50))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        drop(client);
        server.join().unwrap();

        // 2. Disconnected response channel returns ConnectionReset (NOT TimedOut)
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let server2 = thread::spawn(move || {
            let (_sock, _) = listener2.accept().unwrap();
            // Keep socket open briefly while test constructs client with closed resp_rx
            thread::sleep(Duration::from_millis(100));
        });
        let stream2 = TcpStream::connect(addr2).unwrap();
        let client2 = LegacyV1Client::with_closed_response_channel(stream2).unwrap();
        let disc_err = client2
            .request_with_timeout(&AgentRequest::ResetAll, Duration::from_secs(2))
            .unwrap_err();
        assert_eq!(disc_err.kind(), io::ErrorKind::ConnectionReset);
        assert!(disc_err.to_string().contains("closed"));
        drop(client2);
        server2.join().unwrap();
    }

    #[test]
    fn handles_ping_interleaved_events_and_compressed_replies_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let (kind, payload) = read_frame(&mut sock).unwrap();
            assert_eq!(kind, FRAME_JSON);
            let req: AgentRequest = serde_json::from_slice(&payload).unwrap();
            assert!(matches!(req, AgentRequest::Ping));
            write_json_frame(
                &mut sock,
                &AgentMessage::Pong {
                    protocol_version: inspector_protocol::PROTOCOL_VERSION_V1,
                    probe_hash: Some("deadbeef".into()),
                },
            )
            .unwrap();

            let (kind2, payload2) = read_frame(&mut sock).unwrap();
            assert_eq!(kind2, FRAME_JSON);
            let req2: AgentRequest = serde_json::from_slice(&payload2).unwrap();
            assert!(matches!(req2, AgentRequest::ResetAll));
            write_json_frame(
                &mut sock,
                &AgentMessage::PageChanged {
                    reason: "activity_resumed".into(),
                },
            )
            .unwrap();
            write_compressed_json_frame(
                &mut sock,
                &AgentMessage::NetworkEvent {
                    record: NetworkRecord {
                        request_id: 99,
                        started_at_ms: 1_700_000_000_000,
                        tz_offset_ms: 0,
                        duration_ms: Some(42),
                        state: inspector_protocol::NetworkState::Completed,
                        stack: "OkHttp".into(),
                        method: "GET".into(),
                        url: "https://example.com/ping".into(),
                        request_headers: vec![],
                        request_headers_stage: Default::default(),
                        request_body: None,
                        request_body_bytes: 0,
                        request_body_truncated: false,
                        request_body_binary: false,
                        request_content_type: None,
                        status_code: Some(200),
                        status_message: Some("OK".into()),
                        response_headers: vec![],
                        response_body: Some("x".repeat(2048).into()),
                        response_body_bytes: 2048,
                        response_body_truncated: false,
                        response_body_binary: false,
                        response_content_type: Some("application/json".into()),
                        error: None,
                        delta_update: true,
                    },
                },
            )
            .unwrap();
            write_json_frame(
                &mut sock,
                &AgentMessage::ResetDone {
                    ok: true,
                    restored_count: 3,
                },
            )
            .unwrap();
        });

        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (stream, handshake) = ping_stream(stream).unwrap();
        assert_eq!(
            handshake.protocol_version,
            inspector_protocol::PROTOCOL_VERSION_V1
        );
        assert_eq!(handshake.probe_hash.as_deref(), Some("deadbeef"));
        let wake_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake_count_cb = wake_count.clone();
        let wake_cb: WakeCallback = std::sync::Arc::new(move || {
            wake_count_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let (client, event_rx) =
            AgentClient::from_negotiated_stream(stream, &handshake, Some(wake_cb)).unwrap();
        assert!(
            !client.is_v2(),
            "legacy v1 probe must stay cleanly on Wire v1 JSON transport"
        );
        let (msg, _) = client.request(&AgentRequest::ResetAll).unwrap();
        assert!(matches!(
            msg,
            AgentMessage::ResetDone {
                restored_count: 3,
                ..
            }
        ));
        let ev = event_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(matches!(
            ev,
            SessionEvent::PageChanged { reason } if reason == "activity_resumed"
        ));
        let ev2 = event_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(matches!(
            ev2,
            SessionEvent::NetworkEvent(rec) if rec.request_id == 99 && rec.delta_update
        ));
        assert!(
            wake_count.load(std::sync::atomic::Ordering::SeqCst) >= 2,
            "reader thread must invoke WakeCallback directly for PageChanged and NetworkEvent"
        );
        drop(client);
        server.join().unwrap();
    }

    #[test]
    fn check_probe_mismatch_detects_version_and_hash_drift() {
        let ok = ProbeHandshake {
            protocol_version: PROTOCOL_VERSION,
            probe_hash: Some("1234abcd".into()),
        };
        assert_eq!(
            check_probe_mismatch(&ok, PROTOCOL_VERSION, "1234abcd"),
            None
        );

        let legacy = ProbeHandshake {
            protocol_version: 0,
            probe_hash: None,
        };
        assert!(
            check_probe_mismatch(&legacy, PROTOCOL_VERSION, "1234abcd")
                .is_some_and(|m| m.contains("协议版本不一致"))
        );

        let stale_hash = ProbeHandshake {
            protocol_version: PROTOCOL_VERSION,
            probe_hash: Some("00001111".into()),
        };
        assert!(
            check_probe_mismatch(&stale_hash, PROTOCOL_VERSION, "1234abcd")
                .is_some_and(|m| m.contains("00001111") && m.contains("1234abcd"))
        );
    }

    #[test]
    fn control_commands_surface_agent_error_and_reset_property_roundtrips() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let (_, p0) = read_frame(&mut sock).unwrap();
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p0).unwrap(),
                AgentRequest::Ping
            ));
            write_json_frame(
                &mut sock,
                &AgentMessage::Pong {
                    protocol_version: inspector_protocol::PROTOCOL_VERSION_V1,
                    probe_hash: Some("cafebabe".into()),
                },
            )
            .unwrap();

            // 1. ResetProperty -> ResetDone(1)
            let (_, p1) = read_frame(&mut sock).unwrap();
            assert_eq!(
                serde_json::from_slice::<AgentRequest>(&p1).unwrap(),
                AgentRequest::ResetProperty {
                    node_id: 77,
                    key: "bg_color".into(),
                }
            );
            write_json_frame(
                &mut sock,
                &AgentMessage::ResetDone {
                    ok: true,
                    restored_count: 1,
                },
            )
            .unwrap();

            // 2. SetAutoSync -> Error
            let (_, p2) = read_frame(&mut sock).unwrap();
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p2).unwrap(),
                AgentRequest::SetAutoSync { enabled: false }
            ));
            write_json_frame(
                &mut sock,
                &AgentMessage::Error {
                    message: "auto-sync denied".into(),
                },
            )
            .unwrap();

            // 3. SetNetworkCapture -> Error
            let (_, p3) = read_frame(&mut sock).unwrap();
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p3).unwrap(),
                AgentRequest::SetNetworkCapture { enabled: true }
            ));
            write_json_frame(
                &mut sock,
                &AgentMessage::Error {
                    message: "capture failed".into(),
                },
            )
            .unwrap();

            // 4. ClearNetworkHistory -> Error
            let (_, p4) = read_frame(&mut sock).unwrap();
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p4).unwrap(),
                AgentRequest::ClearNetworkHistory
            ));
            write_json_frame(
                &mut sock,
                &AgentMessage::Error {
                    message: "clear failed".into(),
                },
            )
            .unwrap();
        });

        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (stream, handshake) = ping_stream(stream).unwrap();
        let (client, _rx) = AgentClient::from_negotiated_stream(stream, &handshake, None).unwrap();
        let session = InspectorSession {
            mode: ConnectionMode::AgentAttached,
            probe_handshake: Some(handshake),
            probe_mismatch: None,
            inner: SessionInner::Agent(client),
        };
        assert_eq!(session.reset_property(77, "bg_color").unwrap(), 1);
        assert!(
            session
                .set_auto_sync(false)
                .unwrap_err()
                .to_string()
                .contains("auto-sync denied")
        );
        assert!(
            session
                .set_network_capture(true)
                .unwrap_err()
                .to_string()
                .contains("capture failed")
        );
        assert!(
            session
                .clear_network_history()
                .unwrap_err()
                .to_string()
                .contains("clear failed")
        );
        drop(session);
        server.join().unwrap();
    }

    #[test]
    fn rejects_overlong_and_traversal_package_and_process_names() {
        let max_valid = format!(
            "com.{}",
            "a".repeat(crate::probe_deploy::MAX_PACKAGE_NAME_LEN - 4)
        );
        assert_eq!(max_valid.len(), crate::probe_deploy::MAX_PACKAGE_NAME_LEN);
        assert!(validate_package_name(&max_valid).is_ok());

        let too_long = format!(
            "com.{}",
            "a".repeat(crate::probe_deploy::MAX_PACKAGE_NAME_LEN - 3)
        );
        assert_eq!(
            too_long.len(),
            crate::probe_deploy::MAX_PACKAGE_NAME_LEN + 1
        );
        assert!(validate_package_name(&too_long).is_err());

        let too_long_proc = format!(
            "{}:remote",
            "a".repeat(crate::probe_deploy::MAX_PACKAGE_NAME_LEN - 3)
        );
        assert!(validate_process_name(&too_long_proc).is_err());

        for bad in [
            "..",
            ".leading",
            "trailing.",
            "com..double",
            "com/slash",
            "com.app name",
            "com.app\nrm",
        ] {
            assert!(
                validate_package_name(bad).is_err(),
                "expected invalid package name: {bad:?}"
            );
        }
    }

    #[test]
    fn connect_auto_degrades_offline_for_api_below_26_and_release_apps() {
        let old_device = DeviceInfo {
            serial: "offline-api25".into(),
            state: "device".into(),
            model: "Pixel".into(),
            abi: "arm64-v8a".into(),
            sdk_int: 25,
        };
        let debug_proc = ProcessInfo {
            pid: 1234,
            package_name: "com.demo.debug".into(),
            debuggable: true,
            user_id: 0,
        };
        let (sess_old, _rx1) = InspectorSession::connect_auto(&old_device, &debug_proc).unwrap();
        assert!(matches!(
            sess_old.mode(),
            ConnectionMode::ReadOnlyFallback { reason } if reason.contains("API 25") && reason.contains("26")
        ));
        assert_eq!(
            sess_old
                .set_property(1, "alpha", PropertyValue::Float(0.5))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(sess_old.fetch_node_properties(1).unwrap().is_empty());

        let modern_device = DeviceInfo {
            sdk_int: 34,
            ..old_device
        };
        let release_proc = ProcessInfo {
            debuggable: false,
            package_name: "com.demo.release".into(),
            ..debug_proc
        };
        let (sess_rel, _rx2) =
            InspectorSession::connect_auto(&modern_device, &release_proc).unwrap();
        assert!(matches!(
            sess_rel.mode(),
            ConnectionMode::ReadOnlyFallback { reason } if reason.contains("非 Debug 包")
        ));
        assert!(sess_rel.probe_handshake().is_none());
        assert!(sess_rel.probe_mismatch().is_none());
    }

    #[test]
    fn wire_v2_negotiation_upgrades_to_mux_progressive_delta_and_cancel_props() {
        use inspector_protocol::{
            FLAG_DELTA, FLAG_HAS_FOLLOWUP, MSG_CANCEL_REQ, MSG_DELTA_SNAPSHOT_BIN, MSG_JSON_REQ,
            MSG_JSON_RESP, MSG_SCREENSHOT_BIN, MSG_SNAPSHOT_BIN, NO_IDX, NodeBuildInput, NodeKind,
            PropertyGroup, PropertyItem, Rect, SnapshotBuilder, WindowKind,
            encode_delta_snapshot_bin, encode_snapshot_bin, read_v2_frame, write_v2_frame,
        };

        let make_snap = |gen_id: u64, title: &str| {
            let mut b =
                SnapshotBuilder::new("com.example.mux", 777, 1080, 2400, 3.0).snapshot_gen(gen_id);
            let w = b.begin_window(
                1,
                WindowKind::Activity,
                "Main",
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 2400,
                },
            );
            let r = b.push_node(
                w,
                NO_IDX,
                0,
                NodeBuildInput {
                    node_id: 1,
                    kind: NodeKind::XmlView,
                    class_name: "android.widget.FrameLayout",
                    simple_name: "FrameLayout",
                    res_id_name: Some("android:content"),
                    source_layout_res: None,
                    fragment_name: None,
                    compose_source: None,
                    text_preview: Some(title),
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
            b.finish_node(r);
            b.end_window(w);
            b.build()
        };

        let snap1 = make_snap(1, "initial");
        let snap2 = make_snap(2, "after_sync");
        let snap1_bin = encode_snapshot_bin(&snap1, true);
        let snap2_delta = encode_delta_snapshot_bin(&snap1, &snap2, false);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            // 1. Initial v1 Ping with "wire_v2": true -> Pong(protocol_version = 2)
            let (kind, payload) = read_frame(&mut sock).unwrap();
            assert_eq!(kind, FRAME_JSON);
            assert!(
                String::from_utf8_lossy(&payload).contains("\"wire_v2\":true"),
                "desktop handshake Ping must advertise wire_v2:true"
            );
            write_json_frame(
                &mut sock,
                &AgentMessage::Pong {
                    protocol_version: PROTOCOL_VERSION,
                    probe_hash: Some("aabbccdd".into()),
                },
            )
            .unwrap();

            // 2. GetSnapshot -> progressive full binary tree + followup screenshot
            let (h1, p1) = read_v2_frame(&mut sock).unwrap();
            assert_eq!(h1.msg_type, MSG_JSON_REQ);
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p1).unwrap(),
                AgentRequest::GetSnapshot {
                    base_snapshot_gen: None,
                    ..
                }
            ));
            write_v2_frame(
                &mut sock,
                FLAG_HAS_FOLLOWUP,
                MSG_SNAPSHOT_BIN,
                h1.req_id,
                &snap1_bin,
            )
            .unwrap();
            write_v2_frame(
                &mut sock,
                0,
                MSG_SCREENSHOT_BIN,
                h1.req_id,
                b"\xff\xd8\xff\xd9",
            )
            .unwrap();

            // 3. SetPropertyAndSync -> DeltaSnapshot (no screenshot)
            let (h2, p2) = read_v2_frame(&mut sock).unwrap();
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p2).unwrap(),
                AgentRequest::SetPropertyAndSync {
                    node_id: 1,
                    base_snapshot_gen: Some(1),
                    ..
                }
            ));
            write_v2_frame(
                &mut sock,
                FLAG_DELTA,
                MSG_DELTA_SNAPSHOT_BIN,
                h2.req_id,
                &snap2_delta,
            )
            .unwrap();

            // 4. First GetNodeProperties cancelled by desktop via CancelReq; second succeeds on SAME socket
            let (h3, _p3) = read_v2_frame(&mut sock).unwrap();
            let (h_cancel, p_cancel) = read_v2_frame(&mut sock).unwrap();
            assert_eq!(h_cancel.msg_type, MSG_CANCEL_REQ);
            assert_eq!(h_cancel.req_id, h3.req_id);
            assert!(p_cancel.is_empty());

            let (h4, _p4) = read_v2_frame(&mut sock).unwrap();
            let props_resp = serde_json::to_vec(&AgentMessage::NodeProperties {
                node_id: 1,
                found: true,
                properties: vec![PropertyItem {
                    key: "text".into(),
                    label: "Text".into(),
                    group: PropertyGroup::Typography,
                    value: PropertyValue::String("after_sync".into()),
                    editable: true,
                    readonly_reason: None,
                }],
            })
            .unwrap();
            write_v2_frame(&mut sock, 0, MSG_JSON_RESP, h4.req_id, &props_resp).unwrap();
        });

        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (stream, handshake) = ping_stream(stream).unwrap();
        assert_eq!(handshake.protocol_version, PROTOCOL_VERSION);
        let (client, _rx) = AgentClient::from_negotiated_stream(stream, &handshake, None).unwrap();
        assert!(
            client.is_v2(),
            "protocol_version=2 must upgrade to MuxClient"
        );

        let session = InspectorSession {
            mode: ConnectionMode::AgentAttached,
            probe_handshake: Some(handshake),
            probe_mismatch: None,
            inner: SessionInner::Agent(client),
        };
        assert!(session.is_wire_v2());

        let prog1 = session.fetch_snapshot_progressive(None, true).unwrap();
        assert!(!prog1.used_delta);
        assert_eq!(
            prog1.snapshot.get_node(1).unwrap().text_preview(),
            Some("initial")
        );
        let shot = prog1.screenshot_rx.unwrap().recv().unwrap().unwrap();
        assert_eq!(shot, ScreenshotUpdate::Full(b"\xff\xd8\xff\xd9".to_vec()));

        let prog2 = session
            .set_property_and_sync_progressive(
                1,
                "text",
                PropertyValue::String("after_sync".into()),
                false,
            )
            .unwrap();
        assert!(prog2.used_delta);
        assert_eq!(
            prog2.snapshot.get_node(1).unwrap().text_preview(),
            Some("after_sync")
        );

        let stale_handle = session.start_node_properties_request(1).unwrap();
        session.cancel_request(stale_handle.req_id);
        drop(stale_handle);

        let fresh_handle = session.start_node_properties_request(1).unwrap();
        let props = fresh_handle.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].value, PropertyValue::String("after_sync".into()));

        drop(session);
        server.join().unwrap();
    }
}
