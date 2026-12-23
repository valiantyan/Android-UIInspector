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
use gpui_component::scroll::ScrollableElement as _;
use inspector_adb::ConnectionMode;
use inspector_protocol::{CurlDisplayLine, NetworkRecord, NetworkState, format_byte_size};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet, VecDeque};

#[cfg(target_os = "macos")]
const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
const MONO_FONT: &str = "monospace";

/// Caps rendered JSON tree rows so expanding a multi-megabyte payload stays responsive on the UI thread.
const MAX_JSON_TREE_ROWS: usize = 4_000;
/// Caps paths collected by "全部展开" so pathological payloads cannot freeze the window.
const MAX_EXPAND_ALL_PATHS: usize = 2_000;
const RESP_SCROLL_MAX_H: f32 = 420.0;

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum JsonPrimitive {
    Null,
    Bool(bool),
    Number(String),
    StringLiteral(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum JsonRowKind {
    CollapsedContainer {
        open_delim: &'static str,
        close_delim: &'static str,
        summary: String,
    },
    OpenContainer {
        open_delim: &'static str,
    },
    CloseContainer {
        close_delim: &'static str,
    },
    EmptyContainer {
        delims: &'static str,
    },
    Primitive(JsonPrimitive),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct JsonTreeRow {
    path: String,
    depth: usize,
    key: Option<String>,
    kind: JsonRowKind,
    trailing_comma: bool,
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
    /// Request IDs whose full multi-line cURL is expanded (default: URL only).
    expanded_curl_ids: HashSet<u64>,
    /// Request IDs whose response panel is expanded (default: hidden).
    expanded_resp_ids: HashSet<u64>,
    /// Request IDs whose response headers block is expanded.
    expanded_header_ids: HashSet<u64>,
    /// Per-request expanded JSON node paths (default: empty = all collapsed).
    expanded_json_paths: HashMap<u64, HashSet<String>>,
    /// When set, the visible request list is frozen to `frozen_records` so live incoming
    /// requests never shift or flicker the user's current position.
    pinned_request_id: Option<u64>,
    frozen_records: Vec<NetworkRecord>,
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
            expanded_curl_ids: HashSet::new(),
            expanded_resp_ids: HashSet::new(),
            expanded_header_ids: HashSet::new(),
            expanded_json_paths: HashMap::new(),
            pinned_request_id: None,
            frozen_records: Vec::new(),
            list_scroll_handle: ScrollHandle::new(),
            toast_text: None,
        }
    }

    fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast_text = Some(format!("✓ 已复制{label}到剪贴板"));
        cx.notify();
    }

    fn toggle_curl(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_curl_ids.remove(&request_id) {
            self.expanded_curl_ids.insert(request_id);
        }
        cx.notify();
    }

    fn toggle_response(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_resp_ids.remove(&request_id) {
            self.expanded_resp_ids.insert(request_id);
        }
        cx.notify();
    }

    fn toggle_headers(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_header_ids.remove(&request_id) {
            self.expanded_header_ids.insert(request_id);
        }
        cx.notify();
    }

    fn toggle_json_node(&mut self, request_id: u64, path: String, cx: &mut Context<Self>) {
        let set = self.expanded_json_paths.entry(request_id).or_default();
        if !set.remove(&path) {
            set.insert(path);
        }
        cx.notify();
    }

    fn expand_all_json(&mut self, request_id: u64, raw_body: &str, cx: &mut Context<Self>) {
        if let Some(val) = parse_response_json(raw_body) {
            let paths = collect_expandable_json_paths(&val, MAX_EXPAND_ALL_PATHS);
            self.expanded_json_paths.insert(request_id, paths);
            cx.notify();
        }
    }

    fn collapse_all_json(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if let Some(set) = self.expanded_json_paths.get_mut(&request_id) {
            set.clear();
        }
        cx.notify();
    }

    fn toggle_pin(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if self.pinned_request_id == Some(request_id) {
            self.unpin(cx);
            return;
        }
        if self.pinned_request_id.is_none() {
            self.frozen_records = self.app.read(cx).network_records.iter().cloned().collect();
        }
        self.pinned_request_id = Some(request_id);
        self.toast_text = Some("📌 已固定当前视图，新请求不会引起列表闪烁滚动".into());
        cx.notify();
    }

    fn unpin(&mut self, cx: &mut Context<Self>) {
        self.pinned_request_id = None;
        self.frozen_records.clear();
        self.toast_text = Some("已取消固定，列表已恢复实时同步".into());
        cx.notify();
    }

    fn reset_local_ui_state(&mut self) {
        self.expanded_curl_ids.clear();
        self.expanded_resp_ids.clear();
        self.expanded_header_ids.clear();
        self.expanded_json_paths.clear();
        self.pinned_request_id = None;
        self.frozen_records.clear();
    }
}

