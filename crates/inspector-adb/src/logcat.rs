use crate::WakeCallback;
use crate::adb_client;
use crate::discovery::{adb_binary, configure_no_window};
use std::io::{BufRead, BufReader};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

const LOGCAT_CHANNEL_CAP: usize = 512;
const LOGCAT_SHELL_CMD: &str = "logcat -v time -T 1 AndroidRuntime:E DEBUG:F libc:F AuiAgent:V AuiAgentNet:V AuiAgentLoader:V ActivityManager:W *:S";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct AdbLogEntry {
    pub level: LogLevel,
    pub source: String,
    pub pid: Option<u32>,
    pub message: String,
    pub stack_fqcn: Option<String>,
}

/// Streams real-time Android crash/error logcat lines (`AndroidRuntime`, `DEBUG`, `libc`, `AuiAgent`)
/// over direct ADB TCP in the background so target app crashes and agent errors surface immediately.
pub struct LogcatWatcher {
    stop: Arc<AtomicBool>,
    stream_shutdown: Option<TcpStream>,
    child: Option<Child>,
}

impl LogcatWatcher {
    fn spawn_reader<R: std::io::Read + Send + 'static>(
        reader_io: R,
        stop_flag: Arc<AtomicBool>,
        tx: mpsc::SyncSender<AdbLogEntry>,
        wake: Option<WakeCallback>,
    ) {
        thread::spawn(move || {
            let reader = BufReader::with_capacity(16 * 1024, reader_io);
            for line in reader.lines() {
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(text) = line else { break };
                let trimmed = text.trim();
                if trimmed.is_empty() || trimmed.starts_with("--------- beginning of") {
                    continue;
                }
                let level = classify_log_line(trimmed);
                let pid = extract_logcat_pid(trimmed);
                let stack_fqcn = extract_stack_fqcn(trimmed);
                match tx.try_send(AdbLogEntry {
                    level,
                    source: "logcat".into(),
                    pid,
                    message: trimmed.to_string(),
                    stack_fqcn,
                }) {
                    Ok(()) => {
                        if let Some(cb) = &wake {
                            cb();
                        }
                    }
                    Err(mpsc::TrySendError::Full(_)) => {
                        // Drop overflow bursts rather than growing memory unboundedly
                    }
                    Err(mpsc::TrySendError::Disconnected(_)) => break,
                }
            }
        });
    }

    pub fn start(serial: &str) -> (Self, mpsc::Receiver<AdbLogEntry>) {
        Self::start_with_wake(serial, None)
    }

    /// Starts streaming logcat entries and invokes `wake` directly on the reader thread after each
    /// enqueued entry, eliminating a redundant forwarding OS thread on the caller side.
    pub fn start_with_wake(
        serial: &str,
        wake: Option<WakeCallback>,
    ) -> (Self, mpsc::Receiver<AdbLogEntry>) {
        let (tx, rx) = mpsc::sync_channel(LOGCAT_CHANNEL_CAP);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();

        if let Ok(stream) = adb_client::device_stream(
            serial,
            &format!("shell:{LOGCAT_SHELL_CMD}"),
            Duration::from_secs(5),
        ) {
            let _ = stream.set_read_timeout(None);
            let shutdown_handle = stream.try_clone().ok();
            Self::spawn_reader(stream, stop_flag, tx, wake);
            return (
                Self {
                    stop,
                    stream_shutdown: shutdown_handle,
                    child: None,
                },
                rx,
            );
        }

        let mut cmd = Command::new(adb_binary());
        cmd.args([
            "-s",
            serial,
            "logcat",
            "-v",
            "time",
            "-T",
            "1",
            "AndroidRuntime:E",
            "DEBUG:F",
            "libc:F",
            "AuiAgent:V",
            "AuiAgentNet:V",
            "AuiAgentLoader:V",
            "ActivityManager:W",
            "*:S",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        configure_no_window(&mut cmd);
        let child = cmd.spawn();

        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                if tx
                    .try_send(AdbLogEntry {
                        level: LogLevel::Error,
                        source: "ADB Logcat".into(),
                        pid: None,
                        message: format!("无法启动 logcat 监听: {e}"),
                        stack_fqcn: None,
                    })
                    .is_ok()
                    && let Some(cb) = &wake
                {
                    cb();
                }
                return (
                    Self {
                        stop,
                        stream_shutdown: None,
                        child: None,
                    },
                    rx,
                );
            }
        };

        if let Some(stdout) = child.stdout.take() {
            Self::spawn_reader(stdout, stop_flag, tx, wake);
        }

        (
            Self {
                stop,
                stream_shutdown: None,
                child: Some(child),
            },
            rx,
        )
    }
}

