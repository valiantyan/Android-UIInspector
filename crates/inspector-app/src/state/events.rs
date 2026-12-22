use super::InspectorApp;
use gpui::{Context, Window};
use inspector_adb::{AdbLogEntry, LogLevel, LogcatWatcher, SessionEvent};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_ADB_LOGS: usize = 250;

impl InspectorApp {
    pub fn push_adb_log(&mut self, level: LogLevel, source: &str, message: impl Into<String>) {
        let msg = message.into();
        if level == LogLevel::Error {
            self.unread_error_count += 1;
        }
        self.adb_logs.push(AdbLogEntry {
            level,
            source: source.to_string(),
            message: msg,
        });
        if self.adb_logs.len() > MAX_ADB_LOGS {
            let excess = self.adb_logs.len() - MAX_ADB_LOGS;
            self.adb_logs.drain(0..excess);
        }
    }

    pub(super) fn start_logcat_for(&mut self, serial: &str) {
        let (watcher, rx) = LogcatWatcher::start(serial);
        self._logcat_watcher = Some(watcher);
        self.logcat_rx = Some(Arc::new(Mutex::new(rx)));
        self.push_adb_log(
            LogLevel::Info,
            "ADB",
            format!("已启动设备 {serial} 实时崩溃与探针日志监听 (logcat)"),
        );
    }

    /// Lightweight timer draining push events (`PageChanged`) from the attached Android agent.
    pub(super) fn start_event_pump(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let alive = this.update_in(cx, |this, window, cx| {
                    let mut latest_change: Option<String> = None;
                    let mut disconnected: Option<String> = None;
                    if let Some(rx_arc) = &this.event_rx
                        && let Ok(rx) = rx_arc.lock()
                    {
                        while let Ok(ev) = rx.try_recv() {
                            match ev {
                                SessionEvent::PageChanged { reason } => {
                                    latest_change = Some(reason);
                                }
                                SessionEvent::Disconnected { reason } => {
                                    disconnected = Some(reason);
                                }
                            }
                        }
                    }
                    if let Some(reason) = disconnected {
                        this.event_rx = None;
                        this.session = None;
                        this.connection_mode = None;
                        this.push_adb_log(
                            LogLevel::Error,
                            "Session",
                            format!("目标进程连接断开（可能已闪退或重启）: {reason}"),
                        );
                        this.status_text =
                            format!("目标进程已断开 ({reason})，点击右下角日志可查看崩溃堆栈");
                        cx.notify();
                    } else if let Some(reason) = latest_change
                        && this.auto_refresh
                    {
                        this.refresh_snapshot(Some(reason), window, cx);
                    }

                    // Drain real-time logcat errors/crashes
                    let mut incoming_logs = Vec::new();
                    if let Some(lrx_arc) = &this.logcat_rx
                        && let Ok(lrx) = lrx_arc.lock()
                    {
                        while let Ok(entry) = lrx.try_recv() {
                            incoming_logs.push(entry);
                        }
                    }
                    if !incoming_logs.is_empty() {
                        let mut saw_fatal = false;
                        for entry in incoming_logs {
                            if entry.level == LogLevel::Error {
                                saw_fatal = true;
                            }
                            this.push_adb_log(entry.level, &entry.source, entry.message);
                        }
                        if saw_fatal && !this.show_log_panel {
                            this.status_text =
                                "检测到手机端错误/崩溃日志，点击右下角「ADB/崩溃日志」查看".into();
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}
