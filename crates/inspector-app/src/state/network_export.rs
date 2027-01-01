use inspector_protocol::{NetworkRecord, NetworkState};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub use super::network_export_stream::{
    EXCEL_MAX_CELL_UTF16, EXCEL_TRUNCATE_SUFFIX, ExportRequest, NetworkExportFormat,
    STREAM_BUF_CAPACITY, default_export_dir, resolve_export_dir, sanitize_excel_cell_into,
    write_curl_bounded, write_export_file, write_export_json_to, write_export_txt_to,
    write_export_xlsx,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkExportMode {
    Visible,
    All,
    Success,
    Failed,
}

impl NetworkExportMode {
    pub fn filename_suffix(self) -> &'static str {
        match self {
            Self::Visible => "-visible",
            Self::All => "",
            Self::Success => "-success",
            Self::Failed => "-failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordOutcome {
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
pub fn classify_outcome(rec: &NetworkRecord) -> RecordOutcome {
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

pub fn count_outcomes(records: &[Arc<NetworkRecord>]) -> (usize, usize) {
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
pub fn select_records_for_export(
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

pub fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Uses the timezone offset reported by captured device records so suggested filenames align with
/// the timestamps rendered in the panel.
pub fn infer_tz_offset_ms(records: &[Arc<NetworkRecord>]) -> i32 {
    records
        .iter()
        .find_map(|r| (r.tz_offset_ms != 0).then_some(r.tz_offset_ms))
        .unwrap_or(0)
}

pub fn suggested_export_filename(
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

pub fn parse_export_dir_override<I, S>(args: I, env_val: Option<&OsStr>) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let arg_ref = arg.as_ref();
        if arg_ref == OsStr::new("--export-dir") {
            if let Some(next) = iter.next()
                && !next.as_ref().is_empty()
            {
                return Some(PathBuf::from(next.as_ref()));
            }
            continue;
        }
        if let Some(s) = arg_ref.to_str()
            && let Some(val) = s.strip_prefix("--export-dir=")
            && !val.is_empty()
        {
            return Some(PathBuf::from(val));
        }
    }
    env_val.filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn resolve_direct_export_dir() -> Option<PathBuf> {
    let env_val = std::env::var_os("AUI_EXPORT_DIR");
    parse_export_dir_override(std::env::args_os().skip(1), env_val.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::HttpHeader;
    use std::io;

    fn serialize_export_json(records: &[Arc<NetworkRecord>]) -> io::Result<String> {
        let mut buf = Vec::new();
        write_export_json_to(&mut buf, records)?;
        Ok(String::from_utf8(buf).expect("valid utf8"))
    }

    fn serialize_export_txt(records: &[Arc<NetworkRecord>]) -> String {
        let mut buf = Vec::new();
        write_export_txt_to(&mut buf, records).expect("write txt");
        String::from_utf8(buf).expect("valid utf8")
    }

    fn make_record(
        id: u64,
        state: NetworkState,
        status_code: Option<u16>,
        error: Option<&str>,
    ) -> Arc<NetworkRecord> {
        Arc::new(NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_123 + id as i64 * 1000,
            tz_offset_ms: 28_800_000,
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
            classify_outcome(&make_record(7, NetworkState::Pending, None, None)),
            RecordOutcome::Pending
        );
        assert_eq!(
            classify_outcome(&make_record(8, NetworkState::Completed, Some(101), None)),
            RecordOutcome::Other
        );
    }

    #[test]
    fn selects_records_formats_filenames_and_streams_json_txt_excel_cleanly() {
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
        let visible = vec![r5_err.clone(), r1_200.clone()];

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

        let name = suggested_export_filename(
            Some("com.demo/app"),
            NetworkExportMode::Failed,
            NetworkExportFormat::Excel,
            1_700_000_000_000,
            28_800_000,
        );
        assert!(name.starts_with("network-com.demo_app-failed-"));
        assert!(name.ends_with(".xlsx"));

        let json = serialize_export_json(&[r1_200.clone(), r4_500.clone()]).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 2);
        assert!(
            parsed[1]["result"]
                .as_str()
                .unwrap()
                .starts_with("[HTTP 500] ")
        );

        let txt = serialize_export_txt(&[r1_200]);
        assert!(txt.contains("[Request Headers]"));
        assert!(txt.contains("[cURL]"));
        assert!(txt.contains("[Result]"));

        let mut scratch = String::new();
        let over = "z".repeat(EXCEL_MAX_CELL_UTF16 + 100);
        sanitize_excel_cell_into(&over, &mut scratch);
        assert!(scratch.ends_with(EXCEL_TRUNCATE_SUFFIX));
        assert!(scratch.chars().map(char::len_utf16).sum::<usize>() <= EXCEL_MAX_CELL_UTF16);

        assert_eq!(
            parse_export_dir_override(["--export-dir", "/tmp/a"], None),
            Some(PathBuf::from("/tmp/a"))
        );
        assert_eq!(
            parse_export_dir_override(["--export-dir=/tmp/b"], None),
            Some(PathBuf::from("/tmp/b"))
        );
        assert_eq!(
            parse_export_dir_override(Vec::<&str>::new(), Some(OsStr::new("/tmp/c"))),
            Some(PathBuf::from("/tmp/c"))
        );
    }
}
