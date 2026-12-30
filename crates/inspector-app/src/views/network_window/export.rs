use super::NetworkWindowView;
use super::store::NetworkWindowStore;
use crate::views::popover_surface;
use crate::views::theme::GlassPalette;
use gpui::{
    Anchor, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, div, point,
    prelude::FluentBuilder as _, px,
};
use inspector_protocol::{HttpHeader, NetworkRecord, NetworkState};
use rust_xlsxwriter::{Color, Format, FormatAlign, Workbook};
use serde::Serialize;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const EXCEL_MAX_CELL_UTF16: usize = 32_767;
const EXCEL_TRUNCATE_SUFFIX: &str = "\n...[已截断：超出 Excel 单单元格 32,767 字符上限]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum NetworkExportFormat {
    #[default]
    Json,
    Txt,
    Excel,
}

impl NetworkExportFormat {
    pub(super) const ALL: [Self; 3] = [Self::Json, Self::Txt, Self::Excel];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Txt => "TXT",
            Self::Excel => "Excel",
        }
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Txt => "txt",
            Self::Excel => "xlsx",
        }
    }

    pub(super) fn button_id(self) -> &'static str {
        match self {
            Self::Json => "btn-net-export-fmt-json",
            Self::Txt => "btn-net-export-fmt-txt",
            Self::Excel => "btn-net-export-fmt-xlsx",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NetworkExportMode {
    Visible,
    All,
    Success,
    Failed,
}

impl NetworkExportMode {
    pub(super) fn filename_suffix(self) -> &'static str {
        match self {
            Self::Visible => "-visible",
            Self::All => "",
            Self::Success => "-success",
            Self::Failed => "-failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecordOutcome {
    Success,
    Failed,
    Pending,
    Other,
}

/// Classifies a captured request:
/// - `Failed`: transport/runtime failure (`NetworkState::Failed` or `error.is_some()`) or HTTP 4xx/5xx.
/// - `Success`: HTTP 2xx/3xx with no transport failure.
/// - `Pending`: in-flight / no status code yet (included in `All` and matching `Visible` only).
/// - `Other`: any other status code (e.g. 1xx).
pub(super) fn classify_outcome(rec: &NetworkRecord) -> RecordOutcome {
    if rec.state == NetworkState::Failed
        || rec.error.is_some()
        || rec.status_code.is_some_and(|code| code >= 400)
    {
        return RecordOutcome::Failed;
    }
    if rec
        .status_code
        .is_some_and(|code| (200..400).contains(&code))
    {
        return RecordOutcome::Success;
    }
    if rec.state == NetworkState::Pending || rec.status_code.is_none() {
        return RecordOutcome::Pending;
    }
    RecordOutcome::Other
}

pub(super) fn count_outcomes(records: &[Arc<NetworkRecord>]) -> (usize, usize) {
    let mut success = 0usize;
    let mut failed = 0usize;
    for rec in records {
        match classify_outcome(rec) {
            RecordOutcome::Success => success += 1,
            RecordOutcome::Failed => failed += 1,
            RecordOutcome::Pending | RecordOutcome::Other => {}
        }
    }
    (success, failed)
}

/// Selects records for the chosen export mode while preserving newest-first panel order.
pub(super) fn select_records_for_export(
    mode: NetworkExportMode,
    live_records: &[Arc<NetworkRecord>],
    visible_records: &[Arc<NetworkRecord>],
) -> Vec<Arc<NetworkRecord>> {
    match mode {
        NetworkExportMode::Visible => visible_records.to_vec(),
        NetworkExportMode::All => live_records.to_vec(),
        NetworkExportMode::Success => live_records
            .iter()
            .filter(|rec| classify_outcome(rec) == RecordOutcome::Success)
            .cloned()
            .collect(),
        NetworkExportMode::Failed => live_records
            .iter()
            .filter(|rec| classify_outcome(rec) == RecordOutcome::Failed)
            .cloned()
            .collect(),
    }
}

/// Minimal 5-field exported record shared identically across JSON, TXT, and Excel (.xlsx).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ExportedNetworkItem {
    pub(super) method: String,
    pub(super) url: String,
    pub(super) curl: String,
    pub(super) request_headers: Vec<HttpHeader>,
    pub(super) result: Option<String>,
}

fn build_export_result(rec: &NetworkRecord) -> Option<String> {
    if let Some(err) = rec.error.as_deref().filter(|s| !s.is_empty()) {
        return Some(match rec.status_code {
            Some(code) => format!("[HTTP {code}] {err}"),
            None => err.to_string(),
        });
    }

    let body = if rec.response_body_binary {
        rec.binary_response_summary()
    } else {
        rec.response_body.clone()
    };

    if rec.state == NetworkState::Failed {
        return Some(match (rec.status_code, body.filter(|b| !b.is_empty())) {
            (Some(code), Some(b)) => format!("[HTTP {code}] {b}"),
            (Some(code), None) => format!("[HTTP {code}]"),
            (None, Some(b)) => b,
            (None, None) => "Request failed".to_string(),
        });
    }

    if let Some(code) = rec.status_code {
        if code >= 400 {
            return Some(match body.filter(|b| !b.is_empty()) {
                Some(b) => format!("[HTTP {code}] {b}"),
                None => format!("[HTTP {code}]"),
            });
        }
        return body;
    }

    None
}

pub(super) fn build_export_items(records: &[Arc<NetworkRecord>]) -> Vec<ExportedNetworkItem> {
    records
        .iter()
        .map(|rec| ExportedNetworkItem {
            method: rec.method.clone(),
            url: rec.url.clone(),
            curl: rec.format_curl(),
            request_headers: rec.request_headers.clone(),
            result: build_export_result(rec),
        })
        .collect()
}

fn format_headers_multiline(headers: &[HttpHeader]) -> String {
    headers
        .iter()
        .map(|h| format!("{}: {}", h.name, h.value))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn serialize_export_json(records: &[Arc<NetworkRecord>]) -> serde_json::Result<String> {
    let items = build_export_items(records);
    serde_json::to_string_pretty(&items)
}

pub(super) fn serialize_export_txt(records: &[Arc<NetworkRecord>]) -> String {
    let items = build_export_items(records);
    let mut out = String::new();
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str("\n================================================================================\n\n");
        }
        let _ = writeln!(out, "#{} [{}] {}", idx + 1, item.method, item.url);
        out.push_str("\n[Request Headers]\n");
        if item.request_headers.is_empty() {
            out.push_str("(无)\n");
        } else {
            out.push_str(&format_headers_multiline(&item.request_headers));
            out.push('\n');
        }
        out.push_str("\n[cURL]\n");
        out.push_str(&item.curl);
        out.push('\n');
        out.push_str("\n[Result]\n");
        match item.result.as_deref() {
            Some(r) if !r.is_empty() => {
                out.push_str(r);
                out.push('\n');
            }
            _ => out.push_str("(无)\n"),
        }
    }
    out
}

