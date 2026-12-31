mod adb_commands;
mod connection_ops;
mod events;
mod network;
pub mod properties;
mod session;
mod source;

pub use adb_commands::{AdbHistoryEntry, AdbOutputBuffer, AdbRunState, default_downloads_dir};
pub use network::NetworkRingBuffer;

use crate::views;
use crate::views::theme::{GlassPalette, GlassThemeMode, apply_gpui_theme};
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render, RenderImage,
    Role, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window,
    WindowHandle, div, px,
};
use gpui_component::Root;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::resizable::{h_resizable, resizable_panel};
use inspector_adb::{
    AdbHealthReport, AdbLogEntry, ConnectionMode, DeviceInfo, InspectorSession, LogLevel,
    LogcatWatcher, ProcessInfo, SessionEvent, set_custom_adb_path, watch_device_changes,
};
use inspector_protocol::{PropertyItem, PropertyValue, Snapshot, SnapshotIndex};
use inspector_source::{SourceConfig, SourceIndex};
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

/// Isolated high-frequency hover/color-picker state observed only by the canvas overlay so moving
/// the mouse over the phone stage never triggers a full-window `InspectorApp` re-render.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CanvasHoverState {
    pub hover_node_id: Option<u64>,
    pub picked_color_hex: Option<String>,
}

