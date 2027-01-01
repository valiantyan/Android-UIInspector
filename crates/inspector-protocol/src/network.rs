use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::io;
use std::sync::Arc;

mod serde_opt_arc_str {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;

    pub fn serialize<S>(val: &Option<Arc<str>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match val {
            Some(s) => serializer.serialize_some(s.as_ref()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Arc<str>>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<String>::deserialize(deserializer).map(|opt| opt.map(Arc::from))
    }
}

const MAX_JSON_PRETTY_DEPTH: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkState {
    Pending,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RequestHeadersStage {
    /// Final wire headers after transport/network interceptors (`BridgeInterceptor` +
    /// `networkInterceptors`), or legacy probe payloads without stage metadata.
    #[default]
    Wire,
    /// Application-layer headers captured before reaching the network layer (e.g. `Pending`,
    /// pre-connect `Failed` on DNS/TCP/TLS errors, or cache/interceptor short-circuits).
    Application,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurlDisplayLine {
    pub indent: bool,
    pub keyword: String,
    pub value: String,
    pub trailing_slash: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkRecord {
    pub request_id: u64,
    pub started_at_ms: i64,
    #[serde(default)]
    pub tz_offset_ms: i32,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    pub state: NetworkState,
    #[serde(default)]
    pub stack: String,
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub request_headers: Vec<HttpHeader>,
    #[serde(default)]
    pub request_headers_stage: RequestHeadersStage,
    #[serde(default, with = "serde_opt_arc_str")]
    pub request_body: Option<Arc<str>>,
    #[serde(default)]
    pub request_body_bytes: u64,
    #[serde(default)]
    pub request_body_truncated: bool,
    #[serde(default)]
    pub request_body_binary: bool,
    #[serde(default)]
    pub request_content_type: Option<String>,
    #[serde(default)]
    pub status_code: Option<u16>,
    #[serde(default)]
    pub status_message: Option<String>,
    #[serde(default)]
    pub response_headers: Vec<HttpHeader>,
    #[serde(default, with = "serde_opt_arc_str")]
    pub response_body: Option<Arc<str>>,
    #[serde(default)]
    pub response_body_bytes: u64,
    #[serde(default)]
    pub response_body_truncated: bool,
    #[serde(default)]
    pub response_body_binary: bool,
    #[serde(default)]
    pub response_content_type: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub delta_update: bool,
}

impl NetworkRecord {
    /// Produces structured multi-line cURL tokens (`curl --request ... \`, `--header ... \`,
    /// `--data-raw '...'`) for syntax-highlighted UI inspection (pretty-printing valid JSON bodies).
    pub fn curl_lines(&self) -> Vec<CurlDisplayLine> {
        let mut lines = self.curl_head_lines();
        if let Some(body) = &self.request_body
            && !body.is_empty()
        {
            let formatted = format_request_body_for_curl(body);
            lines.push(CurlDisplayLine {
                indent: true,
                keyword: "--data-raw".into(),
                value: shell_quote_multiline(&formatted),
                trailing_slash: false,
            });
        } else if self.request_body_binary && self.request_body_bytes > 0 {
            lines.push(self.binary_body_curl_line());
        }
        mark_trailing_slashes(&mut lines);
        lines
    }

    /// Produces structured cURL head lines (`curl --request ...`, filtered `--header ...`, optional
    /// `--compressed`) without touching `request_body`, so UI previews can format large bodies with
    /// strict line/byte caps in `< 1 ms`.
    pub fn curl_head_lines(&self) -> Vec<CurlDisplayLine> {
        let method = format_curl_method(&self.method);
        let mut lines = vec![CurlDisplayLine {
            indent: false,
            keyword: format!("curl --request {method}"),
            value: shell_quote_single_line(&self.url),
            trailing_slash: false,
        }];

        let mut needs_compressed = false;
        for h in &self.request_headers {
            let name = sanitize_header_part_cow(&h.name);
            if should_skip_curl_header(&name) {
                continue;
            }
            let value = sanitize_header_part_cow(&h.value);
            if name.eq_ignore_ascii_case("accept-encoding")
                && accept_encoding_requests_compression(&value)
            {
                needs_compressed = true;
            }
            let combined = format!("{name}: {value}");
            lines.push(CurlDisplayLine {
                indent: true,
                keyword: "--header".into(),
                value: shell_quote_single_line(&combined),
                trailing_slash: false,
            });
        }

        if needs_compressed {
            lines.push(CurlDisplayLine {
                indent: true,
                keyword: "--compressed".into(),
                value: String::new(),
                trailing_slash: false,
            });
        }
        lines
    }

    /// Builds a bounded cURL preview for large request bodies: never scans or pretty-prints more
    /// than `max_body_lines` lines / `max_body_bytes` bytes on the UI thread.
    pub fn curl_lines_bounded(
        &self,
        max_body_lines: usize,
        max_body_bytes: usize,
    ) -> (Vec<CurlDisplayLine>, bool) {
        let mut lines = self.curl_head_lines();
        let mut body_truncated = false;
        if let Some(body) = &self.request_body
            && !body.is_empty()
        {
            let formatted = if let Some((pretty, trunc)) =
                try_pretty_json_preview(body, max_body_lines, max_body_bytes)
            {
                body_truncated = trunc;
                pretty
            } else {
                let (prefix, trunc) =
                    take_bounded_plain_prefix(body, max_body_lines, max_body_bytes);
                body_truncated = trunc;
                prefix.to_string()
            };
            lines.push(CurlDisplayLine {
                indent: true,
                keyword: "--data-raw".into(),
                value: shell_quote_multiline(&formatted),
                trailing_slash: false,
            });
        } else if self.request_body_binary && self.request_body_bytes > 0 {
            lines.push(self.binary_body_curl_line());
        }
        mark_trailing_slashes(&mut lines);
        (lines, body_truncated)
    }

    fn binary_body_curl_line(&self) -> CurlDisplayLine {
        let ct = self
            .request_content_type
            .as_deref()
            .unwrap_or("application/octet-stream");
        let placeholder = format!(
            "<binary {}, {}>",
            ct,
            format_byte_size(self.request_body_bytes)
        );
        CurlDisplayLine {
            indent: true,
            keyword: "--data-binary".into(),
            value: shell_quote_single_line(&placeholder),
            trailing_slash: false,
        }
    }

    /// Streams a strictly reproducible POSIX/zsh-safe `curl` command directly to `w` with zero
    /// intermediate body/line allocations: strips hop-by-hop length/framing headers, appends
    /// `--compressed` when needed, safe-quotes non-token methods, and preserves exact raw
    /// `request_body` bytes without inserting continuation indentation.
    pub fn write_curl_fmt<W: std::fmt::Write>(&self, w: &mut W) -> std::fmt::Result {
        self.write_curl_inner(w, None)
    }

    /// Streaming variant for cell-capped formats (e.g. Excel 32,767-unit cap): limits scanning of
    /// `request_body` to at most `max_body_scan_bytes` bytes (snapped to a UTF-8 char boundary).
    pub fn write_curl_bounded_fmt<W: std::fmt::Write>(
        &self,
        w: &mut W,
        max_body_scan_bytes: usize,
    ) -> std::fmt::Result {
        self.write_curl_inner(w, Some(max_body_scan_bytes))
    }

    /// Streams the exact reproducible `curl` command to an `io::Write` sink (e.g. `BufWriter<File>`
    /// or a streaming JSON string escaper) with zero extra heap allocation.
    pub fn write_curl_to<W: io::Write>(&self, w: &mut W) -> io::Result<()> {
        struct IoFmtAdapter<'a, W: io::Write> {
            inner: &'a mut W,
            err: Option<io::Error>,
        }
        impl<W: io::Write> std::fmt::Write for IoFmtAdapter<'_, W> {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                if let Err(e) = self.inner.write_all(s.as_bytes()) {
                    self.err = Some(e);
                    return Err(std::fmt::Error);
                }
                Ok(())
            }
        }
        let mut adapter = IoFmtAdapter {
            inner: w,
            err: None,
        };
        if self.write_curl_fmt(&mut adapter).is_err() {
            return Err(adapter
                .err
                .unwrap_or_else(|| io::Error::other("curl format write failed")));
        }
        Ok(())
    }

    fn write_curl_inner<W: std::fmt::Write>(
        &self,
        w: &mut W,
        max_body_scan_bytes: Option<usize>,
    ) -> std::fmt::Result {
        w.write_str("curl --request ")?;
        write_curl_method(w, &self.method)?;
        w.write_char(' ')?;
        write_shell_quoted_single_line(w, &[&self.url])?;

        let mut needs_compressed = false;
        for h in &self.request_headers {
            let name = sanitize_header_part_cow(&h.name);
            if should_skip_curl_header(&name) {
                continue;
            }
            let value = sanitize_header_part_cow(&h.value);
            if name.eq_ignore_ascii_case("accept-encoding")
                && accept_encoding_requests_compression(&value)
            {
                needs_compressed = true;
            }
            w.write_str(" \\\n  --header ")?;
            write_shell_quoted_single_line(w, &[name.as_ref(), ": ", value.as_ref()])?;
        }

        if needs_compressed {
            w.write_str(" \\\n  --compressed")?;
        }

        if let Some(body) = &self.request_body
            && !body.is_empty()
        {
            w.write_str(" \\\n  --data-raw ")?;
            let slice = match max_body_scan_bytes {
                Some(limit) if body.len() > limit => &body[..floor_char_boundary(body, limit)],
                _ => body.as_ref(),
            };
            write_shell_quoted_multiline(w, slice)?;
        } else if self.request_body_binary && self.request_body_bytes > 0 {
            let ct = self
                .request_content_type
                .as_deref()
                .unwrap_or("application/octet-stream");
            let size_str = format_byte_size(self.request_body_bytes);
            w.write_str(" \\\n  --data-binary ")?;
            write_shell_quoted_single_line(w, &["<binary ", ct, ", ", &size_str, ">"])?;
        }

        Ok(())
    }

    /// Formats a strictly reproducible multi-line POSIX/zsh-safe `curl` command for clipboard copy
    /// and file export: strips hop-by-hop length/framing headers, appends `--compressed` when
    /// needed, safe-quotes non-token methods, and preserves exact raw `request_body` bytes without
    /// inserting continuation indentation.
    pub fn format_curl(&self) -> String {
        let est = 64
            + self.url.len()
            + self.request_headers.len() * 40
            + self.request_body.as_deref().map_or(0, str::len);
        let mut out = String::with_capacity(est);
        let _ = self.write_curl_fmt(&mut out);
        out
    }

    /// Pretty-prints valid JSON response bodies; falls back to raw text if non-JSON or truncated.
    pub fn pretty_response_body(&self) -> Option<String> {
        if self.response_body_binary {
            return None;
        }
        let raw = self.response_body.as_deref()?;
        Some(try_pretty_json_streaming(raw).unwrap_or_else(|| raw.to_string()))
    }

    pub fn binary_response_summary(&self) -> Option<String> {
        if !self.response_body_binary {
            return None;
        }
        let ct = self
            .response_content_type
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("application/octet-stream");
        Some(format!(
            "[binary {}, {} — 二进制内容不直接展开]",
            ct,
            format_byte_size(self.response_body_bytes)
        ))
    }

    pub fn has_response(&self) -> bool {
        self.status_code.is_some()
            || self.response_body.is_some()
            || self.response_body_binary
            || !self.response_headers.is_empty()
            || self.error.is_some()
    }
}

fn mark_trailing_slashes(lines: &mut [CurlDisplayLine]) {
    let last_idx = lines.len().saturating_sub(1);
    for (idx, line) in lines.iter_mut().enumerate() {
        line.trailing_slash = idx < last_idx;
    }
}

fn should_skip_curl_header(name: &str) -> bool {
    name.is_empty()
        || name.starts_with(':')
        || name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("transfer-encoding")
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    let mut idx = max_bytes.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn take_bounded_plain_prefix(raw: &str, max_lines: usize, max_bytes: usize) -> (&str, bool) {
    let cap_bytes = raw.len().min(max_bytes.max(64));
    let mut lines = 1usize;
    for (idx, b) in raw.as_bytes()[..cap_bytes].iter().enumerate() {
        if *b == b'\n' {
            if lines >= max_lines.max(1) {
                return (&raw[..idx], true);
            }
            lines += 1;
        }
    }
    if cap_bytes < raw.len() {
        (&raw[..floor_char_boundary(raw, cap_bytes)], true)
    } else {
        (raw, false)
    }
}

/// Zero-DOM RFC 8259 streaming JSON pretty-printer: formats valid JSON objects/arrays with 2-space
/// indentation without allocating a `serde_json::Value` DOM. Returns `None` on non-JSON or
/// malformed/truncated inputs so callers safely fall back to raw text.
pub fn try_pretty_json_streaming(raw: &str) -> Option<String> {
    let (pretty, _) = pretty_json_stream_inner(raw, None)?;
    Some(pretty)
}

/// Bounded zero-DOM JSON pretty-printer for UI previews: stops as soon as `max_lines` or
/// `max_bytes` is reached (including mid-string on huge base64 values), returning `(prefix, true)`.
/// Inputs that finish within the budget are still strictly validated against RFC 8259.
pub fn try_pretty_json_preview(
    raw: &str,
    max_lines: usize,
    max_bytes: usize,
) -> Option<(String, bool)> {
    pretty_json_stream_inner(raw, Some((max_lines.max(1), max_bytes.max(64))))
}

fn pretty_json_stream_inner(raw: &str, limits: Option<(usize, usize)>) -> Option<(String, bool)> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Expect {
        ObjectKeyOrEnd,
        ObjectKey,
        Colon,
        ArrayFirstOrEnd,
        ArrayNext,
        Value,
        AfterValue,
    }

    let bytes = raw.as_bytes();
    let mut i = skip_json_ws(bytes, 0);
    let first = *bytes.get(i)?;
    let (mut state, open_ch) = match first {
        b'{' => (Expect::ObjectKeyOrEnd, b'{'),
        b'[' => (Expect::ArrayFirstOrEnd, b'['),
        _ => return None,
    };
    i += 1;

    let init_cap = match limits {
        Some((_, max_bytes)) => raw.len().min(max_bytes).saturating_add(256),
        None => raw.len().saturating_add(raw.len() / 4).saturating_add(16),
    };
    let mut out = String::with_capacity(init_cap);
    out.push(open_ch as char);
    let mut stack = Vec::with_capacity(32);
    stack.push(open_ch);
    let mut lines = 1usize;

    loop {
        i = skip_json_ws(bytes, i);
        if i >= bytes.len() {
            break;
        }
        let b = bytes[i];
        match state {
            Expect::ObjectKeyOrEnd => {
                if b == b'}' {
                    if stack.pop() != Some(b'{') {
                        return None;
                    }
                    out.push('}');
                    i += 1;
                    state = Expect::AfterValue;
                } else if b == b'"' {
                    if hit_preview_cap(limits, lines, out.len()) {
                        return Some((out, true));
                    }
                    push_newline_indent(&mut out, stack.len(), &mut lines);
                    let (next_i, trunc) = copy_json_string(raw, i, &mut out, limits)?;
                    if trunc {
                        return Some((out, true));
                    }
                    i = next_i;
                    state = Expect::Colon;
                } else {
                    return None;
                }
            }
            Expect::ObjectKey => {
                if b != b'"' {
                    return None;
                }
                if hit_preview_cap(limits, lines, out.len()) {
                    return Some((out, true));
                }
                out.push(',');
                push_newline_indent(&mut out, stack.len(), &mut lines);
                let (next_i, trunc) = copy_json_string(raw, i, &mut out, limits)?;
                if trunc {
                    return Some((out, true));
                }
                i = next_i;
                state = Expect::Colon;
            }
            Expect::Colon => {
                if b != b':' {
                    return None;
                }
                out.push_str(": ");
                i += 1;
                state = Expect::Value;
            }
            Expect::ArrayFirstOrEnd => {
                if b == b']' {
                    if stack.pop() != Some(b'[') {
                        return None;
                    }
                    out.push(']');
                    i += 1;
                    state = Expect::AfterValue;
                } else {
                    if hit_preview_cap(limits, lines, out.len()) {
                        return Some((out, true));
                    }
                    push_newline_indent(&mut out, stack.len(), &mut lines);
                    state = Expect::Value;
                }
            }
            Expect::ArrayNext => {
                if hit_preview_cap(limits, lines, out.len()) {
                    return Some((out, true));
                }
                out.push(',');
                push_newline_indent(&mut out, stack.len(), &mut lines);
                state = Expect::Value;
            }
            Expect::Value => match b {
                b'{' => {
                    if stack.len() >= MAX_JSON_PRETTY_DEPTH {
                        return None;
                    }
                    stack.push(b'{');
                    out.push('{');
                    i += 1;
                    state = Expect::ObjectKeyOrEnd;
                }
                b'[' => {
                    if stack.len() >= MAX_JSON_PRETTY_DEPTH {
                        return None;
                    }
                    stack.push(b'[');
                    out.push('[');
                    i += 1;
                    state = Expect::ArrayFirstOrEnd;
                }
                b'"' => {
                    let (next_i, trunc) = copy_json_string(raw, i, &mut out, limits)?;
                    if trunc {
                        return Some((out, true));
                    }
                    i = next_i;
                    state = Expect::AfterValue;
                }
                b't' if bytes[i..].starts_with(b"true") => {
                    out.push_str("true");
                    i += 4;
                    state = Expect::AfterValue;
                }
                b'f' if bytes[i..].starts_with(b"false") => {
                    out.push_str("false");
                    i += 5;
                    state = Expect::AfterValue;
                }
                b'n' if bytes[i..].starts_with(b"null") => {
                    out.push_str("null");
                    i += 4;
                    state = Expect::AfterValue;
                }
                b'-' | b'0'..=b'9' => {
                    let next_i = scan_json_number(bytes, i)?;
                    out.push_str(&raw[i..next_i]);
                    i = next_i;
                    state = Expect::AfterValue;
                }
                _ => return None,
            },
            Expect::AfterValue => {
                let top = *stack.last()?;
                match b {
                    b',' => {
                        i += 1;
                        state = if top == b'{' {
                            Expect::ObjectKey
                        } else {
                            Expect::ArrayNext
                        };
                    }
                    b'}' if top == b'{' => {
                        if hit_preview_cap(limits, lines, out.len()) {
                            return Some((out, true));
                        }
                        stack.pop();
                        i += 1;
                        push_newline_indent(&mut out, stack.len(), &mut lines);
                        out.push('}');
                        state = Expect::AfterValue;
                    }
                    b']' if top == b'[' => {
                        if hit_preview_cap(limits, lines, out.len()) {
                            return Some((out, true));
                        }
                        stack.pop();
                        i += 1;
                        push_newline_indent(&mut out, stack.len(), &mut lines);
                        out.push(']');
                        state = Expect::AfterValue;
                    }
                    _ => return None,
                }
            }
        }
    }

    if state == Expect::AfterValue && stack.is_empty() {
        Some((out, false))
    } else {
        None
    }
}

fn hit_preview_cap(limits: Option<(usize, usize)>, lines: usize, out_len: usize) -> bool {
    limits.is_some_and(|(max_lines, max_bytes)| lines >= max_lines || out_len >= max_bytes)
}

fn skip_json_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

fn push_newline_indent(out: &mut String, depth: usize, lines: &mut usize) {
    const SPACES: &str = "                                                                ";
    out.push('\n');
    *lines += 1;
    let mut rem = depth * 2;
    while rem > 0 {
        let take = rem.min(SPACES.len());
        out.push_str(&SPACES[..take]);
        rem -= take;
    }
}

fn copy_json_string(
    raw: &str,
    start: usize,
    out: &mut String,
    limits: Option<(usize, usize)>,
) -> Option<(usize, bool)> {
    let bytes = raw.as_bytes();
    let max_scan_end = limits
        .map(|(_, max_bytes)| start.saturating_add(max_bytes.saturating_sub(out.len()).max(64)))
        .unwrap_or(bytes.len())
        .min(bytes.len());
    let mut i = start + 1;
    while i < bytes.len() {
        if limits.is_some() && i >= max_scan_end {
            let cut = floor_char_boundary(raw, i);
            out.push_str(&raw[start..cut]);
            return Some((cut, true));
        }
        match bytes[i] {
            b'"' => {
                let end = i + 1;
                out.push_str(&raw[start..end]);
                return Some((end, false));
            }
            b'\\' => {
                i += 1;
                let esc = *bytes.get(i)?;
                match esc {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => i += 1,
                    b'u' => {
                        let hex = bytes.get(i + 1..i + 5)?;
                        if !hex.iter().all(u8::is_ascii_hexdigit) {
                            return None;
                        }
                        i += 5;
                    }
                    _ => return None,
                }
            }
            0x00..=0x1f => return None,
            _ => i += 1,
        }
    }
    None
}

fn scan_json_number(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    match *bytes.get(i)? {
        b'0' => {
            i += 1;
            if bytes.get(i).is_some_and(u8::is_ascii_digit) {
                return None;
            }
        }
        b'1'..=b'9' => {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        _ => return None,
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    Some(i)
}

fn format_request_body_for_curl(raw: &str) -> String {
    try_pretty_json_streaming(raw).unwrap_or_else(|| raw.to_string())
}

fn is_safe_curl_method_token(trimmed: &str) -> bool {
    !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn write_curl_method<W: std::fmt::Write>(w: &mut W, raw: &str) -> std::fmt::Result {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        w.write_str("GET")
    } else if is_safe_curl_method_token(trimmed) {
        w.write_str(trimmed)
    } else {
        write_shell_quoted_single_line(w, &[trimmed])
    }
}

fn format_curl_method(raw: &str) -> String {
    let mut out = String::new();
    let _ = write_curl_method(&mut out, raw);
    out
}

fn accept_encoding_requests_compression(header_value: &str) -> bool {
    header_value.split(',').any(|part| {
        let encoding = part.split(';').next().unwrap_or("").trim();
        encoding.eq_ignore_ascii_case("gzip")
            || encoding.eq_ignore_ascii_case("deflate")
            || encoding.eq_ignore_ascii_case("br")
    })
}

fn sanitize_header_part_cow(s: &str) -> Cow<'_, str> {
    if !s.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0')) {
        return Cow::Borrowed(s.trim());
    }
    Cow::Owned(
        s.chars()
            .filter(|&c| c != '\r' && c != '\n' && c != '\0')
            .collect::<String>()
            .trim()
            .to_string(),
    )
}

fn write_single_quoted_parts<W: std::fmt::Write>(w: &mut W, parts: &[&str]) -> std::fmt::Result {
    w.write_char('\'')?;
    for &part in parts {
        let mut start = 0usize;
        for (idx, b) in part.bytes().enumerate() {
            if b == b'\'' {
                if idx > start {
                    w.write_str(&part[start..idx])?;
                }
                w.write_str("'\\''")?;
                start = idx + 1;
            }
        }
        if start < part.len() {
            w.write_str(&part[start..])?;
        }
    }
    w.write_char('\'')
}

fn write_ansi_c_quoted_parts<W: std::fmt::Write>(w: &mut W, parts: &[&str]) -> std::fmt::Result {
    w.write_str("$'")?;
    for &part in parts {
        for ch in part.chars() {
            match ch {
                '\\' => w.write_str("\\\\")?,
                '\'' => w.write_str("\\'")?,
                '\n' => w.write_str("\\n")?,
                '\r' => w.write_str("\\r")?,
                '\t' => w.write_str("\\t")?,
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    write!(w, "\\x{:02x}", c as u32)?;
                }
                c => w.write_char(c)?,
            }
        }
    }
    w.write_char('\'')
}

