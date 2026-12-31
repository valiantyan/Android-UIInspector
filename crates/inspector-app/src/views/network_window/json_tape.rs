//! Zero-copy 24B `JsonTapeNode` + 8B `VisibleTapeRow` single-pass RFC 8259 parser.
//!
//! Eliminates `serde_json::Value` DOM bloat (72–80B/node under `preserve_order`), recursive stack
//! overflows, and per-row `String` allocations while preserving exact key order, 64-bit integer
//! precision, trailing decimal zeros, RFC 8259 validation, and O(1) collapsed-subtree skipping.

use std::sync::Arc;

pub use super::json_tape_view::{
    MAX_JSON_STRING_DISPLAY_CHARS, format_json_string_display, split_plain_line_ranges,
    unescape_json_string_literal,
};

/// Maximum JSON container nesting depth accepted by the explicit-stack scanner.
pub const MAX_JSON_DEPTH: usize = 512;

const INLINE_STACK_CAP: usize = 64;
const CHILD_COUNT_MASK: u32 = (1 << 27) - 1;
const KIND_SHIFT: u32 = 27;
const KIND_MASK: u32 = 0b111;
const FLAG_VAL_ESCAPED: u32 = 1 << 30;
const FLAG_TRAILING_COMMA: u32 = 1 << 31;
const ROW_FLAG_TRAILING_COMMA: u8 = 1 << 0;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonNodeKind {
    Null = 0,
    False = 1,
    True = 2,
    Number = 3,
    String = 4,
    Object = 5,
    Array = 6,
}

impl JsonNodeKind {
    #[inline]
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Null,
            1 => Self::False,
            2 => Self::True,
            3 => Self::Number,
            4 => Self::String,
            5 => Self::Object,
            _ => Self::Array,
        }
    }
}

/// Compact 24-byte tape node referencing raw UTF-8 byte spans inside `JsonTape.raw`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonTapeNode {
    pub val_start: u32,
    pub val_end: u32,
    pub key_start: u32,
    pub key_end: u32,
    /// Pre-order index of the first node strictly after this node's entire subtree, enabling
    /// O(1) collapsed-subtree skipping during visible-row flattening.
    pub next_or_end: u32,
    /// Packed metadata:
    /// - bits  0..27: direct `child_count` (0 for scalars)
    /// - bits 27..30: `JsonNodeKind` discriminant (0..=6)
    /// - bit  30:     `FLAG_VAL_ESCAPED` (string literal contains `\`)
    /// - bit  31:     `FLAG_TRAILING_COMMA` (followed by another sibling in parent container)
    meta: u32,
}

const _: () = assert!(std::mem::size_of::<JsonTapeNode>() == 24);

impl JsonTapeNode {
    #[inline]
    fn new(
        kind: JsonNodeKind,
        key_start: u32,
        key_end: u32,
        val_start: u32,
        val_end: u32,
        next_or_end: u32,
        val_escaped: bool,
    ) -> Self {
        let mut meta = ((kind as u32) & KIND_MASK) << KIND_SHIFT;
        if val_escaped {
            meta |= FLAG_VAL_ESCAPED;
        }
        Self {
            val_start,
            val_end,
            key_start,
            key_end,
            next_or_end,
            meta,
        }
    }

    #[inline]
    pub fn kind(self) -> JsonNodeKind {
        JsonNodeKind::from_u8(((self.meta >> KIND_SHIFT) & KIND_MASK) as u8)
    }

    #[inline]
    pub fn child_count(self) -> u32 {
        self.meta & CHILD_COUNT_MASK
    }

    #[inline]
    pub fn val_is_escaped(self) -> bool {
        (self.meta & FLAG_VAL_ESCAPED) != 0
    }

    #[inline]
    pub fn trailing_comma(self) -> bool {
        (self.meta & FLAG_TRAILING_COMMA) != 0
    }

    #[inline]
    pub fn is_container(self) -> bool {
        matches!(self.kind(), JsonNodeKind::Object | JsonNodeKind::Array)
    }

    #[inline]
    pub fn is_non_empty_container(self) -> bool {
        self.is_container() && self.child_count() > 0
    }

    #[inline]
    pub fn has_key(self) -> bool {
        self.key_end > self.key_start
    }

    /// Returns the raw RFC 8259 quoted object key literal (`"key"`) directly from `raw`.
    #[inline]
    pub fn key_literal(self, raw: &str) -> Option<&str> {
        self.has_key()
            .then(|| &raw[self.key_start as usize..self.key_end as usize])
    }

