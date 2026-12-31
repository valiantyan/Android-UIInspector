mod export;
mod export_stream;
mod json_tree;
mod request_card;
mod response_view;
mod store;

use self::export::{render_export_control, render_reveal_export_btn};
use self::json_tree::{ListSyncAction, MethodFilter};
use self::request_card::{CardRenderCtx, render_empty_list, render_request_card};
use self::store::{
    CachedResponseBody, NetworkWindowStore, ResponseCacheLookup, parse_response_body,
};
use crate::state::InspectorApp;
use crate::views::action_btn;
use crate::views::glass_chrome::{
    TOAST_AUTO_DISMISS, ToastTone, glass_icon_btn, glass_segment_item, window_status_bar,
    window_titlebar_frame,
};
use crate::views::theme::{
    GlassBtnKind, GlassPalette, GlassThemeMode, GlassType, glass_chip, glass_segment_track,
    theme_toggle_pill,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, ListAlignment, ListOffset, ListState,
    ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, div, list, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use inspector_adb::ConnectionMode;
use inspector_protocol::{NetworkRecord, format_byte_size};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

const COLLAPSED_CARD_ESTIMATE_H: f32 = 108.0;
const LIST_OVERDRAW_PX: f32 = 240.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ObservedAppState {
    network_version: u64,
    network_capturing: bool,
    hooked_okhttp_count: u32,
    is_connected: bool,
    is_read_only: bool,
    network_session_epoch: u64,
    glass_theme: GlassThemeMode,
    selected_process_idx: Option<usize>,
    has_snapshot: bool,
}

impl ObservedAppState {
    fn from_app(app: &InspectorApp) -> Self {
        Self {
            network_version: app.network_version,
            network_capturing: app.network_capturing,
            hooked_okhttp_count: app.network_hooked_okhttp_count,
            is_connected: app.session.is_some(),
            is_read_only: matches!(
                app.connection_mode(),
                Some(ConnectionMode::ReadOnlyFallback { .. })
            ),
            network_session_epoch: app.network_session_epoch,
            glass_theme: app.glass_theme,
            selected_process_idx: app.selected_process_idx,
            has_snapshot: app.snapshot.is_some(),
        }
    }
}

struct AppSnapshot {
    p: GlassPalette,
    glass_theme: GlassThemeMode,
    network_session_epoch: u64,
    is_read_only: bool,
    is_connected: bool,
    capturing: bool,
    hooked_okhttp_count: u32,
    total_records: usize,
    total_body_bytes: usize,
    target_label: String,
    live_records: Vec<Arc<NetworkRecord>>,
}

pub struct NetworkWindowView {
    app: Entity<InspectorApp>,
    _app_obs: Subscription,
    _net_sig_obs: Subscription,
    observed_app: ObservedAppState,
    focus_handle: FocusHandle,
    search_input: Entity<InputState>,
    _search_sub: Subscription,
    last_match_count: usize,
    store: NetworkWindowStore,
    list_state: ListState,
    resp_scroll_handles: HashMap<u64, UniformListScrollHandle>,
    curl_scroll_handles: HashMap<u64, UniformListScrollHandle>,
}

impl Focusable for NetworkWindowView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl NetworkWindowView {
    pub fn new(app: Entity<InspectorApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_observed = ObservedAppState::from_app(app.read(cx));
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let net_sig = app.read(cx).network_signal.clone();
        let net_sig_obs = cx.observe(&net_sig, |this, _, cx| {
            let next = ObservedAppState::from_app(this.app.read(cx));
            if next != this.observed_app {
                this.observed_app = next;
                cx.notify();
            }
        });
        let app_obs = cx.observe(&app, |this, app, cx| {
            let next = ObservedAppState::from_app(app.read(cx));
            if next != this.observed_app {
                this.observed_app = next;
                cx.notify();
            }
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("模糊搜索接口 URL（如 messages/unread）...")
        });
        let search_sub = cx.subscribe(&search_input, |this, inp, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                this.store.search_text = inp.read(cx).value().to_string();
                this.store.active_match_cursor = 0;
                this.store.pending_scroll_to_match = !this.store.search_text.trim().is_empty();
                cx.notify();
            }
            InputEvent::PressEnter { shift, .. } if !this.store.search_text.trim().is_empty() => {
                this.step_match(!shift, cx);
            }
            _ => {}
        });

        Self {
            app,
            _app_obs: app_obs,
            _net_sig_obs: net_sig_obs,
            observed_app: initial_observed,
            focus_handle,
            search_input,
            _search_sub: search_sub,
            last_match_count: 0,
            store: NetworkWindowStore::default(),
            list_state: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW_PX)),
            resp_scroll_handles: HashMap::new(),
            curl_scroll_handles: HashMap::new(),
        }
    }

    fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.last_match_count > 0 {
            let step = if forward {
                1
            } else {
                self.last_match_count - 1
            };
            self.store.active_match_cursor =
                (self.store.active_match_cursor + step) % self.last_match_count;
            self.store.pending_scroll_to_match = true;
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let primary = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;
        if primary && key.eq_ignore_ascii_case("f") {
            self.search_input
                .update(cx, |inp, cx| inp.focus(window, cx));
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("g") {
            self.step_match(!ev.keystroke.modifiers.shift, cx);
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("w") {
            self.app.update(cx, |app, cx| {
                app.network_window = None;
                cx.notify();
            });
            window.remove_window();
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if self.store.show_export_menu {
                self.store.show_export_menu = false;
                cx.notify();
            } else if !self.store.search_text.is_empty() {
                self.store.search_text.clear();
                self.store.active_match_cursor = 0;
                self.store.pending_scroll_to_match = false;
                self.search_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                window.focus(&self.focus_handle, cx);
                cx.notify();
            } else if self.store.only_failed
                || self.store.only_matches
                || self.store.method_filter != MethodFilter::All
            {
                self.store.only_failed = false;
                self.store.only_matches = false;
                self.store.method_filter = MethodFilter::All;
                window.focus(&self.focus_handle, cx);
                cx.notify();
            } else {
                window.focus(&self.focus_handle, cx);
            }
            cx.stop_propagation();
        }
    }

    fn sync_scroll_handles(&mut self, reset_all: bool, evicted_ids: &[u64]) {
        if reset_all {
            self.resp_scroll_handles.clear();
            self.curl_scroll_handles.clear();
            return;
        }
        for id in evicted_ids {
            self.resp_scroll_handles.remove(id);
            self.curl_scroll_handles.remove(id);
        }
        self.resp_scroll_handles
            .retain(|id, _| self.store.expanded_resp_ids.contains(id));
        self.curl_scroll_handles
            .retain(|id, _| self.store.expanded_curl_ids.contains(id));
    }

    pub(super) fn schedule_toast_dismiss(&self, gen_id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_AUTO_DISMISS).await;
            let _ = this.update(cx, |this, cx| {
                if this.store.dismiss_toast_if_current(gen_id) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn show_toast(
        &mut self,
        msg: impl Into<String>,
        tone: ToastTone,
        cx: &mut Context<Self>,
    ) {
        let gen_id = self.store.set_toast(msg, tone);
        cx.notify();
        self.schedule_toast_dismiss(gen_id, cx);
    }

    pub(super) fn toggle_pin(&mut self, request_id: u64, cx: &mut Context<Self>) {
        let snapshot = if self.store.pinned_request_id.is_none() {
            self.app.read(cx).network_records_snapshot()
        } else {
            Vec::new()
        };
        if let Some(gen_id) = self.store.toggle_pin(request_id, snapshot) {
            self.schedule_toast_dismiss(gen_id, cx);
        }
        cx.notify();
    }

    fn unpin(&mut self, cx: &mut Context<Self>) {
        let gen_id = self.store.unpin();
        self.schedule_toast_dismiss(gen_id, cx);
        cx.notify();
    }

    fn ensure_cached_response(
        &mut self,
        rec: &Arc<NetworkRecord>,
        cx: &mut Context<Self>,
    ) -> CachedResponseBody {
        match self.store.prepare_cached_response(rec) {
            ResponseCacheLookup::Ready(body) => body,
            ResponseCacheLookup::StartAsync {
                expand_gen,
                expanded_paths,
            } => {
                let req_id = rec.request_id;
                let rec_for_bg = rec.clone();
                let task = cx.background_executor().spawn(async move {
                    let body = parse_response_body(&rec_for_bg, expand_gen, &expanded_paths);
                    (rec_for_bg, body)
                });
                cx.spawn(async move |this, cx| {
                    let (rec_done, body) = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.store.apply_async_response(req_id, rec_done, body) {
                            cx.notify();
                        }
                    });
                })
                .detach();
                CachedResponseBody::Parsing
            }
        }
    }

    fn read_app_snapshot(&self, cx: &Context<Self>) -> AppSnapshot {
        let app_ref = self.app.read(cx);
        let p = app_ref.palette();
        let is_read_only = matches!(
            app_ref.connection_mode(),
            Some(ConnectionMode::ReadOnlyFallback { .. })
        );
        let target_label = app_ref
            .selected_process_idx
            .and_then(|i| app_ref.processes.get(i))
            .map(|proc_info| format!("{} (PID {})", proc_info.package_name, proc_info.pid))
            .or_else(|| {
                app_ref
                    .snapshot
                    .as_ref()
                    .map(|s| format!("{} (PID {})", s.package_name, s.pid))
            })
            .unwrap_or_else(|| "未连接进程".into());
        AppSnapshot {
            p,
            glass_theme: app_ref.glass_theme,
            network_session_epoch: app_ref.network_session_epoch,
            is_read_only,
            is_connected: app_ref.session.is_some(),
            capturing: app_ref.network_capturing,
            hooked_okhttp_count: app_ref.network_hooked_okhttp_count,
            total_records: app_ref.network_record_count(),
            total_body_bytes: app_ref.network_buffer.total_body_bytes(),
            target_label,
            live_records: app_ref.network_records_snapshot(),
        }
    }

    fn apply_list_sync(
        &mut self,
        action: ListSyncAction,
        prev_len: usize,
        new_row_ids: &[u64],
        dirty_ids: &HashSet<u64>,
    ) {
        let remeasure_dirty = |state: &mut ListState| {
            if !dirty_ids.is_empty() {
                for (ix, &id) in new_row_ids.iter().enumerate() {
                    if dirty_ids.contains(&id) {
                        state.remeasure_items(ix..ix + 1);
                    }
                }
            }
        };
        match action {
            ListSyncAction::NoChange => remeasure_dirty(&mut self.list_state),
            ListSyncAction::Patch {
                drop_tail_from,
                prepend_count,
                append_count,
            } => {
                if let Some(tail_start) = drop_tail_from {
                    self.list_state.splice(tail_start..prev_len, 0);
                }
                if prepend_count > 0 {
                    self.list_state.splice(0..0, prepend_count);
                }
                if append_count > 0 {
                    let cur_len = self.list_state.item_count();
                    self.list_state.splice(cur_len..cur_len, append_count);
                }
                remeasure_dirty(&mut self.list_state);
            }
            ListSyncAction::Reset => {
                self.list_state
                    .reset_with_uniform_height(new_row_ids.len(), px(COLLAPSED_CARD_ESTIMATE_H));
            }
        }
    }

    fn render_header_bar(
        &self,
        snap: &AppSnapshot,
        shown_count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = snap.p;
        let (state_label, state_bg, state_border, state_fg) = if !snap.is_connected {
            ("○ 未连接", p.red_soft_bg, p.red_soft_border, p.red_text)
        } else if snap.is_read_only {
            (
                "● 只读降级",
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            )
        } else if snap.capturing {
            (
                "● 采集中",
                p.green_soft_bg,
                p.green_soft_border,
                p.green_text,
            )
        } else {
            (
                "● 已暂停",
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            )
        };
        let capturing = snap.capturing;
        let app_for_rescan = self.app.clone();
        let app_for_pause = self.app.clone();
        let app_for_clear = self.app.clone();
        let app_for_theme = self.app.clone();
        let has_records = snap.total_records > 0 || self.store.pinned_request_id.is_some();
        let export_control = render_export_control(
            p,
            &self.store,
            &snap.live_records,
            has_records,
            shown_count,
            cx,
        );

        window_titlebar_frame(p)
            .id("net-window-titlebar")
            .accessibility_id("net-window-titlebar")
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(GlassType::TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("网络请求"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w(px(240.0))
                            .px_2p5()
                            .py_0p5()
                            .rounded_full()
                            .bg(p.accent_soft_bg)
                            .border_1()
                            .border_color(p.accent_soft_border)
                            .text_size(px(GlassType::BODY))
                            .text_color(p.accent_text)
                            .truncate()
                            .child(snap.target_label.clone()),
                    )
                    .child(
                        div()
                            .id("net-capture-status")
                            .role(Role::Status)
                            .accessibility_id("net-capture-status")
                            .aria_label(state_label)
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(state_bg)
                            .border_1()
                            .border_color(state_border)
                            .text_size(px(GlassType::CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(state_fg)
                            .child(state_label),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(action_btn(
                        p,
                        "btn-net-rescan",
                        "重扫客户端",
                        GlassBtnKind::Secondary,
                        snap.is_connected && !snap.is_read_only,
                        cx.listener(move |this, _, _, cx| {
                            app_for_rescan.update(cx, |app, cx| app.rescan_network_clients(cx));
                            this.show_toast(
                                "已触发重扫目标进程 OkHttp 客户端",
                                ToastTone::Info,
                                cx,
                            );
                        }),
                    ))
                    .child(action_btn(
                        p,
                        "btn-net-pause",
                        if capturing {
                            "暂停采集"
                        } else {
                            "继续采集"
                        },
                        if capturing {
                            GlassBtnKind::Secondary
                        } else {
                            GlassBtnKind::TintGreen
                        },
                        snap.is_connected && !snap.is_read_only,
                        move |_, _, cx| {
                            app_for_pause.update(cx, |app, cx| {
                                app.set_network_capture_enabled(!capturing, cx);
                            });
                        },
                    ))
                    .child(export_control)
                    .child(action_btn(
                        p,
                        "btn-net-clear",
                        "清空",
                        GlassBtnKind::TintDanger,
                        has_records,
                        cx.listener(move |this, _, _, cx| {
                            this.store.reset_all(true);
                            this.resp_scroll_handles.clear();
                            this.curl_scroll_handles.clear();
                            this.list_state.reset(0);
                            app_for_clear.update(cx, |app, cx| {
                                app.clear_network_records(cx);
                            });
                            cx.notify();
                        }),
                    ))
                    .child(theme_toggle_pill(snap.glass_theme, move |_, _, cx| {
                        app_for_theme.update(cx, |app, cx| app.toggle_theme(cx));
                    })),
            )
            .into_any_element()
    }

    fn render_filter_bar(
        &self,
        p: GlassPalette,
        match_count: usize,
        current_match_pos: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search_active = !self.store.search_text.trim().is_empty();
        let only_matches = self.store.only_matches;
        let search_controls = search_active.then(|| {
            let search_input_ref = self.search_input.clone();
            let has_matches = match_count > 0;
            let counter_label = match current_match_pos {
                Some(pos) => format!("{} / {}", pos + 1, match_count),
                None => "0 命中".to_string(),
            };
            let nav_btn =
                |id: &'static str, aria: &'static str, label: &'static str, step: usize| {
                    let btn =
                        glass_icon_btn(p, id, label, aria, GlassBtnKind::Secondary, has_matches);
                    if has_matches {
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            if match_count > 0 {
                                this.store.active_match_cursor =
                                    (this.store.active_match_cursor + step) % match_count;
                                this.store.pending_scroll_to_match = true;
                                cx.notify();
                            }
                        }))
                    } else {
                        btn
                    }
                };

            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("net-search-match-count")
                        .role(Role::Status)
                        .accessibility_id("net-search-match-count")
                        .aria_label(counter_label.clone())
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(if has_matches {
                            p.amber_soft_bg
                        } else {
                            p.red_soft_bg
                        })
                        .border_1()
                        .border_color(if has_matches {
                            p.amber_soft_border
                        } else {
                            p.red_soft_border
                        })
                        .text_size(px(GlassType::CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if has_matches {
                            p.amber_text
                        } else {
                            p.red_text
                        })
                        .child(counter_label),
                )
                .child(action_btn(
                    p,
                    "btn-net-jump-match",
                    "定位",
                    GlassBtnKind::TintBlue,
                    has_matches,
                    cx.listener(|this, _, _, cx| {
                        this.store.pending_scroll_to_match = true;
                        cx.notify();
                    }),
                ))
                .child(nav_btn(
                    "btn-net-prev-match",
                    "上一条匹配",
                    "↑",
                    match_count.saturating_sub(1),
                ))
                .child(nav_btn("btn-net-next-match", "下一条匹配", "↓", 1))
                .child(
                    glass_chip(p, "btn-net-only-matches", "仅看匹配", only_matches).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.store.only_matches = !this.store.only_matches;
                            this.store.pending_scroll_to_match = true;
                            cx.notify();
                        }),
                    ),
                )
                .child(action_btn(
                    p,
                    "btn-net-clear-search",
                    "清除",
                    GlassBtnKind::Secondary,
                    true,
                    cx.listener(move |this, _, window, cx| {
                        this.store.search_text.clear();
                        this.store.active_match_cursor = 0;
                        this.store.pending_scroll_to_match = false;
                        search_input_ref.update(cx, |inp, cx| inp.set_value("", window, cx));
                        cx.notify();
                    }),
                ))
        });

        div()
            .flex_shrink_0()
            .w_full()
            .px_3p5()
            .py_2()
            .bg(p.drawer_header_bg)
            .border_b_1()
            .border_color(p.divider)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("net-search-input-wrap")
                    .accessibility_id("net-search-input-wrap")
                    .flex_1()
                    .min_w(px(220.0))
                    .child(Input::new(&self.search_input).small()),
            )
            .children(search_controls)
            .child(
                glass_chip(p, "btn-net-only-failed", "仅失败", self.store.only_failed).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.store.only_failed = !this.store.only_failed;
                        cx.notify();
                    }),
                ),
            )
            .child(
                glass_segment_track(p).children(MethodFilter::ALL.into_iter().map(|mf| {
                    let active = self.store.method_filter == mf;
                    let id = SharedString::from(format!("net-filter-{}", mf.label()));
                    glass_segment_item(p, id, mf.label(), mf.label(), active).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.store.method_filter = mf;
                            cx.notify();
                        },
                    ))
                })),
            )
            .into_any_element()
    }

    fn render_pin_banner(
        &self,
        p: GlassPalette,
        hidden_new_count: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.store.pinned_request_id.map(|_| {
            let banner_msg = if hidden_new_count > 0 {
                format!(
                    "● 视图已固定 · 后台新捕获 +{hidden_new_count} 条请求（当前位置静止不跳动）"
                )
            } else {
                "● 视图已固定 · 新请求将在后台暂存，不会导致当前查看位置闪烁或滚动".to_string()
            };
            div()
                .id("net-pin-banner")
                .role(Role::Status)
                .accessibility_id("net-pin-banner")
                .aria_label(banner_msg.clone())
                .flex_shrink_0()
                .w_full()
                .px_3p5()
                .py_1p5()
                .bg(p.accent_soft_bg)
                .border_b_1()
                .border_color(p.accent_soft_border)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .text_size(px(GlassType::BODY))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.accent_text)
                        .child(banner_msg),
                )
                .child(action_btn(
                    p,
                    "btn-net-unpin-banner",
                    "取消固定并同步",
                    GlassBtnKind::Secondary,
                    true,
                    cx.listener(|this, _, _, cx| this.unpin(cx)),
                ))
                .into_any_element()
        })
    }

    fn render_status_bar(
        &self,
        snap: &AppSnapshot,
        shown_count: usize,
        hidden_new_count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = snap.p;
        let status_label = self
            .store
            .toast
            .text()
            .unwrap_or(
                "点击 URL 展开完整 cURL · 点击「查看结果」折叠查看 JSON · ⌘F 搜索 / ⌘G 下一条 / Esc 清筛选",
            )
            .to_string();
        let status_color = if self.store.toast.text().is_some() {
            self.store.toast.tone().text_color(p)
        } else {
            p.text_secondary
        };
        let reveal_btn = self
            .store
            .last_export_path
            .clone()
            .map(|export_path| render_reveal_export_btn(p, export_path, cx));
        let okhttp_suffix = if snap.is_connected && !snap.is_read_only {
            format!(" · OkHttp {}", snap.hooked_okhttp_count)
        } else {
            String::new()
        };
        let counter_str = if hidden_new_count > 0 {
            format!(
                "{shown_count} / {} 条 (后台 +{hidden_new_count}) · 缓冲 {} / 32 MB{okhttp_suffix}",
                snap.total_records,
                format_byte_size(snap.total_body_bytes as u64)
            )
        } else {
            format!(
                "{shown_count} / {} 条 · 缓冲 {} / 32 MB{okhttp_suffix}",
                snap.total_records,
                format_byte_size(snap.total_body_bytes as u64)
            )
        };
        window_status_bar(
            p,
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .id("net-status-toast")
                        .role(Role::Status)
                        .accessibility_id("net-status-toast")
                        .aria_label(status_label.clone())
                        .min_w_0()
                        .truncate()
                        .text_color(status_color)
                        .child(status_label),
                )
                .children(reveal_btn),
            div()
                .id("net-status-counter")
                .role(Role::Status)
                .accessibility_id("net-status-counter")
                .aria_label(counter_str.clone())
                .flex_shrink_0()
                .text_color(p.text_tertiary)
                .child(counter_str),
        )
        .into_any_element()
    }
}

