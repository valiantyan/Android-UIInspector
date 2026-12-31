use super::{AppScreen, BusyOp, InspectorApp, PanelMask, StatusLevel};
use gpui::{Context, PathPromptOptions, Window};
use inspector_adb::{
    AdbHealthReport, LogLevel, ProcessInfo, check_adb_health, connect_wireless_device,
    list_devices, list_processes, restart_adb_server, set_custom_adb_path,
    validate_wireless_endpoint,
};
use std::sync::Arc;

impl InspectorApp {
    pub fn toggle_show_release_apps(&mut self, cx: &mut Context<Self>) {
        self.session.show_release_apps = !self.session.show_release_apps;
        self.apply_process_filter(cx);
        self.notify_panels(PanelMask::SHELL | PanelMask::TOOLBAR, cx);
    }

    pub(super) fn apply_process_filter(&mut self, cx: &mut Context<Self>) {
        let prev_pkg = self
            .session
            .selected_process_idx
            .and_then(|i| self.session.processes.get(i))
            .map(|p| p.package_name.clone())
            .or_else(|| self.session.last_connected_pkg.clone());
        let filtered: Vec<ProcessInfo> = self
            .session
            .all_processes
            .iter()
            .filter(|p| self.session.show_release_apps || p.debuggable)
            .cloned()
            .collect();
        self.session.processes = filtered;
        if self.session.processes.is_empty() {
            self.session.selected_process_idx = None;
            self.session.active_package_version =
                self.session.active_package_version.wrapping_add(1);
            self.notify_adb_signal(cx);
            self.notify_network_signal(cx);
            self.refresh_source_root_validity(false, cx);
        } else {
            let next_idx = prev_pkg
                .as_deref()
                .and_then(|pkg| {
                    self.session
                        .processes
                        .iter()
                        .position(|p| p.package_name == pkg)
                })
                .unwrap_or(0);
            self.select_launch_process(next_idx, cx);
        }
    }

