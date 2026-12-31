use super::json_tape::{JsonTape, VisibleTapeRow, split_plain_line_ranges};
use super::json_tree::{
    ListSyncAction, MAX_EXPAND_ALL_PATHS, MAX_JSON_TREE_ROWS, MAX_PLAIN_DISPLAY_LINES,
    MethodFilter, PLAIN_LINE_WRAP_CHARS, compute_list_sync_action, matches_network_url_tokens,
};
use crate::state::network_export::{NetworkExportFormat, RecordOutcome, classify_outcome};
use crate::views::glass_chrome::{ToastState, ToastTone};
use inspector_protocol::{CurlDisplayLine, NetworkRecord};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Threshold above which JSON parsing / plain-line wrapping is offloaded off the GPUI main thread.
pub(super) const ASYNC_PARSE_THRESHOLD_BYTES: usize = 64 * 1024;
/// Threshold above which expanded cURL previews switch to bounded virtualized rendering.
pub(super) const LARGE_CURL_BODY_THRESHOLD_BYTES: usize = 16 * 1024;
/// Maximum formatted body lines materialized in a cURL preview before showing a truncation notice.
pub(super) const MAX_CURL_PREVIEW_BODY_LINES: usize = 2_000;
/// Maximum formatted body bytes scanned/materialized in a cURL preview (`< 1 ms` budget on 2MB POST).
pub(super) const MAX_CURL_PREVIEW_BODY_BYTES: usize = 64 * 1024;
/// Line count above which even smaller multi-line cURLs use fixed-viewport virtualization.
pub(super) const CURL_VIRTUAL_LINE_THRESHOLD: usize = 24;
/// Soft-wrap width for single ultra-long lines in virtualized cURL previews.
pub(super) const CURL_LINE_WRAP_CHARS: usize = 240;
/// Threshold above which "Copy cURL" runs on the background executor before writing the clipboard.
pub(super) const ASYNC_CURL_COPY_THRESHOLD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CurlPreviewRow {
    pub(super) indent: bool,
    pub(super) keyword: Option<String>,
    pub(super) value: String,
    pub(super) trailing_slash: bool,
    pub(super) is_first_line: bool,
}

#[derive(Clone)]
pub(super) enum CachedCurlPreview {
    Compact(Arc<Vec<CurlDisplayLine>>),
    Virtualized {
        rows: Arc<Vec<CurlPreviewRow>>,
        truncated: bool,
        body_bytes: usize,
        widest_idx: usize,
    },
}

#[derive(Clone)]
pub(super) struct CachedCurlEntry {
    pub(super) record: Arc<NetworkRecord>,
    pub(super) preview: CachedCurlPreview,
}

pub(super) fn should_copy_curl_async(rec: &NetworkRecord) -> bool {
    rec.request_body
        .as_deref()
        .is_some_and(|b| b.len() > ASYNC_CURL_COPY_THRESHOLD_BYTES)
}

struct CurlPreviewBuilder {
    rows: Vec<CurlPreviewRow>,
    max_rows: usize,
    widest_idx: usize,
    widest_len: usize,
}

impl CurlPreviewBuilder {
    fn new(cap_hint: usize, max_rows: usize) -> Self {
        Self {
            rows: Vec::with_capacity(cap_hint.min(256)),
            max_rows,
            widest_idx: 0,
            widest_len: 0,
        }
    }

    fn push_row(&mut self, row: CurlPreviewRow) {
        let score = row.keyword.as_deref().map_or(0, str::len) + row.value.len() + 2;
        if score > self.widest_len {
            self.widest_len = score;
            self.widest_idx = self.rows.len();
        }
        self.rows.push(row);
    }

    fn push_display_line(&mut self, line: &CurlDisplayLine, is_first_line: bool) -> bool {
        let mut keyword = Some(line.keyword.clone());
        let mut first_row_flag = is_first_line;
        let mut truncated = false;
        let mut emitted_any = false;

        for raw_line in line.value.split('\n') {
            let seg_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if seg_line.is_empty() {
                if self.rows.len() >= self.max_rows {
                    truncated = true;
                    break;
                }
                self.push_row(CurlPreviewRow {
                    indent: line.indent,
                    keyword: keyword.take(),
                    value: String::new(),
                    trailing_slash: false,
                    is_first_line: first_row_flag,
                });
                first_row_flag = false;
                emitted_any = true;
                continue;
            }
            let mut start = 0usize;
            let mut chars = 0usize;
            for (byte_idx, _) in seg_line.char_indices() {
                if chars == CURL_LINE_WRAP_CHARS {
                    if self.rows.len() >= self.max_rows {
                        truncated = true;
                        break;
                    }
                    self.push_row(CurlPreviewRow {
                        indent: line.indent,
                        keyword: keyword.take(),
                        value: seg_line[start..byte_idx].to_string(),
                        trailing_slash: false,
                        is_first_line: first_row_flag,
                    });
                    first_row_flag = false;
                    emitted_any = true;
                    start = byte_idx;
                    chars = 0;
                }
                chars += 1;
            }
            if truncated {
                break;
            }
            if start < seg_line.len() {
                if self.rows.len() >= self.max_rows {
                    truncated = true;
                    break;
                }
                self.push_row(CurlPreviewRow {
                    indent: line.indent,
                    keyword: keyword.take(),
                    value: seg_line[start..].to_string(),
                    trailing_slash: false,
                    is_first_line: first_row_flag,
                });
                first_row_flag = false;
                emitted_any = true;
            }
        }

        if !emitted_any && self.rows.len() < self.max_rows {
            self.push_row(CurlPreviewRow {
                indent: line.indent,
                keyword: keyword.take(),
                value: String::new(),
                trailing_slash: line.trailing_slash,
                is_first_line: first_row_flag,
            });
        } else if line.trailing_slash
            && !truncated
            && let Some(last) = self.rows.last_mut()
        {
            last.trailing_slash = true;
        }
        truncated
    }
}

