use crate::state::InspectorApp;
use crate::views::action_btn;
use crate::views::theme::{GlassBtnKind, GlassPalette, macos_traffic_light_gutter};
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowControlArea, div, prelude::FluentBuilder as _, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use inspector_adb::ConnectionMode;
use inspector_protocol::{CurlDisplayLine, NetworkRecord, NetworkState, format_byte_size};
use std::collections::HashSet;

#[cfg(target_os = "macos")]
const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
const MONO_FONT: &str = "monospace";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MethodFilter {
    All,
    Get,
    Post,
    Put,
    Delete,
}

impl MethodFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }

    fn matches(self, method: &str) -> bool {
        match self {
            Self::All => true,
            Self::Get => method.eq_ignore_ascii_case("GET"),
            Self::Post => method.eq_ignore_ascii_case("POST"),
            Self::Put => method.eq_ignore_ascii_case("PUT"),
            Self::Delete => method.eq_ignore_ascii_case("DELETE"),
        }
    }
}

pub struct NetworkWindowView {
    app: Entity<InspectorApp>,
    _app_obs: Subscription,
    search_input: Entity<InputState>,
    _search_sub: Subscription,
    search_text: String,
    method_filter: MethodFilter,
    only_matches: bool,
    active_match_cursor: usize,
    pending_scroll_to_match: bool,
    expanded_ids: HashSet<u64>,
    expanded_header_ids: HashSet<u64>,
    list_scroll_handle: ScrollHandle,
    toast_text: Option<String>,
}

impl NetworkWindowView {
    pub fn new(app: Entity<InspectorApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_obs = cx.observe(&app, |_, _, cx| cx.notify());
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("模糊搜索接口 URL（如 messages/unread）...")
        });
        let search_sub = cx.subscribe(&search_input, |this, inp, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                this.search_text = inp.read(cx).value().to_string();
                this.active_match_cursor = 0;
                this.pending_scroll_to_match = !this.search_text.trim().is_empty();
                cx.notify();
            }
            InputEvent::PressEnter { .. } if !this.search_text.trim().is_empty() => {
                this.active_match_cursor = this.active_match_cursor.saturating_add(1);
                this.pending_scroll_to_match = true;
                cx.notify();
            }
            _ => {}
        });

        Self {
            app,
            _app_obs: app_obs,
            search_input,
            _search_sub: search_sub,
            search_text: String::new(),
            method_filter: MethodFilter::All,
            only_matches: false,
            active_match_cursor: 0,
            pending_scroll_to_match: false,
            expanded_ids: HashSet::new(),
            expanded_header_ids: HashSet::new(),
            list_scroll_handle: ScrollHandle::new(),
            toast_text: None,
        }
    }

    fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast_text = Some(format!("✓ 已复制{label}到剪贴板"));
        cx.notify();
    }

    fn toggle_expand(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_ids.remove(&request_id) {
            self.expanded_ids.insert(request_id);
        }
        cx.notify();
    }

    fn toggle_headers(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_header_ids.remove(&request_id) {
            self.expanded_header_ids.insert(request_id);
        }
        cx.notify();
    }
}

fn format_timestamp_hms(ms: i64, tz_offset_ms: i32) -> String {
    if ms <= 0 {
        return "--:--:--".to_string();
    }
    let local_ms = ms.saturating_add(tz_offset_ms as i64);
    let total_secs = (local_ms / 1000).rem_euclid(86_400);
    let millis = local_ms.rem_euclid(1000);
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02}.{millis:03}")
}

fn method_badge_style(p: GlassPalette, method: &str) -> (gpui::Rgba, gpui::Rgba, gpui::Rgba) {
    if method.eq_ignore_ascii_case("GET") {
        (p.accent_soft_bg, p.accent_soft_border, p.accent_text)
    } else if method.eq_ignore_ascii_case("POST") {
        (p.green_soft_bg, p.green_soft_border, p.green_text)
    } else if method.eq_ignore_ascii_case("PUT") || method.eq_ignore_ascii_case("PATCH") {
        (p.amber_soft_bg, p.amber_soft_border, p.amber_text)
    } else if method.eq_ignore_ascii_case("DELETE") {
        (p.red_soft_bg, p.red_soft_border, p.red_text)
    } else {
        (p.purple_soft_bg, p.purple_soft_border, p.purple_text)
    }
}

