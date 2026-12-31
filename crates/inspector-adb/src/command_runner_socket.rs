//! Direct ADB Smart Socket streaming execution for high-frequency host-file-free commands
//! (`shell`, `exec-out`, `logcat`, `devices`), eliminating per-run `adb` CLI subprocess forks
//! while preserving timeouts, streaming batches, cancellation, binary file capture, and serial
//! injection guards.

use crate::adb_client;
use crate::command_runner::{
    AdbCommandHandle, AdbRunEvent, BATCH_FLUSH_INTERVAL, BATCH_FLUSH_MAX_LINES, MAX_LINE_BYTES,
    OutputLine, OutputStreamKind, copy_binary_pipe, shell_single_quote, validate_adb_serial,
    validate_no_control_chars,
};
use std::fs;
use std::io::{self, Read};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const SOCKET_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const SOCKET_STREAM_POLL_TIMEOUT: Duration = Duration::from_millis(250);
const SHELL_V2_ID_STDOUT: u8 = 1;
const SHELL_V2_ID_STDERR: u8 = 2;
const SHELL_V2_ID_EXIT: u8 = 3;
const MAX_SHELL_V2_PACKET_BYTES: usize = 4 * 1024 * 1024;
const MAX_ADB_SERVICE_LEN: usize = 0xFFFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SmartSocketRoute {
    HostDevices { long_format: bool },
    DeviceShell { serial: String, command: String },
    DeviceExecOut { serial: String, command: String },
    DeviceLogcat { serial: String, command: String },
}

/// Classifies `adb <args...>` into a direct Smart Socket route when safe and supported.
/// Always validates any `-s <serial>` argument against control/newline/metacharacter injection.
/// Host-file or daemon-control commands (`install`, `push`, `pull`, `start-server`, `kill-server`,
/// `connect`, `forward`, `bugreport`, etc.) return `Ok(None)` so they stay on the CLI path.
pub(crate) fn classify_smart_socket_route(args: &[String]) -> io::Result<Option<SmartSocketRoute>> {
    let (serial, rest) = if args.first().map(String::as_str) == Some("-s") {
        let Some(raw_serial) = args.get(1) else {
            return Ok(None);
        };
        let clean = validate_adb_serial(raw_serial)?;
        if clean.is_empty() {
            return Ok(None);
        }
        (Some(clean.to_string()), &args[2..])
    } else if args.first().is_some_and(|a| a.starts_with('-')) {
        return Ok(None);
    } else {
        (None, args)
    };

    let Some(subcmd) = rest.first().map(String::as_str) else {
        return Ok(None);
    };

    match subcmd {
        "devices" if serial.is_none() => match rest {
            [only] if only == "devices" => {
                Ok(Some(SmartSocketRoute::HostDevices { long_format: false }))
            }
            [_, flag] if flag == "-l" => {
                Ok(Some(SmartSocketRoute::HostDevices { long_format: true }))
            }
            _ => Ok(None),
        },
        "shell" => {
            let Some(serial) = serial else {
                return Ok(None);
            };
            let tail = &rest[1..];
            if tail.is_empty() || tail[0].starts_with('-') {
                return Ok(None);
            }
            let command = tail.join(" ");
            if "shell,v2,raw:".len() + command.len() > MAX_ADB_SERVICE_LEN {
                return Ok(None);
            }
            Ok(Some(SmartSocketRoute::DeviceShell { serial, command }))
        }
        "exec-out" => {
            let Some(serial) = serial else {
                return Ok(None);
            };
            let tail = &rest[1..];
            if tail.is_empty() || tail[0].starts_with('-') {
                return Ok(None);
            }
            let command = tail.join(" ");
            if "exec-out:".len() + command.len() > MAX_ADB_SERVICE_LEN {
                return Ok(None);
            }
            Ok(Some(SmartSocketRoute::DeviceExecOut { serial, command }))
        }
        "logcat" => {
            let Some(serial) = serial else {
                return Ok(None);
            };
            let tail = &rest[1..];
            for tok in tail {
                validate_no_control_chars("logcat 参数", tok)?;
            }
            let command = if tail.is_empty() {
                "logcat".to_string()
            } else {
                let quoted = tail
                    .iter()
                    .map(|a| shell_single_quote(a))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("logcat {quoted}")
            };
            if "shell,v2,raw:".len() + command.len() > MAX_ADB_SERVICE_LEN {
                return Ok(None);
            }
            Ok(Some(SmartSocketRoute::DeviceLogcat { serial, command }))
        }
        _ => Ok(None),
    }
}

