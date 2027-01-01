use super::json_tape::JsonNodeKind;
use gpui::{Pixels, Point, point, px};
use inspector_protocol::NetworkRecord;

/// Caps rendered JSON tree rows so expanding a multi-megabyte payload stays responsive on the UI thread.
pub(super) const MAX_JSON_TREE_ROWS: usize = 20_000;
/// Caps containers collected by "全部展开" so pathological payloads cannot freeze the window.
pub(super) const MAX_EXPAND_ALL_PATHS: usize = 2_000;
/// Caps non-JSON / truncated plain-text response lines rendered in the virtualized viewer.
pub(super) const MAX_PLAIN_DISPLAY_LINES: usize = 20_000;
/// Soft-wrap threshold for single plain-text lines (e.g. minified 2MB truncated JSON).
pub(super) const PLAIN_LINE_WRAP_CHARS: usize = 240;
pub(super) const CURL_ROW_HEIGHT: f32 = 18.0;
const CURL_SCROLL_MAX_H: f32 = 260.0;
const CURL_BOX_VPAD: f32 = 12.0;

pub(super) fn compute_curl_viewport_height(total_rows: usize) -> f32 {
    ((total_rows as f32) * CURL_ROW_HEIGHT + CURL_BOX_VPAD)
        .clamp(CURL_ROW_HEIGHT + CURL_BOX_VPAD, CURL_SCROLL_MAX_H)
}