impl Drop for LogcatWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.stream_shutdown.take() {
            let _ = s.shutdown(Shutdown::Both);
        }
        if let Some(mut c) = self.child.take() {
            // Reap off-thread so dropping LogcatWatcher on the GPUI main thread never blocks
            thread::spawn(move || {
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}

pub fn extract_stack_fqcn(line: &str) -> Option<String> {
    let after_at = line.split("at ").nth(1)?;
    let call = after_at.split('(').next()?.trim();
    let (cls, _method) = call.rsplit_once('.')?;
    if cls.contains('.') && !cls.starts_with("android.") && !cls.starts_with("java.") {
        Some(cls.to_string())
    } else {
        None
    }
}

/// Parses PID from `logcat -v threadtime` (`MM-DD HH:MM:SS.mmm PID TID L TAG: msg`)
/// or `logcat -v time` (`MM-DD HH:MM:SS.mmm L/TAG( PID): msg`).
pub fn extract_logcat_pid(line: &str) -> Option<u32> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() >= 5 && tokens[2].chars().all(|c| c.is_ascii_digit()) {
        return tokens[2].parse::<u32>().ok();
    }
    if let Some(open) = line.find('(')
        && let Some(close) = line[open + 1..].find(')')
    {
        let inner = line[open + 1..open + 1 + close].trim();
        if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
            return inner.parse::<u32>().ok();
        }
    }
    None
}

