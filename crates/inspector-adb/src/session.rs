use crate::agent_assets::{AGENT_DEX, loader_for_abi, short_hash};
use crate::discovery::{DeviceInfo, ProcessInfo, run_adb_text_timeout, run_adb_timeout};
use crate::fallback::capture_fallback_snapshot;
use inspector_protocol::{
    AgentMessage, AgentRequest, FRAME_JSON, FRAME_PNG, NetworkRecord, PropertyValue, Snapshot,
    UiNode, read_frame, read_json_frame, write_json_frame,
};
use std::fs;
use std::io;
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

static STAGE_SEQ: AtomicU64 = AtomicU64::new(1);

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

struct ForwardGuard {
    serial: String,
    local_port: u16,
    armed: bool,
}

impl ForwardGuard {
    fn create(serial: &str, socket_name: &str) -> io::Result<Self> {
        let port_str = run_adb_text_timeout(
            &[
                "-s",
                serial,
                "forward",
                "tcp:0",
                &format!("localabstract:{socket_name}"),
            ],
            Duration::from_secs(5),
        )?;
        let local_port: u16 = port_str.trim().parse().map_err(|_| {
            io::Error::other(format!("Unexpected adb forward port output: '{port_str}'"))
        })?;
        Ok(Self {
            serial: serial.to_string(),
            local_port,
            armed: true,
        })
    }

    fn port(&self) -> u16 {
        self.local_port
    }

    fn disarm(mut self) -> u16 {
        self.armed = false;
        self.local_port
    }
}

impl Drop for ForwardGuard {
    fn drop(&mut self) {
        if self.armed {
            remove_adb_forward_async(self.serial.clone(), self.local_port);
        }
    }
}

fn remove_adb_forward_sync(serial: &str, local_port: u16, timeout: Duration) {
    let _ = run_adb_timeout(
        &[
            "-s",
            serial,
            "forward",
            "--remove",
            &format!("tcp:{local_port}"),
        ],
        timeout,
    );
}

