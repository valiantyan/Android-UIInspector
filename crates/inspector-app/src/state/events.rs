use super::{AppScreen, InspectorApp, PanelMask, StatusLevel, WakeSignal};
use gpui::{Context, Window};
use inspector_adb::{
    AdbLogEntry, DeviceRegistryEvent, LogLevel, LogcatWatcher, SessionEvent, WakeCallback,
};
use std::sync::{Arc, mpsc};

const MAX_ADB_LOGS: usize = 250;
pub(super) const LOGCAT_DRAIN_BATCH: usize = 128;

/// Builds a direct coalesced wake callback injected into `inspector-adb` producer threads
/// (`watch_device_changes_with_wake`, `InspectorSession::connect_auto_with_wake`, and
/// `LogcatWatcher::start_with_wake`), eliminating all 3 extra forwarding OS threads.
pub(crate) fn make_wake_callback(wake_tx: async_channel::Sender<WakeSignal>) -> WakeCallback {
    Arc::new(move || {
        let _ = wake_tx.try_send(WakeSignal);
    })
}

/// Drains up to `max_batch` logcat entries and re-arms `wake_tx` if the batch hit capacity so
/// bursty crash logs never strand their tail waiting for a future event.
pub(super) fn drain_logcat_batch(
    rx: &mpsc::Receiver<AdbLogEntry>,
    wake_tx: &async_channel::Sender<WakeSignal>,
    max_batch: usize,
) -> Vec<AdbLogEntry> {
    let mut batch = Vec::with_capacity(max_batch.min(LOGCAT_DRAIN_BATCH));
    for _ in 0..max_batch {
        match rx.try_recv() {
            Ok(entry) => batch.push(entry),
            Err(_) => break,
        }
    }
    if batch.len() == max_batch {
        let _ = wake_tx.try_send(WakeSignal);
    }
    batch
}

/// Pure helper encapsulating bounded logcat/ADB buffer retention (`MAX_ADB_LOGS`) and
/// unread error filtering so event-loop accounting is directly unit-testable without GPUI.
pub(super) fn push_adb_log_bounded(
    logs: &mut std::collections::VecDeque<Arc<AdbLogEntry>>,
    entry: AdbLogEntry,
    target_pid: Option<u32>,
    show_log_panel: bool,
) -> bool {
    let is_target_or_agent = entry.source != "logcat"
        || entry.message.contains("AuiAgent")
        || target_pid.is_none()
        || entry.pid == target_pid;
    let should_increment_unread =
        entry.level == LogLevel::Error && !show_log_panel && is_target_or_agent;
    logs.push_back(Arc::new(entry));
    while logs.len() > MAX_ADB_LOGS {
        logs.pop_front();
    }
    should_increment_unread
}

impl InspectorApp {
    pub fn push_adb_log(&mut self, level: LogLevel, source: &str, message: impl Into<String>) {
        self.push_adb_log_entry(AdbLogEntry {
            level,
            source: source.to_string(),
            pid: None,
            message: message.into(),
            stack_fqcn: None,
        });
    }