    /// Returns the raw RFC 8259 value slice directly from `raw` (exact digits/quotes/delims).
    #[inline]
    pub fn value_raw(self, raw: &str) -> &str {
        &raw[self.val_start as usize..self.val_end as usize]
    }

    #[inline]
    fn set_container_close(&mut self, val_end: u32, next_or_end: u32, child_count: u32) {
        self.val_end = val_end;
        self.next_or_end = next_or_end;
        self.meta = (self.meta & !CHILD_COUNT_MASK) | (child_count & CHILD_COUNT_MASK);
    }

    #[inline]
    fn set_trailing_comma(&mut self) {
        self.meta |= FLAG_TRAILING_COMMA;
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibleRowKind {
    CollapsedContainer = 0,
    OpenContainer = 1,
    CloseContainer = 2,
    EmptyContainer = 3,
    Primitive = 4,
}

/// Compact 8-byte visible row descriptor indexing into `JsonTape.nodes`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleTapeRow {
    pub node_idx: u32,
    pub depth: u16,
    pub kind: VisibleRowKind,
    pub flags: u8,
}

const _: () = assert!(std::mem::size_of::<VisibleTapeRow>() == 8);

impl VisibleTapeRow {
    #[inline]
    pub fn new(node_idx: u32, depth: u16, kind: VisibleRowKind, trailing_comma: bool) -> Self {
        Self {
            node_idx,
            depth,
            kind,
            flags: if trailing_comma {
                ROW_FLAG_TRAILING_COMMA
            } else {
                0
            },
        }
    }

    #[inline]
    pub fn trailing_comma(self) -> bool {
        (self.flags & ROW_FLAG_TRAILING_COMMA) != 0
    }
}

/// Zero-heap-allocation small stack up to `INLINE_STACK_CAP` (64 levels) with automatic Vec spill.
pub(super) struct SmallStack<T: Copy> {
    inline: [T; INLINE_STACK_CAP],
    inline_len: usize,
    spill: Vec<T>,
}

impl<T: Copy> SmallStack<T> {
    #[inline(always)]
    pub(super) fn new(zero: T) -> Self {
        Self {
            inline: [zero; INLINE_STACK_CAP],
            inline_len: 0,
            spill: Vec::new(),
        }
    }

    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.inline_len + self.spill.len()
    }

    #[inline(always)]
    pub(super) fn push(&mut self, value: T) {
        if self.inline_len < INLINE_STACK_CAP {
            self.inline[self.inline_len] = value;
            self.inline_len += 1;
        } else {
            self.spill.push(value);
        }
    }

    #[inline(always)]
    pub(super) fn pop(&mut self) -> Option<T> {
        if self.spill.is_empty() {
            if self.inline_len > 0 {
                self.inline_len -= 1;
                Some(self.inline[self.inline_len])
            } else {
                None
            }
        } else {
            self.spill.pop()
        }
    }

    #[inline(always)]
    pub(super) fn last(&self) -> Option<&T> {
        if self.spill.is_empty() {
            if self.inline_len > 0 {
                Some(&self.inline[self.inline_len - 1])
            } else {
                None
            }
        } else {
            self.spill.last()
        }
    }
}

/// Zero-copy parsed JSON tape backed by shared `Arc<str>` raw response text and a contiguous
/// `Vec<JsonTapeNode>` (24 bytes per node).
#[derive(Debug, Clone)]
pub struct JsonTape {
    raw: Arc<str>,
    nodes: Vec<JsonTapeNode>,
}

