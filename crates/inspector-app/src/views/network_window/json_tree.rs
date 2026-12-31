use gpui::{Pixels, Point, point, px};
use inspector_protocol::NetworkRecord;
use serde_json::Value as JsonValue;
use std::collections::HashSet;

/// Caps rendered JSON tree rows so expanding a multi-megabyte payload stays responsive on the UI thread.
pub(super) const MAX_JSON_TREE_ROWS: usize = 20_000;
/// Caps paths collected by "全部展开" so pathological payloads cannot freeze the window.
pub(super) const MAX_EXPAND_ALL_PATHS: usize = 2_000;
/// Caps non-JSON / truncated plain-text response lines rendered in the virtualized viewer.
pub(super) const MAX_PLAIN_DISPLAY_LINES: usize = 20_000;
/// Soft-wrap threshold for single plain-text lines (e.g. minified 2MB truncated JSON).
pub(super) const PLAIN_LINE_WRAP_CHARS: usize = 240;
/// Display cap for a single JSON string literal row so huge base64 values never stall text shaping.
pub(super) const MAX_JSON_STRING_DISPLAY_CHARS: usize = 4_096;
pub(super) const JSON_ROW_HEIGHT: f32 = 22.0;
pub(super) const RESP_SCROLL_MAX_H: f32 = 380.0;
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
pub(super) enum JsonPrimitive {
    Null,
    Bool(bool),
    Number(String),
    StringLiteral(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum JsonRowKind {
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
pub(super) struct JsonTreeRow {
    pub(super) path: String,
    pub(super) depth: usize,
    pub(super) key: Option<String>,
    pub(super) kind: JsonRowKind,
    pub(super) trailing_comma: bool,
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

pub(super) fn compute_response_viewport_height(total_rows: usize) -> f32 {
    ((total_rows as f32) * JSON_ROW_HEIGHT + RESP_BOX_VPAD)
        .clamp(JSON_ROW_HEIGHT + RESP_BOX_VPAD, RESP_SCROLL_MAX_H)
}

pub(super) fn find_widest_json_row(rows: &[JsonTreeRow]) -> usize {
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

pub(super) fn parse_response_json(raw: &str) -> Option<JsonValue> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<JsonValue>(trimmed).ok()
}

pub(super) fn collect_expandable_json_paths(
    value: &JsonValue,
    max_paths: usize,
) -> HashSet<String> {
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

pub(super) fn flatten_json_tree(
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

    struct ContainerSpec {
        open: &'static str,
        close: &'static str,
        empty: &'static str,
        summary: String,
        len: usize,
    }

    fn push_container<'a>(
        ctx: &mut Ctx<'_>,
        key: Option<String>,
        path: String,
        depth: usize,
        trailing_comma: bool,
        spec: ContainerSpec,
        items: impl Iterator<Item = (Option<String>, String, &'a JsonValue)>,
    ) {
        if spec.len == 0 {
            ctx.rows.push(JsonTreeRow {
                path,
                depth,
                key,
                kind: JsonRowKind::EmptyContainer { delims: spec.empty },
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
                    open_delim: spec.open,
                    close_delim: spec.close,
                    summary: spec.summary,
                },
                trailing_comma,
            });
            return;
        }
        ctx.rows.push(JsonTreeRow {
            path: path.clone(),
            depth,
            key,
            kind: JsonRowKind::OpenContainer {
                open_delim: spec.open,
            },
            trailing_comma: false,
        });
        for (idx, (child_key, child_path, child_val)) in items.enumerate() {
            if ctx.rows.len() >= ctx.max_rows {
                ctx.truncated = true;
                return;
            }
            walk(
                ctx,
                child_key,
                child_val,
                child_path,
                depth + 1,
                idx + 1 < spec.len,
            );
        }
        if ctx.rows.len() < ctx.max_rows {
            ctx.rows.push(JsonTreeRow {
                path: format!("{path}#close"),
                depth,
                key: None,
                kind: JsonRowKind::CloseContainer {
                    close_delim: spec.close,
                },
                trailing_comma,
            });
        } else {
            ctx.truncated = true;
        }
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
                let len = map.len();
                let prefix = path.clone();
                push_container(
                    ctx,
                    key,
                    path,
                    depth,
                    trailing_comma,
                    ContainerSpec {
                        open: "{",
                        close: "}",
                        empty: "{}",
                        summary: format!("{len} keys"),
                        len,
                    },
                    map.iter()
                        .map(|(k, v)| (Some(k.clone()), format!("{prefix}.{k}"), v)),
                );
            }
            JsonValue::Array(arr) => {
                let len = arr.len();
                let prefix = path.clone();
                push_container(
                    ctx,
                    key,
                    path,
                    depth,
                    trailing_comma,
                    ContainerSpec {
                        open: "[",
                        close: "]",
                        empty: "[]",
                        summary: format!("{len} items"),
                        len,
                    },
                    arr.iter()
                        .enumerate()
                        .map(|(idx, v)| (None, format!("{prefix}[{idx}]"), v)),
                );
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

/// Splits non-JSON or truncated plain-text responses into fixed-height single lines for `uniform_list`,
/// soft-wrapping ultra-long single lines (e.g. minified 2MB payloads) so text shaping stays instant.
pub(super) fn split_plain_display_lines(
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
        for (byte_idx, _) in line.char_indices() {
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

pub(super) fn format_json_string_display(literal: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{HttpHeader, NetworkState};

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
    fn json_tree_starts_all_collapsed_and_expands_node_by_node() {
        let raw =
            r#"{"code":"0000","data":{"items":[{"id":"HASHTAG_102","flag":false}],"total":1}}"#;
        let val = parse_response_json(raw).expect("valid json");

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

        expanded.insert("$".into());
        let (rows, _) = flatten_json_tree(&val, &expanded, MAX_JSON_TREE_ROWS);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1].key.as_deref(), Some("code"));
        assert_eq!(rows[2].path, "$.data");
        assert!(matches!(
            rows[2].kind,
            JsonRowKind::CollapsedContainer { .. }
        ));

        expanded.insert("$.data".into());
        let (rows, _) = flatten_json_tree(&val, &expanded, MAX_JSON_TREE_ROWS);
        assert!(rows.iter().any(|r| r.path == "$.data.items"
            && matches!(
                &r.kind,
                JsonRowKind::CollapsedContainer { summary, .. } if summary == "1 items"
            )));
        assert!(!rows.iter().any(|r| r.path == "$.data.items[0]"));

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