fn flatten_curl_preview_rows(
    lines: &[CurlDisplayLine],
    max_total_rows: usize,
) -> (Vec<CurlPreviewRow>, bool, usize) {
    let mut builder = CurlPreviewBuilder::new(lines.len(), max_total_rows);
    let mut truncated = false;

    for (line_idx, line) in lines.iter().enumerate() {
        if builder.rows.len() >= max_total_rows {
            truncated = true;
            break;
        }
        if builder.push_display_line(line, line_idx == 0) {
            truncated = true;
            break;
        }
    }
    (builder.rows, truncated, builder.widest_idx)
}

/// Builds a bounded UI preview for an expanded cURL card:
/// - Requests with `--data-raw > 16KB` use bounded zero-DOM prefix formatting + fixed-viewport
///   virtualization (`<= 2,000` body rows, `< 1 ms` on 2MB JSON POST).
/// - Smaller requests that still span `> 24` lines also virtualize cleanly.
pub(super) fn build_curl_preview(rec: &NetworkRecord) -> CachedCurlPreview {
    let body_len = rec.request_body.as_deref().map_or(0, str::len);
    let body_bytes = (rec.request_body_bytes as usize).max(body_len);
    if body_len > LARGE_CURL_BODY_THRESHOLD_BYTES {
        let (lines, mut truncated) =
            rec.curl_lines_bounded(MAX_CURL_PREVIEW_BODY_LINES, MAX_CURL_PREVIEW_BODY_BYTES);
        let max_total = lines.len().saturating_add(MAX_CURL_PREVIEW_BODY_LINES);
        let (rows, wrap_trunc, widest_idx) = flatten_curl_preview_rows(&lines, max_total);
        truncated |= wrap_trunc;
        return CachedCurlPreview::Virtualized {
            rows: Arc::new(rows),
            truncated,
            body_bytes,
            widest_idx,
        };
    }

    let lines = rec.curl_lines();
    let visual_lines: usize = lines
        .iter()
        .map(|l| {
            if l.value.is_empty() {
                1
            } else {
                l.value
                    .split('\n')
                    .map(|seg| (seg.len() / CURL_LINE_WRAP_CHARS).max(1))
                    .sum::<usize>()
                    .max(1)
            }
        })
        .sum();
    if visual_lines > CURL_VIRTUAL_LINE_THRESHOLD {
        let max_total = lines.len().saturating_add(MAX_CURL_PREVIEW_BODY_LINES);
        let (rows, truncated, widest_idx) = flatten_curl_preview_rows(&lines, max_total);
        CachedCurlPreview::Virtualized {
            rows: Arc::new(rows),
            truncated,
            body_bytes,
            widest_idx,
        }
    } else {
        CachedCurlPreview::Compact(Arc::new(lines))
    }
}

#[derive(Clone)]
pub(super) enum CachedResponseBody {
    Json {
        tape: Arc<JsonTape>,
        expand_gen: u64,
        rows: Arc<Vec<VisibleTapeRow>>,
        truncated: bool,
        widest_idx: usize,
    },
    Plain {
        raw: Arc<str>,
        line_ranges: Arc<Vec<(u32, u32)>>,
        truncated: bool,
        widest_idx: usize,
    },
    Parsing,
    Empty,
}

#[derive(Clone)]
pub(super) struct CachedResponseEntry {
    pub(super) record: Arc<NetworkRecord>,
    pub(super) body: CachedResponseBody,
}

pub(super) struct DisplayRow {
    pub(super) rec: Arc<NetworkRecord>,
    pub(super) is_match: bool,
    pub(super) match_ordinal: Option<usize>,
}

pub(super) enum ResponseCacheLookup {
    Ready(CachedResponseBody),
    StartAsync {
        expand_gen: u64,
        expanded_nodes: HashSet<u32>,
    },
}

pub(super) struct SyncOutcome {
    pub(super) display_rows: Vec<DisplayRow>,
    pub(super) hidden_new_count: usize,
    pub(super) match_count: usize,
    pub(super) current_match_pos: Option<usize>,
    pub(super) active_row_idx: Option<usize>,
    pub(super) scroll_to_match_idx: Option<usize>,
    pub(super) list_action: ListSyncAction,
    pub(super) dirty_ids: HashSet<u64>,
    pub(super) evicted_ids: Vec<u64>,
    pub(super) reset_all_scroll_handles: bool,
}

/// Pure Rust state and cache lifecycle owner for `NetworkWindowView`.
/// Enforces session-epoch resets, external-clear Pin release, and symmetric ring-buffer eviction
/// pruning without depending on GPUI windows or contexts.
pub(super) struct NetworkWindowStore {
    last_network_epoch: Option<u64>,
    pub(super) search_text: String,
    pub(super) method_filter: MethodFilter,
    pub(super) only_failed: bool,
    pub(super) only_matches: bool,
    pub(super) active_match_cursor: usize,
    pub(super) pending_scroll_to_match: bool,
    /// Request IDs whose full multi-line cURL is expanded (default: URL only).
    pub(super) expanded_curl_ids: HashSet<u64>,
    /// Request IDs whose response panel is expanded (default: hidden).
    pub(super) expanded_resp_ids: HashSet<u64>,
    /// Request IDs whose response headers block is expanded.
    pub(super) expanded_header_ids: HashSet<u64>,
    /// Per-request expanded JSON tape node indices (default: empty = all collapsed).
    pub(super) expanded_json_nodes: HashMap<u64, HashSet<u32>>,
    /// Per-request generation counter bumped whenever JSON expand/collapse changes.
    pub(super) json_expand_gens: HashMap<u64, u64>,
    /// When set, the visible request list is frozen to `frozen_records` so live incoming
    /// requests never shift or flicker the user's current position.
    pub(super) pinned_request_id: Option<u64>,
    pub(super) frozen_records: Vec<Arc<NetworkRecord>>,
    rendered_row_ids: Vec<u64>,
    dirty_list_ids: HashSet<u64>,
    pub(super) resp_cache: HashMap<u64, CachedResponseEntry>,
    pub(super) curl_cache: HashMap<u64, CachedCurlEntry>,
    pub(super) toast: ToastState,
    pub(super) last_export_path: Option<PathBuf>,
    pub(super) show_export_menu: bool,
    pub(super) export_format: NetworkExportFormat,
}