pub(crate) fn spawn_smart_socket_command<F>(
    route: SmartSocketRoute,
    binary_out_path: Option<PathBuf>,
    on_event: F,
) -> io::Result<AdbCommandHandle>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    spawn_smart_socket_command_at(
        adb_client::adb_server_addr(),
        route,
        binary_out_path,
        true,
        on_event,
    )
}

pub(crate) fn spawn_smart_socket_command_at<F>(
    addr: SocketAddr,
    route: SmartSocketRoute,
    binary_out_path: Option<PathBuf>,
    auto_start: bool,
    on_event: F,
) -> io::Result<AdbCommandHandle>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let wake = Arc::new((Mutex::new(false), Condvar::new()));
    let shutdown_stream: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
    let handle =
        AdbCommandHandle::new_with_shutdown(cancel_flag.clone(), wake, shutdown_stream.clone());

    let on_event = Arc::new(on_event);
    let started = Instant::now();

    thread::Builder::new()
        .name("adb-socket-runner".into())
        .spawn(move || {
            run_smart_socket_loop(
                addr,
                route,
                binary_out_path,
                auto_start,
                cancel_flag,
                shutdown_stream,
                on_event,
                started,
            );
        })
        .map_err(|e| io::Error::other(format!("无法创建 ADB Smart Socket 执行线程：{e}")))?;

    Ok(handle)
}

struct LineBatchEmitter<F> {
    batch: Vec<OutputLine>,
    last_flush: Instant,
    on_event: Arc<F>,
}

impl<F> LineBatchEmitter<F>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    fn new(on_event: Arc<F>) -> Self {
        Self {
            batch: Vec::new(),
            last_flush: Instant::now(),
            on_event,
        }
    }

    fn push(&mut self, stream: OutputStreamKind, text: String) {
        self.batch.push(OutputLine { stream, text });
        if self.batch.len() >= BATCH_FLUSH_MAX_LINES
            || self.last_flush.elapsed() >= BATCH_FLUSH_INTERVAL
        {
            self.flush();
        }
    }

    fn maybe_flush_interval(&mut self) {
        if !self.batch.is_empty() && self.last_flush.elapsed() >= BATCH_FLUSH_INTERVAL {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if !self.batch.is_empty() {
            (self.on_event)(AdbRunEvent::Lines(std::mem::take(&mut self.batch)));
            self.last_flush = Instant::now();
        }
    }
}

struct IncrementalLineSplitter {
    stream: OutputStreamKind,
    buf: Vec<u8>,
}

impl IncrementalLineSplitter {
    fn new(stream: OutputStreamKind) -> Self {
        Self {
            stream,
            buf: Vec::with_capacity(256),
        }
    }

    fn push_bytes<F>(&mut self, bytes: &[u8], emitter: &mut LineBatchEmitter<F>)
    where
        F: Fn(AdbRunEvent) + Send + Sync + 'static,
    {
        for &b in bytes {
            if b == b'\n' || b == b'\r' {
                if !self.buf.is_empty() {
                    let text = String::from_utf8_lossy(&self.buf).into_owned();
                    self.buf.clear();
                    emitter.push(self.stream, text);
                }
            } else {
                self.buf.push(b);
                if self.buf.len() >= MAX_LINE_BYTES {
                    let text = String::from_utf8_lossy(&self.buf).into_owned();
                    self.buf.clear();
                    emitter.push(self.stream, text);
                }
            }
        }
    }

