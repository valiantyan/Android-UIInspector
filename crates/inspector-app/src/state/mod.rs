pub mod adb_commands;
mod discovery;
mod events;
pub mod network;
pub mod network_export;
pub mod network_export_stream;
pub mod optimistic;
pub mod properties;
pub mod property_format;
pub mod render_profiler;
pub mod screenshot;
mod session;
mod snapshot;
pub mod source;
pub mod stores;
pub mod supervisor;
pub mod tree_model;

pub use adb_commands::{
    AdbHistoryEntry, AdbOutputBuffer, AdbRunState, PendingAdbExecution, default_downloads_dir,
};
pub use network::NetworkRingBuffer;
pub use stores::{
    ActivePropertyEditor, AdbSignal, AppScreen, BusyOp, CanvasHoverState, ClickToEditSlotState,
    EditDiffRecord, LogFilter, NetworkSignal, OptimisticEditStore, PageBadge, PanelMask,
    PendingRefresh, SelectionStore, SessionStore, SnapshotStore, SourceConfigStore, StatusLevel,
    StatusLogStore, TreeQuickFilter, WakeSignal, is_tree_filtering_state,
};

use crate::views;
use crate::views::adb_window::AdbWindowView;
use crate::views::canvas_overlay::{CanvasHoverOverlay, CanvasOverlayGeometry, ColorReadoutBadge};
use crate::views::hierarchy_tree::HierarchyTreePanel;
use crate::views::network_window::NetworkWindowView;
use crate::views::optimistic_overlay::OptimisticCanvasOverlay;
use crate::views::property_panel::PropertyPanel;
use crate::views::screen_canvas::ScreenCanvasPanel;
use crate::views::status_bar::{STATUS_BAR_HEIGHT_PX, StatusBarPanel};
use crate::views::theme::{GlassPalette, GlassThemeMode, apply_gpui_theme};
use crate::views::toolbar::{TOOLBAR_HEIGHT_PX, ToolbarPanel};
use crate::views::ui::{InputEvent, InputState, h_resizable, resizable_panel};
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render, Styled,
    Subscription, UniformListScrollHandle, Window, WindowHandle, div, px,
};
use inspector_adb::{
    AdbLogEntry, ConnectionMode, DeviceRegistry, DeviceRegistryEvent, InspectorSession, LogLevel,
    LogcatWatcher, SessionEvent, set_custom_adb_path,
};
use inspector_source::SourceConfig;
use render_profiler::{embed_cached_bar, embed_cached_fill};
use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use tree_model::{
    CachedTreeModel, DebounceDecision, SearchDebounceState, TREE_SEARCH_DEBOUNCE,
    first_visible_child_id, has_visible_children, matching_node_ids, visible_node_ids,
    visible_parent_id,
};

pub struct InspectorApp {
    // 6 clean UI-agnostic domain stores
    pub session: SessionStore,
    pub snapshot: SnapshotStore,
    pub selection: SelectionStore,
    pub edits: OptimisticEditStore,
    pub status_log: StatusLogStore,
    pub config: SourceConfigStore,

    // Persistent DeviceRegistry & async wakeup pump (0 forwarding OS threads)
    pub(crate) device_registry: Option<Arc<DeviceRegistry>>,
    pub(crate) device_registry_rx: Option<mpsc::Receiver<DeviceRegistryEvent>>,
    pub(crate) event_rx: Option<mpsc::Receiver<SessionEvent>>,
    pub(crate) logcat_watcher: Option<LogcatWatcher>,
    pub(crate) logcat_serial: Option<String>,
    pub(crate) logcat_rx: Option<mpsc::Receiver<AdbLogEntry>>,
    pub(crate) wake_tx: async_channel::Sender<WakeSignal>,
    pub(crate) wake_rx: async_channel::Receiver<WakeSignal>,

