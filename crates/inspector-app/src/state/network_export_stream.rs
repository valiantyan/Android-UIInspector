use inspector_protocol::{NetworkRecord, NetworkState};
use rust_xlsxwriter::{Color, Format, FormatAlign, Workbook};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const EXCEL_MAX_CELL_UTF16: usize = 32_767;
pub const EXCEL_TRUNCATE_SUFFIX: &str = "\n...[已截断：超出 Excel 单单元格 32,767 字符上限]";
pub const STREAM_BUF_CAPACITY: usize = 64 * 1024;
const EXCEL_CURL_SCAN_CAP_BYTES: usize = EXCEL_MAX_CELL_UTF16 * 4 + 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkExportFormat {
    #[default]
    Json,
    Txt,
    Excel,
}

pub struct ExportRequest {
    pub format: NetworkExportFormat,
    pub records: Vec<Arc<NetworkRecord>>,
}

enum ExportResultRef<'a> {
    None,
    Borrowed(&'a str),
    Prefixed { code: u16, body: &'a str },
    Owned(String),
}

fn export_result_ref(rec: &NetworkRecord) -> ExportResultRef<'_> {
    if let Some(err) = rec.error.as_deref().filter(|s| !s.is_empty()) {
        return match rec.status_code {
            Some(code) => ExportResultRef::Prefixed { code, body: err },
            None => ExportResultRef::Borrowed(err),
        };
    }

    if rec.response_body_binary {
        let summary = rec.binary_response_summary();
        if rec.state == NetworkState::Failed {
            return match (rec.status_code, summary.filter(|s| !s.is_empty())) {
                (Some(code), Some(s)) => ExportResultRef::Owned(format!("[HTTP {code}] {s}")),
                (Some(code), None) => ExportResultRef::Owned(format!("[HTTP {code}]")),
                (None, Some(s)) => ExportResultRef::Owned(s),
                (None, None) => ExportResultRef::Borrowed("Request failed"),
            };
        }
        if let Some(code) = rec.status_code {
            if code >= 400 {
                return match summary.filter(|s| !s.is_empty()) {
                    Some(s) => ExportResultRef::Owned(format!("[HTTP {code}] {s}")),
                    None => ExportResultRef::Owned(format!("[HTTP {code}]")),
                };
            }
            return summary.map_or(ExportResultRef::None, ExportResultRef::Owned);
        }
        return ExportResultRef::None;
    }

    let body = rec.response_body.as_deref();
    if rec.state == NetworkState::Failed {
        return match (rec.status_code, body.filter(|b| !b.is_empty())) {
            (Some(code), Some(b)) => ExportResultRef::Prefixed { code, body: b },
            (Some(code), None) => ExportResultRef::Owned(format!("[HTTP {code}]")),
            (None, Some(b)) => ExportResultRef::Borrowed(b),
            (None, None) => ExportResultRef::Borrowed("Request failed"),
        };
    }

    if let Some(code) = rec.status_code {
        if code >= 400 {
            return match body.filter(|b| !b.is_empty()) {
                Some(b) => ExportResultRef::Prefixed { code, body: b },
                None => ExportResultRef::Owned(format!("[HTTP {code}]")),
            };
        }
        return body.map_or(ExportResultRef::None, ExportResultRef::Borrowed);
    }

    ExportResultRef::None
}

/// Streams raw UTF-8 bytes as RFC 8259 JSON string content (without outer quotes) into `inner`
/// without intermediate `String` allocations.
struct JsonEscapedWriter<'a, W: Write>(&'a mut W);