/// Lightweight signal entity observed by `NetworkWindowView` so in-flight network body updates
/// never force unrelated main-window re-renders.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NetworkSignal {
    pub version: u64,
    pub capturing: bool,
    pub total_count: usize,
    pub hooked_okhttp_count: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct WakeSignal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusLevel {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeQuickFilter {
    All,
    Custom,
    Compose,
    ZeroSize,
}

/// Unified tree-filter predicate coordinating search empty state, `Esc` reset, and `←`/`→` collapse guards.
pub fn is_tree_filtering_state(query: &str, quick_filter: TreeQuickFilter) -> bool {
    !query.trim().is_empty() || quick_filter != TreeQuickFilter::All
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFilter {
    All,
    Error,
    Agent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditDiffRecord {
    pub node_id: u64,
    pub node_label: String,
    pub key: String,
    pub original_raw: PropertyValue,
    pub current_raw: PropertyValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    SetupGuide,
    Launcher,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyOp {
    Idle,
    ScanningDevices,
    ScanningProcesses,
    Connecting,
    RefreshingSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingRefresh {
    Manual,
    Auto(String),
}

impl PendingRefresh {
    /// Merges an incoming refresh request into any pending slot:
    /// `Manual` (`reason == None`) always upgrades and is never downgraded by subsequent `Auto` triggers;
    /// newer `Auto` reasons replace older `Auto` reasons.
    pub fn merge(current: Option<Self>, reason: Option<String>) -> Self {
        match reason {
            None => Self::Manual,
            Some(r) => match current {
                Some(Self::Manual) => Self::Manual,
                _ => Self::Auto(r),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageBadge {
    pub kind: &'static str,
    pub fqcn: String,
    pub short_name: String,
}

pub struct PropertyEditorEntry {
    pub value_template: PropertyValue,
    pub snapshot_text: String,
    pub input: Entity<InputState>,
    pub _sub: Subscription,
}

pub struct InspectorApp {
    pub screen: AppScreen,
    pub devices: Vec<DeviceInfo>,
    pub selected_device_idx: Option<usize>,
    pub all_processes: Vec<ProcessInfo>,
    pub processes: Vec<ProcessInfo>,
    pub show_release_apps: bool,
    pub selected_process_idx: Option<usize>,
    pub last_connected_pkg: Option<String>,
    pub last_scan_error: Option<String>,
    pub adb_health: Option<AdbHealthReport>,
    pub adb_health_checking: bool,
    pub adb_gate_blocked: bool,
    pub(crate) device_watch_stop: Arc<AtomicBool>,
    pub(crate) device_watch_rx: Option<mpsc::Receiver<()>>,

    pub session: Option<Arc<InspectorSession>>,
    pub(crate) event_rx: Option<mpsc::Receiver<SessionEvent>>,

    pub(crate) logcat_watcher: Option<LogcatWatcher>,
    pub(crate) logcat_serial: Option<String>,
    pub(crate) logcat_rx: Option<mpsc::Receiver<AdbLogEntry>>,
    pub adb_logs: VecDeque<Arc<AdbLogEntry>>,
    pub unread_error_count: usize,
    pub show_log_panel: bool,
    pub log_filter: LogFilter,
    pub log_uniform_scroll: UniformListScrollHandle,
    pub pending_log_scroll_bottom: bool,

    pub network_buffer: NetworkRingBuffer,
    pub network_capturing: bool,
    pub network_hooked_okhttp_count: u32,
    pub network_version: u64,
    pub(crate) network_session_epoch: u64,
    pub network_signal: Entity<NetworkSignal>,
    pub network_window: Option<WindowHandle<Root>>,

    pub adb_window: Option<WindowHandle<Root>>,
    pub adb_history: VecDeque<Arc<AdbHistoryEntry>>,
    pub adb_history_version: u64,
    pub adb_favorites_version: u64,

    pub snapshot: Option<Snapshot>,
    pub snapshot_index: Option<SnapshotIndex>,
    pub cached_visible_rects: Arc<Vec<inspector_protocol::Rect>>,
    pub snapshot_gen: u64,
    pub collapsed_gen: u64,
    pub(crate) prop_cache: HashMap<u64, Vec<PropertyItem>>,
    pub(crate) prop_fetch_gen: u64,
    pub cached_page_badges: Vec<PageBadge>,
    pub screenshot_image: Option<Arc<RenderImage>>,
    pub selected_node_id: Option<u64>,
    pub canvas_hover: Entity<CanvasHoverState>,
    pub canvas_overlay_geom: Rc<Cell<views::screen_canvas::CanvasOverlayGeometry>>,
    pub canvas_hover_overlay: Entity<views::screen_canvas::CanvasHoverOverlay>,
    pub collapsed_nodes: HashSet<u64>,
    pub compact_system_tree: bool,
    pub hide_invisible_nodes: bool,
    pub tree_quick_filter: TreeQuickFilter,
    pub tree_uniform_scroll: UniformListScrollHandle,
    pub(crate) cached_tree: views::hierarchy_tree::CachedTreeModel,
    pub pending_scroll_to_selected: bool,
    pub show_all_bounds: bool,
    pub canvas_zoom: Option<f32>,
    pub color_picker_active: bool,
    pub(crate) wake_tx: async_channel::Sender<WakeSignal>,
    pub(crate) wake_rx: async_channel::Receiver<WakeSignal>,
    pub auto_refresh: bool,
    pub use_dp_unit: bool,
    pub glass_theme: GlassThemeMode,
    pub dirty_edits: bool,
    pub dirty_nodes: Arc<HashSet<u64>>,
    pub edit_diffs: HashMap<(u64, String), EditDiffRecord>,
    pub(crate) edit_diff_seqs: HashMap<(u64, String), u64>,
    pub show_diff_drawer: bool,
    pub canvas_hit_menu: Option<(f32, f32, Vec<u64>)>,
    pub show_process_switcher: bool,
    pub show_source_menu: bool,
    pub show_ide_menu: bool,
    pub show_readonly_reason_popover: bool,
    pub installed_ides: Vec<PathBuf>,
    pub busy_op: BusyOp,
    pub(crate) pending_refresh: Option<PendingRefresh>,
    pub(crate) scan_gen: u64,
    pub(crate) session_gen: u64,
    pub(crate) edit_seq: Arc<AtomicU64>,
    status_text: String,
    status_level: StatusLevel,

    pub screen_render_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub canvas_container_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub root_focus_handle: FocusHandle,

    pub tree_search_input: Entity<InputState>,
    pub(crate) _tree_search_sub: Subscription,
    pub tree_filter_text: String,
    pub wireless_connect_input: Entity<InputState>,
    pub(crate) _wireless_connect_sub: Subscription,
    pub wireless_connecting: bool,
    pub adb_restarting: bool,

    pub source_config: SourceConfig,
    pub(crate) source_root_cache: source::SourceRootValidityCache,
    pub(crate) source_root_validate_gen: u64,
    pub(crate) source_index: Option<Arc<SourceIndex>>,
    pub(crate) source_index_building_root: Option<PathBuf>,
    pub(crate) config_path: Option<PathBuf>,

    pub prop_editors: HashMap<String, PropertyEditorEntry>,
    pub prop_editor_node_id: Option<u64>,
    pub invalid_prop_keys: HashSet<String>,
}

impl InspectorApp {
    pub fn is_busy(&self) -> bool {
        self.busy_op != BusyOp::Idle
    }

    pub fn connection_mode(&self) -> Option<&ConnectionMode> {
        self.session.as_deref().map(InspectorSession::mode)
    }

    pub fn probe_mismatch_warning(&self) -> Option<&str> {
        self.session
            .as_deref()
            .and_then(InspectorSession::probe_mismatch)
    }

    pub(crate) fn apply_connected_status(&mut self, session: &InspectorSession, reconnected: bool) {
        match session.mode() {
            ConnectionMode::AgentAttached => {
                if let Some(warn) = session.probe_mismatch() {
                    self.push_adb_log(LogLevel::Warn, "Handshake", warn.to_string());
                    self.set_status(StatusLevel::Warn, warn);
                } else {
                    let msg = if reconnected {
                        "已重新附着探针 · 实时同步恢复"
                    } else {
                        "探针自动挂载成功 · 手机切页将自动刷新"
                    };
                    self.set_status(StatusLevel::Success, msg);
                }
            }
            ConnectionMode::ReadOnlyFallback { reason } => {
                if !reconnected {
                    self.push_adb_log(LogLevel::Warn, "Attach", reason.clone());
                }
                self.set_status(StatusLevel::Warn, reason.clone());
            }
        }
    }

    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    pub fn status_level(&self) -> StatusLevel {
        self.status_level
    }

    pub fn set_status(&mut self, level: StatusLevel, msg: impl Into<String>) {
        self.status_level = level;
        self.status_text = msg.into();
    }

    pub fn sync_auto_refresh_to_session(&self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if !matches!(session.mode(), ConnectionMode::AgentAttached) {
            return;
        }
        let enabled = self.auto_refresh;
        cx.background_executor()
            .spawn(async move {
                let _ = session.set_auto_sync(enabled);
            })
            .detach();
    }

    pub fn open_external_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let url_owned = url.to_string();
        std::thread::spawn(move || {
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&url_owned).status();
            #[cfg(target_os = "linux")]
            let _ = std::process::Command::new("xdg-open")
                .arg(&url_owned)
                .status();
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", &url_owned])
                .status();
        });
        self.set_status(StatusLevel::Info, format!("已在浏览器打开: {url}"));
        cx.notify();
    }

    pub fn close_popovers(&mut self) {
        self.canvas_hit_menu = None;
        self.show_process_switcher = false;
        self.show_source_menu = false;
        self.show_ide_menu = false;
        self.show_readonly_reason_popover = false;
    }

    pub fn is_tree_filtering(&self) -> bool {
        is_tree_filtering_state(&self.tree_filter_text, self.tree_quick_filter)
    }

    pub fn palette(&self) -> GlassPalette {
        self.glass_theme.palette()
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.glass_theme = self.glass_theme.toggled();
        self.source_config.theme_mode = Some(self.glass_theme.as_config_str().to_string());
        apply_gpui_theme(self.glass_theme, cx);
        self.save_source_config(cx);
        cx.notify();
    }

    pub fn toggle_dp_unit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.use_dp_unit = !self.use_dp_unit;
        self.source_config.use_dp_unit = self.use_dp_unit;
        self.save_source_config(cx);
        self.rebuild_property_editors(window, cx);
        cx.notify();
    }

    pub fn copy_to_clipboard(&mut self, text: &str, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        self.set_status(StatusLevel::Success, format!("已复制{label}: {text}"));
        cx.notify();
    }

    pub fn clear_tree_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_non_empty = !self.tree_filter_text.is_empty();
        self.tree_filter_text.clear();
        self.tree_quick_filter = TreeQuickFilter::All;
        if was_non_empty {
            self.tree_search_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        self.root_focus_handle.focus(window, cx);
        cx.notify();
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        if self
            .tree_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
            || self
                .wireless_connect_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            return true;
        }
        self.prop_editors
            .values()
            .any(|e| e.input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let cmd_or_ctrl = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;

        if cmd_or_ctrl && key.eq_ignore_ascii_case("r") {
            match self.screen {
                AppScreen::Workspace => self.refresh_snapshot(None, window, cx),
                AppScreen::Launcher => {
                    if !self.is_busy() {
                        self.refresh_devices(cx);
                    }
                }
                AppScreen::SetupGuide => {
                    if !self.adb_health_checking {
                        self.run_adb_health_check(window, cx, self.adb_gate_blocked);
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        if cmd_or_ctrl && key.eq_ignore_ascii_case("f") && self.screen == AppScreen::Workspace {
            self.tree_search_input
                .update(cx, |inp, cx| inp.focus(window, cx));
            cx.stop_propagation();
            return;
        }

        if cmd_or_ctrl && key.eq_ignore_ascii_case("g") && self.screen == AppScreen::Workspace {
            let matches = views::hierarchy_tree::matching_node_ids(self);
            if !matches.is_empty() {
                let backwards = ev.keystroke.modifiers.shift;
                let cur_idx = self
                    .selected_node_id
                    .and_then(|cur| matches.iter().position(|&id| id == cur));
                let next_idx = match cur_idx {
                    Some(i) if backwards => {
                        if i == 0 {
                            matches.len() - 1
                        } else {
                            i - 1
                        }
                    }
                    Some(i) => (i + 1) % matches.len(),
                    None => 0,
                };
                self.select_node(matches[next_idx], window, cx);
                self.set_status(
                    StatusLevel::Info,
                    format!("搜索命中 {}/{}", next_idx + 1, matches.len()),
                );
                cx.stop_propagation();
                return;
            }
        }

        if key == "escape" {
            if self.color_picker_active {
                self.color_picker_active = false;
                self.canvas_hover.update(cx, |s, cx| {
                    if s.picked_color_hex.is_some() {
                        s.picked_color_hex = None;
                        cx.notify();
                    }
                });
                self.set_status(StatusLevel::Info, "已退出取色模式");
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if self.canvas_hit_menu.is_some()
                || self.show_process_switcher
                || self.show_source_menu
                || self.show_ide_menu
                || self.show_readonly_reason_popover
                || self.show_diff_drawer
            {
                self.close_popovers();
                self.show_diff_drawer = false;
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if self.is_tree_filtering() {
                self.clear_tree_filter(window, cx);
                cx.stop_propagation();
                return;
            }
            if self
                .tree_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
                || self
                    .wireless_connect_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                self.root_focus_handle.focus(window, cx);
                cx.stop_propagation();
                return;
            }
            if self.revert_focused_property_editor(window, cx) {
                self.root_focus_handle.focus(window, cx);
                cx.stop_propagation();
                return;
            }
            if self.show_log_panel {
                self.show_log_panel = false;
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        // Pressing Enter / Down in the tree search box jumps to the first matching hit (not root container)
        if self.screen == AppScreen::Workspace
            && (key == "enter" || key == "down")
            && self
                .tree_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            let first_hit = if self.is_tree_filtering() {
                views::hierarchy_tree::matching_node_ids(self)
                    .first()
                    .copied()
            } else {
                views::hierarchy_tree::visible_node_ids(self)
                    .first()
                    .copied()
            };
            if let Some(first_id) = first_hit {
                self.select_node(first_id, window, cx);
            } else {
                self.root_focus_handle.focus(window, cx);
            }
            cx.stop_propagation();
            return;
        }

        // Do not hijack arrow/Enter keys while typing in an input box
        if self.is_any_text_input_focused(window, cx) {
            return;
        }

        if self.screen == AppScreen::Launcher {
            match key {
                "enter" => {
                    if !self.is_busy()
                        && self.selected_device_idx.is_some()
                        && self.selected_process_idx.is_some()
                    {
                        self.start_debugging(window, cx);
                        cx.stop_propagation();
                    }
                }
                "up" | "down" if !self.processes.is_empty() => {
                    let next = match self.selected_process_idx {
                        Some(i) if key == "up" => i.saturating_sub(1),
                        Some(i) => (i + 1).min(self.processes.len() - 1),
                        None => 0,
                    };
                    self.select_launch_process(next, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }

        if self.screen != AppScreen::Workspace {
            return;
        }

        let filtering = self.is_tree_filtering();
        match key {
            "up" | "down" => {
                let ids = views::hierarchy_tree::visible_node_ids(self);
                if ids.is_empty() {
                    return;
                }
                let next_id = match self
                    .selected_node_id
                    .and_then(|cur| ids.iter().position(|&id| id == cur))
                {
                    Some(idx) if key == "up" => ids[idx.saturating_sub(1)],
                    Some(idx) => ids[(idx + 1).min(ids.len() - 1)],
                    None => ids[0],
                };
                self.select_node(next_id, window, cx);
                cx.stop_propagation();
            }
            "left" if !filtering => {
                if let Some(id) = self.selected_node_id {
                    let has_vis_children = self.selected_node().is_some_and(|n| {
                        views::hierarchy_tree::has_visible_children(n, self.hide_invisible_nodes)
                    });
                    if has_vis_children && !self.collapsed_nodes.contains(&id) {
                        self.collapsed_nodes.insert(id);
                        self.collapsed_gen = self.collapsed_gen.wrapping_add(1);
                        cx.notify();
                    } else if let Some(parent_id) =
                        views::hierarchy_tree::visible_parent_id(self, id)
                    {
                        self.select_node(parent_id, window, cx);
                    }
                    cx.stop_propagation();
                }
            }
            "right" if !filtering => {
                if let Some(id) = self.selected_node_id {
                    if self.collapsed_nodes.remove(&id) {
                        self.collapsed_gen = self.collapsed_gen.wrapping_add(1);
                        cx.notify();
                        cx.stop_propagation();
                    } else if let Some(first_child) = self.selected_node().and_then(|n| {
                        views::hierarchy_tree::first_visible_child_id(n, self.hide_invisible_nodes)
                    }) {
                        self.select_node(first_child, window, cx);
                        cx.stop_propagation();
                    }
                }
            }
            _ => {}
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config_path = SourceConfig::default_config_path();
        let source_config = config_path
            .as_deref()
            .map(SourceConfig::load_from)
            .unwrap_or_default();
        if let Some(adb) = &source_config.custom_adb_path {
            set_custom_adb_path(Some(adb.clone()));
        }
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let device_watch_stop = Arc::new(AtomicBool::new(false));
        let raw_device_watch_rx = watch_device_changes(device_watch_stop.clone());
        let device_watch_rx = Some(events::bridge_with_wake(
            raw_device_watch_rx,
            wake_tx.clone(),
        ));
        let canvas_hover = cx.new(|_| CanvasHoverState::default());
        let canvas_overlay_geom = Rc::new(Cell::new(
            views::screen_canvas::CanvasOverlayGeometry::default(),
        ));
        let app_entity = cx.entity();
        let hover_for_overlay = canvas_hover.clone();
        let geom_for_overlay = canvas_overlay_geom.clone();
        let canvas_hover_overlay = cx.new(|cx| {
            views::screen_canvas::CanvasHoverOverlay::new(
                app_entity,
                hover_for_overlay,
                geom_for_overlay,
                cx,
            )
        });
        let network_signal = cx.new(|_| NetworkSignal {
            version: 0,
            capturing: true,
            total_count: 0,
            hooked_okhttp_count: 0,
        });

        let tree_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索 ID / 类名 / 文案 (⌘F)"));
        let tree_search_sub = cx.subscribe(&tree_search_input, |this, state, ev, cx| {
            if matches!(ev, InputEvent::Change) {
                this.tree_filter_text = state.read(cx).value().to_string();
                cx.notify();
            }
        });
        let wireless_connect_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("无线调试 host:port（如 192.168.1.100:5555）")
        });
        let wireless_connect_sub = cx.subscribe(&wireless_connect_input, |this, _, ev, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.connect_wireless_adb(cx);
            }
        });

        let root_focus_handle = cx.focus_handle();
        let glass_theme = GlassThemeMode::from_config_or_window(
            source_config.theme_mode.as_deref(),
            window.appearance(),
        );
        apply_gpui_theme(glass_theme, cx);

        let mut app = Self {
            screen: AppScreen::Launcher,
            devices: Vec::new(),
            selected_device_idx: None,
            all_processes: Vec::new(),
            processes: Vec::new(),
            show_release_apps: false,
            selected_process_idx: None,
            last_connected_pkg: source_config.last_package_name.clone(),
            last_scan_error: None,
            adb_health: None,
            adb_health_checking: true,
            adb_gate_blocked: false,
            device_watch_stop,
            device_watch_rx,
            session: None,
            event_rx: None,
            logcat_watcher: None,
            logcat_serial: None,
            logcat_rx: None,
            adb_logs: VecDeque::new(),
            unread_error_count: 0,
            show_log_panel: false,
            log_filter: LogFilter::All,
            log_uniform_scroll: UniformListScrollHandle::new(),
            pending_log_scroll_bottom: false,
            network_buffer: NetworkRingBuffer::new(),
            network_capturing: true,
            network_hooked_okhttp_count: 0,
            network_version: 0,
            network_session_epoch: 0,
            network_signal,
            network_window: None,
            adb_window: None,
            adb_history: VecDeque::new(),
            adb_history_version: 0,
            adb_favorites_version: 0,
            snapshot: None,
            snapshot_index: None,
            cached_visible_rects: Arc::new(Vec::new()),
            snapshot_gen: 0,
            collapsed_gen: 0,
            prop_cache: HashMap::new(),
            prop_fetch_gen: 0,
            cached_page_badges: Vec::new(),
            screenshot_image: None,
            selected_node_id: None,
            canvas_hover,
            canvas_overlay_geom,
            canvas_hover_overlay,
            collapsed_nodes: HashSet::new(),
            compact_system_tree: source_config.compact_system_tree,
            hide_invisible_nodes: source_config.hide_invisible_nodes,
            tree_quick_filter: TreeQuickFilter::All,
            tree_uniform_scroll: UniformListScrollHandle::new(),
            cached_tree: views::hierarchy_tree::CachedTreeModel::default(),
            pending_scroll_to_selected: false,
            show_all_bounds: source_config.show_all_bounds,
            canvas_zoom: None,
            color_picker_active: false,
            wake_tx,
            wake_rx,
            auto_refresh: source_config.auto_refresh,
            use_dp_unit: source_config.use_dp_unit,
            glass_theme,
            dirty_edits: false,
            dirty_nodes: Arc::new(HashSet::new()),
            edit_diffs: HashMap::new(),
            edit_diff_seqs: HashMap::new(),
            show_diff_drawer: false,
            canvas_hit_menu: None,
            show_process_switcher: false,
            show_source_menu: false,
            show_ide_menu: false,
            show_readonly_reason_popover: false,
            installed_ides: Vec::new(),
            busy_op: BusyOp::Idle,
            pending_refresh: None,
            scan_gen: 0,
            session_gen: 0,
            edit_seq: Arc::new(AtomicU64::new(0)),
            status_text: "正在扫描已连接的 Android 设备...".to_string(),
            status_level: StatusLevel::Info,
            screen_render_bounds: Rc::new(Cell::new(None)),
            canvas_container_bounds: Rc::new(Cell::new(None)),
            root_focus_handle,
            tree_search_input,
            _tree_search_sub: tree_search_sub,
            tree_filter_text: String::new(),
            wireless_connect_input,
            _wireless_connect_sub: wireless_connect_sub,
            wireless_connecting: false,
            adb_restarting: false,
            source_config,
            source_root_cache: source::SourceRootValidityCache::default(),
            source_root_validate_gen: 0,
            source_index: None,
            source_index_building_root: None,
            config_path,
            prop_editors: HashMap::new(),
            prop_editor_node_id: None,
            invalid_prop_keys: HashSet::new(),
        };

        app.root_focus_handle.focus(window, cx);
        app.refresh_installed_ides_async(cx);
        app.refresh_source_root_validity(false, cx);
        app.run_adb_health_check(window, cx, true);
        app.start_event_pump(window, cx);
        app
    }
}

impl Drop for InspectorApp {
    fn drop(&mut self) {
        self.device_watch_stop.store(true, Ordering::Release);
    }
}

impl Render for InspectorApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();
        let (log_btn_bg, log_btn_border, log_btn_fg) = if self.unread_error_count > 0 {
            (p.red_soft_bg, p.red_soft_border, p.red_text)
        } else if self.show_log_panel {
            (p.accent_soft_bg, p.accent_soft_border, p.accent_text)
        } else {
            (p.subcard_bg, p.border_hairline, p.text_secondary)
        };
        let log_btn_text = if self.unread_error_count > 0 {
            format!("● 日志 ({} 错误)", self.unread_error_count)
        } else {
            "日志".to_string()
        };

        let body =
            match self.screen {
                AppScreen::SetupGuide => {
                    views::setup_guide::render(self, window, cx).into_any_element()
                }
                AppScreen::Launcher => views::launcher::render(self, window, cx).into_any_element(),
                AppScreen::Workspace => div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .child(views::toolbar::render(self, window, cx))
                    .child(
                        div().flex_1().min_h(px(0.0)).min_w(px(0.0)).p_2p5().child(
                            h_resizable("workspace-split")
                                .child(
                                    resizable_panel()
                                        .size(px(340.0))
                                        .size_range(px(220.0)..px(680.0))
                                        .child(
                                            div()
                                                .size_full()
                                                .pr_1p5()
                                                .child(views::screen_canvas::render(self, cx)),
                                        ),
                                )
                                .child(
                                    resizable_panel().size_range(px(220.0)..px(960.0)).child(
                                        div()
                                            .size_full()
                                            .px_1p5()
                                            .child(views::hierarchy_tree::render(self, cx)),
                                    ),
                                )
                                .child(
                                    resizable_panel()
                                        .size(px(400.0))
                                        .size_range(px(280.0)..px(760.0))
                                        .child(div().size_full().pl_1p5().child(
                                            views::property_panel::render(self, window, cx),
                                        )),
                                ),
                        ),
                    )
                    .into_any_element(),
            };

        div()
            .id("inspector-root")
            .track_focus(&self.root_focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.window_backdrop())
            .text_color(p.text_primary)
            .text_sm()
            .child(body)
            .children(
                self.show_diff_drawer
                    .then(|| views::diff_drawer::render(self, cx)),
            )
            .children(
                self.show_log_panel
                    .then(|| views::log_panel::render_drawer(self, cx)),
            )
            .child(views::glass_chrome::window_status_bar(
                p,
                {
                    let status_color = status_color_for(self.status_level(), p);
                    div()
                        .id("status-bar-text")
                        .role(Role::Status)
                        .accessibility_id("status-bar-text")
                        .aria_label(self.status_text().to_string())
                        .min_w_0()
                        .truncate()
                        .text_color(status_color)
                        .child(self.status_text().to_string())
                },
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child({
                        let hint_text = if self.dirty_edits {
                            "● 存在内存热修改"
                        } else if self.screen == AppScreen::SetupGuide {
                            if cfg!(target_os = "macos") {
                                "⌘R 重新检测 ADB 环境"
                            } else {
                                "Ctrl+R 重新检测 ADB 环境"
                            }
                        } else if self.screen == AppScreen::Launcher {
                            if cfg!(target_os = "macos") {
                                "⌘R 重新扫描 · ↑↓ 选择应用 · Enter 开始调试"
                            } else {
                                "Ctrl+R 重新扫描 · ↑↓ 选择应用 · Enter 开始调试"
                            }
                        } else if cfg!(target_os = "macos") {
                            "⌘R 刷新 · ⌘F 搜索 · ↑↓ 遍历"
                        } else {
                            "Ctrl+R 刷新 · Ctrl+F 搜索 · ↑↓ 遍历"
                        };
                        div()
                            .id("status-dirty-indicator")
                            .role(Role::Status)
                            .accessibility_id("status-dirty-indicator")
                            .aria_label(hint_text)
                            .text_color(if self.dirty_edits {
                                p.amber_text
                            } else {
                                p.text_tertiary
                            })
                            .child(hint_text)
                    })
                    .child(
                        div()
                            .id("btn-toggle-adb-logs")
                            .role(Role::Button)
                            .accessibility_id("btn-toggle-adb-logs")
                            .aria_label(log_btn_text.clone())
                            .aria_expanded(self.show_log_panel)
                            .px_2p5()
                            .py_0p5()
                            .rounded_full()
                            .bg(log_btn_bg)
                            .border_1()
                            .border_color(log_btn_border)
                            .hover(move |s| s.border_color(p.border_strong))
                            .active(|s| s.opacity(0.84))
                            .text_color(log_btn_fg)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_log_panel = !this.show_log_panel;
                                if this.show_log_panel {
                                    this.unread_error_count = 0;
                                    this.pending_log_scroll_bottom = true;
                                }
                                cx.notify();
                            }))
                            .child(log_btn_text),
                    ),
            ))
    }
}

pub(crate) fn status_color_for(level: StatusLevel, p: GlassPalette) -> gpui::Rgba {
    match level {
        StatusLevel::Info => p.text_secondary,
        StatusLevel::Success => p.green_text,
        StatusLevel::Warn => p.amber_text,
        StatusLevel::Error => p.red_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_color_uses_explicit_level_without_substring_guessing() {
        let p = GlassThemeMode::Dark.palette();
        assert_eq!(status_color_for(StatusLevel::Info, p), p.text_secondary);
        assert_eq!(status_color_for(StatusLevel::Success, p), p.green_text);
        assert_eq!(status_color_for(StatusLevel::Warn, p), p.amber_text);
        assert_eq!(status_color_for(StatusLevel::Error, p), p.red_text);
    }

    #[test]
    fn is_tree_filtering_unifies_text_query_and_quick_filters() {
        assert!(!is_tree_filtering_state("", TreeQuickFilter::All));
        assert!(!is_tree_filtering_state("   \t ", TreeQuickFilter::All));
        assert!(is_tree_filtering_state("btn", TreeQuickFilter::All));
        assert!(is_tree_filtering_state("", TreeQuickFilter::Custom));
        assert!(is_tree_filtering_state("", TreeQuickFilter::Compose));
        assert!(is_tree_filtering_state("", TreeQuickFilter::ZeroSize));
        assert!(is_tree_filtering_state("card", TreeQuickFilter::Compose));
    }

    #[test]
    fn pending_refresh_merge_preserves_manual_priority_and_updates_auto_reason() {
        assert_eq!(
            PendingRefresh::merge(None, Some("window_changed".into())),
            PendingRefresh::Auto("window_changed".into())
        );
        assert_eq!(
            PendingRefresh::merge(
                Some(PendingRefresh::Auto("first".into())),
                Some("second".into()),
            ),
            PendingRefresh::Auto("second".into())
        );
        assert_eq!(
            PendingRefresh::merge(Some(PendingRefresh::Auto("first".into())), None),
            PendingRefresh::Manual
        );
        assert_eq!(
            PendingRefresh::merge(Some(PendingRefresh::Manual), Some("auto_late".into())),
            PendingRefresh::Manual
        );
        assert_eq!(PendingRefresh::merge(None, None), PendingRefresh::Manual);
    }
}