/// Strips XML 1.0 illegal control characters and enforces Excel's 32,767 UTF-16 code-unit cell cap.
fn sanitize_excel_cell(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| matches!(c, '\t' | '\n' | '\r') || !c.is_control())
        .collect();
    let total_units: usize = cleaned.chars().map(char::len_utf16).sum();
    if total_units <= EXCEL_MAX_CELL_UTF16 {
        return cleaned;
    }
    let suffix_units: usize = EXCEL_TRUNCATE_SUFFIX.chars().map(char::len_utf16).sum();
    let budget = EXCEL_MAX_CELL_UTF16.saturating_sub(suffix_units);
    let mut out = String::with_capacity(budget + EXCEL_TRUNCATE_SUFFIX.len());
    let mut used = 0usize;
    for ch in cleaned.chars() {
        let len = ch.len_utf16();
        if used + len > budget {
            break;
        }
        out.push(ch);
        used += len;
    }
    out.push_str(EXCEL_TRUNCATE_SUFFIX);
    out
}

pub(super) fn write_export_xlsx(path: &Path, records: &[Arc<NetworkRecord>]) -> Result<(), String> {
    let items = build_export_items(records);
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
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
    for (col_idx, (title, width)) in columns.into_iter().enumerate() {
        let col = col_idx as u16;
        worksheet
            .set_column_width(col, width)
            .map_err(|e| format!("设置列宽失败: {e}"))?;
        worksheet
            .write_string_with_format(0, col, title, &header_fmt)
            .map_err(|e| format!("写入表头失败: {e}"))?;
    }

    for (idx, item) in items.iter().enumerate() {
        let row = (idx + 1) as u32;
        let headers_text = format_headers_multiline(&item.request_headers);
        let result_text = item.result.as_deref().unwrap_or("");
        let values = [
            sanitize_excel_cell(&item.method),
            sanitize_excel_cell(&item.url),
            sanitize_excel_cell(&item.curl),
            sanitize_excel_cell(&headers_text),
            sanitize_excel_cell(result_text),
        ];
        for (col_idx, val) in values.iter().enumerate() {
            worksheet
                .write_string_with_format(row, col_idx as u16, val, &cell_fmt)
                .map_err(|e| format!("写入第 {row} 行失败: {e}"))?;
        }
    }

    workbook
        .save(path)
        .map_err(|e| format!("保存 Excel 文件失败: {e}"))
}

