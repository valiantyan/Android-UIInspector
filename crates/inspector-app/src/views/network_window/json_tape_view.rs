//! Visible-row projection (`VisibleTapeRow`), streaming indented pretty-printing, string
//! unescaping, and zero-`String` plain-text line-range indexing over `JsonTape`.

use super::json_tape::{
    JsonNodeKind, JsonTape, JsonTapeNode, SmallStack, VisibleRowKind, VisibleTapeRow, parse_hex4,
};
use std::borrow::Cow;
use std::collections::HashSet;

/// Display cap for a single JSON string literal row so huge base64 values never stall text shaping.
pub const MAX_JSON_STRING_DISPLAY_CHARS: usize = 4_096;

impl JsonTape {
    /// Collects up to `max_nodes` non-empty container node indices in DFS pre-order ("全部展开").
    pub fn collect_expandable_nodes(&self, max_nodes: usize) -> HashSet<u32> {
        let nodes = self.nodes();
        let mut out = HashSet::with_capacity(max_nodes.min(nodes.len()).min(256));
        for (idx, node) in nodes.iter().enumerate() {
            if node.is_non_empty_container() {
                out.insert(idx as u32);
                if out.len() >= max_nodes {
                    break;
                }
            }
        }
        out
    }

    /// Iteratively builds 8-byte `VisibleTapeRow`s using O(1) `next_or_end` collapsed-subtree skips,
    /// returning `(rows, truncated, widest_row_idx)` in a single pass with zero recursion and zero
    /// `String` allocations.
    pub fn build_visible_rows(
        &self,
        expanded: &HashSet<u32>,
        max_rows: usize,
    ) -> (Vec<VisibleTapeRow>, bool, usize) {
        #[derive(Clone, Copy)]
        struct OpenEntry {
            node_idx: u32,
            end_idx: u32,
        }

        let nodes = self.nodes();
        let est = if expanded.is_empty() || nodes.is_empty() {
            1
        } else if expanded.contains(&0) && nodes[0].is_container() {
            (nodes[0].child_count() as usize)
                .saturating_add(2)
                .min(max_rows)
        } else {
            nodes.len().min(max_rows).min(256)
        };
        let mut rows = Vec::with_capacity(est);
        let mut open_stack = SmallStack::new(OpenEntry {
            node_idx: 0,
            end_idx: 0,
        });
        let mut widest_idx = 0usize;
        let mut widest_score = 0usize;
        let mut idx = 0usize;

        while idx < nodes.len() {
            while let Some(&top) = open_stack.last() {
                if top.end_idx as usize != idx {
                    break;
                }
                open_stack.pop();
                if rows.len() >= max_rows {
                    return (rows, true, widest_idx);
                }
                let depth = open_stack.len() as u16;
                let open_node = nodes[top.node_idx as usize];
                let row = VisibleTapeRow::new(
                    top.node_idx,
                    depth,
                    VisibleRowKind::CloseContainer,
                    open_node.trailing_comma(),
                );
                track_widest(
                    &mut widest_idx,
                    &mut widest_score,
                    rows.len(),
                    row,
                    open_node,
                );
                rows.push(row);
            }

            if rows.len() >= max_rows {
                return (rows, true, widest_idx);
            }

            let node = nodes[idx];
            let depth = open_stack.len() as u16;
            if node.is_container() {
                if node.child_count() == 0 {
                    let row = VisibleTapeRow::new(
                        idx as u32,
                        depth,
                        VisibleRowKind::EmptyContainer,
                        node.trailing_comma(),
                    );
                    track_widest(&mut widest_idx, &mut widest_score, rows.len(), row, node);
                    rows.push(row);
                    idx = node.next_or_end as usize;
                } else if !expanded.contains(&(idx as u32)) {
                    let row = VisibleTapeRow::new(
                        idx as u32,
                        depth,
                        VisibleRowKind::CollapsedContainer,
                        node.trailing_comma(),
                    );
                    track_widest(&mut widest_idx, &mut widest_score, rows.len(), row, node);
                    rows.push(row);
                    idx = node.next_or_end as usize;
                } else {
                    let row = VisibleTapeRow::new(
                        idx as u32,
                        depth,
                        VisibleRowKind::OpenContainer,
                        false,
                    );
                    track_widest(&mut widest_idx, &mut widest_score, rows.len(), row, node);
                    rows.push(row);
                    open_stack.push(OpenEntry {
                        node_idx: idx as u32,
                        end_idx: node.next_or_end,
                    });
                    idx += 1;
                }
            } else {
                let row = VisibleTapeRow::new(
                    idx as u32,
                    depth,
                    VisibleRowKind::Primitive,
                    node.trailing_comma(),
                );
                track_widest(&mut widest_idx, &mut widest_score, rows.len(), row, node);
                rows.push(row);
                idx = node.next_or_end as usize;
            }
        }

        while let Some(top) = open_stack.pop() {
            if rows.len() >= max_rows {
                return (rows, true, widest_idx);
            }
            let depth = open_stack.len() as u16;
            let open_node = nodes[top.node_idx as usize];
            let row = VisibleTapeRow::new(
                top.node_idx,
                depth,
                VisibleRowKind::CloseContainer,
                open_node.trailing_comma(),
            );
            track_widest(
                &mut widest_idx,
                &mut widest_score,
                rows.len(),
                row,
                open_node,
            );
            rows.push(row);
        }

        (rows, false, widest_idx)
    }

