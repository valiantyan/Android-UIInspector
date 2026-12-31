//! Isolated integration test with a custom `CountingAlloc` global allocator measuring real peak
//! extra heap allocation across 16x2MB full-load TXT / Excel (.xlsx) / JSON streaming exports.

#[path = "../src/state/network_export_stream.rs"]
mod export_stream;

use export_stream::{
    EXCEL_MAX_CELL_UTF16, EXCEL_TRUNCATE_SUFFIX, ExportRequest, NetworkExportFormat,
    default_export_dir, resolve_export_dir, sanitize_excel_cell_into, write_curl_bounded,
    write_export_file,
};
use inspector_protocol::{HttpHeader, NetworkRecord, NetworkState, RequestHeadersStage};
use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct CountingAlloc;

static CURRENT_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);
static MEASURE_LOCK: Mutex<()> = Mutex::new(());

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let next = CURRENT_BYTES.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK_BYTES.fetch_max(next, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        CURRENT_BYTES.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            let old_size = layout.size();
            if new_size >= old_size {
                let delta = new_size - old_size;
                let next = CURRENT_BYTES.fetch_add(delta, Ordering::Relaxed) + delta;
                PEAK_BYTES.fetch_max(next, Ordering::Relaxed);
            } else {
                CURRENT_BYTES.fetch_sub(old_size - new_size, Ordering::Relaxed);
            }
        }
        new_ptr
    }
}

fn measure_peak_extra_bytes<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let _guard = MEASURE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let baseline = CURRENT_BYTES.load(Ordering::SeqCst);
    PEAK_BYTES.store(baseline, Ordering::SeqCst);
    let result = f();
    let peak = PEAK_BYTES.load(Ordering::SeqCst);
    (result, peak.saturating_sub(baseline))
}