pub(super) struct ExportRequest {
    pub(super) format: NetworkExportFormat,
    pub(super) records: Vec<Arc<NetworkRecord>>,
}

pub(super) fn write_export_file(path: &Path, req: &ExportRequest) -> Result<usize, String> {
    match req.format {
        NetworkExportFormat::Json => {
            let json =
                serialize_export_json(&req.records).map_err(|e| format!("JSON 序列化失败: {e}"))?;
            std::fs::write(path, json.as_bytes()).map_err(|e| format!("写入文件失败: {e}"))?;
        }
        NetworkExportFormat::Txt => {
            let txt = serialize_export_txt(&req.records);
            std::fs::write(path, txt.as_bytes()).map_err(|e| format!("写入文件失败: {e}"))?;
        }
        NetworkExportFormat::Excel => {
            write_export_xlsx(path, &req.records)?;
        }
    }
    Ok(req.records.len())
}

pub(super) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Uses the timezone offset reported by captured device records so suggested filenames align with
/// the timestamps rendered in the panel.
pub(super) fn infer_tz_offset_ms(records: &[Arc<NetworkRecord>]) -> i32 {
    records
        .iter()
        .find_map(|r| (r.tz_offset_ms != 0).then_some(r.tz_offset_ms))
        .unwrap_or(0)
}

pub(super) fn default_export_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(home);
        let downloads = home_path.join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
        if home_path.is_dir() {
            return home_path;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub(super) fn suggested_export_filename(
    package_name: Option<&str>,
    mode: NetworkExportMode,
    format: NetworkExportFormat,
    now_ms: i64,
    tz_offset_ms: i32,
) -> String {
    let pkg = package_name
        .map(sanitize_filename_segment)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "capture".to_string());
    let suffix = mode.filename_suffix();
    let ts = format_filename_timestamp(now_ms, tz_offset_ms);
    let ext = format.extension();
    format!("network-{pkg}{suffix}-{ts}.{ext}")
}

fn sanitize_filename_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out.trim_matches(|c| c == '.' || c == '_').to_string()
}

/// Converts days since 1970-01-01 to proleptic Gregorian `(year, month, day)`.
/// Algorithm by Howard Hinnant (`civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    (y, m as u32, d as u32)
}

fn format_filename_timestamp(epoch_ms: i64, tz_offset_ms: i32) -> String {
    let local_ms = epoch_ms.saturating_add(tz_offset_ms as i64);
    let total_secs = local_ms.div_euclid(1000);
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400) as u32;
    let (y, mo, d) = civil_from_days(days);
    let h = secs_of_day / 3600;
    let mi = (secs_of_day % 3600) / 60;
    let s = secs_of_day % 60;
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

pub(super) struct ExportMenuState {
    pub(super) open: bool,
    pub(super) enabled: bool,
    pub(super) format: NetworkExportFormat,
    pub(super) show_visible: bool,
    pub(super) visible_desc: String,
    pub(super) visible_count: usize,
    pub(super) all_count: usize,
    pub(super) success_count: usize,
    pub(super) failed_count: usize,
}

