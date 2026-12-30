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
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) const EXPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NetworkExportMode {
    Visible,
    All,
    Success,
    Failed,
}

impl NetworkExportMode {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::All => "all",
            Self::Success => "success",
            Self::Failed => "failed",
        }
    }

    pub(super) fn filename_suffix(self) -> &'static str {
        match self {
            Self::Visible => "-visible",
            Self::All => "",
            Self::Success => "-success",
            Self::Failed => "-failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RecordOutcome {
    Success,
    Failed,
    Pending,
    Other,
}

/// Classifies a captured request using the user-confirmed criteria:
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct ExportFilterContext {
    pub(super) method: String,
    pub(super) search: Option<String>,
    pub(super) only_matches: bool,
    pub(super) pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(super) struct ExportSummary {
    pub(super) success: usize,
    pub(super) failed: usize,
    pub(super) pending: usize,
    pub(super) other: usize,
}

#[derive(Debug, Serialize)]
struct ExportedNetworkRecord<'a> {
    request_id: u64,
    started_at: String,
    started_at_ms: i64,
    tz_offset_ms: i32,
    duration_ms: Option<u64>,
    state: NetworkState,
    outcome: RecordOutcome,
    stack: &'a str,
    method: &'a str,
    url: &'a str,
    curl: String,
    request_headers: &'a [HttpHeader],
    request_body: Option<&'a str>,
    request_body_bytes: u64,
    request_body_truncated: bool,
    request_body_binary: bool,
    request_content_type: Option<&'a str>,
    status_code: Option<u16>,
    status_message: Option<&'a str>,
    response_headers: &'a [HttpHeader],
    response_body: Option<&'a str>,
    response_body_bytes: u64,
    response_body_truncated: bool,
    response_body_binary: bool,
    response_content_type: Option<&'a str>,
    error: Option<&'a str>,
}

#[derive(Debug, Serialize)]
struct NetworkExportDocument<'a> {
    schema_version: u32,
    exported_at: String,
    app_version: &'static str,
    package_name: Option<&'a str>,
    pid: Option<u32>,
    export_mode: &'static str,
    filter: Option<&'a ExportFilterContext>,
    total_count: usize,
    summary: ExportSummary,
    records: Vec<ExportedNetworkRecord<'a>>,
}

pub(super) struct ExportRequest {
    pub(super) mode: NetworkExportMode,
    pub(super) records: Vec<Arc<NetworkRecord>>,
    pub(super) package_name: Option<String>,
    pub(super) pid: Option<u32>,
    pub(super) filter: Option<ExportFilterContext>,
    pub(super) exported_at_ms: i64,
    pub(super) tz_offset_ms: i32,
}

pub(super) fn serialize_export_json(req: &ExportRequest) -> serde_json::Result<String> {
    let mut summary = ExportSummary::default();
    let mut exported = Vec::with_capacity(req.records.len());

    for rec in &req.records {
        let outcome = classify_outcome(rec);
        match outcome {
            RecordOutcome::Success => summary.success += 1,
            RecordOutcome::Failed => summary.failed += 1,
            RecordOutcome::Pending => summary.pending += 1,
            RecordOutcome::Other => summary.other += 1,
        }
        exported.push(ExportedNetworkRecord {
            request_id: rec.request_id,
            started_at: format_iso8601_ms(rec.started_at_ms, rec.tz_offset_ms),
            started_at_ms: rec.started_at_ms,
            tz_offset_ms: rec.tz_offset_ms,
            duration_ms: rec.duration_ms,
            state: rec.state,
            outcome,
            stack: &rec.stack,
            method: &rec.method,
            url: &rec.url,
            curl: rec.format_curl(),
            request_headers: &rec.request_headers,
            request_body: rec.request_body.as_deref(),
            request_body_bytes: rec.request_body_bytes,
            request_body_truncated: rec.request_body_truncated,
            request_body_binary: rec.request_body_binary,
            request_content_type: rec.request_content_type.as_deref(),
            status_code: rec.status_code,
            status_message: rec.status_message.as_deref(),
            response_headers: &rec.response_headers,
            response_body: rec.response_body.as_deref(),
            response_body_bytes: rec.response_body_bytes,
            response_body_truncated: rec.response_body_truncated,
            response_body_binary: rec.response_body_binary,
            response_content_type: rec.response_content_type.as_deref(),
            error: rec.error.as_deref(),
        });
    }

    let doc = NetworkExportDocument {
        schema_version: EXPORT_SCHEMA_VERSION,
        exported_at: format_iso8601_ms(req.exported_at_ms, req.tz_offset_ms),
        app_version: env!("CARGO_PKG_VERSION"),
        package_name: req.package_name.as_deref(),
        pid: req.pid,
        export_mode: req.mode.as_str(),
        filter: req.filter.as_ref(),
        total_count: exported.len(),
        summary,
        records: exported,
    };
    serde_json::to_string_pretty(&doc)
}