    /// Returns the unescaped copyable value for a primitive leaf node (zero-parse fast path when
    /// strings contain no escape sequences; exact raw text for numbers/booleans/null).
    pub fn primitive_copy_value(&self, node_idx: u32) -> String {
        let node = self.nodes()[node_idx as usize];
        let raw_val = node.value_raw(self.raw_str());
        match node.kind() {
            JsonNodeKind::Null => "null".to_string(),
            JsonNodeKind::True => "true".to_string(),
            JsonNodeKind::False => "false".to_string(),
            JsonNodeKind::Number => raw_val.to_string(),
            JsonNodeKind::String => {
                if !node.val_is_escaped() {
                    raw_val
                        .get(1..raw_val.len().saturating_sub(1))
                        .unwrap_or(raw_val)
                        .to_string()
                } else {
                    unescape_json_string_literal(raw_val)
                }
            }
            JsonNodeKind::Object | JsonNodeKind::Array => raw_val.to_string(),
        }
    }

    /// Streams 2-space pretty-printed JSON by linearly walking the already-parsed tape without
    /// re-parsing JSON or building a DOM, preserving exact key order, 64-bit integers, and
    /// trailing decimal zeros.
    pub fn format_pretty(&self) -> String {
        let cap = self
            .raw_str()
            .len()
            .saturating_add(self.node_count() * 4)
            .saturating_add(16);
        let mut out = String::with_capacity(cap);
        self.format_pretty_into(&mut out);
        out
    }

