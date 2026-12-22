use crate::agent_assets::{AGENT_DEX, loader_for_abi, short_hash};
use crate::discovery::{DeviceInfo, ProcessInfo, run_adb, run_adb_text};
use crate::fallback::capture_fallback_snapshot;
use inspector_protocol::{
    AgentMessage, AgentRequest, FRAME_JSON, FRAME_PNG, PropertyValue, Snapshot, UiNode, read_frame,
    write_json_frame,
};
use std::fs;
use std::io;
use std::net::TcpStream;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum SessionEvent {
    PageChanged { reason: String },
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

struct AgentClient {
    serial: String,
    local_port: u16,
    writer: Arc<Mutex<TcpStream>>,
    resp_rx: Mutex<mpsc::Receiver<ResponseItem>>,
}

impl AgentClient {
    fn try_connect_existing(
        serial: &str,
        socket_name: &str,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let port_str = run_adb_text(&[
            "-s",
            serial,
            "forward",
            "tcp:0",
            &format!("localabstract:{socket_name}"),
        ])?;
        let local_port: u16 = port_str.trim().parse().map_err(|_| {
            io::Error::other(format!("Unexpected adb forward port output: '{port_str}'"))
        })?;
        Self::connect_forwarded(serial, local_port, Duration::from_millis(250))
    }

    fn attach(
        device: &DeviceInfo,
        proc: &ProcessInfo,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let base_pkg = proc
            .package_name
            .split(':')
            .next()
            .unwrap_or(&proc.package_name);
        let socket_name = format!("aui_{}", proc.pid);

        // Reuse an already-attached probe if this PID is already listening (avoids re-attaching)
        if let Ok(existing) = Self::try_connect_existing(&device.serial, &socket_name) {
            return Ok(existing);
        }

        let (abi_name, loader_bytes) = loader_for_abi(&device.abi)
            .ok_or_else(|| io::Error::other(format!("Unsupported device ABI: '{}'", device.abi)))?;

        let so_hash = short_hash(loader_bytes);
        let dex_hash = short_hash(AGENT_DEX);
        let so_name = format!("libaui_loader_{abi_name}_{so_hash}.so");
        let dex_name = format!("aui_agent_{dex_hash}.dex");

        // Stage bundled bytes to host temp dir for `adb push`
        let stage_dir = std::env::temp_dir().join("android_ui_inspector_stage");
        fs::create_dir_all(&stage_dir)?;
        let host_so = stage_dir.join(&so_name);
        let host_dex = stage_dir.join(&dex_name);
        if !host_so.exists() {
            fs::write(&host_so, loader_bytes)?;
        }
        if !host_dex.exists() {
            fs::write(&host_dex, AGENT_DEX)?;
        }

        let tmp_so = format!("/data/local/tmp/{so_name}");
        let tmp_dex = format!("/data/local/tmp/{dex_name}");
        run_adb(&[
            "-s",
            &device.serial,
            "push",
            &host_so.to_string_lossy(),
            &tmp_so,
        ])?;
        run_adb(&[
            "-s",
            &device.serial,
            "push",
            &host_dex.to_string_lossy(),
            &tmp_dex,
        ])?;

        // Never truncate/overwrite an already-mapped .so in-place: copy atomically only if missing
        let copy_cmd = format!(
            "run-as {base_pkg} sh -c 'mkdir -p code_cache && ([ -f code_cache/{so_name} ] || (cp {tmp_so} code_cache/{so_name}.tmp && chmod 755 code_cache/{so_name}.tmp && mv code_cache/{so_name}.tmp code_cache/{so_name})) && ([ -f code_cache/{dex_name} ] || (cp {tmp_dex} code_cache/{dex_name}.tmp && chmod 755 code_cache/{dex_name}.tmp && mv code_cache/{dex_name}.tmp code_cache/{dex_name}))'"
        );
        run_adb(&["-s", &device.serial, "shell", &copy_cmd])?;

        let app_data_dir =
            run_adb_text(&["-s", &device.serial, "shell", "run-as", base_pkg, "pwd"])
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("/data/data/{base_pkg}"));

        let remote_so = format!("{app_data_dir}/code_cache/{so_name}");
        let remote_dex = format!("{app_data_dir}/code_cache/{dex_name}");
        let attach_arg = format!("{remote_so}={remote_dex}:{socket_name}");

        run_adb(&[
            "-s",
            &device.serial,
            "shell",
            "cmd",
            "activity",
            "attach-agent",
            &proc.pid.to_string(),
            &attach_arg,
        ])?;

        let port_str = run_adb_text(&[
            "-s",
            &device.serial,
            "forward",
            "tcp:0",
            &format!("localabstract:{socket_name}"),
        ])?;
        let local_port: u16 = port_str.trim().parse().map_err(|_| {
            io::Error::other(format!("Unexpected adb forward port output: '{port_str}'"))
        })?;

        Self::connect_forwarded(&device.serial, local_port, Duration::from_millis(2000))
    }

    fn connect_forwarded(
        serial: &str,
        local_port: u16,
        timeout: Duration,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let deadline = Instant::now() + timeout;
        // `adb forward` accepts local TCP immediately and closes with EOF if remote LocalServerSocket
        // is not bound yet, so retry the full connect + Ping handshake until the agent thread is ready.
        let stream = loop {
            match connect_and_ping(local_port) {
                Ok(s) => break s,
                Err(e) => {
                    if Instant::now() >= deadline {
                        let _ = run_adb(&[
                            "-s",
                            serial,
                            "forward",
                            "--remove",
                            &format!("tcp:{local_port}"),
                        ]);
                        return Err(e);
                    }
                    thread::sleep(Duration::from_millis(120));
                }
            }
        };

        let mut reader = stream.try_clone()?;
        let writer = Arc::new(Mutex::new(stream));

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
                                        _ => None,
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
                                let _ =
                                    resp_tx.send(ResponseItem::Error(format!("Decode error: {e}")));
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
            writer,
            resp_rx: Mutex::new(resp_rx),
        };
        Ok((client, event_rx))
    }

    fn request(&self, req: &AgentRequest) -> io::Result<(AgentMessage, Option<Vec<u8>>)> {
        {
            let mut w = self
                .writer
                .lock()
                .map_err(|_| io::Error::other("writer poisoned"))?;
            write_json_frame(&mut *w, req)?;
        }
        let rx = self
            .resp_rx
            .lock()
            .map_err(|_| io::Error::other("rx poisoned"))?;
        match rx.recv_timeout(Duration::from_secs(8)) {
            Ok(ResponseItem::Message { msg, png }) => Ok((*msg, png)),
            Ok(ResponseItem::Error(err)) => Err(io::Error::other(err)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Agent response timed out",
            )),
        }
    }
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        let _ = run_adb(&[
            "-s",
            &self.serial,
            "forward",
            "--remove",
            &format!("tcp:{}", self.local_port),
        ]);
    }
}