fn status_badge(
    p: GlassPalette,
    rec: &NetworkRecord,
) -> (String, gpui::Rgba, gpui::Rgba, gpui::Rgba) {
    if rec.state == NetworkState::Failed || rec.error.is_some() {
        return ("ERR".into(), p.red_soft_bg, p.red_soft_border, p.red_text);
    }
    match rec.status_code {
        None => (
            "PENDING".into(),
            p.amber_soft_bg,
            p.amber_soft_border,
            p.amber_text,
        ),
        Some(code) if (200..300).contains(&code) => (
            code.to_string(),
            p.green_soft_bg,
            p.green_soft_border,
            p.green_text,
        ),
        Some(code) if (300..400).contains(&code) => (
            code.to_string(),
            p.amber_soft_bg,
            p.amber_soft_border,
            p.amber_text,
        ),
        Some(code) => (
            code.to_string(),
            p.red_soft_bg,
            p.red_soft_border,
            p.red_text,
        ),
    }
}

/// Splits long text into ~40-line chunks so GPUI renders large 1-2MB JSON bodies smoothly
/// without dropping or truncating any object in the response.
fn split_display_chunks(text: &str) -> Vec<String> {
    const LINES_PER_CHUNK: usize = 40;
    const MAX_CHUNK_BYTES: usize = 16 * 1024;
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut lines = 0usize;
    for line in text.lines() {
        if !cur.is_empty() && (lines >= LINES_PER_CHUNK || cur.len() + line.len() > MAX_CHUNK_BYTES)
        {
            chunks.push(std::mem::take(&mut cur));
            lines = 0;
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
        lines += 1;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    if chunks.is_empty() {
        chunks.push(String::new());
    }
    chunks
}

/// Case-insensitive fuzzy search strictly against the request URL (supports space-separated tokens).
fn matches_network_url(rec: &NetworkRecord, query: &str) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    let url_l = rec.url.to_lowercase();
    tokens.iter().all(|tok| url_l.contains(tok))
}

fn render_curl_syntax_block(
    p: GlassPalette,
    lines: Vec<CurlDisplayLine>,
    req_id: u64,
    highlight_card: bool,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("net-curl-code-{req_id}")))
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .rounded(px(8.0))
        .bg(if highlight_card {
            p.amber_soft_bg
        } else {
            p.input_bg
        })
        .border_1()
        .border_color(if highlight_card {
            p.amber_soft_border
        } else {
            p.border_hairline
        })
        .font_family(MONO_FONT)
        .text_xs()
        .flex()
        .flex_col()
        .gap_0p5()
        .children(lines.into_iter().enumerate().map(|(line_idx, line)| {
            let indent_px = if line.indent { px(14.0) } else { px(0.0) };
            let slash = line.trailing_slash;
            // Line 0 carries the matched URL; give it an extra strong tint when the card matched.
            let line_bg = if highlight_card && line_idx == 0 {
                p.amber_soft_border
            } else {
                gpui::rgba(0x00000000)
            };
            if line.value.contains('\n') {
                let mut value_lines = line.value.lines();
                let first_val = value_lines.next().unwrap_or("").to_string();
                let rest_lines: Vec<String> = value_lines.map(str::to_string).collect();
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .bg(line_bg)
                    .pl(indent_px)
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(p.purple_text)
                                    .child(line.keyword),
                            )
                            .child(div().min_w_0().text_color(p.green_text).child(first_val)),
                    )
                    .children(rest_lines.into_iter().map(move |body_line| {
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .min_w_0()
                            .text_color(p.green_text)
                            .child(body_line)
                    }))
                    .into_any_element()
            } else {
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .bg(line_bg)
                    .pl(indent_px)
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.purple_text)
                            .child(line.keyword),
                    )
                    .child(div().min_w_0().text_color(p.green_text).child(line.value))
                    .children(slash.then(|| {
                        div()
                            .flex_shrink_0()
                            .text_color(p.text_secondary)
                            .child("\\")
                    }))
                    .into_any_element()
            }
        }))
}

