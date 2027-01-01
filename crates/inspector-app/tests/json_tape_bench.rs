//! Isolated integration benchmark with a custom `CountingAlloc` global allocator comparing
//! WP-10's 24B `JsonTape` + 8B `VisibleTapeRow` + `Vec<(u32, u32)>` Plain indexer against the
//! legacy `serde_json::Value` DOM (`preserve_order`) and `Vec<String>` plain-line representation
//! on 2 MiB payloads.

use inspector_app::views::network_window::json_tape::{
    JsonTape, JsonTapeNode, VisibleRowKind, VisibleTapeRow, split_plain_line_ranges,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const _: () = assert!(std::mem::size_of::<JsonTapeNode>() == 24);
const _: () = assert!(std::mem::size_of::<VisibleTapeRow>() == 8);

struct CountingAlloc;

static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static CURRENT_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);
static MEASURE_LOCK: Mutex<()> = Mutex::new(());

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            let next = CURRENT_BYTES.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK_BYTES.fetch_max(next, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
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
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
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

#[derive(Debug, Clone, Copy)]
struct AllocStats {
    alloc_calls: usize,
    retained_bytes: usize,
    peak_bytes: usize,
    elapsed_ms: f64,
}

fn measure<R>(f: impl FnOnce() -> R) -> (R, AllocStats) {
    let _guard = MEASURE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let base_calls = ALLOC_CALLS.load(Ordering::SeqCst);
    let base_bytes = CURRENT_BYTES.load(Ordering::SeqCst);
    PEAK_BYTES.store(base_bytes, Ordering::SeqCst);

    let t0 = Instant::now();
    let result = f();
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let end_calls = ALLOC_CALLS.load(Ordering::SeqCst);
    let end_bytes = CURRENT_BYTES.load(Ordering::SeqCst);
    let peak_bytes = PEAK_BYTES.load(Ordering::SeqCst);
    (
        result,
        AllocStats {
            alloc_calls: end_calls.saturating_sub(base_calls),
            retained_bytes: end_bytes.saturating_sub(base_bytes),
            peak_bytes: peak_bytes.saturating_sub(base_bytes),
            elapsed_ms,
        },
    )
}

fn build_2mb_nested_api_json() -> Arc<str> {
    let target = 2 * 1024 * 1024;
    let mut out = String::with_capacity(target + 4096);
    out.push_str(
        r#"{"code":"0000","message":"ok","meta":{"page":1,"has_more":true,"cursor":9007199254740993,"trace_id":"tr-20261231-9f8e7d6c5b4a"},"data":{"items":["#,
    );
    let mut i = 0usize;
    while out.len() < target {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            r#"{{"id":{},"uid":"user_{i:06}","title":"Aurora Track #{i} 中文现场版","cover_url":"https://cdn.example.com/media/covers/2026/12/track_{i:06}_hd.webp","description":"High-resolution acoustic recording captured for network inspector performance validation #{i}","price":19.00,"rating":4.85,"active":{},"deleted":null,"tags":["pop","indie","live"],"stats":{{"plays":{},"likes":{},"ratio":0.000}}}}"#,
            9_007_199_254_740_993u64 + i as u64,
            if i.is_multiple_of(2) { "true" } else { "false" },
            100_000 + i * 7,
            1_000 + i * 3,
        );
        i += 1;
    }
    out.push_str("]}}");
    Arc::from(out)
}

#[derive(Clone)]
#[allow(dead_code)]
enum LegacyJsonRowKind {
    CollapsedContainer {
        open_delim: &'static str,
        close_delim: &'static str,
        summary: String,
    },
    OpenContainer {
        open_delim: &'static str,
    },
    Number(String),
}

#[derive(Clone)]
#[allow(dead_code)]
struct LegacyExpandedRow {
    path: String,
    depth: usize,
    key: Option<String>,
    kind: LegacyJsonRowKind,
    trailing_comma: bool,
}

fn legacy_expand_numeric_array_rows(
    val: &serde_json::Value,
    max_rows: usize,
) -> Vec<LegacyExpandedRow> {
    let mut rows = Vec::new();
    let Some(arr) = val.as_array() else {
        return rows;
    };
    rows.push(LegacyExpandedRow {
        path: "$".into(),
        depth: 0,
        key: None,
        kind: LegacyJsonRowKind::OpenContainer { open_delim: "[" },
        trailing_comma: false,
    });
    for (idx, item) in arr.iter().enumerate() {
        if rows.len() >= max_rows {
            break;
        }
        rows.push(LegacyExpandedRow {
            path: format!("$[{idx}]"),
            depth: 1,
            key: None,
            kind: LegacyJsonRowKind::Number(item.to_string()),
            trailing_comma: idx + 1 < arr.len(),
        });
    }
    rows
}