impl<W: Write> Write for JsonEscapedWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut start = 0usize;
        for (idx, &b) in buf.iter().enumerate() {
            let esc: Option<&[u8]> = match b {
                b'"' => Some(b"\\\""),
                b'\\' => Some(b"\\\\"),
                0x08 => Some(b"\\b"),
                0x0c => Some(b"\\f"),
                b'\n' => Some(b"\\n"),
                b'\r' => Some(b"\\r"),
                b'\t' => Some(b"\\t"),
                0x00..=0x1f => None,
                _ => continue,
            };
            if idx > start {
                self.0.write_all(&buf[start..idx])?;
            }
            if let Some(seq) = esc {
                self.0.write_all(seq)?;
            } else {
                write!(self.0, "\\u{:04x}", b)?;
            }
            start = idx + 1;
        }
        if start < buf.len() {
            self.0.write_all(&buf[start..])?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn write_json_str<W: Write>(w: &mut W, s: &str) -> io::Result<()> {
    w.write_all(b"\"")?;
    JsonEscapedWriter(w).write_all(s.as_bytes())?;
    w.write_all(b"\"")
}

/// Streams a valid pretty-printed JSON array with the exact 5-field export schema directly to `w`.
pub fn write_export_json_to<W: Write>(w: &mut W, records: &[Arc<NetworkRecord>]) -> io::Result<()> {
    if records.is_empty() {
        return w.write_all(b"[]");
    }
    w.write_all(b"[\n")?;
    for (idx, rec) in records.iter().enumerate() {
        w.write_all(b"  {\n    \"method\": ")?;
        write_json_str(w, &rec.method)?;
        w.write_all(b",\n    \"url\": ")?;
        write_json_str(w, &rec.url)?;
        w.write_all(b",\n    \"curl\": \"")?;
        {
            let mut escaped = JsonEscapedWriter(w);
            rec.write_curl_to(&mut escaped)?;
        }
        w.write_all(b"\",\n    \"request_headers\": ")?;
        if rec.request_headers.is_empty() {
            w.write_all(b"[]")?;
        } else {
            w.write_all(b"[\n")?;
            for (h_idx, h) in rec.request_headers.iter().enumerate() {
                w.write_all(b"      {\n        \"name\": ")?;
                write_json_str(w, &h.name)?;
                w.write_all(b",\n        \"value\": ")?;
                write_json_str(w, &h.value)?;
                if h_idx + 1 < rec.request_headers.len() {
                    w.write_all(b"\n      },\n")?;
                } else {
                    w.write_all(b"\n      }\n")?;
                }
            }
            w.write_all(b"    ]")?;
        }
        w.write_all(b",\n    \"result\": ")?;
        match export_result_ref(rec) {
            ExportResultRef::None => w.write_all(b"null")?,
            ExportResultRef::Borrowed(s) => write_json_str(w, s)?,
            ExportResultRef::Owned(s) => write_json_str(w, &s)?,
            ExportResultRef::Prefixed { code, body } => {
                w.write_all(b"\"")?;
                {
                    let mut escaped = JsonEscapedWriter(w);
                    write!(escaped, "[HTTP {code}] ")?;
                    escaped.write_all(body.as_bytes())?;
                }
                w.write_all(b"\"")?;
            }
        }
        if idx + 1 < records.len() {
            w.write_all(b"\n  },\n")?;
        } else {
            w.write_all(b"\n  }\n")?;
        }
    }
    w.write_all(b"]")
}

/// Streams the human-readable multi-section TXT export directly to `w` with zero intermediate copies.
pub fn write_export_txt_to<W: Write>(w: &mut W, records: &[Arc<NetworkRecord>]) -> io::Result<()> {
    for (idx, rec) in records.iter().enumerate() {
        if idx > 0 {
            w.write_all(
                b"\n================================================================================\n\n",
            )?;
        }
        writeln!(w, "#{} [{}] {}", idx + 1, rec.method, rec.url)?;
        w.write_all(b"\n[Request Headers]\n")?;
        if rec.request_headers.is_empty() {
            w.write_all("(无)\n".as_bytes())?;
        } else {
            for h in &rec.request_headers {
                writeln!(w, "{}: {}", h.name, h.value)?;
            }
        }
        w.write_all(b"\n[cURL]\n")?;
        rec.write_curl_to(w)?;
        w.write_all(b"\n\n[Result]\n")?;
        match export_result_ref(rec) {
            ExportResultRef::None => w.write_all("(无)\n".as_bytes())?,
            ExportResultRef::Borrowed(s) if !s.is_empty() => {
                w.write_all(s.as_bytes())?;
                w.write_all(b"\n")?;
            }
            ExportResultRef::Owned(s) if !s.is_empty() => {
                w.write_all(s.as_bytes())?;
                w.write_all(b"\n")?;
            }
            ExportResultRef::Prefixed { code, body } => {
                write!(w, "[HTTP {code}] ")?;
                w.write_all(body.as_bytes())?;
                w.write_all(b"\n")?;
            }
            _ => w.write_all("(无)\n".as_bytes())?,
        }
    }
    Ok(())
}

/// Single-pass early-stop Excel cell writer: strips XML 1.0 illegal control characters and aborts
/// immediately on UTF-16 code unit 32,768 without scanning or copying the tail of multi-MB strings.
struct ExcelCellSanitizingWriter<'a> {
    out: &'a mut String,
    used_units: usize,
    budget_units: usize,
    cut_byte_idx: Option<usize>,
    truncated: bool,
}