/// Resolves the records to display and how many newer live records are buffered in the background.
/// While pinned, keeps the frozen snapshot order untouched (zero list shift) while refreshing any
/// in-flight record whose response completed after pinning.
fn resolve_source_records(
    live: &VecDeque<NetworkRecord>,
    frozen: Option<&[NetworkRecord]>,
) -> (Vec<NetworkRecord>, usize) {
    let Some(frozen_slice) = frozen else {
        return (live.iter().cloned().collect(), 0);
    };
    let live_by_id: HashMap<u64, &NetworkRecord> = live.iter().map(|r| (r.request_id, r)).collect();
    let mut frozen_ids = HashSet::with_capacity(frozen_slice.len());
    let resolved: Vec<NetworkRecord> = frozen_slice
        .iter()
        .map(|snap| {
            frozen_ids.insert(snap.request_id);
            live_by_id
                .get(&snap.request_id)
                .map(|latest| (*latest).clone())
                .unwrap_or_else(|| snap.clone())
        })
        .collect();
    let hidden_new_count = live
        .iter()
        .filter(|r| !frozen_ids.contains(&r.request_id))
        .count();
    (resolved, hidden_new_count)
}

fn parse_response_json(raw: &str) -> Option<JsonValue> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<JsonValue>(trimmed).ok()
}

fn collect_expandable_json_paths(value: &JsonValue, max_paths: usize) -> HashSet<String> {
    fn walk(val: &JsonValue, path: &str, out: &mut HashSet<String>, max_paths: usize) {
        if out.len() >= max_paths {
            return;
        }
        match val {
            JsonValue::Object(map) if !map.is_empty() => {
                out.insert(path.to_string());
                for (k, v) in map {
                    if out.len() >= max_paths {
                        break;
                    }
                    walk(v, &format!("{path}.{k}"), out, max_paths);
                }
            }
            JsonValue::Array(arr) if !arr.is_empty() => {
                out.insert(path.to_string());
                for (idx, v) in arr.iter().enumerate() {
                    if out.len() >= max_paths {
                        break;
                    }
                    walk(v, &format!("{path}[{idx}]"), out, max_paths);
                }
            }
            _ => {}
        }
    }
    let mut out = HashSet::new();
    walk(value, "$", &mut out, max_paths);
    out
}