impl JsonTape {
    /// Parses a top-level RFC 8259 JSON Object (`{...}`) or Array (`[...]`) into a contiguous
    /// 24B-per-node tape in a single byte pass with an explicit stack (zero recursion) and
    /// stratified capacity estimation (`<= 2` heap allocations on 2 MiB payloads).
    ///
    /// Returns `None` on non-container JSON, malformed syntax, trailing garbage, invalid escapes,
    /// lone UTF-16 surrogates, or nesting beyond `MAX_JSON_DEPTH`.
    pub fn parse(raw: Arc<str>) -> Option<Self> {
        let bytes = raw.as_bytes();
        let len = bytes.len();
        if len > u32::MAX as usize {
            return None;
        }
        let mut i = skip_ws(bytes, 0);
        if i >= len {
            return None;
        }
        let (mut cur_is_obj, root_kind) = match bytes[i] {
            b'{' => (true, JsonNodeKind::Object),
            b'[' => (false, JsonNodeKind::Array),
            _ => return None,
        };

        let est_cap = estimate_node_capacity(bytes);
        let mut nodes = Vec::with_capacity(est_cap);
        nodes.push(JsonTapeNode::new(root_kind, 0, 0, i as u32, 0, 0, false));

        #[derive(Clone, Copy)]
        struct OpenFrame {
            node_idx: u32,
            last_child_idx: u32,
            child_count: u32,
            is_object: bool,
        }
        let mut stack = SmallStack::new(OpenFrame {
            node_idx: 0,
            last_child_idx: 0,
            child_count: 0,
            is_object: false,
        });
        let mut cur_node_idx: u32 = 0;
        let mut cur_child_count: u32 = 0;

        i += 1;
        i = skip_ws(bytes, i);
        if i >= len {
            return None;
        }
        if (cur_is_obj && bytes[i] == b'}') || (!cur_is_obj && bytes[i] == b']') {
            nodes[0].set_container_close((i + 1) as u32, 1, 0);
            i = skip_ws(bytes, i + 1);
            return if i == len {
                Some(Self { raw, nodes })
            } else {
                None
            };
        }

        'parse: loop {
            let (key_start, key_end) = if cur_is_obj {
                if bytes[i] != b'"' {
                    return None;
                }
                let (k_end, _) = scan_json_string(bytes, i)?;
                let ks = i as u32;
                let ke = k_end as u32;
                i = skip_ws(bytes, k_end);
                if i >= len || bytes[i] != b':' {
                    return None;
                }
                i = skip_ws(bytes, i + 1);
                if i >= len {
                    return None;
                }
                (ks, ke)
            } else {
                (0u32, 0u32)
            };

            let node_idx = nodes.len() as u32;
            if cur_child_count >= CHILD_COUNT_MASK {
                return None;
            }
            cur_child_count += 1;
            let mut cur_last_child = node_idx;

            match bytes[i] {
                b'"' => {
                    let (end, escaped) = scan_json_string(bytes, i)?;
                    nodes.push(JsonTapeNode::new(
                        JsonNodeKind::String,
                        key_start,
                        key_end,
                        i as u32,
                        end as u32,
                        node_idx + 1,
                        escaped,
                    ));
                    i = end;
                }
                b'-' | b'0'..=b'9' => {
                    let end = scan_json_number(bytes, i)?;
                    nodes.push(JsonTapeNode::new(
                        JsonNodeKind::Number,
                        key_start,
                        key_end,
                        i as u32,
                        end as u32,
                        node_idx + 1,
                        false,
                    ));
                    i = end;
                }
                b'{' => {
                    let open_pos = i as u32;
                    let after_open = skip_ws(bytes, i + 1);
                    if after_open >= len {
                        return None;
                    }
                    if bytes[after_open] == b'}' {
                        let mut node = JsonTapeNode::new(
                            JsonNodeKind::Object,
                            key_start,
                            key_end,
                            open_pos,
                            (after_open + 1) as u32,
                            node_idx + 1,
                            false,
                        );
                        node.set_container_close((after_open + 1) as u32, node_idx + 1, 0);
                        nodes.push(node);
                        i = after_open + 1;
                    } else {
                        if stack.len() + 1 >= MAX_JSON_DEPTH {
                            return None;
                        }
                        nodes.push(JsonTapeNode::new(
                            JsonNodeKind::Object,
                            key_start,
                            key_end,
                            open_pos,
                            0,
                            0,
                            false,
                        ));
                        stack.push(OpenFrame {
                            node_idx: cur_node_idx,
                            last_child_idx: cur_last_child,
                            child_count: cur_child_count,
                            is_object: cur_is_obj,
                        });
                        cur_node_idx = node_idx;
                        cur_child_count = 0;
                        cur_is_obj = true;
                        i = after_open;
                        continue 'parse;
                    }
                }
                b'[' => {
                    let open_pos = i as u32;
                    let after_open = skip_ws(bytes, i + 1);
                    if after_open >= len {
                        return None;
                    }
                    if bytes[after_open] == b']' {
                        let mut node = JsonTapeNode::new(
                            JsonNodeKind::Array,
                            key_start,
                            key_end,
                            open_pos,
                            (after_open + 1) as u32,
                            node_idx + 1,
                            false,
                        );
                        node.set_container_close((after_open + 1) as u32, node_idx + 1, 0);
                        nodes.push(node);
                        i = after_open + 1;
                    } else {
                        if stack.len() + 1 >= MAX_JSON_DEPTH {
                            return None;
                        }
                        nodes.push(JsonTapeNode::new(
                            JsonNodeKind::Array,
                            key_start,
                            key_end,
                            open_pos,
                            0,
                            0,
                            false,
                        ));
                        stack.push(OpenFrame {
                            node_idx: cur_node_idx,
                            last_child_idx: cur_last_child,
                            child_count: cur_child_count,
                            is_object: cur_is_obj,
                        });
                        cur_node_idx = node_idx;
                        cur_child_count = 0;
                        cur_is_obj = false;
                        i = after_open;
                        continue 'parse;
                    }
                }
                b't' => {
                    if i + 4 > len || &bytes[i..i + 4] != b"true" {
                        return None;
                    }
                    nodes.push(JsonTapeNode::new(
                        JsonNodeKind::True,
                        key_start,
                        key_end,
                        i as u32,
                        (i + 4) as u32,
                        node_idx + 1,
                        false,
                    ));
                    i += 4;
                }
                b'f' => {
                    if i + 5 > len || &bytes[i..i + 5] != b"false" {
                        return None;
                    }
                    nodes.push(JsonTapeNode::new(
                        JsonNodeKind::False,
                        key_start,
                        key_end,
                        i as u32,
                        (i + 5) as u32,
                        node_idx + 1,
                        false,
                    ));
                    i += 5;
                }
                b'n' => {
                    if i + 4 > len || &bytes[i..i + 4] != b"null" {
                        return None;
                    }
                    nodes.push(JsonTapeNode::new(
                        JsonNodeKind::Null,
                        key_start,
                        key_end,
                        i as u32,
                        (i + 4) as u32,
                        node_idx + 1,
                        false,
                    ));
                    i += 4;
                }
                _ => return None,
            }

            loop {
                i = skip_ws(bytes, i);
                if i >= len {
                    return None;
                }
                let sep = bytes[i];
                if sep == b',' {
                    nodes[cur_last_child as usize].set_trailing_comma();
                    i = skip_ws(bytes, i + 1);
                    if i >= len {
                        return None;
                    }
                    continue 'parse;
                }
                if (cur_is_obj && sep == b'}') || (!cur_is_obj && sep == b']') {
                    let end_idx = nodes.len() as u32;
                    nodes[cur_node_idx as usize].set_container_close(
                        (i + 1) as u32,
                        end_idx,
                        cur_child_count,
                    );
                    i += 1;
                    if let Some(parent) = stack.pop() {
                        cur_node_idx = parent.node_idx;
                        cur_last_child = parent.last_child_idx;
                        cur_child_count = parent.child_count;
                        cur_is_obj = parent.is_object;
                        continue;
                    }
                    break 'parse;
                }
                return None;
            }
        }