impl Default for NetworkWindowStore {
    fn default() -> Self {
        Self {
            last_network_epoch: None,
            search_text: String::new(),
            method_filter: MethodFilter::All,
            only_failed: false,
            only_matches: false,
            active_match_cursor: 0,
            pending_scroll_to_match: false,
            expanded_curl_ids: HashSet::new(),
            expanded_resp_ids: HashSet::new(),
            expanded_header_ids: HashSet::new(),
            expanded_json_nodes: HashMap::new(),
            json_expand_gens: HashMap::new(),
            pinned_request_id: None,
            frozen_records: Vec::new(),
            rendered_row_ids: Vec::new(),
            dirty_list_ids: HashSet::new(),
            resp_cache: HashMap::new(),
            curl_cache: HashMap::new(),
            toast: ToastState::default(),
            last_export_path: None,
            show_export_menu: false,
            export_format: NetworkExportFormat::Json,
        }
    }
}

impl NetworkWindowStore {
    fn has_transient_state(&self) -> bool {
        self.pinned_request_id.is_some()
            || !self.frozen_records.is_empty()
            || !self.expanded_curl_ids.is_empty()
            || !self.expanded_resp_ids.is_empty()
            || !self.expanded_header_ids.is_empty()
            || !self.expanded_json_nodes.is_empty()
            || !self.json_expand_gens.is_empty()
            || !self.rendered_row_ids.is_empty()
            || !self.resp_cache.is_empty()
            || !self.curl_cache.is_empty()
    }

    pub(super) fn reset_all(&mut self, clear_toast: bool) {
        self.expanded_curl_ids.clear();
        self.expanded_resp_ids.clear();
        self.expanded_header_ids.clear();
        self.expanded_json_nodes.clear();
        self.json_expand_gens.clear();
        self.pinned_request_id = None;
        self.frozen_records.clear();
        self.rendered_row_ids.clear();
        self.dirty_list_ids.clear();
        self.resp_cache.clear();
        self.curl_cache.clear();
        self.active_match_cursor = 0;
        self.pending_scroll_to_match = false;
        self.show_export_menu = false;
        if clear_toast {
            self.toast.clear();
            self.last_export_path = None;
        }
    }

    pub(super) fn set_toast(&mut self, text: impl Into<String>, tone: ToastTone) -> u64 {
        self.last_export_path = None;
        self.toast.show(text, tone)
    }

    pub(super) fn set_export_success_toast(&mut self, text: String, path: PathBuf) -> u64 {
        self.last_export_path = Some(path);
        self.toast.show(text, ToastTone::Success)
    }

    pub(super) fn dismiss_toast_if_current(&mut self, gen_id: u64) -> bool {
        self.toast.dismiss_if_current(gen_id)
    }

    pub(super) fn is_view_filtered_or_pinned(&self) -> bool {
        let search_active = !self.search_text.trim().is_empty();
        self.method_filter != MethodFilter::All
            || self.only_failed
            || (search_active && self.only_matches)
            || self.pinned_request_id.is_some()
    }

    pub(super) fn visible_filter_summary(&self) -> String {
        let mut parts = Vec::new();
        if self.pinned_request_id.is_some() {
            parts.push("已固定".to_string());
        }
        if self.method_filter != MethodFilter::All {
            parts.push(self.method_filter.label().to_string());
        }
        if self.only_failed {
            parts.push("仅失败".to_string());
        }
        let query = self.search_text.trim();
        if !query.is_empty() && self.only_matches {
            parts.push(format!("匹配\"{query}\""));
        }
        if parts.is_empty() {
            "当前列表视图".to_string()
        } else {
            parts.join(" · ")
        }
    }

    pub(super) fn current_visible_records(
        &self,
        live_records: &[Arc<NetworkRecord>],
    ) -> Vec<Arc<NetworkRecord>> {
        let frozen_slice = if self.pinned_request_id.is_some() && !self.frozen_records.is_empty() {
            Some(self.frozen_records.as_slice())
        } else {
            None
        };
        let (source_records, _) = resolve_source_records(live_records, frozen_slice);
        let query = self.search_text.trim();
        let search_active = !query.is_empty();
        let query_tokens: Vec<String> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|t| !t.is_empty())
            .collect();