impl Render for NetworkWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.read_app_snapshot(cx);
        let prev_len = self.list_state.item_count();
        let mut outcome = self
            .store
            .sync(snap.network_session_epoch, &snap.live_records);

        self.sync_scroll_handles(outcome.reset_all_scroll_handles, &outcome.evicted_ids);

        let mut open_curl_map = HashMap::new();
        let mut open_curl_handles = HashMap::new();
        let mut open_resp_map = HashMap::new();
        let mut open_resp_handles = HashMap::new();
        for row in &outcome.display_rows {
            let req_id = row.rec.request_id;
            if self.store.expanded_curl_ids.contains(&req_id) {
                let preview = self.store.ensure_cached_curl(&row.rec);
                if matches!(preview, store::CachedCurlPreview::Virtualized { .. }) {
                    open_curl_handles.insert(
                        req_id,
                        self.curl_scroll_handles.entry(req_id).or_default().clone(),
                    );
                }
                open_curl_map.insert(req_id, preview);
            }
            if self.store.expanded_resp_ids.contains(&req_id) {
                open_resp_map.insert(req_id, self.ensure_cached_response(&row.rec, cx));
                open_resp_handles.insert(
                    req_id,
                    self.resp_scroll_handles.entry(req_id).or_default().clone(),
                );
            }
        }

        outcome.dirty_ids.extend(self.store.take_dirty_list_ids());
        let new_row_ids: Vec<u64> = outcome
            .display_rows
            .iter()
            .map(|r| r.rec.request_id)
            .collect();
        self.apply_list_sync(
            outcome.list_action,
            prev_len,
            &new_row_ids,
            &outcome.dirty_ids,
        );
        if let Some(target_idx) = outcome.scroll_to_match_idx {
            self.list_state.scroll_to(ListOffset {
                item_ix: target_idx,
                offset_in_item: px(0.0),
            });
        }

        let p = snap.p;
        let shown_count = outcome.display_rows.len();
        let match_count = outcome.match_count;
        self.last_match_count = match_count;
        let active_row_idx = outcome.active_row_idx;
        let pinned_request_id = self.store.pinned_request_id;

        let header_bar = self.render_header_bar(&snap, shown_count, cx);
        let fallback_banner = snap.is_read_only.then(|| {
            div()
                .flex_shrink_0()
                .w_full()
                .px_4()
                .py_2p5()
                .bg(p.amber_soft_bg)
                .border_b_1()
                .border_color(p.amber_soft_border)
                .text_xs()
                .text_color(p.amber_text)
                .child("当前处于纯 ADB 只读降级模式（非可调试进程或未挂载 JVMTI 探针），无法拦截进程内网络请求。切换至可调试 Debug 进程后将自动开启采集。")
        });
        let filter_bar = self.render_filter_bar(p, match_count, outcome.current_match_pos, cx);
        let pin_banner = self.render_pin_banner(p, outcome.hidden_new_count, cx);
        let status_bar = self.render_status_bar(&snap, shown_count, outcome.hidden_new_count, cx);

        let list_content = if outcome.display_rows.is_empty() {
            render_empty_list(p, snap.total_records == 0)
        } else {
            let rows_rc = Rc::new(outcome.display_rows);
            let open_curl_rc = Rc::new(open_curl_map);
            let open_curl_handles_rc = Rc::new(open_curl_handles);
            let open_resp_rc = Rc::new(open_resp_map);
            let open_handles_rc = Rc::new(open_resp_handles);
            let expanded_header_ids = self.store.expanded_header_ids.clone();
            let search_query_rc = Rc::new(self.store.search_text.clone());
            let view_entity = cx.entity();

            div()
                .id("network-request-scroll-list")
                .accessibility_id("network-request-scroll-list")
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_hidden()
                .child(
                    list(self.list_state.clone(), move |row_idx, _window, _cx| {
                        let Some(row) = rows_rc.get(row_idx) else {
                            return div().into_any_element();
                        };
                        let req_id = row.rec.request_id;
                        render_request_card(CardRenderCtx {
                            p,
                            row,
                            row_idx,
                            match_count,
                            active_row_idx,
                            pinned_request_id,
                            search_query: search_query_rc.as_str(),
                            curl_preview: open_curl_rc.get(&req_id),
                            curl_handle: open_curl_handles_rc.get(&req_id).cloned(),
                            cached_resp: open_resp_rc.get(&req_id),
                            resp_handle: open_handles_rc.get(&req_id).cloned(),
                            headers_open: expanded_header_ids.contains(&req_id),
                            view_entity: view_entity.clone(),
                        })
                    })
                    .size_full(),
                )
                .vertical_scrollbar(&self.list_state)
                .into_any_element()
        };

        div()
            .id("network-window-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.window_backdrop())
            .text_color(p.text_primary)
            .text_sm()
            .child(header_bar)
            .children(fallback_banner)
            .child(filter_bar)
            .children(pin_banner)
            .child(list_content)
            .child(status_bar)
    }
}