pub(super) fn write_export_file(path: &Path, req: &ExportRequest) -> Result<usize, String> {
    let json = serialize_export_json(req).map_err(|e| format!("JSON 序列化失败: {e}"))?;
    std::fs::write(path, json.as_bytes()).map_err(|e| format!("写入文件失败: {e}"))?;
    Ok(req.records.len())
}

pub(super) fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Uses the timezone offset reported by captured device records so exported timestamps and
/// suggested filenames align with the timestamps rendered in the panel.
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
    now_ms: i64,
    tz_offset_ms: i32,
) -> String {
    let pkg = package_name
        .map(sanitize_filename_segment)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "capture".to_string());
    let suffix = mode.filename_suffix();
    let ts = format_filename_timestamp(now_ms, tz_offset_ms);
    format!("network-{pkg}{suffix}-{ts}.json")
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

fn split_local_datetime(epoch_ms: i64, tz_offset_ms: i32) -> (i64, u32, u32, u32, u32, u32, u32) {
    let local_ms = epoch_ms.saturating_add(tz_offset_ms as i64);
    let total_secs = local_ms.div_euclid(1000);
    let millis = local_ms.rem_euclid(1000) as u32;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    (year, month, day, hour, minute, second, millis)
}

pub(super) fn format_iso8601_ms(epoch_ms: i64, tz_offset_ms: i32) -> String {
    if epoch_ms <= 0 {
        return String::new();
    }
    let (y, mo, d, h, mi, s, ms) = split_local_datetime(epoch_ms, tz_offset_ms);
    if tz_offset_ms == 0 {
        format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}Z")
    } else {
        let sign = if tz_offset_ms >= 0 { '+' } else { '-' };
        let abs_mins = (tz_offset_ms as i64).abs() / 60_000;
        let tz_h = abs_mins / 60;
        let tz_m = abs_mins % 60;
        format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}{sign}{tz_h:02}:{tz_m:02}")
    }
}

