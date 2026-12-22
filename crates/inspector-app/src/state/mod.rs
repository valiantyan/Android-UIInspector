mod events;
mod properties;
mod session;
mod source;

use crate::views;
use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, RenderImage, ScrollHandle, StatefulInteractiveElement, Styled, Subscription,
    Window, div, px, rgb,
};
use gpui_component::input::{InputEvent, InputState};
use inspector_adb::{
    AdbLogEntry, ConnectionMode, DeviceInfo, InspectorSession, LogcatWatcher, ProcessInfo,
    SessionEvent,
};
use inspector_protocol::{PropertyValue, Snapshot};
use inspector_source::SourceConfig;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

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
    pub(crate) event_rx: Option<mpsc::Receiver<SessionEvent>>,

    pub(crate) logcat_watcher: Option<LogcatWatcher>,
    pub(crate) logcat_serial: Option<String>,
    pub(crate) logcat_rx: Option<mpsc::Receiver<AdbLogEntry>>,
    pub adb_logs: VecDeque<AdbLogEntry>,
    pub unread_error_count: usize,
    pub show_log_panel: bool,

    pub snapshot: Option<Snapshot>,
    pub screenshot_image: Option<Arc<RenderImage>>,
    pub selected_node_id: Option<u64>,
    pub collapsed_nodes: HashSet<u64>,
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

    pub screen_render_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,

    pub tree_search_input: Entity<InputState>,
    pub(crate) _tree_search_sub: Subscription,
    pub tree_filter_text: String,

    pub source_config: SourceConfig,
    pub(crate) config_path: Option<PathBuf>,

    pub prop_editors: HashMap<String, PropertyEditorEntry>,
    pub prop_editor_node_id: Option<u64>,
}

impl InspectorApp {
    pub fn is_busy(&self) -> bool {
        self.busy_op != BusyOp::Idle
    }

    pub fn connection_mode(&self) -> Option<&ConnectionMode> {
        self.session.as_deref().map(InspectorSession::mode)
    }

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
            event_rx: None,
            logcat_watcher: None,
            logcat_serial: None,
            logcat_rx: None,
            adb_logs: VecDeque::new(),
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
            dirty_nodes: HashSet::new(),
            busy_op: BusyOp::Idle,
            pending_refresh: None,
            scan_gen: 0,
            session_gen: 0,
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