    pub fn format_pretty_into(&self, out: &mut String) {
        #[derive(Clone, Copy)]
        struct CloseFrame {
            end_idx: u32,
            close_ch: u8,
            trailing_comma: bool,
        }

        let raw = self.raw_str();
        let mut open_stack = SmallStack::new(CloseFrame {
            end_idx: 0,
            close_ch: b'}',
            trailing_comma: false,
        });

        for (idx, &node) in self.nodes().iter().enumerate() {
            while let Some(&top) = open_stack.last() {
                if top.end_idx as usize != idx {
                    break;
                }
                open_stack.pop();
                push_newline_indent(out, open_stack.len());
                out.push(top.close_ch as char);
                if top.trailing_comma {
                    out.push(',');
                }
            }

            if idx > 0 {
                push_newline_indent(out, open_stack.len());
            }
            if let Some(key_lit) = node.key_literal(raw) {
                out.push_str(key_lit);
                out.push_str(": ");
            }
            match node.kind() {
                JsonNodeKind::Object => {
                    if node.child_count() == 0 {
                        out.push_str("{}");
                        if node.trailing_comma() {
                            out.push(',');
                        }
                    } else {
                        out.push('{');
                        open_stack.push(CloseFrame {
                            end_idx: node.next_or_end,
                            close_ch: b'}',
                            trailing_comma: node.trailing_comma(),
                        });
                    }
                }
                JsonNodeKind::Array => {
                    if node.child_count() == 0 {
                        out.push_str("[]");
                        if node.trailing_comma() {
                            out.push(',');
                        }
                    } else {
                        out.push('[');
                        open_stack.push(CloseFrame {
                            end_idx: node.next_or_end,
                            close_ch: b']',
                            trailing_comma: node.trailing_comma(),
                        });
                    }
                }
                JsonNodeKind::Null
                | JsonNodeKind::False
                | JsonNodeKind::True
                | JsonNodeKind::Number
                | JsonNodeKind::String => {
                    out.push_str(node.value_raw(raw));
                    if node.trailing_comma() {
                        out.push(',');
                    }
                }
            }
        }

        while let Some(top) = open_stack.pop() {
            push_newline_indent(out, open_stack.len());
            out.push(top.close_ch as char);
            if top.trailing_comma {
                out.push(',');
            }
        }
    }
}

#[inline]
fn push_newline_indent(out: &mut String, depth: usize) {
    const SPACES: &str = "                                                                ";
    out.push('\n');
    let mut rem = depth * 2;
    while rem > 0 {
        let take = rem.min(SPACES.len());
        out.push_str(&SPACES[..take]);
        rem -= take;
    }
}

#[inline]
fn track_widest(
    widest_idx: &mut usize,
    widest_score: &mut usize,
    row_idx: usize,
    row: VisibleTapeRow,
    node: JsonTapeNode,
) {
    let key_len = if node.has_key() {
        (node.key_end - node.key_start) as usize + 2
    } else {
        0
    };
    let val_len = match row.kind {
        VisibleRowKind::CollapsedContainer => 16,
        VisibleRowKind::OpenContainer
        | VisibleRowKind::CloseContainer
        | VisibleRowKind::EmptyContainer => 3,
        VisibleRowKind::Primitive => {
            ((node.val_end - node.val_start) as usize).min(MAX_JSON_STRING_DISPLAY_CHARS)
        }
    };
    let score = (row.depth as usize) * 2 + key_len + val_len + 4;
    if score > *widest_score {
        *widest_score = score;
        *widest_idx = row_idx;
    }
}

/// Unescapes an RFC 8259 JSON string literal (including outer quotes) into its decoded UTF-8 text.
pub fn unescape_json_string_literal(raw_literal: &str) -> String {
    let inner = raw_literal
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw_literal);
    if !inner.as_bytes().contains(&b'\\') {
        return inner.to_string();
    }

    let bytes = inner.as_bytes();
    let mut out = String::with_capacity(inner.len());
    let mut run_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            i += 1;
            continue;
        }
        if i > run_start {
            out.push_str(&inner[run_start..i]);
        }
        i += 1;
        if i >= bytes.len() {
            out.push('\\');
            run_start = i;
            break;
        }
        match bytes[i] {
            b'"' => {
                out.push('"');
                i += 1;
            }
            b'\\' => {
                out.push('\\');
                i += 1;
            }
            b'/' => {
                out.push('/');
                i += 1;
            }
            b'b' => {
                out.push('\u{0008}');
                i += 1;
            }
            b'f' => {
                out.push('\u{000C}');
                i += 1;
            }
            b'n' => {
                out.push('\n');
                i += 1;
            }
            b'r' => {
                out.push('\r');
                i += 1;
            }
            b't' => {
                out.push('\t');
                i += 1;
            }
            b'u' => {
                if let Some(hex) = bytes.get(i + 1..i + 5)
                    && let Some(unit) = parse_hex4(hex)
                {
                    i += 5;
                    if (0xD800..=0xDBFF).contains(&unit)
                        && bytes.get(i..i + 2) == Some(b"\\u")
                        && let Some(low_hex) = bytes.get(i + 2..i + 6)
                        && let Some(low) = parse_hex4(low_hex)
                        && (0xDC00..=0xDFFF).contains(&low)
                    {
                        i += 6;
                        let cp = 0x10000 + (((unit as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                        }
                    } else if let Some(ch) = char::from_u32(unit as u32) {
                        out.push(ch);
                    }
                } else {
                    out.push('u');
                    i += 1;
                }
            }
            other => {
                out.push(other as char);
                i += 1;
            }
        }
        run_start = i;
    }
    if run_start < inner.len() {
        out.push_str(&inner[run_start..]);
    }
    out
}

