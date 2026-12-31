use super::{AppScreen, BusyOp, InspectorApp, StatusLevel};
use gpui::{Context, Window};
use inspector_adb::{
    LogLevel, connect_wireless_device, list_devices, list_processes, restart_adb_server,
    validate_wireless_endpoint,
};
use std::sync::Arc;

impl InspectorApp {
    /// Connects to a wireless ADB endpoint (`host:port`) in the background and refreshes devices.
    pub fn connect_wireless_adb(&mut self, cx: &mut Context<Self>) {
        if self.wireless_connecting {
            return;
        }
        let raw = self.wireless_connect_input.read(cx).value().to_string();
        let endpoint = match validate_wireless_endpoint(&raw) {
            Ok(ep) => ep,
            Err(msg) => {
                self.set_status(StatusLevel::Warn, msg);
                cx.notify();
                return;
            }
        };

        self.wireless_connecting = true;
        self.set_status(
            StatusLevel::Info,
            format!("正在连接无线设备 {endpoint} ..."),
        );
        cx.notify();

        let ep_bg = endpoint.clone();
        let task = cx
            .background_executor()
            .spawn(async move { connect_wireless_device(&ep_bg) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.wireless_connecting = false;
                match res {
                    Ok(out) => {
                        this.push_adb_log(
                            LogLevel::Info,
                            "ADB",
                            format!("无线连接成功 ({endpoint}): {out}"),
                        );
                        this.set_status(StatusLevel::Success, format!("无线连接成功：{out}"));
                        this.refresh_devices(cx);
                    }
                    Err(e) => {
                        this.push_adb_log(
                            LogLevel::Error,
                            "ADB",
                            format!("无线连接失败 ({endpoint}): {e}"),
                        );
                        this.set_status(StatusLevel::Error, format!("无线连接失败：{e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Restarts the local ADB server (`kill-server` + `start-server`) without blocking UI.
    pub fn restart_adb_service(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adb_restarting {
            return;
        }
        self.adb_restarting = true;
        self.set_status(StatusLevel::Info, "正在重启 ADB 服务...");
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { restart_adb_server() });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adb_restarting = false;
                match res {
                    Ok(_) => {
                        this.push_adb_log(LogLevel::Info, "ADB", "ADB 服务已重启");
                        this.set_status(StatusLevel::Success, "ADB 服务已重启，正在重新检测...");
                        if this.screen == AppScreen::SetupGuide {
                            this.run_adb_health_check(window, cx, this.adb_gate_blocked);
                        } else {
                            this.refresh_devices(cx);
                        }
                    }
                    Err(e) => {
                        this.push_adb_log(
                            LogLevel::Error,
                            "ADB",
                            format!("重启 ADB 服务失败: {e}"),
                        );
                        this.set_status(StatusLevel::Error, format!("重启 ADB 服务失败：{e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Refreshes the target device's running process list in the background when opening the
    /// workspace process-switcher popover without interrupting active inspection.
    pub fn refresh_workspace_processes(&mut self, cx: &mut Context<Self>) {
        let Some(serial) = self.active_device_serial() else {
            return;
        };
        let active_pkg = self.active_package_name();
        let active_pid = self.snapshot.as_ref().map(|s| s.pid);
        let task = cx
            .background_executor()
            .spawn(async move { list_processes(&serial) });
        cx.spawn(async move |this, cx| {
            if let Ok(procs) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.all_processes = procs;
                    let filtered: Vec<_> = this
                        .all_processes
                        .iter()
                        .filter(|p| {
                            this.show_release_apps
                                || p.debuggable
                                || active_pkg.as_deref() == Some(p.package_name.as_str())
                        })
                        .cloned()
                        .collect();
                    this.processes = filtered;
                    this.selected_process_idx = active_pid
                        .and_then(|pid| this.processes.iter().position(|p| p.pid == pid))
                        .or_else(|| {
                            active_pkg.as_deref().and_then(|pkg| {
                                this.processes.iter().position(|p| p.package_name == pkg)
                            })
                        });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Checks whether the currently attached device is still online after a USB/ADB hotplug event;
    /// proactively marks the Workspace session disconnected (critical for ReadOnlyFallback mode).
    pub(crate) fn verify_workspace_device_online(&mut self, cx: &mut Context<Self>) {
        if self.screen != AppScreen::Workspace || self.session.is_none() {
            return;
        }
        let Some(target_serial) = self
            .selected_device_idx
            .and_then(|i| self.devices.get(i))
            .map(|d| d.serial.clone())
        else {
            return;
        };
        let epoch = self.session_gen;
        let task = cx
            .background_executor()
            .spawn(async move { list_devices() });
        cx.spawn(async move |this, cx| {
            if let Ok(devs) = task.await {
                let _ = this.update(cx, |this, cx| {
                    let online_idx = devs
                        .iter()
                        .position(|d| d.serial == target_serial && d.is_online());
                    this.devices = devs;
                    if let Some(idx) = online_idx {
                        this.selected_device_idx = Some(idx);
                        return;
                    }
                    this.selected_device_idx = this
                        .devices
                        .iter()
                        .position(|d| d.serial == target_serial);
                    if this.session_gen != epoch
                        || this.screen != AppScreen::Workspace
                        || this.session.is_none()
                    {
                        return;
                    }
                    this.session_gen = this.session_gen.wrapping_add(1);
                    this.busy_op = BusyOp::Idle;
                    this.event_rx = None;
                    this.set_active_session(None, cx);
                    this.dirty_edits = false;
                    Arc::make_mut(&mut this.dirty_nodes).clear();
                    this.edit_diffs.clear();
                    this.edit_diff_seqs.clear();
                    this.show_diff_drawer = false;
                    this.pending_refresh = None;
                    this.push_adb_log(
                        LogLevel::Error,
                        "Session",
                        format!("设备 {target_serial} 已断开或离线，会话已中止"),
                    );
                    this.set_status(
                        StatusLevel::Error,
                        format!("设备 {target_serial} 已拔出或离线，连接已断开（重连设备后可点击「重新附着 ↻」）"),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
