use crate::WakeCallback;
use crate::adb_client;
use crate::agent_assets::{AGENT_DEX, loader_for_abi, short_hash};
use crate::discovery::{DeviceInfo, ProcessInfo};
use crate::fallback::capture_fallback_snapshot;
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

enum ResponseItem {
    Message {
        msg: Box<AgentMessage>,
        png: Option<Vec<u8>>,
    },
    Error(String),
}

const MAX_PACKAGE_NAME_LEN: usize = 255;

fn validate_package_name(pkg: &str) -> io::Result<()> {
    if pkg.is_empty()
        || pkg.len() > MAX_PACKAGE_NAME_LEN
        || pkg.starts_with('.')
        || pkg.ends_with('.')
        || pkg.contains("..")
        || !pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid Android package name: '{pkg}'"),
        ));
    }
    Ok(())
}

/// Validates full Android process name (package plus optional `:suffix` segments) against shell injection.
fn validate_process_name(proc_name: &str) -> io::Result<()> {
    if proc_name.len() > MAX_PACKAGE_NAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Android process name exceeds {MAX_PACKAGE_NAME_LEN} bytes"),
        ));
    }
    let mut parts = proc_name.split(':');
    let Some(base) = parts.next() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Empty Android process name",
        ));
    };
    validate_package_name(base)?;
    for suffix in parts {
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid Android process name: '{proc_name}'"),
            ));
        }
    }
    Ok(())
}

fn shell_single_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn build_run_as_prefix(base_pkg: &str, user_id: u32) -> io::Result<String> {
    validate_package_name(base_pkg)?;
    let quoted_base_pkg = shell_single_quote(base_pkg);
    if user_id > 0 {
        Ok(format!("run-as --user {user_id} {quoted_base_pkg}"))
    } else {
        Ok(format!("run-as {quoted_base_pkg}"))
    }
}

fn build_fast_attach_cmd(
    run_as_prefix: &str,
    so_name: &str,
    dex_name: &str,
    socket_name: &str,
    attach_invocation: &str,
) -> String {
    format!(
        "APP_DIR=$({run_as_prefix} sh -c 'if [ -f code_cache/{so_name} ] && [ -f code_cache/{dex_name} ]; then pwd; fi'); \
         if [ -n \"$APP_DIR\" ]; then \
           ARG=\"$APP_DIR/code_cache/{so_name}=$APP_DIR/code_cache/{dex_name}:{socket_name}\"; \
           {attach_invocation} && echo __AUI_ATTACHED__; \
         else \
           echo __AUI_NEED_PUSH__; \
         fi"
    )
}

fn build_atomic_deploy_and_attach_cmd(
    run_as_prefix: &str,
    so_name: &str,
    dex_name: &str,
    tmp_so: &str,
    tmp_dex: &str,
    socket_name: &str,
    attach_invocation: &str,
) -> String {
    format!(
        "APP_DIR=$({run_as_prefix} sh -c 'mkdir -p code_cache && \
         ([ -f code_cache/{so_name} ] || (cp {tmp_so} code_cache/{so_name}.$$ && chmod 555 code_cache/{so_name}.$$ && mv code_cache/{so_name}.$$ code_cache/{so_name})) && \
         ([ -f code_cache/{dex_name} ] || (cp {tmp_dex} code_cache/{dex_name}.$$ && chmod 444 code_cache/{dex_name}.$$ && mv code_cache/{dex_name}.$$ code_cache/{dex_name})) && pwd'); \
         rm -f {tmp_so} {tmp_dex}; \
         if [ -z \"$APP_DIR\" ]; then echo __AUI_DEPLOY_ERR__; exit 1; fi; \
         ARG=\"$APP_DIR/code_cache/{so_name}=$APP_DIR/code_cache/{dex_name}:{socket_name}\"; \
         {attach_invocation} && echo __AUI_ATTACHED__"
    )
}