    // Standalone Network & ADB window state + isolated signal entities
    pub network_buffer: NetworkRingBuffer,
    pub network_capturing: bool,
    pub network_hooked_okhttp_count: u32,
    pub network_version: u64,
    pub network_session_epoch: u64,
    pub network_signal: Entity<NetworkSignal>,
    pub network_window: Option<WindowHandle<NetworkWindowView>>,
    pub network_window_visible: bool,
    pub last_network_reopen_us: Option<u64>,

    pub adb_window: Option<WindowHandle<AdbWindowView>>,
    pub adb_window_visible: bool,
    pub last_adb_reopen_us: Option<u64>,
    pub adb_history: VecDeque<Arc<AdbHistoryEntry>>,
    pub adb_history_version: u64,
    pub adb_favorites_version: u64,
    pub adb_signal: Entity<AdbSignal>,

    // Isolated high-frequency hover / color-picker / `< 1 ms` optimistic overlay entities
    pub canvas_hover: Entity<CanvasHoverState>,
    pub canvas_overlay_geom: Rc<Cell<CanvasOverlayGeometry>>,
    pub canvas_hover_overlay: Entity<CanvasHoverOverlay>,
    pub optimistic_overlay_state: Entity<optimistic::OptimisticOverlayState>,
    pub optimistic_canvas_overlay: Entity<OptimisticCanvasOverlay>,
    pub color_readout_badge: Entity<ColorReadoutBadge>,

    // 5 definite-size `.cached()` render-firewall panels
    pub toolbar_panel: Entity<ToolbarPanel>,
    pub screen_canvas_panel: Entity<ScreenCanvasPanel>,
    pub hierarchy_tree_panel: Entity<HierarchyTreePanel>,
    pub property_panel: Entity<PropertyPanel>,
    pub status_bar_panel: Entity<StatusBarPanel>,

    // Toolbar popover visibility flags
    pub show_process_switcher: bool,
    pub show_source_menu: bool,
    pub show_ide_menu: bool,
    pub show_readonly_reason_popover: bool,

    // Shared UI handles & inputs
    pub tree_uniform_scroll: UniformListScrollHandle,
    pub log_uniform_scroll: UniformListScrollHandle,
    pub screen_render_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub canvas_container_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub root_focus_handle: FocusHandle,
    pub tree_search_input: Entity<InputState>,
    pub(crate) _tree_search_sub: Subscription,
    pub wireless_connect_input: Entity<InputState>,
    pub(crate) _wireless_connect_sub: Subscription,
}

impl InspectorApp {
    pub fn is_busy(&self) -> bool {
        self.session.busy_op != BusyOp::Idle
    }

    pub fn connection_mode(&self) -> Option<&ConnectionMode> {
        self.session.session.as_deref().map(InspectorSession::mode)
    }

    pub fn probe_mismatch_warning(&self) -> Option<&str> {
        self.session
            .session
            .as_deref()
            .and_then(InspectorSession::probe_mismatch)
    }

    /// Targeted `.cached()` panel invalidator: notifies ONLY the panels listed in `mask` so
    /// unaffected sibling panels hit GPUI `reuse_prepaint` / `reuse_paint` at `0.00 ms`.
    pub fn notify_panels(&self, mask: PanelMask, cx: &mut Context<Self>) {
        if mask.contains(PanelMask::TOOLBAR) {
            self.toolbar_panel.update(cx, |_, cx| cx.notify());
        }
        if mask.contains(PanelMask::CANVAS) {
            self.screen_canvas_panel.update(cx, |_, cx| cx.notify());
        }
        if mask.contains(PanelMask::TREE) {
            self.hierarchy_tree_panel.update(cx, |_, cx| cx.notify());
        }
        if mask.contains(PanelMask::PROPERTY) {
            self.property_panel.update(cx, |_, cx| cx.notify());
        }
        if mask.contains(PanelMask::STATUS) {
            self.status_bar_panel.update(cx, |_, cx| cx.notify());
        }
        if mask.contains(PanelMask::SHELL) {
            cx.notify();
        }
    }

