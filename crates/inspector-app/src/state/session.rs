use super::source::collect_page_badges;
use super::{AppScreen, BusyOp, InspectorApp, PendingRefresh, StatusLevel};
use gpui::{Context, Image, ImageFormat, PathPromptOptions, RenderImage, SvgRenderer, Window};
use inspector_adb::{
    AdbHealthReport, ConnectionMode, InspectorSession, LogLevel, ProcessInfo, check_adb_health,
    list_devices, list_processes, set_custom_adb_path,
};
use inspector_protocol::{Snapshot, SnapshotIndex, UiNode, WindowKind};
use std::sync::Arc;

pub(super) struct PreparedSnapshot {
    pub(super) snapshot: Snapshot,
    pub(super) index: SnapshotIndex,
    pub(super) visible_rects: Arc<Vec<inspector_protocol::Rect>>,
    pub(super) image: Option<Arc<RenderImage>>,
}

const MAX_OVERLAY_BOUNDS_RECTS: usize = 240;

fn collect_visible_rects_bounded(
    node: &UiNode,
    out: &mut Vec<inspector_protocol::Rect>,
    depth: usize,
) {
    if !node.visible || depth > 24 || out.len() >= MAX_OVERLAY_BOUNDS_RECTS {
        return;
    }
    if node.bounds.width() > 0 && node.bounds.height() > 0 {
        out.push(node.bounds);
    }
    for c in &node.children {
        collect_visible_rects_bounded(c, out, depth + 1);
    }
}

/// Fetches a lightweight skeleton snapshot (+ screenshot), builds `SnapshotIndex` and bounded
/// overlay rects once on the background thread, and guarantees properties are loaded for the
/// selected node in the same task.
pub(super) fn fetch_snapshot_with_selected_props(
    session: &InspectorSession,
    preferred_node_id: Option<u64>,
    svg_renderer: SvgRenderer,
) -> std::io::Result<PreparedSnapshot> {
    let (mut snap, png) = session.fetch_snapshot_for(preferred_node_id)?;
    let idx = SnapshotIndex::build(&snap);
    if !snap.read_only_mode {
        let top_win = snap
            .windows
            .iter()
            .rev()
            .find(|w| w.kind != WindowKind::Toast)
            .map(|w| w.root.node_id);
        let target_id = preferred_node_id
            .filter(|&id| idx.get_node(&snap, id).is_some())
            .or_else(|| pick_default_selected_node(&snap, top_win));
        if let Some(tid) = target_id
            && idx
                .get_node(&snap, tid)
                .is_some_and(|n| n.properties.is_empty())
            && let Ok(props) = session.fetch_node_properties(tid)
            && !props.is_empty()
        {
            idx.merge_node_properties(&mut snap, tid, props);
        }
    }
    let mut visible_rects = Vec::with_capacity(MAX_OVERLAY_BOUNDS_RECTS);
    for w in snap.windows.iter().rev() {
        collect_visible_rects_bounded(&w.root, &mut visible_rects, 0);
    }
    let image = decode_screenshot_image(png, svg_renderer);
    Ok(PreparedSnapshot {
        snapshot: snap,
        index: idx,
        visible_rects: Arc::new(visible_rects),
        image,
    })
}

pub(super) fn decode_screenshot_image(
    bytes: Vec<u8>,
    svg_renderer: SvgRenderer,
) -> Option<Arc<RenderImage>> {
    if bytes.is_empty() {
        return None;
    }
    let format = if bytes.starts_with(b"\xFF\xD8\xFF") {
        ImageFormat::Jpeg
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        ImageFormat::Webp
    } else {
        ImageFormat::Png
    };
    Image::from_bytes(format, bytes)
        .to_image_data(svg_renderer)
        .ok()
}