impl Render for NetworkWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app_ref = self.app.read(cx);
        let p = app_ref.palette();
        let mode = app_ref.connection_mode().cloned();
        let is_read_only = matches!(mode, Some(ConnectionMode::ReadOnlyFallback { .. }));
        let is_connected = app_ref.session.is_some();
        let capturing = app_ref.network_capturing;
        let total_records = app_ref.network_records.len();
        let total_body_bytes = app_ref.network_total_body_bytes;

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

        let query = self.search_text.trim().to_string();
        let search_active = !query.is_empty();
        let method_filter = self.method_filter;
        let only_matches = self.only_matches;

        // Keep chronological order so surrounding context stays visible by default,
        // highlighting every URL-matched card and allowing instant jump via ScrollHandle.
        let mut display_rows: Vec<(NetworkRecord, String, bool)> = Vec::new();
        let mut match_row_indices: Vec<usize> = Vec::new();
        for rec in &app_ref.network_records {
            if !method_filter.matches(&rec.method) {
                continue;
            }
            let curl = rec.format_curl();
            let matched = search_active && matches_network_url(rec, &query);
            if search_active && only_matches && !matched {
                continue;
            }
            let row_idx = display_rows.len();
            if matched {
                match_row_indices.push(row_idx);
            }
            display_rows.push((rec.clone(), curl, matched));
        }

        let match_count = match_row_indices.len();
        let current_match_pos = if match_count > 0 {
            self.active_match_cursor %= match_count;
            Some(self.active_match_cursor)
        } else {
            self.active_match_cursor = 0;
            None
        };
        let active_row_idx = current_match_pos.map(|pos| match_row_indices[pos]);

        if self.pending_scroll_to_match {
            self.pending_scroll_to_match = false;
            if let Some(target_idx) = active_row_idx {
                self.list_scroll_handle.scroll_to_item(target_idx);
            }
        }

        let shown_count = display_rows.len();

        let (state_label, state_bg, state_border, state_fg) = if !is_connected {
            ("○ 未连接", p.red_soft_bg, p.red_soft_border, p.red_text)
        } else if is_read_only {
            (
                "● 只读降级",
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            )
        } else if capturing {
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

        let app_for_pause = self.app.clone();
        let app_for_clear = self.app.clone();

        let header_bar = div()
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
                            .child(target_label),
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
                        is_connected && !is_read_only,
                        move |_, _, cx| {
                            app_for_pause.update(cx, |app, cx| {
                                app.set_network_capture_enabled(!capturing, cx);
                            });
                        },
                    ))
                    .child(action_btn(
                        p,
                        "btn-net-clear",
                        "清空",
                        GlassBtnKind::TintDanger,
                        total_records > 0,
                        move |_, _, cx| {
                            app_for_clear.update(cx, |app, cx| {
                                app.clear_network_records(cx);
                            });
                        },
                    )),
            );

        let filter_bar = div()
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
            .children(search_active.then(|| {
                let search_input_ref = self.search_input.clone();
                let has_matches = match_count > 0;
                let counter_label = match current_match_pos {
                    Some(pos) => format!("{} / {}", pos + 1, match_count),
                    None => "0 命中".to_string(),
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
                        div()
                            .id("btn-net-jump-match")
                            .role(Role::Button)
                            .accessibility_id("btn-net-jump-match")
                            .aria_label("定位")
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(if has_matches {
                                p.accent_soft_bg
                            } else {
                                p.pill_disabled_bg
                            })
                            .border_1()
                            .border_color(if has_matches {
                                p.accent_soft_border
                            } else {
                                p.border_hairline
                            })
                            .text_xs()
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
                                        this.pending_scroll_to_match = true;
                                        cx.notify();
                                    }))
                            })
                            .child("定位"),
                    )
                    .child(
                        div()
                            .id("btn-net-prev-match")
                            .role(Role::Button)
                            .accessibility_id("btn-net-prev-match")
                            .aria_label("上一条匹配")
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(if has_matches {
                                p.pill_bg()
                            } else {
                                gpui::Background::from(p.pill_disabled_bg)
                            })
                            .border_1()
                            .border_color(p.border_hairline)
                            .text_xs()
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
                                            this.active_match_cursor =
                                                (this.active_match_cursor + match_count - 1)
                                                    % match_count;
                                            this.pending_scroll_to_match = true;
                                            cx.notify();
                                        }
                                    }))
                            })
                            .child("↑"),
                    )
                    .child(
                        div()
                            .id("btn-net-next-match")
                            .role(Role::Button)
                            .accessibility_id("btn-net-next-match")
                            .aria_label("下一条匹配")
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(if has_matches {
                                p.pill_bg()
                            } else {
                                gpui::Background::from(p.pill_disabled_bg)
                            })
                            .border_1()
                            .border_color(p.border_hairline)
                            .text_xs()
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
                                            this.active_match_cursor =
                                                (this.active_match_cursor + 1) % match_count;
                                            this.pending_scroll_to_match = true;
                                            cx.notify();
                                        }
                                    }))
                            })
                            .child("↓"),
                    )
                    .child(
                        div()
                            .id("btn-net-only-matches")
                            .role(Role::Button)
                            .accessibility_id("btn-net-only-matches")
                            .aria_label("仅看匹配")
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(if only_matches {
                                p.accent_soft_bg
                            } else {
                                p.subcard_bg
                            })
                            .border_1()
                            .border_color(if only_matches {
                                p.accent_soft_border
                            } else {
                                p.border_hairline
                            })
                            .hover(move |s| s.border_color(p.border_accent))
                            .text_xs()
                            .text_color(if only_matches {
                                p.accent_text
                            } else {
                                p.text_secondary
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.only_matches = !this.only_matches;
                                this.pending_scroll_to_match = true;
                                cx.notify();
                            }))
                            .child("仅看匹配"),
                    )
                    .child(
                        div()
                            .id("btn-net-clear-search")
                            .role(Role::Button)
                            .accessibility_id("btn-net-clear-search")
                            .aria_label("清除")
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(p.pill_bg())
                            .border_1()
                            .border_color(p.border_hairline)
                            .hover(move |s| s.border_color(p.border_accent))
                            .text_xs()
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.search_text.clear();
                                this.active_match_cursor = 0;
                                this.pending_scroll_to_match = false;
                                search_input_ref
                                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                                cx.notify();
                            }))
                            .child("清除"),
                    )
            }))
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
                    .children(
                        [
                            MethodFilter::All,
                            MethodFilter::Get,
                            MethodFilter::Post,
                            MethodFilter::Put,
                            MethodFilter::Delete,
                        ]
                        .into_iter()
                        .map(|mf| {
                            let active = self.method_filter == mf;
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
                                    this.method_filter = mf;
                                    cx.notify();
                                }))
                                .child(mf.label())
                        }),
                    ),
            );

        let fallback_banner = is_read_only.then(|| {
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

        let list_content = if display_rows.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1p5()
                .p_6()
                .text_center()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child(if total_records == 0 {
                            "暂无捕获的网络请求"
                        } else {
                            "没有匹配当前筛选条件的请求"
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(if total_records == 0 {
                            "在目标 Debug App 中触发 OkHttp / Retrofit / HttpURLConnection 请求后将自动输出 cURL（不支持 WebView / Flutter / 纯 Native 流量）。"
                        } else {
                            "尝试清空搜索关键词或切换方法筛选查看全部请求。"
                        }),
                )
                .into_any_element()
        } else {
            div()
                .id("network-request-scroll-list")
                .track_scroll(&self.list_scroll_handle)
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_y_scroll()
                .p_3()
                .flex()
                .flex_col()
                .gap_2p5()
                .children(display_rows.into_iter().enumerate().map(
                    |(row_idx, (rec, curl, is_match))| {
                    let req_id = rec.request_id;
                    let is_open = self.expanded_ids.contains(&req_id);
                    let headers_open = self.expanded_header_ids.contains(&req_id);
                    let is_active_match = active_row_idx == Some(row_idx);
                    let (m_bg, m_border, m_fg) = method_badge_style(p, &rec.method);
                    let (st_text, st_bg, st_border, st_fg) = status_badge(p, &rec);
                    let dur_text = rec
                        .duration_ms
                        .map(|ms| format!("{ms}ms"))
                        .unwrap_or_else(|| "请求中...".into());
                    let time_text = format_timestamp_hms(rec.started_at_ms, rec.tz_offset_ms);
                    let has_resp = rec.has_response();

                    let curl_lines = rec.curl_lines();
                    let curl_for_copy = curl;
                    let resp_pretty = rec.pretty_response_body();
                    let resp_for_copy = resp_pretty.clone();
                    let binary_summary = rec.binary_response_summary();
                    let resp_header_count = rec.response_headers.len();

                    let card_bg = if is_match {
                        gpui::Background::from(p.amber_soft_bg)
                    } else {
                        p.surface_bg()
                    };
                    let card_border = if is_active_match {
                        p.amber_text
                    } else if is_match {
                        p.amber_soft_border
                    } else if is_open {
                        p.border_accent
                    } else {
                        p.border_hairline
                    };

                    div()
                        .id(SharedString::from(format!("net-card-{req_id}")))
                        .flex_shrink_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .rounded(px(12.0))
                        .bg(card_bg)
                        .border_2()
                        .border_color(card_border)
                        .shadow(p.panel_shadows())
                        .overflow_hidden()
                        .child(
                            // Clickable cURL card header (default hides result; clicking toggles response)
                            div()
                                .id(SharedString::from(format!("net-curl-trigger-{req_id}")))
                                .role(Role::Button)
                                .accessibility_id(SharedString::from(format!(
                                    "net-curl-trigger-{req_id}"
                                )))
                                .aria_label(format!("{} {}", rec.method, rec.url))
                                .aria_expanded(is_open)
                                .flex_shrink_0()
                                .w_full()
                                .p_3()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.row_hover_bg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_expand(req_id, cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .text_xs()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(6.0))
                                                        .bg(m_bg)
                                                        .border_1()
                                                        .border_color(m_border)
                                                        .text_color(m_fg)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(rec.method.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(6.0))
                                                        .bg(st_bg)
                                                        .border_1()
                                                        .border_color(st_border)
                                                        .text_color(st_fg)
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(st_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(p.text_secondary)
                                                        .child(dur_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(p.text_tertiary)
                                                        .child(time_text),
                                                )
                                                .children((!rec.stack.is_empty()).then(|| {
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(6.0))
                                                        .bg(p.subcard_bg)
                                                        .border_1()
                                                        .border_color(p.border_hairline)
                                                        .text_color(p.text_tertiary)
                                                        .child(rec.stack.clone())
                                                }))
                                                .children(is_match.then(|| {
                                                    let badge_text = if is_active_match {
                                                        "★ 当前定位"
                                                    } else {
                                                        "★ 匹配命中"
                                                    };
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "net-match-badge-{req_id}"
                                                        )))
                                                        .role(Role::Status)
                                                        .accessibility_id(SharedString::from(
                                                            format!("net-match-badge-{req_id}"),
                                                        ))
                                                        .aria_label(badge_text)
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(6.0))
                                                        .bg(if is_active_match {
                                                            p.amber_text
                                                        } else {
                                                            p.amber_soft_border
                                                        })
                                                        .border_1()
                                                        .border_color(p.amber_text)
                                                        .text_color(if is_active_match {
                                                            p.text_on_accent
                                                        } else {
                                                            p.amber_text
                                                        })
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .child(badge_text)
                                                }))
                                                .children(rec.response_body_truncated.then(|| {
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(6.0))
                                                        .bg(p.amber_soft_bg)
                                                        .border_1()
                                                        .border_color(p.amber_soft_border)
                                                        .text_color(p.amber_text)
                                                        .child(format!(
                                                            "已截断 2MB (原始 {})",
                                                            format_byte_size(
                                                                rec.response_body_bytes
                                                            )
                                                        ))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div().text_color(p.text_tertiary).child(
                                                        if !has_resp {
                                                            "等待响应"
                                                        } else if is_open {
                                                            "▾ 收起结果"
                                                        } else {
                                                            "▸ 点击 cURL 看结果"
                                                        },
                                                    ),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-copy-curl-{req_id}"
                                                        )))
                                                        .role(Role::Button)
                                                        .accessibility_id(SharedString::from(
                                                            format!("btn-copy-curl-{req_id}"),
                                                        ))
                                                        .aria_label("复制 cURL")
                                                        .px_2p5()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(p.pill_bg())
                                                        .border_1()
                                                        .border_color(p.border_hairline)
                                                        .hover(move |s| {
                                                            s.bg(p.pill_hover_bg())
                                                                .border_color(p.border_accent)
                                                        })
                                                        .text_color(p.text_primary)
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.copy_text(
                                                                    curl_for_copy.clone(),
                                                                    " cURL ",
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child("复制 cURL"),
                                                ),
                                        ),
                                )
                                .child(render_curl_syntax_block(p, curl_lines, req_id, is_match)),
                        )
                        .children(is_open.then(|| {
                            let headers_text: String = rec
                                .response_headers
                                .iter()
                                .map(|h| format!("{}: {}", h.name, h.value))
                                .collect::<Vec<_>>()
                                .join("\n");

                            div()
                                .id(SharedString::from(format!("net-resp-panel-{req_id}")))
                                .role(Role::Region)
                                .accessibility_id(SharedString::from(format!(
                                    "net-resp-panel-{req_id}"
                                )))
                                .aria_label("响应结果")
                                .flex_shrink_0()
                                .w_full()
                                .px_3()
                                .pb_3()
                                .pt_2p5()
                                .bg(p.drawer_bg)
                                .border_t_1()
                                .border_color(p.divider)
                                .flex()
                                .flex_col()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_3()
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "net-resp-heading-{req_id}"
                                                        )))
                                                        .role(Role::Heading)
                                                        .accessibility_id(SharedString::from(
                                                            format!("net-resp-heading-{req_id}"),
                                                        ))
                                                        .aria_label("响应结果")
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(p.text_primary)
                                                        .child("响应结果"),
                                                )
                                                .children((resp_header_count > 0).then(|| {
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-net-headers-{req_id}"
                                                        )))
                                                        .cursor_pointer()
                                                        .text_color(p.accent_text)
                                                        .hover(move |s| {
                                                            s.text_color(p.text_primary)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_headers(req_id, cx);
                                                            },
                                                        ))
                                                        .child(if headers_open {
                                                            "隐藏响应 Headers".to_string()
                                                        } else {
                                                            format!(
                                                                "查看响应 Headers ({resp_header_count})"
                                                            )
                                                        })
                                                })),
                                        )
                                        .children(resp_for_copy.map(|body_copy| {
                                            div()
                                                .id(SharedString::from(format!(
                                                    "btn-copy-resp-{req_id}"
                                                )))
                                                .role(Role::Button)
                                                .accessibility_id(SharedString::from(format!(
                                                    "btn-copy-resp-{req_id}"
                                                )))
                                                .aria_label("复制结果")
                                                .px_2p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(p.pill_bg())
                                                .border_1()
                                                .border_color(p.border_hairline)
                                                .hover(move |s| {
                                                    s.bg(p.pill_hover_bg())
                                                        .border_color(p.border_accent)
                                                })
                                                .text_color(p.text_primary)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.copy_text(
                                                        body_copy.clone(),
                                                        "响应结果",
                                                        cx,
                                                    );
                                                }))
                                                .child("复制结果")
                                        })),
                                )
                                .children((headers_open && !headers_text.is_empty()).then(|| {
                                    div()
                                        .flex_shrink_0()
                                        .w_full()
                                        .p_2p5()
                                        .rounded(px(8.0))
                                        .bg(p.subcard_bg)
                                        .border_1()
                                        .border_color(p.border_hairline)
                                        .font_family(MONO_FONT)
                                        .text_color(p.text_secondary)
                                        .child(headers_text)
                                }))
                                .child(if let Some(err_msg) = &rec.error {
                                    div()
                                        .w_full()
                                        .p_2p5()
                                        .rounded(px(8.0))
                                        .bg(p.red_soft_bg)
                                        .border_1()
                                        .border_color(p.red_soft_border)
                                        .text_color(p.red_text)
                                        .child(format!("请求失败: {err_msg}"))
                                        .into_any_element()
                                } else if !has_resp {
                                    div()
                                        .py_1()
                                        .text_color(p.text_tertiary)
                                        .child("请求尚未返回响应结果…")
                                        .into_any_element()
                                } else if let Some(summary) = binary_summary {
                                    div()
                                        .w_full()
                                        .p_2p5()
                                        .rounded(px(8.0))
                                        .bg(p.subcard_bg)
                                        .border_1()
                                        .border_color(p.border_hairline)
                                        .text_color(p.text_secondary)
                                        .child(summary)
                                        .into_any_element()
                                } else if let Some(pretty) = resp_pretty {
                                    let chunks = split_display_chunks(&pretty);
                                    div()
                                        .id(SharedString::from(format!("net-resp-body-{req_id}")))
                                        .flex_shrink_0()
                                        .w_full()
                                        .max_h(px(460.0))
                                        .overflow_y_scroll()
                                        .p_2p5()
                                        .rounded(px(8.0))
                                        .bg(p.input_bg)
                                        .border_1()
                                        .border_color(p.border_hairline)
                                        .font_family(MONO_FONT)
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .text_color(p.text_primary)
                                        .children(chunks.into_iter().map(|chunk| {
                                            div().flex_shrink_0().w_full().min_w_0().child(chunk)
                                        }))
                                        .into_any_element()
                                } else {
                                    div()
                                        .py_1()
                                        .text_color(p.text_tertiary)
                                        .child("(空响应体)")
                                        .into_any_element()
                                })
                        }))
                }))
                .into_any_element()
        };

        let status_bar = div()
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
            .child({
                let status_label = self.toast_text.clone().unwrap_or_else(|| {
                    "点击任意 cURL 卡片展开/隐藏响应结果 · 右侧按钮一键复制多行可执行 cURL".into()
                });
                div()
                    .id("net-status-toast")
                    .role(Role::Status)
                    .accessibility_id("net-status-toast")
                    .aria_label(status_label.clone())
                    .min_w_0()
                    .truncate()
                    .text_color(if self.toast_text.is_some() {
                        p.green_text
                    } else {
                        p.text_secondary
                    })
                    .child(status_label)
            })
            .child({
                let counter_str = format!(
                    "{shown_count} / {total_records} 条 · 缓冲 {} / 32 MB",
                    format_byte_size(total_body_bytes as u64)
                );
                div()
                    .id("net-status-counter")
                    .role(Role::Status)
                    .accessibility_id("net-status-counter")
                    .aria_label(counter_str.clone())
                    .flex_shrink_0()
                    .text_color(p.text_tertiary)
                    .child(counter_str)
            });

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
            .child(list_content)
            .child(status_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::HttpHeader;

    fn sample_rec() -> NetworkRecord {
        NetworkRecord {
            request_id: 1,
            started_at_ms: 1_700_000_000_000,
            tz_offset_ms: 0,
            duration_ms: Some(120),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "GET".into(),
            url: "https://qa-bff.vansound.com/api/me/uploads/v2?limit=1".into(),
            request_headers: vec![HttpHeader {
                name: "dev-brand".into(),
                value: "OPPO".into(),
            }],
            request_body: None,
            request_body_bytes: 0,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: None,
            status_code: Some(200),
            status_message: Some("OK".into()),
            response_headers: vec![HttpHeader {
                name: "x-trace-id".into(),
                value: "trace_9981".into(),
            }],
            response_body: Some(r#"{"code":"0000","data":{"totalUnread":5}}"#.into()),
            response_body_bytes: 40,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
        }
    }

    #[test]
    fn search_matches_url_only_and_ignores_headers_or_response_body() {
        let rec = sample_rec();
        assert!(matches_network_url(&rec, "me/uploads/"));
        assert!(matches_network_url(&rec, "uploads v2"));
        assert!(matches_network_url(&rec, "VANSOUND.COM/API/ME"));
        // Must NOT match headers, response headers, or response body
        assert!(!matches_network_url(&rec, "OPPO"));
        assert!(!matches_network_url(&rec, "totalUnread"));
        assert!(!matches_network_url(&rec, "trace_9981"));
        assert!(!matches_network_url(&rec, "uploads nonexistent"));
    }
}
