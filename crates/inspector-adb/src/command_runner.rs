//! Asynchronous streaming `adb` command runner with cancellation (zero zombie processes),
//! binary file capture (`exec-out screencap -p`), and native terminal shell launcher.

use crate::command_runner_socket::{classify_smart_socket_route, spawn_smart_socket_command};
use crate::discovery::{adb_binary, configure_no_window};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const BATCH_FLUSH_INTERVAL: Duration = Duration::from_millis(32);
pub(crate) const BATCH_FLUSH_MAX_LINES: usize = 64;
pub(crate) const MAX_LINE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStreamKind {
    Stdout,
    Stderr,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    pub stream: OutputStreamKind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub enum AdbRunEvent {
    Lines(Vec<OutputLine>),
    Finished {
        exit_code: Option<i32>,
        cancelled: bool,
        duration_ms: u64,
        error: Option<String>,
    },
}

/// Controls an active background ADB command (Smart Socket stream or CLI child process).
/// Cancelling or dropping terminates the stream/child cleanly without leaking zombies or blocking UI.
pub struct AdbCommandHandle {
    cancel_flag: Arc<AtomicBool>,
    wake: Arc<(Mutex<bool>, Condvar)>,
    shutdown_stream: Arc<Mutex<Option<TcpStream>>>,
}

impl AdbCommandHandle {
    pub(crate) fn new_with_shutdown(
        cancel_flag: Arc<AtomicBool>,
        wake: Arc<(Mutex<bool>, Condvar)>,
        shutdown_stream: Arc<Mutex<Option<TcpStream>>>,
    ) -> Self {
        Self {
            cancel_flag,
            wake,
            shutdown_stream,
        }
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Ok(mut woken) = self.wake.0.lock() {
            *woken = true;
            self.wake.1.notify_all();
        }
        if let Ok(guard) = self.shutdown_stream.lock()
            && let Some(stream) = guard.as_ref()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel_flag.load(Ordering::SeqCst)
    }
}

impl Drop for AdbCommandHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Spawns `adb <args...>` in a background thread with real-time line streaming and cancellation.
/// High-frequency host-file-free commands (`shell`, `exec-out`, `logcat`, `devices`) run directly
/// over ADB Smart Socket; all other commands (`install`, `push`, `pull`, `start-server`, etc.)
/// run via the `adb` CLI.
pub fn spawn_adb_command<F>(args: Vec<String>, on_event: F) -> io::Result<AdbCommandHandle>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    if let Some(route) = classify_smart_socket_route(&args)? {
        return spawn_smart_socket_command(route, None, on_event);
    }
    let bin = adb_binary();
    spawn_process_streaming(bin, args, None, on_event)
}

/// Spawns `adb <args...>` and writes raw binary stdout directly to a timestamped file inside
/// `save_dir` (e.g. `exec-out screencap -p`), streaming stderr/status lines to `on_event`.
pub fn spawn_adb_binary_capture<F>(
    args: Vec<String>,
    save_dir: PathBuf,
    file_prefix: &str,
    file_ext: &str,
    on_event: F,
) -> io::Result<AdbCommandHandle>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let route = classify_smart_socket_route(&args)?;
    fs::create_dir_all(&save_dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let out_path = save_dir.join(format!("{file_prefix}_{ts}.{file_ext}"));
    if let Some(route) = route {
        return spawn_smart_socket_command(route, Some(out_path), on_event);
    }
    let bin = adb_binary();
    spawn_process_streaming(bin, args, Some(out_path), on_event)
}

struct ChildCleanupGuard(Option<Child>);

impl Drop for ChildCleanupGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_process_streaming<F>(
    bin: PathBuf,
    args: Vec<String>,
    binary_out_path: Option<PathBuf>,
    on_event: F,
) -> io::Result<AdbCommandHandle>
where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let mut cmd = Command::new(&bin);
    configure_no_window(&mut cmd);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("无法启动 ADB 可执行文件（{}）：{e}", bin.display()),
        )
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    // Ensures `child` is killed & reaped if `thread::Builder::spawn` fails (zero zombie leak).
    let mut child_guard = ChildCleanupGuard(Some(child));

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let wake = Arc::new((Mutex::new(false), Condvar::new()));
    let handle = AdbCommandHandle {
        cancel_flag: cancel_flag.clone(),
        wake: wake.clone(),
        shutdown_stream: Arc::new(Mutex::new(None)),
    };

    let on_event = Arc::new(on_event);
    let started = Instant::now();

    thread::Builder::new()
        .name("adb-cmd-runner".into())
        .spawn(move || {
            let Some(child) = child_guard.0.take() else {
                return;
            };
            run_streaming_loop(
                child,
                stdout,
                stderr,
                binary_out_path,
                cancel_flag,
                wake,
                on_event,
                started,
            );
        })
        .map_err(|e| io::Error::other(format!("无法创建 ADB 命令执行线程：{e}")))?;

    Ok(handle)
}