pub(super) const JSON_ROW_HEIGHT: f32 = 22.0;
pub(super) const RESP_SCROLL_MAX_H: f32 = 380.0;
pub(super) const RESP_SCROLL_ADAPTIVE_CAP_H: f32 = 560.0;
pub(super) const RESP_BOX_VPAD: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MethodFilter {
    All,
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl MethodFilter {
    pub(super) const ALL: [Self; 6] = [
        Self::All,
        Self::Get,
        Self::Post,
        Self::Put,
        Self::Patch,
        Self::Delete,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    pub(super) fn matches(self, method: &str) -> bool {
        match self {
            Self::All => true,
            Self::Get => method.eq_ignore_ascii_case("GET"),
            Self::Post => method.eq_ignore_ascii_case("POST"),
            Self::Put => method.eq_ignore_ascii_case("PUT"),
            Self::Patch => method.eq_ignore_ascii_case("PATCH"),
            Self::Delete => method.eq_ignore_ascii_case("DELETE"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ListSyncAction {
    NoChange,
    Patch {
        drop_tail_from: Option<usize>,
        prepend_count: usize,
        append_count: usize,
    },
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct NestedScrollDecision {
    pub(super) consume: bool,
    pub(super) clamped_offset: Option<Point<Pixels>>,
}

pub(super) fn compute_list_sync_action(prev_ids: &[u64], new_ids: &[u64]) -> ListSyncAction {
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

pub(super) fn compute_nested_scroll_decision(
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

pub(super) fn compute_adaptive_response_max_height(window_height: f32) -> f32 {
    ((window_height - 140.0) * 0.58).clamp(RESP_SCROLL_MAX_H, RESP_SCROLL_ADAPTIVE_CAP_H)
}

pub(super) fn compute_response_viewport_height_with_max(total_rows: usize, max_h: f32) -> f32 {
    let min_h = JSON_ROW_HEIGHT + RESP_BOX_VPAD;
    ((total_rows as f32) * JSON_ROW_HEIGHT + RESP_BOX_VPAD).clamp(min_h, max_h.max(min_h))
}

#[cfg(test)]
pub(super) fn compute_response_viewport_height(total_rows: usize) -> f32 {
    compute_response_viewport_height_with_max(total_rows, RESP_SCROLL_MAX_H)
}

pub(super) fn format_timestamp_hms(ms: i64, tz_offset_ms: i32) -> String {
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

/// Case-insensitive fuzzy search strictly against the request URL (supports space-separated tokens).
#[cfg(test)]
pub(super) fn matches_network_url(rec: &NetworkRecord, query: &str) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    matches_network_url_tokens(rec, &tokens)
}

pub(super) fn matches_network_url_tokens(rec: &NetworkRecord, tokens_lower: &[String]) -> bool {
    if tokens_lower.is_empty() {
        return true;
    }
    tokens_lower
        .iter()
        .all(|tok| inspector_protocol::contains_ignore_ascii_case(&rec.url, tok))
}

/// Formats a pre-quoted JSON object key literal (`"data"`) and colon separator with zero leading
/// space before `:` and zero re-serialization allocation.
pub(super) fn format_json_key_literal_parts(key_literal: &str) -> (&str, &'static str) {
    (key_literal, ": ")
}

/// Formats accessible label for a collapsible/open JSON container row (`JSON 节点 "data": { ... }`).
pub(super) fn format_json_container_aria(
    key_literal: Option<&str>,
    open_delim: &str,
    summary_and_close: Option<(&str, &str)>,
) -> String {
    let prefix = match key_literal {
        Some(lit) => {
            let (k, sep) = format_json_key_literal_parts(lit);
            format!("{k}{sep}")
        }
        None => String::new(),
    };
    match summary_and_close {
        Some((summary, close_delim)) => {
            format!("JSON 节点 {prefix}{open_delim} {summary} {close_delim}")
        }
        None => format!("JSON 节点 {prefix}{open_delim}"),
    }
}

pub(super) fn container_delims(kind: JsonNodeKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        JsonNodeKind::Array => ("[", "]", "[]"),
        _ => ("{", "}", "{}"),
    }
}

pub(super) fn container_summary(kind: JsonNodeKind, child_count: u32) -> String {
    match kind {
        JsonNodeKind::Array => format!("{child_count} items"),
        _ => format!("{child_count} keys"),
    }
}

pub(super) fn truncate_aria_copy_preview(val: &str) -> String {
    const MAX_ARIA_CHARS: usize = 256;
    if val.len() <= MAX_ARIA_CHARS {
        return val.to_string();
    }
    match val.char_indices().nth(MAX_ARIA_CHARS) {
        Some((cut, _)) => format!("{}…", &val[..cut]),
        None => val.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::network_window::json_tape::{
        JsonNodeKind, JsonTape, VisibleRowKind, split_plain_line_ranges,
    };
    use inspector_protocol::{HttpHeader, NetworkState};
    use std::collections::HashSet;
    use std::sync::Arc;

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
            request_headers_stage: Default::default(),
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
        let rec = sample_rec_with_id(1, "https://api.example.com/api/me/uploads/v2?limit=1");
        assert!(matches_network_url(&rec, "me/uploads/"));
        assert!(matches_network_url(&rec, "uploads v2"));
        assert!(matches_network_url(&rec, "EXAMPLE.COM/API/ME"));
        assert!(!matches_network_url(&rec, "OPPO"));
        assert!(!matches_network_url(&rec, "HASHTAG_102"));
        assert!(!matches_network_url(&rec, "trace_9981"));
        assert!(!matches_network_url(&rec, "uploads nonexistent"));
    }

    #[test]
    fn json_tape_starts_all_collapsed_and_expands_node_by_node() {
        let raw: Arc<str> = Arc::from(
            r#"{"code":"0000","data":{"items":[{"id":"HASHTAG_102","flag":false}],"total":1}}"#,
        );
        let tape = JsonTape::parse(raw).expect("valid json");

        let mut expanded = HashSet::new();
        let (rows, truncated, _) = tape.build_visible_rows(&expanded, MAX_JSON_TREE_ROWS);
        assert!(!truncated);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].node_idx, 0);
        assert_eq!(rows[0].kind, VisibleRowKind::CollapsedContainer);
        assert_eq!(tape.nodes()[0].kind(), JsonNodeKind::Object);
        assert_eq!(tape.nodes()[0].child_count(), 2);

        expanded.insert(0u32);
        let (rows, _, _) = tape.build_visible_rows(&expanded, MAX_JSON_TREE_ROWS);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            tape.nodes()[rows[1].node_idx as usize].key_literal(tape.raw_str()),
            Some("\"code\"")
        );
        let data_idx = rows[2].node_idx;
        assert_eq!(
            tape.nodes()[data_idx as usize].key_literal(tape.raw_str()),
            Some("\"data\"")
        );
        assert_eq!(rows[2].kind, VisibleRowKind::CollapsedContainer);

        expanded.insert(data_idx);
        let (rows, _, _) = tape.build_visible_rows(&expanded, MAX_JSON_TREE_ROWS);
        assert!(rows.iter().any(|r| {
            let n = tape.nodes()[r.node_idx as usize];
            n.key_literal(tape.raw_str()) == Some("\"items\"")
                && r.kind == VisibleRowKind::CollapsedContainer
                && n.kind() == JsonNodeKind::Array
                && n.child_count() == 1
        }));
        assert!(!rows.iter().any(|r| {
            tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str()) == Some("\"id\"")
        }));

        let all_nodes = tape.collect_expandable_nodes(MAX_EXPAND_ALL_PATHS);
        assert_eq!(all_nodes.len(), 4);
        let (rows, _, _) = tape.build_visible_rows(&all_nodes, MAX_JSON_TREE_ROWS);
        assert!(rows.iter().any(|r| {
            tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str()) == Some("\"id\"")
        }));
        assert!(rows.iter().any(|r| {
            tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str()) == Some("\"flag\"")
        }));
    }

    #[test]
    fn json_tape_respects_row_cap_and_rejects_non_json() {
        assert!(JsonTape::parse(Arc::from("<html>not json</html>")).is_none());
        let tape = JsonTape::parse(Arc::from(r#"{"a":1,"b":2,"c":3,"d":4}"#)).unwrap();
        let expanded = tape.collect_expandable_nodes(10);
        let (rows, truncated, _) = tape.build_visible_rows(&expanded, 3);
        assert!(truncated);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn list_sync_action_patches_prepend_and_eviction_without_full_reset() {
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[3, 2, 1]),
            ListSyncAction::NoChange
        );
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[5, 4, 3, 2, 1]),
            ListSyncAction::Patch {
                drop_tail_from: None,
                prepend_count: 2,
                append_count: 0,
            }
        );
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[5, 4, 3, 2]),
            ListSyncAction::Patch {
                drop_tail_from: Some(2),
                prepend_count: 2,
                append_count: 0,
            }
        );
        assert_eq!(
            compute_list_sync_action(&[3, 2, 1], &[2]),
            ListSyncAction::Reset
        );
        assert_eq!(compute_list_sync_action(&[], &[1]), ListSyncAction::Reset);
    }

    #[test]
    fn nested_scroll_decision_consumes_inside_bounds_and_hands_off_at_edges() {
        let max = point(px(100.0), px(500.0));
        let mid_down = compute_nested_scroll_decision(
            point(px(0.0), px(-120.0)),
            max,
            point(px(0.0), px(-20.0)),
        );
        assert!(mid_down.consume);
        assert_eq!(mid_down.clamped_offset, None);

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

        let at_top_up =
            compute_nested_scroll_decision(point(px(0.0), px(20.0)), max, point(px(0.0), px(20.0)));
        assert!(!at_top_up.consume);
        assert_eq!(at_top_up.clamped_offset, Some(point(px(0.0), px(0.0))));

        let no_overflow = compute_nested_scroll_decision(
            point(px(0.0), px(-10.0)),
            point(px(0.0), px(0.0)),
            point(px(0.0), px(-10.0)),
        );
        assert!(!no_overflow.consume);
        assert_eq!(no_overflow.clamped_offset, Some(point(px(0.0), px(0.0))));

        let horiz = compute_nested_scroll_decision(
            point(px(-30.0), px(0.0)),
            max,
            point(px(-30.0), px(-2.0)),
        );
        assert!(horiz.consume);
    }

    #[test]
    fn plain_line_ranges_soft_wrap_long_single_lines_and_respect_cap() {
        let long_line = "a".repeat(100);
        let (ranges, truncated, widest) = split_plain_line_ranges(&long_line, 10, 40);
        assert!(!truncated);
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0], (0, 40));
        assert_eq!(ranges[1], (40, 80));
        assert_eq!(ranges[2], (80, 100));
        assert_eq!(widest, 0);

        let sample = "1\n2\n3\n4\n5";
        let (capped, was_truncated, _) = split_plain_line_ranges(sample, 3, 80);
        assert!(was_truncated);
        let slices: Vec<&str> = capped
            .iter()
            .map(|&(s, e)| &sample[s as usize..e as usize])
            .collect();
        assert_eq!(slices, vec!["1", "2", "3"]);
    }

    #[test]
    fn response_viewport_height_clamps_between_single_row_and_max_height() {
        assert_eq!(
            compute_response_viewport_height(1),
            JSON_ROW_HEIGHT + RESP_BOX_VPAD
        );
        assert_eq!(compute_response_viewport_height(500), RESP_SCROLL_MAX_H);
        assert_eq!(
            compute_adaptive_response_max_height(600.0),
            RESP_SCROLL_MAX_H
        );
        assert!(compute_adaptive_response_max_height(900.0) > RESP_SCROLL_MAX_H);
        assert_eq!(
            compute_adaptive_response_max_height(1400.0),
            RESP_SCROLL_ADAPTIVE_CAP_H
        );
        assert_eq!(
            compute_response_viewport_height_with_max(500, RESP_SCROLL_ADAPTIVE_CAP_H),
            RESP_SCROLL_ADAPTIVE_CAP_H
        );
    }

    #[test]
    fn json_tree_key_and_container_formatting_has_no_leading_space_before_colon() {
        let (lit, sep) = format_json_key_literal_parts("\"data\"");
        assert_eq!(format!("{lit}{sep}"), "\"data\": ");
        assert!(!sep.starts_with(' '));

        let open_aria = format_json_container_aria(Some("\"data\""), "{", None);
        assert_eq!(open_aria, "JSON 节点 \"data\": {");
        assert!(!open_aria.contains("\" :"));

        let collapsed_aria =
            format_json_container_aria(Some("\"items\""), "[", Some(("3 items", "]")));
        assert_eq!(collapsed_aria, "JSON 节点 \"items\": [ 3 items ]");
        assert!(!collapsed_aria.contains("\" :"));
        assert_eq!(
            format_json_container_aria(None, "{", Some(("4 keys", "}"))),
            "JSON 节点 { 4 keys }"
        );
    }

    #[test]
    fn json_tape_primitive_copy_value_unquotes_strings_and_preserves_scalars() {
        let tape = JsonTape::parse(Arc::from(
            r#"{"str":"hello \"world\"","num":42.50,"flag":true,"nil":null}"#,
        ))
        .expect("valid json");
        assert_eq!(tape.primitive_copy_value(1), "hello \"world\"");
        assert_eq!(tape.primitive_copy_value(2), "42.50");
        assert_eq!(tape.primitive_copy_value(3), "true");
        assert_eq!(tape.primitive_copy_value(4), "null");
    }
}