impl<'a> ExcelCellSanitizingWriter<'a> {
    fn new(out: &'a mut String) -> Self {
        out.clear();
        let suffix_units: usize = EXCEL_TRUNCATE_SUFFIX.chars().map(char::len_utf16).sum();
        Self {
            out,
            used_units: 0,
            budget_units: EXCEL_MAX_CELL_UTF16.saturating_sub(suffix_units),
            cut_byte_idx: None,
            truncated: false,
        }
    }
}

impl std::fmt::Write for ExcelCellSanitizingWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        if self.truncated {
            return Err(std::fmt::Error);
        }
        for ch in s.chars() {
            if ch.is_control() && !matches!(ch, '\t' | '\n' | '\r') {
                continue;
            }
            let units = ch.len_utf16();
            if self.used_units + units > EXCEL_MAX_CELL_UTF16 {
                let cut = self.cut_byte_idx.unwrap_or(self.out.len());
                self.out.truncate(cut);
                self.out.push_str(EXCEL_TRUNCATE_SUFFIX);
                self.truncated = true;
                return Err(std::fmt::Error);
            }
            if self.cut_byte_idx.is_none() && self.used_units + units > self.budget_units {
                self.cut_byte_idx = Some(self.out.len());
            }
            self.out.push(ch);
            self.used_units += units;
        }
        Ok(())
    }
}

/// Single-pass early-stop Excel cell sanitizer into a caller-reused buffer.
pub fn sanitize_excel_cell_into(raw: &str, out: &mut String) {
    let mut writer = ExcelCellSanitizingWriter::new(out);
    let _ = writer.write_str(raw);
}

/// Bounded streaming cURL writer for Excel cells: aborts immediately once 32,767 UTF-16 code units
/// are filled and never scans past the bounded prefix of multi-MB request bodies.
pub fn write_curl_bounded(rec: &NetworkRecord, out: &mut String) {
    let mut writer = ExcelCellSanitizingWriter::new(out);
    let _ = rec.write_curl_bounded_fmt(&mut writer, EXCEL_CURL_SCAN_CAP_BYTES);
}

fn write_headers_excel_into(rec: &NetworkRecord, out: &mut String) {
    let mut writer = ExcelCellSanitizingWriter::new(out);
    for (idx, h) in rec.request_headers.iter().enumerate() {
        if idx > 0 && writer.write_char('\n').is_err() {
            break;
        }
        if writer.write_str(&h.name).is_err()
            || writer.write_str(": ").is_err()
            || writer.write_str(&h.value).is_err()
        {
            break;
        }
    }
}

fn write_result_excel_into(rec: &NetworkRecord, out: &mut String) {
    let mut writer = ExcelCellSanitizingWriter::new(out);
    match export_result_ref(rec) {
        ExportResultRef::None => {}
        ExportResultRef::Borrowed(s) => {
            let _ = writer.write_str(s);
        }
        ExportResultRef::Owned(s) => {
            let _ = writer.write_str(&s);
        }
        ExportResultRef::Prefixed { code, body } => {
            if write!(writer, "[HTTP {code}] ").is_ok() {
                let _ = writer.write_str(body);
            }
        }
    }
}