#[allow(clippy::too_many_arguments)]
fn run_streaming_loop<F>(
    mut child: Child,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
    binary_out_path: Option<PathBuf>,
    cancel_flag: Arc<AtomicBool>,
    wake: Arc<(Mutex<bool>, Condvar)>,
    on_event: Arc<F>,
    started: Instant,
) where
    F: Fn(AdbRunEvent) + Send + Sync + 'static,
{
    let (line_tx, line_rx) = mpsc::sync_channel::<OutputLine>(512);
    let stdout_done = Arc::new(AtomicBool::new(stdout.is_none()));
    let stderr_done = Arc::new(AtomicBool::new(stderr.is_none()));
    let binary_result: Arc<Mutex<Option<io::Result<u64>>>> = Arc::new(Mutex::new(None));

    // Stdout reader (either text streaming or binary capture to file)
    let out_cancel = cancel_flag.clone();
    let out_wake = wake.clone();
    let out_tx = line_tx.clone();
    let out_path_clone = binary_out_path.clone();
    let out_done_flag = stdout_done.clone();
    let bin_res_slot = binary_result.clone();
    if let Some(mut pipe) = stdout {
        thread::spawn(move || {
            let res = if let Some(path) = out_path_clone {
                copy_binary_pipe(&mut pipe, &path, &out_cancel)
            } else {
                read_stream_lines(pipe, OutputStreamKind::Stdout, &out_tx, &out_cancel);
                Ok(0)
            };
            if let Ok(mut slot) = bin_res_slot.lock() {
                *slot = Some(res);
            }
            out_done_flag.store(true, Ordering::Release);
            notify_wake(&out_wake);
        });
    }

    // Stderr reader
    let err_cancel = cancel_flag.clone();
    let err_wake = wake.clone();
    let err_tx = line_tx.clone();
    let err_done_flag = stderr_done.clone();
    if let Some(pipe) = stderr {
        thread::spawn(move || {
            read_stream_lines(pipe, OutputStreamKind::Stderr, &err_tx, &err_cancel);
            err_done_flag.store(true, Ordering::Release);
            notify_wake(&err_wake);
        });
    }

    drop(line_tx);

    let mut batch: Vec<OutputLine> = Vec::new();
    let mut last_flush = Instant::now();
    let mut exit_code: Option<i32> = None;
    let mut run_error: Option<String> = None;
    let mut was_cancelled = false;

    loop {
        while let Ok(line) = line_rx.try_recv() {
            batch.push(line);
            if batch.len() >= BATCH_FLUSH_MAX_LINES {
                on_event(AdbRunEvent::Lines(std::mem::take(&mut batch)));
                last_flush = Instant::now();
            }
        }
        if !batch.is_empty() && last_flush.elapsed() >= BATCH_FLUSH_INTERVAL {
            on_event(AdbRunEvent::Lines(std::mem::take(&mut batch)));
            last_flush = Instant::now();
        }

        if cancel_flag.load(Ordering::SeqCst) {
            was_cancelled = true;
            let _ = child.kill();
            let _ = child.wait();
            break;
        }

        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status.code();
                break;
            }
            Ok(None) => {
                let mut guard = wake.0.lock().unwrap_or_else(|p| p.into_inner());
                if !*guard {
                    let (g, _) = wake
                        .1
                        .wait_timeout(guard, Duration::from_millis(25))
                        .unwrap_or_else(|p| p.into_inner());
                    guard = g;
                }
                *guard = false;
            }
            Err(e) => {
                run_error = Some(format!("等待 ADB 进程失败：{e}"));
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }

    // Gracefully drain pipes briefly after normal exit so daemonized grandchildren (e.g.
    // `adb start-server`) holding inherited stdout/stderr never deadlock completion.
    if !was_cancelled {
        let drain_budget = if binary_out_path.is_some() {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(250)
        };
        let drain_deadline = Instant::now() + drain_budget;
        while !(stdout_done.load(Ordering::Acquire) && stderr_done.load(Ordering::Acquire)) {
            while let Ok(line) = line_rx.try_recv() {
                batch.push(line);
            }
            let Some(remaining) = drain_deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let mut guard = wake.0.lock().unwrap_or_else(|p| p.into_inner());
            if !*guard {
                let (g, _) = wake
                    .1
                    .wait_timeout(guard, remaining.min(Duration::from_millis(25)))
                    .unwrap_or_else(|p| p.into_inner());
                guard = g;
            }
            *guard = false;
        }
    }

    let binary_res: io::Result<Option<u64>> = if was_cancelled {
        Ok(None)
    } else {
        binary_result
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .transpose()
    };

    // Drain any remaining lines produced right before process exit
    while let Ok(line) = line_rx.try_recv() {
        batch.push(line);
    }

    if let Some(path) = binary_out_path {
        if was_cancelled || exit_code.is_some_and(|c| c != 0) || run_error.is_some() {
            let _ = fs::remove_file(&path);
        } else {
            match binary_res {
                Ok(Some(bytes)) if bytes > 0 => {
                    batch.push(OutputLine {
                        stream: OutputStreamKind::System,
                        text: format!("✓ 已保存二进制输出（{bytes} 字节）：{}", path.display()),
                    });
                }
                Ok(_) => {
                    let _ = fs::remove_file(&path);
                    run_error = Some("未获取到截屏图像数据，请确认设备处于在线解锁状态".into());
                }
                Err(e) => {
                    let _ = fs::remove_file(&path);
                    run_error = Some(format!("写入文件失败：{e}"));
                }
            }
        }
    }

    if !batch.is_empty() {
        on_event(AdbRunEvent::Lines(batch));
    }

    on_event(AdbRunEvent::Finished {
        exit_code,
        cancelled: was_cancelled,
        duration_ms: started.elapsed().as_millis() as u64,
        error: run_error,
    });
}

