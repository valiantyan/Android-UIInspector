use crate::state::InspectorApp;
use crate::views::action_btn;
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassThemeMode, macos_traffic_light_gutter};
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ListAlignment, ListHorizontalSizingBehavior, ListOffset, ListState, ParentElement, Pixels,
    Point, Render, Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    Subscription, UniformListScrollHandle, Window, WindowControlArea, div, list, point,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::{ScrollableElement as _, ScrollbarAxis};
use inspector_adb::ConnectionMode;
use inspector_protocol::{CurlDisplayLine, NetworkRecord, NetworkState, format_byte_size};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

#[cfg(target_os = "macos")]
const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
const MONO_FONT: &str = "monospace";

/// Caps rendered JSON tree rows so expanding a multi-megabyte payload stays responsive on the UI thread.
const MAX_JSON_TREE_ROWS: usize = 20_000;
/// Caps paths collected by "全部展开" so pathological payloads cannot freeze the window.
const MAX_EXPAND_ALL_PATHS: usize = 2_000;
/// Caps non-JSON / truncated plain-text response lines rendered in the virtualized viewer.
const MAX_PLAIN_DISPLAY_LINES: usize = 20_000;
/// Soft-wrap threshold for single plain-text lines (e.g. minified 2MB truncated JSON).
const PLAIN_LINE_WRAP_CHARS: usize = 240;
/// Display cap for a single JSON string literal row so huge base64 values never stall text shaping.
const MAX_JSON_STRING_DISPLAY_CHARS: usize = 4_096;
const JSON_ROW_HEIGHT: f32 = 22.0;
const RESP_SCROLL_MAX_H: f32 = 380.0;
const RESP_BOX_VPAD: f32 = 16.0;
const COLLAPSED_CARD_ESTIMATE_H: f32 = 108.0;
const LIST_OVERDRAW_PX: f32 = 240.0;
/// Threshold above which JSON parsing / plain-line wrapping is offloaded off the GPUI main thread.
const ASYNC_PARSE_THRESHOLD_BYTES: usize = 64 * 1024;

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

#[derive(Clone)]
struct CachedCurlEntry {
    record: Arc<NetworkRecord>,
    lines: Arc<Vec<CurlDisplayLine>>,
}

#[derive(Clone)]
enum CachedResponseBody {
    Json {
        parsed: Arc<JsonValue>,
        expand_gen: u64,
        rows: Arc<Vec<JsonTreeRow>>,
        truncated: bool,
        widest_idx: usize,
    },
    Plain {
        lines: Arc<Vec<String>>,
        truncated: bool,
        widest_idx: usize,
    },
    Parsing,
    Empty,
}

#[derive(Clone)]
struct CachedResponseEntry {
    record: Arc<NetworkRecord>,
    body: CachedResponseBody,
}