    pub fn pick_adb_binary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 adb 可执行文件".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(adb_path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    set_custom_adb_path(Some(adb_path.clone()));
                    this.config.source_config.custom_adb_path = Some(adb_path);
                    this.save_source_config(cx);
                    this.run_adb_health_check(window, cx, true);
                });
            }
        })
        .detach();
    }

    pub fn clear_custom_adb_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        set_custom_adb_path(None);
        self.config.source_config.custom_adb_path = None;
        self.save_source_config(cx);
        self.run_adb_health_check(window, cx, self.session.adb_gate_blocked);
    }

    pub fn run_adb_health_check(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        auto_enter_launcher: bool,
    ) {
        self.session.adb_health_checking = true;
        self.set_status(StatusLevel::Info, "正在检查 ADB 运行环境...");
        self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);

        let task = cx
            .background_executor()
            .spawn(async move { check_adb_health() });
        cx.spawn(async move |this, cx| {
            let report = task.await;
            let _ = this.update(cx, |this, cx| {
                this.session.adb_health_checking = false;
                let ready = report.is_ready();
                if ready {
                    let was_blocked = this.session.adb_gate_blocked;
                    this.session.adb_gate_blocked = false;
                    this.session.last_scan_error = None;
                    let ver = report
                        .version_text
                        .clone()
                        .unwrap_or_else(|| "已就绪".into());
                    this.session.adb_health = Some(report);
                    if auto_enter_launcher || was_blocked {
                        this.session.screen = AppScreen::Launcher;
                        this.refresh_devices(cx);
                    } else {
                        this.set_status(StatusLevel::Success, format!("ADB 健康检查通过：{ver}"));
                    }
                } else {
                    let err_msg = report
                        .error
                        .clone()
                        .unwrap_or_else(|| "未检测到可用的 adb 或服务未响应".into());
                    this.session.adb_gate_blocked = true;
                    this.session.screen = AppScreen::SetupGuide;
                    this.session.adb_health = Some(report);
                    this.set_status(StatusLevel::Error, format!("ADB 环境检查未通过：{err_msg}"));
                }
                this.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
            });
        })
        .detach();
    }

    pub fn open_setup_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session.screen = AppScreen::SetupGuide;
        self.run_adb_health_check(window, cx, false);
    }

    pub fn close_setup_guide(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.session.adb_gate_blocked
            || !self
                .session
                .adb_health
                .as_ref()
                .is_some_and(AdbHealthReport::is_ready)
        {
            return;
        }
        self.session.screen = AppScreen::Launcher;
        if self.session.devices.is_empty() && !self.is_busy() {
            self.refresh_devices(cx);
        }
        self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.session.scan_gen = self.session.scan_gen.wrapping_add(1);
        let epoch = self.session.scan_gen;
        let prev_serial = self
            .session
            .selected_device_idx
            .and_then(|i| self.session.devices.get(i))
            .map(|d| d.serial.clone());

        self.session.busy_op = BusyOp::ScanningDevices;
        self.set_status(StatusLevel::Info, "正在扫描 ADB 设备...");
        self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);

        let task = cx
            .background_executor()
            .spawn(async move { list_devices() });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.scan_gen != epoch {
                    return;
                }
                this.session.busy_op = BusyOp::Idle;
                match res {
                    Ok(devs) => {
                        this.session.last_scan_error = None;
                        this.session.devices = devs;
                        this.session.devices_version =
                            this.session.devices_version.wrapping_add(1);
                        if this.session.devices.is_empty() {
                            this.session.selected_device_idx = None;
                            this.session.selected_process_idx = None;
                            this.session.all_processes.clear();
                            this.session.processes.clear();
                            this.stop_logcat();
                            this.set_status(
                                StatusLevel::Warn,
                                "未检测到在线 ADB 设备（请开启 USB 调试并连接设备）",
                            );
                        } else {
                            let idx = prev_serial
                                .as_deref()
                                .or(this.config.source_config.last_device_serial.as_deref())
                                .and_then(|s| {
                                    this.session
                                        .devices
                                        .iter()
                                        .position(|d| d.serial == s && d.is_online())
                                })
                                .or_else(|| {
                                    this.session.devices.iter().position(|d| d.is_online())
                                });
                            if let Some(online_idx) = idx {
                                this.session.selected_device_idx = Some(online_idx);
                                let serial = this.session.devices[online_idx].serial.clone();
                                this.start_logcat_for(&serial, cx);
                                this.set_status(
                                    StatusLevel::Info,
                                    format!(
                                        "已发现 {} 台设备，正在扫描可调试进程...",
                                        this.session.devices.len()
                                    ),
                                );
                                this.notify_adb_signal(cx);
                                this.refresh_processes_for(serial, cx);
                                return;
                            } else {
                                this.session.selected_device_idx = Some(0);
                                this.session.selected_process_idx = None;
                                this.session.all_processes.clear();
                                this.session.processes.clear();
                                this.stop_logcat();
                                let state = &this.session.devices[0].state;
                                let msg = if state == "unauthorized" {
                                    "检测到未授权设备：请在手机屏幕上点击「允许 USB 调试」后重新扫描"
                                        .into()
                                } else {
                                    format!(
                                        "设备处于 {state} 状态，请重新插拔数据线或执行 adb reconnect"
                                    )
                                };
                                this.set_status(StatusLevel::Warn, msg);
                            }
                        }
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        this.session.last_scan_error = Some(msg.clone());
                        this.session.devices.clear();
                        this.session.all_processes.clear();
                        this.session.processes.clear();
                        this.session.devices_version =
                            this.session.devices_version.wrapping_add(1);
                        this.push_adb_log(LogLevel::Error, "ADB", format!("扫描设备失败: {msg}"));
                        this.set_status(StatusLevel::Error, format!("ADB 扫描失败: {msg}"));
                    }
                }
                this.notify_adb_signal(cx);
                this.notify_panels(PanelMask::SHELL | PanelMask::TOOLBAR | PanelMask::STATUS, cx);
            });
        })
        .detach();
    }

    pub fn select_device(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.session.devices.len() {
            return;
        }
        self.session.selected_device_idx = Some(idx);
        self.session.selected_process_idx = None;
        self.session.devices_version = self.session.devices_version.wrapping_add(1);
        self.clear_workspace_session(window, cx);
        if !self.session.devices[idx].is_online() {
            self.session.processes.clear();
            self.stop_logcat();
            let msg = if self.session.devices[idx].state == "unauthorized" {
                "该设备尚未授权：请在手机端点击「允许 USB 调试」后重新扫描".into()
            } else {
                format!("设备当前不可用 ({})", self.session.devices[idx].state)
            };
            self.set_status(StatusLevel::Warn, msg);
            self.notify_adb_signal(cx);
            self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
            return;
        }
        let serial = self.session.devices[idx].serial.clone();
        self.notify_adb_signal(cx);
        self.start_logcat_for(&serial, cx);
        self.refresh_processes_for(serial, cx);
    }

    pub fn refresh_processes_for(&mut self, serial: String, cx: &mut Context<Self>) {
        self.session.scan_gen = self.session.scan_gen.wrapping_add(1);
        let epoch = self.session.scan_gen;

        self.session.busy_op = BusyOp::ScanningProcesses;
        self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);

        let task = cx
            .background_executor()
            .spawn(async move { list_processes(&serial) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.scan_gen != epoch {
                    return;
                }
                this.session.busy_op = BusyOp::Idle;
                match res {
                    Ok(procs) => {
                        this.session.all_processes = procs;
                        this.apply_process_filter(cx);
                        let count = this.session.processes.len();
                        if count == 0 {
                            let release_cnt = this
                                .session
                                .all_processes
                                .iter()
                                .filter(|p| !p.debuggable)
                                .count();
                            let msg = if release_cnt > 0 && !this.session.show_release_apps {
                                format!(
                                    "未发现运行中的 Debug 包（检测到 {release_cnt} 个 Release 应用，可展开只读检视）"
                                )
                            } else {
                                "未发现运行中的 Debug 包 App（已自动过滤 Release 与系统应用）"
                                    .into()
                            };
                            this.set_status(StatusLevel::Warn, msg);
                        } else {
                            this.set_status(
                                StatusLevel::Success,
                                format!(
                                    "已发现 {count} 个可调试 Debug App，双击应用或按 Enter 立即开始调试"
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "ADB", format!("获取进程列表失败: {e}"));
                        this.set_status(StatusLevel::Error, format!("获取进程列表失败: {e}"));
                    }
                }
                this.notify_panels(PanelMask::SHELL | PanelMask::TOOLBAR | PanelMask::STATUS, cx);
            });
        })
        .detach();
    }

    pub fn select_launch_process(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.session.processes.len() {
            return;
        }
        self.session.selected_process_idx = Some(idx);
        self.session.active_package_version = self.session.active_package_version.wrapping_add(1);
        self.notify_adb_signal(cx);
        self.notify_network_signal(cx);
        self.refresh_source_root_validity(false, cx);
        self.notify_panels(PanelMask::SHELL, cx);
    }

    /// Connects to a wireless ADB endpoint (`host:port`) in the background and refreshes devices.
    pub fn connect_wireless_adb(&mut self, cx: &mut Context<Self>) {
        if self.session.wireless_connecting {
            return;
        }
        let raw = self.wireless_connect_input.read(cx).value().to_string();
        let endpoint = match validate_wireless_endpoint(&raw) {
            Ok(ep) => ep,
            Err(msg) => {
                self.set_status(StatusLevel::Warn, msg);
                self.notify_panels(PanelMask::STATUS, cx);
                return;
            }
        };

        self.session.wireless_connecting = true;
        self.set_status(
            StatusLevel::Info,
            format!("正在连接无线设备 {endpoint} ..."),
        );
        self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);

        let ep_bg = endpoint.clone();
        let task = cx
            .background_executor()
            .spawn(async move { connect_wireless_device(&ep_bg) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.session.wireless_connecting = false;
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
                this.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
            });
        })
        .detach();
    }

    /// Restarts the local ADB server (`kill-server` + `start-server`) without blocking UI.
    pub fn restart_adb_service(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.adb_restarting {
            return;
        }
        self.session.adb_restarting = true;
        self.set_status(StatusLevel::Info, "正在重启 ADB 服务...");
        self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);

        let task = cx
            .background_executor()
            .spawn(async move { restart_adb_server() });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.session.adb_restarting = false;
                match res {
                    Ok(_) => {
                        this.push_adb_log(LogLevel::Info, "ADB", "ADB 服务已重启");
                        this.set_status(StatusLevel::Success, "ADB 服务已重启，正在重新检测...");
                        if this.session.screen == AppScreen::SetupGuide {
                            this.run_adb_health_check(window, cx, this.session.adb_gate_blocked);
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
                this.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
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
        let active_pid = self.snapshot.snapshot.as_ref().map(|s| s.pid);
        let task = cx
            .background_executor()
            .spawn(async move { list_processes(&serial) });
        cx.spawn(async move |this, cx| {
            if let Ok(procs) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.session.all_processes = procs;
                    let filtered: Vec<_> = this
                        .session
                        .all_processes
                        .iter()
                        .filter(|p| {
                            this.session.show_release_apps
                                || p.debuggable
                                || active_pkg.as_deref() == Some(p.package_name.as_str())
                        })
                        .cloned()
                        .collect();
                    this.session.processes = filtered;
                    this.session.selected_process_idx = active_pid
                        .and_then(|pid| this.session.processes.iter().position(|p| p.pid == pid))
                        .or_else(|| {
                            active_pkg.as_deref().and_then(|pkg| {
                                this.session
                                    .processes
                                    .iter()
                                    .position(|p| p.package_name == pkg)
                            })
                        });
                    this.notify_panels(PanelMask::TOOLBAR, cx);
                });
            }
        })
        .detach();
    }

    /// Checks whether the currently attached device is still online after a USB/ADB hotplug event;
    /// proactively marks the Workspace session disconnected (critical for ReadOnlyFallback mode).
    pub(crate) fn verify_workspace_device_online(&mut self, cx: &mut Context<Self>) {
        if self.session.screen != AppScreen::Workspace || self.session.session.is_none() {
            return;
        }
        let Some(target_serial) = self
            .session
            .selected_device_idx
            .and_then(|i| self.session.devices.get(i))
            .map(|d| d.serial.clone())
        else {
            return;
        };
        let epoch = self.session.session_gen;
        let task = cx
            .background_executor()
            .spawn(async move { list_devices() });
        cx.spawn(async move |this, cx| {
            if let Ok(devs) = task.await {
                let _ = this.update(cx, |this, cx| {
                    let online_idx = devs
                        .iter()
                        .position(|d| d.serial == target_serial && d.is_online());
                    this.session.devices = devs;
                    this.session.devices_version = this.session.devices_version.wrapping_add(1);
                    this.notify_adb_signal(cx);
                    if let Some(idx) = online_idx {
                        this.session.selected_device_idx = Some(idx);
                        return;
                    }
                    this.session.selected_device_idx = this
                        .session
                        .devices
                        .iter()
                        .position(|d| d.serial == target_serial);
                    if this.session.session_gen != epoch
                        || this.session.screen != AppScreen::Workspace
                        || this.session.session.is_none()
                    {
                        return;
                    }
                    this.session.session_gen = this.session.session_gen.wrapping_add(1);
                    this.session.busy_op = BusyOp::Idle;
                    this.event_rx = None;
                    this.set_active_session(None, cx);
                    this.edits.dirty_edits = false;
                    Arc::make_mut(&mut this.edits.dirty_nodes).clear();
                    this.edits.edit_diffs.clear();
                    this.edits.edit_diff_seqs.clear();
                    this.edits.pending_prop_values.clear();
                    this.edits.show_diff_drawer = false;
                    this.session.pending_refresh = None;
                    this.push_adb_log(
                        LogLevel::Error,
                        "Session",
                        format!("设备 {target_serial} 已断开或离线，会话已中止"),
                    );
                    this.set_status(
                        StatusLevel::Error,
                        format!(
                            "设备 {target_serial} 已拔出或离线，连接已断开（重连设备后可点击「重新附着 ↻」）"
                        ),
                    );
                    this.notify_network_signal(cx);
                    this.notify_panels(PanelMask::ALL, cx);
                });
            }
        })
        .detach();
    }
}