fn build_2mb_numeric_array() -> Arc<str> {
    // 265,000 fixed-width decimals (~2.02 MiB): representative dense telemetry/series array.
    let mut out = String::with_capacity(2 * 1024 * 1024 + 131_072);
    out.push('[');
    for i in 0..265_000usize {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{}.{:02}", 1000 + (i % 9000), i % 100);
    }
    out.push(']');
    Arc::from(out)
}

fn legacy_split_plain_strings(text: &str, max_lines: usize, wrap_chars: usize) -> Vec<String> {
    let wrap_limit = wrap_chars.max(32);
    let mut out = Vec::new();
    'outer: for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            if out.len() >= max_lines {
                break;
            }
            out.push(String::new());
            continue;
        }
        let mut start = 0usize;
        let mut chars = 0usize;
        for (byte_idx, _) in line.char_indices() {
            if chars == wrap_limit {
                if out.len() >= max_lines {
                    break 'outer;
                }
                out.push(line[start..byte_idx].to_string());
                start = byte_idx;
                chars = 0;
            }
            chars += 1;
        }
        if start < line.len() {
            if out.len() >= max_lines {
                break;
            }
            out.push(line[start..].to_string());
        }
    }
    out
}

fn median_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
fn json_tape_2mb_api_and_numeric_array_meet_wp10_budgets() {
    let value_size = std::mem::size_of::<serde_json::Value>();
    let node_size = std::mem::size_of::<JsonTapeNode>();
    let row_size = std::mem::size_of::<VisibleTapeRow>();
    eprintln!(
        "[WP-10 Sizes] size_of::<serde_json::Value>()={}B, size_of::<JsonTapeNode>()={}B, size_of::<VisibleTapeRow>()={}B",
        value_size, node_size, row_size
    );

    // -------------------------------------------------------------------------
    // Workload 1: 2 MiB Nested API JSON
    // -------------------------------------------------------------------------
    let api_raw = build_2mb_nested_api_json();
    assert!(api_raw.len() >= 2 * 1024 * 1024);

    // Baseline: serde_json::Value DOM
    let (dom_api, dom_api_stats) =
        measure(|| serde_json::from_str::<serde_json::Value>(&api_raw).expect("valid api json"));
    assert!(dom_api.is_object());
    drop(dom_api);

    // WP-10: JsonTape single-pass parse (alloc + memory + warm median timing)
    let (tape_api, tape_api_stats) =
        measure(|| JsonTape::parse(Arc::clone(&api_raw)).expect("valid api tape"));
    let mut api_parse_times = Vec::with_capacity(7);
    for _ in 0..7 {
        let t0 = Instant::now();
        let parsed = JsonTape::parse(Arc::clone(&api_raw)).expect("parse");
        api_parse_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        drop(parsed);
    }
    let api_parse_median_ms = median_ms(api_parse_times);

    // Expand/collapse visible row rebuild latency on 2 MiB API JSON:
    // Expand root (0) -> data -> items (contains ~8,500 collapsed item objects via O(1) skip)
    let mut expanded_api = HashSet::new();
    expanded_api.insert(0u32); // root
    let data_idx = tape_api
        .nodes()
        .iter()
        .position(|n| n.key_literal(tape_api.raw_str()) == Some("\"data\""))
        .expect("data node") as u32;
    let items_idx = tape_api
        .nodes()
        .iter()
        .position(|n| n.key_literal(tape_api.raw_str()) == Some("\"items\""))
        .expect("items node") as u32;
    expanded_api.insert(data_idx);
    expanded_api.insert(items_idx);

    let mut api_expand_times = Vec::with_capacity(11);
    let mut api_visible_count = 0usize;
    for _ in 0..11 {
        let t0 = Instant::now();
        let (rows, _, _) = tape_api.build_visible_rows(&expanded_api, 20_000);
        api_expand_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        api_visible_count = rows.len();
    }
    let api_expand_median_ms = median_ms(api_expand_times);

    // Collapse back to root only
    let mut api_collapse_times = Vec::with_capacity(11);
    let empty_expanded = HashSet::new();
    for _ in 0..11 {
        let t0 = Instant::now();
        let (rows, _, _) = tape_api.build_visible_rows(&empty_expanded, 20_000);
        api_collapse_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, VisibleRowKind::CollapsedContainer);
    }
    let api_collapse_median_ms = median_ms(api_collapse_times);

    let api_mem_ratio =
        dom_api_stats.retained_bytes as f64 / tape_api_stats.retained_bytes.max(1) as f64;
    eprintln!(
        "[WP-10 Bench][2MiB API JSON ({} B, {} nodes, {} expanded rows)]",
        api_raw.len(),
        tape_api.node_count(),
        api_visible_count
    );
    eprintln!(
        "  serde_json::Value : malloc={} | retained={:.2} MiB | peak={:.2} MiB | parse={:.3} ms",
        dom_api_stats.alloc_calls,
        dom_api_stats.retained_bytes as f64 / (1024.0 * 1024.0),
        dom_api_stats.peak_bytes as f64 / (1024.0 * 1024.0),
        dom_api_stats.elapsed_ms,
    );
    eprintln!(
        "  JsonTape (24B)    : malloc={} | retained={:.2} MiB | peak={:.2} MiB | parse={:.3} ms (first={:.3} ms) | expand={:.4} ms | collapse={:.4} ms | mem_reduction={:.2}x",
        tape_api_stats.alloc_calls,
        tape_api_stats.retained_bytes as f64 / (1024.0 * 1024.0),
        tape_api_stats.peak_bytes as f64 / (1024.0 * 1024.0),
        api_parse_median_ms,
        tape_api_stats.elapsed_ms,
        api_expand_median_ms,
        api_collapse_median_ms,
        api_mem_ratio,
    );

    assert!(
        tape_api_stats.alloc_calls <= 2,
        "2MiB API JsonTape alloc calls {} > 2",
        tape_api_stats.alloc_calls
    );
    assert!(
        api_mem_ratio >= 6.0,
        "2MiB API JsonTape retained memory reduction {:.2}x < 6.0x (dom={}B vs tape={}B)",
        api_mem_ratio,
        dom_api_stats.retained_bytes,
        tape_api_stats.retained_bytes
    );
    #[cfg(not(debug_assertions))]
    {
        assert!(
            api_parse_median_ms < 2.0,
            "2MiB API JsonTape parse {:.3} ms >= 2.0 ms",
            api_parse_median_ms
        );
        assert!(
            api_expand_median_ms < 0.2,
            "2MiB API JsonTape expand {:.4} ms >= 0.2 ms",
            api_expand_median_ms
        );
        assert!(
            api_collapse_median_ms < 0.2,
            "2MiB API JsonTape collapse {:.4} ms >= 0.2 ms",
            api_collapse_median_ms
        );
    }
    drop(tape_api);

    // -------------------------------------------------------------------------
    // Workload 2: 2 MiB Numeric Array
    // -------------------------------------------------------------------------
    let num_raw = build_2mb_numeric_array();
    assert!(num_raw.len() >= 2 * 1024 * 1024);

    let (dom_num, dom_num_stats) =
        measure(|| serde_json::from_str::<serde_json::Value>(&num_raw).expect("valid num array"));
    assert!(dom_num.is_array());
    let (legacy_num_rows, legacy_num_rows_stats) =
        measure(|| legacy_expand_numeric_array_rows(&dom_num, 20_000));
    assert_eq!(legacy_num_rows.len(), 20_000);
    drop(legacy_num_rows);
    drop(dom_num);

    let (tape_num, tape_num_stats) =
        measure(|| JsonTape::parse(Arc::clone(&num_raw)).expect("valid num tape"));
    let mut num_parse_times = Vec::with_capacity(7);
    for _ in 0..7 {
        let t0 = Instant::now();
        let parsed = JsonTape::parse(Arc::clone(&num_raw)).expect("parse num");
        num_parse_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        drop(parsed);
    }
    let num_parse_median_ms = median_ms(num_parse_times);

    // Expand root array (capped at 20,000 visible rows) + measure retained row bytes
    let mut expanded_num = HashSet::new();
    expanded_num.insert(0u32);
    let ((tape_num_rows, tape_num_trunc, _), tape_num_rows_stats) =
        measure(|| tape_num.build_visible_rows(&expanded_num, 20_000));
    assert!(tape_num_trunc);
    let num_visible_count = tape_num_rows.len();
    drop(tape_num_rows);

    let mut num_expand_times = Vec::with_capacity(11);
    for _ in 0..11 {
        let t0 = Instant::now();
        let (rows, trunc, _) = tape_num.build_visible_rows(&expanded_num, 20_000);
        num_expand_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        assert!(trunc);
        assert_eq!(rows.len(), 20_000);
    }
    let num_expand_median_ms = median_ms(num_expand_times);

    let num_pure_mem_ratio =
        dom_num_stats.retained_bytes as f64 / tape_num_stats.retained_bytes.max(1) as f64;
    let legacy_num_total_bytes =
        dom_num_stats.retained_bytes + legacy_num_rows_stats.retained_bytes;
    let tape_num_total_bytes = tape_num_stats.retained_bytes + tape_num_rows_stats.retained_bytes;
    let num_full_mem_ratio = legacy_num_total_bytes as f64 / tape_num_total_bytes.max(1) as f64;
    eprintln!(
        "[WP-10 Bench][2MiB Numeric Array ({} B, {} nodes, {} capped rows)]",
        num_raw.len(),
        tape_num.node_count(),
        num_visible_count
    );
    eprintln!(
        "  serde_json::Value : malloc={} (+{} rows) | dom={:.2} MiB | dom+20k_rows={:.2} MiB | parse={:.3} ms | expand_20k={:.3} ms",
        dom_num_stats.alloc_calls,
        legacy_num_rows_stats.alloc_calls,
        dom_num_stats.retained_bytes as f64 / (1024.0 * 1024.0),
        legacy_num_total_bytes as f64 / (1024.0 * 1024.0),
        dom_num_stats.elapsed_ms,
        legacy_num_rows_stats.elapsed_ms,
    );
    eprintln!(
        "  JsonTape (24B)    : malloc={} (+{} rows) | tape={:.2} MiB | tape+20k_rows={:.2} MiB | parse={:.3} ms (first={:.3} ms) | expand_20k={:.4} ms | pure_dom_ratio={:.2}x (theory_max={:.2}x @ {}B Value) | full_index_ratio={:.2}x",
        tape_num_stats.alloc_calls,
        tape_num_rows_stats.alloc_calls,
        tape_num_stats.retained_bytes as f64 / (1024.0 * 1024.0),
        tape_num_total_bytes as f64 / (1024.0 * 1024.0),
        num_parse_median_ms,
        tape_num_stats.elapsed_ms,
        num_expand_median_ms,
        num_pure_mem_ratio,
        (value_size as f64 * 2.0) / (node_size as f64),
        value_size,
        num_full_mem_ratio,
    );

    assert!(
        tape_num_stats.alloc_calls <= 2,
        "2MiB Numeric Array JsonTape alloc calls {} > 2",
        tape_num_stats.alloc_calls
    );
    assert!(
        num_pure_mem_ratio >= 5.5,
        "2MiB Numeric Array pure DOM memory reduction {:.2}x < 5.5x (dom={}B vs tape={}B)",
        num_pure_mem_ratio,
        dom_num_stats.retained_bytes,
        tape_num_stats.retained_bytes
    );
    assert!(
        num_full_mem_ratio >= 6.0,
        "2MiB Numeric Array full response index memory reduction {:.2}x < 6.0x (legacy={}B vs tape={}B)",
        num_full_mem_ratio,
        legacy_num_total_bytes,
        tape_num_total_bytes
    );
    #[cfg(not(debug_assertions))]
    {
        assert!(
            num_parse_median_ms < 2.0,
            "2MiB Numeric Array JsonTape parse {:.3} ms >= 2.0 ms",
            num_parse_median_ms
        );
        assert!(
            num_expand_median_ms < 0.2,
            "2MiB Numeric Array JsonTape expand_20k {:.4} ms >= 0.2 ms",
            num_expand_median_ms
        );
    }
    drop(tape_num);

    // -------------------------------------------------------------------------
    // Workload 3: 2 MiB Plain Mode (Vec<(u32, u32)> vs Vec<String>)
    // -------------------------------------------------------------------------
    let plain_raw: Arc<str> = Arc::from("x".repeat(2 * 1024 * 1024));
    let (legacy_plain, legacy_plain_stats) =
        measure(|| legacy_split_plain_strings(&plain_raw, 20_000, 240));
    let legacy_line_count = legacy_plain.len();
    drop(legacy_plain);

    let ((ranges, trunc, _), range_plain_stats) =
        measure(|| split_plain_line_ranges(&plain_raw, 20_000, 240));
    assert!(!trunc);
    assert_eq!(ranges.len(), legacy_line_count);
    let plain_mem_ratio =
        legacy_plain_stats.retained_bytes as f64 / range_plain_stats.retained_bytes.max(1) as f64;
    eprintln!(
        "[WP-10 Bench][2MiB Plain Mode ({} lines @ 240 wrap)]",
        ranges.len()
    );
    eprintln!(
        "  Legacy Vec<String>      : malloc={} | retained={:.1} KiB | elapsed={:.3} ms",
        legacy_plain_stats.alloc_calls,
        legacy_plain_stats.retained_bytes as f64 / 1024.0,
        legacy_plain_stats.elapsed_ms,
    );
    eprintln!(
        "  Plain Vec<(u32, u32)>   : malloc={} | retained={:.1} KiB | elapsed={:.3} ms | mem_reduction={:.1}x",
        range_plain_stats.alloc_calls,
        range_plain_stats.retained_bytes as f64 / 1024.0,
        range_plain_stats.elapsed_ms,
        plain_mem_ratio,
    );
    assert!(
        range_plain_stats.alloc_calls <= 2,
        "Plain Vec<(u32, u32)> alloc calls {} > 2",
        range_plain_stats.alloc_calls
    );
    assert!(
        plain_mem_ratio >= 20.0,
        "Plain Vec<(u32, u32)> memory reduction {:.1}x < 20.0x",
        plain_mem_ratio
    );
}
