use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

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
    #[serde(default)]
    pub request_body: Option<String>,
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
    #[serde(default)]
    pub response_body: Option<String>,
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
        self.build_curl_lines(true)
    }

    fn build_curl_lines(&self, pretty_json_body: bool) -> Vec<CurlDisplayLine> {
        let method = format_curl_method(&self.method);
        let mut lines = vec![CurlDisplayLine {
            indent: false,
            keyword: format!("curl --request {method}"),
            value: shell_quote_single_line(&self.url),
            trailing_slash: false,
        }];

        let mut needs_compressed = false;
        for h in &self.request_headers {
            let name = sanitize_header_part(&h.name);
            if name.is_empty()
                || name.starts_with(':')
                || name.eq_ignore_ascii_case("content-length")
                || name.eq_ignore_ascii_case("transfer-encoding")
            {
                continue;
            }
            let value = sanitize_header_part(&h.value);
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

        if let Some(body) = &self.request_body
            && !body.is_empty()
        {
            let formatted = if pretty_json_body {
                format_request_body_for_curl(body)
            } else {
                body.clone()
            };
            lines.push(CurlDisplayLine {
                indent: true,
                keyword: "--data-raw".into(),
                value: shell_quote_multiline(&formatted),
                trailing_slash: false,
            });
        } else if self.request_body_binary && self.request_body_bytes > 0 {
            let ct = self
                .request_content_type
                .as_deref()
                .unwrap_or("application/octet-stream");
            let placeholder = format!(
                "<binary {}, {}>",
                ct,
                format_byte_size(self.request_body_bytes)
            );
            lines.push(CurlDisplayLine {
                indent: true,
                keyword: "--data-binary".into(),
                value: shell_quote_single_line(&placeholder),
                trailing_slash: false,
            });
        }

        let last_idx = lines.len().saturating_sub(1);
        for (idx, line) in lines.iter_mut().enumerate() {
            line.trailing_slash = idx < last_idx;
        }
        lines
    }

    /// Formats a strictly reproducible multi-line POSIX/zsh-safe `curl` command for clipboard copy
    /// and file export: strips hop-by-hop length/framing headers, appends `--compressed` when
    /// needed, safe-quotes non-token methods, and preserves exact raw `request_body` bytes without
    /// inserting continuation indentation.
    pub fn format_curl(&self) -> String {
        self.build_curl_lines(false)
            .into_iter()
            .map(|line| {
                let prefix = if line.indent { "  " } else { "" };
                let suffix = if line.trailing_slash { " \\" } else { "" };
                if line.value.is_empty() {
                    format!("{prefix}{}{suffix}", line.keyword)
                } else {
                    format!("{prefix}{} {}{suffix}", line.keyword, line.value)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Pretty-prints valid JSON response bodies; falls back to raw text if non-JSON or truncated.
    pub fn pretty_response_body(&self) -> Option<String> {
        if self.response_body_binary {
            return None;
        }
        let raw = self.response_body.as_deref()?;
        Some(try_pretty_json(raw).unwrap_or_else(|| raw.to_string()))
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

fn try_pretty_json(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let val = serde_json::from_str::<serde_json::Value>(trimmed).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

fn format_request_body_for_curl(raw: &str) -> String {
    try_pretty_json(raw).unwrap_or_else(|| raw.to_string())
}

fn format_curl_method(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "GET".to_string();
    }
    // Unquoted only for shell-safe RFC 9110 subset; any metacharacter/whitespace/newline is quoted.
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        trimmed.to_string()
    } else {
        shell_quote_single_line(trimmed)
    }
}

fn accept_encoding_requests_compression(header_value: &str) -> bool {
    header_value.split(',').any(|part| {
        let encoding = part.split(';').next().unwrap_or("").trim();
        encoding.eq_ignore_ascii_case("gzip")
            || encoding.eq_ignore_ascii_case("deflate")
            || encoding.eq_ignore_ascii_case("br")
    })
}

fn sanitize_header_part(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect::<String>()
        .trim()
        .to_string()
}

/// Quotes an argument onto a single line for bash/zsh: uses `'...'` normally, or `$'...'` when
/// newlines/control characters are present.
pub fn shell_quote_single_line(s: &str) -> String {
    let has_ctrl = s.bytes().any(|b| b < 0x20 || b == 0x7f);
    if !has_ctrl {
        return wrap_single_quotes(s);
    }
    wrap_ansi_c_quotes(s)
}

/// Quotes a body argument while preserving human-readable newlines inside POSIX single quotes.
/// Falls back to `$'...'` only when non-newline/tab control bytes appear.
pub fn shell_quote_multiline(s: &str) -> String {
    let has_unsafe_ctrl = s
        .bytes()
        .any(|b| (b < 0x20 && b != b'\n' && b != b'\t') || b == 0x7f);
    if !has_unsafe_ctrl {
        return wrap_single_quotes(s);
    }
    wrap_ansi_c_quotes(s)
}

fn wrap_single_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn wrap_ansi_c_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    out.push_str("$'");
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('\'');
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
}
