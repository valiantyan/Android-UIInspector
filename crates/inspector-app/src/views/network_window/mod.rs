mod export;
mod json_tree;
mod request_card;
mod response_view;
mod store;

use self::export::{render_export_control, render_reveal_export_btn};
use self::json_tree::{ListSyncAction, MethodFilter};
use self::request_card::{CardRenderCtx, render_request_card};
use self::store::{
    CachedResponseBody, NetworkWindowStore, ResponseCacheLookup, parse_response_body,
};
use crate::state::InspectorApp;
use crate::views::action_btn;
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassThemeMode, macos_traffic_light_gutter};
use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement,
    IntoElement, ListAlignment, ListOffset, ListState, ParentElement, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window,
    WindowControlArea, div, list, prelude::FluentBuilder as _, px,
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
    is_connected: bool,
    is_read_only: bool,
    session_gen: u64,
    glass_theme: GlassThemeMode,
    selected_process_idx: Option<usize>,
    has_snapshot: bool,
}

impl ObservedAppState {
    fn from_app(app: &InspectorApp) -> Self {
        Self {
            network_version: app.network_version,
            network_capturing: app.network_capturing,
            is_connected: app.session.is_some(),
            is_read_only: matches!(
                app.connection_mode(),
                Some(ConnectionMode::ReadOnlyFallback { .. })
            ),
            session_gen: app.session_gen,
            glass_theme: app.glass_theme,
            selected_process_idx: app.selected_process_idx,
            has_snapshot: app.snapshot.is_some(),
        }
    }
}

struct AppSnapshot {
    p: GlassPalette,
    session_gen: u64,
    is_read_only: bool,
    is_connected: bool,
    capturing: bool,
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
    search_input: Entity<InputState>,
    _search_sub: Subscription,
    store: NetworkWindowStore,
    list_state: ListState,
    resp_scroll_handles: HashMap<u64, UniformListScrollHandle>,
}