struct DisplayRow {
    rec: Arc<NetworkRecord>,
    is_match: bool,
    match_ordinal: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ListSyncAction {
    NoChange,
    Patch {
        drop_tail_from: Option<usize>,
        prepend_count: usize,
        append_count: usize,
    },
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct NestedScrollDecision {
    consume: bool,
    clamped_offset: Option<Point<Pixels>>,
}

pub struct NetworkWindowView {
    app: Entity<InspectorApp>,
    _app_obs: Subscription,
    _net_sig_obs: Subscription,
    observed_app: ObservedAppState,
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
    /// Per-request generation counter bumped whenever JSON expand/collapse changes.
    json_expand_gens: HashMap<u64, u64>,
    /// When set, the visible request list is frozen to `frozen_records` so live incoming
    /// requests never shift or flicker the user's current position.
    pinned_request_id: Option<u64>,
    frozen_records: Vec<Arc<NetworkRecord>>,
    list_state: ListState,
    rendered_row_ids: Vec<u64>,
    dirty_list_ids: HashSet<u64>,
    resp_scroll_handles: HashMap<u64, UniformListScrollHandle>,
    resp_cache: HashMap<u64, CachedResponseEntry>,
    curl_cache: HashMap<u64, CachedCurlEntry>,
    toast_text: Option<String>,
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
            _net_sig_obs: net_sig_obs,
            observed_app: initial_observed,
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
            json_expand_gens: HashMap::new(),
            pinned_request_id: None,
            frozen_records: Vec::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW_PX)),
            rendered_row_ids: Vec::new(),
            dirty_list_ids: HashSet::new(),
            resp_scroll_handles: HashMap::new(),
            resp_cache: HashMap::new(),
            curl_cache: HashMap::new(),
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
        } else {
            self.curl_cache.remove(&request_id);
        }
        self.dirty_list_ids.insert(request_id);
        cx.notify();
    }

    fn toggle_response(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_resp_ids.remove(&request_id) {
            self.expanded_resp_ids.insert(request_id);
        } else {
            self.resp_scroll_handles.remove(&request_id);
            self.resp_cache.remove(&request_id);
        }
        self.dirty_list_ids.insert(request_id);
        cx.notify();
    }

    fn toggle_headers(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_header_ids.remove(&request_id) {
            self.expanded_header_ids.insert(request_id);
        }
        self.dirty_list_ids.insert(request_id);
        cx.notify();
    }

    fn bump_json_expand_gen(&mut self, request_id: u64) {
        let entry = self.json_expand_gens.entry(request_id).or_insert(0);
        *entry = entry.wrapping_add(1);
        self.dirty_list_ids.insert(request_id);
    }

    fn toggle_json_node(&mut self, request_id: u64, path: String, cx: &mut Context<Self>) {
        let set = self.expanded_json_paths.entry(request_id).or_default();
        if !set.remove(&path) {
            set.insert(path);
        }
        self.bump_json_expand_gen(request_id);
        cx.notify();
    }

    fn expand_all_json(
        &mut self,
        request_id: u64,
        rec: &Arc<NetworkRecord>,
        cx: &mut Context<Self>,
    ) {
        let parsed = self
            .resp_cache
            .get(&request_id)
            .and_then(|entry| match &entry.body {
                CachedResponseBody::Json { parsed, .. } if Arc::ptr_eq(&entry.record, rec) => {
                    Some(parsed.clone())
                }
                _ => None,
            })
            .or_else(|| {
                rec.response_body
                    .as_deref()
                    .and_then(parse_response_json)
                    .map(Arc::new)
            });
        if let Some(val) = parsed {
            let paths = collect_expandable_json_paths(&val, MAX_EXPAND_ALL_PATHS);
            self.expanded_json_paths.insert(request_id, paths);
            self.bump_json_expand_gen(request_id);
            cx.notify();
        }
    }

    fn collapse_all_json(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if let Some(set) = self.expanded_json_paths.get_mut(&request_id) {
            set.clear();
        }
        self.bump_json_expand_gen(request_id);
        cx.notify();
    }

    fn toggle_pin(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if self.pinned_request_id == Some(request_id) {
            self.unpin(cx);
            return;
        }
        if self.pinned_request_id.is_none() {
            self.frozen_records = self.app.read(cx).network_records_snapshot();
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
        self.json_expand_gens.clear();
        self.pinned_request_id = None;
        self.frozen_records.clear();
        self.rendered_row_ids.clear();
        self.dirty_list_ids.clear();
        self.resp_scroll_handles.clear();
        self.resp_cache.clear();
        self.curl_cache.clear();
        self.list_state.reset(0);
    }

    fn ensure_cached_curl(&mut self, rec: &Arc<NetworkRecord>) -> Arc<Vec<CurlDisplayLine>> {
        let req_id = rec.request_id;
        if let Some(entry) = self.curl_cache.get(&req_id)
            && Arc::ptr_eq(&entry.record, rec)
        {
            return entry.lines.clone();
        }
        let lines = Arc::new(rec.curl_lines());
        self.curl_cache.insert(
            req_id,
            CachedCurlEntry {
                record: rec.clone(),
                lines: lines.clone(),
            },
        );
        self.dirty_list_ids.insert(req_id);
        lines
    }

    fn ensure_cached_response(
        &mut self,
        rec: &Arc<NetworkRecord>,
        cx: &mut Context<Self>,
    ) -> CachedResponseBody {
        let req_id = rec.request_id;
        let expand_gen = self.json_expand_gens.get(&req_id).copied().unwrap_or(0);
        if let Some(entry) = self.resp_cache.get(&req_id)
            && Arc::ptr_eq(&entry.record, rec)
        {
            match &entry.body {
                CachedResponseBody::Json {
                    parsed,
                    expand_gen: cached_gen,
                    ..
                } if *cached_gen != expand_gen => {
                    let parsed = parsed.clone();
                    let empty_set = HashSet::new();
                    let expanded_set = self.expanded_json_paths.get(&req_id).unwrap_or(&empty_set);
                    let (rows, truncated) =
                        flatten_json_tree(&parsed, expanded_set, MAX_JSON_TREE_ROWS);
                    let widest_idx = find_widest_json_row(&rows);
                    let body = CachedResponseBody::Json {
                        parsed,
                        expand_gen,
                        rows: Arc::new(rows),
                        truncated,
                        widest_idx,
                    };
                    self.resp_cache.insert(
                        req_id,
                        CachedResponseEntry {
                            record: rec.clone(),
                            body: body.clone(),
                        },
                    );
                    self.dirty_list_ids.insert(req_id);
                    return body;
                }
                other => return other.clone(),
            }
        }

        // Offload large (>64KB) response parsing off the GPUI main thread to eliminate frame drops
        if !rec.response_body_binary
            && let Some(raw) = rec.response_body.as_deref()
            && raw.len() > ASYNC_PARSE_THRESHOLD_BYTES
        {
            let rec_for_bg = rec.clone();
            let expanded_paths = self
                .expanded_json_paths
                .get(&req_id)
                .cloned()
                .unwrap_or_default();
            self.resp_cache.insert(
                req_id,
                CachedResponseEntry {
                    record: rec.clone(),
                    body: CachedResponseBody::Parsing,
                },
            );
            let task = cx.background_executor().spawn(async move {
                let raw = rec_for_bg.response_body.as_deref().unwrap_or("");
                let body = if let Some(json_val) = parse_response_json(raw) {
                    let parsed = Arc::new(json_val);
                    let (rows, truncated) =
                        flatten_json_tree(&parsed, &expanded_paths, MAX_JSON_TREE_ROWS);
                    let widest_idx = find_widest_json_row(&rows);
                    CachedResponseBody::Json {
                        parsed,
                        expand_gen,
                        rows: Arc::new(rows),
                        truncated,
                        widest_idx,
                    }
                } else {
                    let (lines, truncated, widest_idx) = split_plain_display_lines(
                        raw,
                        MAX_PLAIN_DISPLAY_LINES,
                        PLAIN_LINE_WRAP_CHARS,
                    );
                    CachedResponseBody::Plain {
                        lines: Arc::new(lines),
                        truncated,
                        widest_idx,
                    }
                };
                (rec_for_bg, body)
            });
            cx.spawn(async move |this, cx| {
                let (rec_done, body) = task.await;
                let _ = this.update(cx, |this, cx| {
                    let current_still_matches = this
                        .resp_cache
                        .get(&req_id)
                        .is_some_and(|e| Arc::ptr_eq(&e.record, &rec_done));
                    if current_still_matches {
                        this.resp_cache.insert(
                            req_id,
                            CachedResponseEntry {
                                record: rec_done,
                                body,
                            },
                        );
                        this.dirty_list_ids.insert(req_id);
                        cx.notify();
                    }
                });
            })
            .detach();
            return CachedResponseBody::Parsing;
        }

        let body = if rec.response_body_binary {
            CachedResponseBody::Empty
        } else if let Some(raw) = rec.response_body.as_deref() {
            if let Some(json_val) = parse_response_json(raw) {
                let parsed = Arc::new(json_val);
                let empty_set = HashSet::new();
                let expanded_set = self.expanded_json_paths.get(&req_id).unwrap_or(&empty_set);
                let (rows, truncated) =
                    flatten_json_tree(&parsed, expanded_set, MAX_JSON_TREE_ROWS);
                let widest_idx = find_widest_json_row(&rows);
                CachedResponseBody::Json {
                    parsed,
                    expand_gen,
                    rows: Arc::new(rows),
                    truncated,
                    widest_idx,
                }
            } else {
                let (lines, truncated, widest_idx) =
                    split_plain_display_lines(raw, MAX_PLAIN_DISPLAY_LINES, PLAIN_LINE_WRAP_CHARS);
                CachedResponseBody::Plain {
                    lines: Arc::new(lines),
                    truncated,
                    widest_idx,
                }
            }
        } else {
            CachedResponseBody::Empty
        };

        self.resp_cache.insert(
            req_id,
            CachedResponseEntry {
                record: rec.clone(),
                body: body.clone(),
            },
        );
        self.dirty_list_ids.insert(req_id);
        body
    }
}