    pub(crate) fn notify_adb_signal(&self, cx: &mut Context<Self>) {
        let next = AdbSignal {
            devices_version: self.session.devices_version,
            history_version: self.adb_history_version,
            favorites_version: self.adb_favorites_version,
            theme_version: self.config.theme_version,
            active_package_version: self.session.active_package_version,
        };
        let sig = self.adb_signal.clone();
        sig.update(cx, |s, cx| {
            if *s != next {
                *s = next;
                cx.notify();
            }
        });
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
        &self.status_log.status_text
    }

    pub fn status_level(&self) -> StatusLevel {
        self.status_log.status_level
    }

    pub fn set_status(&mut self, level: StatusLevel, msg: impl Into<String>) {
        self.status_log.status_level = level;
        self.status_log.status_text = msg.into();
    }

    pub fn sync_auto_refresh_to_session(&self, cx: &mut Context<Self>) {
        let Some(session) = self.session.session.clone() else {
            return;
        };
        if !session.supports_auto_sync() {
            return;
        }
        let enabled = self.session.auto_refresh;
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
        self.notify_panels(PanelMask::STATUS, cx);
    }

    pub fn close_popovers(&mut self) {
        self.selection.canvas_hit_menu = None;
        self.show_process_switcher = false;
        self.show_source_menu = false;
        self.show_ide_menu = false;
        self.show_readonly_reason_popover = false;
    }

    pub fn is_tree_filtering(&self) -> bool {
        is_tree_filtering_state(
            &self.selection.tree_filter_text,
            self.selection.tree_quick_filter,
        )
    }

    pub fn palette(&self) -> GlassPalette {
        self.config.glass_theme.palette()
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.config.glass_theme = self.config.glass_theme.toggled();
        self.config.theme_version = self.config.theme_version.wrapping_add(1);
        self.config.source_config.theme_mode =
            Some(self.config.glass_theme.as_config_str().to_string());
        apply_gpui_theme(self.config.glass_theme, cx);
        self.save_source_config(cx);
        self.notify_adb_signal(cx);
        self.notify_network_signal(cx);
        self.notify_panels(PanelMask::ALL, cx);
    }