pub fn classify_log_line(line: &str) -> LogLevel {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    // Standard `logcat -v threadtime` header: tokens[4] is single-char priority (F/E/W/I/D/V)
    if tokens.len() >= 5 && tokens[2].chars().all(|c| c.is_ascii_digit()) {
        return match tokens[4] {
            "F" | "E" | "A" => LogLevel::Error,
            "W" => LogLevel::Warn,
            _ => LogLevel::Info,
        };
    }
    // `logcat -v time` header: tokens[2] starts with "F/", "E/", "W/", etc.
    if let Some(tok) = tokens.get(2) {
        if tok.starts_with("F/") || tok.starts_with("E/") {
            return LogLevel::Error;
        }
        if tok.starts_with("W/") {
            return LogLevel::Warn;
        }
        if tok.starts_with("I/") || tok.starts_with("D/") || tok.starts_with("V/") {
            return LogLevel::Info;
        }
    }
    if line.contains("FATAL EXCEPTION")
        || line.contains("Fatal signal")
        || line.contains("SIGSEGV")
        || line.contains("SIGABRT")
    {
        LogLevel::Error
    } else {
        LogLevel::Info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_crash_and_agent_lines() {
        assert_eq!(
            classify_log_line(
                "12-22 11:04:27.559  6060  6060 F libc    : Fatal signal 11 (SIGSEGV)"
            ),
            LogLevel::Error
        );
        assert_eq!(
            extract_logcat_pid(
                "12-22 11:04:27.559  6060  6060 F libc    : Fatal signal 11 (SIGSEGV)"
            ),
            Some(6060)
        );
        assert_eq!(
            classify_log_line(
                "12-22 11:04:27.559  6060  6060 E AndroidRuntime: FATAL EXCEPTION: main"
            ),
            LogLevel::Error
        );
        assert_eq!(
            classify_log_line(
                "12-22 11:04:27.559  6060  6060 I AuiAgent: Listening on localabstract:aui_6060 E W"
            ),
            LogLevel::Info
        );
        assert_eq!(
            extract_logcat_pid("12-22 11:04:27.559 E/AndroidRuntime(1234): boom"),
            Some(1234)
        );
    }

    #[test]
    fn logcat_filter_includes_aui_agent_net_and_classifies_v_time_lines() {
        assert!(
            LOGCAT_SHELL_CMD.contains("AuiAgentNet:V"),
            "LOGCAT_SHELL_CMD must include AuiAgentNet:V"
        );
        assert_eq!(
            classify_log_line(
                "12-30 12:00:01.123 I/AuiAgentNet( 4321): Network hooks installed: urlConnection=true"
            ),
            LogLevel::Info
        );
        assert_eq!(
            classify_log_line(
                "12-30 12:00:01.456 W/AuiAgentNet( 4321): Failed to patch OkHttpClient"
            ),
            LogLevel::Warn
        );
        assert_eq!(
            extract_logcat_pid("12-30 12:00:01.123 I/AuiAgentNet( 4321): Network hooks installed"),
            Some(4321)
        );
    }

    #[test]
    fn classifies_all_v_time_log_levels_crash_keywords_and_pid_edges() {
        let cases = [
            (
                "12-30 10:00:00.001 V/AuiAgent(  101): verbose trace",
                LogLevel::Info,
                Some(101),
            ),
            (
                "12-30 10:00:00.002 D/AuiAgent(  102): debug detail",
                LogLevel::Info,
                Some(102),
            ),
            (
                "12-30 10:00:00.003 I/AuiAgent( 1003): info message",
                LogLevel::Info,
                Some(1003),
            ),
            (
                "12-30 10:00:00.004 W/ActivityManager(1004): slow bind",
                LogLevel::Warn,
                Some(1004),
            ),
            (
                "12-30 10:00:00.005 E/AndroidRuntime(1005): crash",
                LogLevel::Error,
                Some(1005),
            ),
            (
                "12-30 10:00:00.006 F/DEBUG(1006): abort",
                LogLevel::Error,
                Some(1006),
            ),
        ];
        for (line, expected_level, expected_pid) in cases {
            assert_eq!(classify_log_line(line), expected_level, "line: {line}");
            assert_eq!(extract_logcat_pid(line), expected_pid, "pid line: {line}");
        }

        // Crash keyword fallback without standard header
        assert_eq!(classify_log_line("FATAL EXCEPTION: main"), LogLevel::Error);
        assert_eq!(
            classify_log_line("Fatal signal 6 (SIGABRT)"),
            LogLevel::Error
        );
        assert_eq!(classify_log_line("caught SIGSEGV at 0x0"), LogLevel::Error);
        assert_eq!(classify_log_line("plain continuation line"), LogLevel::Info);

        // Non-numeric / empty / missing PID parentheses safely return None
        assert_eq!(
            extract_logcat_pid("12-30 10:00:00.000 I/Tag(abc): msg"),
            None
        );
        assert_eq!(extract_logcat_pid("12-30 10:00:00.000 I/Tag(): msg"), None);
        assert_eq!(extract_logcat_pid("plain line without pid"), None);
    }

    #[test]
    fn extracts_stack_fqcn_for_app_frames_and_filters_framework_frames() {
        assert_eq!(
            extract_stack_fqcn(
                "12-30 10:00:01.000 E/AndroidRuntime( 555): \tat com.demo.shop.CheckoutActivity.onCreate(CheckoutActivity.kt:42)"
            ),
            Some("com.demo.shop.CheckoutActivity".to_string())
        );
        assert_eq!(
            extract_stack_fqcn(
                "    at com.demo.shop.CheckoutActivity$PayButton$1.invoke(CheckoutActivity.kt:88)"
            ),
            Some("com.demo.shop.CheckoutActivity$PayButton$1".to_string())
        );
        assert_eq!(
            extract_stack_fqcn("    at android.view.View.performClick(View.java:7448)"),
            None
        );
        assert_eq!(
            extract_stack_fqcn("    at java.lang.reflect.Method.invoke(Native Method)"),
            None
        );
        assert_eq!(
            extract_stack_fqcn("    at NoPackageClass.run(File.kt:1)"),
            None
        );
        assert_eq!(
            extract_stack_fqcn("Caused by: java.lang.NullPointerException"),
            None
        );
    }

    #[test]
    fn spawn_reader_invokes_wake_callback_directly_without_bridge_thread() {
        use std::io::Cursor;
        use std::sync::atomic::AtomicUsize;

        let sample = concat!(
            "--------- beginning of main\n",
            "12-30 10:00:01.000 I/AuiAgent( 42): attached\n",
            "12-30 10:00:02.000 E/AndroidRuntime( 42): FATAL EXCEPTION: main\n",
        );
        let (tx, rx) = mpsc::sync_channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = wakes.clone();
        let cb: WakeCallback = Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::SeqCst);
        });

        LogcatWatcher::spawn_reader(Cursor::new(sample.as_bytes()), stop, tx, Some(cb));

        let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let second = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // Wait for the reader thread to reach EOF and drop `tx` so its final `cb()` has completed.
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(first.level, LogLevel::Info);
        assert_eq!(second.level, LogLevel::Error);
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
    }
}