        i = skip_ws(bytes, i);
        if i == len {
            Some(Self { raw, nodes })
        } else {
            None
        }
    }

    #[inline]
    pub fn raw(&self) -> &Arc<str> {
        &self.raw
    }

    #[inline]
    pub fn raw_str(&self) -> &str {
        &self.raw
    }

    #[inline]
    pub fn nodes(&self) -> &[JsonTapeNode] {
        &self.nodes
    }

    #[inline]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
}

#[inline(always)]
fn skip_ws(bytes: &[u8], i: usize) -> usize {
    if i < bytes.len() && bytes[i] > b' ' {
        return i;
    }
    skip_ws_slow(bytes, i)
}

#[cold]
fn skip_ws_slow(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

/// Stratified 4-midpoint node-count upper-bound estimator using the exact JSON invariant
/// `nodes <= 1 + count('{') + count('[') + count(',')`. Scans <= 4 KiB in O(1) time so
/// 2 MiB payloads allocate `Vec<JsonTapeNode>` once without reallocating or wasting memory.
fn estimate_node_capacity(bytes: &[u8]) -> usize {
    const SAMPLE_WIN: usize = 1024;
    const FULL_SCAN_THRESHOLD: usize = SAMPLE_WIN * 4;
    let max_possible = bytes.len() / 2 + 2;

    if bytes.len() <= FULL_SCAN_THRESHOLD {
        let mut count = 1usize;
        for &b in bytes {
            if matches!(b, b'{' | b'[' | b',') {
                count += 1;
            }
        }
        return count.min(max_possible).max(1);
    }

    let len = bytes.len();
    let mut sampled_delims = 0usize;
    let mut sampled_bytes = 0usize;
    for q in 0..4usize {
        let center = (len * (2 * q + 1)) / 8;
        let start = center.saturating_sub(SAMPLE_WIN / 2);
        let end = (start + SAMPLE_WIN).min(len);
        sampled_bytes += end - start;
        for &b in &bytes[start..end] {
            if matches!(b, b'{' | b'[' | b',') {
                sampled_delims += 1;
            }
        }
    }

    let extrapolated =
        ((sampled_delims as u128 * len as u128) / sampled_bytes.max(1) as u128) as usize;
    let with_margin = extrapolated
        .saturating_add(extrapolated / 64)
        .saturating_add(32);
    with_margin.clamp(16, max_possible)
}

#[inline]
pub(super) fn parse_hex4(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 4 {
        return None;
    }
    let mut val = 0u16;
    for &b in &bytes[..4] {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u16,
            b'a'..=b'f' => (b - b'a' + 10) as u16,
            b'A'..=b'F' => (b - b'A' + 10) as u16,
            _ => return None,
        };
        val = (val << 4) | digit;
    }
    Some(val)
}