fn notify_wake(wake: &Arc<(Mutex<bool>, Condvar)>) {
    if let Ok(mut guard) = wake.0.lock() {
        *guard = true;
        wake.1.notify_all();
    }
}

pub(crate) fn copy_binary_pipe(
    pipe: &mut impl Read,
    out_path: &Path,
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let mut file = File::create(out_path)?;
    let mut buf = [0u8; 32 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(total);
        }
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        total += n as u64;
    }
    file.flush()?;
    Ok(total)
}

/// Reads lines delimited by either `\n` or `\r` so streaming progress outputs (`push`, `pull`,
/// `install`, `bugreport`) emit bounded lines incrementally without unbounded line growth.
fn read_stream_lines(
    pipe: impl Read,
    stream: OutputStreamKind,
    tx: &mpsc::SyncSender<OutputLine>,
    cancel: &AtomicBool,
) {
    let mut reader = BufReader::with_capacity(8192, pipe);
    let mut line_buf: Vec<u8> = Vec::with_capacity(256);

    loop {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let available = match reader.fill_buf() {
            Ok([]) => break,
            Ok(buf) => buf,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };

        let mut consumed = 0usize;
        for (idx, &b) in available.iter().enumerate() {
            if b == b'\n' || b == b'\r' {
                consumed = idx + 1;
                if !line_buf.is_empty() {
                    emit_line(&mut line_buf, stream, tx);
                }
                break;
            }
            if line_buf.len() < MAX_LINE_BYTES {
                line_buf.push(b);
            }
        }
        if consumed == 0 {
            consumed = available.len();
            if line_buf.len() >= MAX_LINE_BYTES {
                emit_line(&mut line_buf, stream, tx);
            }
        }
        reader.consume(consumed);
    }

    if !line_buf.is_empty() && !cancel.load(Ordering::SeqCst) {
        emit_line(&mut line_buf, stream, tx);
    }
}

fn emit_line(buf: &mut Vec<u8>, stream: OutputStreamKind, tx: &mpsc::SyncSender<OutputLine>) {
    let text = String::from_utf8_lossy(buf).into_owned();
    buf.clear();
    let _ = tx.send(OutputLine { stream, text });
}