/// Picks a meaningful initial node instead of DecorView (preferring active Fragment root, then
/// first child under `@id/android:content`, falling back to the window root).
pub(super) fn pick_default_selected_node(
    snap: &Snapshot,
    top_win_root_id: Option<u64>,
) -> Option<u64> {
    let win = top_win_root_id
        .and_then(|id| snap.windows.iter().find(|w| w.root.node_id == id))
        .or_else(|| snap.windows.last())?;

    if let Some(frag_id) = find_first_concrete_fragment_node(&win.root) {
        return Some(frag_id);
    }
    if let Some(content) = find_android_content_node(&win.root) {
        if let Some(first_vis) = content.children.iter().find(|c| c.visible) {
            return Some(first_vis.node_id);
        }
        return Some(content.node_id);
    }
    Some(win.root.node_id)
}

fn find_first_concrete_fragment_node(node: &UiNode) -> Option<u64> {
    if !node.visible {
        return None;
    }
    for c in &node.children {
        if let Some(found) = find_first_concrete_fragment_node(c) {
            return Some(found);
        }
    }
    if let Some(frag) = &node.fragment_name {
        let short = frag.rsplit('.').next().unwrap_or(frag);
        if !short.contains("NavHostFragment")
            && !short.contains("SupportRequestManagerFragment")
            && !short.contains("ReportFragment")
        {
            return Some(node.node_id);
        }
    }
    None
}

pub fn find_android_content_node(node: &UiNode) -> Option<&UiNode> {
    if node.res_id_name.as_deref() == Some("android:content") {
        return Some(node);
    }
    for c in &node.children {
        if let Some(found) = find_android_content_node(c) {
            return Some(found);
        }
    }
    None
}

impl InspectorApp {
    pub(super) fn replace_screenshot_image(
        &mut self,
        next: Option<Arc<RenderImage>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.screenshot_image.take() {
            cx.drop_image(old, Some(window));
        }
        self.screenshot_image = next;
    }

    pub(super) fn set_active_session(
        &mut self,
        session: Option<Arc<InspectorSession>>,
        cx: &mut Context<Self>,
    ) {
        self.session = session.clone();
        if cx.has_global::<crate::ActiveSessionGlobal>() {
            cx.global_mut::<crate::ActiveSessionGlobal>().0 = session;
        }
    }

    pub fn toggle_show_release_apps(&mut self, cx: &mut Context<Self>) {
        self.show_release_apps = !self.show_release_apps;
        self.apply_process_filter(cx);
        cx.notify();
    }