fn format_attach_agent_invocation(pid: u32, proc_name: &str) -> io::Result<String> {
    validate_process_name(proc_name)?;
    let quoted_proc = shell_single_quote(proc_name);
    Ok(format!(
        "(cmd activity attach-agent {pid} \"$ARG\" || am attach-agent {quoted_proc} \"$ARG\")"
    ))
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
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>, ProbeHandshake)> {
        validate_process_name(&proc.package_name)?;
        let base_pkg = proc
            .package_name
            .split(':')
            .next()
            .unwrap_or(&proc.package_name);
        validate_package_name(base_pkg)?;
        let socket_name = format!("aui_{}", proc.pid);

        // Fast direct reuse over ADB smart-socket (`localabstract:`): zero `adb forward`, ~4ms
        if let Ok((stream, handshake)) = connect_and_ping_direct(&device.serial, &socket_name) {
            let (client, rx) = Self::from_connected_stream(stream, wake)?;
            return Ok((client, rx, handshake));
        }

        // Probe target process bitness on 64-bit devices to pick the exact ABI first
        let mut candidate_abis: Vec<&str> = Vec::new();
        if device.abi == "arm64-v8a" {
            let detected = detect_process_abi(&device.serial, proc.pid);
            if detected == Some("armeabi-v7a") {
                candidate_abis.push("armeabi-v7a");
                candidate_abis.push("arm64-v8a");
            } else {
                candidate_abis.push("arm64-v8a");
                if detected.is_none() {
                    candidate_abis.push("armeabi-v7a");
                }
            }
        } else {
            candidate_abis.push(device.abi.as_str());
        }

        let mut first_err: Option<io::Error> = None;
        for abi in candidate_abis {
            let Some((abi_name, loader_bytes)) = loader_for_abi(abi) else {
                first_err.get_or_insert_with(|| {
                    io::Error::other(format!("Unsupported device ABI: '{abi}'"))
                });
                continue;
            };
            match Self::deploy_and_attach(
                device,
                proc,
                base_pkg,
                &socket_name,
                abi_name,
                loader_bytes,
            ) {
                Ok(()) => {
                    match Self::wait_for_agent(
                        &device.serial,
                        &socket_name,
                        Duration::from_millis(2400),
                    ) {
                        Ok((stream, handshake)) => {
                            let (client, rx) = Self::from_connected_stream(stream, wake)?;
                            return Ok((client, rx, handshake));
                        }
                        Err(e) => {
                            first_err.get_or_insert(e);
                        }
                    }
                }
                Err(e) => {
                    first_err.get_or_insert(e);
                }
            }
        }

        Err(first_err.unwrap_or_else(|| io::Error::other("Failed to attach JVMTI agent")))
    }

    fn deploy_and_attach(
        device: &DeviceInfo,
        proc: &ProcessInfo,
        base_pkg: &str,
        socket_name: &str,
        abi_name: &str,
        loader_bytes: &[u8],
    ) -> io::Result<()> {
        let so_hash = short_hash(loader_bytes);
        let dex_hash = short_hash(AGENT_DEX);
        let so_name = format!("libaui_loader_{abi_name}_{so_hash}.so");
        let dex_name = format!("aui_agent_{dex_hash}.dex");

        let run_as_prefix = build_run_as_prefix(base_pkg, proc.user_id)?;
        let attach_invocation = format_attach_agent_invocation(proc.pid, &proc.package_name)?;

        // Combined single-shell fast path: if matching-hash .so and .dex are already in code_cache,
        // attach immediately in the same shell roundtrip (no extra push or attach subprocess).
        let fast_cmd = build_fast_attach_cmd(
            &run_as_prefix,
            &so_name,
            &dex_name,
            socket_name,
            &attach_invocation,
        );
        let fast_out =
            adb_client::device_shell_text(&device.serial, &fast_cmd, Duration::from_secs(10))
                .unwrap_or_default();
        if fast_out.contains("__AUI_ATTACHED__") {
            return Ok(());
        }

        // Push directly from embedded `&'static [u8]` via ADB `sync:SEND` (zero host temp files)
        let tmp_so = format!("/data/local/tmp/{so_name}");
        let tmp_dex = format!("/data/local/tmp/{dex_name}");
        adb_client::device_sync_push(
            &device.serial,
            &tmp_so,
            loader_bytes,
            Duration::from_secs(15),
        )?;
        adb_client::device_sync_push(&device.serial, &tmp_dex, AGENT_DEX, Duration::from_secs(15))?;

        // Single combined shell: atomic copy-if-missing (`chmod 555` .so, `chmod 444` .dex for
        // Android 14+ Safer DCL), cleanup `/data/local/tmp`, and attach agent.
        let deploy_and_attach_cmd = build_atomic_deploy_and_attach_cmd(
            &run_as_prefix,
            &so_name,
            &dex_name,
            &tmp_so,
            &tmp_dex,
            socket_name,
            &attach_invocation,
        );
        let out = adb_client::device_shell_text(
            &device.serial,
            &deploy_and_attach_cmd,
            Duration::from_secs(18),
        )?;
        if out.contains("__AUI_ATTACHED__") {
            Ok(())
        } else {
            let detail = extract_abs_dir(&out).unwrap_or_else(|| out.trim().to_string());
            Err(io::Error::other(format!("attach-agent failed: {detail}")))
        }
    }

    fn wait_for_agent(
        serial: &str,
        socket_name: &str,
        timeout: Duration,
    ) -> io::Result<(TcpStream, ProbeHandshake)> {
        let deadline = Instant::now() + timeout;
        let backoffs = [10u64, 15, 25, 40, 60, 80, 100];
        let mut attempt = 0usize;
        loop {
            match connect_and_ping_direct(serial, socket_name) {
                Ok(res) => return Ok(res),
                Err(e) => {
                    if Instant::now() >= deadline {
                        return Err(e);
                    }
                    let wait_ms = backoffs[attempt.min(backoffs.len() - 1)];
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

fn detect_process_abi(serial: &str, pid: u32) -> Option<&'static str> {
    let cmd = format!("readlink /proc/{pid}/exe 2>/dev/null || true");
    let out = adb_client::device_shell_text(serial, &cmd, Duration::from_secs(2)).ok()?;
    let trimmed = out.trim();
    if trimmed.contains("app_process64") {
        Some("arm64-v8a")
    } else if trimmed.contains("app_process32") {
        Some("armeabi-v7a")
    } else {
        None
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
        if device.sdk_int > 0 && device.sdk_int < 26 {
            return Ok(Self::fallback_session(
                device,
                proc,
                format!(
                    "Android API {} 低于 8.0 (API 26)，不支持 JVMTI 探针，已自动降级为只读模式",
                    device.sdk_int
                ),
            ));
        }
        if proc.debuggable {
            match AgentClient::attach(device, proc, wake) {
                Ok((client, rx, handshake)) => {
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
                    ));
                }
                Err(err) => {
                    return Ok(Self::fallback_session(
                        device,
                        proc,
                        format!("自动挂载失败已降级只读: {err}"),
                    ));
                }
            }
        }

        Ok(Self::fallback_session(
            device,
            proc,
            "非 Debug 包，已自动启用纯 ADB 只读模式".to_string(),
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
        let max_valid = format!("com.{}", "a".repeat(MAX_PACKAGE_NAME_LEN - 4));
        assert_eq!(max_valid.len(), MAX_PACKAGE_NAME_LEN);
        assert!(validate_package_name(&max_valid).is_ok());

        let too_long = format!("com.{}", "a".repeat(MAX_PACKAGE_NAME_LEN - 3));
        assert_eq!(too_long.len(), MAX_PACKAGE_NAME_LEN + 1);
        assert!(validate_package_name(&too_long).is_err());

        let too_long_proc = format!("{}:remote", "a".repeat(MAX_PACKAGE_NAME_LEN - 3));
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
    fn generates_atomic_deploy_and_fast_attach_scripts_with_safer_dcl_and_multiuser() {
        let run_as_primary = build_run_as_prefix("com.demo.app", 0).unwrap();
        assert_eq!(run_as_primary, "run-as 'com.demo.app'");
        let run_as_work = build_run_as_prefix("com.demo.app", 10).unwrap();
        assert_eq!(run_as_work, "run-as --user 10 'com.demo.app'");
        assert!(build_run_as_prefix("com.demo;id", 0).is_err());

        let attach = format_attach_agent_invocation(4321, "com.demo.app:push").unwrap();
        let fast = build_fast_attach_cmd(
            &run_as_primary,
            "libaui_loader_arm64-v8a_deadbeef.so",
            "aui_agent_cafebabe.dex",
            "aui_4321",
            &attach,
        );
        assert!(fast.contains("if [ -f code_cache/libaui_loader_arm64-v8a_deadbeef.so ] && [ -f code_cache/aui_agent_cafebabe.dex ]"));
        assert!(fast.contains("__AUI_ATTACHED__"));
        assert!(fast.contains("__AUI_NEED_PUSH__"));

        let deploy = build_atomic_deploy_and_attach_cmd(
            &run_as_work,
            "libaui_loader_arm64-v8a_deadbeef.so",
            "aui_agent_cafebabe.dex",
            "/data/local/tmp/libaui_loader_arm64-v8a_deadbeef.so",
            "/data/local/tmp/aui_agent_cafebabe.dex",
            "aui_4321",
            &attach,
        );
        // Atomic copy-chmod-mv for both .so (555) and .dex (444 for Android 14+ Safer DCL) + tmp cleanup
        assert!(deploy.contains("run-as --user 10 'com.demo.app' sh -c 'mkdir -p code_cache"));
        assert!(deploy.contains(
            "cp /data/local/tmp/libaui_loader_arm64-v8a_deadbeef.so code_cache/libaui_loader_arm64-v8a_deadbeef.so.$$ && chmod 555 code_cache/libaui_loader_arm64-v8a_deadbeef.so.$$ && mv code_cache/libaui_loader_arm64-v8a_deadbeef.so.$$ code_cache/libaui_loader_arm64-v8a_deadbeef.so"
        ));
        assert!(deploy.contains(
            "cp /data/local/tmp/aui_agent_cafebabe.dex code_cache/aui_agent_cafebabe.dex.$$ && chmod 444 code_cache/aui_agent_cafebabe.dex.$$ && mv code_cache/aui_agent_cafebabe.dex.$$ code_cache/aui_agent_cafebabe.dex"
        ));
        assert!(deploy.contains("rm -f /data/local/tmp/libaui_loader_arm64-v8a_deadbeef.so /data/local/tmp/aui_agent_cafebabe.dex"));
        assert!(deploy.contains("__AUI_DEPLOY_ERR__"));
        assert!(deploy.contains("cmd activity attach-agent 4321 \"$ARG\" || am attach-agent 'com.demo.app:push' \"$ARG\""));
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
