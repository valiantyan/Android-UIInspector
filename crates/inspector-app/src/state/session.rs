use super::{AppScreen, InspectorApp};
use gpui::{Context, Image, ImageFormat, Window};
use inspector_adb::{
    ConnectionMode, InspectorSession, LogLevel, ProcessInfo, list_devices, list_processes,
};
use inspector_protocol::{Snapshot, UiNode};
use std::sync::{Arc, Mutex};

impl InspectorApp {
    pub fn refresh_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        self.status_text = "正在扫描 ADB 设备...".to_string();
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { list_devices() });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(devs) => {
                        this.devices = devs;
                        if this.devices.is_empty() {
                            this.selected_device_idx = None;
                            this.processes.clear();
                            this.status_text =
                                "未检测到在线 ADB 设备（请开启 USB 调试并连接设备）".into();
                        } else {
                            let idx = this
                                .selected_device_idx
                                .filter(|&i| i < this.devices.len())
                                .unwrap_or(0);
                            this.selected_device_idx = Some(idx);
                            let serial = this.devices[idx].serial.clone();
                            this.start_logcat_for(&serial);
                            this.status_text = format!(
                                "已发现 {} 台设备，正在扫描可调试进程...",
                                this.devices.len()
                            );
                            this.refresh_processes_for(serial, window, cx);
                        }
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "ADB", format!("扫描设备失败: {e}"));
                        this.status_text = format!("ADB 扫描失败: {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_device(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.devices.len() {
            return;
        }
        self.selected_device_idx = Some(idx);
        self.selected_process_idx = None;
        self.session = None;
        self.connection_mode = None;
        self.event_rx = None;
        let serial = self.devices[idx].serial.clone();
        self.start_logcat_for(&serial);
        self.refresh_processes_for(serial, window, cx);
    }

    pub fn refresh_processes_for(
        &mut self,
        serial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { list_processes(&serial) });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(procs) => {
                        // Only show debuggable (JDWP active) apps; exclude release & system apps
                        let debug_procs: Vec<ProcessInfo> =
                            procs.into_iter().filter(|p| p.debuggable).collect();
                        let count = debug_procs.len();
                        this.processes = debug_procs;
                        if count == 0 {
                            this.selected_process_idx = None;
                            this.status_text =
                                "未发现运行中的 Debug 包 App（已自动过滤 Release 与系统应用）"
                                    .into();
                        } else {
                            let next_idx = this
                                .selected_process_idx
                                .filter(|&i| i < count)
                                .unwrap_or(0);
                            this.select_launch_process(next_idx, window, cx);
                            this.status_text = format!(
                                "已发现 {count} 个可调试 Debug App，确认源码目录后点击「开始调试」"
                            );
                        }
                    }
                    Err(e) => {
                        this.status_text = format!("获取进程列表失败: {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_launch_process(
        &mut self,
        idx: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if idx >= self.processes.len() {
            return;
        }
        self.selected_process_idx = Some(idx);
        cx.notify();
    }

    pub fn start_debugging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.selected_process_idx else {
            return;
        };
        self.connect_process(idx, window, cx);
    }

    pub fn back_to_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = AppScreen::Launcher;
        self.session = None;
        self.connection_mode = None;
        self.event_rx = None;
        self.snapshot = None;
        self.screenshot_image = None;
        self.selected_node_id = None;
        self.dirty_edits = false;
        self.pending_refresh_reason = None;
        if let Some(dev_idx) = self.selected_device_idx
            && let Some(dev) = self.devices.get(dev_idx)
        {
            let serial = dev.serial.clone();
            self.refresh_processes_for(serial, window, cx);
            return;
        }
        self.refresh_devices(window, cx);
    }

    pub fn connect_process(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dev_idx) = self.selected_device_idx else {
            return;
        };
        let Some(device) = self.devices.get(dev_idx).cloned() else {
            return;
        };
        let Some(proc) = self.processes.get(idx).cloned() else {
            return;
        };

        self.selected_process_idx = Some(idx);
        self.busy = true;
        self.dirty_edits = false;
        self.status_text = if proc.debuggable {
            format!("正在为 {} 自动挂载零配置探针...", proc.package_name)
        } else {
            format!("正在以纯 ADB 只读模式连接 {}...", proc.package_name)
        };
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let (session, rx) = InspectorSession::connect_auto(&device, &proc)?;
            let snap_res = session.fetch_snapshot();
            Ok::<_, std::io::Error>((Arc::new(session), rx, snap_res))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok((session, rx, snap_res)) => {
                        this.connection_mode = Some(session.mode().clone());
                        this.session = Some(session);
                        this.event_rx = Some(Arc::new(Mutex::new(rx)));
                        match snap_res {
                            Ok((snap, png)) => {
                                this.apply_snapshot(snap, png, window, cx);
                                this.screen = AppScreen::Workspace;
                                let mode = this.connection_mode.clone();
                                this.status_text = match mode {
                                    Some(ConnectionMode::AgentAttached) => {
                                        "探针自动挂载成功 · 手机切页将自动刷新".into()
                                    }
                                    Some(ConnectionMode::ReadOnlyFallback { reason }) => {
                                        this.push_adb_log(LogLevel::Warn, "Attach", reason.clone());
                                        reason
                                    }
                                    None => "已连接".into(),
                                };
                            }
                            Err(e) => {
                                this.push_adb_log(
                                    LogLevel::Error,
                                    "Snapshot",
                                    format!("抓取页面快照失败: {e}"),
                                );
                                this.status_text = format!("已连接但抓取页面快照失败: {e}");
                            }
                        }
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "ADB", format!("连接目标进程失败: {e}"));
                        this.status_text = format!("连接目标进程失败: {e}");
                    }
                }
                cx.notify();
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
        let Some(session) = self.session.clone() else {
            return;
        };
        if self.busy {
            // Queue latest page-change reason instead of dropping it while a fetch is in flight
            self.pending_refresh_reason = Some(reason.unwrap_or_else(|| "pending_sync".into()));
            return;
        }
        self.busy = true;
        self.pending_refresh_reason = None;
        if let Some(r) = reason {
            self.status_text = format!("自动刷新中 ({r})...");
        } else {
            self.status_text = "正在同步手机页面与视图树...".into();
        }
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { session.fetch_snapshot() });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok((snap, png)) => {
                        let win_count = snap.windows.len();
                        this.apply_snapshot(snap, png, window, cx);
                        this.status_text = format!("已同步 {win_count} 个窗口快照");
                    }
                    Err(e) => {
                        this.status_text = format!("刷新快照失败: {e}");
                    }
                }
                if let Some(next_reason) = this.pending_refresh_reason.take()
                    && this.auto_refresh
                {
                    this.refresh_snapshot(Some(next_reason), window, cx);
                    return;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_snapshot(
        &mut self,
        snap: Snapshot,
        png: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_windows = self.snapshot.as_ref().map(|s| s.windows.len()).unwrap_or(0);
        if !png.is_empty() {
            self.screenshot_image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)));
        }
        let new_top_window_opened = snap.windows.len() > prev_windows && prev_windows > 0;
        let still_exists = self
            .selected_node_id
            .is_some_and(|id| snap.find_node(id).is_some());
        if new_top_window_opened || !still_exists {
            self.selected_node_id = snap.windows.last().map(|w| w.root.node_id);
            self.pending_scroll_to_selected = true;
        }
        self.snapshot = Some(snap);
        self.rebuild_property_editors(window, cx);
    }

    pub fn select_node(&mut self, node_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        // Always expand ancestors and scroll selected node into view (even if clicked again on canvas)
        if let Some(snap) = &self.snapshot {
            for ancestor_id in snap.ancestor_ids(node_id) {
                self.collapsed_nodes.remove(&ancestor_id);
            }
        }
        self.pending_scroll_to_selected = true;
        if self.selected_node_id == Some(node_id) {
            cx.notify();
            return;
        }
        self.selected_node_id = Some(node_id);
        self.rebuild_property_editors(window, cx);
        cx.notify();
    }

    pub fn toggle_collapse(&mut self, node_id: u64, cx: &mut Context<Self>) {
        if !self.collapsed_nodes.remove(&node_id) {
            self.collapsed_nodes.insert(node_id);
        }
        cx.notify();
    }

    pub fn selected_node(&self) -> Option<&UiNode> {
        let id = self.selected_node_id?;
        self.snapshot.as_ref()?.find_node(id)
    }
}