        source_records
            .into_iter()
            .filter(|rec| {
                if !self.method_filter.matches(&rec.method) {
                    return false;
                }
                if self.only_failed && classify_outcome(rec) != RecordOutcome::Failed {
                    return false;
                }
                if search_active
                    && self.only_matches
                    && !matches_network_url_tokens(rec, &query_tokens)
                {
                    return false;
                }
                true
            })
            .collect()
    }

    /// Single truth entry point reconciling local caches, Pin Freeze, and filter state with
    /// the current `network_epoch` (incremented only on session switch or explicit clear — NOT
    /// on target crash/disconnect) and live ring buffer.
    pub(super) fn sync(
        &mut self,
        network_epoch: u64,
        live_records: &[Arc<NetworkRecord>],
    ) -> SyncOutcome {
        let epoch_changed = self
            .last_network_epoch
            .is_some_and(|prev| prev != network_epoch);
        let externally_cleared = live_records.is_empty() && self.has_transient_state();
        self.last_network_epoch = Some(network_epoch);

        let mut reset_all_scroll_handles = false;
        let mut force_list_reset = false;
        if epoch_changed || externally_cleared {
            self.reset_all(epoch_changed);
            reset_all_scroll_handles = true;
            force_list_reset = true;
            if live_records.is_empty() {
                return SyncOutcome {
                    display_rows: Vec::new(),
                    hidden_new_count: 0,
                    match_count: 0,
                    current_match_pos: None,
                    active_row_idx: None,
                    scroll_to_match_idx: None,
                    list_action: ListSyncAction::Reset,
                    dirty_ids: HashSet::new(),
                    evicted_ids: Vec::new(),
                    reset_all_scroll_handles: true,
                };
            }
        }

        // Build active ID set from live records plus pinned frozen snapshot (if still valid).
        let mut active_ids: HashSet<u64> = live_records.iter().map(|r| r.request_id).collect();
        if let Some(pin_id) = self.pinned_request_id {
            if !active_ids.contains(&pin_id)
                && !self.frozen_records.iter().any(|r| r.request_id == pin_id)
            {
                self.pinned_request_id = None;
                self.frozen_records.clear();
            } else {
                for r in &self.frozen_records {
                    active_ids.insert(r.request_id);
                }
            }
        }

        let evicted_ids = self.prune_inactive(&active_ids);

        let frozen_slice = if self.pinned_request_id.is_some() && !self.frozen_records.is_empty() {
            Some(self.frozen_records.as_slice())
        } else {
            None
        };
        let (source_records, hidden_new_count) = resolve_source_records(live_records, frozen_slice);

        let query = self.search_text.trim();
        let search_active = !query.is_empty();
        let query_tokens: Vec<String> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|t| !t.is_empty())
            .collect();

        let mut display_rows = Vec::with_capacity(source_records.len());
        let mut match_row_indices = Vec::new();
        for rec in source_records {
            if !self.method_filter.matches(&rec.method) {
                continue;
            }
            if self.only_failed && classify_outcome(&rec) != RecordOutcome::Failed {
                continue;
            }
            let matched = search_active && matches_network_url_tokens(&rec, &query_tokens);
            if search_active && self.only_matches && !matched {
                continue;
            }
            let row_idx = display_rows.len();
            let match_ordinal = matched.then(|| {
                let ord = match_row_indices.len();
                match_row_indices.push(row_idx);
                ord
            });
            display_rows.push(DisplayRow {
                rec,
                is_match: matched,
                match_ordinal,
            });
        }

        let new_row_ids: Vec<u64> = display_rows.iter().map(|r| r.rec.request_id).collect();
        let list_action = if force_list_reset {
            ListSyncAction::Reset
        } else {
            compute_list_sync_action(&self.rendered_row_ids, &new_row_ids)
        };
        self.rendered_row_ids = new_row_ids;
        let dirty_ids = std::mem::take(&mut self.dirty_list_ids);

        let match_count = match_row_indices.len();
        let current_match_pos = if match_count > 0 {
            self.active_match_cursor %= match_count;
            Some(self.active_match_cursor)
        } else {
            self.active_match_cursor = 0;
            None
        };
        let active_row_idx = current_match_pos.map(|pos| match_row_indices[pos]);
        let scroll_to_match_idx = if self.pending_scroll_to_match {
            self.pending_scroll_to_match = false;
            active_row_idx
        } else {
            None
        };

        SyncOutcome {
            display_rows,
            hidden_new_count,
            match_count,
            current_match_pos,
            active_row_idx,
            scroll_to_match_idx,
            list_action,
            dirty_ids,
            evicted_ids,
            reset_all_scroll_handles,
        }
    }

    fn prune_inactive(&mut self, active_ids: &HashSet<u64>) -> Vec<u64> {
        let mut evicted_set = HashSet::new();
        for id in self
            .resp_cache
            .keys()
            .chain(self.curl_cache.keys())
            .chain(self.expanded_curl_ids.iter())
            .chain(self.expanded_resp_ids.iter())
            .chain(self.expanded_header_ids.iter())
            .chain(self.expanded_json_nodes.keys())
            .chain(self.json_expand_gens.keys())
        {
            if !active_ids.contains(id) {
                evicted_set.insert(*id);
            }
        }
        if evicted_set.is_empty() {
            return Vec::new();
        }
        self.resp_cache.retain(|id, _| active_ids.contains(id));
        self.curl_cache.retain(|id, _| active_ids.contains(id));
        self.expanded_curl_ids.retain(|id| active_ids.contains(id));
        self.expanded_resp_ids.retain(|id| active_ids.contains(id));
        self.expanded_header_ids
            .retain(|id| active_ids.contains(id));
        self.expanded_json_nodes
            .retain(|id, _| active_ids.contains(id));
        self.json_expand_gens
            .retain(|id, _| active_ids.contains(id));
        evicted_set.into_iter().collect()
    }

    pub(super) fn toggle_curl(&mut self, request_id: u64) -> bool {
        let opened = if !self.expanded_curl_ids.remove(&request_id) {
            self.expanded_curl_ids.insert(request_id);
            true
        } else {
            self.curl_cache.remove(&request_id);
            false
        };
        self.dirty_list_ids.insert(request_id);
        opened
    }

    pub(super) fn toggle_response(&mut self, request_id: u64) -> bool {
        let opened = if !self.expanded_resp_ids.remove(&request_id) {
            self.expanded_resp_ids.insert(request_id);
            true
        } else {
            self.resp_cache.remove(&request_id);
            false
        };
        self.dirty_list_ids.insert(request_id);
        opened
    }

    pub(super) fn toggle_headers(&mut self, request_id: u64) {
        if !self.expanded_header_ids.remove(&request_id) {
            self.expanded_header_ids.insert(request_id);
        }
        self.dirty_list_ids.insert(request_id);
    }

    fn bump_json_expand_gen(&mut self, request_id: u64) {
        let entry = self.json_expand_gens.entry(request_id).or_insert(0);
        *entry = entry.wrapping_add(1);
        self.dirty_list_ids.insert(request_id);
    }

    pub(super) fn toggle_json_node(&mut self, request_id: u64, node_idx: u32) {
        let set = self.expanded_json_nodes.entry(request_id).or_default();
        if !set.remove(&node_idx) {
            set.insert(node_idx);
        }
        self.bump_json_expand_gen(request_id);
    }

    pub(super) fn cached_json_tape(
        &self,
        request_id: u64,
        rec: &Arc<NetworkRecord>,
    ) -> Option<Arc<JsonTape>> {
        self.resp_cache
            .get(&request_id)
            .and_then(|entry| match &entry.body {
                CachedResponseBody::Json { tape, .. } if Arc::ptr_eq(&entry.record, rec) => {
                    Some(tape.clone())
                }
                _ => None,
            })
    }

    pub(super) fn expand_all_json(&mut self, request_id: u64, rec: &Arc<NetworkRecord>) {
        let tape = self.cached_json_tape(request_id, rec).or_else(|| {
            rec.response_body
                .as_ref()
                .and_then(|raw| JsonTape::parse(Arc::clone(raw)))
                .map(Arc::new)
        });
        if let Some(tape) = tape {
            let nodes = tape.collect_expandable_nodes(MAX_EXPAND_ALL_PATHS);
            self.expanded_json_nodes.insert(request_id, nodes);
            self.bump_json_expand_gen(request_id);
        }
    }

    pub(super) fn collapse_all_json(&mut self, request_id: u64) {
        if let Some(set) = self.expanded_json_nodes.get_mut(&request_id) {
            set.clear();
        }
        self.bump_json_expand_gen(request_id);
    }

    /// Pins or unpins `request_id`. Pinning suppresses a redundant bottom toast because the top
    /// pin banner already communicates pinned status; unpinning returns a toast generation ID so
    /// the caller can auto-dismiss the confirmation after 3 seconds.
    pub(super) fn toggle_pin(
        &mut self,
        request_id: u64,
        snapshot: Vec<Arc<NetworkRecord>>,
    ) -> Option<u64> {
        if self.pinned_request_id == Some(request_id) {
            return Some(self.unpin());
        }
        if self.pinned_request_id.is_none() {
            self.frozen_records = snapshot;
        }
        self.pinned_request_id = Some(request_id);
        self.toast.clear();
        None
    }

    pub(super) fn unpin(&mut self) -> u64 {
        self.pinned_request_id = None;
        self.frozen_records.clear();
        self.set_toast("已取消固定，列表已恢复实时同步", ToastTone::Info)
    }

    pub(super) fn take_dirty_list_ids(&mut self) -> HashSet<u64> {
        std::mem::take(&mut self.dirty_list_ids)
    }

    pub(super) fn ensure_cached_curl(&mut self, rec: &Arc<NetworkRecord>) -> CachedCurlPreview {
        let req_id = rec.request_id;
        if let Some(entry) = self.curl_cache.get(&req_id)
            && Arc::ptr_eq(&entry.record, rec)
        {
            return entry.preview.clone();
        }
        let preview = build_curl_preview(rec);
        self.curl_cache.insert(
            req_id,
            CachedCurlEntry {
                record: rec.clone(),
                preview: preview.clone(),
            },
        );
        self.dirty_list_ids.insert(req_id);
        preview
    }

    pub(super) fn prepare_cached_response(
        &mut self,
        rec: &Arc<NetworkRecord>,
    ) -> ResponseCacheLookup {
        let req_id = rec.request_id;
        let expand_gen = self.json_expand_gens.get(&req_id).copied().unwrap_or(0);
        if let Some(entry) = self.resp_cache.get(&req_id)
            && Arc::ptr_eq(&entry.record, rec)
        {
            match &entry.body {
                CachedResponseBody::Json {
                    tape,
                    expand_gen: cached_gen,
                    ..
                } if *cached_gen != expand_gen => {
                    let tape = tape.clone();
                    let empty_set = HashSet::new();
                    let expanded_set = self.expanded_json_nodes.get(&req_id).unwrap_or(&empty_set);
                    let (rows, truncated, widest_idx) =
                        tape.build_visible_rows(expanded_set, MAX_JSON_TREE_ROWS);
                    let body = CachedResponseBody::Json {
                        tape,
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
                    return ResponseCacheLookup::Ready(body);
                }
                other => return ResponseCacheLookup::Ready(other.clone()),
            }
        }

        if !rec.response_body_binary
            && let Some(raw) = rec.response_body.as_deref()
            && raw.len() > ASYNC_PARSE_THRESHOLD_BYTES
        {
            let expanded_nodes = self
                .expanded_json_nodes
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
            return ResponseCacheLookup::StartAsync {
                expand_gen,
                expanded_nodes,
            };
        }

        let empty_set = HashSet::new();
        let expanded_set = self.expanded_json_nodes.get(&req_id).unwrap_or(&empty_set);
        let body = parse_response_body(rec, expand_gen, expanded_set);
        self.resp_cache.insert(
            req_id,
            CachedResponseEntry {
                record: rec.clone(),
                body: body.clone(),
            },
        );
        self.dirty_list_ids.insert(req_id);
        ResponseCacheLookup::Ready(body)
    }

    pub(super) fn apply_async_response(
        &mut self,
        req_id: u64,
        rec: Arc<NetworkRecord>,
        body: CachedResponseBody,
    ) -> bool {
        let matches_current = self
            .resp_cache
            .get(&req_id)
            .is_some_and(|e| Arc::ptr_eq(&e.record, &rec));
        if !matches_current {
            return false;
        }
        let cur_gen = self.json_expand_gens.get(&req_id).copied().unwrap_or(0);
        let final_body = match body {
            CachedResponseBody::Json {
                tape, expand_gen, ..
            } if expand_gen != cur_gen => {
                let empty_set = HashSet::new();
                let expanded_set = self.expanded_json_nodes.get(&req_id).unwrap_or(&empty_set);
                let (rows, truncated, widest_idx) =
                    tape.build_visible_rows(expanded_set, MAX_JSON_TREE_ROWS);
                CachedResponseBody::Json {
                    tape,
                    expand_gen: cur_gen,
                    rows: Arc::new(rows),
                    truncated,
                    widest_idx,
                }
            }
            other => other,
        };
        self.resp_cache.insert(
            req_id,
            CachedResponseEntry {
                record: rec,
                body: final_body,
            },
        );
        self.dirty_list_ids.insert(req_id);
        true
    }
}