fn remove_adb_forward_async(serial: String, local_port: u16) {
    thread::spawn(move || {
        remove_adb_forward_sync(&serial, local_port, Duration::from_secs(3));
    });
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

fn write_staged_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Ok(meta) = fs::metadata(path)
        && meta.len() == bytes.len() as u64
    {
        return Ok(());
    }
    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

struct RpcChannel {
    writer: TcpStream,
    resp_rx: mpsc::Receiver<ResponseItem>,
}

struct AgentClient {
    serial: String,
    local_port: u16,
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

        // Create a single `adb forward` and reuse it across existing-probe check and fresh attach
        let forward = ForwardGuard::create(&device.serial, &socket_name)?;

        // Single fast ping: if probe is already attached on this PID, reuse immediately
        if let Ok(stream) = connect_and_ping(forward.port()) {
            return Self::from_connected_stream(&device.serial, forward, stream);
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
                        forward.port(),
                        Duration::from_millis(2400),
                    ) {
                        Ok(stream) => {
                            return Self::from_connected_stream(&device.serial, forward, stream);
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

        let run_as_prefix = if proc.user_id > 0 {
            format!("run-as --user {} {base_pkg}", proc.user_id)
        } else {
            format!("run-as {base_pkg}")
        };

        // Fast path: check if same-hash .so and .dex are already deployed in target code_cache
        let check_cmd = format!(
            "{run_as_prefix} sh -c 'if [ -f code_cache/{so_name} ] && [ -f code_cache/{dex_name} ]; then echo READY; pwd; fi'"
        );
        let existing_out = run_adb_text_timeout(
            &["-s", &device.serial, "shell", &check_cmd],
            Duration::from_secs(5),
        )
        .unwrap_or_default();

        let app_data_dir = if existing_out.lines().any(|l| l.trim() == "READY") {
            extract_abs_dir(&existing_out).unwrap_or_else(|| format!("/data/data/{base_pkg}"))
        } else {
            let stage_dir = std::env::temp_dir().join("android_ui_inspector_stage");
            fs::create_dir_all(&stage_dir)?;
            let host_so = stage_dir.join(&so_name);
            let host_dex = stage_dir.join(&dex_name);
            write_staged_atomic(&host_so, loader_bytes)?;
            write_staged_atomic(&host_dex, AGENT_DEX)?;

            let tmp_so = format!("/data/local/tmp/{so_name}");
            let tmp_dex = format!("/data/local/tmp/{dex_name}");
            run_adb_timeout(
                &[
                    "-s",
                    &device.serial,
                    "push",
                    &host_so.to_string_lossy(),
                    &tmp_so,
                ],
                Duration::from_secs(15),
            )?;
            run_adb_timeout(
                &[
                    "-s",
                    &device.serial,
                    "push",
                    &host_dex.to_string_lossy(),
                    &tmp_dex,
                ],
                Duration::from_secs(15),
            )?;

            // Atomic copy-if-missing with `chmod 555` (.so) and `chmod 444` (DEX read-only for Android 14+ Safer DCL)
            let copy_and_pwd = format!(
                "{run_as_prefix} sh -c 'mkdir -p code_cache && ([ -f code_cache/{so_name} ] || (cp {tmp_so} code_cache/{so_name}.$$ && chmod 555 code_cache/{so_name}.$$ && mv code_cache/{so_name}.$$ code_cache/{so_name})) && ([ -f code_cache/{dex_name} ] || (cp {tmp_dex} code_cache/{dex_name}.$$ && chmod 444 code_cache/{dex_name}.$$ && mv code_cache/{dex_name}.$$ code_cache/{dex_name})) && pwd'"
            );
            let copy_res = run_adb_text_timeout(
                &["-s", &device.serial, "shell", &copy_and_pwd],
                Duration::from_secs(12),
            );
            let _ = run_adb_timeout(
                &["-s", &device.serial, "shell", "rm", "-f", &tmp_so, &tmp_dex],
                Duration::from_secs(4),
            );
            let out = copy_res?;
            extract_abs_dir(&out).unwrap_or_else(|| format!("/data/data/{base_pkg}"))
        };

        let remote_so = format!("{app_data_dir}/code_cache/{so_name}");
        let remote_dex = format!("{app_data_dir}/code_cache/{dex_name}");
        let attach_arg = format!("{remote_so}={remote_dex}:{socket_name}");

        // Android 8.0–16: try `cmd activity attach-agent <pid>` first, then fall back to
        // `am attach-agent <process_name>` for Android 8.x ROMs expecting process name.
        let pid_str = proc.pid.to_string();
        if let Err(primary_err) = run_adb_timeout(
            &[
                "-s",
                &device.serial,
                "shell",
                "cmd",
                "activity",
                "attach-agent",
                &pid_str,
                &attach_arg,
            ],
            Duration::from_secs(10),
        ) {
            run_adb_timeout(
                &[
                    "-s",
                    &device.serial,
                    "shell",
                    "am",
                    "attach-agent",
                    &proc.package_name,
                    &attach_arg,
                ],
                Duration::from_secs(10),
            )
            .map_err(|_| primary_err)?;
        }
        Ok(())
    }

    fn wait_for_agent(_serial: &str, local_port: u16, timeout: Duration) -> io::Result<TcpStream> {
        let deadline = Instant::now() + timeout;
        // `adb forward` accepts local TCP immediately and closes with EOF if remote LocalServerSocket
        // is not bound yet, so retry the full connect + Ping handshake until the agent thread is ready.
        loop {
            match connect_and_ping(local_port) {
                Ok(s) => return Ok(s),
                Err(e) => {
                    if Instant::now() >= deadline {
                        return Err(e);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    fn from_connected_stream(
        serial: &str,
        forward: ForwardGuard,
        stream: TcpStream,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let mut reader = stream.try_clone()?;
        let shutdown_handle = stream.try_clone()?;
        let local_port = forward.disarm();

        let (resp_tx, resp_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();

        thread::spawn(move || {
            loop {
                match read_frame(&mut reader) {
                    Ok((FRAME_JSON, payload)) => {
                        match serde_json::from_slice::<AgentMessage>(&payload) {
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
            serial: serial.to_string(),
            local_port,
            rpc: Mutex::new(RpcChannel {
                writer: stream,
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
            let _ = ch.writer.shutdown(Shutdown::Both);
            return Err(e);
        }
        match ch.resp_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(ResponseItem::Message { msg, png }) => Ok((*msg, png)),
            Ok(ResponseItem::Error(err)) => Err(io::Error::other(err)),
            Err(_) => {
                // Tear down the stream so a late response can never desync subsequent requests
                let _ = ch.writer.shutdown(Shutdown::Both);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Agent response timed out",
                ))
            }
        }
    }
    fn close_sync(&self) {
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
        remove_adb_forward_sync(&self.serial, self.local_port, Duration::from_millis(600));
    }
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        // Wake the blocked reader thread immediately and remove adb forward asynchronously off main thread
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
        remove_adb_forward_async(self.serial.clone(), self.local_port);
    }
}

fn detect_process_abi(serial: &str, pid: u32) -> Option<&'static str> {
    let cmd = format!("readlink /proc/{pid}/exe 2>/dev/null || true");
    let out = run_adb_text_timeout(&["-s", serial, "shell", &cmd], Duration::from_secs(2)).ok()?;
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

fn connect_and_ping(port: u16) -> io::Result<TcpStream> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
    write_json_frame(&mut stream, &AgentRequest::Ping)?;
    // Skip any interleaved PageChanged notifications before Pong arrives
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
        "Timed out waiting for Pong past PageChanged events",
    ))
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

    /// Connects using zero-config JVMTI attach for debuggable processes,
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
        match &self.inner {
            SessionInner::Agent(client) => {
                let (msg, png) = client.request(&AgentRequest::GetSnapshot {
                    include_screenshot: true,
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

    /// Synchronously shuts down socket and removes `adb forward` with a short timeout (for app quit).
    pub fn close_sync(&self) {
        if let SessionInner::Agent(client) = &self.inner {
            client.close_sync();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn handles_ping_and_interleaved_page_changed_events_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            // 1. Handshake Ping -> Pong
            let (kind, payload) = read_frame(&mut sock).unwrap();
            assert_eq!(kind, FRAME_JSON);
            let req: AgentRequest = serde_json::from_slice(&payload).unwrap();
            assert!(matches!(req, AgentRequest::Ping));
            write_json_frame(&mut sock, &AgentMessage::Pong).unwrap();

            // 2. Push PageChanged before responding to ResetAll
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
            write_json_frame(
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
                        request_body: None,
                        request_body_bytes: 0,
                        request_body_truncated: false,
                        request_body_binary: false,
                        request_content_type: None,
                        status_code: Some(200),
                        status_message: Some("OK".into()),
                        response_headers: vec![],
                        response_body: Some(r#"{"ok":true}"#.into()),
                        response_body_bytes: 11,
                        response_body_truncated: false,
                        response_body_binary: false,
                        response_content_type: Some("application/json".into()),
                        error: None,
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

        let stream = connect_and_ping(port).unwrap();
        let forward = ForwardGuard {
            serial: "mock".into(),
            local_port: port,
            armed: false,
        };
        let (client, event_rx) =
            AgentClient::from_connected_stream("mock", forward, stream).unwrap();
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
            SessionEvent::NetworkEvent(rec) if rec.request_id == 99 && rec.status_code == Some(200)
        ));
        // Disarm Drop forward removal on mock serial (safe no-op)
        drop(client);
        server.join().unwrap();
    }
}