fn write_shell_quoted_single_line<W: std::fmt::Write>(
    w: &mut W,
    parts: &[&str],
) -> std::fmt::Result {
    let has_ctrl = parts
        .iter()
        .any(|p| p.bytes().any(|b| b < 0x20 || b == 0x7f));
    if !has_ctrl {
        write_single_quoted_parts(w, parts)
    } else {
        write_ansi_c_quoted_parts(w, parts)
    }
}

fn write_shell_quoted_multiline<W: std::fmt::Write>(w: &mut W, s: &str) -> std::fmt::Result {
    let has_unsafe_ctrl = s
        .bytes()
        .any(|b| (b < 0x20 && b != b'\n' && b != b'\t') || b == 0x7f);
    if !has_unsafe_ctrl {
        write_single_quoted_parts(w, &[s])
    } else {
        write_ansi_c_quoted_parts(w, &[s])
    }
}

/// Quotes an argument onto a single line for bash/zsh: uses `'...'` normally, or `$'...'` when
/// newlines/control characters are present.
pub fn shell_quote_single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    let _ = write_shell_quoted_single_line(&mut out, &[s]);
    out
}

/// Quotes a body argument while preserving human-readable newlines inside POSIX single quotes.
/// Falls back to `$'...'` only when non-newline/tab control bytes appear.
pub fn shell_quote_multiline(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    let _ = write_shell_quoted_multiline(&mut out, s);
    out
}