pub(super) fn parse_response_body(
    rec: &NetworkRecord,
    expand_gen: u64,
    expanded_nodes: &HashSet<u32>,
) -> CachedResponseBody {
    if rec.response_body_binary {
        return CachedResponseBody::Empty;
    }
    let Some(raw) = rec.response_body.as_ref() else {
        return CachedResponseBody::Empty;
    };
    if let Some(tape) = JsonTape::parse(Arc::clone(raw)) {
        let tape = Arc::new(tape);
        let (rows, truncated, widest_idx) =
            tape.build_visible_rows(expanded_nodes, MAX_JSON_TREE_ROWS);
        CachedResponseBody::Json {
            tape,
            expand_gen,
            rows: Arc::new(rows),
            truncated,
            widest_idx,
        }
    } else {
        let (line_ranges, truncated, widest_idx) =
            split_plain_line_ranges(raw, MAX_PLAIN_DISPLAY_LINES, PLAIN_LINE_WRAP_CHARS);
        CachedResponseBody::Plain {
            raw: Arc::clone(raw),
            line_ranges: Arc::new(line_ranges),
            truncated,
            widest_idx,
        }
    }
}

/// Resolves the records to display and how many newer live records are buffered in the background.
/// While pinned, keeps the frozen snapshot order untouched (zero list shift) while refreshing any
/// in-flight record whose response completed after pinning.
pub(super) fn resolve_source_records(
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

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{HttpHeader, NetworkState};

    fn sample_rec(id: u64, url: &str) -> Arc<NetworkRecord> {
        Arc::new(NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_000 + id as i64,
            tz_offset_ms: 0,
            duration_ms: Some(120),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "GET".into(),
            url: url.into(),
            request_headers: vec![HttpHeader {
                name: "Host".into(),
                value: "api.example.com".into(),
            }],
            request_headers_stage: Default::default(),
            request_body: None,
            request_body_bytes: 0,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: None,
            status_code: Some(200),
            status_message: Some("OK".into()),
            response_headers: vec![],
            response_body: Some(r#"{"ok":true}"#.into()),
            response_body_bytes: 11,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
            delta_update: false,
        })
    }

    #[test]
    fn pin_freeze_keeps_order_stable_counts_hidden_new_records_and_updates_inflight_in_place() {
        let mut r2 = (*sample_rec(2, "https://api.example.com/v2")).clone();
        r2.state = NetworkState::Pending;
        r2.status_code = None;
        r2.response_body = None;
        let r1 = sample_rec(1, "https://api.example.com/v1");
        let frozen = vec![Arc::new(r2.clone()), r1.clone()];

        let mut r2_done = r2;
        r2_done.state = NetworkState::Completed;
        r2_done.status_code = Some(200);
        r2_done.response_body = Some(r#"{"ok":true}"#.into());
        let live = vec![
            sample_rec(4, "https://api.example.com/v4"),
            sample_rec(3, "https://api.example.com/v3"),
            Arc::new(r2_done),
            r1,
        ];

        let (resolved, hidden_new) = resolve_source_records(&live, Some(&frozen));
        assert_eq!(hidden_new, 2);
        assert_eq!(
            resolved.iter().map(|r| r.request_id).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(resolved[0].status_code, Some(200));
        assert_eq!(resolved[0].response_body.as_deref(), Some(r#"{"ok":true}"#));
    }

    #[test]
    fn session_gen_change_resets_caches_expanded_state_and_pin_freeze() {
        let mut store = NetworkWindowStore::default();
        let r1 = sample_rec(1, "https://api.example.com/v1");
        let live1 = vec![r1.clone()];
        let _ = store.sync(1, &live1);

        store.toggle_curl(1);
        store.toggle_response(1);
        store.toggle_headers(1);
        store.toggle_json_node(1, 0);
        store.ensure_cached_curl(&r1);
        let _ = store.prepare_cached_response(&r1);
        store.toggle_pin(1, live1);

        let r2 = sample_rec(2, "https://api.example.com/v2");
        let out = store.sync(2, &[r2]);
        assert!(out.reset_all_scroll_handles);
        assert_eq!(out.list_action, ListSyncAction::Reset);
        // Even on a new epoch, non-empty live records MUST still populate display_rows (never blank!).
        assert_eq!(out.display_rows.len(), 1);
        assert_eq!(out.display_rows[0].rec.request_id, 2);
        assert!(store.resp_cache.is_empty());
        assert!(store.curl_cache.is_empty());
        assert!(store.expanded_curl_ids.is_empty());
        assert!(store.expanded_resp_ids.is_empty());
        assert!(store.expanded_header_ids.is_empty());
        assert!(store.expanded_json_nodes.is_empty());
        assert!(store.json_expand_gens.is_empty());
        assert_eq!(store.pinned_request_id, None);
        assert!(store.frozen_records.is_empty());
    }

    #[test]
    fn disconnect_keeping_network_epoch_preserves_display_rows_expanded_state_and_export_records() {
        let mut store = NetworkWindowStore::default();
        let r1 = sample_rec(1, "https://api.example.com/v1");
        let r2 = sample_rec(2, "https://api.example.com/v2");
        let live = vec![r2.clone(), r1.clone()];

        let out1 = store.sync(10, &live);
        assert_eq!(out1.display_rows.len(), 2);
        store.toggle_curl(2);
        store.toggle_response(2);
        store.ensure_cached_curl(&r2);
        let _ = store.prepare_cached_response(&r2);

        // Target app crashes/disconnects: `network_session_epoch` stays 10 and live buffer is intact
        let out_after_crash = store.sync(10, &live);
        assert!(!out_after_crash.reset_all_scroll_handles);
        assert_eq!(out_after_crash.display_rows.len(), 2);
        assert!(store.expanded_curl_ids.contains(&2));
        assert!(store.expanded_resp_ids.contains(&2));
        assert_eq!(store.current_visible_records(&live).len(), 2);
    }

    #[test]
    fn external_clear_drops_pin_freeze_and_caches() {
        let mut store = NetworkWindowStore::default();
        let r1 = sample_rec(1, "https://api.example.com/v1");
        let live = vec![r1.clone()];
        let _ = store.sync(1, &live);
        store.toggle_response(1);
        store.toggle_curl(1);
        store.ensure_cached_curl(&r1);
        let _ = store.prepare_cached_response(&r1);
        store.toggle_pin(1, live);

        let out = store.sync(1, &[]);
        assert!(out.reset_all_scroll_handles);
        assert!(out.display_rows.is_empty());
        assert_eq!(store.pinned_request_id, None);
        assert!(store.frozen_records.is_empty());
        assert!(store.resp_cache.is_empty());
        assert!(store.curl_cache.is_empty());
    }

    #[test]
    fn ring_buffer_eviction_symmetrically_prunes_caches_and_reports_evicted_ids() {
        let mut store = NetworkWindowStore::default();
        let r1 = sample_rec(1, "https://api.example.com/old");
        let r2 = sample_rec(2, "https://api.example.com/keep");
        let r3 = sample_rec(3, "https://api.example.com/new");
        let _ = store.sync(1, &[r2.clone(), r1.clone()]);

        for rec in [&r1, &r2] {
            store.toggle_curl(rec.request_id);
            store.toggle_response(rec.request_id);
            store.toggle_headers(rec.request_id);
            store.toggle_json_node(rec.request_id, 0);
            store.ensure_cached_curl(rec);
            let _ = store.prepare_cached_response(rec);
        }

        // Request 1 evicted from live ring buffer (unpinned).
        let out = store.sync(1, &[r3, r2]);
        assert!(!out.reset_all_scroll_handles);
        assert_eq!(out.evicted_ids, vec![1]);
        assert!(!store.resp_cache.contains_key(&1));
        assert!(!store.curl_cache.contains_key(&1));
        assert!(!store.expanded_curl_ids.contains(&1));
        assert!(!store.expanded_resp_ids.contains(&1));
        assert!(!store.expanded_header_ids.contains(&1));
        assert!(!store.expanded_json_nodes.contains_key(&1));
        assert!(!store.json_expand_gens.contains_key(&1));

        // Active request 2 remains completely intact.
        assert!(store.resp_cache.contains_key(&2));
        assert!(store.curl_cache.contains_key(&2));
        assert!(store.expanded_curl_ids.contains(&2));
        assert!(store.expanded_resp_ids.contains(&2));
        assert!(store.expanded_header_ids.contains(&2));
        assert!(store.expanded_json_nodes.contains_key(&2));
        assert!(store.json_expand_gens.contains_key(&2));
    }

    #[test]
    fn visible_export_records_respect_method_search_only_matches_and_pin_freeze() {
        let mut store = NetworkWindowStore::default();
        let mut r3 = (*sample_rec(3, "https://api.example.com/messages/unread")).clone();
        r3.method = "GET".into();
        let r3 = Arc::new(r3);
        let mut r2 = (*sample_rec(2, "https://api.example.com/messages/send")).clone();
        r2.method = "POST".into();
        let r2 = Arc::new(r2);
        let mut r1 = (*sample_rec(1, "https://api.example.com/profile")).clone();
        r1.method = "GET".into();
        let r1 = Arc::new(r1);
        let live = vec![r3.clone(), r2.clone(), r1.clone()];

        assert!(!store.is_view_filtered_or_pinned());
        assert_eq!(store.current_visible_records(&live).len(), 3);

        // Method filter + search with only_matches=true
        store.method_filter = MethodFilter::Get;
        store.search_text = "messages".into();
        store.only_matches = true;
        assert!(store.is_view_filtered_or_pinned());
        let visible = store.current_visible_records(&live);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].request_id, 3);
        assert_eq!(store.visible_filter_summary(), "GET · 匹配\"messages\"");

        // Pin freeze holds snapshot order even after newer live records arrive
        store.method_filter = MethodFilter::All;
        store.search_text.clear();
        store.only_matches = false;
        store.toggle_pin(1, vec![r2.clone(), r1.clone()]);
        assert!(store.is_view_filtered_or_pinned());
        let pinned_visible = store.current_visible_records(&live);
        assert_eq!(
            pinned_visible
                .iter()
                .map(|r| r.request_id)
                .collect::<Vec<_>>(),
            vec![2, 1]
        );

        // Pinning suppresses duplicate bottom toast (top pin banner already indicates pinned state)
        assert!(store.toast.text().is_none());

        // Export success toast & reset cleanup
        store.show_export_menu = true;
        store.set_export_success_toast("ok".into(), PathBuf::from("/tmp/out.json"));
        assert!(store.last_export_path.is_some());
        store.reset_all(true);
        assert!(!store.show_export_menu);
        assert!(store.last_export_path.is_none());
        assert!(store.toast.text().is_none());
    }

    #[test]
    fn large_2mb_post_curl_preview_is_bounded_virtualized_and_sub_millisecond() {
        use std::fmt::Write as _;

        let mut big_json = String::with_capacity(2 * 1024 * 1024 + 4096);
        big_json.push_str(r#"{"records":["#);
        for i in 0..42_000usize {
            if i > 0 {
                big_json.push(',');
            }
            let _ = write!(
                big_json,
                r#"{{"id":{i},"name":"entry_{i:05}","payload":"abcdef0123456789"}}"#
            );
        }
        big_json.push_str("]}");
        let body_len = big_json.len();
        assert!(body_len > 2 * 1024 * 1024);

        let mut rec = (*sample_rec(99, "https://api.example.com/v2/batch")).clone();
        rec.method = "POST".into();
        rec.request_body = Some(big_json.into());
        rec.request_body_bytes = body_len as u64;

        assert!(should_copy_curl_async(&rec));
        let mut small_rec = (*sample_rec(100, "https://api.example.com/v2/small")).clone();
        small_rec.request_body = Some(r#"{"ok":true}"#.into());
        assert!(!should_copy_curl_async(&small_rec));
        assert!(matches!(
            build_curl_preview(&small_rec),
            CachedCurlPreview::Compact(_)
        ));

        // Measure bounded preview construction for 2MB POST JSON
        let t0 = std::time::Instant::now();
        let preview = build_curl_preview(&rec);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        match preview {
            CachedCurlPreview::Virtualized {
                rows,
                truncated,
                body_bytes,
                ..
            } => {
                assert!(truncated, "2MB POST preview must be truncated");
                assert_eq!(body_bytes, body_len);
                // Bounded to header rows + MAX_CURL_PREVIEW_BODY_LINES
                assert!(
                    rows.len() <= MAX_CURL_PREVIEW_BODY_LINES + 16,
                    "row count exceeded bound: {}",
                    rows.len()
                );
                assert!(!rows.is_empty());
                assert!(rows[0].is_first_line);
                // Viewport height is clamped so uniform_list only paints constant ~15 visible DOM rows
                let total_rows = rows.len() + usize::from(truncated);
                let vp_h = super::super::response_view::compute_curl_viewport_height(total_rows);
                let visible_dom_rows =
                    (vp_h / super::super::response_view::CURL_ROW_HEIGHT).ceil() as usize;
                assert!(
                    visible_dom_rows <= 20,
                    "visible DOM rows must stay constant O(1), got {visible_dom_rows}"
                );
            }
            CachedCurlPreview::Compact(_) => {
                panic!("2MB POST must use Virtualized preview, not Compact");
            }
        }
        // Print timing for E2E evidence capture; release builds run well under 1ms.
        eprintln!("[WP-03 Bench] 2MB POST curl preview build: {elapsed_ms:.3} ms");
        #[cfg(not(debug_assertions))]
        assert!(
            elapsed_ms < 1.0,
            "2MB POST cURL preview took {elapsed_ms:.3} ms (>= 1.0 ms)"
        );
    }

    #[test]
    fn only_failed_and_patch_filters_narrow_display_and_export_rows() {
        let mut store = NetworkWindowStore::default();
        let ok_get = sample_rec(1, "https://api.example.com/ok");

        let mut patch_500 = (*sample_rec(2, "https://api.example.com/profile")).clone();
        patch_500.method = "PATCH".into();
        patch_500.status_code = Some(500);
        let patch_500 = Arc::new(patch_500);

        let mut err_post = (*sample_rec(3, "https://api.example.com/fail")).clone();
        err_post.method = "POST".into();
        err_post.state = NetworkState::Failed;
        err_post.status_code = None;
        err_post.error = Some("SocketTimeoutException".into());
        let err_post = Arc::new(err_post);

        let mut pending = (*sample_rec(4, "https://api.example.com/pending")).clone();
        pending.state = NetworkState::Pending;
        pending.status_code = None;
        let pending = Arc::new(pending);

        let live = vec![pending, err_post, patch_500, ok_get];

        store.only_failed = true;
        assert!(store.is_view_filtered_or_pinned());
        assert_eq!(store.visible_filter_summary(), "仅失败");
        let out = store.sync(1, &live);
        let ids: Vec<u64> = out.display_rows.iter().map(|r| r.rec.request_id).collect();
        assert_eq!(ids, vec![3, 2]);
        assert_eq!(store.current_visible_records(&live).len(), 2);

        store.method_filter = MethodFilter::Patch;
        assert_eq!(store.visible_filter_summary(), "PATCH · 仅失败");
        let out_patch = store.sync(1, &live);
        let patch_ids: Vec<u64> = out_patch
            .display_rows
            .iter()
            .map(|r| r.rec.request_id)
            .collect();
        assert_eq!(patch_ids, vec![2]);
    }

    #[test]
    fn cached_json_and_plain_responses_share_arc_str_zero_copy_with_network_record() {
        let mut store = NetworkWindowStore::default();
        let json_rec = sample_rec(10, "https://api.example.com/json");
        let _ = store.sync(1, std::slice::from_ref(&json_rec));
        let ResponseCacheLookup::Ready(CachedResponseBody::Json { tape, rows, .. }) =
            store.prepare_cached_response(&json_rec)
        else {
            panic!("expected cached JsonTape response");
        };
        assert_eq!(rows.len(), 1);
        assert!(Arc::ptr_eq(
            tape.raw(),
            json_rec.response_body.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            &store.cached_json_tape(10, &json_rec).unwrap(),
            &tape
        ));

        let mut plain_inner = (*sample_rec(11, "https://api.example.com/plain")).clone();
        plain_inner.response_body = Some(Arc::from("plain line 1\nplain line 2"));
        let plain_rec = Arc::new(plain_inner);
        let _ = store.sync(1, &[plain_rec.clone(), json_rec]);
        let ResponseCacheLookup::Ready(CachedResponseBody::Plain {
            raw, line_ranges, ..
        }) = store.prepare_cached_response(&plain_rec)
        else {
            panic!("expected cached Plain response");
        };
        assert!(Arc::ptr_eq(&raw, plain_rec.response_body.as_ref().unwrap()));
        assert_eq!(line_ranges.len(), 2);
        assert_eq!(
            &raw[line_ranges[0].0 as usize..line_ranges[0].1 as usize],
            "plain line 1"
        );
        assert_eq!(
            &raw[line_ranges[1].0 as usize..line_ranges[1].1 as usize],
            "plain line 2"
        );
    }
}
