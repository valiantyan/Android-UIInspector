use super::events::make_wake_callback;
use super::snapshot::fetch_snapshot_with_selected_props;
use super::{AppScreen, BusyOp, InspectorApp, PanelMask, PendingRefresh, StatusLevel};
use gpui::{Context, Window};
use inspector_adb::{InspectorSession, LogLevel, list_processes};
use std::sync::Arc;

impl InspectorApp {
    pub(crate) fn set_active_session(
        &mut self,
        session: Option<Arc<InspectorSession>>,
        cx: &mut Context<Self>,
    ) {
        self.session.session = session.clone();
        if cx.has_global::<crate::ActiveSessionGlobal>() {
            cx.global_mut::<crate::ActiveSessionGlobal>().0 = session;
        }
    }

    pub(super) fn clear_workspace_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session.supervisor.mark_user_cancelled();
        self.session.session_gen = self.session.session_gen.wrapping_add(1);
        self.session.busy_op = BusyOp::Idle;
        self.set_active_session(None, cx);
        self.event_rx = None;
        self.snapshot.snapshot = None;
        self.snapshot.in_flight_prop_req_id = None;
        self.snapshot.cached_visible_rects = Arc::new(Vec::new());
        self.snapshot.snapshot_gen = self.snapshot.snapshot_gen.wrapping_add(1);
        self.snapshot.prop_cache.clear();
        self.snapshot.prop_fetch_gen = self.snapshot.prop_fetch_gen.wrapping_add(1);
        self.snapshot.cached_page_badges.clear();
        self.replace_screenshot_surface(None, window, cx);
        self.selection.selected_node_id = None;
        self.selection.active_prop_editor = None;
        self.selection.click_to_edit_slot.deactivate();
        self.canvas_hover.update(cx, |s, cx| {
            if s.hover_node_id.is_some() || s.picked_color_hex.is_some() || s.color_picker_active {
                s.hover_node_id = None;
                s.picked_color_hex = None;
                s.color_picker_active = false;
                cx.notify();
            }
        });
        self.selection.color_picker_active = false;
        self.selection.collapsed_nodes.clear();
        self.selection.collapsed_gen = self.selection.collapsed_gen.wrapping_add(1);
        self.edits.invalid_prop_keys.clear();
        self.edits.dirty_edits = false;
        Arc::make_mut(&mut self.edits.dirty_nodes).clear();
        self.edits.edit_diffs.clear();
        self.edits.edit_diff_seqs.clear();
        self.edits.pending_prop_values.clear();
        self.clear_all_optimistic_overlays(cx);
        self.edits.show_diff_drawer = false;
        self.selection.canvas_hit_menu = None;
        self.show_process_switcher = false;
        self.show_source_menu = false;
        self.show_ide_menu = false;
        self.show_readonly_reason_popover = false;
        self.session.pending_refresh = None;
        self.selection.pending_scroll_to_selected = false;
        self.selection.tree_search_debounce.clear();
        self.selection.tree_filter_text.clear();
        self.tree_search_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.reset_network_state(cx);
        self.refresh_source_root_validity(false, cx);
    }

    pub fn start_debugging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.session.selected_process_idx else {
            return;
        };
        self.connect_process(idx, window, cx);
    }

    /// Re-attaches to the last debugged package after an App restart / PID change without leaving Workspace.
    pub fn reconnect_last_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dev_idx) = self.session.selected_device_idx else {
            self.back_to_launcher(window, cx);
            return;
        };
        let Some(device) = self.session.devices.get(dev_idx).cloned() else {
            self.back_to_launcher(window, cx);
            return;
        };
        let Some(target_pkg) = self.session.last_connected_pkg.clone() else {
            self.back_to_launcher(window, cx);
            return;
        };

        self.session.supervisor.mark_user_cancelled();
        self.session.session_gen = self.session.session_gen.wrapping_add(1);
        let epoch = self.session.session_gen;
        self.session.busy_op = BusyOp::Connecting;
        self.set_status(
            StatusLevel::Info,
            format!("正在重新查找并附着 {target_pkg} ..."),
        );
        self.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);

        let serial = device.serial.clone();
        let registry = self.device_registry.clone();
        let wake_cb = make_wake_callback(self.wake_tx.clone());
        let task = cx.background_executor().spawn(async move {
            let procs = match registry {
                Some(reg) => reg
                    .refresh_processes_now(&serial)
                    .or_else(|_| list_processes(&serial))?,
                None => list_processes(&serial)?,
            };
            let proc = procs
                .into_iter()
                .find(|p| p.debuggable && p.package_name == target_pkg)
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("未找到运行中的 {target_pkg}（请先在手机端启动该 Debug App）"),
                    )
                })?;
            let (session, rx) =
                InspectorSession::connect_auto_with_wake(&device, &proc, Some(wake_cb))?;
            let prepared = fetch_snapshot_with_selected_props(&session, None)?;
            Ok::<_, std::io::Error>((proc, Arc::new(session), rx, prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                this.session.busy_op = BusyOp::Idle;
                match res {
                    Ok((proc, session, rx, prepared)) => {
                        let session_ref = session.clone();
                        this.session.supervisor.on_session_connected();
                        this.set_active_session(Some(session), cx);
                        this.sync_auto_refresh_to_session(cx);
                        this.event_rx = Some(rx);
                        this.reset_network_state(cx);
                        this.sync_network_history_from_session(cx);
                        if let Some(pos) = this
                            .session
                            .processes
                            .iter()
                            .position(|p| p.package_name == proc.package_name)
                        {
                            this.session.processes[pos] = proc;
                            this.session.selected_process_idx = Some(pos);
                        } else {
                            this.session.processes.push(proc);
                            this.session.selected_process_idx =
                                Some(this.session.processes.len() - 1);
                        }
                        this.apply_prepared_snapshot(prepared, window, cx);
                        this.apply_connected_status(&session_ref, true);
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "Session", format!("重新连接失败: {e}"));
                        this.set_status(StatusLevel::Error, format!("重新连接失败: {e}"));
                    }
                }
                this.notify_panels(PanelMask::ALL, cx);
            });
        })
        .detach();
    }

    pub fn back_to_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session.screen = AppScreen::Launcher;
        self.session.busy_op = BusyOp::Idle;
        self.clear_workspace_session(window, cx);
        self.root_focus_handle.focus(window, cx);
        self.notify_panels(PanelMask::ALL, cx);
        if let Some(dev_idx) = self.session.selected_device_idx
            && let Some(dev) = self.session.devices.get(dev_idx)
            && dev.is_online()
        {
            let serial = dev.serial.clone();
            self.refresh_processes_for(serial, cx);
            return;
        }
        self.refresh_devices(cx);
    }

    pub fn connect_process(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dev_idx) = self.session.selected_device_idx else {
            return;
        };
        let Some(device) = self.session.devices.get(dev_idx).cloned() else {
            return;
        };
        if !device.is_online() {
            return;
        }
        let Some(proc) = self.session.processes.get(idx).cloned() else {
            return;
        };

        self.session.supervisor.mark_user_cancelled();
        self.session.selected_process_idx = Some(idx);
        self.session.last_connected_pkg = Some(proc.package_name.clone());
        self.session.session_gen = self.session.session_gen.wrapping_add(1);
        let epoch = self.session.session_gen;
        self.session.busy_op = BusyOp::Connecting;
        self.edits.dirty_edits = false;
        Arc::make_mut(&mut self.edits.dirty_nodes).clear();
        self.edits.edit_diffs.clear();
        self.edits.edit_diff_seqs.clear();
        self.edits.pending_prop_values.clear();
        self.clear_all_optimistic_overlays(cx);
        self.edits.show_diff_drawer = false;
        self.close_popovers();
        let conn_msg = if proc.debuggable {
            format!("正在为 {} 自动挂载零配置探针...", proc.package_name)
        } else {
            format!("正在以纯 ADB 只读模式连接 {}...", proc.package_name)
        };
        self.set_status(StatusLevel::Info, conn_msg);
        self.notify_panels(
            PanelMask::SHELL | PanelMask::TOOLBAR | PanelMask::STATUS,
            cx,
        );

        let dev_serial = device.serial.clone();
        let wake_cb = make_wake_callback(self.wake_tx.clone());
        let task = cx.background_executor().spawn(async move {
            let (session, rx) =
                InspectorSession::connect_auto_with_wake(&device, &proc, Some(wake_cb))?;
            let snap_res = fetch_snapshot_with_selected_props(&session, None);
            Ok::<_, std::io::Error>((Arc::new(session), rx, snap_res))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                this.session.busy_op = BusyOp::Idle;
                match res {
                    Ok((session, rx, snap_res)) => {
                        let session_ref = session.clone();
                        match snap_res {
                            Ok(prepared) => {
                                this.session.supervisor.on_session_connected();
                                this.set_active_session(Some(session), cx);
                                this.sync_auto_refresh_to_session(cx);
                                this.event_rx = Some(rx);
                                this.reset_network_state(cx);
                                this.sync_network_history_from_session(cx);
                                this.config.source_config.last_device_serial = Some(dev_serial);
                                this.config.source_config.last_package_name =
                                    Some(prepared.snapshot.package_name().to_string());
                                this.save_source_config(cx);
                                this.apply_prepared_snapshot(prepared, window, cx);
                                this.session.screen = AppScreen::Workspace;
                                this.root_focus_handle.focus(window, cx);
                                if let Some(root) = this.current_project_root() {
                                    this.prewarm_source_index(root, cx);
                                }
                                this.apply_connected_status(&session_ref, false);
                            }
                            Err(e) => {
                                drop(session);
                                this.push_adb_log(
                                    LogLevel::Error,
                                    "Snapshot",
                                    format!("抓取页面快照失败: {e}"),
                                );
                                this.set_status(
                                    StatusLevel::Error,
                                    format!("已连接但抓取页面快照失败: {e}"),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "ADB", format!("连接目标进程失败: {e}"));
                        this.set_status(StatusLevel::Error, format!("连接目标进程失败: {e}"));
                    }
                }
                this.notify_panels(PanelMask::ALL, cx);
            });
        })
        .detach();
    }

    pub fn refresh_snapshot(
        &mut self,
        reason: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.session.clone() else {
            self.set_status(
                StatusLevel::Warn,
                "当前未连接到目标进程，请点击「重新附着 ↻」或「切换 App」",
            );
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        if self.is_busy() {
            self.session.pending_refresh = Some(PendingRefresh::merge(
                self.session.pending_refresh.take(),
                reason,
            ));
            return;
        }
        let epoch = self.session.session_gen;
        self.session.busy_op = BusyOp::RefreshingSnapshot;
        self.session.pending_refresh = None;
        let is_auto = reason.is_some();
        let preserve_reuse = is_auto && self.status_log.status_text.starts_with("已复用");
        if !preserve_reuse {
            let sync_msg = match reason {
                Some(r) => format!("自动刷新中 ({r})..."),
                None => "正在同步手机页面与视图树...".into(),
            };
            self.set_status(StatusLevel::Info, sync_msg);
        }
        self.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);

        let preferred_node_id = self.selection.selected_node_id;
        let task = cx
            .background_executor()
            .spawn(async move { fetch_snapshot_with_selected_props(&session, preferred_node_id) });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                this.session.busy_op = BusyOp::Idle;
                match res {
                    Ok(prepared) => {
                        let win_count = prepared.snapshot.windows.len();
                        let had_pending_rx = prepared.screenshot_rx.is_some();
                        let had_unchanged = matches!(
                            prepared.immediate_update,
                            Some(inspector_adb::ScreenshotUpdate::Unchanged)
                        );
                        this.apply_prepared_snapshot(prepared, window, cx);
                        let missing_shot = !had_pending_rx
                            && !had_unchanged
                            && this.snapshot.screenshot.is_none();
                        if missing_shot {
                            this.set_status(
                                StatusLevel::Warn,
                                format!(
                                    "已同步 {win_count} 个窗口快照（当前页可能开启了 FLAG_SECURE，无截屏画面）"
                                ),
                            );
                        } else if !(is_auto && this.status_log.status_text.starts_with("已复用"))
                        {
                            this.set_status(
                                StatusLevel::Success,
                                format!("已同步 {win_count} 个窗口快照"),
                            );
                        }
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "Snapshot", format!("刷新快照失败: {e}"));
                        this.set_status(StatusLevel::Error, format!("刷新快照失败: {e}"));
                    }
                }
                if let Some(pending) = this.session.pending_refresh.take() {
                    match pending {
                        PendingRefresh::Manual => {
                            this.refresh_snapshot(None, window, cx);
                            return;
                        }
                        PendingRefresh::Auto(next_reason) if this.session.auto_refresh => {
                            this.refresh_snapshot(Some(next_reason), window, cx);
                            return;
                        }
                        PendingRefresh::Auto(_) => {}
                    }
                }
                this.notify_panels(PanelMask::ALL, cx);
            });
        })
        .detach();
    }
}
