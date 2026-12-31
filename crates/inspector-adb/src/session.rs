use crate::WakeCallback;
use crate::adb_client;
use crate::agent_assets::{AGENT_DEX, LOADER_ARM64, LOADER_ARMV7, loader_for_abi, short_hash};
use crate::discovery::{DeviceInfo, ProcessInfo};
use crate::fallback::capture_fallback_snapshot;
use crate::probe_deploy::{
    SingleShellAbiMode, agent_poll_backoff_ms, build_run_as_prefix,
    build_single_shell_deploy_and_attach_cmd, dex_filename, format_attach_agent_invocation,
    loader_filename, parse_need_push_abi, push_probe_pair_for_abi, validate_package_name,
    validate_process_name,
};
use inspector_protocol::{
    AgentMessage, AgentRequest, FRAME_JSON, FRAME_JSON_ZLIB, FRAME_PNG, NetworkRecord,
    PROTOCOL_VERSION, PropertyItem, PropertyValue, Snapshot, UiNode, decode_json_payload,
    read_frame, read_json_frame, write_json_frame,
};
use std::io::{self, BufReader, BufWriter};
use std::net::{Shutdown, TcpStream};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum SessionEvent {
    PageChanged { reason: String },
    NetworkEvent(Box<NetworkRecord>),
    Disconnected { reason: String },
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

enum ResponseItem {
    Message {
        msg: Box<AgentMessage>,
        png: Option<Vec<u8>>,
    },
    Error(String),
}

struct RpcChannel {
    writer: BufWriter<TcpStream>,
    resp_rx: mpsc::Receiver<ResponseItem>,
}

struct AgentClient {
    rpc: Mutex<RpcChannel>,
    /// Separate clone solely to invoke `shutdown(Shutdown::Both)` without contending with `rpc`.
    shutdown_handle: TcpStream,
}

impl AgentClient {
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
            let (client, rx) = Self::from_connected_stream(stream, wake)?;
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
        let (client, rx) = Self::from_connected_stream(stream, wake)?;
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

    fn from_connected_stream(
        stream: TcpStream,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let reader_sock = stream.try_clone()?;
        let shutdown_handle = stream.try_clone()?;

        let (resp_tx, resp_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();

        let emit_event = move |ev: SessionEvent| {
            if event_tx.send(ev).is_ok()
                && let Some(cb) = &wake
            {
                cb();
            }
        };

        thread::spawn(move || {
            let mut reader = BufReader::with_capacity(64 * 1024, reader_sock);
            loop {
                match read_frame(&mut reader) {
                    Ok((kind @ (FRAME_JSON | FRAME_JSON_ZLIB), payload)) => {
                        match decode_json_payload::<AgentMessage>(kind, &payload) {
                            Ok(AgentMessage::PageChanged { reason }) => {
                                emit_event(SessionEvent::PageChanged { reason });
                            }
                            Ok(AgentMessage::NetworkEvent { record }) => {
                                emit_event(SessionEvent::NetworkEvent(Box::new(record)));
                            }
                            Ok(msg) => {
                                let needs_png = matches!(
                                    &msg,
                                    AgentMessage::Snapshot {
                                        has_screenshot_frame: true,
                                        ..
                                    }
                                );
                                let png = if needs_png {
                                    match read_frame(&mut reader) {
                                        Ok((FRAME_PNG, bytes)) => Some(bytes),
                                        Ok((other, _)) => {
                                            let reason = format!(
                                                "Expected screenshot frame, got kind {other}"
                                            );
                                            emit_event(SessionEvent::Disconnected {
                                                reason: reason.clone(),
                                            });
                                            let _ = resp_tx.send(ResponseItem::Error(reason));
                                            break;
                                        }
                                        Err(e) => {
                                            emit_event(SessionEvent::Disconnected {
                                                reason: e.to_string(),
                                            });
                                            let _ =
                                                resp_tx.send(ResponseItem::Error(e.to_string()));
                                            break;
                                        }
                                    }
                                } else {
                                    None
                                };
                                let _ = resp_tx.send(ResponseItem::Message {
                                    msg: Box::new(msg),
                                    png,
                                });
                            }
                            Err(e) => {
                                let reason = format!("Decode error: {e}");
                                emit_event(SessionEvent::Disconnected {
                                    reason: reason.clone(),
                                });
                                let _ = resp_tx.send(ResponseItem::Error(reason));
                                break;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        emit_event(SessionEvent::Disconnected {
                            reason: e.to_string(),
                        });
                        let _ = resp_tx.send(ResponseItem::Error(e.to_string()));
                        break;
                    }
                }
            }
        });

        let client = Self {
            rpc: Mutex::new(RpcChannel {
                writer: BufWriter::with_capacity(16 * 1024, stream),
                resp_rx,
            }),
            shutdown_handle,
        };
        Ok((client, event_rx))
    }

    /// Serializes write + response wait under a single mutex so concurrent calls cannot scramble frames.
    fn request(&self, req: &AgentRequest) -> io::Result<(AgentMessage, Option<Vec<u8>>)> {
        self.request_with_timeout(req, Duration::from_secs(8))
    }

    fn request_with_timeout(
        &self,
        req: &AgentRequest,
        timeout: Duration,
    ) -> io::Result<(AgentMessage, Option<Vec<u8>>)> {
        let mut ch = self
            .rpc
            .lock()
            .map_err(|_| io::Error::other("rpc channel poisoned"))?;
        if let Err(e) = write_json_frame(&mut ch.writer, req) {
            let _ = self.shutdown_handle.shutdown(Shutdown::Both);
            return Err(e);
        }
        match ch.resp_rx.recv_timeout(timeout) {
            Ok(ResponseItem::Message { msg, png }) => Ok((*msg, png)),
            Ok(ResponseItem::Error(err)) => Err(io::Error::other(err)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Tear down the stream so a late response can never desync subsequent requests
                let _ = self.shutdown_handle.shutdown(Shutdown::Both);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Agent response timed out",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = self.shutdown_handle.shutdown(Shutdown::Both);
                Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "Agent connection closed",
                ))
            }
        }
    }

    fn close_sync(&self) {
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
    }
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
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
    write_json_frame(&mut stream, &AgentRequest::Ping)?;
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
    Fallback {
        serial: String,
        package_name: String,
        pid: u32,
    },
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
    ) -> (Self, mpsc::Receiver<SessionEvent>) {
        let (_tx, rx) = mpsc::channel();
        (
            Self {
                mode: ConnectionMode::ReadOnlyFallback { reason },
                probe_handshake: None,
                probe_mismatch: None,
                inner: SessionInner::Fallback {
                    serial: device.serial.clone(),
                    package_name: proc.package_name.clone(),
                    pid: proc.pid,
                },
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
            );
            return Ok((s, rx, AttachPhaseBreakdown::default()));
        }
        if proc.debuggable {
            match AgentClient::attach(device, proc, wake) {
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
                    );
                    return Ok((s, rx, AttachPhaseBreakdown::default()));
                }
            }
        }

        let (s, rx) = Self::fallback_session(
            device,
            proc,
            "非 Debug 包，已自动启用纯 ADB 只读模式".to_string(),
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
        let (client, rx) = AgentClient::from_connected_stream(stream, wake)?;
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

    pub fn fetch_snapshot_with_options(
        &self,
        property_node_id: Option<u64>,
        include_screenshot: bool,
    ) -> io::Result<(Snapshot, Vec<u8>)> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, png) = client.request(&AgentRequest::GetSnapshot {
                    include_screenshot,
                    include_properties: false,
                    property_node_id,
                })?;
                match msg {
                    AgentMessage::Snapshot { snapshot, .. } => {
                        Ok((snapshot, png.unwrap_or_default()))
                    }
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback {
                serial,
                package_name,
                pid,
            } => capture_fallback_snapshot(serial, package_name, *pid),
        }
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
            SessionInner::Fallback { .. } => Ok(Vec::new()),
        }
    }

    pub fn set_property(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
    ) -> io::Result<Option<UiNode>> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::SetProperty {
                    node_id,
                    key: key.to_string(),
                    value,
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
            SessionInner::Fallback { .. } => Err(io::Error::new(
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
            SessionInner::Fallback { .. } => Ok(0),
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
            SessionInner::Fallback { .. } => Ok(0),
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
            SessionInner::Fallback { .. } => Ok(0),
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
            SessionInner::Fallback { .. } => Ok(()),
        }
    }

    pub fn set_network_capture(&self, enabled: bool) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::SetNetworkCapture { enabled })?;
                Self::expect_control_ok(msg)
            }
            SessionInner::Fallback { .. } => Ok(()),
        }
    }

    pub fn fetch_network_history(&self) -> io::Result<(Vec<NetworkRecord>, bool, u32)> {
        match &self.inner {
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
            SessionInner::Fallback { .. } => Ok((Vec::new(), false, 0)),
        }
    }

    pub fn rescan_network_clients(&self) -> io::Result<(Vec<NetworkRecord>, bool, u32)> {
        match &self.inner {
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
            SessionInner::Fallback { .. } => Ok((Vec::new(), false, 0)),
        }
    }

    pub fn clear_network_history(&self) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::ClearNetworkHistory)?;
                Self::expect_control_ok(msg)
            }
            SessionInner::Fallback { .. } => Ok(()),
        }
    }

    /// Synchronously shuts down the direct ADB socket tunnel (0ms, no `adb forward` cleanup).
    pub fn close_sync(&self) {
        if let SessionInner::Agent(client) = &self.inner {
            client.close_sync();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::write_compressed_json_frame;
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
        let (client, _rx) = AgentClient::from_connected_stream(stream, None).unwrap();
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
        let shutdown_handle = stream2.try_clone().unwrap();
        let (resp_tx, resp_rx) = mpsc::channel();
        drop(resp_tx); // immediately disconnected
        let client2 = AgentClient {
            rpc: Mutex::new(RpcChannel {
                writer: BufWriter::new(stream2),
                resp_rx,
            }),
            shutdown_handle,
        };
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
                    protocol_version: PROTOCOL_VERSION,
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
        assert_eq!(handshake.protocol_version, PROTOCOL_VERSION);
        assert_eq!(handshake.probe_hash.as_deref(), Some("deadbeef"));
        let wake_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake_count_cb = wake_count.clone();
        let wake_cb: WakeCallback = std::sync::Arc::new(move || {
            wake_count_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let (client, event_rx) = AgentClient::from_connected_stream(stream, Some(wake_cb)).unwrap();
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
                    protocol_version: PROTOCOL_VERSION,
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
        let (client, _rx) = AgentClient::from_connected_stream(stream, None).unwrap();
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
}