/// Resolves the records to display and how many newer live records are buffered in the background.
/// While pinned, keeps the frozen snapshot order untouched (zero list shift) while refreshing any
/// in-flight record whose response completed after pinning.
fn resolve_source_records(
    live: &[Arc<NetworkRecord>],
    frozen: Option<&[Arc<NetworkRecord>]>,
) -> (Vec<Arc<NetworkRecord>>, usize) {
    let Some(frozen_slice) = frozen else {
        return (live.to_vec(), 0);
    };
    let live_by_id: HashMap<u64, &Arc<NetworkRecord>> =
        live.iter().map(|r| (r.request_id, r)).collect();
    let mut frozen_ids = HashSet::with_capacity(frozen_slice.len());
    let resolved: Vec<Arc<NetworkRecord>> = frozen_slice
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

fn compute_list_sync_action(prev_ids: &[u64], new_ids: &[u64]) -> ListSyncAction {
    if prev_ids == new_ids {
        return ListSyncAction::NoChange;
    }
    if prev_ids.is_empty() || new_ids.is_empty() {
        return ListSyncAction::Reset;
    }
    if let Some(prepend_count) = new_ids.iter().position(|&id| id == prev_ids[0]) {
        let remaining_new = new_ids.len() - prepend_count;
        let common = prev_ids.len().min(remaining_new);
        if common > 0 && prev_ids[..common] == new_ids[prepend_count..prepend_count + common] {
            return ListSyncAction::Patch {
                drop_tail_from: (common < prev_ids.len()).then_some(common),
                prepend_count,
                append_count: remaining_new - common,
            };
        }
    }
    ListSyncAction::Reset
}

fn compute_nested_scroll_decision(
    cur: Point<Pixels>,
    max: Point<Pixels>,
    delta: Point<Pixels>,
) -> NestedScrollDecision {
    let is_horizontal = delta.x.abs() > delta.y.abs();
    if is_horizontal {
        let clamped_x = cur.x.clamp(-max.x, px(0.0));
        let clamped_offset = (clamped_x != cur.x).then_some(point(clamped_x, cur.y));
        return NestedScrollDecision {
            consume: max.x > px(0.5),
            clamped_offset,
        };
    }

    if max.y <= px(0.5) {
        let clamped_offset = (cur.y != px(0.0)).then_some(point(cur.x, px(0.0)));
        return NestedScrollDecision {
            consume: false,
            clamped_offset,
        };
    }

    let old_y = cur.y - delta.y;
    let clamped_y = cur.y.clamp(-max.y, px(0.0));
    let clamped_offset = (clamped_y != cur.y).then_some(point(cur.x, clamped_y));

    let consume = if delta.y < px(0.0) {
        old_y > -max.y + px(0.5)
    } else if delta.y > px(0.0) {
        old_y < px(-0.5)
    } else {
        true
    };

    NestedScrollDecision {
        consume,
        clamped_offset,
    }
}

fn handle_nested_scroll_event(
    handle: &UniformListScrollHandle,
    event: &ScrollEvent,
    window: &Window,
) -> bool {
    let base = handle.0.borrow().base_handle.clone();
    let max = base.max_offset();
    let cur = base.offset();
    let delta = event.delta.pixel_delta(window.line_height());
    let decision = compute_nested_scroll_decision(cur, max, delta);
    if let Some(clamped) = decision.clamped_offset {
        base.set_offset(clamped);
    }
    decision.consume
}

fn compute_response_viewport_height(total_rows: usize) -> f32 {
    ((total_rows as f32) * JSON_ROW_HEIGHT + RESP_BOX_VPAD)
        .clamp(JSON_ROW_HEIGHT + RESP_BOX_VPAD, RESP_SCROLL_MAX_H)
}

fn find_widest_json_row(rows: &[JsonTreeRow]) -> usize {
    let mut best_idx = 0usize;
    let mut best_score = 0usize;
    for (idx, row) in rows.iter().enumerate() {
        let key_len = row.key.as_ref().map_or(0, |k| k.len() + 4);
        let val_len = match &row.kind {
            JsonRowKind::CollapsedContainer { summary, .. } => summary.len() + 6,
            JsonRowKind::OpenContainer { .. }
            | JsonRowKind::CloseContainer { .. }
            | JsonRowKind::EmptyContainer { .. } => 3,
            JsonRowKind::Primitive(JsonPrimitive::Null) => 4,
            JsonRowKind::Primitive(JsonPrimitive::Bool(_)) => 5,
            JsonRowKind::Primitive(JsonPrimitive::Number(n)) => n.len(),
            JsonRowKind::Primitive(JsonPrimitive::StringLiteral(s)) => {
                s.len().min(MAX_JSON_STRING_DISPLAY_CHARS)
            }
        };
        let score = row.depth * 2 + key_len + val_len + 4;
        if score > best_score {
            best_score = score;
            best_idx = idx;
        }
    }
    best_idx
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

/// Splits non-JSON or truncated plain-text responses into fixed-height single lines for `uniform_list`,
/// soft-wrapping ultra-long single lines (e.g. minified 2MB payloads) so text shaping stays instant.
fn split_plain_display_lines(
    text: &str,
    max_lines: usize,
    wrap_chars: usize,
) -> (Vec<String>, bool, usize) {
    let wrap_limit = wrap_chars.max(32);
    let mut out = Vec::new();
    let mut truncated = false;
    let mut widest_idx = 0usize;
    let mut widest_len = 0usize;

    'outer: for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            if out.len() >= max_lines {
                truncated = true;
                break;
            }
            out.push(String::new());
            continue;
        }
        let mut start = 0usize;
        let mut char_count = 0usize;
        for (byte_idx, ch) in line.char_indices() {
            if char_count == wrap_limit {
                if out.len() >= max_lines {
                    truncated = true;
                    break 'outer;
                }
                let slice = &line[start..byte_idx];
                if slice.len() > widest_len {
                    widest_len = slice.len();
                    widest_idx = out.len();
                }
                out.push(slice.to_string());
                start = byte_idx;
                char_count = 0;
            }
            let _ = ch;
            char_count += 1;
        }
        if start < line.len() {
            if out.len() >= max_lines {
                truncated = true;
                break;
            }
            let slice = &line[start..];
            if slice.len() > widest_len {
                widest_len = slice.len();
                widest_idx = out.len();
            }
            out.push(slice.to_string());
        }
    }

    if out.is_empty() {
        out.push(String::new());
    }
    (out, truncated, widest_idx)
}

fn format_json_string_display(literal: &str) -> String {
    let mut iter = literal.char_indices();
    if let Some((cut_byte, _)) = iter.nth(MAX_JSON_STRING_DISPLAY_CHARS) {
        let total_chars = MAX_JSON_STRING_DISPLAY_CHARS + 1 + iter.count();
        format!(
            "{}… (共 {total_chars} 字符，点击「复制结果」获取完整内容)",
            &literal[..cut_byte]
        )
    } else {
        literal.to_string()
    }
}