/// Formats a raw JSON string literal for single-row display without allocating on normal strings.
pub fn format_json_string_display(literal: &str) -> Cow<'_, str> {
    if literal.len() <= MAX_JSON_STRING_DISPLAY_CHARS {
        return Cow::Borrowed(literal);
    }
    let mut iter = literal.char_indices();
    if let Some((cut_byte, _)) = iter.nth(MAX_JSON_STRING_DISPLAY_CHARS) {
        let total_chars = MAX_JSON_STRING_DISPLAY_CHARS + 1 + iter.count();
        Cow::Owned(format!(
            "{}… (共 {total_chars} 字符，点击「复制结果」获取完整内容)",
            &literal[..cut_byte]
        ))
    } else {
        Cow::Borrowed(literal)
    }
}

/// Zero-`String` plain-text line indexer: stores compact `(start, end)` byte offsets into `text`,
/// preserving `\r\n` stripping, UTF-8-safe soft-wrapping at `wrap_chars`, and `max_lines` caps.
pub fn split_plain_line_ranges(
    text: &str,
    max_lines: usize,
    wrap_chars: usize,
) -> (Vec<(u32, u32)>, bool, usize) {
    let wrap_limit = wrap_chars.max(32);
    let max_lines = max_lines.max(1);
    let capped_len = if text.len() > u32::MAX as usize {
        let mut idx = u32::MAX as usize;
        while idx > 0 && !text.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    } else {
        text.len()
    };
    let text = &text[..capped_len];
    let bytes = text.as_bytes();

    let est = (bytes.len() / wrap_limit + 16).min(max_lines).max(1);
    let mut out = Vec::with_capacity(est);
    let mut truncated = false;
    let mut widest_idx = 0usize;
    let mut widest_len = 0usize;

    let mut line_start = 0usize;
    'outer: loop {
        let nl_pos = bytes[line_start..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|rel| line_start + rel);
        let raw_end = nl_pos.unwrap_or(bytes.len());
        let line_end = if raw_end > line_start && bytes[raw_end - 1] == b'\r' {
            raw_end - 1
        } else {
            raw_end
        };

        if line_end == line_start {
            if out.len() >= max_lines {
                truncated = true;
                break;
            }
            out.push((line_start as u32, line_start as u32));
        } else if line_end - line_start <= wrap_limit {
            if out.len() >= max_lines {
                truncated = true;
                break;
            }
            let seg_len = line_end - line_start;
            if seg_len > widest_len {
                widest_len = seg_len;
                widest_idx = out.len();
            }
            out.push((line_start as u32, line_end as u32));
        } else if text[line_start..line_end].is_ascii() {
            let mut seg_start = line_start;
            while seg_start < line_end {
                if out.len() >= max_lines {
                    truncated = true;
                    break 'outer;
                }
                let abs_end = (seg_start + wrap_limit).min(line_end);
                let seg_len = abs_end - seg_start;
                if seg_len > widest_len {
                    widest_len = seg_len;
                    widest_idx = out.len();
                }
                out.push((seg_start as u32, abs_end as u32));
                seg_start = abs_end;
            }
        } else {
            let line = &text[line_start..line_end];
            let mut seg_start = 0usize;
            let mut char_count = 0usize;
            for (byte_idx, _) in line.char_indices() {
                if char_count == wrap_limit {
                    if out.len() >= max_lines {
                        truncated = true;
                        break 'outer;
                    }
                    let abs_start = line_start + seg_start;
                    let abs_end = line_start + byte_idx;
                    let seg_len = abs_end - abs_start;
                    if seg_len > widest_len {
                        widest_len = seg_len;
                        widest_idx = out.len();
                    }
                    out.push((abs_start as u32, abs_end as u32));
                    seg_start = byte_idx;
                    char_count = 0;
                }
                char_count += 1;
            }
            if seg_start < line.len() {
                if out.len() >= max_lines {
                    truncated = true;
                    break;
                }
                let abs_start = line_start + seg_start;
                let abs_end = line_end;
                let seg_len = abs_end - abs_start;
                if seg_len > widest_len {
                    widest_len = seg_len;
                    widest_idx = out.len();
                }
                out.push((abs_start as u32, abs_end as u32));
            }
        }

        match nl_pos {
            Some(pos) => line_start = pos + 1,
            None => break,
        }
    }

    if out.is_empty() {
        out.push((0, 0));
    }
    (out, truncated, widest_idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn preserves_key_order_64bit_integers_trailing_zeros_and_scientific_numbers_losslessly() {
        let raw: Arc<str> = Arc::from(
            r#"{"z_last":1.00,"a_first":0.000,"big_i64":9007199254740993,"big_u64":18446744073709551615,"neg_i64":-9223372036854775808,"sci":1e10,"sci_neg":-2.5E-4}"#,
        );
        let tape = JsonTape::parse(raw).expect("valid json");
        let expanded = tape.collect_expandable_nodes(16);
        let (rows, truncated, _) = tape.build_visible_rows(&expanded, 100);
        assert!(!truncated);

        let keys_and_vals: Vec<(&str, &str)> = rows
            .iter()
            .filter(|r| r.kind == VisibleRowKind::Primitive)
            .map(|r| {
                let node = tape.nodes()[r.node_idx as usize];
                (
                    node.key_literal(tape.raw_str()).unwrap(),
                    node.value_raw(tape.raw_str()),
                )
            })
            .collect();
        assert_eq!(
            keys_and_vals,
            vec![
                ("\"z_last\"", "1.00"),
                ("\"a_first\"", "0.000"),
                ("\"big_i64\"", "9007199254740993"),
                ("\"big_u64\"", "18446744073709551615"),
                ("\"neg_i64\"", "-9223372036854775808"),
                ("\"sci\"", "1e10"),
                ("\"sci_neg\"", "-2.5E-4"),
            ]
        );

        let pretty = tape.format_pretty();
        assert!(pretty.contains("\"z_last\": 1.00,"));
        assert!(pretty.contains("\"a_first\": 0.000,"));
        assert!(pretty.contains("\"big_i64\": 9007199254740993,"));
        assert!(pretty.contains("\"big_u64\": 18446744073709551615,"));
        assert!(pretty.contains("\"sci\": 1e10,"));
        let z_pos = pretty.find("\"z_last\"").unwrap();
        let a_pos = pretty.find("\"a_first\"").unwrap();
        assert!(z_pos < a_pos, "exact key order must be preserved");
    }

    #[test]
    fn handles_string_escapes_surrogate_pair_emoji_empty_containers_and_leaf_copy() {
        let raw: Arc<str> = Arc::from(
            r#"{"quote":"a\"b\\c\nd\te\/f\u4e2d\uD83D\uDE00🚀","plain":"simple","empty_obj":{},"empty_arr":[],"empty_key":{"":true},"nil":null,"flag":false}"#,
        );
        let tape = JsonTape::parse(raw).expect("valid json");
        let expanded = tape.collect_expandable_nodes(64);
        let (rows, truncated, _) = tape.build_visible_rows(&expanded, 100);
        assert!(!truncated);

        let quote_row = rows
            .iter()
            .find(|r| {
                r.kind == VisibleRowKind::Primitive
                    && tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str())
                        == Some("\"quote\"")
            })
            .expect("quote row");
        assert!(tape.nodes()[quote_row.node_idx as usize].val_is_escaped());
        assert_eq!(
            tape.primitive_copy_value(quote_row.node_idx),
            "a\"b\\c\nd\te/f中😀🚀"
        );

        let plain_row = rows
            .iter()
            .find(|r| {
                r.kind == VisibleRowKind::Primitive
                    && tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str())
                        == Some("\"plain\"")
            })
            .expect("plain row");
        assert!(!tape.nodes()[plain_row.node_idx as usize].val_is_escaped());
        assert_eq!(tape.primitive_copy_value(plain_row.node_idx), "simple");

        assert!(rows.iter().any(|r| {
            r.kind == VisibleRowKind::EmptyContainer
                && tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str())
                    == Some("\"empty_obj\"")
        }));
        assert!(rows.iter().any(|r| {
            r.kind == VisibleRowKind::EmptyContainer
                && tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str())
                    == Some("\"empty_arr\"")
        }));
        assert!(rows.iter().any(|r| {
            r.kind == VisibleRowKind::Primitive
                && tape.nodes()[r.node_idx as usize].key_literal(tape.raw_str()) == Some("\"\"")
                && tape.primitive_copy_value(r.node_idx) == "true"
        }));
    }

    #[test]
    fn handles_deep_128_level_nesting_without_stack_overflow_and_collapses_in_o1() {
        let depth = 128usize;
        let mut s = String::new();
        for i in 0..depth {
            s.push_str(&format!(r#"{{"l{i}":"#));
        }
        s.push_str("42");
        for _ in 0..depth {
            s.push('}');
        }

        let tape = JsonTape::parse(Arc::from(s)).expect("128-level nested json");
        assert_eq!(tape.node_count(), depth + 1);
        assert_eq!(tape.nodes()[0].next_or_end as usize, depth + 1);

        let empty = HashSet::new();
        let (collapsed_rows, trunc, _) = tape.build_visible_rows(&empty, 1_000);
        assert!(!trunc);
        assert_eq!(collapsed_rows.len(), 1);
        assert_eq!(collapsed_rows[0].kind, VisibleRowKind::CollapsedContainer);

        let all = tape.collect_expandable_nodes(1_000);
        assert_eq!(all.len(), depth);
        let (rows, trunc_all, _) = tape.build_visible_rows(&all, 1_000);
        assert!(!trunc_all);
        assert_eq!(rows.len(), depth * 2 + 1);
        assert_eq!(rows[depth].kind, VisibleRowKind::Primitive);
        assert_eq!(rows[depth].depth as usize, depth);
        assert_eq!(tape.primitive_copy_value(rows[depth].node_idx), "42");

        let pretty = tape.format_pretty();
        assert!(pretty.contains("\"l127\": 42"));
        let reparsed = JsonTape::parse(Arc::from(pretty)).expect("reparsed 128-level pretty json");
        assert_eq!(reparsed.node_count(), depth + 1);
        assert_eq!(reparsed.primitive_copy_value(depth as u32), "42");
    }

    #[test]
    fn rejects_malformed_truncated_and_invalid_escape_json_safely() {
        for bad in [
            "",
            "   ",
            "<html>not json</html>",
            "\"bare string\"",
            "12345",
            "true",
            "null",
            "{",
            "[",
            r#"{"a":1"#,
            r#"[1,2"#,
            r#"{"a":1,}"#,
            r#"[1,2,]"#,
            r#"{"a":,}"#,
            r#"{,}"#,
            r#"[,]"#,
            r#"{"a":01}"#,
            r#"{"a":-01}"#,
            r#"{"a":+1}"#,
            r#"{"a":1.}"#,
            r#"{"a":.5}"#,
            r#"{"a":1e}"#,
            r#"{"a":1e+}"#,
            r#"{"a":"unterminated"#,
            "{\"a\":\"raw\nnewline\"}",
            "{\"a\":\"raw\ttab\"}",
            "{\"a\":\"ctrl\x00byte\"}",
            r#"{"a":"\x20"}"#,
            r#"{"a":"\u123g"}"#,
            r#"{"a":"\uD83D"}"#,
            r#"{"a":"\uD83D\u0041"}"#,
            r#"{"a":"\uDE00"}"#,
            r#"{"a":tru}"#,
            r#"{"a":fals}"#,
            r#"{"a":nul}"#,
            r#"{"a":1} trailing"#,
            r#"{"a":1}{"b":2}"#,
            r#"{1:2}"#,
            r#"{"a" 1}"#,
            r#"[1 2]"#,
            r#"{"a":]}"#,
            r#"[1}"#,
        ] {
            assert!(
                JsonTape::parse(Arc::from(bad)).is_none(),
                "expected None for malformed input: {bad:?}"
            );
        }
    }

    #[test]
    fn format_pretty_matches_serde_json_pretty_and_collapsed_skip_works_on_siblings() {
        let raw = r#"{"code":"0000","data":{"items":[{"id":"HASHTAG_102","flag":false,"empty":{},"arr":[]}],"total":1},"after":"ok"}"#;
        let tape = JsonTape::parse(Arc::from(raw)).expect("valid json");

        let serde_pretty =
            serde_json::to_string_pretty(&serde_json::from_str::<serde_json::Value>(raw).unwrap())
                .unwrap();
        assert_eq!(tape.format_pretty(), serde_pretty);

        let mut expanded = HashSet::new();
        expanded.insert(0u32);
        let (rows, trunc, _) = tape.build_visible_rows(&expanded, 100);
        assert!(!trunc);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].kind, VisibleRowKind::OpenContainer);
        assert_eq!(rows[1].kind, VisibleRowKind::Primitive);
        assert_eq!(
            tape.nodes()[rows[1].node_idx as usize].key_literal(tape.raw_str()),
            Some("\"code\"")
        );
        assert_eq!(rows[2].kind, VisibleRowKind::CollapsedContainer);
        assert_eq!(
            tape.nodes()[rows[2].node_idx as usize].key_literal(tape.raw_str()),
            Some("\"data\"")
        );
        assert!(rows[2].trailing_comma());
        assert_eq!(rows[3].kind, VisibleRowKind::Primitive);
        assert_eq!(
            tape.nodes()[rows[3].node_idx as usize].key_literal(tape.raw_str()),
            Some("\"after\"")
        );
        assert!(!rows[3].trailing_comma());
        assert_eq!(rows[4].kind, VisibleRowKind::CloseContainer);
    }

    #[test]
    fn plain_line_ranges_soft_wrap_utf8_safely_strip_crlf_and_respect_cap() {
        let cjk = "中".repeat(75);
        let (ranges, trunc, widest) = split_plain_line_ranges(&cjk, 10, 32);
        assert!(!trunc);
        assert_eq!(ranges.len(), 3);
        assert_eq!(
            &cjk[ranges[0].0 as usize..ranges[0].1 as usize],
            "中".repeat(32)
        );
        assert_eq!(
            &cjk[ranges[1].0 as usize..ranges[1].1 as usize],
            "中".repeat(32)
        );
        assert_eq!(
            &cjk[ranges[2].0 as usize..ranges[2].1 as usize],
            "中".repeat(11)
        );
        assert_eq!(widest, 0);

        let crlf = "line1\r\n\r\nline3";
        let (r2, t2, _) = split_plain_line_ranges(crlf, 10, 80);
        assert!(!t2);
        let slices: Vec<&str> = r2
            .iter()
            .map(|&(s, e)| &crlf[s as usize..e as usize])
            .collect();
        assert_eq!(slices, vec!["line1", "", "line3"]);

        let (r3, t3, _) = split_plain_line_ranges("1\n2\n3\n4\n5", 3, 80);
        assert!(t3);
        let s3: Vec<&str> = r3
            .iter()
            .map(|&(s, e)| &"1\n2\n3\n4\n5"[s as usize..e as usize])
            .collect();
        assert_eq!(s3, vec!["1", "2", "3"]);
    }
}