fn connect_and_ping(port: u16) -> io::Result<TcpStream> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    write_json_frame(&mut stream, &AgentRequest::Ping)?;
    let (kind, payload) = read_frame(&mut stream)?;
    if kind != FRAME_JSON {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected JSON Pong frame",
        ));
    }
    match serde_json::from_slice::<AgentMessage>(&payload) {
        Ok(AgentMessage::Pong) => {
            let _ = stream.set_read_timeout(None);
            Ok(stream)
        }
        Ok(other) => Err(io::Error::other(format!(
            "Unexpected ping reply: {other:?}"
        ))),
        Err(e) => Err(io::Error::new(io::ErrorKind::InvalidData, e)),
    }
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
    /// Connects using zero-config JVMTI attach for debuggable processes,
    /// falling back automatically to pure-ADB read-only mode if unavailable.
    pub fn connect_auto(
        device: &DeviceInfo,
        proc: &ProcessInfo,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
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
                    eprintln!(
                        "[inspector-adb] Agent attach failed for {}: {err}",
                        proc.package_name
                    );
                    let (_tx, rx) = mpsc::channel();
                    return Ok((
                        Self {
                            mode: ConnectionMode::ReadOnlyFallback {
                                reason: format!("自动挂载失败已降级只读: {err}"),
                            },
                            inner: SessionInner::Fallback {
                                serial: device.serial.clone(),
                                package_name: proc.package_name.clone(),
                                pid: proc.pid,
                            },
                        },
                        rx,
                    ));
                }
            }
        }

        let (_tx, rx) = mpsc::channel();
        Ok((
            Self {
                mode: ConnectionMode::ReadOnlyFallback {
                    reason: "非 Debug 包，已自动启用纯 ADB 只读模式".to_string(),
                },
                inner: SessionInner::Fallback {
                    serial: device.serial.clone(),
                    package_name: proc.package_name.clone(),
                    pid: proc.pid,
                },
            },
            rx,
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
                    other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
                }
            }
            SessionInner::Fallback { .. } => Ok(0),
        }
    }
}
