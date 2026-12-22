mod events;
mod properties;
mod session;
mod source;

use crate::views;
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render, RenderImage,
    Role, ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Window, div, px, rgb,
};
use gpui_component::input::{InputEvent, InputState};
use inspector_adb::{
    AdbLogEntry, ConnectionMode, DeviceInfo, InspectorSession, LogcatWatcher, ProcessInfo,
    SessionEvent,
};
use inspector_protocol::{PropertyValue, Snapshot};
use inspector_source::{SourceConfig, SourceIndex};
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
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
    pub processes: Vec<ProcessInfo>,
    pub selected_process_idx: Option<usize>,
    pub last_connected_pkg: Option<String>,

    pub session: Option<Arc<InspectorSession>>,
    pub(crate) event_rx: Option<mpsc::Receiver<SessionEvent>>,

    pub(crate) logcat_watcher: Option<LogcatWatcher>,
    pub(crate) logcat_serial: Option<String>,
    pub(crate) logcat_rx: Option<mpsc::Receiver<AdbLogEntry>>,
    pub adb_logs: VecDeque<AdbLogEntry>,
    pub unread_error_count: usize,
    pub show_log_panel: bool,

    pub snapshot: Option<Snapshot>,
    pub cached_page_badges: Vec<PageBadge>,
    pub screenshot_image: Option<Arc<RenderImage>>,
    pub selected_node_id: Option<u64>,
    pub hover_node_id: Option<u64>,
    pub collapsed_nodes: HashSet<u64>,
    pub compact_system_tree: bool,
    pub hide_invisible_nodes: bool,
    pub tree_scroll_handle: ScrollHandle,
    pub pending_scroll_to_selected: bool,
    pub show_all_bounds: bool,
    pub auto_refresh: bool,
    pub dirty_edits: bool,
    pub dirty_nodes: HashSet<u64>,
    pub busy_op: BusyOp,
    pub(crate) pending_refresh: Option<PendingRefresh>,
    pub(crate) scan_gen: u64,
    pub(crate) session_gen: u64,
    pub status_text: String,

    pub screen_render_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub canvas_container_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub root_focus_handle: FocusHandle,

    pub tree_search_input: Entity<InputState>,
    pub(crate) _tree_search_sub: Subscription,
    pub tree_filter_text: String,

    pub source_config: SourceConfig,
    pub(crate) source_index: Option<Arc<SourceIndex>>,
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

    pub fn copy_to_clipboard(&mut self, text: &str, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        self.status_text = format!("已复制{label}: {text}");
        cx.notify();
    }

    pub fn clear_tree_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_filter_text.is_empty() {
            return;
        }
        self.tree_filter_text.clear();
        self.tree_search_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        cx.notify();
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        if self
            .tree_search_input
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
                        self.refresh_devices(window, cx);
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

        if key == "escape" {
            if !self.tree_filter_text.is_empty() {
                self.clear_tree_filter(window, cx);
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

        // Do not hijack arrow/Enter keys while typing in an input box
        if self.is_any_text_input_focused(window, cx) {
            return;
        }

        if self.screen == AppScreen::Launcher && key == "enter" {
            if !self.is_busy()
                && self.selected_device_idx.is_some()
                && self.selected_process_idx.is_some()
            {
                self.start_debugging(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        if self.screen != AppScreen::Workspace {
            return;
        }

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
            "left" => {
                if let Some(id) = self.selected_node_id {
                    let has_children = self.selected_node().is_some_and(|n| !n.children.is_empty());
                    if has_children && !self.collapsed_nodes.contains(&id) {
                        self.collapsed_nodes.insert(id);
                        cx.notify();
                    } else if let Some(parent_id) = self
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.ancestor_ids(id).first().copied())
                    {
                        self.select_node(parent_id, window, cx);
                    }
                    cx.stop_propagation();
                }
            }
            "right" => {
                if let Some(id) = self.selected_node_id {
                    if self.collapsed_nodes.remove(&id) {
                        cx.notify();
                        cx.stop_propagation();
                    } else if let Some(first_child) = self
                        .selected_node()
                        .and_then(|n| n.children.first())
                        .map(|c| c.node_id)
                    {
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

        let tree_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索 ID / 类名 / 文案 (⌘F)"));
        let tree_search_sub = cx.subscribe(&tree_search_input, |this, state, ev, cx| {
            if matches!(ev, InputEvent::Change) {
                this.tree_filter_text = state.read(cx).value().to_string();
                cx.notify();
            }
        });

        let root_focus_handle = cx.focus_handle();

        let mut app = Self {
            screen: AppScreen::Launcher,
            devices: Vec::new(),
            selected_device_idx: None,
            processes: Vec::new(),
            selected_process_idx: None,
            last_connected_pkg: None,
            session: None,
            event_rx: None,
            logcat_watcher: None,
            logcat_serial: None,
            logcat_rx: None,
            adb_logs: VecDeque::new(),
            unread_error_count: 0,
            show_log_panel: false,
            snapshot: None,
            cached_page_badges: Vec::new(),
            screenshot_image: None,
            selected_node_id: None,
            hover_node_id: None,
            collapsed_nodes: HashSet::new(),
            compact_system_tree: true,
            hide_invisible_nodes: false,
            tree_scroll_handle: ScrollHandle::new(),
            pending_scroll_to_selected: false,
            show_all_bounds: false,
            auto_refresh: true,
            dirty_edits: false,
            dirty_nodes: HashSet::new(),
            busy_op: BusyOp::Idle,
            pending_refresh: None,
            scan_gen: 0,
            session_gen: 0,
            status_text: "正在扫描已连接的 Android 设备...".to_string(),
            screen_render_bounds: Rc::new(Cell::new(None)),
            canvas_container_bounds: Rc::new(Cell::new(None)),
            root_focus_handle,
            tree_search_input,
            _tree_search_sub: tree_search_sub,
            tree_filter_text: String::new(),
            source_config,
            source_index: None,
            config_path,
            prop_editors: HashMap::new(),
            prop_editor_node_id: None,
            invalid_prop_keys: HashSet::new(),
        };

        app.root_focus_handle.focus(window, cx);
        app.refresh_devices(window, cx);
        app.start_event_pump(window, cx);
        app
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
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .gap_2()
                        .p_2()
                        .child(views::screen_canvas::render(self, cx))
                        .child(views::hierarchy_tree::render(self, cx))
                        .child(views::property_panel::render(self, window, cx)),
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
                    .gap_2()
                    .bg(rgb(0x020617))
                    .border_t_1()
                    .border_color(rgb(0x1e293b))
                    .text_xs()
                    .text_color(rgb(0x94a3b8))
                    .child(
                        div()
                            .id("status-bar-text")
                            .role(Role::Status)
                            .accessibility_id("status-bar-text")
                            .aria_label(self.status_text.clone())
                            .min_w_0()
                            .truncate()
                            .child(self.status_text.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child({
                                let hint_text = if self.dirty_edits {
                                    "● 存在内存热修改"
                                } else {
                                    "⌘R 刷新 · ⌘F 搜索 · ↑↓ 遍历"
                                };
                                div()
                                    .id("status-dirty-indicator")
                                    .role(Role::Status)
                                    .accessibility_id("status-dirty-indicator")
                                    .aria_label(hint_text)
                                    .child(hint_text)
                            })
                            .child(
                                div()
                                    .id("btn-toggle-adb-logs")
                                    .role(Role::Button)
                                    .accessibility_id("btn-toggle-adb-logs")
                                    .aria_label(log_btn_text.clone())
                                    .aria_expanded(self.show_log_panel)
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