pub fn format_byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn sample_record() -> NetworkRecord {
        NetworkRecord {
            request_id: 7,
            started_at_ms: 1_700_000_000_123,
            tz_offset_ms: 0,
            duration_ms: Some(128),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "POST".into(),
            url: "https://api.example.com/v2/feed?a=1&b=2".into(),
            request_headers: vec![
                HttpHeader {
                    name: "Authorization".into(),
                    value: "Bearer tok'en".into(),
                },
                HttpHeader {
                    name: "Content-Type".into(),
                    value: "application/json".into(),
                },
                HttpHeader {
                    name: ":authority".into(),
                    value: "api.example.com".into(),
                },
            ],
            request_headers_stage: RequestHeadersStage::Wire,
            request_body: Some(r#"{"page":1,"q":"hello"}"#.into()),
            request_body_bytes: 22,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: Some("application/json".into()),
            status_code: Some(200),
            status_message: Some("OK".into()),
            response_headers: vec![HttpHeader {
                name: "content-type".into(),
                value: "application/json".into(),
            }],
            response_body: Some(r#"{"code":0,"items":[1,2]}"#.into()),
            response_body_bytes: 24,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
            delta_update: false,
        }
    }

    #[test]
    fn formats_reproducible_multiline_curl_with_pretty_json_and_escaping() {
        let rec = sample_record();
        let lines = rec.curl_lines();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].keyword, "curl --request POST");
        assert!(!lines[0].indent);
        assert!(lines[0].trailing_slash);
        assert_eq!(lines[1].keyword, "--header");
        assert!(lines[1].indent);
        assert!(lines[1].trailing_slash);
        assert_eq!(lines[3].keyword, "--data-raw");
        assert!(!lines[3].trailing_slash);
        assert!(lines[3].value.contains('\n'));

        let curl = rec.format_curl();
        assert!(
            curl.starts_with("curl --request POST 'https://api.example.com/v2/feed?a=1&b=2' \\")
        );
        assert!(curl.contains("\n  --header 'Authorization: Bearer tok'\\''en' \\"));
        assert!(curl.contains("\n  --header 'Content-Type: application/json' \\"));
        // Export preserves exact raw body bytes without pretty-printing or injecting indent spaces.
        assert!(curl.ends_with("\n  --data-raw '{\"page\":1,\"q\":\"hello\"}'"));
    }

    #[test]
    fn wire_curl_filters_framing_headers_adds_compressed_preserves_multiline_body_and_escapes_method()
     {
        let mut rec = sample_record();
        rec.request_headers = vec![
            HttpHeader {
                name: "Host".into(),
                value: "api.example.com".into(),
            },
            HttpHeader {
                name: "Content-Length".into(),
                value: "999".into(),
            },
            HttpHeader {
                name: "content-length".into(),
                value: "42".into(),
            },
            HttpHeader {
                name: "Transfer-Encoding".into(),
                value: "chunked".into(),
            },
            HttpHeader {
                name: "Accept-Encoding".into(),
                value: "gzip, deflate;q=0.8, br".into(),
            },
        ];
        rec.request_body = Some("<root>\n  <item>a</item>\n</root>\n".into());

        let curl = rec.format_curl();
        assert!(!curl.to_ascii_lowercase().contains("content-length"));
        assert!(!curl.to_ascii_lowercase().contains("transfer-encoding"));
        assert!(curl.contains("\n  --compressed \\\n"));
        // Multi-line XML and trailing newline preserved byte-for-byte without `"  "` continuation prefix.
        assert!(curl.ends_with("\n  --data-raw '<root>\n  <item>a</item>\n</root>\n'"));

        // Identity-only Accept-Encoding does NOT add --compressed
        rec.request_headers = vec![HttpHeader {
            name: "Accept-Encoding".into(),
            value: "identity".into(),
        }];
        assert!(!rec.format_curl().contains("--compressed"));

        // Malicious HTTP method injection attempts are strictly POSIX-quoted
        rec.method = "POST; touch /tmp/pwned #".into();
        let injected_curl = rec.format_curl();
        assert!(
            injected_curl.starts_with("curl --request 'POST; touch /tmp/pwned #' "),
            "unexpected curl: {injected_curl}"
        );

        rec.method = "GET' $(whoami)\nrm -rf /".into();
        let ctrl_curl = rec.format_curl();
        assert!(
            ctrl_curl.starts_with("curl --request $'GET\\' $(whoami)\\nrm -rf /' "),
            "unexpected ctrl curl: {ctrl_curl}"
        );
    }

    #[test]
    fn handles_json_pretty_print_truncated_json_and_binary_summary() {
        let mut rec = sample_record();
        let pretty = rec.pretty_response_body().unwrap();
        assert!(pretty.contains('\n'));
        assert!(pretty.contains("\"code\": 0"));

        // Truncated JSON falls back cleanly to raw text
        rec.response_body = Some("{\"code\":0,\"items\":[1,2".into());
        rec.response_body_truncated = true;
        assert_eq!(
            rec.pretty_response_body().as_deref(),
            Some("{\"code\":0,\"items\":[1,2")
        );

        // Binary response exposes metadata summary and hides raw body
        rec.response_body = None;
        rec.response_body_binary = true;
        rec.response_body_bytes = 49_382;
        rec.response_content_type = Some("image/webp".into());
        assert!(rec.pretty_response_body().is_none());
        assert_eq!(
            rec.binary_response_summary().as_deref(),
            Some("[binary image/webp, 48.2 KB — 二进制内容不直接展开]")
        );
    }

    #[test]
    fn zero_dom_pretty_json_handles_nesting_escapes_unicode_numbers_and_rejects_malformed() {
        let input = r#"{"empty_obj":{},"empty_arr":[],"msg":"line1\n\"quoted\"\\slash\t中文😀\u4e2d","nums":[0,-42,3.14159,1.00,1e-5,9007199254740993],"flags":[true,false,null],"nested":{"a":[{"b":1}]}}"#;
        let pretty = try_pretty_json_streaming(input).expect("valid json");
        // Must remain valid JSON with identical semantic tree and exact numeric text preserved
        let v_stream: serde_json::Value = serde_json::from_str(&pretty).expect("reparse");
        let v_orig: serde_json::Value = serde_json::from_str(input).expect("orig");
        assert_eq!(v_stream, v_orig);
        assert!(pretty.contains("\"empty_obj\": {}"));
        assert!(pretty.contains("\"empty_arr\": []"));
        assert!(pretty.contains("1.00"));
        assert!(pretty.contains("9007199254740993"));
        assert!(pretty.contains("中文😀"));

        // Malformed / truncated / non-container JSON must safely return None
        for bad in [
            "",
            "plain text",
            "\"top-level string\"",
            "123",
            r#"{"a":1,}"#,
            r#"[1,2,]"#,
            r#"{"a":1"#,
            r#"{"a":01}"#,
            r#"{"a":1.}"#,
            r#"{"a":1e}"#,
            r#"{"a":"unterminated"#,
            "{\"a\":\"raw\nnewline\"}",
            r#"{"a":"\x20"}"#,
            r#"{"a":"\u123g"}"#,
            r#"{"a":tru}"#,
            r#"{"a":1} trailing"#,
            r#"{1:2}"#,
            r#"{"a" 1}"#,
            r#"[1 2]"#,
            r#"{"a":]}"#,
        ] {
            assert!(
                try_pretty_json_streaming(bad).is_none(),
                "expected None for malformed input: {bad:?}"
            );
        }
    }

    #[test]
    fn zero_dom_pretty_json_preview_bounds_2mb_payload_fast_and_write_curl_to_matches_format_curl()
    {
        // Construct a ~2 MiB JSON payload with nested items
        let mut big = String::with_capacity(2 * 1024 * 1024 + 4096);
        big.push_str(r#"{"items":["#);
        for i in 0..40_000usize {
            if i > 0 {
                big.push(',');
            }
            let _ = write!(
                big,
                r#"{{"id":{i},"tag":"item_{i:05}","text":"payload_chunk_0123456789"}}"#
            );
        }
        big.push_str("]}");
        assert!(big.len() > 2 * 1024 * 1024);

        let t0 = std::time::Instant::now();
        let (preview, truncated) =
            try_pretty_json_preview(&big, 2_000, 64 * 1024).expect("preview");
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(truncated);
        assert!(preview.lines().count() <= 2_000);
        assert!(preview.len() <= 64 * 1024 + 512);
        assert!(
            elapsed_ms < 50.0,
            "bounded preview should finish rapidly even in debug: {elapsed_ms:.2} ms"
        );

        // Also test 2 MiB single-line base64 string inside JSON
        let big_str = format!(r#"{{"blob":"{}"}}"#, "A".repeat(2 * 1024 * 1024));
        let (str_preview, str_trunc) =
            try_pretty_json_preview(&big_str, 2_000, 64 * 1024).expect("str preview");
        assert!(str_trunc);
        assert!(str_preview.len() <= 64 * 1024 + 512);

        // Verify write_curl_to produces byte-for-byte identical output to format_curl
        let mut rec = sample_record();
        rec.request_body = Some(big.into());
        let formatted = rec.format_curl();
        let mut streamed = Vec::new();
        rec.write_curl_to(&mut streamed).expect("stream curl");
        assert_eq!(formatted.as_bytes(), streamed.as_slice());
    }

    #[test]
    fn shell_escaping_handles_control_chars_non_ascii_and_sanitizes_headers_and_sizes() {
        // Single-line quoting: plain ASCII, single quote, non-ASCII UTF-8 (CJK + emoji)
        assert_eq!(shell_quote_single_line("simple"), "'simple'");
        assert_eq!(shell_quote_single_line("it's"), "'it'\\''s'");
        assert_eq!(shell_quote_single_line("你好 🚀"), "'你好 🚀'");

        // Single-line quoting switches to $'...' on control chars (NUL, 0x01, 0x1f, DEL, CR/LF/TAB)
        assert_eq!(
            shell_quote_single_line("a\0b\x01c\x1fd\x7fe\t\r\n\\'中文"),
            "$'a\\x00b\\x01c\\x1fd\\x7fe\\t\\r\\n\\\\\\'中文'"
        );

        // Multiline quoting keeps \n and \t in readable POSIX single quotes, but switches to $'...' for CR/NUL/BEL/DEL
        assert_eq!(
            shell_quote_multiline("line1\n\t中文'🚀"),
            "'line1\n\t中文'\\''🚀'"
        );
        assert_eq!(
            shell_quote_multiline("bad\r\n\x07\0\x7f"),
            "$'bad\\r\\n\\x07\\x00\\x7f'"
        );

        // Header injection (CR/LF/NUL inside header name or value) is stripped cleanly in format_curl
        let mut rec = sample_record();
        rec.request_headers = vec![HttpHeader {
            name: "X-Custom\r\nEvil".into(),
            value: "val\0\r\nX-Injected: 1".into(),
        }];
        rec.request_body = Some("{\"k\":\"中文 🚀\"}".into());
        let curl = rec.format_curl();
        assert!(curl.contains("--header 'X-CustomEvil: valX-Injected: 1'"));
        assert!(!curl.contains('\r'));
        assert!(!curl.contains('\0'));
        assert!(curl.contains("中文 🚀"));

        // format_byte_size boundaries
        assert_eq!(format_byte_size(0), "0 B");
        assert_eq!(format_byte_size(1023), "1023 B");
        assert_eq!(format_byte_size(1024), "1.0 KB");
        assert_eq!(format_byte_size(1024 * 1024 - 1), "1024.0 KB");
        assert_eq!(format_byte_size(1024 * 1024), "1.00 MB");
        assert_eq!(format_byte_size(5 * 1024 * 1024 + 512 * 1024), "5.50 MB");
    }

    #[test]
    fn option_arc_str_bodies_roundtrip_json_identically_including_null_and_missing() {
        let mut rec = sample_record();
        let json = serde_json::to_string(&rec).expect("serialize record");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(
            parsed["request_body"].as_str(),
            Some(r#"{"page":1,"q":"hello"}"#)
        );
        assert_eq!(
            parsed["response_body"].as_str(),
            Some(r#"{"code":0,"items":[1,2]}"#)
        );
        let roundtrip: NetworkRecord = serde_json::from_str(&json).expect("deserialize record");
        assert_eq!(roundtrip, rec);

        // Explicit null and omitted fields both deserialize to None
        rec.request_body = None;
        rec.response_body = None;
        let null_json = serde_json::to_string(&rec).expect("serialize null bodies");
        let null_val: serde_json::Value = serde_json::from_str(&null_json).unwrap();
        assert!(null_val["request_body"].is_null());
        assert!(null_val["response_body"].is_null());
        let null_roundtrip: NetworkRecord = serde_json::from_str(&null_json).unwrap();
        assert!(null_roundtrip.request_body.is_none());
        assert!(null_roundtrip.response_body.is_none());

        let omitted = r#"{"request_id":1,"started_at_ms":1,"state":"Pending","method":"GET","url":"https://example.com"}"#;
        let omitted_rec: NetworkRecord = serde_json::from_str(omitted).unwrap();
        assert!(omitted_rec.request_body.is_none());
        assert!(omitted_rec.response_body.is_none());
    }
}