/// Case-insensitive fuzzy search strictly against the request URL (supports space-separated tokens).
#[cfg(test)]
fn matches_network_url(rec: &NetworkRecord, query: &str) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    matches_network_url_tokens(rec, &tokens)
}

fn matches_network_url_tokens(rec: &NetworkRecord, tokens_lower: &[String]) -> bool {
    if tokens_lower.is_empty() {
        return true;
    }
    tokens_lower
        .iter()
        .all(|tok| inspector_protocol::contains_ignore_ascii_case(&rec.url, tok))
}

fn render_curl_syntax_block(
    p: GlassPalette,
    lines: &[CurlDisplayLine],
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
        .children(lines.iter().enumerate().map(|(line_idx, line)| {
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
                                    .child(line.keyword.clone()),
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
                            .child(line.keyword.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(p.green_text)
                            .child(line.value.clone()),
                    )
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
    row: &JsonTreeRow,
    view: Entity<NetworkWindowView>,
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

    match &row.kind {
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
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px)
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let path = toggle_path.clone();
                    view.update(cx, |this, cx| {
                        this.toggle_json_node(req_id, path, cx);
                    });
                })
                .flex()
                .items_center()
                .gap_1()
                .whitespace_nowrap()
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
                        .child(*open_delim),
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
                        .child(summary.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(*close_delim),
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
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px)
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let path = toggle_path.clone();
                    view.update(cx, |this, cx| {
                        this.toggle_json_node(req_id, path, cx);
                    });
                })
                .flex()
                .items_center()
                .gap_1()
                .whitespace_nowrap()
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
                        .child(*open_delim),
                )
                .into_any_element()
        }
        JsonRowKind::CloseContainer { close_delim } => div()
            .h(px(JSON_ROW_HEIGHT))
            .min_w_full()
            .pl(indent_px + px(16.0))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(*close_delim),
            )
            .children(comma_el)
            .into_any_element(),
        JsonRowKind::EmptyContainer { delims } => div()
            .h(px(JSON_ROW_HEIGHT))
            .min_w_full()
            .pl(indent_px + px(16.0))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .when_some(key_pair, |d, (k_el, colon_el)| {
                d.child(k_el).child(colon_el)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(*delims),
            )
            .children(comma_el)
            .into_any_element(),
        JsonRowKind::Primitive(prim) => {
            let val_el = match prim {
                JsonPrimitive::Null => div()
                    .flex_shrink_0()
                    .text_color(p.text_tertiary)
                    .child("null")
                    .into_any_element(),
                JsonPrimitive::Bool(b) => div()
                    .flex_shrink_0()
                    .text_color(p.amber_text)
                    .child(if *b { "true" } else { "false" })
                    .into_any_element(),
                JsonPrimitive::Number(n) => div()
                    .flex_shrink_0()
                    .text_color(p.accent_text)
                    .child(n.clone())
                    .into_any_element(),
                JsonPrimitive::StringLiteral(s) => div()
                    .flex_shrink_0()
                    .text_color(p.green_text)
                    .child(format_json_string_display(s))
                    .into_any_element(),
            };
            div()
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px + px(16.0))
                .flex()
                .items_center()
                .whitespace_nowrap()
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
        let (
            p,
            is_read_only,
            is_connected,
            capturing,
            total_records,
            total_body_bytes,
            target_label,
            live_records,
        ) = {
            let app_ref = self.app.read(cx);
            let p = app_ref.palette();
            let mode = app_ref.connection_mode().cloned();
            let is_read_only = matches!(mode, Some(ConnectionMode::ReadOnlyFallback { .. }));
            let is_connected = app_ref.session.is_some();
            let capturing = app_ref.network_capturing;
            let total_records = app_ref.network_record_count();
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
            let live_records: Vec<Arc<NetworkRecord>> = app_ref.network_records_snapshot();
            (
                p,
                is_read_only,
                is_connected,
                capturing,
                total_records,
                total_body_bytes,
                target_label,
                live_records,
            )
        };

        // If records were cleared externally (e.g. process disconnected), drop stale freeze snapshot.
        let frozen_slice = if self.pinned_request_id.is_some() && !self.frozen_records.is_empty() {
            Some(self.frozen_records.as_slice())
        } else {
            None
        };
        let (source_records, hidden_new_count) =
            resolve_source_records(&live_records, frozen_slice);
        let pinned_request_id = self.pinned_request_id;

        let query = self.search_text.trim().to_string();
        let search_active = !query.is_empty();
        let method_filter = self.method_filter;
        let only_matches = self.only_matches;

        // Keep chronological order so surrounding context stays visible by default,
        // highlighting every URL-matched card and allowing instant jump via ListState.
        let query_tokens: Vec<String> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|t| !t.is_empty())
            .collect();
        let mut display_rows: Vec<DisplayRow> = Vec::with_capacity(source_records.len());
        let mut match_row_indices: Vec<usize> = Vec::new();
        for rec in source_records {
            if !method_filter.matches(&rec.method) {
                continue;
            }
            let matched = search_active && matches_network_url_tokens(&rec, &query_tokens);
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
            display_rows.push(DisplayRow {
                rec,
                is_match: matched,
                match_ordinal,
            });
        }

        // Lazily populate caches ONLY for currently expanded cards (typically 0-2 cards).
        let mut open_curl_map: HashMap<u64, Arc<Vec<CurlDisplayLine>>> = HashMap::new();
        let mut open_resp_map: HashMap<u64, CachedResponseBody> = HashMap::new();
        let mut open_resp_handles: HashMap<u64, UniformListScrollHandle> = HashMap::new();
        for row in &display_rows {
            let req_id = row.rec.request_id;
            if self.expanded_curl_ids.contains(&req_id) {
                let lines = self.ensure_cached_curl(&row.rec);
                open_curl_map.insert(req_id, lines);
            }
            if self.expanded_resp_ids.contains(&req_id) {
                let body = self.ensure_cached_response(&row.rec, cx);
                open_resp_map.insert(req_id, body);
                let handle = self.resp_scroll_handles.entry(req_id).or_default().clone();
                open_resp_handles.insert(req_id, handle);
            }
        }

        // Sync virtualized ListState incrementally so scroll position & measured heights survive.
        let new_row_ids: Vec<u64> = display_rows.iter().map(|r| r.rec.request_id).collect();
        let sync_action = compute_list_sync_action(&self.rendered_row_ids, &new_row_ids);
        let dirty_ids = std::mem::take(&mut self.dirty_list_ids);
        match sync_action {
            ListSyncAction::NoChange => {
                if !dirty_ids.is_empty() {
                    for (ix, &id) in new_row_ids.iter().enumerate() {
                        if dirty_ids.contains(&id) {
                            self.list_state.remeasure_items(ix..ix + 1);
                        }
                    }
                }
            }
            ListSyncAction::Patch {
                drop_tail_from,
                prepend_count,
                append_count,
            } => {
                let prev_len = self.rendered_row_ids.len();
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
                if !dirty_ids.is_empty() {
                    for (ix, &id) in new_row_ids.iter().enumerate() {
                        if dirty_ids.contains(&id) {
                            self.list_state.remeasure_items(ix..ix + 1);
                        }
                    }
                }
            }
            ListSyncAction::Reset => {
                self.list_state
                    .reset_with_uniform_height(new_row_ids.len(), px(COLLAPSED_CARD_ESTIMATE_H));
            }
        }
        self.rendered_row_ids = new_row_ids;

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
                self.list_state.scroll_to(ListOffset {
                    item_ix: target_idx,
                    offset_in_item: px(0.0),
                });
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
            let rows_rc = Rc::new(display_rows);
            let open_curl_rc = Rc::new(open_curl_map);
            let open_resp_rc = Rc::new(open_resp_map);
            let open_handles_rc = Rc::new(open_resp_handles);
            let expanded_header_ids = self.expanded_header_ids.clone();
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
                        let rec = &row.rec;
                        let is_match = row.is_match;
                        let match_ordinal = row.match_ordinal;
                        let req_id = rec.request_id;
                        let curl_lines = open_curl_rc.get(&req_id);
                        let is_curl_open = curl_lines.is_some();
                        let cached_resp = open_resp_rc.get(&req_id);
                        let is_resp_open = cached_resp.is_some();
                        let headers_open = expanded_header_ids.contains(&req_id);
                        let is_pinned = pinned_request_id == Some(req_id);
                        let is_active_match = active_row_idx == Some(row_idx);
                        let (m_bg, m_border, m_fg) = method_badge_style(p, &rec.method);
                        let (st_text, st_bg, st_border, st_fg) = status_badge(p, rec);
                        let dur_text = rec
                            .duration_ms
                            .map(|ms| format!("{ms}ms"))
                            .unwrap_or_else(|| "请求中...".into());
                        let time_text = format_timestamp_hms(rec.started_at_ms, rec.tz_offset_ms);
                        let has_resp = rec.has_response();
                        let req_header_count = rec.request_headers.len();
                        let resp_header_count = rec.response_headers.len();
                        let has_copyable_resp =
                            !rec.response_body_binary && rec.response_body.is_some();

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

                        let view_pin = view_entity.clone();
                        let view_resp = view_entity.clone();
                        let view_copy_curl = view_entity.clone();
                        let view_curl_toggle = view_entity.clone();
                        let rec_for_copy_curl = rec.clone();

                        div()
                            .w_full()
                            .px_3()
                            .when(row_idx == 0, |d| d.pt_3())
                            .pb_2p5()
                            .child(
                                div()
                                    .id(SharedString::from(format!("net-card-{req_id}")))
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .rounded(px(12.0))
                                    .bg(card_bg)
                                    .border_2()
                                    .border_color(card_border)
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
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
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
                                                            .children((!rec.stack.is_empty()).then(
                                                                || {
                                                                    div()
                                                                        .px_1p5()
                                                                        .py_0p5()
                                                                        .rounded(px(6.0))
                                                                        .bg(p.subcard_bg)
                                                                        .border_1()
                                                                        .border_color(
                                                                            p.border_hairline,
                                                                        )
                                                                        .text_color(p.text_tertiary)
                                                                        .child(rec.stack.clone())
                                                                },
                                                            ))
                                                            .children(is_match.then(|| {
                                                                let badge_text = if is_active_match {
                                                                    format!(
                                                                        "🔍 匹配 {}/{}",
                                                                        match_ordinal.unwrap_or(0)
                                                                            + 1,
                                                                        match_count
                                                                    )
                                                                } else {
                                                                    format!(
                                                                        "🔍 匹配 #{}",
                                                                        match_ordinal.unwrap_or(0)
                                                                            + 1
                                                                    )
                                                                };
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "net-match-badge-{req_id}"
                                                                    )))
                                                                    .role(Role::Status)
                                                                    .accessibility_id(
                                                                        SharedString::from(format!(
                                                                            "net-match-badge-{req_id}"
                                                                        )),
                                                                    )
                                                                    .aria_label(badge_text.clone())
                                                                    .px_1p5()
                                                                    .py_0p5()
                                                                    .rounded(px(6.0))
                                                                    .bg(p.amber_soft_bg)
                                                                    .border_1()
                                                                    .border_color(
                                                                        if is_active_match {
                                                                            p.amber_text
                                                                        } else {
                                                                            p.amber_soft_border
                                                                        },
                                                                    )
                                                                    .text_color(p.amber_text)
                                                                    .font_weight(
                                                                        if is_active_match {
                                                                            FontWeight::SEMIBOLD
                                                                        } else {
                                                                            FontWeight::MEDIUM
                                                                        },
                                                                    )
                                                                    .child(badge_text)
                                                            }))
                                                            .children(
                                                                rec.response_body_truncated.then(
                                                                    || {
                                                                        div()
                                                                            .px_1p5()
                                                                            .py_0p5()
                                                                            .rounded(px(6.0))
                                                                            .bg(p.amber_soft_bg)
                                                                            .border_1()
                                                                            .border_color(
                                                                                p.amber_soft_border,
                                                                            )
                                                                            .text_color(
                                                                                p.amber_text,
                                                                            )
                                                                            .child(format!(
                                                                                "已截断 2MB (原始 {})",
                                                                                format_byte_size(
                                                                                    rec.response_body_bytes
                                                                                )
                                                                            ))
                                                                    },
                                                                ),
                                                            ),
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
                                                                    .accessibility_id(
                                                                        SharedString::from(format!(
                                                                            "btn-net-pin-{req_id}"
                                                                        )),
                                                                    )
                                                                    .aria_label(if is_pinned {
                                                                        "已固定"
                                                                    } else {
                                                                        "固定"
                                                                    })
                                                                    .px_2p5()
                                                                    .py_0p5()
                                                                    .rounded_full()
                                                                    .bg(if is_pinned {
                                                                        gpui::Background::from(
                                                                            p.accent_soft_bg,
                                                                        )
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
                                                                        s.border_color(
                                                                            p.border_accent,
                                                                        )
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
                                                                    .on_click(move |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                        view_pin.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.toggle_pin(
                                                                                    req_id, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    })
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
                                                                    .accessibility_id(
                                                                        SharedString::from(format!(
                                                                            "btn-net-resp-{req_id}"
                                                                        )),
                                                                    )
                                                                    .aria_label(resp_btn_aria)
                                                                    .aria_expanded(is_resp_open)
                                                                    .px_2p5()
                                                                    .py_0p5()
                                                                    .rounded_full()
                                                                    .bg(if is_resp_open {
                                                                        gpui::Background::from(
                                                                            p.accent_soft_bg,
                                                                        )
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
                                                                        s.border_color(
                                                                            p.border_accent,
                                                                        )
                                                                    })
                                                                    .on_click(move |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                        view_resp.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.toggle_response(
                                                                                    req_id, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    })
                                                                    .child(resp_btn_label),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "btn-copy-curl-{req_id}"
                                                                    )))
                                                                    .role(Role::Button)
                                                                    .accessibility_id(
                                                                        SharedString::from(format!(
                                                                            "btn-copy-curl-{req_id}"
                                                                        )),
                                                                    )
                                                                    .aria_label("复制 cURL")
                                                                    .px_2p5()
                                                                    .py_0p5()
                                                                    .rounded_full()
                                                                    .bg(p.pill_bg())
                                                                    .border_1()
                                                                    .border_color(p.border_hairline)
                                                                    .hover(move |s| {
                                                                        s.bg(p.pill_hover_bg())
                                                                            .border_color(
                                                                                p.border_accent,
                                                                            )
                                                                    })
                                                                    .text_color(p.text_primary)
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .cursor_pointer()
                                                                    .on_click(move |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                        let curl_text =
                                                                            rec_for_copy_curl
                                                                                .format_curl();
                                                                        view_copy_curl.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                this.copy_text(
                                                                                    curl_text,
                                                                                    " cURL ",
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        );
                                                                    })
                                                                    .child("复制 cURL"),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                // URL-only card by default; click to expand/collapse full cURL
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
                                                    .on_click(move |_, _, cx| {
                                                        view_curl_toggle.update(cx, |this, cx| {
                                                            this.toggle_curl(req_id, cx);
                                                        });
                                                    })
                                                    .child(if let Some(lines) = curl_lines {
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
                                                                lines,
                                                                req_id,
                                                                is_match,
                                                            ))
                                                            .into_any_element()
                                                    } else {
                                                        let hint = if req_header_count > 0 {
                                                            format!(
                                                                "展开 cURL ({req_header_count} Headers)"
                                                            )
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
                                                                            .text_color(
                                                                                p.text_tertiary,
                                                                            )
                                                                            .child("▸"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .font_family(MONO_FONT)
                                                                            .text_xs()
                                                                            .text_color(
                                                                                p.green_text,
                                                                            )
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
                                                    }),
                                            ),
                                    )
                                    .children(cached_resp.map(|resp_body| {
                                        let headers_text: String = if headers_open {
                                            rec.response_headers
                                                .iter()
                                                .map(|h| format!("{}: {}", h.name, h.value))
                                                .collect::<Vec<_>>()
                                                .join("\n")
                                        } else {
                                            String::new()
                                        };
                                        let has_json_tree =
                                            matches!(resp_body, CachedResponseBody::Json { .. });
                                        let binary_summary = rec.binary_response_summary();
                                        let view_headers = view_entity.clone();
                                        let view_expand_all = view_entity.clone();
                                        let view_collapse_all = view_entity.clone();
                                        let view_copy_resp = view_entity.clone();
                                        let rec_for_expand_all = rec.clone();
                                        let rec_for_copy_resp = rec.clone();

                                        div()
                                            .id(SharedString::from(format!(
                                                "net-resp-panel-{req_id}"
                                            )))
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
                                                                    .accessibility_id(
                                                                        SharedString::from(format!(
                                                                            "net-resp-heading-{req_id}"
                                                                        )),
                                                                    )
                                                                    .aria_label("响应结果")
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(p.text_primary)
                                                                    .child("响应结果"),
                                                            )
                                                            .children((resp_header_count > 0).then(
                                                                || {
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "btn-net-headers-{req_id}"
                                                                            ),
                                                                        ))
                                                                        .cursor_pointer()
                                                                        .text_color(p.accent_text)
                                                                        .hover(move |s| {
                                                                            s.text_color(
                                                                                p.text_primary,
                                                                            )
                                                                        })
                                                                        .on_click(move |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                            view_headers.update(
                                                                                cx,
                                                                                |this, cx| {
                                                                                    this.toggle_headers(
                                                                                        req_id, cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        })
                                                                        .child(if headers_open {
                                                                            "隐藏响应 Headers"
                                                                                .to_string()
                                                                        } else {
                                                                            format!(
                                                                                "查看响应 Headers ({resp_header_count})"
                                                                            )
                                                                        })
                                                                },
                                                            ))
                                                            .children(has_json_tree.then(|| {
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(
                                                                                format!(
                                                                                    "btn-net-json-expand-all-{req_id}"
                                                                                ),
                                                                            ))
                                                                            .role(Role::Button)
                                                                            .accessibility_id(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "btn-net-json-expand-all-{req_id}"
                                                                                    ),
                                                                                ),
                                                                            )
                                                                            .aria_label("全部展开")
                                                                            .cursor_pointer()
                                                                            .text_color(
                                                                                p.text_secondary,
                                                                            )
                                                                            .hover(move |s| {
                                                                                s.text_color(
                                                                                    p.text_primary,
                                                                                )
                                                                            })
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                    let rec_ref =
                                                                                        rec_for_expand_all
                                                                                            .clone();
                                                                                    view_expand_all.update(
                                                                                        cx,
                                                                                        |this, cx| {
                                                                                            this.expand_all_json(
                                                                                                req_id,
                                                                                                &rec_ref,
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            )
                                                                            .child("全部展开"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(
                                                                                format!(
                                                                                    "btn-net-json-collapse-all-{req_id}"
                                                                                ),
                                                                            ))
                                                                            .role(Role::Button)
                                                                            .accessibility_id(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "btn-net-json-collapse-all-{req_id}"
                                                                                    ),
                                                                                ),
                                                                            )
                                                                            .aria_label("全部收起")
                                                                            .cursor_pointer()
                                                                            .text_color(
                                                                                p.text_secondary,
                                                                            )
                                                                            .hover(move |s| {
                                                                                s.text_color(
                                                                                    p.text_primary,
                                                                                )
                                                                            })
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                    view_collapse_all.update(
                                                                                        cx,
                                                                                        |this, cx| {
                                                                                            this.collapse_all_json(
                                                                                                req_id,
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            )
                                                                            .child("全部收起"),
                                                                    )
                                                            })),
                                                    )
                                                    .children(has_copyable_resp.then(|| {
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "btn-copy-resp-{req_id}"
                                                            )))
                                                            .role(Role::Button)
                                                            .accessibility_id(SharedString::from(
                                                                format!("btn-copy-resp-{req_id}"),
                                                            ))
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
                                                            .on_click(move |_, _, cx| {
                                                                cx.stop_propagation();
                                                                if let Some(pretty) =
                                                                    rec_for_copy_resp
                                                                        .pretty_response_body()
                                                                {
                                                                    view_copy_resp.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.copy_text(
                                                                                pretty,
                                                                                "响应结果",
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                            })
                                                            .child("复制结果")
                                                    })),
                                            )
                                            .children((headers_open && !headers_text.is_empty()).then(
                                                || {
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
                                                },
                                            ))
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
                                            } else {
                                                let resp_handle = open_handles_rc
                                                    .get(&req_id)
                                                    .cloned()
                                                    .unwrap_or_default();
                                                match resp_body {
                                                    CachedResponseBody::Json {
                                                        rows,
                                                        truncated,
                                                        widest_idx,
                                                        ..
                                                    } => {
                                                        let row_len = rows.len();
                                                        let total_rows =
                                                            row_len + usize::from(*truncated);
                                                        let viewport_h =
                                                            compute_response_viewport_height(
                                                                total_rows,
                                                            );
                                                        let rows_for_list = rows.clone();
                                                        let view_for_rows = view_entity.clone();
                                                        let scroll_handle_for_wheel =
                                                            resp_handle.clone();
                                                        let widest = *widest_idx;

                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "net-resp-body-wrap-{req_id}"
                                                            )))
                                                            .role(Role::Region)
                                                            .accessibility_id(SharedString::from(
                                                                format!(
                                                                    "net-resp-body-wrap-{req_id}"
                                                                ),
                                                            ))
                                                            .aria_label("响应内容滚动区")
                                                            .relative()
                                                            .flex_shrink_0()
                                                            .w_full()
                                                            .h(px(viewport_h))
                                                            .rounded(px(8.0))
                                                            .bg(p.input_bg)
                                                            .border_1()
                                                            .border_color(p.border_hairline)
                                                            .overflow_hidden()
                                                            .on_scroll(move |ev, window, cx| {
                                                                if handle_nested_scroll_event(
                                                                    &scroll_handle_for_wheel,
                                                                    ev,
                                                                    window,
                                                                ) {
                                                                    cx.stop_propagation();
                                                                }
                                                            })
                                                            .child(
                                                                uniform_list(
                                                                    SharedString::from(format!(
                                                                        "net-resp-scroll-{req_id}"
                                                                    )),
                                                                    total_rows,
                                                                    move |range, _window, _cx| {
                                                                        range
                                                                            .map(|idx| {
                                                                                if let Some(row) =
                                                                                    rows_for_list
                                                                                        .get(idx)
                                                                                {
                                                                                    render_json_tree_row(
                                                                                        p,
                                                                                        req_id,
                                                                                        idx,
                                                                                        row,
                                                                                        view_for_rows
                                                                                            .clone(),
                                                                                    )
                                                                                } else {
                                                                                    div()
                                                                                        .h(px(
                                                                                            JSON_ROW_HEIGHT,
                                                                                        ))
                                                                                        .min_w_full()
                                                                                        .px_1()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .whitespace_nowrap()
                                                                                        .text_color(
                                                                                            p.amber_text,
                                                                                        )
                                                                                        .child(format!(
                                                                                            "… 已展开前 {MAX_JSON_TREE_ROWS} 行（为保障流畅已截断，可收起部分分支或点击「复制结果」查看完整 JSON）"
                                                                                        ))
                                                                                        .into_any_element()
                                                                                }
                                                                            })
                                                                            .collect()
                                                                    },
                                                                )
                                                                .size_full()
                                                                .py_2()
                                                                .pl_2p5()
                                                                .pr_4()
                                                                .with_horizontal_sizing_behavior(
                                                                    ListHorizontalSizingBehavior::Unconstrained,
                                                                )
                                                                .with_width_from_item(Some(widest))
                                                                .track_scroll(&resp_handle)
                                                                .font_family(MONO_FONT)
                                                                .text_xs()
                                                                .text_color(p.text_primary),
                                                            )
                                                            .scrollbar(
                                                                &resp_handle,
                                                                ScrollbarAxis::Both,
                                                            )
                                                            .into_any_element()
                                                    }
                                                    CachedResponseBody::Plain {
                                                        lines,
                                                        truncated,
                                                        widest_idx,
                                                    } => {
                                                        let line_len = lines.len();
                                                        let total_rows =
                                                            line_len + usize::from(*truncated);
                                                        let viewport_h =
                                                            compute_response_viewport_height(
                                                                total_rows,
                                                            );
                                                        let lines_for_list = lines.clone();
                                                        let scroll_handle_for_wheel =
                                                            resp_handle.clone();
                                                        let widest = *widest_idx;

                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "net-resp-body-wrap-{req_id}"
                                                            )))
                                                            .role(Role::Region)
                                                            .accessibility_id(SharedString::from(
                                                                format!(
                                                                    "net-resp-body-wrap-{req_id}"
                                                                ),
                                                            ))
                                                            .aria_label("响应内容滚动区")
                                                            .relative()
                                                            .flex_shrink_0()
                                                            .w_full()
                                                            .h(px(viewport_h))
                                                            .rounded(px(8.0))
                                                            .bg(p.input_bg)
                                                            .border_1()
                                                            .border_color(p.border_hairline)
                                                            .overflow_hidden()
                                                            .on_scroll(move |ev, window, cx| {
                                                                if handle_nested_scroll_event(
                                                                    &scroll_handle_for_wheel,
                                                                    ev,
                                                                    window,
                                                                ) {
                                                                    cx.stop_propagation();
                                                                }
                                                            })
                                                            .child(
                                                                uniform_list(
                                                                    SharedString::from(format!(
                                                                        "net-resp-scroll-{req_id}"
                                                                    )),
                                                                    total_rows,
                                                                    move |range, _window, _cx| {
                                                                        range
                                                                            .map(|idx| {
                                                                                if let Some(line) =
                                                                                    lines_for_list
                                                                                        .get(idx)
                                                                                {
                                                                                    div()
                                                                                        .h(px(
                                                                                            JSON_ROW_HEIGHT,
                                                                                        ))
                                                                                        .min_w_full()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .whitespace_nowrap()
                                                                                        .child(
                                                                                            line.clone(),
                                                                                        )
                                                                                        .into_any_element()
                                                                                } else {
                                                                                    div()
                                                                                        .h(px(
                                                                                            JSON_ROW_HEIGHT,
                                                                                        ))
                                                                                        .min_w_full()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .whitespace_nowrap()
                                                                                        .text_color(
                                                                                            p.amber_text,
                                                                                        )
                                                                                        .child(format!(
                                                                                            "… 已展示前 {MAX_PLAIN_DISPLAY_LINES} 行（为保障流畅已截断，请点击「复制结果」查看完整内容）"
                                                                                        ))
                                                                                        .into_any_element()
                                                                                }
                                                                            })
                                                                            .collect()
                                                                    },
                                                                )
                                                                .size_full()
                                                                .py_2()
                                                                .pl_2p5()
                                                                .pr_4()
                                                                .with_horizontal_sizing_behavior(
                                                                    ListHorizontalSizingBehavior::Unconstrained,
                                                                )
                                                                .with_width_from_item(Some(widest))
                                                                .track_scroll(&resp_handle)
                                                                .font_family(MONO_FONT)
                                                                .text_xs()
                                                                .text_color(p.text_primary),
                                                            )
                                                            .scrollbar(
                                                                &resp_handle,
                                                                ScrollbarAxis::Both,
                                                            )
                                                            .into_any_element()
                                                    }
                                                    CachedResponseBody::Parsing => div()
                                                        .py_1()
                                                        .text_color(p.text_secondary)
                                                        .child("正在后台解析大响应体...")
                                                        .into_any_element(),
                                                    CachedResponseBody::Empty => div()
                                                        .py_1()
                                                        .text_color(p.text_tertiary)
                                                        .child("(空响应体)")
                                                        .into_any_element(),
                                                }
                                            })
                                    })),
                            )
                            .into_any_element()
                    })
                    .size_full(),
                )
                .vertical_scrollbar(&self.list_state)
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
            delta_update: false,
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
        let mut live: std::collections::VecDeque<Arc<NetworkRecord>> =
            std::collections::VecDeque::new();
        let mut r2 = sample_rec_with_id(2, "https://api.example.com/v2");
        r2.state = NetworkState::Pending;
        r2.status_code = None;
        r2.response_body = None;
        let r1 = sample_rec_with_id(1, "https://api.example.com/v1");
        live.push_front(Arc::new(r1));
        live.push_front(Arc::new(r2));

        // User pins while seeing [id=2 (pending), id=1]
        let frozen: Vec<Arc<NetworkRecord>> = live.iter().cloned().collect();

        // Two new requests arrive at the front AND id=2 finishes in place
        live.push_front(Arc::new(sample_rec_with_id(
            3,
            "https://api.example.com/v3",
        )));
        live.push_front(Arc::new(sample_rec_with_id(
            4,
            "https://api.example.com/v4",
        )));
        if let Some(rec2) = live.iter_mut().find(|r| r.request_id == 2) {
            let mut updated = (**rec2).clone();
            updated.state = NetworkState::Completed;
            updated.status_code = Some(200);
            updated.response_body = Some(r#"{"ok":true}"#.into());
            *rec2 = Arc::new(updated);
        }

        let live_slice: Vec<Arc<NetworkRecord>> = live.iter().cloned().collect();
        let (resolved, hidden_new) = resolve_source_records(&live_slice, Some(&frozen));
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

    #[test]
    fn list_sync_action_patches_prepend_and_eviction_without_full_reset() {
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[3, 2, 1]),
            ListSyncAction::NoChange
        );
        // Pure prepend of 2 new requests
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[5, 4, 3, 2, 1]),
            ListSyncAction::Patch {
                drop_tail_from: None,
                prepend_count: 2,
                append_count: 0,
            }
        );
        // Prepend 2 + evict oldest 1 at tail (ring-buffer cap)
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[5, 4, 3, 2]),
            ListSyncAction::Patch {
                drop_tail_from: Some(2),
                prepend_count: 2,
                append_count: 0,
            }
        );
        // Filter/reorder triggers clean reset
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[2]),
            ListSyncAction::Reset
        );
        assert_eq!(compute_list_sync_action(&[], &[1]), ListSyncAction::Reset);
    }

    #[test]
    fn nested_scroll_decision_consumes_inside_bounds_and_hands_off_at_edges() {
        let max = point(px(100.0), px(500.0));

        // Scrolling down in the middle: inner consumes, outer does not move
        let mid_down = compute_nested_scroll_decision(
            point(px(0.0), px(-120.0)),
            max,
            point(px(0.0), px(-20.0)),
        );
        assert!(mid_down.consume);
        assert_eq!(mid_down.clamped_offset, None);

        // Already at bottom (old_y == -500) and scrolling down further -> clamp & hand off to outer list
        let at_bottom_down = compute_nested_scroll_decision(
            point(px(0.0), px(-520.0)),
            max,
            point(px(0.0), px(-20.0)),
        );
        assert!(!at_bottom_down.consume);
        assert_eq!(
            at_bottom_down.clamped_offset,
            Some(point(px(0.0), px(-500.0)))
        );

        // Already at top (old_y == 0) and scrolling up -> clamp & hand off to outer list
        let at_top_up =
            compute_nested_scroll_decision(point(px(0.0), px(20.0)), max, point(px(0.0), px(20.0)));
        assert!(!at_top_up.consume);
        assert_eq!(at_top_up.clamped_offset, Some(point(px(0.0), px(0.0))));

        // Non-overflowing box (max.y == 0) -> always hand off vertical scroll to outer list
        let no_overflow = compute_nested_scroll_decision(
            point(px(0.0), px(-10.0)),
            point(px(0.0), px(0.0)),
            point(px(0.0), px(-10.0)),
        );
        assert!(!no_overflow.consume);
        assert_eq!(no_overflow.clamped_offset, Some(point(px(0.0), px(0.0))));

        // Horizontal scroll when content overflows horizontally -> consumed by inner box
        let horiz = compute_nested_scroll_decision(
            point(px(-30.0), px(0.0)),
            max,
            point(px(-30.0), px(-2.0)),
        );
        assert!(horiz.consume);
    }

    #[test]
    fn plain_display_lines_soft_wrap_long_single_lines_and_respect_cap() {
        let long_line = "a".repeat(100);
        let (lines, truncated, widest) = split_plain_display_lines(&long_line, 10, 40);
        assert!(!truncated);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].len(), 40);
        assert_eq!(lines[1].len(), 40);
        assert_eq!(lines[2].len(), 20);
        assert_eq!(widest, 0);

        let (capped, was_truncated, _) = split_plain_display_lines("1\n2\n3\n4\n5", 3, 80);
        assert!(was_truncated);
        assert_eq!(capped, vec!["1", "2", "3"]);
    }

    #[test]
    fn response_viewport_height_clamps_between_single_row_and_max_height() {
        assert_eq!(
            compute_response_viewport_height(1),
            JSON_ROW_HEIGHT + RESP_BOX_VPAD
        );
        assert_eq!(compute_response_viewport_height(500), RESP_SCROLL_MAX_H);
    }
}