impl NetworkWindowView {
    pub fn new(app: Entity<InspectorApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_observed = ObservedAppState::from_app(app.read(cx));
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
            InputEvent::PressEnter { .. } if !this.store.search_text.trim().is_empty() => {
                this.store.active_match_cursor = this.store.active_match_cursor.saturating_add(1);
                this.store.pending_scroll_to_match = true;
                cx.notify();
            }
            _ => {}
        });

        Self {
            app,
            _app_obs: app_obs,
            _net_sig_obs: net_sig_obs,
            observed_app: initial_observed,
            search_input,
            _search_sub: search_sub,
            store: NetworkWindowStore::default(),
            list_state: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW_PX)),
            resp_scroll_handles: HashMap::new(),
        }
    }

    pub(super) fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.store
            .set_toast(format!("✓ 已复制{label}到剪贴板"), false);
        cx.notify();
    }

    pub(super) fn toggle_curl(&mut self, request_id: u64, cx: &mut Context<Self>) {
        self.store.toggle_curl(request_id);
        cx.notify();
    }

    pub(super) fn toggle_response(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.store.toggle_response(request_id) {
            self.resp_scroll_handles.remove(&request_id);
        }
        cx.notify();
    }

    pub(super) fn toggle_headers(&mut self, request_id: u64, cx: &mut Context<Self>) {
        self.store.toggle_headers(request_id);
        cx.notify();
    }

    pub(super) fn toggle_json_node(
        &mut self,
        request_id: u64,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.store.toggle_json_node(request_id, path);
        cx.notify();
    }

    pub(super) fn expand_all_json(
        &mut self,
        request_id: u64,
        rec: &Arc<NetworkRecord>,
        cx: &mut Context<Self>,
    ) {
        self.store.expand_all_json(request_id, rec);
        cx.notify();
    }

    pub(super) fn collapse_all_json(&mut self, request_id: u64, cx: &mut Context<Self>) {
        self.store.collapse_all_json(request_id);
        cx.notify();
    }

    pub(super) fn toggle_pin(&mut self, request_id: u64, cx: &mut Context<Self>) {
        let snapshot = if self.store.pinned_request_id.is_none() {
            self.app.read(cx).network_records_snapshot()
        } else {
            Vec::new()
        };
        self.store.toggle_pin(request_id, snapshot);
        cx.notify();
    }

    fn unpin(&mut self, cx: &mut Context<Self>) {
        self.store.unpin();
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
            session_gen: app_ref.session_gen,
            is_read_only,
            is_connected: app_ref.session.is_some(),
            capturing: app_ref.network_capturing,
            total_records: app_ref.network_record_count(),
            total_body_bytes: app_ref.network_total_body_bytes,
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
        let app_for_pause = self.app.clone();
        let app_for_clear = self.app.clone();
        let has_records = snap.total_records > 0 || self.store.pinned_request_id.is_some();
        let export_control = render_export_control(
            p,
            &self.store,
            &snap.live_records,
            has_records,
            shown_count,
            cx,
        );

        div()
            .flex_shrink_0()
            .w_full()
            .min_h(px(44.0))
            .pl(px(macos_traffic_light_gutter()))
            .pr_3p5()
            .py_1p5()
            .bg(p.chrome_bar_bg)
            .border_b_1()
            .border_color(p.divider)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("网络请求"),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_0p5()
                            .rounded_full()
                            .bg(p.accent_soft_bg)
                            .border_1()
                            .border_color(p.accent_soft_border)
                            .text_xs()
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
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(state_bg)
                            .border_1()
                            .border_color(state_border)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(state_fg)
                            .child(state_label),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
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
                            this.list_state.reset(0);
                            app_for_clear.update(cx, |app, cx| {
                                app.clear_network_records(cx);
                            });
                            cx.notify();
                        }),
                    )),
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
        let pill_base = |id: &'static str, aria: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .accessibility_id(id)
                .aria_label(aria)
                .px_2()
                .py_0p5()
                .rounded_full()
                .border_1()
                .text_xs()
        };
        let search_controls = search_active.then(|| {
            let search_input_ref = self.search_input.clone();
            let has_matches = match_count > 0;
            let counter_label = match current_match_pos {
                Some(pos) => format!("{} / {}", pos + 1, match_count),
                None => "0 命中".to_string(),
            };
            let nav_btn =
                |id: &'static str, aria: &'static str, label: &'static str, step: usize| {
                    pill_base(id, aria)
                        .bg(if has_matches {
                            p.pill_bg()
                        } else {
                            gpui::Background::from(p.pill_disabled_bg)
                        })
                        .border_color(p.border_hairline)
                        .text_color(if has_matches {
                            p.text_primary
                        } else {
                            p.text_tertiary
                        })
                        .when(has_matches, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.border_color(p.border_accent))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if match_count > 0 {
                                        this.store.active_match_cursor =
                                            (this.store.active_match_cursor + step) % match_count;
                                        this.store.pending_scroll_to_match = true;
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(label)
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
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if has_matches {
                            p.amber_text
                        } else {
                            p.red_text
                        })
                        .child(counter_label),
                )
                .child(
                    pill_base("btn-net-jump-match", "定位")
                        .bg(if has_matches {
                            p.accent_soft_bg
                        } else {
                            p.pill_disabled_bg
                        })
                        .border_color(if has_matches {
                            p.accent_soft_border
                        } else {
                            p.border_hairline
                        })
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if has_matches {
                            p.accent_text
                        } else {
                            p.text_tertiary
                        })
                        .when(has_matches, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.border_color(p.border_accent))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.store.pending_scroll_to_match = true;
                                    cx.notify();
                                }))
                        })
                        .child("定位"),
                )
                .child(nav_btn(
                    "btn-net-prev-match",
                    "上一条匹配",
                    "↑",
                    match_count.saturating_sub(1),
                ))
                .child(nav_btn("btn-net-next-match", "下一条匹配", "↓", 1))
                .child(
                    pill_base("btn-net-only-matches", "仅看匹配")
                        .bg(if only_matches {
                            p.accent_soft_bg
                        } else {
                            p.subcard_bg
                        })
                        .border_color(if only_matches {
                            p.accent_soft_border
                        } else {
                            p.border_hairline
                        })
                        .hover(move |s| s.border_color(p.border_accent))
                        .text_color(if only_matches {
                            p.accent_text
                        } else {
                            p.text_secondary
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.only_matches = !this.store.only_matches;
                            this.store.pending_scroll_to_match = true;
                            cx.notify();
                        }))
                        .child("仅看匹配"),
                )
                .child(
                    pill_base("btn-net-clear-search", "清除")
                        .bg(p.pill_bg())
                        .border_color(p.border_hairline)
                        .hover(move |s| s.border_color(p.border_accent))
                        .text_color(p.text_secondary)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.store.search_text.clear();
                            this.store.active_match_cursor = 0;
                            this.store.pending_scroll_to_match = false;
                            search_input_ref.update(cx, |inp, cx| inp.set_value("", window, cx));
                            cx.notify();
                        }))
                        .child("清除"),
                )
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
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_0p5()
                    .rounded_full()
                    .bg(p.segment_track_bg)
                    .border_1()
                    .border_color(p.border_hairline)
                    .children(MethodFilter::ALL.into_iter().map(|mf| {
                        let active = self.store.method_filter == mf;
                        let id = SharedString::from(format!("net-filter-{}", mf.label()));
                        div()
                            .id(id.clone())
                            .role(Role::Button)
                            .accessibility_id(id)
                            .aria_label(mf.label())
                            .px_2p5()
                            .py_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .bg(if active {
                                p.segment_active_bg
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_color(if active {
                                p.text_primary
                            } else {
                                p.text_secondary
                            })
                            .hover(move |s| s.text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.store.method_filter = mf;
                                cx.notify();
                            }))
                            .child(mf.label())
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
                    "📌 视图已固定 · 后台新捕获 +{hidden_new_count} 条请求（当前位置静止不跳动）"
                )
            } else {
                "📌 视图已固定 · 新请求将在后台暂存，不会导致当前查看位置闪烁或滚动".to_string()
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
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.accent_text)
                        .child(banner_msg),
                )
                .child(
                    div()
                        .id("btn-net-unpin-banner")
                        .role(Role::Button)
                        .accessibility_id("btn-net-unpin-banner")
                        .aria_label("取消固定并同步")
                        .px_2p5()
                        .py_0p5()
                        .rounded_full()
                        .bg(p.pill_bg())
                        .border_1()
                        .border_color(p.border_accent)
                        .hover(move |s| s.bg(p.pill_hover_bg()))
                        .text_color(p.text_primary)
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.unpin(cx)))
                        .child("取消固定并同步"),
                )
                .into_any_element()
        })
    }

    fn render_status_bar(
        &self,
        p: GlassPalette,
        shown_count: usize,
        total_records: usize,
        hidden_new_count: usize,
        total_body_bytes: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status_label = self.store.toast_text.clone().unwrap_or_else(|| {
            "点击 URL 展开完整 cURL · 点击「查看结果」折叠查看 JSON · 点击「📌 固定」冻结防跳动"
                .into()
        });
        let reveal_btn = self
            .store
            .last_export_path
            .clone()
            .map(|export_path| render_reveal_export_btn(p, export_path, cx));
        let counter_str = if hidden_new_count > 0 {
            format!(
                "{shown_count} / {total_records} 条 (后台 +{hidden_new_count}) · 缓冲 {} / 32 MB",
                format_byte_size(total_body_bytes as u64)
            )
        } else {
            format!(
                "{shown_count} / {total_records} 条 · 缓冲 {} / 32 MB",
                format_byte_size(total_body_bytes as u64)
            )
        };
        div()
            .flex_shrink_0()
            .h(px(30.0))
            .px_3p5()
            .bg(p.status_bar_bg)
            .border_t_1()
            .border_color(p.divider)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(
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
                            .text_color(if self.store.toast_is_error {
                                p.red_text
                            } else if self.store.toast_text.is_some() {
                                p.green_text
                            } else {
                                p.text_secondary
                            })
                            .child(status_label),
                    )
                    .children(reveal_btn),
            )
            .child(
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
        let outcome = self.store.sync(snap.session_gen, &snap.live_records);

        if outcome.reset_all_scroll_handles {
            self.resp_scroll_handles.clear();
        } else {
            for id in &outcome.evicted_ids {
                self.resp_scroll_handles.remove(id);
            }
            self.resp_scroll_handles
                .retain(|id, _| self.store.expanded_resp_ids.contains(id));
        }

        let mut open_curl_map = HashMap::new();
        let mut open_resp_map = HashMap::new();
        let mut open_resp_handles = HashMap::new();
        for row in &outcome.display_rows {
            let req_id = row.rec.request_id;
            if self.store.expanded_curl_ids.contains(&req_id) {
                open_curl_map.insert(req_id, self.store.ensure_cached_curl(&row.rec));
            }
            if self.store.expanded_resp_ids.contains(&req_id) {
                let body = self.ensure_cached_response(&row.rec, cx);
                open_resp_map.insert(req_id, body);
                let handle = self.resp_scroll_handles.entry(req_id).or_default().clone();
                open_resp_handles.insert(req_id, handle);
            }
        }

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
        let status_bar = self.render_status_bar(
            p,
            shown_count,
            snap.total_records,
            outcome.hidden_new_count,
            snap.total_body_bytes,
            cx,
        );

        let list_content = if outcome.display_rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1p5()
                .p_6()
                .text_center()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(p.text_primary).child(
                    if snap.total_records == 0 {
                        "暂无捕获的网络请求"
                    } else {
                        "没有匹配当前筛选条件的请求"
                    },
                ))
                .child(div().text_xs().text_color(p.text_secondary).child(
                    if snap.total_records == 0 {
                        "在目标 Debug App 中触发 OkHttp / Retrofit / HttpURLConnection 请求后将自动捕获 URL 与 cURL（不支持 WebView / Flutter / 纯 Native 流量）。"
                    } else {
                        "尝试清空搜索关键词或切换方法筛选查看全部请求。"
                    },
                ))
                .into_any_element()
        } else {
            let rows_rc = Rc::new(outcome.display_rows);
            let open_curl_rc = Rc::new(open_curl_map);
            let open_resp_rc = Rc::new(open_resp_map);
            let open_handles_rc = Rc::new(open_resp_handles);
            let expanded_header_ids = self.store.expanded_header_ids.clone();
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
                            curl_lines: open_curl_rc.get(&req_id),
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