fn make_2mb_json(prefix: &str, seed: usize) -> String {
    let target = 2 * 1024 * 1024;
    let mut out = String::with_capacity(target + 256);
    out.push_str(r#"{"tag":""#);
    out.push_str(prefix);
    out.push_str(r#"","seq":"#);
    out.push_str(&seed.to_string());
    out.push_str(r#","data":""#);
    let chunk = "0123456789abcdef_中文payload_";
    while out.len() + chunk.len() + 2 < target {
        out.push_str(chunk);
    }
    out.push_str("\"}");
    out
}

fn build_16x2mb_records() -> Vec<Arc<NetworkRecord>> {
    // 16 records, each carrying a 2 MiB request body + 2 MiB response body (with mixed HTTP/error/binary cases)
    let mut records = Vec::with_capacity(16);
    for idx in 0..16usize {
        let id = (16 - idx) as u64;
        let req_body = make_2mb_json("req", idx);
        let (state, status_code, resp_body, resp_binary, error) = match idx {
            1 => (
                NetworkState::Completed,
                Some(500),
                Some(make_2mb_json("err500", idx)),
                false,
                None,
            ),
            2 => (
                NetworkState::Failed,
                None,
                None,
                false,
                Some("SocketTimeoutException: read timed out".to_string()),
            ),
            3 => (NetworkState::Completed, Some(200), None, true, None),
            _ => {
                let mut body = make_2mb_json("resp", idx);
                if idx == 0 {
                    // Inject an illegal XML 1.0 control char to verify sanitizer stripping
                    body.insert(12, '\u{0000}');
                }
                (NetworkState::Completed, Some(200), Some(body), false, None)
            }
        };
        let req_bytes = req_body.len() as u64;
        let resp_bytes = resp_body.as_ref().map_or(4096, |s| s.len() as u64);
        records.push(Arc::new(NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_000 + id as i64 * 1000,
            tz_offset_ms: 28_800_000,
            duration_ms: Some(88),
            state,
            stack: "OkHttp".into(),
            method: "POST".into(),
            url: format!("https://api.example.com/v2/batch/{id}?lang=zh"),
            request_headers: vec![
                HttpHeader {
                    name: "Authorization".into(),
                    value: format!("Bearer tok'{id}"),
                },
                HttpHeader {
                    name: "Content-Length".into(),
                    value: req_bytes.to_string(),
                },
                HttpHeader {
                    name: "Accept-Encoding".into(),
                    value: "gzip, br".into(),
                },
                HttpHeader {
                    name: "Content-Type".into(),
                    value: "application/json".into(),
                },
            ],
            request_headers_stage: RequestHeadersStage::Wire,
            request_body: Some(req_body.into()),
            request_body_bytes: req_bytes,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: Some("application/json".into()),
            status_code,
            status_message: status_code.map(|c| format!("HTTP {c}")),
            response_headers: vec![HttpHeader {
                name: "content-type".into(),
                value: if resp_binary {
                    "image/webp".into()
                } else {
                    "application/json".into()
                },
            }],
            response_body: resp_body.map(Arc::from),
            response_body_bytes: resp_bytes,
            response_body_truncated: false,
            response_body_binary: resp_binary,
            response_content_type: Some(if resp_binary {
                "image/webp".into()
            } else {
                "application/json".into()
            }),
            error,
            delta_update: false,
        }));
    }
    records
}

fn verify_xlsx_sheet1_xml(xlsx_path: &Path, expected_rows: usize) {
    let script = r#"
import json, sys, zipfile, xml.etree.ElementTree as ET

path = sys.argv[1]
expected_rows = int(sys.argv[2])
with zipfile.ZipFile(path, 'r') as zf:
    names = zf.namelist()
    assert 'xl/worksheets/sheet1.xml' in names, f'missing sheet1.xml in {names}'
    xml_bytes = zf.read('xl/worksheets/sheet1.xml')

root = ET.fromstring(xml_bytes)
ns = {'m': 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'}
rows = root.findall('.//m:sheetData/m:row', ns)
assert len(rows) == expected_rows + 1, f'expected {expected_rows + 1} rows, got {len(rows)}'

def row_values(row_el):
    vals = []
    for c in row_el.findall('m:c', ns):
        t = c.attrib.get('t')
        if t == 'inlineStr':
            text = ''.join(el.text or '' for el in c.findall('.//m:t', ns))
            vals.append(text)
        else:
            v = c.find('m:v', ns)
            vals.append('' if v is None or v.text is None else v.text)
    return vals

headers = row_values(rows[0])
assert headers == ['method', 'url', 'curl', 'request_headers', 'result'], f'unexpected headers: {headers}'

r1 = row_values(rows[1])
assert r1[0] == 'POST', r1[0]
assert 'https://api.example.com/v2/batch/16?lang=zh' == r1[1], r1[1]
assert r1[2].startswith("curl --request POST 'https://api.example.com/v2/batch/16?lang=zh'"), r1[2][:120]
assert 'content-length' not in r1[2].lower()
assert '--compressed' in r1[2]
assert r1[2].endswith('[已截断：超出 Excel 单单元格 32,767 字符上限]'), r1[2][-80:]
assert 'Authorization: Bearer tok' in r1[3]
assert '\x00' not in r1[4]
assert r1[4].endswith('[已截断：超出 Excel 单单元格 32,767 字符上限]'), r1[4][-80:]

r2 = row_values(rows[2])
assert r2[4].startswith('[HTTP 500] '), r2[4][:60]

r3 = row_values(rows[3])
assert r3[4] == 'SocketTimeoutException: read timed out', r3[4]

r4 = row_values(rows[4])
assert r4[4].startswith('[binary image/webp, 4.0 KB'), r4[4]

for idx in range(1, len(rows)):
    vals = row_values(rows[idx])
    assert len(vals) == 5, f'row {idx} col count {len(vals)}'
    for col, cell in enumerate(vals):
        utf16_len = len(cell.encode('utf-16-le')) // 2
        assert utf16_len <= 32767, f'row {idx} col {col} exceeded 32767 UTF-16 units: {utf16_len}'

print(f'xlsx_verified rows={len(rows)} headers={headers}')
"#;
    let output = Command::new("python3")
        .args(["-c", script])
        .arg(xlsx_path)
        .arg(expected_rows.to_string())
        .output()
        .expect("spawn python3 to inspect xlsx");
    assert!(
        output.status.success(),
        "xlsx verification failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn streaming_exports_16x2mb_meet_peak_allocation_budgets_and_exact_content_contracts() {
    let dir = std::env::temp_dir().join(format!("aui_wp03_stream_alloc_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let records = build_16x2mb_records();
    assert_eq!(records.len(), 16);

    // Warm up one-time lazy statics outside the budget window (not part of per-export scaling)
    let _ = default_export_dir();

    // 1. TXT streaming export: peak extra heap allocation < 256 KiB
    let txt_path = dir.join("export_16x2mb.txt");
    let txt_req = ExportRequest {
        format: NetworkExportFormat::Txt,
        records: records.clone(),
    };
    let (txt_res, txt_peak) = measure_peak_extra_bytes(|| write_export_file(&txt_path, &txt_req));
    assert_eq!(txt_res.expect("txt export"), 16);
    eprintln!(
        "[WP-03 CountingAlloc] TXT 16x2MB peak extra alloc = {} bytes ({:.1} KiB)",
        txt_peak,
        txt_peak as f64 / 1024.0
    );
    assert!(
        txt_peak < 256 * 1024,
        "TXT peak extra allocation {} bytes exceeded 256 KiB budget",
        txt_peak
    );

    // 2. Excel (.xlsx) streaming export: peak extra heap allocation < 2 MiB
    let xlsx_path = dir.join("export_16x2mb.xlsx");
    let xlsx_req = ExportRequest {
        format: NetworkExportFormat::Excel,
        records: records.clone(),
    };
    let (xlsx_res, xlsx_peak) =
        measure_peak_extra_bytes(|| write_export_file(&xlsx_path, &xlsx_req));
    assert_eq!(xlsx_res.expect("xlsx export"), 16);
    eprintln!(
        "[WP-03 CountingAlloc] Excel 16x2MB peak extra alloc = {} bytes ({:.1} KiB / {:.2} MiB)",
        xlsx_peak,
        xlsx_peak as f64 / 1024.0,
        xlsx_peak as f64 / (1024.0 * 1024.0)
    );
    assert!(
        xlsx_peak < 2 * 1024 * 1024,
        "Excel peak extra allocation {} bytes exceeded 2 MiB budget",
        xlsx_peak
    );

    // 3. JSON streaming export: peak extra heap allocation < 6 MiB
    let json_path = dir.join("export_16x2mb.json");
    let json_req = ExportRequest {
        format: NetworkExportFormat::Json,
        records: records.clone(),
    };
    let (json_res, json_peak) =
        measure_peak_extra_bytes(|| write_export_file(&json_path, &json_req));
    assert_eq!(json_res.expect("json export"), 16);
    eprintln!(
        "[WP-03 CountingAlloc] JSON 16x2MB peak extra alloc = {} bytes ({:.1} KiB / {:.2} MiB)",
        json_peak,
        json_peak as f64 / 1024.0,
        json_peak as f64 / (1024.0 * 1024.0)
    );
    assert!(
        json_peak < 6 * 1024 * 1024,
        "JSON peak extra allocation {} bytes exceeded 6 MiB budget",
        json_peak
    );

    // Verify Excel .xlsx archive & xl/worksheets/sheet1.xml 5-column headers and contents
    verify_xlsx_sheet1_xml(&xlsx_path, 16);

    // Verify JSON output is valid JSON array with exact 5-field WP-02 semantics
    let json_file = File::open(&json_path).expect("open exported json");
    let parsed: serde_json::Value =
        serde_json::from_reader(BufReader::new(json_file)).expect("parse streamed json");
    let arr = parsed.as_array().expect("top-level JSON array");
    assert_eq!(arr.len(), 16);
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
    // Exact WP-02 format_curl parity on record 0
    assert_eq!(arr[0]["curl"].as_str().unwrap(), records[0].format_curl());
    assert!(
        arr[1]["result"]
            .as_str()
            .unwrap()
            .starts_with("[HTTP 500] ")
    );
    assert_eq!(
        arr[2]["result"].as_str().unwrap(),
        "SocketTimeoutException: read timed out"
    );
    assert!(
        arr[3]["result"]
            .as_str()
            .unwrap()
            .starts_with("[binary image/webp, 4.0 KB")
    );

    // Verify TXT output contains all 16 records and key sections
    let txt_meta = fs::metadata(&txt_path).expect("txt metadata");
    assert!(txt_meta.len() > 50 * 1024 * 1024);
    let mut txt_head = vec![0u8; 4096];
    use std::io::Read as _;
    let n = File::open(&txt_path).unwrap().read(&mut txt_head).unwrap();
    let head_str = String::from_utf8_lossy(&txt_head[..n]);
    assert!(head_str.contains("#1 [POST] https://api.example.com/v2/batch/16?lang=zh"));
    assert!(head_str.contains("[Request Headers]"));
    assert!(head_str.contains("[cURL]"));

    // Verify single-pass early-stop sanitize_excel_cell_into & write_curl_bounded & USERPROFILE fallback
    let mut scratch = String::new();
    let exact_32767 = "x".repeat(EXCEL_MAX_CELL_UTF16);
    sanitize_excel_cell_into(&exact_32767, &mut scratch);
    assert_eq!(scratch.len(), EXCEL_MAX_CELL_UTF16);
    assert!(!scratch.ends_with(EXCEL_TRUNCATE_SUFFIX));

    let over_32767 = format!("{}😀", "y".repeat(EXCEL_MAX_CELL_UTF16));
    sanitize_excel_cell_into(&over_32767, &mut scratch);
    assert!(scratch.ends_with(EXCEL_TRUNCATE_SUFFIX));
    assert!(scratch.chars().map(char::len_utf16).sum::<usize>() <= EXCEL_MAX_CELL_UTF16);

    write_curl_bounded(&records[0], &mut scratch);
    assert!(scratch.ends_with(EXCEL_TRUNCATE_SUFFIX));
    assert!(scratch.chars().map(char::len_utf16).sum::<usize>() <= EXCEL_MAX_CELL_UTF16);

    let win_prof = dir.join("win_profile");
    let win_dl = win_prof.join("Downloads");
    fs::create_dir_all(&win_dl).unwrap();
    assert_eq!(
        resolve_export_dir(None, Some(&win_prof), dir.clone()),
        win_dl
    );

    let _ = fs::remove_dir_all(&dir);
}
