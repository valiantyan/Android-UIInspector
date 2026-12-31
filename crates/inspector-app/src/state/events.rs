use super::{AppScreen, BusyOp, InspectorApp, StatusLevel, WakeSignal};
use gpui::{Context, Window};
use inspector_adb::{AdbLogEntry, LogLevel, LogcatWatcher, SessionEvent};
use std::sync::{Arc, mpsc};
use std::thread;

const MAX_ADB_LOGS: usize = 250;
pub(super) const LOGCAT_DRAIN_BATCH: usize = 128;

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

/// Forwards items from a blocking `std::sync::mpsc::Receiver` into a pass-through receiver while
/// firing a coalesced async wakeup signal so the GPUI event pump sleeps at 0% CPU when idle.
pub(super) fn bridge_with_wake<T: Send + 'static>(
    raw_rx: mpsc::Receiver<T>,
    wake_tx: async_channel::Sender<WakeSignal>,
) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(item) = raw_rx.recv() {
            if tx.send(item).is_err() {
                break;
            }
            let _ = wake_tx.try_send(WakeSignal);
        }
    });
    rx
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
        let target_pid = self.snapshot.as_ref().map(|s| s.pid);
        if push_adb_log_bounded(&mut self.adb_logs, entry, target_pid, self.show_log_panel) {
            self.unread_error_count += 1;
        }
        if self.show_log_panel {
            self.pending_log_scroll_bottom = true;
        }
    }

    pub(super) fn stop_logcat(&mut self) {
        self.logcat_serial = None;
        self.logcat_watcher = None;
        self.logcat_rx = None;
    }

    pub(super) fn install_session_event_rx(&mut self, raw_rx: mpsc::Receiver<SessionEvent>) {
        self.event_rx = Some(bridge_with_wake(raw_rx, self.wake_tx.clone()));
    }

    pub(super) fn start_logcat_for(&mut self, serial: &str, cx: &mut Context<Self>) {
        if self.logcat_serial.as_deref() == Some(serial) && self.logcat_watcher.is_some() {
            return;
        }
        self.logcat_serial = Some(serial.to_string());
        self.logcat_watcher = None;
        self.logcat_rx = None;

        let serial_owned = serial.to_string();
        let wake_tx = self.wake_tx.clone();
        let task = cx.background_executor().spawn(async move {
            let (watcher, raw_rx) = LogcatWatcher::start(&serial_owned);
            (watcher, bridge_with_wake(raw_rx, wake_tx))
        });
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

    /// Event-driven async pump draining `PageChanged`, `NetworkEvent`, USB hotplug, and logcat
    /// with ZERO idle polling timer (0 wakeups/sec when idle).
    pub(super) fn start_event_pump(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wake_rx = self.wake_rx.clone();
        cx.spawn_in(window, async move |this, cx| {
            while wake_rx.recv().await.is_ok() {
                let alive = this.update_in(cx, |this, window, cx| {
                    let mut main_ui_dirty = false;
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
                        let prev_count = this.network_buffer.len();
                        for rec in incoming_net {
                            this.upsert_network_record(rec);
                        }
                        this.notify_network_signal(cx);
                        // Only re-render main window when toolbar badge count actually changes
                        if this.network_buffer.len() != prev_count {
                            main_ui_dirty = true;
                        }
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
                        Arc::make_mut(&mut this.dirty_nodes).clear();
                        this.edit_diffs.clear();
                        this.edit_diff_seqs.clear();
                        this.show_diff_drawer = false;
                        this.pending_refresh = None;
                        this.push_adb_log(
                            LogLevel::Error,
                            "Session",
                            format!("目标进程连接断开（可能已闪退或重启）: {reason}"),
                        );
                        this.set_status(
                            StatusLevel::Error,
                            format!("目标进程已断开 ({reason})，点击右下角日志可查看崩溃堆栈"),
                        );
                        main_ui_dirty = true;
                    } else if let Some(reason) = latest_change
                        && this.auto_refresh
                    {
                        this.refresh_snapshot(Some(reason), window, cx);
                    }

                    // Auto-rescan on USB hotplug / authorization changes on Launcher, and
                    // proactively verify device online state on Workspace (critical for fallback).
                    let mut device_changed = false;
                    if let Some(drx) = &this.device_watch_rx {
                        while drx.try_recv().is_ok() {
                            device_changed = true;
                        }
                    }
                    if device_changed {
                        if this.screen == AppScreen::Launcher && !this.is_busy() {
                            this.refresh_devices(cx);
                        } else if this.screen == AppScreen::Workspace && this.session.is_some() {
                            this.verify_workspace_device_online(cx);
                        }
                    }

                    // Drain bounded batch of real-time logcat entries, re-waking if full
                    let incoming_logs = match &this.logcat_rx {
                        Some(lrx) => drain_logcat_batch(lrx, &this.wake_tx, LOGCAT_DRAIN_BATCH),
                        None => Vec::new(),
                    };
                    if !incoming_logs.is_empty() {
                        let prev_unread = this.unread_error_count;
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
                            main_ui_dirty = true;
                        }
                        if this.show_log_panel || this.unread_error_count != prev_unread {
                            main_ui_dirty = true;
                        }
                    }

                    if main_ui_dirty {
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
    fn bridge_with_wake_forwards_in_order_and_coalesces_wakeups() {
        use std::time::Duration;

        let (raw_tx, raw_rx) = mpsc::channel::<usize>();
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let bridged = bridge_with_wake(raw_rx, wake_tx);

        for i in 0..10 {
            raw_tx.send(i).unwrap();
        }
        drop(raw_tx);

        let mut received = Vec::new();
        while let Ok(v) = bridged.recv_timeout(Duration::from_secs(2)) {
            received.push(v);
        }
        assert_eq!(received, (0..10).collect::<Vec<_>>());
        assert!(
            wake_rx.try_recv().is_ok(),
            "at least one coalesced wake fired"
        );
        assert!(wake_rx.try_recv().is_err(), "wake channel bounded to 1");
    }

    #[test]
    fn push_adb_log_bounded_enforces_250_cap_and_filters_unread_errors_by_pid_and_panel() {
        use std::collections::VecDeque;

        let mut logs = VecDeque::new();
        // Matching target PID error increments unread when panel closed
        assert!(push_adb_log_bounded(
            &mut logs,
            sample_log(0),
            Some(42),
            false
        ));
        // Unrelated PID logcat error does NOT increment unread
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
        // AuiAgent error ALWAYS counts regardless of PID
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
        // Open panel suppresses unread error count
        assert!(!push_adb_log_bounded(
            &mut logs,
            sample_log(1),
            Some(42),
            true
        ));
        // Non-error level never increments unread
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

        // Exceeding MAX_ADB_LOGS evicts oldest entries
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