    pub fn toggle_dp_unit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selection.use_dp_unit = !self.selection.use_dp_unit;
        self.config.source_config.use_dp_unit = self.selection.use_dp_unit;
        self.save_source_config(cx);
        self.sync_active_property_editor_after_snapshot(window, cx);
        self.notify_panels(PanelMask::CANVAS | PanelMask::PROPERTY, cx);
    }

    pub fn copy_to_clipboard(&mut self, text: &str, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        self.set_status(StatusLevel::Success, format!("已复制{label}: {text}"));
        self.notify_panels(PanelMask::STATUS, cx);
    }

    pub fn clear_tree_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_non_empty = !self.selection.tree_filter_text.is_empty()
            || !self.tree_search_input.read(cx).value().is_empty();
        self.selection.tree_search_debounce.clear();
        self.selection.tree_filter_text.clear();
        self.selection.tree_quick_filter = TreeQuickFilter::All;
        if was_non_empty {
            self.tree_search_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        self.root_focus_handle.focus(window, cx);
        self.notify_panels(PanelMask::TREE, cx);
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
        self.selection
            .active_prop_editor
            .as_ref()
            .is_some_and(|e| e.input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let cmd_or_ctrl = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;

        if cmd_or_ctrl && key.eq_ignore_ascii_case("r") {
            match self.session.screen {
                AppScreen::Workspace => self.refresh_snapshot(None, window, cx),
                AppScreen::Launcher => {
                    if !self.is_busy() {
                        self.refresh_devices(cx);
                    }
                }
                AppScreen::SetupGuide => {
                    if !self.session.adb_health_checking {
                        self.run_adb_health_check(window, cx, self.session.adb_gate_blocked);
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        if cmd_or_ctrl
            && key.eq_ignore_ascii_case("f")
            && self.session.screen == AppScreen::Workspace
        {
            self.tree_search_input
                .update(cx, |inp, cx| inp.focus(window, cx));
            cx.stop_propagation();
            return;
        }

        if cmd_or_ctrl
            && key.eq_ignore_ascii_case("g")
            && self.session.screen == AppScreen::Workspace
        {
            self.flush_tree_search_debounce(cx);
            let matches = matching_node_ids(&self.selection.cached_tree, &self.tree_build_params());
            if !matches.is_empty() {
                let backwards = ev.keystroke.modifiers.shift;
                let cur_idx = self
                    .selection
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
                self.notify_panels(PanelMask::STATUS, cx);
                cx.stop_propagation();
                return;
            }
        }

        if key == "escape" {
            if self.selection.color_picker_active {
                self.selection.color_picker_active = false;
                self.canvas_hover.update(cx, |s, cx| {
                    s.color_picker_active = false;
                    s.picked_color_hex = None;
                    cx.notify();
                });
                self.set_status(StatusLevel::Info, "已退出取色模式");
                self.notify_panels(PanelMask::CANVAS | PanelMask::STATUS, cx);
                cx.stop_propagation();
                return;
            }
            if self.selection.canvas_hit_menu.is_some()
                || self.show_process_switcher
                || self.show_source_menu
                || self.show_ide_menu
                || self.show_readonly_reason_popover
                || self.edits.show_diff_drawer
            {
                let mut mask = PanelMask::NONE;
                if self.selection.canvas_hit_menu.is_some() {
                    mask = mask | PanelMask::CANVAS;
                }
                if self.show_process_switcher
                    || self.show_source_menu
                    || self.show_ide_menu
                    || self.show_readonly_reason_popover
                {
                    mask = mask | PanelMask::TOOLBAR;
                }
                if self.edits.show_diff_drawer {
                    mask = mask | PanelMask::SHELL | PanelMask::PROPERTY;
                }
                self.close_popovers();
                self.edits.show_diff_drawer = false;
                self.notify_panels(mask, cx);
                cx.stop_propagation();
                return;
            }
            if self.is_tree_filtering() || self.selection.tree_search_debounce.has_pending() {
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
                cx.stop_propagation();
                return;
            }
            if self.status_log.show_log_panel {
                self.status_log.show_log_panel = false;
                self.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
                cx.stop_propagation();
                return;
            }
        }

        // Pressing Enter / Down in the tree search box flushes any pending 50ms debounce and jumps
        // to the first matching hit (not root container).
        if self.session.screen == AppScreen::Workspace
            && (key == "enter" || key == "down")
            && self
                .tree_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.flush_tree_search_debounce(cx);
            let params = self.tree_build_params();
            let first_hit = if self.is_tree_filtering() {
                matching_node_ids(&self.selection.cached_tree, &params)
                    .first()
                    .copied()
            } else {
                visible_node_ids(&self.selection.cached_tree, &params)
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

        if self.is_any_text_input_focused(window, cx) {
            return;
        }

        if self.session.screen == AppScreen::Launcher {
            match key {
                "enter" => {
                    if !self.is_busy()
                        && self.session.selected_device_idx.is_some()
                        && self.session.selected_process_idx.is_some()
                    {
                        self.start_debugging(window, cx);
                        cx.stop_propagation();
                    }
                }
                "up" | "down" if !self.session.processes.is_empty() => {
                    let next = match self.session.selected_process_idx {
                        Some(i) if key == "up" => i.saturating_sub(1),
                        Some(i) => (i + 1).min(self.session.processes.len() - 1),
                        None => 0,
                    };
                    self.select_launch_process(next, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }

        if self.session.screen != AppScreen::Workspace {
            return;
        }

        let filtering = self.is_tree_filtering();
        match key {
            "up" | "down" => {
                let ids = visible_node_ids(&self.selection.cached_tree, &self.tree_build_params());
                if ids.is_empty() {
                    return;
                }
                let next_id = match self
                    .selection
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
                if let Some(id) = self.selection.selected_node_id {
                    let has_vis_children = self.selected_node().is_some_and(|n| {
                        has_visible_children(n, self.selection.hide_invisible_nodes)
                    });
                    if has_vis_children && !self.selection.collapsed_nodes.contains(&id) {
                        self.selection.collapsed_nodes.insert(id);
                        self.selection.collapsed_gen = self.selection.collapsed_gen.wrapping_add(1);
                        self.notify_panels(PanelMask::TREE, cx);
                    } else if let Some(parent_id) = visible_parent_id(
                        self.snapshot.snapshot.as_deref(),
                        self.selection.compact_system_tree,
                        self.selection.selected_node_id,
                        id,
                    ) {
                        self.select_node(parent_id, window, cx);
                    }
                    cx.stop_propagation();
                }
            }
            "right" if !filtering => {
                if let Some(id) = self.selection.selected_node_id {
                    if self.selection.collapsed_nodes.remove(&id) {
                        self.selection.collapsed_gen = self.selection.collapsed_gen.wrapping_add(1);
                        self.notify_panels(PanelMask::TREE, cx);
                        cx.stop_propagation();
                    } else if let Some(first_child) = self.selected_node().and_then(|n| {
                        first_visible_child_id(n, self.selection.hide_invisible_nodes)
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
        Self::new_inner(window, cx, true)
    }

    /// Creates an offline `InspectorApp` without spawning ADB device watchers or initial health
    /// checks (used by `examples/verify_render_isolation.rs` for deterministic Metal profiling).
    pub fn new_offline(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_inner(window, cx, false)
    }

    fn new_inner(window: &mut Window, cx: &mut Context<Self>, start_background: bool) -> Self {
        let config_path = SourceConfig::default_config_path();
        let source_config = if start_background {
            config_path
                .as_deref()
                .map(SourceConfig::load_from)
                .unwrap_or_default()
        } else {
            SourceConfig::default()
        };
        if start_background && let Some(adb) = &source_config.custom_adb_path {
            set_custom_adb_path(Some(adb.clone()));
        }
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let (device_registry, device_registry_rx) = if start_background {
            let (reg, rx) =
                DeviceRegistry::start(Some(events::make_wake_callback(wake_tx.clone())));
            (Some(reg), Some(rx))
        } else {
            (None, None)
        };

        let canvas_hover = cx.new(|_| CanvasHoverState::default());
        let canvas_overlay_geom = Rc::new(Cell::new(CanvasOverlayGeometry::default()));
        let app_entity = cx.entity();
        let canvas_hover_overlay = cx.new(|cx| {
            CanvasHoverOverlay::new(
                app_entity.clone(),
                canvas_hover.clone(),
                canvas_overlay_geom.clone(),
                cx,
            )
        });
        let optimistic_overlay_state = cx.new(|_| optimistic::OptimisticOverlayState::default());
        let optimistic_canvas_overlay = cx.new(|cx| {
            OptimisticCanvasOverlay::new(
                optimistic_overlay_state.clone(),
                canvas_overlay_geom.clone(),
                cx,
            )
        });
        let color_readout_badge =
            cx.new(|cx| ColorReadoutBadge::new(app_entity.clone(), canvas_hover.clone(), cx));

        let toolbar_panel = cx.new(|_| ToolbarPanel::new(app_entity.clone()));
        let screen_canvas_panel = cx.new(|_| ScreenCanvasPanel::new(app_entity.clone()));
        let hierarchy_tree_panel = cx.new(|_| HierarchyTreePanel::new(app_entity.clone()));
        let property_panel = cx.new(|_| PropertyPanel::new(app_entity.clone()));
        let status_bar_panel = cx.new(|_| StatusBarPanel::new(app_entity.clone()));

        let network_signal = cx.new(|_| NetworkSignal {
            capturing: true,
            ..Default::default()
        });
        let adb_signal = cx.new(|_| AdbSignal::default());

        let tree_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索 ID / 类名 / 文案 (⌘F)"));
        let tree_search_sub = cx.subscribe(&tree_search_input, |this, state, ev, cx| {
            if matches!(ev, InputEvent::Change) {
                let next = state.read(cx).value().to_string();
                match this.selection.tree_search_debounce.on_input_change(next) {
                    DebounceDecision::CommitNow(val) => {
                        this.commit_tree_filter_text(val, cx);
                    }
                    DebounceDecision::Schedule(gen_id) => {
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(TREE_SEARCH_DEBOUNCE).await;
                            let _ = this.update(cx, |this, cx| {
                                if let Some(committed) =
                                    this.selection.tree_search_debounce.fire_if_current(gen_id)
                                {
                                    this.commit_tree_filter_text(committed, cx);
                                }
                            });
                        })
                        .detach();
                    }
                }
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

        let last_connected_pkg = source_config.last_package_name.clone();
        let compact_system_tree = source_config.compact_system_tree;
        let hide_invisible_nodes = source_config.hide_invisible_nodes;
        let show_all_bounds = source_config.show_all_bounds;
        let auto_refresh = source_config.auto_refresh;
        let use_dp_unit = source_config.use_dp_unit;
        let optimistic_rendering = source_config.optimistic_rendering;

        let mut app = Self {
            session: SessionStore {
                screen: AppScreen::Launcher,
                devices: Vec::new(),
                selected_device_idx: None,
                all_processes: Vec::new(),
                processes: Vec::new(),
                show_release_apps: false,
                selected_process_idx: None,
                last_connected_pkg,
                last_scan_error: None,
                adb_health: None,
                adb_health_checking: start_background,
                adb_gate_blocked: false,
                session: None,
                auto_refresh,
                busy_op: BusyOp::Idle,
                pending_refresh: None,
                scan_gen: 0,
                session_gen: 0,
                wireless_connecting: false,
                adb_restarting: false,
                devices_version: 0,
                active_package_version: 0,
                supervisor: supervisor::SessionSupervisor::default(),
            },
            snapshot: SnapshotStore::default(),
            selection: SelectionStore {
                selected_node_id: None,
                collapsed_nodes: HashSet::new(),
                collapsed_gen: 0,
                compact_system_tree,
                hide_invisible_nodes,
                tree_quick_filter: TreeQuickFilter::All,
                tree_filter_text: String::new(),
                tree_search_debounce: SearchDebounceState::default(),
                cached_tree: CachedTreeModel::default(),
                pending_scroll_to_selected: false,
                show_all_bounds,
                canvas_zoom: None,
                color_picker_active: false,
                use_dp_unit,
                canvas_hit_menu: None,
                active_prop_editor: None,
                click_to_edit_slot: ClickToEditSlotState::default(),
            },
            edits: OptimisticEditStore {
                optimistic_rendering,
                ..Default::default()
            },
            status_log: StatusLogStore {
                adb_logs: VecDeque::new(),
                unread_error_count: 0,
                show_log_panel: false,
                log_filter: LogFilter::All,
                pending_log_scroll_bottom: false,
                status_text: "正在扫描已连接的 Android 设备...".to_string(),
                status_level: StatusLevel::Info,
            },
            config: SourceConfigStore {
                source_config,
                source_root_cache: source::SourceRootValidityCache::default(),
                source_root_validate_gen: 0,
                source_index: None,
                source_index_building_root: None,
                config_path: start_background.then_some(config_path).flatten(),
                installed_ides: Vec::new(),
                glass_theme,
                theme_version: 0,
            },
            device_registry,
            device_registry_rx,
            event_rx: None,
            logcat_watcher: None,
            logcat_serial: None,
            logcat_rx: None,
            wake_tx,
            wake_rx,
            network_buffer: NetworkRingBuffer::new(),
            network_capturing: true,
            network_hooked_okhttp_count: 0,
            network_version: 0,
            network_session_epoch: 0,
            network_signal,
            network_window: None,
            network_window_visible: false,
            last_network_reopen_us: None,
            adb_window: None,
            adb_window_visible: false,
            last_adb_reopen_us: None,
            adb_history: VecDeque::new(),
            adb_history_version: 0,
            adb_favorites_version: 0,
            adb_signal,
            canvas_hover,
            canvas_overlay_geom,
            canvas_hover_overlay,
            optimistic_overlay_state,
            optimistic_canvas_overlay,
            color_readout_badge,
            toolbar_panel,
            screen_canvas_panel,
            hierarchy_tree_panel,
            property_panel,
            status_bar_panel,
            show_process_switcher: false,
            show_source_menu: false,
            show_ide_menu: false,
            show_readonly_reason_popover: false,
            tree_uniform_scroll: UniformListScrollHandle::new(),
            log_uniform_scroll: UniformListScrollHandle::new(),
            screen_render_bounds: Rc::new(Cell::new(None)),
            canvas_container_bounds: Rc::new(Cell::new(None)),
            root_focus_handle,
            tree_search_input,
            _tree_search_sub: tree_search_sub,
            wireless_connect_input,
            _wireless_connect_sub: wireless_connect_sub,
        };

        app.root_focus_handle.focus(window, cx);
        if start_background {
            app.refresh_installed_ides_async(cx);
            app.refresh_source_root_validity(false, cx);
            app.run_startup_pipeline(cx);
            app.start_event_pump(window, cx);
        }
        app
    }
}

impl Drop for InspectorApp {
    fn drop(&mut self) {
        if let Some(reg) = &self.device_registry {
            reg.stop();
        }
    }
}

impl Render for InspectorApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette();

        let body = match self.session.screen {
            AppScreen::SetupGuide => {
                views::setup_guide::render(self, window, cx).into_any_element()
            }
            AppScreen::Launcher => views::launcher::render(self, window, cx).into_any_element(),
            AppScreen::Workspace => div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .child(embed_cached_bar(
                    self.toolbar_panel.clone(),
                    TOOLBAR_HEIGHT_PX,
                    window,
                ))
                .child(
                    div().flex_1().min_h(px(0.0)).min_w(px(0.0)).p_2p5().child(
                        h_resizable("workspace-split")
                            .child(
                                resizable_panel()
                                    .size(px(340.0))
                                    .size_range(px(220.0)..px(680.0))
                                    .child(div().size_full().pr_1p5().child(embed_cached_fill(
                                        self.screen_canvas_panel.clone(),
                                        window,
                                    ))),
                            )
                            .child(resizable_panel().size_range(px(220.0)..px(960.0)).child(
                                div().size_full().px_1p5().child(embed_cached_fill(
                                    self.hierarchy_tree_panel.clone(),
                                    window,
                                )),
                            ))
                            .child(
                                resizable_panel()
                                    .size(px(400.0))
                                    .size_range(px(280.0)..px(760.0))
                                    .child(div().size_full().pl_1p5().child(embed_cached_fill(
                                        self.property_panel.clone(),
                                        window,
                                    ))),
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
                self.edits
                    .show_diff_drawer
                    .then(|| views::diff_drawer::render(self, cx)),
            )
            .children(
                self.status_log
                    .show_log_panel
                    .then(|| views::log_panel::render_drawer(self, cx)),
            )
            .child(embed_cached_bar(
                self.status_bar_panel.clone(),
                STATUS_BAR_HEIGHT_PX,
                window,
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