fn format_filename_timestamp(epoch_ms: i64, tz_offset_ms: i32) -> String {
    let (y, mo, d, h, mi, s, _) = split_local_datetime(epoch_ms, tz_offset_ms);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

pub(super) struct ExportMenuState {
    pub(super) open: bool,
    pub(super) enabled: bool,
    pub(super) show_visible: bool,
    pub(super) visible_desc: String,
    pub(super) visible_count: usize,
    pub(super) all_count: usize,
    pub(super) success_count: usize,
    pub(super) failed_count: usize,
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
            .w(px(268.0))
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5();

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
                .child(div().my_1().h(px(1.0)).w_full().bg(p.divider));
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
        let (live_records, package_name, pid) = {
            let app_ref = self.app.read(cx);
            let target = app_ref
                .selected_process_idx
                .and_then(|i| app_ref.processes.get(i))
                .map(|p| (p.package_name.clone(), p.pid))
                .or_else(|| {
                    app_ref
                        .snapshot
                        .as_ref()
                        .map(|s| (s.package_name.clone(), s.pid))
                });
            let (pkg, pid) = target.map_or((None, None), |(p, id)| (Some(p), Some(id)));
            (app_ref.network_records_snapshot(), pkg, pid)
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
        let suggested =
            suggested_export_filename(package_name.as_deref(), mode, exported_at_ms, tz_offset_ms);
        let default_dir = default_export_dir();
        let req = ExportRequest {
            mode,
            records,
            package_name,
            pid,
            filter: (mode == NetworkExportMode::Visible).then(|| self.store.filter_context()),
            exported_at_ms,
            tz_offset_ms,
        };

        cx.notify();
        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension("json");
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
        // Transport error overrides even a 200 status if present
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
        // Panel order: newest first (id 5 -> 1)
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
    fn serializes_structured_json_with_raw_string_bodies_headers_curl_and_metadata() {
        let r2 = make_record(2, NetworkState::Failed, None, Some("ConnectException"));
        let r1 = make_record(1, NetworkState::Completed, Some(200), None);
        let req = ExportRequest {
            mode: NetworkExportMode::Visible,
            records: vec![r2, r1],
            package_name: Some("com.vanso.music.wsdebug".into()),
            pid: Some(25290),
            filter: Some(ExportFilterContext {
                method: "GET".into(),
                search: Some("messages/unread".into()),
                only_matches: true,
                pinned: false,
            }),
            exported_at_ms: 1_700_000_010_000,
            tz_offset_ms: 28_800_000,
        };

        let json_str = serialize_export_json(&req).expect("serialize");
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");

        assert_eq!(parsed["schema_version"], EXPORT_SCHEMA_VERSION);
        assert_eq!(parsed["package_name"], "com.vanso.music.wsdebug");
        assert_eq!(parsed["pid"], 25290);
        assert_eq!(parsed["export_mode"], "visible");
        assert_eq!(parsed["total_count"], 2);
        assert_eq!(parsed["summary"]["failed"], 1);
        assert_eq!(parsed["summary"]["success"], 1);
        assert_eq!(parsed["summary"]["pending"], 0);
        assert_eq!(parsed["filter"]["method"], "GET");
        assert_eq!(parsed["filter"]["search"], "messages/unread");

        let recs = parsed["records"].as_array().unwrap();
        assert_eq!(recs.len(), 2);
        // Preserves newest-first order
        assert_eq!(recs[0]["request_id"], 2);
        assert_eq!(recs[0]["outcome"], "failed");
        assert_eq!(recs[0]["error"], "ConnectException");
        assert_eq!(recs[1]["request_id"], 1);
        assert_eq!(recs[1]["outcome"], "success");
        // Strictly raw string bodies (not parsed nested JSON objects)
        assert!(recs[1]["request_body"].is_string());
        assert_eq!(recs[1]["request_body"], r#"{"k":"v"}"#);
        assert!(recs[1]["response_body"].is_string());
        assert_eq!(recs[1]["response_body"], r#"{"ok":true}"#);
        // Preserves Authorization header verbatim and includes curl
        assert_eq!(
            recs[1]["request_headers"][0]["value"],
            "Bearer secret-token"
        );
        assert!(
            recs[1]["curl"]
                .as_str()
                .unwrap()
                .contains("Authorization: Bearer secret-token")
        );
        // Omits internal delta_update flag
        assert!(recs[1].get("delta_update").is_none());
    }

    #[test]
    fn formats_iso8601_and_sanitizes_suggested_filenames() {
        // 2023-11-14T22:13:20.123Z == 2023-11-15T06:13:20.123+08:00
        assert_eq!(
            format_iso8601_ms(1_700_000_000_123, 0),
            "2023-11-14T22:13:20.123Z"
        );
        assert_eq!(
            format_iso8601_ms(1_700_000_000_123, 28_800_000),
            "2023-11-15T06:13:20.123+08:00"
        );
        // Leap day: 2024-02-29T00:00:00.000Z = 1709164800000 ms
        assert_eq!(
            format_iso8601_ms(1_709_164_800_000, 0),
            "2024-02-29T00:00:00.000Z"
        );

        assert_eq!(
            suggested_export_filename(
                Some("com.vanso.music/wsdebug"),
                NetworkExportMode::Failed,
                1_700_000_000_123,
                28_800_000
            ),
            "network-com.vanso.music_wsdebug-failed-20231115-061320.json"
        );
        assert_eq!(
            suggested_export_filename(None, NetworkExportMode::All, 1_700_000_000_123, 0),
            "network-capture-20231114-221320.json"
        );
    }

    #[test]
    fn writes_valid_json_file_to_disk() {
        let dir = std::env::temp_dir().join(format!("aui_net_export_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("export.json");

        let req = ExportRequest {
            mode: NetworkExportMode::All,
            records: vec![make_record(1, NetworkState::Completed, Some(200), None)],
            package_name: Some("com.example.demo".into()),
            pid: Some(1234),
            filter: None,
            exported_at_ms: 1_700_000_000_000,
            tz_offset_ms: 0,
        };
        let count = write_export_file(&path, &req).expect("write");
        assert_eq!(count, 1);

        let content = std::fs::read_to_string(&path).expect("read");
        let parsed: serde_json::Value = serde_json::from_str(&content).expect("parse");
        assert_eq!(parsed["total_count"], 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