pub(crate) fn shell_single_quote(s: &str) -> String {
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

pub(crate) fn validate_adb_serial(serial: &str) -> io::Result<&str> {
    let trimmed = serial.trim();
    if trimmed.is_empty() {
        return Ok("");
    }
    if trimmed.bytes().any(|b| {
        b <= 0x20
            || b == 0x7f
            || matches!(
                b,
                b'"' | b'\'' | b'`' | b'$' | b'&' | b'|' | b';' | b'<' | b'>' | b'^' | b'%' | b'\\'
            )
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("设备序列号包含非法控制或元字符，已拒绝执行: {trimmed:?}"),
        ));
    }
    Ok(trimmed)
}

pub(crate) fn validate_no_control_chars(label: &str, value: &str) -> io::Result<()> {
    if value.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label}包含非法控制字符"),
        ));
    }
    Ok(())
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn build_posix_interactive_shell_cmd(bin: &str, serial: Option<&str>) -> io::Result<String> {
    validate_no_control_chars("ADB 路径", bin)?;
    let validated = match serial {
        Some(raw) => {
            let s = validate_adb_serial(raw)?;
            (!s.is_empty()).then_some(s)
        }
        None => None,
    };
    Ok(match validated {
        Some(s) => format!(
            "{} -s {} shell",
            shell_single_quote(bin),
            shell_single_quote(s)
        ),
        None => format!("{} shell", shell_single_quote(bin)),
    })
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn build_windows_interactive_shell_cmd(bin: &str, serial: Option<&str>) -> io::Result<String> {
    validate_no_control_chars("ADB 路径", bin)?;
    if bin.contains('"') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ADB 路径包含非法引号字符",
        ));
    }
    let validated = match serial {
        Some(raw) => {
            let s = validate_adb_serial(raw)?;
            (!s.is_empty()).then_some(s)
        }
        None => None,
    };
    Ok(match validated {
        Some(s) => format!("\"{bin}\" -s {s} shell"),
        None => format!("\"{bin}\" shell"),
    })
}

