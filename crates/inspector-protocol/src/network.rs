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
}

impl NetworkRecord {
    /// Formats a reproducible single-line POSIX/zsh-safe `curl` command preserving all request headers.
    pub fn format_curl(&self) -> String {
        let method = if self.method.trim().is_empty() {
            "GET"
        } else {
            self.method.trim()
        };
        let mut out = format!("curl -X {} {}", method, shell_quote_single_line(&self.url));
        for h in &self.request_headers {
            let name = sanitize_header_part(&h.name);
            if name.is_empty() || name.starts_with(':') {
                continue;
            }
            let value = sanitize_header_part(&h.value);
            let combined = format!("{name}: {value}");
            let _ = write!(out, " -H {}", shell_quote_single_line(&combined));
        }
        if let Some(body) = &self.request_body
            && !body.is_empty()
        {
            let _ = write!(out, " --data-raw {}", shell_quote_single_line(body));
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
            let _ = write!(
                out,
                " --data-binary {}",
                shell_quote_single_line(&placeholder)
            );
        }
        out
    }

    /// Pretty-prints valid JSON response bodies; falls back to raw text if non-JSON or truncated.
    pub fn pretty_response_body(&self) -> Option<String> {
        if self.response_body_binary {
            return None;
        }
        let raw = self.response_body.as_deref()?;
        let trimmed = raw.trim();
        if (trimmed.starts_with('{') || trimmed.starts_with('['))
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
            && let Ok(pretty) = serde_json::to_string_pretty(&val)
        {
            return Some(pretty);
        }
        Some(raw.to_string())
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

fn sanitize_header_part(s: &str) -> String {
    s.chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0')
        .collect::<String>()
        .trim()
        .to_string()
}

/// Quotes an argument onto a single line for bash/zsh: uses `'...'` normally, or `$'...'` when
/// newlines/control characters are present so the full curl stays strictly single-line.
pub fn shell_quote_single_line(s: &str) -> String {
    let has_ctrl = s.bytes().any(|b| b < 0x20 || b == 0x7f);
    if !has_ctrl {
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
        return out;
    }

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
        }
    }

    #[test]
    fn formats_reproducible_single_line_curl_and_escapes_quotes_and_newlines() {
        let mut rec = sample_record();
        let curl = rec.format_curl();
        assert_eq!(
            curl,
            "curl -X POST 'https://api.example.com/v2/feed?a=1&b=2' -H 'Authorization: Bearer tok'\\''en' -H 'Content-Type: application/json' --data-raw '{\"page\":1,\"q\":\"hello\"}'"
        );
        assert!(!curl.contains('\n'));

        // Multiline body stays strictly single-line using ANSI-C $'...'
        rec.request_body = Some("line1\nline'2".into());
        let multiline_curl = rec.format_curl();
        assert!(!multiline_curl.contains('\n'));
        assert!(multiline_curl.contains("--data-raw $'line1\\nline\\'2'"));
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