    pub fn push_adb_log_entry(&mut self, entry: AdbLogEntry) {
        let target_pid = self.snapshot.snapshot.as_ref().map(|s| s.pid);
        if push_adb_log_bounded(
            &mut self.status_log.adb_logs,
            entry,
            target_pid,
            self.status_log.show_log_panel,
        ) {
            self.status_log.unread_error_count += 1;
        }
        if self.status_log.show_log_panel {
            self.status_log.pending_log_scroll_bottom = true;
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
        let wake_cb = make_wake_callback(self.wake_tx.clone());
        let task = cx
            .background_executor()
            .spawn(async move { LogcatWatcher::start_with_wake(&serial_owned, Some(wake_cb)) });
        let expected_serial = serial.to_string();
        cx.spawn(async move |this, cx| {
            let (watcher, rx) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.logcat_serial.as_deref() != Some(expected_serial.as_str()) {
                    return;
                }
                this.logcat_watcher = Some(watcher);
                this.logcat_rx = Some(rx);
                this.notify_panels(PanelMask::STATUS, cx);
            });
        })
        .detach();
    }

    /// Event-driven async pump draining `PageChanged`, `NetworkEvent`, USB hotplug, and logcat
    /// with ZERO idle polling timer (0 wakeups/sec when idle) and ZERO forwarding threads.
    pub(super) fn start_event_pump(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wake_rx = self.wake_rx.clone();
        cx.spawn_in(window, async move |this, cx| {
            while wake_rx.recv().await.is_ok() {
                let alive = this.update_in(cx, |this, window, cx| {
                    let mut dirty_mask = PanelMask::NONE;
                    let mut latest_change: Option<String> = None;
                    let mut disconnected: Option<String> = None;
                    let mut incoming_net = Vec::new();
                    let mut incoming_bodies: Vec<(u64, bool, Arc<str>)> = Vec::new();
                    if let Some(rx) = &this.event_rx {
                        while let Ok(ev) = rx.try_recv() {
                            match ev {
                                SessionEvent::PageChanged { reason } => {
                                    latest_change = Some(reason);
                                }
                                SessionEvent::NetworkEvent(rec) => {
                                    incoming_net.push(*rec);
                                }
                                SessionEvent::NetworkBodyReady {
                                    request_id,
                                    is_response,
                                    body,
                                } => {
                                    incoming_bodies.push((request_id, is_response, body));
                                }
                                SessionEvent::Disconnected { reason } => {
                                    disconnected = Some(reason);
                                }
                            }
                        }
                    }
                    if !incoming_net.is_empty() || !incoming_bodies.is_empty() {
                        let prev_count = this.network_buffer.len();
                        for rec in incoming_net {
                            this.upsert_network_record(rec);
                        }
                        for (rid, is_resp, body) in incoming_bodies {
                            this.apply_network_body_ready(rid, is_resp, body);
                        }
                        this.notify_network_signal(cx);
                        // Only re-render ToolbarPanel when the network count badge actually changes
                        if this.network_buffer.len() != prev_count {
                            dirty_mask = dirty_mask | PanelMask::TOOLBAR;
                        }
                    }
                    if let Some(reason) = disconnected {
                        this.handle_unexpected_disconnect(reason, window, cx);
                        dirty_mask = dirty_mask | PanelMask::ALL;
                    } else if let Some(reason) = latest_change
                        && this.session.auto_refresh
                    {
                        this.refresh_snapshot(Some(reason), window, cx);
                    }

                    // Drain persistent `DeviceRegistry` incremental device/process events (<0.2ms hot read)
                    let mut devices_changed = false;
                    let mut changed_proc_serial: Option<String> = None;
                    if let Some(drx) = &this.device_registry_rx {
                        while let Ok(ev) = drx.try_recv() {
                            match ev {
                                DeviceRegistryEvent::DevicesChanged => {
                                    devices_changed = true;
                                }
                                DeviceRegistryEvent::ProcessesChanged { serial } => {
                                    changed_proc_serial = Some(serial);
                                }
                            }
                        }
                    }
                    if devices_changed {
                        if this.session.screen == AppScreen::Launcher && !this.is_busy() {
                            this.apply_registry_devices_hot(cx);
                        } else if this.session.screen == AppScreen::Workspace
                            && (this.session.session.is_some()
                                || this.session.supervisor.is_healing())
                        {
                            this.verify_workspace_device_online(cx);
                        }
                    } else if let Some(serial) = changed_proc_serial
                        && this.session.screen == AppScreen::Launcher
                        && !this.is_busy()
                    {
                        this.apply_registry_processes_hot(&serial, cx);
                    }

                    // Drain bounded batch of real-time logcat entries, re-waking if full
                    let incoming_logs = match &this.logcat_rx {
                        Some(lrx) => drain_logcat_batch(lrx, &this.wake_tx, LOGCAT_DRAIN_BATCH),
                        None => Vec::new(),
                    };
                    if !incoming_logs.is_empty() {
                        let prev_unread = this.status_log.unread_error_count;
                        let target_pid = this.snapshot.snapshot.as_ref().map(|s| s.pid);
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
                        if saw_target_fatal && !this.status_log.show_log_panel {
                            this.set_status(
                                StatusLevel::Warn,
                                "检测到目标进程错误/崩溃日志，点击右下角「日志」查看",
                            );
                            dirty_mask = dirty_mask | PanelMask::STATUS;
                        }
                        if this.status_log.show_log_panel {
                            dirty_mask = dirty_mask | PanelMask::SHELL | PanelMask::STATUS;
                        } else if this.status_log.unread_error_count != prev_unread {
                            dirty_mask = dirty_mask | PanelMask::STATUS;
                        }
                    }

                    if dirty_mask != PanelMask::NONE {
                        this.notify_panels(dirty_mask, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_log(idx: usize) -> AdbLogEntry {
        AdbLogEntry {
            level: LogLevel::Error,
            source: "logcat".into(),
            pid: Some(42),
            message: format!("crash line #{idx}"),
            stack_fqcn: None,
        }
    }

    #[test]
    fn drain_logcat_batch_rearms_wake_signal_until_300_entry_burst_is_completely_drained() {
        let (log_tx, log_rx) = mpsc::channel();
        let (wake_tx, wake_rx) = async_channel::bounded(1);

        for i in 0..300 {
            log_tx.send(sample_log(i)).unwrap();
        }
        // Single coalesced wake signal arrives at the start of the burst
        wake_tx.try_send(WakeSignal).unwrap();

        let mut drained = Vec::new();
        let mut wake_turns = 0usize;
        while wake_rx.try_recv().is_ok() {
            wake_turns += 1;
            assert!(wake_turns <= 10, "unexpected wake loop");
            drained.extend(drain_logcat_batch(&log_rx, &wake_tx, LOGCAT_DRAIN_BATCH));
        }

        assert_eq!(drained.len(), 300);
        assert_eq!(wake_turns, 3);
        assert_eq!(drained.first().unwrap().message, "crash line #0");
        assert_eq!(drained.last().unwrap().message, "crash line #299");
        // No redundant extra wake armed once the final partial batch (< 128) completed
        assert!(wake_rx.try_recv().is_err());
    }

    #[test]
    fn make_wake_callback_delivers_directly_and_coalesces_on_bounded_channel() {
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let cb = make_wake_callback(wake_tx);

        // Multiple rapid producer notifications coalesce to 1 signal without spawning any OS thread
        for _ in 0..10 {
            cb();
        }
        assert!(
            wake_rx.try_recv().is_ok(),
            "WakeCallback must wake GPUI event pump directly"
        );
        assert!(wake_rx.try_recv().is_err(), "wake channel bounded to 1");

        // Subsequent callback re-arms cleanly
        cb();
        assert!(wake_rx.try_recv().is_ok());
    }

    #[test]
    fn push_adb_log_bounded_enforces_250_cap_and_filters_unread_errors_by_pid_and_panel() {
        use std::collections::VecDeque;

        let mut logs = VecDeque::new();
        assert!(push_adb_log_bounded(
            &mut logs,
            sample_log(0),
            Some(42),
            false
        ));
        assert!(!push_adb_log_bounded(
            &mut logs,
            AdbLogEntry {
                level: LogLevel::Error,
                source: "logcat".into(),
                pid: Some(999),
                message: "other process crash".into(),
                stack_fqcn: None,
            },
            Some(42),
            false,
        ));
        assert!(push_adb_log_bounded(
            &mut logs,
            AdbLogEntry {
                level: LogLevel::Error,
                source: "logcat".into(),
                pid: Some(999),
                message: "E/AuiAgent(999): socket failed".into(),
                stack_fqcn: None,
            },
            Some(42),
            false,
        ));
        assert!(!push_adb_log_bounded(
            &mut logs,
            sample_log(1),
            Some(42),
            true
        ));
        assert!(!push_adb_log_bounded(
            &mut logs,
            AdbLogEntry {
                level: LogLevel::Warn,
                source: "Session".into(),
                pid: None,
                message: "warn".into(),
                stack_fqcn: None,
            },
            Some(42),
            false,
        ));

        for i in 0..(MAX_ADB_LOGS + 30) {
            push_adb_log_bounded(&mut logs, sample_log(i), Some(42), true);
        }
        assert_eq!(logs.len(), MAX_ADB_LOGS);
        assert_eq!(logs.front().unwrap().message, "crash line #30");
        assert_eq!(
            logs.back().unwrap().message,
            format!("crash line #{}", MAX_ADB_LOGS + 29)
        );
    }
}
