//! WP-12 CountingAlloc micro-benchmark & 500-round random tree Add/Delete/Modify/Move Fuzz suite.
//!
//! Run in release mode to verify hard performance gates:
//!   cargo test --release -p inspector-protocol --test wire_v2_bench -- --nocapture --test-threads=1

use inspector_protocol::{
    NO_IDX, NodeBuildInput, NodeKind, Rect, Snapshot, SnapshotBuilder, UiNodeFlat, WindowKind,
    apply_delta_snapshot_bin, decode_snapshot_bin, encode_delta_snapshot_bin, encode_snapshot_bin,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct CountingAlloc;

thread_local! {
    static THREAD_TRACKING: Cell<bool> = const { Cell::new(false) };
}
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static DEALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static BENCH_GUARD: Mutex<()> = Mutex::new(());

#[inline]
fn is_tracking_this_thread() -> bool {
    THREAD_TRACKING.try_with(|c| c.get()).unwrap_or(false)
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if is_tracking_this_thread() {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if is_tracking_this_thread() {
            DEALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if is_tracking_this_thread() {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn reset_counters() {
    ALLOC_CALLS.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    DEALLOC_CALLS.store(0, Ordering::SeqCst);
}

fn build_realistic_1500_node_snapshot(gen_id: u64) -> Snapshot {
    let mut b = SnapshotBuilder::new("com.example.inspectordemo", 4242, 1080, 2400, 3.0)
        .snapshot_gen(gen_id);
    let w = b.begin_window(
        1,
        WindowKind::Activity,
        "com.example.inspectordemo.MainActivity",
        Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        },
    );
    let decor = b.push_node(
        w,
        NO_IDX,
        0,
        NodeBuildInput {
            node_id: 1,
            kind: NodeKind::XmlView,
            class_name: "com.android.internal.policy.DecorView",
            simple_name: "DecorView",
            res_id_name: None,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
        },
        Vec::new(),
    );
    let content = b.push_node(
        w,
        decor,
        1,
        NodeBuildInput {
            node_id: 2,
            kind: NodeKind::XmlView,
            class_name: "androidx.appcompat.widget.ContentFrameLayout",
            simple_name: "ContentFrameLayout",
            res_id_name: Some("android:content"),
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 84,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
        },
        Vec::new(),
    );

    // 299 row containers * (1 container + 4 leaves) + 5 top nodes = exactly 1,500 nodes
    let mut next_id = 3u64;
    let classes = [
        ("android.widget.TextView", "TextView"),
        ("android.widget.ImageView", "ImageView"),
        ("com.example.ui.PriceBadgeView", "PriceBadgeView"),
        ("androidx.compose.ui.node.LayoutNode", "BuyButton"),
    ];
    let layouts = ["item_feed_card", "item_banner", "activity_main"];

    for row in 0..299usize {
        let top = 100 + (row as i32) * 80;
        let row_id = next_id;
        next_id += 1;
        let row_idx = b.push_node(
            w,
            content,
            2,
            NodeBuildInput {
                node_id: row_id,
                kind: NodeKind::XmlView,
                class_name: "android.widget.LinearLayout",
                simple_name: "LinearLayout",
                res_id_name: Some("feed_row"),
                source_layout_res: Some(layouts[row % layouts.len()]),
                fragment_name: (row == 0).then_some("com.example.inspectordemo.FeedFragment"),
                compose_source: None,
                text_preview: None,
                content_desc: None,
                transparent_bg: false,
                bounds: Rect {
                    left: 16,
                    top,
                    right: 1064,
                    bottom: top + 72,
                },
                visible: top < 2400,
            },
            Vec::new(),
        );
        for (col, &(cls, simple)) in classes.iter().enumerate() {
            let id = next_id;
            next_id += 1;
            let kind = match col {
                2 => NodeKind::CustomView,
                3 => NodeKind::ComposeNode,
                _ => NodeKind::XmlView,
            };
            let left = 24 + (col as i32) * 250;
            let txt = if col == 0 {
                Some(format!("Item #{row}"))
            } else {
                None
            };
            let res_id = Some(format!("col_{col}"));
            let leaf_idx = b.push_node(
                w,
                row_idx,
                3,
                NodeBuildInput {
                    node_id: id,
                    kind,
                    class_name: cls,
                    simple_name: simple,
                    res_id_name: res_id.as_deref(),
                    source_layout_res: Some(layouts[row % layouts.len()]),
                    fragment_name: None,
                    compose_source: (col == 3).then_some("FeedCard.kt:42"),
                    text_preview: txt.as_deref(),
                    content_desc: None,
                    transparent_bg: false,
                    bounds: Rect {
                        left,
                        top: top + 8,
                        right: left + 220,
                        bottom: top + 64,
                    },
                    visible: top < 2400,
                },
                Vec::new(),
            );
            b.finish_node(leaf_idx);
        }
        b.finish_node(row_idx);
    }

    // Add 3 extra top-level leaves so total == 1,500
    for extra in 0..3usize {
        let id = next_id;
        next_id += 1;
        let idx = b.push_node(
            w,
            content,
            2,
            NodeBuildInput {
                node_id: id,
                kind: NodeKind::XmlView,
                class_name: "android.widget.Button",
                simple_name: "Button",
                res_id_name: Some("fab_action"),
                source_layout_res: Some("activity_main"),
                fragment_name: None,
                compose_source: None,
                text_preview: Some(if extra == 0 { "Action" } else { "More" }),
                content_desc: Some("Floating action"),
                transparent_bg: false,
                bounds: Rect {
                    left: 880,
                    top: 2100 + (extra as i32) * 60,
                    right: 1040,
                    bottom: 2150 + (extra as i32) * 60,
                },
                visible: true,
            },
            Vec::new(),
        );
        b.finish_node(idx);
    }

    b.finish_node(content);
    b.finish_node(decor);
    b.end_window(w);
    b.build()
}

#[test]
fn bench_1500_node_binary_decode_allocs_latency_and_drop() {
    let _guard = BENCH_GUARD.lock().unwrap();
    assert_eq!(std::mem::size_of::<UiNodeFlat>(), 72);

    let snap = build_realistic_1500_node_snapshot(1);
    assert_eq!(snap.nodes.len(), 1500);

    let wire_bytes = encode_snapshot_bin(&snap, true);
    let json_bytes = serde_json::to_vec(&snap).unwrap();

    // Warm up decoder once before counting allocations
    let (warm, has_shot) = decode_snapshot_bin(&wire_bytes).unwrap();
    assert!(has_shot);
    assert_eq!(warm, snap);
    drop(warm);

    // 1. Measure exact heap allocations for decoding 1,500 nodes
    reset_counters();
    THREAD_TRACKING.with(|c| c.set(true));
    let (decoded, _) = decode_snapshot_bin(&wire_bytes).unwrap();
    THREAD_TRACKING.with(|c| c.set(false));
    let decode_allocs = ALLOC_CALLS.load(Ordering::SeqCst);
    let decode_alloc_bytes = ALLOC_BYTES.load(Ordering::SeqCst);

    // Measure exact deallocations when dropping the 1,500-node flat Arena
    reset_counters();
    THREAD_TRACKING.with(|c| c.set(true));
    drop(decoded);
    THREAD_TRACKING.with(|c| c.set(false));
    let drop_deallocs = DEALLOC_CALLS.load(Ordering::SeqCst);

    // 2. Measure decode & drop latencies over 200 iterations (median)
    let iters = 200usize;
    let mut decode_ns = Vec::with_capacity(iters);
    let mut drop_ns = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let (s, _) = decode_snapshot_bin(&wire_bytes).unwrap();
        let dt_dec = t0.elapsed().as_nanos() as u64;
        decode_ns.push(dt_dec);

        let t1 = Instant::now();
        drop(s);
        let dt_drop = t1.elapsed().as_nanos() as u64;
        drop_ns.push(dt_drop);
    }
    decode_ns.sort_unstable();
    drop_ns.sort_unstable();

    let decode_p50_ms = decode_ns[iters / 2] as f64 / 1_000_000.0;
    let decode_p95_ms = decode_ns[(iters * 95) / 100] as f64 / 1_000_000.0;
    let drop_p50_us = drop_ns[iters / 2] as f64 / 1_000.0;
    let drop_p95_us = drop_ns[(iters * 95) / 100] as f64 / 1_000.0;

    println!(
        "[WP-12 Bench] 1500-node binary wire={} B (vs raw JSON {} B, {:.1}x smaller)",
        wire_bytes.len(),
        json_bytes.len(),
        json_bytes.len() as f64 / wire_bytes.len() as f64
    );
    println!(
        "[WP-12 Bench] decode_allocs={} (bytes={}), drop_deallocs={}",
        decode_allocs, decode_alloc_bytes, drop_deallocs
    );
    println!(
        "[WP-12 Bench] decode p50={:.4} ms (p95={:.4} ms), drop p50={:.3} us (p95={:.3} us)",
        decode_p50_ms, decode_p95_ms, drop_p50_us, drop_p95_us
    );

    assert!(
        decode_allocs <= 10,
        "1500-node binary decode exceeded allocation budget: {decode_allocs} > 10"
    );
    assert!(
        drop_deallocs <= 10,
        "1500-node flat Arena drop exceeded dealloc budget: {drop_deallocs} > 10"
    );
    if !cfg!(debug_assertions) {
        assert!(
            decode_p50_ms < 0.2,
            "Release 1500-node decode p50 too slow: {decode_p50_ms:.4} ms >= 0.2 ms"
        );
        assert!(
            drop_p50_us < 5.0,
            "Release 1500-node drop p50 too slow: {drop_p50_us:.3} us >= 5.0 us"
        );
    }
}

// ============================================================================
// 500-round seeded random tree Add / Delete / Modify / Move Delta Fuzz
// ============================================================================

struct Rng64(u64);

impl Rng64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn gen_bool(&mut self) -> bool {
        (self.next_u64() & 1) != 0
    }
}

#[derive(Clone)]
struct FuzzNode {
    node_id: u64,
    kind: NodeKind,
    class_name: String,
    simple_name: String,
    res_id_name: Option<String>,
    source_layout_res: Option<String>,
    fragment_name: Option<String>,
    compose_source: Option<String>,
    text_preview: Option<String>,
    content_desc: Option<String>,
    transparent_bg: bool,
    bounds: Rect,
    visible: bool,
    children: Vec<FuzzNode>,
}

#[derive(Clone)]
struct FuzzWindow {
    window_id: u64,
    kind: WindowKind,
    title: String,
    bounds: Rect,
    root: FuzzNode,
}

impl FuzzNode {
    fn collect_paths(&self, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        out.push(cur.clone());
        for (i, c) in self.children.iter().enumerate() {
            cur.push(i);
            c.collect_paths(cur, out);
            cur.pop();
        }
    }

    fn get_mut(&mut self, path: &[usize]) -> &mut FuzzNode {
        let mut cur = self;
        for &idx in path {
            cur = &mut cur.children[idx];
        }
        cur
    }

    fn remove_child_at(&mut self, path: &[usize]) -> FuzzNode {
        let (last, parent_path) = path.split_last().unwrap();
        let parent = self.get_mut(parent_path);
        parent.children.remove(*last)
    }

    fn push_into(&self, b: &mut SnapshotBuilder, w: usize, parent_idx: u32, depth: u16) {
        let idx = b.push_node(
            w,
            parent_idx,
            depth,
            NodeBuildInput {
                node_id: self.node_id,
                kind: self.kind,
                class_name: &self.class_name,
                simple_name: &self.simple_name,
                res_id_name: self.res_id_name.as_deref(),
                source_layout_res: self.source_layout_res.as_deref(),
                fragment_name: self.fragment_name.as_deref(),
                compose_source: self.compose_source.as_deref(),
                text_preview: self.text_preview.as_deref(),
                content_desc: self.content_desc.as_deref(),
                transparent_bg: self.transparent_bg,
                bounds: self.bounds,
                visible: self.visible,
            },
            Vec::new(),
        );
        for c in &self.children {
            c.push_into(b, w, idx, depth.saturating_add(1));
        }
        b.finish_node(idx);
    }
}

fn make_random_node(rng: &mut Rng64, next_id: &mut u64) -> FuzzNode {
    let id = *next_id;
    *next_id += 1;
    let kinds = [
        NodeKind::XmlView,
        NodeKind::CustomView,
        NodeKind::ComposeNode,
    ];
    let classes = [
        ("android.widget.FrameLayout", "FrameLayout"),
        ("android.widget.TextView", "TextView"),
        ("android.widget.Button", "Button"),
        ("com.demo.PriceTagView", "PriceTagView"),
        ("androidx.compose.ui.node.LayoutNode", "CardItem"),
    ];
    let (cls, smp) = classes[rng.gen_range(classes.len())];
    let left = rng.gen_range(800) as i32;
    let top = rng.gen_range(2000) as i32;
    let w = (rng.gen_range(400) + 10) as i32;
    let h = (rng.gen_range(200) + 10) as i32;
    let texts = [
        None,
        Some(format!("Label {id}")),
        Some(format!("中文节点 {id} 🚀")),
        Some(String::new()),
    ];
    let res_ids = [
        None,
        Some(format!("view_{id}")),
        Some("android:content".into()),
        Some("btn_submit".into()),
    ];
    FuzzNode {
        node_id: id,
        kind: kinds[rng.gen_range(kinds.len())],
        class_name: cls.into(),
        simple_name: smp.into(),
        res_id_name: res_ids[rng.gen_range(res_ids.len())].clone(),
        source_layout_res: rng.gen_bool().then(|| format!("layout_{}", id % 5)),
        fragment_name: (rng.gen_range(10) == 0).then(|| format!("com.demo.Frag{}", id % 3)),
        compose_source: (rng.gen_range(5) == 0).then(|| format!("Screen.kt:{}", 10 + (id % 90))),
        text_preview: texts[rng.gen_range(texts.len())].clone(),
        content_desc: (rng.gen_range(4) == 0).then(|| format!("desc_{id}")),
        transparent_bg: rng.gen_range(8) == 0,
        bounds: Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        },
        visible: rng.gen_range(6) != 0,
        children: Vec::new(),
    }
}

fn build_fuzz_snapshot(
    windows: &[FuzzWindow],
    gen_id: u64,
    truncated: bool,
    dirty: Vec<u64>,
) -> Snapshot {
    let mut b = SnapshotBuilder::new("com.example.fuzz", 9001, 1080, 2400, 3.0)
        .snapshot_gen(gen_id)
        .truncated(truncated)
        .dirty_node_ids(dirty);
    for win in windows {
        let w = b.begin_window(win.window_id, win.kind, &win.title, win.bounds);
        win.root.push_into(&mut b, w, NO_IDX, 0);
        b.end_window(w);
    }
    b.build()
}

#[test]
fn fuzz_500_rounds_random_add_delete_modify_move_delta_equals_full_snapshot() {
    let _guard = BENCH_GUARD.lock().unwrap();
    let mut rng = Rng64(0x5EED_CAFE_1234_5678);
    let mut next_id = 1u64;

    // Seed initial realistic 2-window multi-level tree (~120 nodes)
    let mut windows = Vec::new();
    for w_idx in 0..2usize {
        let mut root = make_random_node(&mut rng, &mut next_id);
        root.visible = true;
        root.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };
        let target_nodes = if w_idx == 0 { 90 } else { 30 };
        for _ in 0..target_nodes {
            let mut paths = Vec::new();
            root.collect_paths(&mut Vec::new(), &mut paths);
            let p = &paths[rng.gen_range(paths.len())];
            let child = make_random_node(&mut rng, &mut next_id);
            root.get_mut(p).children.push(child);
        }
        windows.push(FuzzWindow {
            window_id: (w_idx + 1) as u64,
            kind: if w_idx == 0 {
                WindowKind::Activity
            } else {
                WindowKind::Dialog
            },
            title: format!("com.example.fuzz.Win{w_idx}"),
            bounds: root.bounds,
            root,
        });
    }

    let mut prev_snap = build_fuzz_snapshot(&windows, 1, false, vec![]);
    let mut total_delta_bytes = 0usize;
    let mut total_full_bytes = 0usize;

    for round in 1..=500u64 {
        let ops = 1 + rng.gen_range(6);
        for _ in 0..ops {
            let w_idx = rng.gen_range(windows.len());
            let mut paths = Vec::new();
            windows[w_idx]
                .root
                .collect_paths(&mut Vec::new(), &mut paths);

            match rng.gen_range(5) {
                // 0: Add new node (or 2-3 node mini-subtree) at random parent & child index
                0 => {
                    let parent_path = &paths[rng.gen_range(paths.len())];
                    let mut node = make_random_node(&mut rng, &mut next_id);
                    let extra = rng.gen_range(3);
                    for _ in 0..extra {
                        let sub = make_random_node(&mut rng, &mut next_id);
                        node.children.push(sub);
                    }
                    let parent = windows[w_idx].root.get_mut(parent_path);
                    let insert_at = rng.gen_range(parent.children.len() + 1);
                    parent.children.insert(insert_at, node);
                }
                // 1: Delete random non-root subtree (keep realistic tree size >= 40 nodes/window)
                1 => {
                    if paths.len() > 40 {
                        let idx = 1 + rng.gen_range(paths.len() - 1);
                        let del_path = paths[idx].clone();
                        let _ = windows[w_idx].root.remove_child_at(&del_path);
                    }
                }
                // 2: Modify random node fields (bounds / visibility / text / strings / kind / flags)
                2 => {
                    let target_path = &paths[rng.gen_range(paths.len())];
                    let node = windows[w_idx].root.get_mut(target_path);
                    match rng.gen_range(6) {
                        0 => {
                            node.bounds.left += (rng.gen_range(21) as i32) - 10;
                            node.bounds.right = (node.bounds.left + 40).max(node.bounds.right);
                        }
                        1 => node.visible = !node.visible,
                        2 => {
                            node.text_preview = if rng.gen_bool() {
                                Some(format!("Mutated r{round} 你好"))
                            } else {
                                None
                            };
                        }
                        3 => {
                            node.res_id_name = match rng.gen_range(3) {
                                0 => None,
                                1 => Some("android:content".into()),
                                _ => Some(format!("id_r{round}")),
                            };
                        }
                        4 => {
                            node.transparent_bg = !node.transparent_bg;
                            node.kind = match node.kind {
                                NodeKind::XmlView => NodeKind::CustomView,
                                NodeKind::CustomView => NodeKind::ComposeNode,
                                NodeKind::ComposeNode => NodeKind::XmlView,
                            };
                        }
                        _ => {
                            node.compose_source = rng
                                .gen_bool()
                                .then(|| format!("Comp{}.kt:{}", round % 7, round));
                            node.content_desc = rng.gen_bool().then(|| format!("cd_{round}"));
                        }
                    }
                }
                // 3: Move random non-root subtree to another parent (same or different window!)
                3 => {
                    if paths.len() > 4 {
                        let src_i = 1 + rng.gen_range(paths.len() - 1);
                        let src_path = paths[src_i].clone();
                        let moved = windows[w_idx].root.remove_child_at(&src_path);

                        let dst_w = rng.gen_range(windows.len());
                        let mut dst_paths = Vec::new();
                        windows[dst_w]
                            .root
                            .collect_paths(&mut Vec::new(), &mut dst_paths);
                        let dst_path = &dst_paths[rng.gen_range(dst_paths.len())];
                        let dst_parent = windows[dst_w].root.get_mut(dst_path);
                        let insert_at = rng.gen_range(dst_parent.children.len() + 1);
                        dst_parent.children.insert(insert_at, moved);
                    }
                }
                // 4: Reorder siblings inside a parent with >= 2 children
                _ => {
                    let parent_path = &paths[rng.gen_range(paths.len())];
                    let parent = windows[w_idx].root.get_mut(parent_path);
                    if parent.children.len() >= 2 {
                        let a = rng.gen_range(parent.children.len());
                        let b = rng.gen_range(parent.children.len());
                        parent.children.swap(a, b);
                    }
                }
            }
        }

        // Occasionally toggle a 3rd popup window
        if round % 50 == 0 {
            if windows.len() < 3 {
                let mut root = make_random_node(&mut rng, &mut next_id);
                root.children.push(make_random_node(&mut rng, &mut next_id));
                windows.push(FuzzWindow {
                    window_id: 100 + round,
                    kind: WindowKind::PopupWindow,
                    title: format!("Popup_{round}"),
                    bounds: root.bounds,
                    root,
                });
            } else {
                windows.pop();
            }
        }

        let dirty = if round % 7 == 0 {
            vec![windows[0].root.node_id]
        } else {
            vec![]
        };
        let full_next = build_fuzz_snapshot(&windows, round + 1, round % 29 == 0, dirty);
        let full_bytes = encode_snapshot_bin(&full_next, round % 2 == 0);
        let delta_bytes = encode_delta_snapshot_bin(&prev_snap, &full_next, round % 2 == 0);
        total_full_bytes += full_bytes.len();
        total_delta_bytes += delta_bytes.len();

        let (applied, has_shot) = apply_delta_snapshot_bin(&prev_snap, &delta_bytes)
            .unwrap_or_else(|e| panic!("round {round} apply_delta failed: {e}"));

        assert_eq!(has_shot, round % 2 == 0, "round {round} has_shot mismatch");
        assert_eq!(
            applied.snapshot_gen, full_next.snapshot_gen,
            "round {round} snapshot_gen mismatch"
        );
        assert_eq!(
            applied, full_next,
            "round {round} apply_delta(base) != full_snapshot"
        );
        assert_eq!(
            applied.id_to_idx, full_next.id_to_idx,
            "round {round} id_to_idx mismatch"
        );

        // Verify hit_test & O(1) is_descendant_of parity against full decode
        let px = (rng.gen_range(1080)) as i32;
        let py = (rng.gen_range(2400)) as i32;
        assert_eq!(
            applied.hit_test(px, py),
            full_next.hit_test(px, py),
            "round {round} hit_test mismatch at ({px}, {py})"
        );
        assert_eq!(
            applied.hit_test_stack(px, py),
            full_next.hit_test_stack(px, py),
            "round {round} hit_test_stack mismatch at ({px}, {py})"
        );

        // Chain deltas: next round applies on top of `applied`!
        prev_snap = applied;
    }

    let avg_full = total_full_bytes as f64 / 500.0;
    let avg_delta = total_delta_bytes as f64 / 500.0;
    println!(
        "[WP-12 Fuzz] 500 rounds PASSED (final nodes={}): avg full={:.0} B vs avg delta={:.0} B ({:.1}x bandwidth reduction)",
        prev_snap.nodes.len(),
        avg_full,
        avg_delta,
        avg_full / avg_delta.max(1.0)
    );
    assert!(
        avg_delta < avg_full * 0.5,
        "expected delta average ({avg_delta:.0} B) < 50% of full ({avg_full:.0} B)"
    );
}
