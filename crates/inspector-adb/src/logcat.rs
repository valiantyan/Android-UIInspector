use crate::discovery::adb_binary;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

const LOGCAT_CHANNEL_CAP: usize = 512;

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
    pub message: String,
}

/// Streams real-time Android crash/error logcat lines (`AndroidRuntime`, `DEBUG`, `libc`, `AuiAgent`)
/// in the background so target app crashes and agent errors surface immediately in the desktop UI.
pub struct LogcatWatcher {
    stop: Arc<AtomicBool>,
    child: Option<Child>,
}

impl LogcatWatcher {
    pub fn start(serial: &str) -> (Self, mpsc::Receiver<AdbLogEntry>) {
        let (tx, rx) = mpsc::sync_channel(LOGCAT_CHANNEL_CAP);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();

        let child = Command::new(adb_binary())
            .args([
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
                "AuiAgentLoader:V",
                "ActivityManager:W",
                "*:S",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();

        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.try_send(AdbLogEntry {
                    level: LogLevel::Error,
                    source: "ADB Logcat".into(),
                    message: format!("无法启动 logcat 监听: {e}"),
                });
                return (Self { stop, child: None }, rx);
            }
        };

        if let Some(stdout) = child.stdout.take() {
            thread::spawn(move || {
                let reader = BufReader::new(stdout);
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
                    match tx.try_send(AdbLogEntry {
                        level,
                        source: "logcat".into(),
                        message: trimmed.to_string(),
                    }) {
                        Ok(()) => {}
                        Err(mpsc::TrySendError::Full(_)) => {
                            // Drop overflow bursts rather than growing memory unboundedly
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    }
                }
            });
        }

        (
            Self {
                stop,
                child: Some(child),
            },
            rx,
        )
    }
}

impl Drop for LogcatWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut c) = self.child.take() {
            // Reap off-thread so dropping LogcatWatcher on the GPUI main thread never blocks
            thread::spawn(move || {
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}

pub fn classify_log_line(line: &str) -> LogLevel {
    if line.contains(" F/")
        || line.contains(" F ")
        || line.contains("FATAL EXCEPTION")
        || line.contains("Fatal signal")
        || line.contains("SIGSEGV")
        || line.contains("SIGABRT")
        || line.contains(" E/")
        || line.contains(" E ")
    {
        LogLevel::Error
    } else if line.contains(" W/") || line.contains(" W ") {
        LogLevel::Warn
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
            classify_log_line(
                "12-22 11:04:27.559  6060  6060 E AndroidRuntime: FATAL EXCEPTION: main"
            ),
            LogLevel::Error
        );
        assert_eq!(
            classify_log_line(
                "12-22 11:04:27.559  6060  6060 I AuiAgent: Listening on localabstract:aui_6060"
            ),
            LogLevel::Info
        );
    }
}
