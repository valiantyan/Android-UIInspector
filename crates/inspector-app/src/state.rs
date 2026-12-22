use crate::views;
use gpui::{
    AppContext as _, Bounds, Context, Entity, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Pixels, Render, ScrollHandle, StatefulInteractiveElement,
    Styled, Subscription, Window, div, px, rgb,
};
use gpui_component::input::{InputEvent, InputState};
use inspector_adb::{
    AdbLogEntry, ConnectionMode, DeviceInfo, InspectorSession, LogLevel, LogcatWatcher,
    ProcessInfo, SessionEvent, list_devices, list_processes,
};
use inspector_protocol::{PropertyItem, PropertyValue, Snapshot, UiNode};
use inspector_source::{SourceConfig, open_in_ide, resolve_class_fqcn, resolve_node_source};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    Launcher,
    Workspace,
}

#[derive(Debug, Clone)]
pub struct PageBadge {
    pub kind: &'static str,
    pub fqcn: String,
    pub short_name: String,
}

pub struct PropertyEditorEntry {
    pub value_template: PropertyValue,
    pub input: Entity<InputState>,
    pub _sub: Subscription,
}

pub struct InspectorApp {
    pub screen: AppScreen,
    pub devices: Vec<DeviceInfo>,
    pub selected_device_idx: Option<usize>,
    pub processes: Vec<ProcessInfo>,
    pub selected_process_idx: Option<usize>,

    pub session: Option<Arc<InspectorSession>>,
    pub connection_mode: Option<ConnectionMode>,
    pub event_rx: Option<Arc<Mutex<mpsc::Receiver<SessionEvent>>>>,

    pub _logcat_watcher: Option<LogcatWatcher>,
    pub logcat_rx: Option<Arc<Mutex<mpsc::Receiver<AdbLogEntry>>>>,
    pub adb_logs: Vec<AdbLogEntry>,
    pub unread_error_count: usize,
    pub show_log_panel: bool,

    pub snapshot: Option<Snapshot>,
    pub screenshot_image: Option<Arc<Image>>,
    pub selected_node_id: Option<u64>,
    pub collapsed_nodes: HashSet<u64>,
    pub tree_scroll_handle: ScrollHandle,
    pub pending_scroll_to_selected: bool,
    pub show_all_bounds: bool,
    pub auto_refresh: bool,
    pub dirty_edits: bool,
    pub busy: bool,
    pub pending_refresh_reason: Option<String>,
    pub status_text: String,

    pub screen_render_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,

    pub tree_search_input: Entity<InputState>,
    pub _tree_search_sub: Subscription,
    pub tree_filter_text: String,

    pub source_config: SourceConfig,
    pub config_path: Option<PathBuf>,

    pub prop_editors: HashMap<String, PropertyEditorEntry>,
    pub prop_editor_node_id: Option<u64>,
}