/// Fast SWAR + byte RFC 8259 string scanner: scans 8 bytes per step for normal unescaped runs
/// (100% safe Rust), dropping to byte inspection on `"`, `\`, or `< 0x20`.
#[inline(always)]
fn scan_json_string(bytes: &[u8], start: usize) -> Option<(usize, bool)> {
    const LO_01: u64 = 0x0101_0101_0101_0101;
    const HI_80: u64 = 0x8080_8080_8080_8080;
    const LO_20: u64 = 0x2020_2020_2020_2020;
    const QUOTES: u64 = 0x2222_2222_2222_2222;
    const SLASHES: u64 = 0x5C5C_5C5C_5C5C_5C5C;

    let len = bytes.len();
    let mut i = start + 1;
    let mut escaped = false;
    loop {
        while i + 8 <= len {
            let chunk: [u8; 8] = bytes[i..i + 8].try_into().unwrap();
            let w = u64::from_ne_bytes(chunk);
            let has_ctrl = w.wrapping_sub(LO_20) & !w & HI_80;
            let q = w ^ QUOTES;
            let has_quote = q.wrapping_sub(LO_01) & !q & HI_80;
            let bs = w ^ SLASHES;
            let has_slash = bs.wrapping_sub(LO_01) & !bs & HI_80;
            let hit = has_ctrl | has_quote | has_slash;
            if hit == 0 {
                i += 8;
                continue;
            }
            #[cfg(target_endian = "little")]
            {
                i += (hit.trailing_zeros() >> 3) as usize;
            }
            break;
        }
        while i < len {
            let b = bytes[i];
            if b == b'"' {
                return Some((i + 1, escaped));
            }
            if b == b'\\' {
                escaped = true;
                i = scan_json_escape(bytes, i + 1)?;
                break;
            }
            if b < 0x20 {
                return None;
            }
            i += 1;
        }
        if i >= len {
            return None;
        }
    }
}

#[cold]
fn scan_json_escape(bytes: &[u8], i: usize) -> Option<usize> {
    let esc = *bytes.get(i)?;
    match esc {
        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => Some(i + 1),
        b'u' => {
            let hex = bytes.get(i + 1..i + 5)?;
            let unit = parse_hex4(hex)?;
            let next = i + 5;
            if (0xD800..=0xDBFF).contains(&unit) {
                if bytes.get(next..next + 2) != Some(b"\\u") {
                    return None;
                }
                let low_hex = bytes.get(next + 2..next + 6)?;
                let low = parse_hex4(low_hex)?;
                if !(0xDC00..=0xDFFF).contains(&low) {
                    return None;
                }
                Some(next + 6)
            } else if (0xDC00..=0xDFFF).contains(&unit) {
                None
            } else {
                Some(next)
            }
        }
        _ => None,
    }
}

#[inline(always)]
fn scan_json_number(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut i = start;
    if i < len && bytes[i] == b'-' {
        i += 1;
    }
    if i >= len {
        return None;
    }
    match bytes[i] {
        b'0' => {
            i += 1;
            if i < len && bytes[i].is_ascii_digit() {
                return None;
            }
        }
        b'1'..=b'9' => {
            i += 1;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        _ => return None,
    }
    if i < len && bytes[i] == b'.' {
        i += 1;
        if i >= len || !bytes[i].is_ascii_digit() {
            return None;
        }
        i += 1;
        while i < len && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < len && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < len && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        if i >= len || !bytes[i].is_ascii_digit() {
            return None;
        }
        i += 1;
        while i < len && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    Some(i)
}