pub fn write_export_xlsx(path: &Path, records: &[Arc<NetworkRecord>]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("创建 Excel 文件失败: {e}"))?;
    let buf_writer = BufWriter::with_capacity(STREAM_BUF_CAPACITY, file);

    let mut workbook = Workbook::new();
    workbook
        .save_to_writer_start(buf_writer)
        .map_err(|e| format!("启动流式 Excel 导出失败: {e}"))?;
    let worksheet = workbook
        .add_worksheet_with_streaming()
        .map_err(|e| format!("创建流式工作表失败: {e}"))?;
    worksheet
        .set_name("Network Requests")
        .map_err(|e| format!("初始化工作表失败: {e}"))?;
    worksheet
        .set_freeze_panes(1, 0)
        .map_err(|e| format!("冻结表头失败: {e}"))?;

    let header_fmt = Format::new()
        .set_bold()
        .set_align(FormatAlign::VerticalCenter)
        .set_background_color(Color::RGB(0xEEF2F7));
    let cell_fmt = Format::new().set_text_wrap().set_align(FormatAlign::Top);

    let columns: [(&str, f64); 5] = [
        ("method", 10.0),
        ("url", 48.0),
        ("curl", 56.0),
        ("request_headers", 42.0),
        ("result", 64.0),
    ];
    for (col_idx, (_, width)) in columns.iter().enumerate() {
        worksheet
            .set_column_width(col_idx as u16, *width)
            .map_err(|e| format!("设置列宽失败: {e}"))?;
    }
    for (col_idx, (title, _)) in columns.iter().enumerate() {
        worksheet
            .write_string_with_format(0, col_idx as u16, *title, &header_fmt)
            .map_err(|e| format!("写入表头失败: {e}"))?;
    }

    let mut cell_buf = String::with_capacity(32 * 1024 + 256);
    for (idx, rec) in records.iter().enumerate() {
        let row = (idx + 1) as u32;

        sanitize_excel_cell_into(&rec.method, &mut cell_buf);
        worksheet
            .write_string_with_format(row, 0, &cell_buf, &cell_fmt)
            .map_err(|e| format!("写入第 {row} 行 method 失败: {e}"))?;

        sanitize_excel_cell_into(&rec.url, &mut cell_buf);
        worksheet
            .write_string_with_format(row, 1, &cell_buf, &cell_fmt)
            .map_err(|e| format!("写入第 {row} 行 url 失败: {e}"))?;

        write_curl_bounded(rec, &mut cell_buf);
        worksheet
            .write_string_with_format(row, 2, &cell_buf, &cell_fmt)
            .map_err(|e| format!("写入第 {row} 行 curl 失败: {e}"))?;

        write_headers_excel_into(rec, &mut cell_buf);
        worksheet
            .write_string_with_format(row, 3, &cell_buf, &cell_fmt)
            .map_err(|e| format!("写入第 {row} 行 headers 失败: {e}"))?;

        write_result_excel_into(rec, &mut cell_buf);
        worksheet
            .write_string_with_format(row, 4, &cell_buf, &cell_fmt)
            .map_err(|e| format!("写入第 {row} 行 result 失败: {e}"))?;
    }

    workbook
        .save_to_writer_finish()
        .map_err(|e| format!("保存 Excel 文件失败: {e}"))
}

pub fn write_export_file(path: &Path, req: &ExportRequest) -> Result<usize, String> {
    match req.format {
        NetworkExportFormat::Json => {
            let file = File::create(path).map_err(|e| format!("创建文件失败: {e}"))?;
            let mut writer = BufWriter::with_capacity(STREAM_BUF_CAPACITY, file);
            write_export_json_to(&mut writer, &req.records)
                .and_then(|()| writer.flush())
                .map_err(|e| format!("JSON 流式写出失败: {e}"))?;
        }
        NetworkExportFormat::Txt => {
            let file = File::create(path).map_err(|e| format!("创建文件失败: {e}"))?;
            let mut writer = BufWriter::with_capacity(STREAM_BUF_CAPACITY, file);
            write_export_txt_to(&mut writer, &req.records)
                .and_then(|()| writer.flush())
                .map_err(|e| format!("TXT 流式写出失败: {e}"))?;
        }
        NetworkExportFormat::Excel => {
            write_export_xlsx(path, &req.records)?;
        }
    }
    Ok(req.records.len())
}

pub fn resolve_export_dir(
    home: Option<&Path>,
    userprofile: Option<&Path>,
    cwd: PathBuf,
) -> PathBuf {
    for base in [home, userprofile].into_iter().flatten() {
        let downloads = base.join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
        if base.is_dir() {
            return base.to_path_buf();
        }
    }
    cwd
}

pub fn default_export_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let userprofile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    resolve_export_dir(home.as_deref(), userprofile.as_deref(), cwd)
}