/// Launches the user's native OS terminal running an interactive `adb [-s <serial>] shell`.
pub fn open_interactive_shell_in_terminal(serial: Option<&str>) -> io::Result<()> {
    let bin = adb_binary();
    let bin_str = bin.to_string_lossy();

    #[cfg(target_os = "macos")]
    {
        let shell_cmd = build_posix_interactive_shell_cmd(&bin_str, serial)?;
        let escaped = shell_cmd.replace('\\', "\\\\").replace('"', "\\\"");
        let script =
            format!("tell application \"Terminal\"\nactivate\ndo script \"{escaped}\"\nend tell");
        let status = Command::new("osascript").args(["-e", &script]).status()?;
        if !status.success() {
            return Err(io::Error::other(
                "无法拉起 macOS Terminal.app，请检查系统自动化权限",
            ));
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let shell_cmd = build_windows_interactive_shell_cmd(&bin_str, serial)?;
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", "cmd", "/K", &shell_cmd]);
        cmd.spawn()?;
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let shell_cmd = build_posix_interactive_shell_cmd(&bin_str, serial)?;
        for (term, flag) in [
            ("x-terminal-emulator", "-e"),
            ("gnome-terminal", "--"),
            ("konsole", "-e"),
            ("xterm", "-e"),
        ] {
            let mut cmd = Command::new(term);
            cmd.args([flag, "sh", "-c", &shell_cmd]);
            if cmd.spawn().is_ok() {
                return Ok(());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "未找到可用的系统终端模拟器",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_stdout_and_stderr_lines_and_reports_exit_code() {
        let (tx, rx) = mpsc::channel();
        let _handle = spawn_process_streaming(
            PathBuf::from("/bin/sh"),
            vec![
                "-c".into(),
                "echo line1; echo err1 >&2; printf 'part1\\rpart2\\n'".into(),
            ],
            None,
            move |ev| {
                let _ = tx.send(ev);
            },
        )
        .unwrap();

        let mut lines = Vec::new();
        let mut exit_code = None;
        let mut cancelled = true;
        for ev in rx {
            match ev {
                AdbRunEvent::Lines(batch) => lines.extend(batch),
                AdbRunEvent::Finished {
                    exit_code: ec,
                    cancelled: c,
                    error,
                    ..
                } => {
                    assert!(error.is_none());
                    exit_code = ec;
                    cancelled = c;
                    break;
                }
            }
        }
        assert_eq!(exit_code, Some(0));
        assert!(!cancelled);
        assert!(
            lines
                .iter()
                .any(|l| l.stream == OutputStreamKind::Stdout && l.text == "line1")
        );
        assert!(
            lines
                .iter()
                .any(|l| l.stream == OutputStreamKind::Stderr && l.text == "err1")
        );
        assert!(
            lines
                .iter()
                .any(|l| l.stream == OutputStreamKind::Stdout && l.text == "part2")
        );
    }

    #[test]
    fn cancels_long_running_process_promptly() {
        let (tx, rx) = mpsc::channel();
        let handle = spawn_process_streaming(
            PathBuf::from("/bin/sh"),
            vec!["-c".into(), "echo started; sleep 30".into()],
            None,
            move |ev| {
                let _ = tx.send(ev);
            },
        )
        .unwrap();

        let started = Instant::now();
        // Wait for first line or short delay, then cancel
        let _ = rx.recv_timeout(Duration::from_millis(500));
        handle.cancel();

        let mut saw_cancelled = false;
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(3)) {
            if let AdbRunEvent::Finished { cancelled, .. } = ev {
                saw_cancelled = cancelled;
                break;
            }
        }
        assert!(saw_cancelled, "expected Finished with cancelled=true");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "cancellation took too long"
        );
    }

    #[test]
    fn captures_binary_output_directly_to_file() {
        let dir = std::env::temp_dir().join(format!(
            "aui_adb_bin_cap_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("cap.bin");

        let (tx, rx) = mpsc::channel();
        let _handle = spawn_process_streaming(
            PathBuf::from("/bin/sh"),
            vec!["-c".into(), "printf 'PNGDATA123'".into()],
            Some(out_file.clone()),
            move |ev| {
                let _ = tx.send(ev);
            },
        )
        .unwrap();

        let mut finished_ok = false;
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(3)) {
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
                finished_ok = true;
                break;
            }
        }
        assert!(finished_ok);
        assert_eq!(fs::read(&out_file).unwrap(), b"PNGDATA123");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn terminal_shell_cmd_rejects_newline_and_control_serials_and_omits_posix_quotes_on_windows() {
        assert_eq!(
            build_posix_interactive_shell_cmd("/opt/homebrew/bin/adb", Some("emulator-5554"))
                .unwrap(),
            "'/opt/homebrew/bin/adb' -s 'emulator-5554' shell"
        );
        assert_eq!(
            build_posix_interactive_shell_cmd("/usr/bin/adb", Some("192.168.1.88:5555")).unwrap(),
            "'/usr/bin/adb' -s '192.168.1.88:5555' shell"
        );

        let win = build_windows_interactive_shell_cmd(
            r"C:\Android\platform-tools\adb.exe",
            Some("emulator-5554"),
        )
        .unwrap();
        assert_eq!(
            win,
            r#""C:\Android\platform-tools\adb.exe" -s emulator-5554 shell"#
        );
        assert!(
            !win.contains('\''),
            "Windows cmd must not use POSIX single quotes: {win}"
        );

        for bad_serial in [
            "emu\n\" & do shell script \"id\"",
            "emu\r\nwhoami",
            "emu\0null",
            "emu; rm -rf /",
            "emu&calc.exe",
        ] {
            assert!(
                build_posix_interactive_shell_cmd("/usr/bin/adb", Some(bad_serial)).is_err(),
                "expected POSIX rejection for serial: {bad_serial:?}"
            );
            assert!(
                build_windows_interactive_shell_cmd(r"C:\adb.exe", Some(bad_serial)).is_err(),
                "expected Windows rejection for serial: {bad_serial:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn child_cleanup_guard_kills_and_reaps_child_on_drop() {
        let child = Command::new("/bin/sh")
            .args(["-c", "sleep 30"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        {
            let _guard = ChildCleanupGuard(Some(child));
        }
        // Reaped process must no longer be alive (kill -0 returns non-zero)
        let alive = Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(
            !alive,
            "expected ChildCleanupGuard to kill & reap pid {pid}"
        );
    }
}
