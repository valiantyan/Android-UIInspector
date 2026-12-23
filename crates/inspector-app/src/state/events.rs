use super::{AppScreen, BusyOp, InspectorApp};
use gpui::{Context, Window};
use inspector_adb::{AdbLogEntry, LogLevel, LogcatWatcher, SessionEvent};
use std::time::Duration;

const MAX_ADB_LOGS: usize = 250;

impl InspectorApp {
    pub fn push_adb_log(&mut self, level: LogLevel, source: &str, message: impl Into<String>) {
        self.push_adb_log_entry(AdbLogEntry {
            level,
            source: source.to_string(),
            pid: None,
            message: message.into(),
        });
    }

    pub fn push_adb_log_entry(&mut self, entry: AdbLogEntry) {
        let target_pid = self.snapshot.as_ref().map(|s| s.pid);
        let is_target_or_agent = entry.source != "logcat"
            || entry.message.contains("AuiAgent")
            || target_pid.is_none()
            || entry.pid == target_pid;
        if entry.level == LogLevel::Error && !self.show_log_panel && is_target_or_agent {
            self.unread_error_count += 1;
        }
        if self.show_log_panel {
            self.pending_log_scroll_bottom = true;
        }
        self.adb_logs.push_back(entry);
        while self.adb_logs.len() > MAX_ADB_LOGS {
            self.adb_logs.pop_front();
        }
    }

    pub(super) fn stop_logcat(&mut self) {
        self.logcat_serial = None;
        self.logcat_watcher = None;
        self.logcat_rx = None;
    }

    pub(super) fn start_logcat_for(&mut self, serial: &str, cx: &mut Context<Self>) {
        if self.logcat_serial.as_deref() == Some(serial) && self.logcat_watcher.is_some() {
            return;
        }
        self.logcat_serial = Some(serial.to_string());
        self.logcat_watcher = None;
        self.logcat_rx = None;

        let serial_owned = serial.to_string();
        let task = cx
            .background_executor()
            .spawn(async move { LogcatWatcher::start(&serial_owned) });
        let expected_serial = serial.to_string();
        cx.spawn(async move |this, cx| {
            let (watcher, rx) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.logcat_serial.as_deref() != Some(expected_serial.as_str()) {
                    return;
                }
                this.logcat_watcher = Some(watcher);
                this.logcat_rx = Some(rx);
                cx.notify();
            });
        })
        .detach();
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
                    let mut incoming_net = Vec::new();
                    if let Some(rx) = &this.event_rx {
                        while let Ok(ev) = rx.try_recv() {
                            match ev {
                                SessionEvent::PageChanged { reason } => {
                                    latest_change = Some(reason);
                                }
                                SessionEvent::NetworkEvent(rec) => {
                                    incoming_net.push(*rec);
                                }
                                SessionEvent::Disconnected { reason } => {
                                    disconnected = Some(reason);
                                }
                            }
                        }
                    }
                    if !incoming_net.is_empty() {
                        for rec in incoming_net {
                            this.upsert_network_record(rec);
                        }
                        cx.notify();
                    }
                    if let Some(reason) = disconnected {
                        this.session_gen = this.session_gen.wrapping_add(1);
                        this.busy_op = BusyOp::Idle;
                        this.event_rx = None;
                        this.session = None;
                        if cx.has_global::<crate::ActiveSessionGlobal>() {
                            cx.global_mut::<crate::ActiveSessionGlobal>().0 = None;
                        }
                        this.dirty_edits = false;
                        this.dirty_nodes.clear();
                        this.pending_refresh = None;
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

                    // Auto-rescan on USB hotplug / authorization changes while idle on Launcher
                    let mut device_changed = false;
                    if let Some(drx) = &this.device_watch_rx {
                        while drx.try_recv().is_ok() {
                            device_changed = true;
                        }
                    }
                    if device_changed && this.screen == AppScreen::Launcher && !this.is_busy() {
                        this.refresh_devices(window, cx);
                    }

                    // Drain bounded batch of real-time logcat entries
                    let mut incoming_logs = Vec::new();
                    if let Some(lrx) = &this.logcat_rx {
                        for _ in 0..128 {
                            match lrx.try_recv() {
                                Ok(entry) => incoming_logs.push(entry),
                                Err(_) => break,
                            }
                        }
                    }
                    if !incoming_logs.is_empty() {
                        let target_pid = this.snapshot.as_ref().map(|s| s.pid);
                        let mut saw_target_fatal = false;
                        for entry in incoming_logs {
                            let relevant = entry.message.contains("AuiAgent")
                                || target_pid.is_none()
                                || entry.pid == target_pid;
                            if entry.level == LogLevel::Error && relevant {
                                saw_target_fatal = true;
                            }
                            this.push_adb_log_entry(entry);
                        }
                        if saw_target_fatal && !this.show_log_panel {
                            this.set_status(
                                super::StatusLevel::Warn,
                                "检测到目标进程错误/崩溃日志，点击右下角「日志」查看",
                            );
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
