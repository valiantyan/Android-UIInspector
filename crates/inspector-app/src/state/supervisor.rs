//! Automatic exponential-backoff session self-healing supervisor (`[200ms, 500ms, 1000ms]`).
//!
//! When an attached Workspace probe session experiences an unexpected socket disconnect (e.g.,
//! transient USB/socket blip or single-client preemption while the target process is still alive),
//! `SessionSupervisor` retries up to 3 times with generation & user-cancel guards, restoring the
//! session and latest snapshot within `<= 300ms` on the first hop when the target process is alive.
//! If the target process exited or the device went offline (e.g., WP-02 `am force-stop`), it
//! settles cleanly into the disconnected state without ever clearing captured network records.

use super::events::make_wake_callback;
use super::snapshot::fetch_snapshot_with_selected_props;
use super::{AppScreen, BusyOp, InspectorApp, PanelMask, StatusLevel};
use gpui::{Context, Window};
use inspector_adb::{
    ConnectionMode, DeviceInfo, DeviceRegistry, InspectorSession, LogLevel, ProcessInfo,
    list_processes,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HEAL_BACKOFFS_MS: [u64; 3] = [200, 500, 1000];
pub const MAX_HEAL_ATTEMPTS: usize = HEAL_BACKOFFS_MS.len();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealTarget {
    pub device: DeviceInfo,
    pub package_name: String,
    pub original_pid: u32,
    pub disconnect_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HealDecision {
    ScheduleAttempt {
        heal_gen: u64,
        session_gen: u64,
        attempt: usize,
        delay: Duration,
    },
    Exhausted {
        disconnect_reason: String,
        last_error: String,
    },
    IgnoreStale,
}

#[derive(Debug, Clone)]
struct ActiveHeal {
    heal_gen: u64,
    session_gen: u64,
    attempt: usize,
    started_at: Instant,
    target: HealTarget,
}

/// Pure-Rust generation-guarded auto-healing state machine (zero GPUI dependency).
#[derive(Debug, Default)]
pub struct SessionSupervisor {
    heal_gen: u64,
    user_cancelled: bool,
    active: Option<ActiveHeal>,
    last_heal_duration_ms: Option<u64>,
}

impl SessionSupervisor {
    pub fn is_healing(&self) -> bool {
        self.active.is_some()
    }

    pub fn current_attempt(&self) -> Option<(usize, usize)> {
        self.active.as_ref().map(|a| (a.attempt, MAX_HEAL_ATTEMPTS))
    }

    pub fn active_target(&self) -> Option<&HealTarget> {
        self.active.as_ref().map(|a| &a.target)
    }

    #[cfg(test)]
    pub fn last_heal_duration_ms(&self) -> Option<u64> {
        self.last_heal_duration_ms
    }

    /// Resets supervisor state when a session connects normally (arms auto-healing).
    pub fn on_session_connected(&mut self) {
        self.heal_gen = self.heal_gen.wrapping_add(1);
        self.user_cancelled = false;
        self.active = None;
    }

    /// Marks an explicit user-initiated disconnect, process switch, or device unplug so any
    /// sleeping timer or in-flight reconnect task is discarded cleanly.
    pub fn mark_user_cancelled(&mut self) {
        self.heal_gen = self.heal_gen.wrapping_add(1);
        self.user_cancelled = true;
        self.active = None;
    }

    /// Begins automatic exponential-backoff self-healing upon an unexpected disconnect.
    pub fn on_unexpected_disconnect(
        &mut self,
        session_gen: u64,
        target: HealTarget,
    ) -> HealDecision {
        if self.user_cancelled {
            return HealDecision::IgnoreStale;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.session_gen == session_gen)
        {
            return HealDecision::IgnoreStale;
        }
        self.heal_gen = self.heal_gen.wrapping_add(1);
        let heal_gen = self.heal_gen;
        self.active = Some(ActiveHeal {
            heal_gen,
            session_gen,
            attempt: 1,
            started_at: Instant::now(),
            target,
        });
        HealDecision::ScheduleAttempt {
            heal_gen,
            session_gen,
            attempt: 1,
            delay: Duration::from_millis(HEAL_BACKOFFS_MS[0]),
        }
    }

    /// Returns true only if `heal_gen` and `current_session_gen` still match the active healing
    /// cycle and no user cancellation intervened.
    pub fn is_attempt_current(&self, heal_gen: u64, current_session_gen: u64) -> bool {
        !self.user_cancelled
            && self
                .active
                .as_ref()
                .is_some_and(|a| a.heal_gen == heal_gen && a.session_gen == current_session_gen)
    }

    /// Finalizes a successful self-healing attempt, returning `(attempt_number, elapsed_ms)`.
    pub fn on_attempt_succeeded(
        &mut self,
        heal_gen: u64,
        current_session_gen: u64,
    ) -> Option<(usize, u64)> {
        if !self.is_attempt_current(heal_gen, current_session_gen) {
            return None;
        }
        let active = self.active.take()?;
        let elapsed_ms = active.started_at.elapsed().as_millis() as u64;
        self.last_heal_duration_ms = Some(elapsed_ms);
        self.heal_gen = self.heal_gen.wrapping_add(1);
        Some((active.attempt, elapsed_ms))
    }

    /// Advances to the next exponential backoff step or cleanly exhausts after 3 attempts.
    pub fn on_attempt_failed(
        &mut self,
        heal_gen: u64,
        current_session_gen: u64,
        last_error: String,
    ) -> HealDecision {
        if !self.is_attempt_current(heal_gen, current_session_gen) {
            return HealDecision::IgnoreStale;
        }
        let Some(active) = self.active.as_mut() else {
            return HealDecision::IgnoreStale;
        };
        if active.attempt < MAX_HEAL_ATTEMPTS {
            active.attempt += 1;
            let delay = Duration::from_millis(HEAL_BACKOFFS_MS[active.attempt - 1]);
            HealDecision::ScheduleAttempt {
                heal_gen: active.heal_gen,
                session_gen: active.session_gen,
                attempt: active.attempt,
                delay,
            }
        } else {
            let disconnect_reason = active.target.disconnect_reason.clone();
            self.active = None;
            HealDecision::Exhausted {
                disconnect_reason,
                last_error,
            }
        }
    }
}

struct HealedSessionOutcome {
    maybe_new_proc: Option<ProcessInfo>,
    session: Arc<InspectorSession>,
    rx: std::sync::mpsc::Receiver<inspector_adb::SessionEvent>,
    prepared: super::snapshot::PreparedSnapshot,
}

fn attempt_heal_reconnect(
    target: &HealTarget,
    registry: Option<&Arc<DeviceRegistry>>,
    preferred_node_id: Option<u64>,
    wake_cb: inspector_adb::WakeCallback,
) -> Result<HealedSessionOutcome, String> {
    if let Some(reg) = registry
        && reg.has_device_snapshot()
        && !reg.is_device_online(&target.device.serial)
    {
        return Err(format!("设备 {} 已离线或拔出", target.device.serial));
    }

    // Fast path (~2-4ms): direct socket reconnect to the already-attached alive PID
    if let Ok((session, rx)) = InspectorSession::try_reconnect_existing(
        &target.device,
        target.original_pid,
        Some(wake_cb.clone()),
    ) {
        let prepared = fetch_snapshot_with_selected_props(&session, preferred_node_id)
            .map_err(|e| format!("重连后刷新快照失败: {e}"))?;
        return Ok(HealedSessionOutcome {
            maybe_new_proc: None,
            session: Arc::new(session),
            rx,
            prepared,
        });
    }

    // Secondary path: process may have restarted with a new PID; verify it is actually running
    let procs = match registry {
        Some(reg) => reg
            .refresh_processes_now(&target.device.serial)
            .or_else(|_| list_processes(&target.device.serial)),
        None => list_processes(&target.device.serial),
    }
    .map_err(|e| format!("查询目标进程失败: {e}"))?;

    let Some(proc_info) = procs
        .into_iter()
        .find(|p| p.debuggable && p.package_name == target.package_name)
    else {
        return Err(format!("目标进程 {} 已退出", target.package_name));
    };

    let (session, rx) =
        InspectorSession::connect_auto_with_wake(&target.device, &proc_info, Some(wake_cb))
            .map_err(|e| format!("重新附着失败: {e}"))?;
    if !matches!(session.mode(), ConnectionMode::AgentAttached) {
        return Err("探针未恢复挂载状态".into());
    }
    let prepared = fetch_snapshot_with_selected_props(&session, preferred_node_id)
        .map_err(|e| format!("重连后刷新快照失败: {e}"))?;
    Ok(HealedSessionOutcome {
        maybe_new_proc: Some(proc_info),
        session: Arc::new(session),
        rx,
        prepared,
    })
}

impl InspectorApp {
    /// Handles an unexpected `SessionEvent::Disconnected`: immediately clears the dead socket
    /// handle (without clearing `network_buffer`!) and kicks off `SessionSupervisor` exponential
    /// backoff self-healing if the Workspace had an active debuggable target.
    pub(crate) fn handle_unexpected_disconnect(
        &mut self,
        reason: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let heal_target = if self.session.screen == AppScreen::Workspace {
            let device = self
                .session
                .selected_device_idx
                .and_then(|i| self.session.devices.get(i))
                .cloned();
            let package_name = self
                .active_package_name()
                .or_else(|| self.session.last_connected_pkg.clone());
            let original_pid = self.snapshot.snapshot.as_ref().map(|s| s.pid).or_else(|| {
                self.session
                    .selected_process_idx
                    .and_then(|i| self.session.processes.get(i))
                    .map(|p| p.pid)
            });
            match (device, package_name, original_pid) {
                (Some(device), Some(package_name), Some(original_pid)) => Some(HealTarget {
                    device,
                    package_name,
                    original_pid,
                    disconnect_reason: reason.clone(),
                }),
                _ => None,
            }
        } else {
            None
        };

        self.session.session_gen = self.session.session_gen.wrapping_add(1);
        let heal_session_gen = self.session.session_gen;
        self.session.busy_op = BusyOp::Idle;
        self.event_rx = None;
        self.set_active_session(None, cx);
        self.edits.dirty_edits = false;
        Arc::make_mut(&mut self.edits.dirty_nodes).clear();
        self.edits.edit_diffs.clear();
        self.edits.edit_diff_seqs.clear();
        self.edits.pending_prop_values.clear();
        self.clear_all_optimistic_overlays(cx);
        self.edits.show_diff_drawer = false;
        self.session.pending_refresh = None;
        // Preserve `network_buffer` unconditionally (WP-02 disconnect retention contract)
        self.notify_network_signal(cx);

        if let Some(target) = heal_target
            && let HealDecision::ScheduleAttempt {
                heal_gen,
                session_gen,
                attempt,
                delay,
            } = self
                .session
                .supervisor
                .on_unexpected_disconnect(heal_session_gen, target)
        {
            self.push_adb_log(
                LogLevel::Warn,
                "Supervisor",
                format!(
                    "检测到会话意外中断 ({reason})，将于 {}ms 后执行第 {attempt}/{MAX_HEAL_ATTEMPTS} 次自动自愈重连",
                    delay.as_millis()
                ),
            );
            self.set_status(
                StatusLevel::Warn,
                format!("连接意外中断，正在自动重连自愈 ({attempt}/{MAX_HEAL_ATTEMPTS})..."),
            );
            self.schedule_heal_attempt(heal_gen, session_gen, attempt, delay, window, cx);
            return;
        }

        self.finalize_disconnected_state(&reason, None, cx);
    }

    fn finalize_disconnected_state(
        &mut self,
        reason: &str,
        heal_error: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let log_msg = match heal_error {
            Some(err) => format!(
                "目标进程连接断开（自动自愈 {MAX_HEAL_ATTEMPTS} 次未恢复：{err}）: {reason}"
            ),
            None => format!("目标进程连接断开（可能已闪退或重启）: {reason}"),
        };
        self.push_adb_log(LogLevel::Error, "Session", log_msg);
        self.set_status(
            StatusLevel::Error,
            format!("目标进程已断开 ({reason})，点击右下角日志可查看崩溃堆栈"),
        );
        self.notify_network_signal(cx);
    }

    fn schedule_heal_attempt(
        &self,
        heal_gen: u64,
        session_gen: u64,
        attempt: usize,
        delay: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;

            let attempt_ctx = this.update(cx, |this, cx| {
                if !this
                    .session
                    .supervisor
                    .is_attempt_current(heal_gen, session_gen)
                    || this.session.session_gen != session_gen
                    || this.session.screen != AppScreen::Workspace
                {
                    return None;
                }
                let target = this.session.supervisor.active_target()?.clone();
                this.set_status(
                    StatusLevel::Warn,
                    format!(
                        "正在自动重连自愈 {} ({attempt}/{MAX_HEAL_ATTEMPTS})...",
                        target.package_name
                    ),
                );
                this.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);
                Some((
                    target,
                    this.device_registry.clone(),
                    this.selection.selected_node_id,
                    make_wake_callback(this.wake_tx.clone()),
                ))
            });

            let Ok(Some((target, registry, preferred_node_id, wake_cb))) = attempt_ctx else {
                return;
            };

            let res = cx
                .background_executor()
                .spawn(async move {
                    attempt_heal_reconnect(&target, registry.as_ref(), preferred_node_id, wake_cb)
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if !this
                    .session
                    .supervisor
                    .is_attempt_current(heal_gen, session_gen)
                    || this.session.session_gen != session_gen
                    || this.session.screen != AppScreen::Workspace
                {
                    drop(res);
                    return;
                }

                match res {
                    Ok(HealedSessionOutcome {
                        maybe_new_proc,
                        session,
                        rx,
                        prepared,
                    }) => {
                        let Some((healed_attempt, elapsed_ms)) = this
                            .session
                            .supervisor
                            .on_attempt_succeeded(heal_gen, session_gen)
                        else {
                            drop(session);
                            return;
                        };
                        if let Some(proc_info) = maybe_new_proc {
                            if let Some(pos) = this
                                .session
                                .processes
                                .iter()
                                .position(|p| p.package_name == proc_info.package_name)
                            {
                                this.session.processes[pos] = proc_info;
                                this.session.selected_process_idx = Some(pos);
                            } else {
                                this.session.processes.push(proc_info);
                                this.session.selected_process_idx =
                                    Some(this.session.processes.len() - 1);
                            }
                        }
                        let session_ref = session.clone();
                        this.set_active_session(Some(session), cx);
                        this.sync_auto_refresh_to_session(cx);
                        this.event_rx = Some(rx);
                        // Preserve existing captured network records across transient self-heal
                        this.notify_network_signal(cx);
                        this.sync_network_history_from_session(cx);
                        this.apply_prepared_snapshot(prepared, window, cx);
                        this.push_adb_log(
                            LogLevel::Info,
                            "Supervisor",
                            format!(
                                "会话自动自愈成功（第 {healed_attempt} 次重试，耗时 {elapsed_ms} ms）"
                            ),
                        );
                        if let Some(warn) = session_ref.probe_mismatch() {
                            this.set_status(StatusLevel::Warn, warn);
                        } else {
                            this.set_status(
                                StatusLevel::Success,
                                format!(
                                    "会话已自动自愈恢复 · 已刷新最新快照（第 {healed_attempt} 次重试，{elapsed_ms} ms）"
                                ),
                            );
                        }
                        this.notify_panels(PanelMask::ALL, cx);
                    }
                    Err(err_msg) => {
                        match this.session.supervisor.on_attempt_failed(
                            heal_gen,
                            session_gen,
                            err_msg,
                        ) {
                            HealDecision::ScheduleAttempt {
                                heal_gen,
                                session_gen,
                                attempt: next_attempt,
                                delay: next_delay,
                            } => {
                                this.set_status(
                                    StatusLevel::Warn,
                                    format!(
                                        "自动重连未就绪，将于 {}ms 后重试 ({next_attempt}/{MAX_HEAL_ATTEMPTS})...",
                                        next_delay.as_millis()
                                    ),
                                );
                                this.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);
                                this.schedule_heal_attempt(
                                    heal_gen,
                                    session_gen,
                                    next_attempt,
                                    next_delay,
                                    window,
                                    cx,
                                );
                            }
                            HealDecision::Exhausted {
                                disconnect_reason,
                                last_error,
                            } => {
                                this.finalize_disconnected_state(
                                    &disconnect_reason,
                                    Some(&last_error),
                                    cx,
                                );
                                this.notify_panels(PanelMask::ALL, cx);
                            }
                            HealDecision::IgnoreStale => {}
                        }
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_target() -> HealTarget {
        HealTarget {
            device: DeviceInfo {
                serial: "GUKF4DWOYLFU49QW".into(),
                model: "PFGM00".into(),
                state: "device".into(),
                abi: "arm64-v8a".into(),
                sdk_int: 31,
            },
            package_name: "com.example.inspectordemo".into(),
            original_pid: 4242,
            disconnect_reason: "unexpected EOF".into(),
        }
    }

    #[test]
    fn supervisor_follows_200_500_1000ms_exponential_backoff_and_exhausts_cleanly_after_3_attempts()
    {
        let mut sup = SessionSupervisor::default();
        sup.on_session_connected();

        let d1 = sup.on_unexpected_disconnect(10, sample_target());
        let HealDecision::ScheduleAttempt {
            heal_gen,
            session_gen,
            attempt,
            delay,
        } = d1
        else {
            panic!("expected ScheduleAttempt #1, got {d1:?}");
        };
        assert_eq!(session_gen, 10);
        assert_eq!(attempt, 1);
        assert_eq!(delay, Duration::from_millis(200));
        assert!(sup.is_healing());
        assert_eq!(sup.current_attempt(), Some((1, 3)));

        // Duplicate disconnect for same session_gen is deduplicated
        assert_eq!(
            sup.on_unexpected_disconnect(10, sample_target()),
            HealDecision::IgnoreStale
        );

        let d2 = sup.on_attempt_failed(heal_gen, 10, "pid exited".into());
        assert_eq!(
            d2,
            HealDecision::ScheduleAttempt {
                heal_gen,
                session_gen: 10,
                attempt: 2,
                delay: Duration::from_millis(500),
            }
        );

        let d3 = sup.on_attempt_failed(heal_gen, 10, "pid exited".into());
        assert_eq!(
            d3,
            HealDecision::ScheduleAttempt {
                heal_gen,
                session_gen: 10,
                attempt: 3,
                delay: Duration::from_millis(1000),
            }
        );

        let d4 = sup.on_attempt_failed(heal_gen, 10, "target absent".into());
        assert_eq!(
            d4,
            HealDecision::Exhausted {
                disconnect_reason: "unexpected EOF".into(),
                last_error: "target absent".into(),
            }
        );
        assert!(!sup.is_healing());
        assert_eq!(sup.current_attempt(), None);
    }

    #[test]
    fn user_initiated_disconnect_cancels_in_flight_healing_and_blocks_subsequent_auto_heal() {
        let mut sup = SessionSupervisor::default();
        sup.on_session_connected();

        let HealDecision::ScheduleAttempt { heal_gen, .. } =
            sup.on_unexpected_disconnect(5, sample_target())
        else {
            panic!("expected attempt 1");
        };
        assert!(sup.is_attempt_current(heal_gen, 5));

        // User clicks "← 切换 App" or switches process
        sup.mark_user_cancelled();
        assert!(!sup.is_healing());
        assert!(!sup.is_attempt_current(heal_gen, 5));
        assert_eq!(sup.on_attempt_succeeded(heal_gen, 5), None);
        assert_eq!(
            sup.on_attempt_failed(heal_gen, 5, "err".into()),
            HealDecision::IgnoreStale
        );
        // Late disconnect event from the cancelled socket must not trigger auto-heal
        assert_eq!(
            sup.on_unexpected_disconnect(6, sample_target()),
            HealDecision::IgnoreStale
        );
    }

    #[test]
    fn stale_session_gen_is_rejected_while_matching_attempt_records_success() {
        let mut sup = SessionSupervisor::default();
        sup.on_session_connected();

        let HealDecision::ScheduleAttempt { heal_gen, .. } =
            sup.on_unexpected_disconnect(20, sample_target())
        else {
            panic!("expected attempt 1");
        };

        // Stale session_gen (e.g. user manually clicked Reconnect incrementing session_gen to 21)
        assert!(!sup.is_attempt_current(heal_gen, 21));
        assert_eq!(sup.on_attempt_succeeded(heal_gen, 21), None);
        assert_eq!(
            sup.on_attempt_failed(heal_gen, 21, "late".into()),
            HealDecision::IgnoreStale
        );

        // Current session_gen succeeds cleanly
        let (attempt, _elapsed_ms) = sup.on_attempt_succeeded(heal_gen, 20).unwrap();
        assert_eq!(attempt, 1);
        assert!(!sup.is_healing());
        assert!(sup.last_heal_duration_ms().is_some());
    }
}