fn flatten_json_tree(
    value: &JsonValue,
    expanded: &HashSet<String>,
    max_rows: usize,
) -> (Vec<JsonTreeRow>, bool) {
    struct Ctx<'a> {
        expanded: &'a HashSet<String>,
        max_rows: usize,
        rows: Vec<JsonTreeRow>,
        truncated: bool,
    }

    fn walk(
        ctx: &mut Ctx<'_>,
        key: Option<String>,
        val: &JsonValue,
        path: String,
        depth: usize,
        trailing_comma: bool,
    ) {
        if ctx.rows.len() >= ctx.max_rows {
            ctx.truncated = true;
            return;
        }
        match val {
            JsonValue::Null => ctx.rows.push(JsonTreeRow {
                path,
                depth,
                key,
                kind: JsonRowKind::Primitive(JsonPrimitive::Null),
                trailing_comma,
            }),
            JsonValue::Bool(b) => ctx.rows.push(JsonTreeRow {
                path,
                depth,
                key,
                kind: JsonRowKind::Primitive(JsonPrimitive::Bool(*b)),
                trailing_comma,
            }),
            JsonValue::Number(n) => ctx.rows.push(JsonTreeRow {
                path,
                depth,
                key,
                kind: JsonRowKind::Primitive(JsonPrimitive::Number(n.to_string())),
                trailing_comma,
            }),
            JsonValue::String(s) => {
                let literal = serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""));
                ctx.rows.push(JsonTreeRow {
                    path,
                    depth,
                    key,
                    kind: JsonRowKind::Primitive(JsonPrimitive::StringLiteral(literal)),
                    trailing_comma,
                });
            }
            JsonValue::Object(map) => {
                if map.is_empty() {
                    ctx.rows.push(JsonTreeRow {
                        path,
                        depth,
                        key,
                        kind: JsonRowKind::EmptyContainer { delims: "{}" },
                        trailing_comma,
                    });
                    return;
                }
                if !ctx.expanded.contains(&path) {
                    ctx.rows.push(JsonTreeRow {
                        path,
                        depth,
                        key,
                        kind: JsonRowKind::CollapsedContainer {
                            open_delim: "{",
                            close_delim: "}",
                            summary: format!("{} keys", map.len()),
                        },
                        trailing_comma,
                    });
                    return;
                }
                ctx.rows.push(JsonTreeRow {
                    path: path.clone(),
                    depth,
                    key,
                    kind: JsonRowKind::OpenContainer { open_delim: "{" },
                    trailing_comma: false,
                });
                let len = map.len();
                for (idx, (k, v)) in map.iter().enumerate() {
                    if ctx.rows.len() >= ctx.max_rows {
                        ctx.truncated = true;
                        return;
                    }
                    walk(
                        ctx,
                        Some(k.clone()),
                        v,
                        format!("{path}.{k}"),
                        depth + 1,
                        idx + 1 < len,
                    );
                }
                if ctx.rows.len() < ctx.max_rows {
                    ctx.rows.push(JsonTreeRow {
                        path: format!("{path}#close"),
                        depth,
                        key: None,
                        kind: JsonRowKind::CloseContainer { close_delim: "}" },
                        trailing_comma,
                    });
                } else {
                    ctx.truncated = true;
                }
            }
            JsonValue::Array(arr) => {
                if arr.is_empty() {
                    ctx.rows.push(JsonTreeRow {
                        path,
                        depth,
                        key,
                        kind: JsonRowKind::EmptyContainer { delims: "[]" },
                        trailing_comma,
                    });
                    return;
                }
                if !ctx.expanded.contains(&path) {
                    ctx.rows.push(JsonTreeRow {
                        path,
                        depth,
                        key,
                        kind: JsonRowKind::CollapsedContainer {
                            open_delim: "[",
                            close_delim: "]",
                            summary: format!("{} items", arr.len()),
                        },
                        trailing_comma,
                    });
                    return;
                }
                ctx.rows.push(JsonTreeRow {
                    path: path.clone(),
                    depth,
                    key,
                    kind: JsonRowKind::OpenContainer { open_delim: "[" },
                    trailing_comma: false,
                });
                let len = arr.len();
                for (idx, v) in arr.iter().enumerate() {
                    if ctx.rows.len() >= ctx.max_rows {
                        ctx.truncated = true;
                        return;
                    }
                    walk(
                        ctx,
                        None,
                        v,
                        format!("{path}[{idx}]"),
                        depth + 1,
                        idx + 1 < len,
                    );
                }
                if ctx.rows.len() < ctx.max_rows {
                    ctx.rows.push(JsonTreeRow {
                        path: format!("{path}#close"),
                        depth,
                        key: None,
                        kind: JsonRowKind::CloseContainer { close_delim: "]" },
                        trailing_comma,
                    });
                } else {
                    ctx.truncated = true;
                }
            }
        }
    }

    let mut ctx = Ctx {
        expanded,
        max_rows,
        rows: Vec::new(),
        truncated: false,
    };
    walk(&mut ctx, None, value, "$".to_string(), 0, false);
    (ctx.rows, ctx.truncated)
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