impl InspectorApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config_path = SourceConfig::default_config_path();
        let source_config = config_path
            .as_deref()
            .map(SourceConfig::load_from)
            .unwrap_or_default();

        let tree_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索 ID / 类名 / 文案..."));
        let tree_search_sub = cx.subscribe(&tree_search_input, |this, state, ev, cx| {
            if matches!(ev, InputEvent::Change) {
                this.tree_filter_text = state.read(cx).value().to_string();
                cx.notify();
            }
        });

        let mut app = Self {
            screen: AppScreen::Launcher,
            devices: Vec::new(),
            selected_device_idx: None,
            processes: Vec::new(),
            selected_process_idx: None,
            session: None,
            connection_mode: None,
            event_rx: None,
            _logcat_watcher: None,
            logcat_rx: None,
            adb_logs: Vec::new(),
            unread_error_count: 0,
            show_log_panel: false,
            snapshot: None,
            screenshot_image: None,
            selected_node_id: None,
            collapsed_nodes: HashSet::new(),
            tree_scroll_handle: ScrollHandle::new(),
            pending_scroll_to_selected: false,
            show_all_bounds: false,
            auto_refresh: true,
            dirty_edits: false,
            busy: false,
            pending_refresh_reason: None,
            status_text: "正在扫描已连接的 Android 设备...".to_string(),
            screen_render_bounds: Arc::new(Mutex::new(None)),
            tree_search_input,
            _tree_search_sub: tree_search_sub,
            tree_filter_text: String::new(),
            source_config,
            config_path,
            prop_editors: HashMap::new(),
            prop_editor_node_id: None,
        };

        app.refresh_devices(window, cx);
        app.start_event_pump(window, cx);
        app
    }

    pub fn current_package_name(&self) -> Option<String> {
        if let Some(snap) = &self.snapshot {
            return Some(snap.package_name.clone());
        }
        self.selected_process_idx
            .and_then(|i| self.processes.get(i))
            .map(|p| {
                p.package_name
                    .split(':')
                    .next()
                    .unwrap_or(&p.package_name)
                    .to_string()
            })
    }

    pub fn current_project_root(&self) -> Option<PathBuf> {
        if let Some(pkg) = self.current_package_name()
            && let Some(p) = self.source_config.package_roots.get(&pkg)
        {
            return Some(p.clone());
        }
        None
    }

    pub fn save_source_config(&self) {
        if let Some(path) = &self.config_path {
            let _ = self.source_config.save_to(path);
        }
    }

    pub fn pick_project_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 Android 项目源码根目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _window, cx| {
                    if let Some(pkg) = this.current_package_name() {
                        this.source_config
                            .package_roots
                            .insert(pkg.clone(), dir.clone());
                        this.save_source_config();
                        this.status_text = format!("已为 {pkg} 关联源码目录: {}", dir.display());
                    } else {
                        this.status_text = "请先选择一个 Debug App 再关联源码目录".into();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn clear_project_root(&mut self, cx: &mut Context<Self>) {
        if let Some(pkg) = self.current_package_name() {
            self.source_config.package_roots.remove(&pkg);
            self.save_source_config();
            self.status_text = format!("已清除 {pkg} 的源码目录关联");
            cx.notify();
        }
    }

    pub fn pick_ide_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要跳转的 IDE 应用（如 /Applications/Android Studio.app）".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(ide_path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.source_config.ide_path = Some(ide_path);
                    this.save_source_config();
                    this.status_text = format!(
                        "代码跳转 IDE 已设为 {}",
                        this.source_config.ide_display_name()
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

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
        if self.adb_logs.len() > 250 {
            let excess = self.adb_logs.len() - 250;
            self.adb_logs.drain(0..excess);
        }
    }

    fn start_logcat_for(&mut self, serial: &str) {
        let (watcher, rx) = LogcatWatcher::start(serial);
        self._logcat_watcher = Some(watcher);
        self.logcat_rx = Some(Arc::new(Mutex::new(rx)));
        self.push_adb_log(
            LogLevel::Info,
            "ADB",
            format!("已启动设备 {serial} 实时崩溃与探针日志监听 (logcat)"),
        );
    }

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

    fn apply_snapshot(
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

    fn rebuild_property_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prop_editors.clear();
        self.prop_editor_node_id = self.selected_node_id;

        let Some(node) = self.selected_node().cloned() else {
            return;
        };

        for prop in &node.properties {
            if !prop.editable {
                continue;
            }
            let key = prop.key.clone();
            let val_text = prop.value.display_text();
            let template = prop.value.clone();
            let input = cx.new(|cx| {
                let mut st = InputState::new(window, cx);
                st.set_value(val_text, window, cx);
                st
            });
            let key_for_cb = key.clone();
            let sub = cx.subscribe_in(&input, window, move |this, _state, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_property_editor(&key_for_cb, window, cx);
                }
            });
            self.prop_editors.insert(
                key,
                PropertyEditorEntry {
                    value_template: template,
                    input,
                    _sub: sub,
                },
            );
        }
    }

    pub fn commit_property_editor(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.selected_node_id else {
            return;
        };
        let Some(entry) = self.prop_editors.get(key) else {
            return;
        };
        let raw_text = entry.input.read(cx).value().trim().to_string();
        let parsed = match parse_value_like(&entry.value_template, &raw_text) {
            Ok(v) => v,
            Err(msg) => {
                self.status_text = format!("属性 {key} 格式无效: {msg}");
                cx.notify();
                return;
            }
        };
        self.apply_property_edit(node_id, key.to_string(), parsed, window, cx);
    }

    pub fn nudge_numeric_property(
        &mut self,
        prop: &PropertyItem,
        delta: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.selected_node_id else {
            return;
        };
        let next_val = match &prop.value {
            PropertyValue::Int(v) => PropertyValue::Int(*v + delta.round() as i64),
            PropertyValue::Float(v) => PropertyValue::Float(((*v + delta) * 100.0).round() / 100.0),
            _ => return,
        };
        if let Some(entry) = self.prop_editors.get(&prop.key) {
            let txt = next_val.display_text();
            entry
                .input
                .update(cx, |inp, cx| inp.set_value(txt, window, cx));
        }
        self.apply_property_edit(node_id, prop.key.clone(), next_val, window, cx);
    }

    pub fn apply_property_edit(
        &mut self,
        node_id: u64,
        key: String,
        value: PropertyValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let key_display = key.clone();
        let val_display = value.display_text();
        self.status_text = format!("正在热重载 {key_display} = {val_display} ...");
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let _ = session.set_property(node_id, &key, value)?;
            // Wait briefly for Android layout/draw pass before grabbing fresh synchronized frame
            std::thread::sleep(Duration::from_millis(60));
            session.fetch_snapshot()
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok((snap, png)) => {
                        this.dirty_edits = true;
                        this.apply_snapshot(snap, png, window, cx);
                        this.status_text =
                            format!("热重载已生效（仅内存）: {key_display} = {val_display}");
                    }
                    Err(e) => {
                        this.status_text = format!("热改失败 ({key_display}): {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reset_selected_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let Some(node_id) = self.selected_node_id else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            let n = session.reset_node(node_id)?;
            std::thread::sleep(Duration::from_millis(60));
            let snap = session.fetch_snapshot()?;
            Ok::<_, std::io::Error>((n, snap))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok((n, (snap, png))) => {
                        this.apply_snapshot(snap, png, window, cx);
                        this.status_text = format!("已还原当前节点 {n} 项热修改属性");
                    }
                    Err(e) => this.status_text = format!("还原失败: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reset_all_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            let n = session.reset_all()?;
            std::thread::sleep(Duration::from_millis(60));
            let snap = session.fetch_snapshot()?;
            Ok::<_, std::io::Error>((n, snap))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok((n, (snap, png))) => {
                        this.dirty_edits = false;
                        this.apply_snapshot(snap, png, window, cx);
                        this.status_text = format!("已还原全部 {n} 项热修改属性");
                    }
                    Err(e) => this.status_text = format!("还原全部失败: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn current_page_badges(&self) -> Vec<PageBadge> {
        let mut badges = Vec::new();
        let mut seen = HashSet::new();
        let Some(snap) = &self.snapshot else {
            return badges;
        };
        let mut frag_badges = Vec::new();
        for win in &snap.windows {
            if !win.root.visible {
                continue;
            }
            let kind = match win.kind {
                inspector_protocol::WindowKind::Activity => "Activity",
                inspector_protocol::WindowKind::Dialog => "Dialog",
                inspector_protocol::WindowKind::PopupWindow => "PopupWindow",
                inspector_protocol::WindowKind::Toast => "Toast",
                inspector_protocol::WindowKind::Other => "Window",
            };
            let fqcn = win
                .title
                .rsplit('/')
                .next()
                .unwrap_or(&win.title)
                .to_string();
            let short_name = fqcn.rsplit('.').next().unwrap_or(&fqcn).to_string();
            if seen.insert((kind, fqcn.clone())) {
                badges.push(PageBadge {
                    kind,
                    fqcn,
                    short_name,
                });
            }
            collect_fragment_badges(&win.root, &mut seen, &mut frag_badges);
        }
        // Hide pure NavHostFragment plumbing wrapper when concrete visible page Fragments exist
        let has_concrete_frag = frag_badges
            .iter()
            .any(|b| !b.short_name.contains("NavHostFragment"));
        for b in frag_badges {
            if has_concrete_frag && b.short_name.contains("NavHostFragment") {
                continue;
            }
            badges.push(b);
        }
        badges
    }

    pub fn selected_owner_page(&self) -> Option<(String, String)> {
        let id = self.selected_node_id?;
        let snap = self.snapshot.as_ref()?;
        // Prefer nearest enclosing Fragment; fall back to enclosing Window (Activity/Dialog/PopupWindow)
        for anc_id in std::iter::once(id).chain(snap.ancestor_ids(id)) {
            if let Some(n) = snap.find_node(anc_id)
                && let Some(frag) = &n.fragment_name
            {
                return Some(("Fragment".into(), frag.clone()));
            }
        }
        snap.windows
            .iter()
            .find(|w| w.root.find_node(id).is_some())
            .map(|w| {
                let kind = match w.kind {
                    inspector_protocol::WindowKind::Activity => "Activity",
                    inspector_protocol::WindowKind::Dialog => "Dialog",
                    inspector_protocol::WindowKind::PopupWindow => "PopupWindow",
                    inspector_protocol::WindowKind::Toast => "Toast",
                    inspector_protocol::WindowKind::Other => "Window",
                };
                let fqcn = w.title.rsplit('/').next().unwrap_or(&w.title).to_string();
                (kind.into(), fqcn)
            })
    }

    pub fn jump_to_fqcn(&mut self, fqcn: &str, label: &str, cx: &mut Context<Self>) {
        let Some(root) = self.resolve_project_root(cx) else {
            self.status_text = "请先在顶部输入并关联当前 App 的本地 Android 源码目录".into();
            cx.notify();
            return;
        };
        let clean = fqcn.rsplit('/').next().unwrap_or(fqcn);
        let Some(loc) = resolve_class_fqcn(&root, clean, label) else {
            self.status_text = format!("未在 {} 下找到 {label} 类 {clean}", root.display());
            cx.notify();
            return;
        };
        self.launch_ide_at(&loc, cx);
    }

    pub fn selected_window_title(&self) -> Option<String> {
        let id = self.selected_node_id?;
        let snap = self.snapshot.as_ref()?;
        snap.windows
            .iter()
            .find(|w| w.root.find_node(id).is_some())
            .map(|w| w.title.clone())
    }

    fn resolve_project_root(&mut self, _cx: &mut Context<Self>) -> Option<PathBuf> {
        self.current_project_root()
    }

    pub fn jump_to_code(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        let Some(root) = self.resolve_project_root(cx) else {
            self.status_text = "请先在顶部输入并关联当前 App 的本地 Android 源码目录".into();
            cx.notify();
            return;
        };

        let loc = resolve_node_source(&root, &node).or_else(|| {
            self.selected_window_title()
                .and_then(|title| resolve_class_fqcn(&root, &title, "Window"))
        });

        let Some(loc) = loc else {
            self.status_text = format!(
                "未在 {} 下定位到 {} 的源码（请确认关联目录正确）",
                root.display(),
                node.res_id_name.as_deref().unwrap_or(&node.simple_name)
            );
            cx.notify();
            return;
        };

        self.launch_ide_at(&loc, cx);
    }

    pub fn jump_to_class_definition(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        let Some(root) = self.resolve_project_root(cx) else {
            self.status_text = "请先在顶部输入并关联当前 App 的本地 Android 源码目录".into();
            cx.notify();
            return;
        };

        let target_fqcn = node
            .fragment_name
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let c = &node.class_name;
                if !c.starts_with("android.")
                    && !c.starts_with("androidx.")
                    && !c.starts_with("com.android.")
                    && !c.starts_with("com.google.android.material.")
                {
                    Some(c.clone())
                } else {
                    None
                }
            })
            .or_else(|| self.selected_window_title());

        let Some(fqcn) = target_fqcn else {
            self.status_text = "当前选中节点为系统控件，无对应项目类定义".into();
            cx.notify();
            return;
        };

        let Some(loc) = resolve_class_fqcn(&root, &fqcn, "Class") else {
            self.status_text = format!("未在 {} 下找到类 {fqcn}", root.display());
            cx.notify();
            return;
        };

        self.launch_ide_at(&loc, cx);
    }

    fn launch_ide_at(&mut self, loc: &inspector_source::SourceLocation, cx: &mut Context<Self>) {
        let Some(ide_path) = self.source_config.ide_path.clone() else {
            self.status_text = format!(
                "尚未选择跳转 IDE，请点击顶部 IDE 按钮选择应用（定位路径: {}:{}）",
                loc.path.display(),
                loc.line
            );
            cx.notify();
            return;
        };
        match open_in_ide(&ide_path, loc) {
            Ok(()) => {
                self.status_text = format!(
                    "已唤起 {} 定位 → {}:{} ({})",
                    self.source_config.ide_display_name(),
                    loc.path.file_name().unwrap_or_default().to_string_lossy(),
                    loc.line,
                    loc.reason
                );
            }
            Err(e) => {
                self.status_text = format!(
                    "唤起 IDE 失败: {e}（定位路径: {}:{}）",
                    loc.path.display(),
                    loc.line
                );
            }
        }
        cx.notify();
    }

    /// Lightweight timer draining push events (`PageChanged`) from the attached Android agent.
    fn start_event_pump(&self, window: &mut Window, cx: &mut Context<Self>) {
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

fn collect_fragment_badges(
    node: &UiNode,
    seen: &mut HashSet<(&'static str, String)>,
    out: &mut Vec<PageBadge>,
) {
    if !node.visible {
        return;
    }
    if let Some(frag) = &node.fragment_name
        && seen.insert(("Fragment", frag.clone()))
    {
        let short_name = frag.rsplit('.').next().unwrap_or(frag).to_string();
        out.push(PageBadge {
            kind: "Fragment",
            fqcn: frag.clone(),
            short_name,
        });
    }
    for c in &node.children {
        collect_fragment_badges(c, seen, out);
    }
}

fn parse_value_like(template: &PropertyValue, raw: &str) -> Result<PropertyValue, String> {
    match template {
        PropertyValue::Int(_) => raw
            .parse::<i64>()
            .map(PropertyValue::Int)
            .map_err(|_| "需要整数".to_string()),
        PropertyValue::Float(_) => raw
            .parse::<f64>()
            .map(PropertyValue::Float)
            .map_err(|_| "需要数字".to_string()),
        PropertyValue::Bool(_) => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(PropertyValue::Bool(true)),
            "false" | "0" => Ok(PropertyValue::Bool(false)),
            _ => Err("需要 true / false".to_string()),
        },
        PropertyValue::Color(_) => {
            let hex = raw.trim().trim_start_matches('#');
            if (hex.len() == 6 || hex.len() == 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                Ok(PropertyValue::Color(format!(
                    "#{}",
                    hex.to_ascii_uppercase()
                )))
            } else {
                Err("需要 #RRGGBB 或 #AARRGGBB".to_string())
            }
        }
        PropertyValue::String(_) => Ok(PropertyValue::String(raw.to_string())),
    }
}

impl Render for InspectorApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let log_btn_bg = if self.unread_error_count > 0 {
            rgb(0x991b1b)
        } else if self.show_log_panel {
            rgb(0x1e3a8a)
        } else {
            rgb(0x1e293b)
        };
        let log_btn_text = if self.unread_error_count > 0 {
            format!("● ADB/崩溃日志 ({} 错误)", self.unread_error_count)
        } else {
            format!("ADB/崩溃日志 ({})", self.adb_logs.len())
        };

        let body = match self.screen {
            AppScreen::Launcher => views::launcher::render(self, window, cx).into_any_element(),
            AppScreen::Workspace => div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(views::toolbar::render(self, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .flex()
                        .flex_row()
                        .gap_2()
                        .p_2()
                        .child(views::screen_canvas::render(self, cx))
                        .child(views::hierarchy_tree::render(self, cx))
                        .child(views::property_panel::render(self, cx)),
                )
                .into_any_element(),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0f172a))
            .text_color(rgb(0xf1f5f9))
            .text_sm()
            .child(body)
            .children(
                self.show_log_panel
                    .then(|| views::log_panel::render_drawer(self, cx)),
            )
            .child(
                div()
                    .h(px(30.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(rgb(0x020617))
                    .border_t_1()
                    .border_color(rgb(0x1e293b))
                    .text_xs()
                    .text_color(rgb(0x94a3b8))
                    .child(div().truncate().child(self.status_text.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(if self.dirty_edits {
                                "● 存在内存热修改（未改动源码）"
                            } else {
                                "就绪"
                            })
                            .child(
                                div()
                                    .id("btn-toggle-adb-logs")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(log_btn_bg)
                                    .text_color(rgb(0xf8fafc))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_log_panel = !this.show_log_panel;
                                        if this.show_log_panel {
                                            this.unread_error_count = 0;
                                        }
                                        cx.notify();
                                    }))
                                    .child(log_btn_text),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_color_and_numeric_edits() {
        assert_eq!(
            parse_value_like(&PropertyValue::Color("#FFFFFFFF".into()), "#1a2b3c").unwrap(),
            PropertyValue::Color("#1A2B3C".into())
        );
        assert!(
            parse_value_like(&PropertyValue::Color("#FFFFFFFF".into()), "not-a-color").is_err()
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Float(1.0), "14.5").unwrap(),
            PropertyValue::Float(14.5)
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Int(0), "24").unwrap(),
            PropertyValue::Int(24)
        );
    }
}
