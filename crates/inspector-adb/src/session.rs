use crate::adb_client;
use crate::agent_assets::{AGENT_DEX, loader_for_abi, short_hash};
use crate::discovery::{DeviceInfo, ProcessInfo};
use crate::fallback::capture_fallback_snapshot;
use inspector_protocol::{
    AgentMessage, AgentRequest, FRAME_JSON, FRAME_JSON_ZLIB, FRAME_PNG, NetworkRecord,
    PropertyItem, PropertyValue, Snapshot, UiNode, decode_json_payload, read_frame,
    read_json_frame, write_json_frame,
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

enum ResponseItem {
    Message {
        msg: Box<AgentMessage>,
        png: Option<Vec<u8>>,
    },
    Error(String),
}

fn validate_package_name(pkg: &str) -> io::Result<()> {
    if pkg.is_empty()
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
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let base_pkg = proc
            .package_name
            .split(':')
            .next()
            .unwrap_or(&proc.package_name);
        validate_package_name(base_pkg)?;
        let socket_name = format!("aui_{}", proc.pid);

        // Fast direct reuse over ADB smart-socket (`localabstract:`): zero `adb forward`, ~4ms
        if let Ok(stream) = connect_and_ping_direct(&device.serial, &socket_name) {
            return Self::from_connected_stream(stream);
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
                        Ok(stream) => return Self::from_connected_stream(stream),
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

        let run_as_prefix = if proc.user_id > 0 {
            format!("run-as --user {} {base_pkg}", proc.user_id)
        } else {
            format!("run-as {base_pkg}")
        };
        let pid_str = proc.pid.to_string();
        let proc_name = &proc.package_name;

        // Combined single-shell fast path: if matching-hash .so and .dex are already in code_cache,
        // attach immediately in the same shell roundtrip (no extra push or attach subprocess).
        let fast_cmd = format!(
            "APP_DIR=$({run_as_prefix} sh -c 'if [ -f code_cache/{so_name} ] && [ -f code_cache/{dex_name} ]; then pwd; fi'); \
             if [ -n \"$APP_DIR\" ]; then \
               ARG=\"$APP_DIR/code_cache/{so_name}=$APP_DIR/code_cache/{dex_name}:{socket_name}\"; \
               (cmd activity attach-agent {pid_str} \"$ARG\" || am attach-agent {proc_name} \"$ARG\") && echo __AUI_ATTACHED__; \
             else \
               echo __AUI_NEED_PUSH__; \
             fi"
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
        let deploy_and_attach_cmd = format!(
            "APP_DIR=$({run_as_prefix} sh -c 'mkdir -p code_cache && \
             ([ -f code_cache/{so_name} ] || (cp {tmp_so} code_cache/{so_name}.$$ && chmod 555 code_cache/{so_name}.$$ && mv code_cache/{so_name}.$$ code_cache/{so_name})) && \
             ([ -f code_cache/{dex_name} ] || (cp {tmp_dex} code_cache/{dex_name}.$$ && chmod 444 code_cache/{dex_name}.$$ && mv code_cache/{dex_name}.$$ code_cache/{dex_name})) && pwd'); \
             rm -f {tmp_so} {tmp_dex}; \
             if [ -z \"$APP_DIR\" ]; then echo __AUI_DEPLOY_ERR__; exit 1; fi; \
             ARG=\"$APP_DIR/code_cache/{so_name}=$APP_DIR/code_cache/{dex_name}:{socket_name}\"; \
             (cmd activity attach-agent {pid_str} \"$ARG\" || am attach-agent {proc_name} \"$ARG\") && echo __AUI_ATTACHED__"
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

    fn wait_for_agent(serial: &str, socket_name: &str, timeout: Duration) -> io::Result<TcpStream> {
        let deadline = Instant::now() + timeout;
        let backoffs = [10u64, 15, 25, 40, 60, 80, 100];
        let mut attempt = 0usize;
        loop {
            match connect_and_ping_direct(serial, socket_name) {
                Ok(s) => return Ok(s),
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
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let reader_sock = stream.try_clone()?;
        let shutdown_handle = stream.try_clone()?;

        let (resp_tx, resp_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();

        thread::spawn(move || {
            let mut reader = BufReader::with_capacity(64 * 1024, reader_sock);
            loop {
                match read_frame(&mut reader) {
                    Ok((kind @ (FRAME_JSON | FRAME_JSON_ZLIB), payload)) => {
                        match decode_json_payload::<AgentMessage>(kind, &payload) {
                            Ok(AgentMessage::PageChanged { reason }) => {
                                let _ = event_tx.send(SessionEvent::PageChanged { reason });
                            }
                            Ok(AgentMessage::NetworkEvent { record }) => {
                                let _ = event_tx.send(SessionEvent::NetworkEvent(Box::new(record)));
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
                                            let _ = event_tx.send(SessionEvent::Disconnected {
                                                reason: reason.clone(),
                                            });
                                            let _ = resp_tx.send(ResponseItem::Error(reason));
                                            break;
                                        }
                                        Err(e) => {
                                            let _ = event_tx.send(SessionEvent::Disconnected {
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
                                let _ = event_tx.send(SessionEvent::Disconnected {
                                    reason: reason.clone(),
                                });
                                let _ = resp_tx.send(ResponseItem::Error(reason));
                                break;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let _ = event_tx.send(SessionEvent::Disconnected {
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
        let mut ch = self
            .rpc
            .lock()
            .map_err(|_| io::Error::other("rpc channel poisoned"))?;
        if let Err(e) = write_json_frame(&mut ch.writer, req) {
            let _ = self.shutdown_handle.shutdown(Shutdown::Both);
            return Err(e);
        }
        match ch.resp_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(ResponseItem::Message { msg, png }) => Ok((*msg, png)),
            Ok(ResponseItem::Error(err)) => Err(io::Error::other(err)),
            Err(_) => {
                // Tear down the stream so a late response can never desync subsequent requests
                let _ = self.shutdown_handle.shutdown(Shutdown::Both);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Agent response timed out",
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

fn ping_stream(mut stream: TcpStream) -> io::Result<TcpStream> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
    write_json_frame(&mut stream, &AgentRequest::Ping)?;
    // Skip any interleaved PageChanged / NetworkEvent notifications before Pong arrives
    for _ in 0..8 {
        match read_json_frame::<_, AgentMessage>(&mut stream)? {
            AgentMessage::Pong => {
                let _ = stream.set_read_timeout(None);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                return Ok(stream);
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

fn connect_and_ping_direct(serial: &str, socket_name: &str) -> io::Result<TcpStream> {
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
            match AgentClient::attach(device, proc) {
                Ok((client, rx)) => {
                    return Ok((
                        Self {
                            mode: ConnectionMode::AgentAttached,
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

    pub fn set_auto_sync(&self, enabled: bool) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let _ = client.request(&AgentRequest::SetAutoSync { enabled })?;
                Ok(())
            }
            SessionInner::Fallback { .. } => Ok(()),
        }
    }

    pub fn set_network_capture(&self, enabled: bool) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let _ = client.request(&AgentRequest::SetNetworkCapture { enabled })?;
                Ok(())
            }
            SessionInner::Fallback { .. } => Ok(()),
        }
    }

    pub fn fetch_network_history(&self) -> io::Result<(Vec<NetworkRecord>, bool)> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, _) = client.request(&AgentRequest::GetNetworkHistory)?;
                match msg {
                    AgentMessage::NetworkHistory { records, capturing } => Ok((records, capturing)),
                    AgentMessage::Error { message } => Err(io::Error::other(message)),
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback { .. } => Ok((Vec::new(), false)),
        }
    }

    pub fn clear_network_history(&self) -> io::Result<()> {
        match &self.inner {
            SessionInner::Agent(client) => {
                let _ = client.request(&AgentRequest::ClearNetworkHistory)?;
                Ok(())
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

        assert_eq!(
            extract_abs_dir("WARNING: linker noise\n/data/user/0/com.demo.app\n"),
            Some("/data/user/0/com.demo.app".to_string())
        );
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
            write_json_frame(&mut sock, &AgentMessage::Pong).unwrap();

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
                        response_body: Some("x".repeat(2048)),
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
        let stream = ping_stream(stream).unwrap();
        let (client, event_rx) = AgentClient::from_connected_stream(stream).unwrap();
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
        drop(client);
        server.join().unwrap();
    }
}