fn render_format_selector_row(
    p: GlassPalette,
    active_format: NetworkExportFormat,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    div()
        .px_2p5()
        .py_1p5()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_secondary)
                .child("格式"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_0p5()
                .p_0p5()
                .rounded_full()
                .bg(p.segment_track_bg)
                .border_1()
                .border_color(p.border_hairline)
                .children(NetworkExportFormat::ALL.into_iter().map(|fmt| {
                    let active = fmt == active_format;
                    let id = fmt.button_id();
                    div()
                        .id(id)
                        .role(Role::Button)
                        .accessibility_id(id)
                        .aria_label(format!("导出格式 {}", fmt.label()))
                        .px_2()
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
                            this.store.export_format = fmt;
                            cx.notify();
                        }))
                        .child(fmt.label())
                })),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn menu_option_row(
    p: GlassPalette,
    id: &'static str,
    title: &'static str,
    subtitle: String,
    count: usize,
    badge_style: (gpui::Rgba, gpui::Rgba, gpui::Rgba),
    mode: NetworkExportMode,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    let enabled = count > 0;
    let count_text = format!("{count} 条");
    let aria = format!("{title} ({count_text})");
    let (b_bg, b_border, b_fg) = badge_style;

    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(aria)
        .px_2p5()
        .py_1p5()
        .rounded(px(9.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_export(mode, cx);
                }))
        })
        .when(!enabled, |d| d.opacity(0.45))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if enabled {
                            p.text_primary
                        } else {
                            p.text_tertiary
                        })
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .truncate()
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_full()
                .bg(b_bg)
                .border_1()
                .border_color(b_border)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(b_fg)
                .child(count_text),
        )
        .into_any_element()
}

pub(super) fn render_export_control(
    p: GlassPalette,
    store: &NetworkWindowStore,
    live_records: &[Arc<NetworkRecord>],
    enabled: bool,
    shown_count: usize,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    let (success_count, failed_count) = if store.show_export_menu {
        count_outcomes(live_records)
    } else {
        (0, 0)
    };
    let state = ExportMenuState {
        open: store.show_export_menu,
        enabled,
        format: store.export_format,
        show_visible: store.is_view_filtered_or_pinned(),
        visible_desc: store.visible_filter_summary(),
        visible_count: shown_count,
        all_count: live_records.len(),
        success_count,
        failed_count,
    };
    let enabled = state.enabled;
    let was_open = state.open;
    let trigger = div()
        .id("btn-net-export")
        .role(Role::Button)
        .accessibility_id("btn-net-export")
        .aria_label("导出网络请求")
        .px_3()
        .py_1()
        .rounded_full()
        .border_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .when(enabled, |d| {
            d.bg(p.accent_soft_bg)
                .border_color(p.accent_soft_border)
                .text_color(p.accent_text)
                .shadow(p.pill_shadows())
                .cursor_pointer()
                .hover(move |s| s.bg(p.accent_soft_border).border_color(p.border_accent))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        // Guard against capture-phase `on_mouse_down_out` having already dismissed
                        // the popover earlier in the same mouse-down event.
                        if this.store.show_export_menu == was_open {
                            this.store.show_export_menu = !was_open;
                            cx.notify();
                        }
                    }),
                )
                .on_click(cx.listener(|this, ev, _, cx| {
                    if !matches!(ev, ClickEvent::Mouse(_)) {
                        this.store.show_export_menu = !this.store.show_export_menu;
                        cx.notify();
                    }
                }))
        })
        .when(!enabled, |d| {
            d.bg(p.pill_disabled_bg)
                .border_color(p.border_hairline)
                .text_color(p.text_tertiary)
        })
        .child(SharedString::from("导出 ▾"));

    let popover = (enabled && state.open).then(|| {
        let mut menu = div()
            .id("net-export-menu")
            .role(Role::Group)
            .accessibility_id("net-export-menu")
            .aria_label("导出选项")
            .w(px(276.0))
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(render_format_selector_row(p, state.format, cx))
            .child(div().my_0p5().h(px(1.0)).w_full().bg(p.divider));

        if state.show_visible {
            menu = menu
                .child(menu_option_row(
                    p,
                    "btn-net-export-visible",
                    "导出当前可见",
                    state.visible_desc,
                    state.visible_count,
                    (p.accent_soft_bg, p.accent_soft_border, p.accent_text),
                    NetworkExportMode::Visible,
                    cx,
                ))
                .child(div().my_0p5().h(px(1.0)).w_full().bg(p.divider));
        }

        menu = menu
            .child(menu_option_row(
                p,
                "btn-net-export-all",
                "导出全部",
                "含成功、失败与请求中".to_string(),
                state.all_count,
                (p.subcard_bg, p.border_hairline, p.text_secondary),
                NetworkExportMode::All,
                cx,
            ))
            .child(menu_option_row(
                p,
                "btn-net-export-success",
                "导出仅成功",
                "HTTP 2xx / 3xx 且无异常".to_string(),
                state.success_count,
                (p.green_soft_bg, p.green_soft_border, p.green_text),
                NetworkExportMode::Success,
                cx,
            ))
            .child(menu_option_row(
                p,
                "btn-net-export-failed",
                "导出仅失败",
                "ERR 异常或 HTTP 4xx / 5xx".to_string(),
                state.failed_count,
                (p.red_soft_bg, p.red_soft_border, p.red_text),
                NetworkExportMode::Failed,
                cx,
            ));

        div().absolute().right_0().top_full().child(popover_surface(
            p,
            Anchor::TopRight,
            point(px(0.0), px(6.0)),
            menu,
            cx.listener(|this, _, _, cx| {
                this.store.show_export_menu = false;
                cx.notify();
            }),
        ))
    });

    div()
        .relative()
        .child(trigger)
        .children(popover)
        .into_any_element()
}