    pub(super) fn apply_process_filter(&mut self, cx: &mut Context<Self>) {
        let prev_pkg = self
            .selected_process_idx
            .and_then(|i| self.processes.get(i))
            .map(|p| p.package_name.clone())
            .or_else(|| self.last_connected_pkg.clone());
        let filtered: Vec<ProcessInfo> = self
            .all_processes
            .iter()
            .filter(|p| self.show_release_apps || p.debuggable)
            .cloned()
            .collect();
        self.processes = filtered;
        if self.processes.is_empty() {
            self.selected_process_idx = None;
            self.refresh_source_root_validity(false, cx);
        } else {
            let next_idx = prev_pkg
                .as_deref()
                .and_then(|pkg| self.processes.iter().position(|p| p.package_name == pkg))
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
                    this.source_config.custom_adb_path = Some(adb_path);
                    this.save_source_config(cx);
                    this.run_adb_health_check(window, cx, true);
                });
            }
        })
        .detach();
    }

    pub fn clear_custom_adb_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        set_custom_adb_path(None);
        self.source_config.custom_adb_path = None;
        self.save_source_config(cx);
        self.run_adb_health_check(window, cx, self.adb_gate_blocked);
    }

    pub fn run_adb_health_check(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        auto_enter_launcher: bool,
    ) {
        self.adb_health_checking = true;
        self.set_status(StatusLevel::Info, "正在检查 ADB 运行环境...");
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { check_adb_health() });
        cx.spawn(async move |this, cx| {
            let report = task.await;
            let _ = this.update(cx, |this, cx| {
                this.adb_health_checking = false;
                let ready = report.is_ready();
                if ready {
                    let was_blocked = this.adb_gate_blocked;
                    this.adb_gate_blocked = false;
                    this.last_scan_error = None;
                    let ver = report
                        .version_text
                        .clone()
                        .unwrap_or_else(|| "已就绪".into());
                    this.adb_health = Some(report);
                    if auto_enter_launcher || was_blocked {
                        this.screen = AppScreen::Launcher;
                        this.refresh_devices(cx);
                    } else {
                        this.set_status(StatusLevel::Success, format!("ADB 健康检查通过：{ver}"));
                    }
                } else {
                    let err_msg = report
                        .error
                        .clone()
                        .unwrap_or_else(|| "未检测到可用的 adb 或服务未响应".into());
                    this.adb_gate_blocked = true;
                    this.screen = AppScreen::SetupGuide;
                    this.adb_health = Some(report);
                    this.set_status(StatusLevel::Error, format!("ADB 环境检查未通过：{err_msg}"));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_setup_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = AppScreen::SetupGuide;
        self.run_adb_health_check(window, cx, false);
    }

    pub fn close_setup_guide(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.adb_gate_blocked
            || !self
                .adb_health
                .as_ref()
                .is_some_and(AdbHealthReport::is_ready)
        {
            return;
        }
        self.screen = AppScreen::Launcher;
        if self.devices.is_empty() && !self.is_busy() {
            self.refresh_devices(cx);
        }
        cx.notify();
    }

    pub(super) fn clear_workspace_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session_gen = self.session_gen.wrapping_add(1);
        self.busy_op = BusyOp::Idle;
        self.set_active_session(None, cx);
        self.event_rx = None;
        self.snapshot = None;
        self.snapshot_index = None;
        self.cached_visible_rects = Arc::new(Vec::new());
        self.snapshot_gen = self.snapshot_gen.wrapping_add(1);
        self.prop_cache.clear();
        self.prop_fetch_gen = self.prop_fetch_gen.wrapping_add(1);
        self.cached_page_badges.clear();
        self.replace_screenshot_image(None, window, cx);
        self.selected_node_id = None;
        self.canvas_hover.update(cx, |s, cx| {
            if s.hover_node_id.is_some() || s.picked_color_hex.is_some() {
                s.hover_node_id = None;
                s.picked_color_hex = None;
                cx.notify();
            }
        });
        self.collapsed_nodes.clear();
        self.collapsed_gen = self.collapsed_gen.wrapping_add(1);
        self.prop_editors.clear();
        self.prop_editor_node_id = None;
        self.invalid_prop_keys.clear();
        self.dirty_edits = false;
        Arc::make_mut(&mut self.dirty_nodes).clear();
        self.edit_diffs.clear();
        self.edit_diff_seqs.clear();
        self.show_diff_drawer = false;
        self.canvas_hit_menu = None;
        self.show_process_switcher = false;
        self.show_source_menu = false;
        self.show_ide_menu = false;
        self.pending_refresh = None;
        self.pending_scroll_to_selected = false;
        self.tree_filter_text.clear();
        self.tree_search_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.reset_network_state(cx);
        self.refresh_source_root_validity(false, cx);
    }

    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.scan_gen = self.scan_gen.wrapping_add(1);
        let epoch = self.scan_gen;
        let prev_serial = self
            .selected_device_idx
            .and_then(|i| self.devices.get(i))
            .map(|d| d.serial.clone());

        self.busy_op = BusyOp::ScanningDevices;
        self.set_status(StatusLevel::Info, "正在扫描 ADB 设备...");
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { list_devices() });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.scan_gen != epoch {
                    return;
                }
                this.busy_op = BusyOp::Idle;
                match res {
                    Ok(devs) => {
                        this.last_scan_error = None;
                        this.devices = devs;
                        if this.devices.is_empty() {
                            this.selected_device_idx = None;
                            this.selected_process_idx = None;
                            this.all_processes.clear();
                            this.processes.clear();
                            this.stop_logcat();
                            this.set_status(
                                StatusLevel::Warn,
                                "未检测到在线 ADB 设备（请开启 USB 调试并连接设备）",
                            );
                        } else {
                            let idx = prev_serial
                                .as_deref()
                                .or(this.source_config.last_device_serial.as_deref())
                                .and_then(|s| {
                                    this.devices
                                        .iter()
                                        .position(|d| d.serial == s && d.is_online())
                                })
                                .or_else(|| this.devices.iter().position(|d| d.is_online()));
                            if let Some(online_idx) = idx {
                                this.selected_device_idx = Some(online_idx);
                                let serial = this.devices[online_idx].serial.clone();
                                this.start_logcat_for(&serial, cx);
                                this.set_status(
                                    StatusLevel::Info,
                                    format!(
                                        "已发现 {} 台设备，正在扫描可调试进程...",
                                        this.devices.len()
                                    ),
                                );
                                this.refresh_processes_for(serial, cx);
                            } else {
                                this.selected_device_idx = Some(0);
                                this.selected_process_idx = None;
                                this.all_processes.clear();
                                this.processes.clear();
                                this.stop_logcat();
                                let state = &this.devices[0].state;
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
                        this.last_scan_error = Some(msg.clone());
                        this.devices.clear();
                        this.all_processes.clear();
                        this.processes.clear();
                        this.push_adb_log(LogLevel::Error, "ADB", format!("扫描设备失败: {msg}"));
                        this.set_status(StatusLevel::Error, format!("ADB 扫描失败: {msg}"));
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
        self.clear_workspace_session(window, cx);
        if !self.devices[idx].is_online() {
            self.processes.clear();
            self.stop_logcat();
            let msg = if self.devices[idx].state == "unauthorized" {
                "该设备尚未授权：请在手机端点击「允许 USB 调试」后重新扫描".into()
            } else {
                format!("设备当前不可用 ({})", self.devices[idx].state)
            };
            self.set_status(StatusLevel::Warn, msg);
            cx.notify();
            return;
        }
        let serial = self.devices[idx].serial.clone();
        self.start_logcat_for(&serial, cx);
        self.refresh_processes_for(serial, cx);
    }

    pub fn refresh_processes_for(&mut self, serial: String, cx: &mut Context<Self>) {
        self.scan_gen = self.scan_gen.wrapping_add(1);
        let epoch = self.scan_gen;

        self.busy_op = BusyOp::ScanningProcesses;
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { list_processes(&serial) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.scan_gen != epoch {
                    return;
                }
                this.busy_op = BusyOp::Idle;
                match res {
                    Ok(procs) => {
                        this.all_processes = procs;
                        this.apply_process_filter(cx);
                        let count = this.processes.len();
                        if count == 0 {
                            let release_cnt = this
                                .all_processes
                                .iter()
                                .filter(|p| !p.debuggable)
                                .count();
                            let msg = if release_cnt > 0 && !this.show_release_apps {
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
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_launch_process(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.processes.len() {
            return;
        }
        self.selected_process_idx = Some(idx);
        self.refresh_source_root_validity(false, cx);
        cx.notify();
    }

    pub fn start_debugging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.selected_process_idx else {
            return;
        };
        self.connect_process(idx, window, cx);
    }

    /// Re-attaches to the last debugged package after an App restart / PID change without leaving Workspace.
    pub fn reconnect_last_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dev_idx) = self.selected_device_idx else {
            self.back_to_launcher(window, cx);
            return;
        };
        let Some(device) = self.devices.get(dev_idx).cloned() else {
            self.back_to_launcher(window, cx);
            return;
        };
        let Some(target_pkg) = self.last_connected_pkg.clone() else {
            self.back_to_launcher(window, cx);
            return;
        };

        self.session_gen = self.session_gen.wrapping_add(1);
        let epoch = self.session_gen;
        self.busy_op = BusyOp::Connecting;
        self.set_status(
            StatusLevel::Info,
            format!("正在重新查找并附着 {target_pkg} ..."),
        );
        cx.notify();

        let svg_renderer = cx.svg_renderer();
        let serial = device.serial.clone();
        let task = cx.background_executor().spawn(async move {
            let procs = list_processes(&serial)?;
            let proc = procs
                .into_iter()
                .find(|p| p.debuggable && p.package_name == target_pkg)
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("未找到运行中的 {target_pkg}（请先在手机端启动该 Debug App）"),
                    )
                })?;
            let (session, rx) = InspectorSession::connect_auto(&device, &proc)?;
            let prepared = fetch_snapshot_with_selected_props(&session, None, svg_renderer)?;
            Ok::<_, std::io::Error>((proc, Arc::new(session), rx, prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                this.busy_op = BusyOp::Idle;
                match res {
                    Ok((proc, session, rx, prepared)) => {
                        let session_ref = session.clone();
                        this.set_active_session(Some(session), cx);
                        this.sync_auto_refresh_to_session(cx);
                        this.install_session_event_rx(rx);
                        this.reset_network_state(cx);
                        this.sync_network_history_from_session(cx);
                        if let Some(pos) = this
                            .processes
                            .iter()
                            .position(|p| p.package_name == proc.package_name)
                        {
                            this.processes[pos] = proc;
                            this.selected_process_idx = Some(pos);
                        } else {
                            this.processes.push(proc);
                            this.selected_process_idx = Some(this.processes.len() - 1);
                        }
                        this.apply_prepared_snapshot(prepared, window, cx);
                        this.apply_connected_status(&session_ref, true);
                    }
                    Err(e) => {
                        this.push_adb_log(LogLevel::Error, "Session", format!("重新连接失败: {e}"));
                        this.set_status(StatusLevel::Error, format!("重新连接失败: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn back_to_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = AppScreen::Launcher;
        self.busy_op = BusyOp::Idle;
        self.clear_workspace_session(window, cx);
        self.root_focus_handle.focus(window, cx);
        if let Some(dev_idx) = self.selected_device_idx
            && let Some(dev) = self.devices.get(dev_idx)
            && dev.is_online()
        {
            let serial = dev.serial.clone();
            self.refresh_processes_for(serial, cx);
            return;
        }
        self.refresh_devices(cx);
    }

    pub fn connect_process(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dev_idx) = self.selected_device_idx else {
            return;
        };
        let Some(device) = self.devices.get(dev_idx).cloned() else {
            return;
        };
        if !device.is_online() {
            return;
        }
        let Some(proc) = self.processes.get(idx).cloned() else {
            return;
        };

        self.selected_process_idx = Some(idx);
        self.last_connected_pkg = Some(proc.package_name.clone());
        self.session_gen = self.session_gen.wrapping_add(1);
        let epoch = self.session_gen;
        self.busy_op = BusyOp::Connecting;
        self.dirty_edits = false;
        Arc::make_mut(&mut self.dirty_nodes).clear();
        self.edit_diffs.clear();
        self.edit_diff_seqs.clear();
        self.show_diff_drawer = false;
        self.canvas_hit_menu = None;
        self.show_process_switcher = false;
        self.show_source_menu = false;
        self.show_ide_menu = false;
        let conn_msg = if proc.debuggable {
            format!("正在为 {} 自动挂载零配置探针...", proc.package_name)
        } else {
            format!("正在以纯 ADB 只读模式连接 {}...", proc.package_name)
        };
        self.set_status(StatusLevel::Info, conn_msg);
        cx.notify();

        let dev_serial = device.serial.clone();
        let svg_renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            let (session, rx) = InspectorSession::connect_auto(&device, &proc)?;
            let snap_res = fetch_snapshot_with_selected_props(&session, None, svg_renderer);
            Ok::<_, std::io::Error>((Arc::new(session), rx, snap_res))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                this.busy_op = BusyOp::Idle;
                match res {
                    Ok((session, rx, snap_res)) => {
                        let session_ref = session.clone();
                        match snap_res {
                            Ok(prepared) => {
                                this.set_active_session(Some(session), cx);
                                this.sync_auto_refresh_to_session(cx);
                                this.install_session_event_rx(rx);
                                this.reset_network_state(cx);
                                this.sync_network_history_from_session(cx);
                                this.source_config.last_device_serial = Some(dev_serial);
                                this.source_config.last_package_name =
                                    Some(prepared.snapshot.package_name.clone());
                                this.save_source_config(cx);
                                this.apply_prepared_snapshot(prepared, window, cx);
                                this.screen = AppScreen::Workspace;
                                this.root_focus_handle.focus(window, cx);
                                if let Some(root) = this.current_project_root() {
                                    this.prewarm_source_index(root, cx);
                                }
                                this.apply_connected_status(&session_ref, false);
                            }
                            Err(e) => {
                                // Drop session immediately so failed initial snapshot never leaves zombie sockets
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
            self.set_status(
                StatusLevel::Warn,
                "当前未连接到目标进程，请点击「重新附着 ↻」或「切换 App」",
            );
            cx.notify();
            return;
        };
        if self.is_busy() {
            let next = match reason {
                None => PendingRefresh::Manual,
                Some(r) => match self.pending_refresh {
                    Some(PendingRefresh::Manual) => PendingRefresh::Manual,
                    _ => PendingRefresh::Auto(r),
                },
            };
            self.pending_refresh = Some(next);
            return;
        }
        let epoch = self.session_gen;
        self.busy_op = BusyOp::RefreshingSnapshot;
        self.pending_refresh = None;
        let sync_msg = match reason {
            Some(r) => format!("自动刷新中 ({r})..."),
            None => "正在同步手机页面与视图树...".into(),
        };
        self.set_status(StatusLevel::Info, sync_msg);
        cx.notify();

        let svg_renderer = cx.svg_renderer();
        let preferred_node_id = self.selected_node_id;
        let task = cx.background_executor().spawn(async move {
            fetch_snapshot_with_selected_props(&session, preferred_node_id, svg_renderer)
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                this.busy_op = BusyOp::Idle;
                match res {
                    Ok(prepared) => {
                        let win_count = prepared.snapshot.windows.len();
                        let missing_shot = prepared.image.is_none();
                        this.apply_prepared_snapshot(prepared, window, cx);
                        if missing_shot {
                            this.set_status(
                                StatusLevel::Warn,
                                format!(
                                    "已同步 {win_count} 个窗口快照（当前页可能开启了 FLAG_SECURE，无截屏画面）"
                                ),
                            );
                        } else {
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
                if let Some(pending) = this.pending_refresh.take() {
                    match pending {
                        PendingRefresh::Manual => {
                            this.refresh_snapshot(None, window, cx);
                            return;
                        }
                        PendingRefresh::Auto(next_reason) if this.auto_refresh => {
                            this.refresh_snapshot(Some(next_reason), window, cx);
                            return;
                        }
                        PendingRefresh::Auto(_) => {}
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_prepared_snapshot(
        &mut self,
        prepared: PreparedSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let PreparedSnapshot {
            snapshot: snap,
            index: idx,
            visible_rects,
            image: decoded_image,
        } = prepared;
        let prev_top_win = self.snapshot.as_ref().and_then(|s| {
            s.windows
                .iter()
                .rev()
                .find(|w| w.kind != WindowKind::Toast)
                .map(|w| w.root.node_id)
        });
        let next_top_win = snap
            .windows
            .iter()
            .rev()
            .find(|w| w.kind != WindowKind::Toast)
            .map(|w| w.root.node_id);

        if let Some(img) = decoded_image {
            self.replace_screenshot_image(Some(img), window, cx);
        } else if prev_top_win != next_top_win {
            self.replace_screenshot_image(None, window, cx);
        }

        let top_window_changed = prev_top_win.is_some() && next_top_win != prev_top_win;
        let still_exists = self
            .selected_node_id
            .is_some_and(|id| idx.get_node(&snap, id).is_some());
        if top_window_changed || !still_exists {
            self.selected_node_id = pick_default_selected_node(&snap, next_top_win);
            self.pending_scroll_to_selected = true;
        }
        let hover_stale = self
            .canvas_hover
            .read(cx)
            .hover_node_id
            .is_some_and(|hid| idx.get_node(&snap, hid).is_none());
        if hover_stale {
            self.canvas_hover.update(cx, |s, cx| {
                s.hover_node_id = None;
                cx.notify();
            });
        }
        self.cached_page_badges = collect_page_badges(&snap);
        if !snap.read_only_mode {
            // Device-side PropertyMutator.ORIGINALS is the single source of truth for live dirty state
            self.sync_dirty_from_snapshot(&snap);
        }
        self.prop_cache.clear();
        if let Some(sel) = self.selected_node_id
            && let Some(node) = idx.get_node(&snap, sel)
            && !node.properties.is_empty()
        {
            self.prop_cache.insert(sel, node.properties.clone());
        }
        self.snapshot = Some(snap);
        self.snapshot_index = Some(idx);
        self.refresh_source_root_validity(false, cx);
        self.cached_visible_rects = visible_rects;
        self.snapshot_gen = self.snapshot_gen.wrapping_add(1);
        self.rebuild_property_editors(window, cx);
        if let Some(sel) = self.selected_node_id {
            self.ensure_selected_node_properties(sel, window, cx);
        }
    }

    pub(super) fn sync_dirty_from_snapshot(&mut self, snap: &Snapshot) {
        self.dirty_nodes = Arc::new(snap.dirty_node_ids.iter().copied().collect());
        self.edit_diffs
            .retain(|(nid, _), _| self.dirty_nodes.contains(nid));
        self.edit_diff_seqs
            .retain(|(nid, _), _| self.dirty_nodes.contains(nid));
        self.dirty_edits = !self.dirty_nodes.is_empty();
    }

    pub fn select_node(&mut self, node_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mut expanded_any = false;
        if let Some(idx) = &self.snapshot_index {
            for ancestor_id in idx.ancestor_ids(node_id) {
                if self.collapsed_nodes.remove(&ancestor_id) {
                    expanded_any = true;
                }
            }
        } else if let Some(snap) = &self.snapshot {
            for ancestor_id in snap.ancestor_ids(node_id) {
                if self.collapsed_nodes.remove(&ancestor_id) {
                    expanded_any = true;
                }
            }
        }
        if expanded_any {
            self.collapsed_gen = self.collapsed_gen.wrapping_add(1);
        }
        self.pending_scroll_to_selected = true;
        self.root_focus_handle.focus(window, cx);
        if self.selected_node_id == Some(node_id) {
            cx.notify();
            return;
        }
        self.selected_node_id = Some(node_id);
        self.canvas_hit_menu = None;
        self.invalid_prop_keys.clear();
        self.ensure_selected_node_properties(node_id, window, cx);
        self.rebuild_property_editors(window, cx);
        cx.notify();
    }

    /// Lazily loads properties for a single selected node from cache or over RPC (~3ms).
    pub(super) fn ensure_selected_node_properties(
        &mut self,
        node_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_loaded = self
            .selected_node()
            .is_some_and(|n| n.node_id == node_id && !n.properties.is_empty());
        if already_loaded {
            return;
        }
        if let Some(cached) = self.prop_cache.get(&node_id).cloned()
            && let (Some(snap), Some(idx)) = (&mut self.snapshot, &self.snapshot_index)
        {
            idx.merge_node_properties(snap, node_id, cached);
            self.rebuild_property_editors(window, cx);
            return;
        }
        if self.snapshot.as_ref().is_some_and(|s| s.read_only_mode) {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        if !matches!(session.mode(), ConnectionMode::AgentAttached) {
            return;
        }
        self.prop_fetch_gen = self.prop_fetch_gen.wrapping_add(1);
        let req_gen = self.prop_fetch_gen;
        let epoch = self.session_gen;
        let task = cx
            .background_executor()
            .spawn(async move { session.fetch_node_properties(node_id) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(props) = task.await
                && !props.is_empty()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.session_gen != epoch {
                        return;
                    }
                    this.prop_cache.insert(node_id, props.clone());
                    if let (Some(snap), Some(idx)) = (&mut this.snapshot, &this.snapshot_index) {
                        idx.merge_node_properties(snap, node_id, props);
                    }
                    if this.prop_fetch_gen == req_gen && this.selected_node_id == Some(node_id) {
                        this.rebuild_property_editors(window, cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub fn select_node_from_canvas(
        &mut self,
        node_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Clear active tree search if the canvas-picked node would otherwise be hidden
        if !self.tree_filter_text.trim().is_empty()
            && !crate::views::hierarchy_tree::visible_node_ids(self).contains(&node_id)
        {
            self.clear_tree_filter(window, cx);
        }
        self.select_node(node_id, window, cx);
    }

    pub fn toggle_collapse(&mut self, node_id: u64, cx: &mut Context<Self>) {
        if !self.collapsed_nodes.remove(&node_id) {
            self.collapsed_nodes.insert(node_id);
        }
        self.collapsed_gen = self.collapsed_gen.wrapping_add(1);
        cx.notify();
    }

    pub fn selected_node(&self) -> Option<&UiNode> {
        let id = self.selected_node_id?;
        let snap = self.snapshot.as_ref()?;
        if let Some(idx) = &self.snapshot_index {
            idx.get_node(snap, id)
        } else {
            snap.find_node(id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NodeKind, Rect, WindowNode};

    fn node(id: u64, res_id: Option<&str>, frag: Option<&str>, children: Vec<UiNode>) -> UiNode {
        UiNode {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.FrameLayout".into(),
            simple_name: "FrameLayout".into(),
            res_id_name: res_id.map(str::to_string),
            source_layout_res: None,
            fragment_name: frag.map(str::to_string),
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
            properties: Vec::new(),
            children,
        }
    }

    #[test]
    fn default_selection_skips_decor_view_and_prefers_concrete_fragment() {
        let frag_root = node(4, Some("frag_root"), Some("com.demo.HomeFragment"), vec![]);
        let nav_host = node(
            3,
            Some("nav_host"),
            Some("androidx.navigation.fragment.NavHostFragment"),
            vec![frag_root],
        );
        let content = node(2, Some("android:content"), None, vec![nav_host]);
        let decor = node(1, None, None, vec![content]);
        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            dirty_node_ids: Vec::new(),
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "com.demo.MainActivity".into(),
                bounds: decor.bounds,
                root: decor,
            }],
        };

        assert_eq!(pick_default_selected_node(&snap, Some(1)), Some(4));
    }

    #[test]
    fn default_selection_falls_back_to_android_content_child_when_no_fragment() {
        let business_root = node(3, Some("main_container"), None, vec![]);
        let content = node(2, Some("android:content"), None, vec![business_root]);
        let decor = node(1, None, None, vec![content]);
        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            dirty_node_ids: Vec::new(),
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "com.demo.MainActivity".into(),
                bounds: decor.bounds,
                root: decor,
            }],
        };

        assert_eq!(pick_default_selected_node(&snap, Some(1)), Some(3));
    }
}