    fn finish<F>(&mut self, emitter: &mut LineBatchEmitter<F>)
    where
        F: Fn(AdbRunEvent) + Send + Sync + 'static,
    {
        if !self.buf.is_empty() {
            let text = String::from_utf8_lossy(&self.buf).into_owned();
            self.buf.clear();
            emitter.push(self.stream, text);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_smart_socket_loop<F>(
    addr: SocketAddr,
    route: SmartSocketRoute,
    binary_out_path: Option<PathBuf>,
    auto_start: bool,
    cancel_flag: Arc<AtomicBool>,
    shutdown_stream: Arc<Mutex<Option<TcpStream>>>,
    on_event: Arc<F>,
    started: Instant,
) where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let mut emitter = LineBatchEmitter::new(on_event.clone());
    let mut exit_code: Option<i32> = None;
    let mut run_error: Option<String> = None;

    match route {
        SmartSocketRoute::HostDevices { long_format } => {
            let cmd = if long_format {
                "host:devices-l"
            } else {
                "host:devices"
            };
            match adb_client::host_query_at(addr, cmd, SOCKET_CONNECT_TIMEOUT, auto_start) {
                Ok(reply) => {
                    emitter.push(OutputStreamKind::Stdout, "List of devices attached".into());
                    for line in reply.lines() {
                        let trimmed = line.trim_end_matches('\r');
                        if !trimmed.is_empty() {
                            emitter.push(OutputStreamKind::Stdout, trimmed.to_string());
                        }
                    }
                    exit_code = Some(0);
                }
                Err(e) => {
                    if !cancel_flag.load(Ordering::SeqCst) {
                        exit_code = Some(1);
                        run_error = Some(e.to_string());
                    }
                }
            }
        }
        SmartSocketRoute::DeviceExecOut { serial, command } => {
            let svc = format!("exec-out:{command}");
            match adb_client::device_stream_at(
                addr,
                &serial,
                &svc,
                SOCKET_CONNECT_TIMEOUT,
                auto_start,
            ) {
                Ok(mut stream) => {
                    register_shutdown_clone(&stream, &shutdown_stream);
                    let _ = stream.set_read_timeout(Some(SOCKET_STREAM_POLL_TIMEOUT));
                    if let Some(ref path) = binary_out_path {
                        match copy_binary_pipe_socket(&mut stream, path, &cancel_flag) {
                            Ok(bytes) if !cancel_flag.load(Ordering::SeqCst) && bytes > 0 => {
                                exit_code = Some(0);
                                emitter.push(
                                    OutputStreamKind::System,
                                    format!(
                                        "✓ 已保存二进制输出（{bytes} 字节）：{}",
                                        path.display()
                                    ),
                                );
                            }
                            Ok(_) if cancel_flag.load(Ordering::SeqCst) => {
                                let _ = fs::remove_file(path);
                            }
                            Ok(_) => {
                                let _ = fs::remove_file(path);
                                exit_code = Some(1);
                                run_error =
                                    Some("未获取到截屏图像数据，请确认设备处于在线解锁状态".into());
                            }
                            Err(e) => {
                                let _ = fs::remove_file(path);
                                if !cancel_flag.load(Ordering::SeqCst) {
                                    exit_code = Some(1);
                                    run_error = Some(format!("写入文件失败：{e}"));
                                }
                            }
                        }
                    } else {
                        match stream_raw_lines(&mut stream, &cancel_flag, &mut emitter) {
                            Ok(()) => {
                                if !cancel_flag.load(Ordering::SeqCst) {
                                    exit_code = Some(0);
                                }
                            }
                            Err(e) => {
                                if !cancel_flag.load(Ordering::SeqCst) {
                                    exit_code = Some(1);
                                    run_error = Some(e.to_string());
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    if let Some(ref path) = binary_out_path {
                        let _ = fs::remove_file(path);
                    }
                    if !cancel_flag.load(Ordering::SeqCst) {
                        exit_code = Some(1);
                        run_error = Some(e.to_string());
                    }
                }
            }
        }
        SmartSocketRoute::DeviceShell { serial, command }
        | SmartSocketRoute::DeviceLogcat { serial, command } => {
            let v2_svc = format!("shell,v2,raw:{command}");
            match adb_client::device_stream_at(
                addr,
                &serial,
                &v2_svc,
                SOCKET_CONNECT_TIMEOUT,
                auto_start,
            ) {
                Ok(mut stream) => {
                    register_shutdown_clone(&stream, &shutdown_stream);
                    let _ = stream.set_read_timeout(Some(SOCKET_STREAM_POLL_TIMEOUT));
                    match stream_shell_v2(&mut stream, &cancel_flag, &mut emitter) {
                        Ok(code) => {
                            if !cancel_flag.load(Ordering::SeqCst) {
                                exit_code = code.or(Some(0));
                            }
                        }
                        Err(e) => {
                            if !cancel_flag.load(Ordering::SeqCst) {
                                exit_code = Some(1);
                                run_error = Some(e.to_string());
                            }
                        }
                    }
                }
                Err(_) if !cancel_flag.load(Ordering::SeqCst) => {
                    // Fallback to classic `shell:` service for older adbd or simple mocks
                    let legacy_svc = format!("shell:{command}");
                    match adb_client::device_stream_at(
                        addr,
                        &serial,
                        &legacy_svc,
                        SOCKET_CONNECT_TIMEOUT,
                        auto_start,
                    ) {
                        Ok(mut stream) => {
                            register_shutdown_clone(&stream, &shutdown_stream);
                            let _ = stream.set_read_timeout(Some(SOCKET_STREAM_POLL_TIMEOUT));
                            match stream_raw_lines(&mut stream, &cancel_flag, &mut emitter) {
                                Ok(()) => {
                                    if !cancel_flag.load(Ordering::SeqCst) {
                                        exit_code = Some(0);
                                    }
                                }
                                Err(e) => {
                                    if !cancel_flag.load(Ordering::SeqCst) {
                                        exit_code = Some(1);
                                        run_error = Some(e.to_string());
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            if !cancel_flag.load(Ordering::SeqCst) {
                                exit_code = Some(1);
                                run_error = Some(e.to_string());
                            }
                        }
                    }
                }
                Err(_) => {}
            }
        }
    }

    if let Ok(mut slot) = shutdown_stream.lock() {
        *slot = None;
    }

    let was_cancelled = cancel_flag.load(Ordering::SeqCst);
    if was_cancelled {
        exit_code = None;
        run_error = None;
    }
    emitter.flush();
    on_event(AdbRunEvent::Finished {
        exit_code,
        cancelled: was_cancelled,
        duration_ms: started.elapsed().as_millis() as u64,
        error: run_error,
    });
}

fn register_shutdown_clone(stream: &TcpStream, slot: &Arc<Mutex<Option<TcpStream>>>) {
    if let Ok(clone) = stream.try_clone()
        && let Ok(mut guard) = slot.lock()
    {
        *guard = Some(clone);
    }
}

fn copy_binary_pipe_socket(
    stream: &mut TcpStream,
    out_path: &std::path::Path,
    cancel: &AtomicBool,
) -> io::Result<u64> {
    // Wrap stream to retry on read_timeout (WouldBlock/TimedOut) while checking `cancel`
    struct CancelAwareReader<'a> {
        inner: &'a mut TcpStream,
        cancel: &'a AtomicBool,
    }
    impl Read for CancelAwareReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            loop {
                if self.cancel.load(Ordering::SeqCst) {
                    return Ok(0);
                }
                match self.inner.read(buf) {
                    Ok(n) => return Ok(n),
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }
    let mut reader = CancelAwareReader {
        inner: stream,
        cancel,
    };
    copy_binary_pipe(&mut reader, out_path, cancel)
}

fn stream_raw_lines<F>(
    stream: &mut TcpStream,
    cancel: &AtomicBool,
    emitter: &mut LineBatchEmitter<F>,
) -> io::Result<()>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let mut splitter = IncrementalLineSplitter::new(OutputStreamKind::Stdout);
    let mut buf = [0u8; 8192];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => splitter.push_bytes(&buf[..n], emitter),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                emitter.maybe_flush_interval();
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    if !cancel.load(Ordering::SeqCst) {
        splitter.finish(emitter);
    }
    Ok(())
}

fn read_exact_cancelable<F>(
    stream: &mut TcpStream,
    mut buf: &mut [u8],
    cancel: &AtomicBool,
    emitter: &mut LineBatchEmitter<F>,
) -> io::Result<bool>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let mut read_any = false;
    while !buf.is_empty() {
        if cancel.load(Ordering::SeqCst) {
            return Ok(false);
        }
        match stream.read(buf) {
            Ok(0) => {
                if !read_any {
                    return Ok(false);
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated ADB shell,v2 frame",
                ));
            }
            Ok(n) => {
                read_any = true;
                buf = &mut buf[n..];
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                emitter.maybe_flush_interval();
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn stream_shell_v2<F>(
    stream: &mut TcpStream,
    cancel: &AtomicBool,
    emitter: &mut LineBatchEmitter<F>,
) -> io::Result<Option<i32>>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let mut stdout_split = IncrementalLineSplitter::new(OutputStreamKind::Stdout);
    let mut stderr_split = IncrementalLineSplitter::new(OutputStreamKind::Stderr);
    let mut exit_code: Option<i32> = None;
    let mut hdr = [0u8; 5];
    let mut payload = Vec::new();

    while read_exact_cancelable(stream, &mut hdr, cancel, emitter)? {
        let pkt_id = hdr[0];
        let pkt_len = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if pkt_len > MAX_SHELL_V2_PACKET_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("ADB shell,v2 packet too large: {pkt_len}"),
            ));
        }
        payload.resize(pkt_len, 0);
        if pkt_len > 0 && !read_exact_cancelable(stream, &mut payload, cancel, emitter)? {
            break;
        }
        match pkt_id {
            SHELL_V2_ID_STDOUT => stdout_split.push_bytes(&payload, emitter),
            SHELL_V2_ID_STDERR => stderr_split.push_bytes(&payload, emitter),
            SHELL_V2_ID_EXIT => {
                if let Some(&code) = payload.first() {
                    exit_code = Some(code as i32);
                }
            }
            _ => {}
        }
    }

    if !cancel.load(Ordering::SeqCst) {
        stdout_split.finish(emitter);
        stderr_split.finish(emitter);
    }
    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn read_adb_cmd(sock: &mut TcpStream) -> String {
        let mut len_buf = [0u8; 4];
        sock.read_exact(&mut len_buf).unwrap();
        let len = usize::from_str_radix(std::str::from_utf8(&len_buf).unwrap(), 16).unwrap();
        let mut buf = vec![0u8; len];
        sock.read_exact(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    fn write_shell_v2_pkt(sock: &mut TcpStream, id: u8, body: &[u8]) -> io::Result<()> {
        let mut hdr = [0u8; 5];
        hdr[0] = id;
        hdr[1..5].copy_from_slice(&(body.len() as u32).to_le_bytes());
        sock.write_all(&hdr)?;
        sock.write_all(body)?;
        sock.flush()
    }

    fn svec(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn classifies_smart_socket_routes_keeps_cli_commands_on_cli_and_blocks_injected_serials() {
        assert_eq!(
            classify_smart_socket_route(&svec(&["devices"])).unwrap(),
            Some(SmartSocketRoute::HostDevices { long_format: false })
        );
        assert_eq!(
            classify_smart_socket_route(&svec(&["devices", "-l"])).unwrap(),
            Some(SmartSocketRoute::HostDevices { long_format: true })
        );
        assert_eq!(
            classify_smart_socket_route(&svec(&["-s", "emu-1", "shell", "dumpsys", "window"]))
                .unwrap(),
            Some(SmartSocketRoute::DeviceShell {
                serial: "emu-1".into(),
                command: "dumpsys window".into(),
            })
        );
        assert_eq!(
            classify_smart_socket_route(&svec(&["-s", "emu-1", "exec-out", "screencap", "-p"]))
                .unwrap(),
            Some(SmartSocketRoute::DeviceExecOut {
                serial: "emu-1".into(),
                command: "screencap -p".into(),
            })
        );
        assert_eq!(
            classify_smart_socket_route(&svec(&["-s", "emu-1", "logcat", "-d", "*:E"])).unwrap(),
            Some(SmartSocketRoute::DeviceLogcat {
                serial: "emu-1".into(),
                command: "logcat '-d' '*:E'".into(),
            })
        );

        // CLI-only commands stay on CLI (`Ok(None)`)
        for cli_cmd in [
            svec(&["-s", "emu-1", "install", "/tmp/a.apk"]),
            svec(&["-s", "emu-1", "push", "a", "/sdcard/a"]),
            svec(&["-s", "emu-1", "pull", "/sdcard/a", "."]),
            svec(&["start-server"]),
            svec(&["kill-server"]),
            svec(&["connect", "192.168.1.10:5555"]),
            svec(&["-s", "emu-1", "shell"]),
            svec(&["-s", "emu-1", "shell", "-x", "id"]),
            svec(&["--one-device", "emu-1", "start-server"]),
        ] {
            assert_eq!(
                classify_smart_socket_route(&cli_cmd).unwrap(),
                None,
                "expected CLI route for {cli_cmd:?}"
            );
        }

        // Serial injection is rejected unconditionally
        for bad in ["emu\nid", "emu;rm", "emu&calc", "emu\0x"] {
            assert!(
                classify_smart_socket_route(&svec(&["-s", bad, "shell", "id"])).is_err(),
                "expected injection rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn smart_socket_streams_devices_shell_v2_and_cancels_streaming_logcat_promptly() {
        // 1. `devices -l` over Smart Socket
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "host:devices-l");
            let body = "dev-99 device model:PFGM00\n";
            sock.write_all(b"OKAY").unwrap();
            sock.write_all(format!("{:04x}{body}", body.len()).as_bytes())
                .unwrap();
        });
        let (tx, rx) = mpsc::channel();
        let _h = spawn_smart_socket_command_at(
            addr,
            SmartSocketRoute::HostDevices { long_format: true },
            None,
            false,
            move |ev| {
                let _ = tx.send(ev);
            },
        )
        .unwrap();
        let mut lines = Vec::new();
        let mut code = None;
        for ev in rx {
            match ev {
                AdbRunEvent::Lines(b) => lines.extend(b),
                AdbRunEvent::Finished {
                    exit_code, error, ..
                } => {
                    assert!(error.is_none());
                    code = exit_code;
                    break;
                }
            }
        }
        srv.join().unwrap();
        assert_eq!(code, Some(0));
        assert_eq!(lines[0].text, "List of devices attached");
        assert!(lines.iter().any(|l| l.text.contains("dev-99")));

        // 2. `shell,v2,raw:` separates stdout, stderr, and non-zero exit code
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let srv2 = thread::spawn(move || {
            let (mut sock, _) = listener2.accept().unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "host:transport:emu-1");
            sock.write_all(b"OKAY").unwrap();
            assert_eq!(
                read_adb_cmd(&mut sock),
                "shell,v2,raw:echo out; echo err >&2"
            );
            sock.write_all(b"OKAY").unwrap();
            write_shell_v2_pkt(&mut sock, SHELL_V2_ID_STDOUT, b"hello_out\n").unwrap();
            write_shell_v2_pkt(&mut sock, SHELL_V2_ID_STDERR, b"hello_err\n").unwrap();
            write_shell_v2_pkt(&mut sock, SHELL_V2_ID_EXIT, &[7]).unwrap();
        });
        let (tx2, rx2) = mpsc::channel();
        let _h2 = spawn_smart_socket_command_at(
            addr2,
            SmartSocketRoute::DeviceShell {
                serial: "emu-1".into(),
                command: "echo out; echo err >&2".into(),
            },
            None,
            false,
            move |ev| {
                let _ = tx2.send(ev);
            },
        )
        .unwrap();
        let mut out_lines = Vec::new();
        let mut exit2 = None;
        for ev in rx2 {
            match ev {
                AdbRunEvent::Lines(b) => out_lines.extend(b),
                AdbRunEvent::Finished {
                    exit_code,
                    cancelled,
                    ..
                } => {
                    assert!(!cancelled);
                    exit2 = exit_code;
                    break;
                }
            }
        }
        srv2.join().unwrap();
        assert_eq!(exit2, Some(7));
        assert!(
            out_lines
                .iter()
                .any(|l| l.stream == OutputStreamKind::Stdout && l.text == "hello_out")
        );
        assert!(
            out_lines
                .iter()
                .any(|l| l.stream == OutputStreamKind::Stderr && l.text == "hello_err")
        );

        // 3. Long-running streaming `logcat` cancels promptly via `handle.cancel()`
        let listener3 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr3 = listener3.local_addr().unwrap();
        let srv3 = thread::spawn(move || {
            let (mut sock, _) = listener3.accept().unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "host:transport:emu-1");
            sock.write_all(b"OKAY").unwrap();
            let svc = read_adb_cmd(&mut sock);
            assert!(svc.starts_with("shell,v2,raw:logcat"));
            sock.write_all(b"OKAY").unwrap();
            let _ = write_shell_v2_pkt(&mut sock, SHELL_V2_ID_STDOUT, b"log line 1\n");
            // Wait until client closes socket via cancel()
            let mut drain = [0u8; 16];
            let _ = sock.read(&mut drain);
        });
        let (tx3, rx3) = mpsc::channel();
        let handle3 = spawn_smart_socket_command_at(
            addr3,
            SmartSocketRoute::DeviceLogcat {
                serial: "emu-1".into(),
                command: "logcat '-v' 'time'".into(),
            },
            None,
            false,
            move |ev| {
                let _ = tx3.send(ev);
            },
        )
        .unwrap();
        let _ = rx3.recv_timeout(Duration::from_secs(2)).unwrap();
        let t_cancel = Instant::now();
        handle3.cancel();
        let mut saw_cancelled = false;
        while let Ok(ev) = rx3.recv_timeout(Duration::from_secs(2)) {
            if let AdbRunEvent::Finished { cancelled, .. } = ev {
                saw_cancelled = cancelled;
                break;
            }
        }
        assert!(saw_cancelled);
        assert!(t_cancel.elapsed() < Duration::from_secs(1));
        srv3.join().unwrap();

        // 4. `exec-out` binary file capture over Smart Socket
        let dir = std::env::temp_dir().join(format!(
            "aui_sock_bin_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("shot.png");
        let listener4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr4 = listener4.local_addr().unwrap();
        let srv4 = thread::spawn(move || {
            let (mut sock, _) = listener4.accept().unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "host:transport:emu-1");
            sock.write_all(b"OKAY").unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "exec-out:screencap -p");
            sock.write_all(b"OKAY\x89PNG\r\n\x1a\nPAYLOAD").unwrap();
        });
        let (tx4, rx4) = mpsc::channel();
        let _h4 = spawn_smart_socket_command_at(
            addr4,
            SmartSocketRoute::DeviceExecOut {
                serial: "emu-1".into(),
                command: "screencap -p".into(),
            },
            Some(out_file.clone()),
            false,
            move |ev| {
                let _ = tx4.send(ev);
            },
        )
        .unwrap();
        let mut ok4 = false;
        for ev in rx4 {
            if let AdbRunEvent::Finished {
                exit_code,
                cancelled,
                error,
                ..
            } = ev
            {
                assert_eq!(exit_code, Some(0));
                assert!(!cancelled);
                assert!(error.is_none());
                ok4 = true;
                break;
            }
        }
        srv4.join().unwrap();
        assert!(ok4);
        assert_eq!(fs::read(&out_file).unwrap(), b"\x89PNG\r\n\x1a\nPAYLOAD");
        let _ = fs::remove_dir_all(&dir);
    }
}