/// Splits long non-JSON text into ~40-line chunks so GPUI renders large bodies smoothly.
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
        .role(Role::Region)
        .accessibility_id(SharedString::from(format!("net-curl-code-{req_id}")))
        .aria_label("完整 cURL")
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .font_family(MONO_FONT)
        .text_xs()
        .flex()
        .flex_col()
        .gap_0p5()
        .children(lines.into_iter().enumerate().map(|(line_idx, line)| {
            let indent_px = if line.indent { px(14.0) } else { px(0.0) };
            let slash = line.trailing_slash;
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

fn render_json_tree_row(
    p: GlassPalette,
    req_id: u64,
    row_idx: usize,
    row: JsonTreeRow,
    cx: &mut Context<NetworkWindowView>,
) -> gpui::AnyElement {
    let indent_px = px((row.depth as f32) * 16.0);
    let comma_el = row.trailing_comma.then(|| {
        div()
            .flex_shrink_0()
            .text_color(p.text_secondary)
            .child(",")
    });
    let key_pair = row.key.as_ref().map(|k| {
        let key_lit = serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\""));
        (
            div()
                .flex_shrink_0()
                .text_color(p.purple_text)
                .child(key_lit),
            div()
                .flex_shrink_0()
                .text_color(p.text_secondary)
                .child(": "),
        )
    });

    match row.kind {
        JsonRowKind::CollapsedContainer {
            open_delim,
            close_delim,
            summary,
        } => {
            let toggle_path = row.path.clone();
            let aria_name = match &row.key {
                Some(k) => format!("JSON 节点 {k} {open_delim} {summary} {close_delim}"),
                None => format!("JSON 节点 {open_delim} {summary} {close_delim}"),
            };
            let node_id = SharedString::from(format!("net-json-node-{req_id}-{row_idx}"));
            div()
                .id(node_id.clone())
                .role(Role::Button)
                .accessibility_id(node_id)
                .aria_label(aria_name)
                .aria_expanded(false)
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .pl(indent_px)
                .py_0p5()
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_json_node(req_id, toggle_path.clone(), cx);
                }))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(12.0))
                        .text_color(p.text_tertiary)
                        .child("▸"),
                )
                .when_some(key_pair, |d, (k_el, colon_el)| {
                    d.child(k_el).child(colon_el)
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(open_delim),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .rounded(px(4.0))
                        .bg(p.subcard_bg)
                        .border_1()
                        .border_color(p.border_hairline)
                        .text_color(p.text_secondary)
                        .child(summary),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(close_delim),
                )
                .children(comma_el)
                .into_any_element()
        }
        JsonRowKind::OpenContainer { open_delim } => {
            let toggle_path = row.path.clone();
            let aria_name = match &row.key {
                Some(k) => format!("JSON 节点 {k} {open_delim}"),
                None => format!("JSON 节点 {open_delim}"),
            };
            let node_id = SharedString::from(format!("net-json-node-{req_id}-{row_idx}"));
            div()
                .id(node_id.clone())
                .role(Role::Button)
                .accessibility_id(node_id)
                .aria_label(aria_name)
                .aria_expanded(true)
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .pl(indent_px)
                .py_0p5()
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_json_node(req_id, toggle_path.clone(), cx);
                }))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(12.0))
                        .text_color(p.text_tertiary)
                        .child("▾"),
                )
                .when_some(key_pair, |d, (k_el, colon_el)| {
                    d.child(k_el).child(colon_el)
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(open_delim),
                )
                .into_any_element()
        }
        JsonRowKind::CloseContainer { close_delim } => div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .pl(indent_px + px(16.0))
            .py_0p5()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(close_delim),
            )
            .children(comma_el)
            .into_any_element(),
        JsonRowKind::EmptyContainer { delims } => div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .pl(indent_px + px(16.0))
            .py_0p5()
            .flex()
            .flex_wrap()
            .items_center()
            .when_some(key_pair, |d, (k_el, colon_el)| {
                d.child(k_el).child(colon_el)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(delims),
            )
            .children(comma_el)
            .into_any_element(),
        JsonRowKind::Primitive(prim) => {
            let val_el = match prim {
                JsonPrimitive::Null => div()
                    .min_w_0()
                    .text_color(p.text_tertiary)
                    .child("null")
                    .into_any_element(),
                JsonPrimitive::Bool(b) => div()
                    .min_w_0()
                    .text_color(p.amber_text)
                    .child(if b { "true" } else { "false" })
                    .into_any_element(),
                JsonPrimitive::Number(n) => div()
                    .min_w_0()
                    .text_color(p.accent_text)
                    .child(n)
                    .into_any_element(),
                JsonPrimitive::StringLiteral(s) => div()
                    .min_w_0()
                    .text_color(p.green_text)
                    .child(s)
                    .into_any_element(),
            };
            div()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .pl(indent_px + px(16.0))
                .py_0p5()
                .flex()
                .flex_wrap()
                .items_start()
                .when_some(key_pair, |d, (k_el, colon_el)| {
                    d.child(k_el).child(colon_el)
                })
                .child(val_el)
                .children(comma_el)
                .into_any_element()
        }
    }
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

        // If records were cleared externally (e.g. process disconnected), drop stale freeze snapshot.
        let frozen_slice = if self.pinned_request_id.is_some() && !self.frozen_records.is_empty() {
            Some(self.frozen_records.as_slice())
        } else {
            None
        };
        let (source_records, hidden_new_count) =
            resolve_source_records(&app_ref.network_records, frozen_slice);
        let pinned_request_id = self.pinned_request_id;

        let query = self.search_text.trim().to_string();
        let search_active = !query.is_empty();
        let method_filter = self.method_filter;
        let only_matches = self.only_matches;

        // Keep chronological order so surrounding context stays visible by default,
        // highlighting every URL-matched card and allowing instant jump via ScrollHandle.
        let mut display_rows: Vec<(NetworkRecord, String, bool, Option<usize>)> = Vec::new();
        let mut match_row_indices: Vec<usize> = Vec::new();
        for rec in source_records {
            if !method_filter.matches(&rec.method) {
                continue;
            }
            let curl = rec.format_curl();
            let matched = search_active && matches_network_url(&rec, &query);
            if search_active && only_matches && !matched {
                continue;
            }
            let row_idx = display_rows.len();
            let match_ordinal = if matched {
                let ord = match_row_indices.len();
                match_row_indices.push(row_idx);
                Some(ord)
            } else {
                None
            };
            display_rows.push((rec, curl, matched, match_ordinal));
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
                        total_records > 0 || pinned_request_id.is_some(),
                        cx.listener(move |this, _, _, cx| {
                            this.reset_local_ui_state();
                            app_for_clear.update(cx, |app, cx| {
                                app.clear_network_records(cx);
                            });
                            cx.notify();
                        }),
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

        let pin_banner = pinned_request_id.map(|_| {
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.unpin(cx);
                        }))
                        .child("取消固定并同步"),
                )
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
                            "在目标 Debug App 中触发 OkHttp / Retrofit / HttpURLConnection 请求后将自动捕获 URL 与 cURL（不支持 WebView / Flutter / 纯 Native 流量）。"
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
                    |(row_idx, (rec, curl, is_match, match_ordinal))| {
                    let req_id = rec.request_id;
                    let is_curl_open = self.expanded_curl_ids.contains(&req_id);
                    let is_resp_open = self.expanded_resp_ids.contains(&req_id);
                    let headers_open = self.expanded_header_ids.contains(&req_id);
                    let is_pinned = pinned_request_id == Some(req_id);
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
                    let req_header_count = rec.request_headers.len();
                    let curl_for_copy = curl;
                    let resp_pretty = rec.pretty_response_body();
                    let resp_for_copy = resp_pretty.clone();
                    let binary_summary = rec.binary_response_summary();
                    let resp_header_count = rec.response_headers.len();
                    let raw_body_for_json = if rec.response_body_binary {
                        None
                    } else {
                        rec.response_body.clone()
                    };
                    let parsed_json = raw_body_for_json
                        .as_deref()
                        .and_then(parse_response_json);

                    let card_bg = if is_match {
                        gpui::Background::from(p.amber_soft_bg)
                    } else {
                        p.surface_bg()
                    };
                    let card_border = if is_pinned {
                        p.border_accent
                    } else if is_active_match {
                        p.amber_text
                    } else if is_match {
                        p.amber_soft_border
                    } else if is_curl_open || is_resp_open {
                        p.border_strong
                    } else {
                        p.border_hairline
                    };

                    let resp_btn_label = if !has_resp {
                        "等待响应"
                    } else if is_resp_open {
                        "▾ 收起结果"
                    } else {
                        "▸ 查看结果"
                    };
                    let resp_btn_aria = if !has_resp {
                        "等待响应"
                    } else if is_resp_open {
                        "收起结果"
                    } else {
                        "查看结果"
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
                            div()
                                .flex_shrink_0()
                                .w_full()
                                .p_3()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    // Top meta & actions bar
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
                                                        format!(
                                                            "🔍 匹配 {}/{}",
                                                            match_ordinal.unwrap_or(0) + 1,
                                                            match_count
                                                        )
                                                    } else {
                                                        format!(
                                                            "🔍 匹配 #{}",
                                                            match_ordinal.unwrap_or(0) + 1
                                                        )
                                                    };
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "net-match-badge-{req_id}"
                                                        )))
                                                        .role(Role::Status)
                                                        .accessibility_id(SharedString::from(
                                                            format!("net-match-badge-{req_id}"),
                                                        ))
                                                        .aria_label(badge_text.clone())
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(6.0))
                                                        .bg(p.amber_soft_bg)
                                                        .border_1()
                                                        .border_color(if is_active_match {
                                                            p.amber_text
                                                        } else {
                                                            p.amber_soft_border
                                                        })
                                                        .text_color(p.amber_text)
                                                        .font_weight(if is_active_match {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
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
                                                .flex_wrap()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    // Pin/freeze button preventing list jump/flicker
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-net-pin-{req_id}"
                                                        )))
                                                        .role(Role::Button)
                                                        .accessibility_id(SharedString::from(
                                                            format!("btn-net-pin-{req_id}"),
                                                        ))
                                                        .aria_label(if is_pinned {
                                                            "已固定"
                                                        } else {
                                                            "固定"
                                                        })
                                                        .px_2p5()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(if is_pinned {
                                                            gpui::Background::from(p.accent_soft_bg)
                                                        } else {
                                                            p.pill_bg()
                                                        })
                                                        .border_1()
                                                        .border_color(if is_pinned {
                                                            p.border_accent
                                                        } else {
                                                            p.border_hairline
                                                        })
                                                        .hover(move |s| {
                                                            s.border_color(p.border_accent)
                                                        })
                                                        .text_color(if is_pinned {
                                                            p.accent_text
                                                        } else {
                                                            p.text_primary
                                                        })
                                                        .font_weight(if is_pinned {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_pin(req_id, cx);
                                                            },
                                                        ))
                                                        .child(if is_pinned {
                                                            "📌 已固定"
                                                        } else {
                                                            "📌 固定"
                                                        }),
                                                )
                                                .child(
                                                    // Independent response toggle button
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "btn-net-resp-{req_id}"
                                                        )))
                                                        .role(Role::Button)
                                                        .accessibility_id(SharedString::from(
                                                            format!("btn-net-resp-{req_id}"),
                                                        ))
                                                        .aria_label(resp_btn_aria)
                                                        .aria_expanded(is_resp_open)
                                                        .px_2p5()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(if is_resp_open {
                                                            gpui::Background::from(p.accent_soft_bg)
                                                        } else {
                                                            p.pill_bg()
                                                        })
                                                        .border_1()
                                                        .border_color(if is_resp_open {
                                                            p.accent_soft_border
                                                        } else {
                                                            p.border_hairline
                                                        })
                                                        .text_color(if !has_resp {
                                                            p.text_tertiary
                                                        } else if is_resp_open {
                                                            p.accent_text
                                                        } else {
                                                            p.text_primary
                                                        })
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .cursor_pointer()
                                                        .hover(move |s| {
                                                            s.border_color(p.border_accent)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.toggle_response(req_id, cx);
                                                            },
                                                        ))
                                                        .child(resp_btn_label),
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
                                .child(
                                    // Optimization 1: URL-only card by default; click to expand/collapse full cURL
                                    div()
                                        .id(SharedString::from(format!(
                                            "net-curl-trigger-{req_id}"
                                        )))
                                        .role(Role::Button)
                                        .accessibility_id(SharedString::from(format!(
                                            "net-curl-trigger-{req_id}"
                                        )))
                                        .aria_label(format!("{} {}", rec.method, rec.url))
                                        .aria_expanded(is_curl_open)
                                        .flex_shrink_0()
                                        .w_full()
                                        .min_w_0()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(8.0))
                                        .bg(if is_match {
                                            p.amber_soft_bg
                                        } else {
                                            p.input_bg
                                        })
                                        .border_1()
                                        .border_color(if is_match {
                                            p.amber_soft_border
                                        } else if is_curl_open {
                                            p.border_accent
                                        } else {
                                            p.border_hairline
                                        })
                                        .hover(move |s| s.border_color(p.border_accent))
                                        .cursor_pointer()
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_curl(req_id, cx);
                                        }))
                                        .child(if !is_curl_open {
                                            let hint = if req_header_count > 0 {
                                                format!("展开 cURL ({req_header_count} Headers)")
                                            } else {
                                                "展开 cURL".to_string()
                                            };
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .text_xs()
                                                                .text_color(p.text_tertiary)
                                                                .child("▸"),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .font_family(MONO_FONT)
                                                                .text_xs()
                                                                .text_color(p.green_text)
                                                                .truncate()
                                                                .child(rec.url.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_xs()
                                                        .text_color(p.text_tertiary)
                                                        .child(hint),
                                                )
                                                .into_any_element()
                                        } else {
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .pb_1()
                                                        .border_b_1()
                                                        .border_color(p.divider)
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_2()
                                                        .text_xs()
                                                        .text_color(p.text_tertiary)
                                                        .child("▾ 完整 cURL（点击收起为 URL）")
                                                        .child(format!(
                                                            "{req_header_count} Headers"
                                                        )),
                                                )
                                                .child(render_curl_syntax_block(
                                                    p,
                                                    curl_lines,
                                                    req_id,
                                                    is_match,
                                                ))
                                                .into_any_element()
                                        }),
                                ),
                        )
                        .children(is_resp_open.then(|| {
                            let headers_text: String = rec
                                .response_headers
                                .iter()
                                .map(|h| format!("{}: {}", h.name, h.value))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let has_json_tree = parsed_json.is_some();
                            let raw_for_expand_all = raw_body_for_json.clone();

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
                                                .flex_wrap()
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
                                                }))
                                                .children(has_json_tree.then(|| {
                                                    let raw_clone = raw_for_expand_all
                                                        .clone()
                                                        .unwrap_or_default();
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "btn-net-json-expand-all-{req_id}"
                                                                )))
                                                                .role(Role::Button)
                                                                .accessibility_id(
                                                                    SharedString::from(format!(
                                                                        "btn-net-json-expand-all-{req_id}"
                                                                    )),
                                                                )
                                                                .aria_label("全部展开")
                                                                .cursor_pointer()
                                                                .text_color(p.text_secondary)
                                                                .hover(move |s| {
                                                                    s.text_color(p.text_primary)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        this.expand_all_json(
                                                                            req_id,
                                                                            &raw_clone,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child("全部展开"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "btn-net-json-collapse-all-{req_id}"
                                                                )))
                                                                .role(Role::Button)
                                                                .accessibility_id(
                                                                    SharedString::from(format!(
                                                                        "btn-net-json-collapse-all-{req_id}"
                                                                    )),
                                                                )
                                                                .aria_label("全部收起")
                                                                .cursor_pointer()
                                                                .text_color(p.text_secondary)
                                                                .hover(move |s| {
                                                                    s.text_color(p.text_primary)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        this.collapse_all_json(
                                                                            req_id, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child("全部收起"),
                                                        )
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
                                } else if let Some(json_val) = parsed_json {
                                    let empty_set = HashSet::new();
                                    let expanded_set = self
                                        .expanded_json_paths
                                        .get(&req_id)
                                        .unwrap_or(&empty_set);
                                    let (rows, truncated) = flatten_json_tree(
                                        &json_val,
                                        expanded_set,
                                        MAX_JSON_TREE_ROWS,
                                    );
                                    let rendered_rows: Vec<gpui::AnyElement> = rows
                                        .into_iter()
                                        .enumerate()
                                        .map(|(idx, row)| {
                                            render_json_tree_row(p, req_id, idx, row, cx)
                                        })
                                        .collect();

                                    // `.occlude()` blocks scroll wheel bleed-through to the outer
                                    // request list; `overflow_y_scrollbar()` gives a real vertical
                                    // scrollbar and proper `max_h` viewport clamping.
                                    div()
                                        .id(SharedString::from(format!(
                                            "net-resp-body-wrap-{req_id}"
                                        )))
                                        .flex_shrink_0()
                                        .w_full()
                                        .rounded(px(8.0))
                                        .bg(p.input_bg)
                                        .border_1()
                                        .border_color(p.border_hairline)
                                        .overflow_hidden()
                                        .occlude()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "net-resp-body-{req_id}"
                                                )))
                                                .w_full()
                                                .max_h(px(RESP_SCROLL_MAX_H))
                                                .p_2p5()
                                                .pr_4()
                                                .font_family(MONO_FONT)
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .text_color(p.text_primary)
                                                .overflow_y_scrollbar()
                                                .id(SharedString::from(format!(
                                                    "net-resp-scroll-{req_id}"
                                                )))
                                                .children(rendered_rows)
                                                .children(truncated.then(|| {
                                                    div()
                                                        .flex_shrink_0()
                                                        .pt_1p5()
                                                        .text_color(p.amber_text)
                                                        .child(format!(
                                                            "… 已展开前 {MAX_JSON_TREE_ROWS} 行（为保障流畅已截断，可收起部分分支或点击「复制结果」查看完整 JSON）"
                                                        ))
                                                })),
                                        )
                                        .into_any_element()
                                } else if let Some(pretty) = resp_pretty {
                                    let chunks = split_display_chunks(&pretty);
                                    div()
                                        .id(SharedString::from(format!(
                                            "net-resp-body-wrap-{req_id}"
                                        )))
                                        .flex_shrink_0()
                                        .w_full()
                                        .rounded(px(8.0))
                                        .bg(p.input_bg)
                                        .border_1()
                                        .border_color(p.border_hairline)
                                        .overflow_hidden()
                                        .occlude()
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "net-resp-body-{req_id}"
                                                )))
                                                .w_full()
                                                .max_h(px(RESP_SCROLL_MAX_H))
                                                .p_2p5()
                                                .pr_4()
                                                .font_family(MONO_FONT)
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .text_color(p.text_primary)
                                                .overflow_y_scrollbar()
                                                .id(SharedString::from(format!(
                                                    "net-resp-scroll-{req_id}"
                                                )))
                                                .children(chunks.into_iter().map(|chunk| {
                                                    div()
                                                        .flex_shrink_0()
                                                        .w_full()
                                                        .min_w_0()
                                                        .child(chunk)
                                                })),
                                        )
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
                    "点击 URL 展开完整 cURL · 点击「查看结果」折叠查看 JSON · 点击「📌 固定」冻结防跳动".into()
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
            .children(pin_banner)
            .child(list_content)
            .child(status_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::HttpHeader;

    fn sample_rec_with_id(id: u64, url: &str) -> NetworkRecord {
        NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_000 + id as i64,
            tz_offset_ms: 0,
            duration_ms: Some(120),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "GET".into(),
            url: url.into(),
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
            response_body: Some(
                r#"{"code":"0000","data":{"items":[{"id":"HASHTAG_102","title":"原声吉他"}],"total":1}}"#
                    .into(),
            ),
            response_body_bytes: 92,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
        }
    }

    #[test]
    fn search_matches_url_only_and_ignores_headers_or_response_body() {
        let rec = sample_rec_with_id(1, "https://qa-bff.vansound.com/api/me/uploads/v2?limit=1");
        assert!(matches_network_url(&rec, "me/uploads/"));
        assert!(matches_network_url(&rec, "uploads v2"));
        assert!(matches_network_url(&rec, "VANSOUND.COM/API/ME"));
        assert!(!matches_network_url(&rec, "OPPO"));
        assert!(!matches_network_url(&rec, "HASHTAG_102"));
        assert!(!matches_network_url(&rec, "trace_9981"));
        assert!(!matches_network_url(&rec, "uploads nonexistent"));
    }

    #[test]
    fn json_tree_starts_all_collapsed_and_expands_node_by_node() {
        let raw =
            r#"{"code":"0000","data":{"items":[{"id":"HASHTAG_102","flag":false}],"total":1}}"#;
        let val = parse_response_json(raw).expect("valid json");

        // Initially empty expanded set -> single collapsed root row
        let mut expanded = HashSet::new();
        let (rows, truncated) = flatten_json_tree(&val, &expanded, MAX_JSON_TREE_ROWS);
        assert!(!truncated);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "$");
        assert_eq!(
            rows[0].kind,
            JsonRowKind::CollapsedContainer {
                open_delim: "{",
                close_delim: "}",
                summary: "2 keys".into(),
            }
        );

        // Expand root `$`: reveals `code` primitive and collapsed `data` node, not inner `items`
        expanded.insert("$".into());
        let (rows, _) = flatten_json_tree(&val, &expanded, MAX_JSON_TREE_ROWS);
        assert_eq!(rows.len(), 4); // `{`, `"code"`, `"data": { 2 keys }`, `}`
        assert_eq!(rows[1].key.as_deref(), Some("code"));
        assert_eq!(rows[2].path, "$.data");
        assert!(matches!(
            rows[2].kind,
            JsonRowKind::CollapsedContainer { .. }
        ));

        // Expand `$.data`: reveals collapsed `items` array (`1 items`) and `total` number
        expanded.insert("$.data".into());
        let (rows, _) = flatten_json_tree(&val, &expanded, MAX_JSON_TREE_ROWS);
        assert!(rows.iter().any(|r| r.path == "$.data.items"
            && matches!(
                &r.kind,
                JsonRowKind::CollapsedContainer { summary, .. } if summary == "1 items"
            )));
        assert!(!rows.iter().any(|r| r.path == "$.data.items[0]"));

        // Expand all collects every container path and exposes leaf fields
        let all_paths = collect_expandable_json_paths(&val, MAX_EXPAND_ALL_PATHS);
        assert!(all_paths.contains("$"));
        assert!(all_paths.contains("$.data"));
        assert!(all_paths.contains("$.data.items"));
        assert!(all_paths.contains("$.data.items[0]"));
        let (rows, _) = flatten_json_tree(&val, &all_paths, MAX_JSON_TREE_ROWS);
        assert!(rows.iter().any(|r| r.path == "$.data.items[0].id"));
        assert!(rows.iter().any(|r| r.path == "$.data.items[0].flag"));
    }

    #[test]
    fn json_tree_respects_row_cap_and_rejects_non_json() {
        assert!(parse_response_json("<html>not json</html>").is_none());
        let val = parse_response_json(r#"{"a":1,"b":2,"c":3,"d":4}"#).unwrap();
        let expanded = collect_expandable_json_paths(&val, 10);
        let (rows, truncated) = flatten_json_tree(&val, &expanded, 3);
        assert!(truncated);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn pin_freeze_keeps_order_stable_counts_hidden_new_records_and_updates_inflight_in_place() {
        let mut live = VecDeque::new();
        let mut r2 = sample_rec_with_id(2, "https://api.example.com/v2");
        r2.state = NetworkState::Pending;
        r2.status_code = None;
        r2.response_body = None;
        let r1 = sample_rec_with_id(1, "https://api.example.com/v1");
        live.push_front(r1);
        live.push_front(r2);

        // User pins while seeing [id=2 (pending), id=1]
        let frozen: Vec<NetworkRecord> = live.iter().cloned().collect();

        // Two new requests arrive at the front AND id=2 finishes in place
        live.push_front(sample_rec_with_id(3, "https://api.example.com/v3"));
        live.push_front(sample_rec_with_id(4, "https://api.example.com/v4"));
        if let Some(rec2) = live.iter_mut().find(|r| r.request_id == 2) {
            rec2.state = NetworkState::Completed;
            rec2.status_code = Some(200);
            rec2.response_body = Some(r#"{"ok":true}"#.into());
        }

        let (resolved, hidden_new) = resolve_source_records(&live, Some(&frozen));
        assert_eq!(hidden_new, 2);
        // Order and length stay identical to snapshot (zero scroll shift)
        assert_eq!(
            resolved.iter().map(|r| r.request_id).collect::<Vec<_>>(),
            vec![2, 1]
        );
        // In-flight record #2 received its completed response in place
        assert_eq!(resolved[0].status_code, Some(200));
        assert_eq!(resolved[0].response_body.as_deref(), Some(r#"{"ok":true}"#));
    }
}