pub(super) fn render_reveal_export_btn(
    p: GlassPalette,
    export_path: PathBuf,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    div()
        .id("btn-net-reveal-export")
        .role(Role::Button)
        .accessibility_id("btn-net-reveal-export")
        .aria_label("在 Finder 中显示")
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(p.accent_soft_bg)
        .border_1()
        .border_color(p.accent_soft_border)
        .hover(move |s| s.border_color(p.border_accent))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.accent_text)
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.reveal_path(&export_path);
        }))
        .child("在 Finder 中显示")
        .into_any_element()
}

impl NetworkWindowView {
    pub(super) fn start_export(&mut self, mode: NetworkExportMode, cx: &mut Context<Self>) {
        self.store.show_export_menu = false;
        let format = self.store.export_format;
        let (live_records, package_name) = {
            let app_ref = self.app.read(cx);
            let pkg = app_ref
                .selected_process_idx
                .and_then(|i| app_ref.processes.get(i))
                .map(|p| p.package_name.clone())
                .or_else(|| app_ref.snapshot.as_ref().map(|s| s.package_name.clone()));
            (app_ref.network_records_snapshot(), pkg)
        };

        let visible_records = if mode == NetworkExportMode::Visible {
            self.store.current_visible_records(&live_records)
        } else {
            Vec::new()
        };
        let records = select_records_for_export(mode, &live_records, &visible_records);
        if records.is_empty() {
            self.store.set_toast("当前无可导出的网络请求记录", true);
            cx.notify();
            return;
        }

        let exported_at_ms = now_epoch_ms();
        let tz_offset_ms = infer_tz_offset_ms(&records);
        let suggested = suggested_export_filename(
            package_name.as_deref(),
            mode,
            format,
            exported_at_ms,
            tz_offset_ms,
        );
        let default_dir = default_export_dir();
        let req = ExportRequest { format, records };

        cx.notify();
        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension(format.extension());
            }
            let write_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { write_export_file(&write_path, &req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(count) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        this.store.set_export_success_toast(
                            format!("✓ 已导出 {count} 条请求至 {name}"),
                            path,
                        );
                    }
                    Err(err) => this.store.set_toast(format!("导出失败: {err}"), true),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_record(
        id: u64,
        state: NetworkState,
        status_code: Option<u16>,
        error: Option<&str>,
    ) -> Arc<NetworkRecord> {
        Arc::new(NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_123 + id as i64 * 1000,
            tz_offset_ms: 28_800_000, // +08:00
            duration_ms: (state != NetworkState::Pending).then_some(42),
            state,
            stack: "OkHttp".into(),
            method: "POST".into(),
            url: format!("https://api.example.com/v1/item/{id}"),
            request_headers: vec![HttpHeader {
                name: "Authorization".into(),
                value: "Bearer secret-token".into(),
            }],
            request_headers_stage: Default::default(),
            request_body: Some(r#"{"k":"v"}"#.into()),
            request_body_bytes: 9,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: Some("application/json".into()),
            status_code,
            status_message: status_code.map(|c| format!("Status {c}")),
            response_headers: vec![HttpHeader {
                name: "content-type".into(),
                value: "application/json".into(),
            }],
            response_body: Some(r#"{"ok":true}"#.into()),
            response_body_bytes: 11,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: error.map(str::to_string),
            delta_update: true,
        })
    }

    #[test]
    fn classifies_success_failed_pending_and_other_outcomes() {
        assert_eq!(
            classify_outcome(&make_record(1, NetworkState::Completed, Some(200), None)),
            RecordOutcome::Success
        );
        assert_eq!(
            classify_outcome(&make_record(2, NetworkState::Completed, Some(304), None)),
            RecordOutcome::Success
        );
        assert_eq!(
            classify_outcome(&make_record(3, NetworkState::Completed, Some(404), None)),
            RecordOutcome::Failed
        );
        assert_eq!(
            classify_outcome(&make_record(4, NetworkState::Completed, Some(500), None)),
            RecordOutcome::Failed
        );
        assert_eq!(
            classify_outcome(&make_record(
                5,
                NetworkState::Failed,
                None,
                Some("ConnectException")
            )),
            RecordOutcome::Failed
        );
        assert_eq!(
            classify_outcome(&make_record(
                6,
                NetworkState::Completed,
                Some(200),
                Some("EOF while reading body")
            )),
            RecordOutcome::Failed
        );
        assert_eq!(
            classify_outcome(&make_record(7, NetworkState::Pending, None, None)),
            RecordOutcome::Pending
        );
        assert_eq!(
            classify_outcome(&make_record(8, NetworkState::Completed, Some(101), None)),
            RecordOutcome::Other
        );
    }

    #[test]
    fn selects_records_per_mode_preserving_newest_first_order() {
        let r5_err = make_record(5, NetworkState::Failed, None, Some("timeout"));
        let r4_500 = make_record(4, NetworkState::Completed, Some(500), None);
        let r3_pending = make_record(3, NetworkState::Pending, None, None);
        let r2_302 = make_record(2, NetworkState::Completed, Some(302), None);
        let r1_200 = make_record(1, NetworkState::Completed, Some(200), None);
        let live = vec![
            r5_err.clone(),
            r4_500.clone(),
            r3_pending.clone(),
            r2_302.clone(),
            r1_200.clone(),
        ];
        let visible = vec![r5_err, r1_200];

        assert_eq!(count_outcomes(&live), (2, 2));

        let ids = |recs: Vec<Arc<NetworkRecord>>| -> Vec<u64> {
            recs.into_iter().map(|r| r.request_id).collect()
        };
        assert_eq!(
            ids(select_records_for_export(
                NetworkExportMode::All,
                &live,
                &visible
            )),
            vec![5, 4, 3, 2, 1]
        );
        assert_eq!(
            ids(select_records_for_export(
                NetworkExportMode::Success,
                &live,
                &visible
            )),
            vec![2, 1]
        );
        assert_eq!(
            ids(select_records_for_export(
                NetworkExportMode::Failed,
                &live,
                &visible
            )),
            vec![5, 4]
        );
        assert_eq!(
            ids(select_records_for_export(
                NetworkExportMode::Visible,
                &live,
                &visible
            )),
            vec![5, 1]
        );
    }

    #[test]
    fn builds_five_field_json_array_with_expected_result_semantics() {
        let r4_err = make_record(4, NetworkState::Failed, None, Some("ConnectException"));
        let r3_500 = make_record(3, NetworkState::Completed, Some(500), None);
        let mut r2_bin = (*make_record(2, NetworkState::Completed, Some(200), None)).clone();
        r2_bin.response_body = None;
        r2_bin.response_body_binary = true;
        r2_bin.response_body_bytes = 2048;
        r2_bin.response_content_type = Some("image/png".into());
        let r2_bin = Arc::new(r2_bin);
        let r1_200 = make_record(1, NetworkState::Completed, Some(200), None);

        let json_str = serialize_export_json(&[r4_err, r3_500, r2_bin, r1_200]).expect("serialize");
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
        let arr = parsed.as_array().expect("top-level JSON array");
        assert_eq!(arr.len(), 4);

        // Exactly 5 keys per item
        let mut keys: Vec<&str> = arr[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec!["curl", "method", "request_headers", "result", "url"]
        );

        assert_eq!(arr[0]["result"], "ConnectException");
        assert_eq!(arr[1]["result"], r#"[HTTP 500] {"ok":true}"#);
        assert_eq!(
            arr[2]["result"],
            "[binary image/png, 2.0 KB — 二进制内容不直接展开]"
        );
        assert_eq!(arr[3]["result"], r#"{"ok":true}"#);
        assert_eq!(arr[3]["request_headers"][0]["value"], "Bearer secret-token");
        assert!(
            arr[3]["curl"]
                .as_str()
                .unwrap()
                .contains("curl --request POST")
        );
    }

    #[test]
    fn serializes_txt_with_sections_and_sanitizes_filenames_per_format() {
        let r2 = make_record(2, NetworkState::Failed, None, Some("ConnectException"));
        let r1 = make_record(1, NetworkState::Completed, Some(200), None);
        let txt = serialize_export_txt(&[r2, r1]);
        assert!(txt.contains("#1 [POST] https://api.example.com/v1/item/2"));
        assert!(txt.contains("[Request Headers]\nAuthorization: Bearer secret-token"));
        assert!(txt.contains("[cURL]\ncurl --request POST"));
        assert!(txt.contains("[Result]\nConnectException"));
        assert!(txt.contains(
            "================================================================================"
        ));
        assert!(txt.contains("#2 [POST] https://api.example.com/v1/item/1"));
        assert!(txt.contains("[Result]\n{\"ok\":true}"));

        assert_eq!(
            suggested_export_filename(
                Some("com.vanso.music/wsdebug"),
                NetworkExportMode::Failed,
                NetworkExportFormat::Excel,
                1_700_000_000_123,
                28_800_000
            ),
            "network-com.vanso.music_wsdebug-failed-20231115-061320.xlsx"
        );
        assert_eq!(
            suggested_export_filename(
                None,
                NetworkExportMode::All,
                NetworkExportFormat::Txt,
                1_700_000_000_123,
                0
            ),
            "network-capture-20231114-221320.txt"
        );
    }

    #[test]
    fn writes_valid_json_txt_and_native_xlsx_including_oversized_cell_truncation() {
        let dir = std::env::temp_dir().join(format!(
            "aui_net_export_formats_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        let mut huge_rec = (*make_record(1, NetworkState::Completed, Some(200), None)).clone();
        // Exceed Excel 32,767-char cell limit and include illegal XML control char
        huge_rec.response_body = Some(format!("prefix\u{0000}{}", "a".repeat(40_000)));
        let huge_rec = Arc::new(huge_rec);

        // Verify Excel sanitizer bounds UTF-16 length and removes control bytes
        let sanitized = sanitize_excel_cell(huge_rec.response_body.as_deref().unwrap());
        assert!(!sanitized.contains('\u{0000}'));
        assert!(sanitized.ends_with(EXCEL_TRUNCATE_SUFFIX));
        let utf16_len: usize = sanitized.chars().map(char::len_utf16).sum();
        assert!(utf16_len <= EXCEL_MAX_CELL_UTF16);

        for (fmt, name) in [
            (NetworkExportFormat::Json, "out.json"),
            (NetworkExportFormat::Txt, "out.txt"),
            (NetworkExportFormat::Excel, "out.xlsx"),
        ] {
            let path = dir.join(name);
            let req = ExportRequest {
                format: fmt,
                records: vec![huge_rec.clone()],
            };
            let count = write_export_file(&path, &req).expect("write export file");
            assert_eq!(count, 1);
            let bytes = std::fs::read(&path).expect("read exported file");
            assert!(!bytes.is_empty());
            if fmt == NetworkExportFormat::Excel {
                // Native .xlsx is a ZIP archive starting with PK\x03\x04
                assert!(bytes.starts_with(b"PK\x03\x04"));
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
