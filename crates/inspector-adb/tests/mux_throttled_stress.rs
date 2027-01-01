//! Standalone 13.6 MB/s throttled Wire v2 multiplexing stress test.
//!
//! Kept in its own integration test binary (like `wire_v2_bench` and `json_tape_bench`) so the
//! wall-clock P99 < 6 ms timing check runs isolated from the 47 parallel `--lib` unit tests that
//! spawn subprocesses and loopback servers across shared CI runner vCPUs.

use inspector_adb::{MuxClient, SessionEvent};
use inspector_protocol::{
    AgentMessage, AgentRequest, FLAG_HAS_FOLLOWUP, FLAG_HIGH_PRIO, FLAG_MORE_FRAG,
    FragmentReassembler, MSG_CANCEL_REQ, MSG_DELTA_SNAPSHOT_BIN, MSG_JSON_REQ, MSG_JSON_RESP,
    MSG_SCREENSHOT_BIN, MSG_SNAPSHOT_BIN, MUX_BULK_CHUNK_SIZE, NO_IDX, NodeBuildInput, NodeKind,
    PropertyGroup, PropertyItem, PropertyValue, Rect, Snapshot, SnapshotBuilder, WindowKind,
    WireV2Header, encode_delta_snapshot_bin, encode_snapshot_bin, read_v2_frame,
};
use std::collections::{HashSet, VecDeque};
use std::io::{self, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct OutboundMsg {
    flags: u8,
    msg_type: u16,
    req_id: u32,
    payload: Arc<[u8]>,
    offset: usize,
    enqueued_bulk_chunks: usize,
}

#[derive(Default)]
struct MuxOutbox {
    high_prio: VecDeque<OutboundMsg>,
    bulk: VecDeque<OutboundMsg>,
    closed: bool,
}

/// Single-buffer framed writer throttled accurately to `bytes_per_sec` via `Instant` leaky-bucket
/// pacing (`std::hint::spin_loop()` avoids macOS 26 virtualized CI's ~10-12ms timer coalescing on
/// both `nanosleep` and Darwin `sched_yield`/`swtch_pri` priority depression).
struct ThrottledFrameWriter {
    sock: TcpStream,
    bytes_per_sec: f64,
    next_ready: Instant,
    scratch: Vec<u8>,
    max_overshoot_us: Arc<AtomicU64>,
}

impl ThrottledFrameWriter {
    fn new(sock: TcpStream, bytes_per_sec: f64, max_overshoot_us: Arc<AtomicU64>) -> Self {
        Self {
            sock,
            bytes_per_sec,
            next_ready: Instant::now(),
            scratch: Vec::with_capacity(MUX_BULK_CHUNK_SIZE + 16),
            max_overshoot_us,
        }
    }

    fn write_frame(
        &mut self,
        flags: u8,
        msg_type: u16,
        req_id: u32,
        payload: &[u8],
    ) -> io::Result<()> {
        let hdr = WireV2Header::new(flags, msg_type, req_id, payload.len() as u32).encode();
        self.scratch.clear();
        self.scratch.extend_from_slice(&hdr);
        self.scratch.extend_from_slice(payload);
        self.sock.write_all(&self.scratch)?;

        let wire_time = Duration::from_secs_f64(self.scratch.len() as f64 / self.bytes_per_sec);
        let now = Instant::now();
        let target = self.next_ready.max(now) + wire_time;
        self.next_ready = target;
        while Instant::now() < target {
            std::hint::spin_loop();
        }
        let overshoot_us = Instant::now().saturating_duration_since(target).as_micros() as u64;
        self.max_overshoot_us
            .fetch_max(overshoot_us, Ordering::Relaxed);
        Ok(())
    }
}

/// Throttled 13.6 MB/s (USB 2.0 ADB measured bandwidth) loopback mixed load stress test:
/// - Heavy Bulk responses (256 KB each, chunked at 32 KB with high-prio yield between chunks)
/// - Deterministic preemption proof: high-priority replies wait behind at most 1 in-flight 32 KB chunk
/// - Concurrent high-priority `GetNodeProperties` requests -> P99 < 6 ms!
/// - Single-request timeout -> sends 12B `CancelReq`, 0 session disconnects, live RPCs continue!
#[test]
fn throttled_13_6_mbps_mixed_load_keeps_props_p99_under_6ms_and_timeout_cancels_without_disconnect()
{
    const USB_BYTES_PER_SEC: f64 = 13.6 * 1024.0 * 1024.0;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let cancels_received = Arc::new(Mutex::new(Vec::<u32>::new()));
    let cancels_srv = cancels_received.clone();
    let max_bulk_ahead = Arc::new(AtomicUsize::new(0));
    let max_bulk_ahead_srv = max_bulk_ahead.clone();
    let max_overshoot_us = Arc::new(AtomicU64::new(0));
    let max_overshoot_srv = max_overshoot_us.clone();

    let server = thread::spawn(move || {
        let (sock, _) = listener.accept().unwrap();
        let _ = sock.set_nodelay(true);
        let reader_sock = sock.try_clone().unwrap();

        let outbox = Arc::new((Mutex::new(MuxOutbox::default()), Condvar::new()));
        let outbox_w = outbox.clone();
        let cancelled = Arc::new(Mutex::new(HashSet::<u32>::new()));
        let cancelled_w = cancelled.clone();
        let bulk_chunks_emitted = Arc::new(AtomicUsize::new(0));
        let bulk_chunks_w = bulk_chunks_emitted.clone();
        let bulk_chunks_r = bulk_chunks_emitted.clone();
        let bulk_shot_payload: Arc<[u8]> = vec![0xABu8; 256 * 1024].into();

        let writer_thread = thread::spawn(move || {
            let mut writer = ThrottledFrameWriter::new(sock, USB_BYTES_PER_SEC, max_overshoot_srv);
            let (lock, cv) = &*outbox_w;
            loop {
                let next = {
                    let mut q = lock.lock().unwrap();
                    while q.high_prio.is_empty() && q.bulk.is_empty() && !q.closed {
                        q = cv.wait(q).unwrap();
                    }
                    if q.closed && q.high_prio.is_empty() && q.bulk.is_empty() {
                        break;
                    }
                    if let Some(hp) = q.high_prio.pop_front() {
                        Some((hp, true))
                    } else {
                        q.bulk.pop_front().map(|b| (b, false))
                    }
                };
                let Some((mut msg, is_hp)) = next else {
                    continue;
                };
                if !is_hp && cancelled_w.lock().unwrap().contains(&msg.req_id) {
                    continue;
                }
                if is_hp {
                    let ahead = bulk_chunks_w
                        .load(Ordering::Acquire)
                        .saturating_sub(msg.enqueued_bulk_chunks);
                    max_bulk_ahead_srv.fetch_max(ahead, Ordering::AcqRel);
                    if writer
                        .write_frame(msg.flags, msg.msg_type, msg.req_id, &msg.payload)
                        .is_err()
                    {
                        break;
                    }
                } else if msg.payload.len() <= MUX_BULK_CHUNK_SIZE {
                    if writer
                        .write_frame(msg.flags, msg.msg_type, msg.req_id, &msg.payload)
                        .is_err()
                    {
                        break;
                    }
                    bulk_chunks_w.fetch_add(1, Ordering::Release);
                } else {
                    let rem = msg.payload.len() - msg.offset;
                    let n = rem.min(MUX_BULK_CHUNK_SIZE);
                    let more = msg.offset + n < msg.payload.len();
                    let fl = if more {
                        msg.flags | FLAG_MORE_FRAG
                    } else {
                        msg.flags & !FLAG_MORE_FRAG
                    };
                    if writer
                        .write_frame(
                            fl,
                            msg.msg_type,
                            msg.req_id,
                            &msg.payload[msg.offset..msg.offset + n],
                        )
                        .is_err()
                    {
                        break;
                    }
                    bulk_chunks_w.fetch_add(1, Ordering::Release);
                    if more {
                        msg.offset += n;
                        let mut q = lock.lock().unwrap();
                        q.bulk.push_front(msg);
                    }
                }
            }
        });

        let mut reader = BufReader::new(reader_sock);
        let mut reassembler = FragmentReassembler::new();
        let mut snap_gen = 1u64;
        let mut prev_snap: Option<Snapshot> = None;

        while let Ok((hdr, chunk)) = read_v2_frame(&mut reader) {
            let Ok(Some(frame)) = reassembler.push(hdr, chunk) else {
                continue;
            };
            if frame.msg_type == MSG_CANCEL_REQ {
                cancelled.lock().unwrap().insert(frame.req_id);
                cancels_srv.lock().unwrap().push(frame.req_id);
                continue;
            }
            if frame.msg_type != MSG_JSON_REQ {
                continue;
            }
            let req: AgentRequest = serde_json::from_slice(&frame.payload).unwrap();
            match req {
                AgentRequest::GetNodeProperties { node_id } => {
                    if node_id == 9999 {
                        continue;
                    }
                    let resp = AgentMessage::NodeProperties {
                        node_id,
                        found: true,
                        properties: vec![PropertyItem {
                            key: "alpha".into(),
                            label: "Alpha".into(),
                            group: PropertyGroup::Appearance,
                            value: PropertyValue::Float(1.0),
                            editable: true,
                            readonly_reason: None,
                        }],
                    };
                    let bytes = serde_json::to_vec(&resp).unwrap();
                    let (lock, cv) = &*outbox;
                    lock.lock().unwrap().high_prio.push_back(OutboundMsg {
                        flags: FLAG_HIGH_PRIO,
                        msg_type: MSG_JSON_RESP,
                        req_id: frame.req_id,
                        payload: bytes.into(),
                        offset: 0,
                        enqueued_bulk_chunks: bulk_chunks_r.load(Ordering::Acquire),
                    });
                    cv.notify_one();
                }
                AgentRequest::GetSnapshot {
                    include_screenshot,
                    base_snapshot_gen,
                    ..
                } => {
                    let mut b = SnapshotBuilder::new("com.demo.mux", 7, 1080, 2400, 3.0)
                        .snapshot_gen(snap_gen);
                    let w = b.begin_window(
                        1,
                        WindowKind::Activity,
                        "MainActivity",
                        Rect {
                            left: 0,
                            top: 0,
                            right: 1080,
                            bottom: 2400,
                        },
                    );
                    let r = b.push_node(
                        w,
                        NO_IDX,
                        0,
                        NodeBuildInput {
                            node_id: 1,
                            kind: NodeKind::XmlView,
                            class_name: "android.widget.FrameLayout",
                            simple_name: "FrameLayout",
                            res_id_name: None,
                            source_layout_res: None,
                            fragment_name: None,
                            compose_source: None,
                            text_preview: Some("Root"),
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
                        vec![],
                    );
                    b.finish_node(r);
                    b.end_window(w);
                    let snap = b.build();

                    let (msg_type, tree_bytes) = if let (Some(base), Some(bg)) =
                        (&prev_snap, base_snapshot_gen)
                        && base.snapshot_gen == bg
                    {
                        (
                            MSG_DELTA_SNAPSHOT_BIN,
                            encode_delta_snapshot_bin(base, &snap, include_screenshot),
                        )
                    } else {
                        (
                            MSG_SNAPSHOT_BIN,
                            encode_snapshot_bin(&snap, include_screenshot),
                        )
                    };
                    prev_snap = Some(snap);
                    snap_gen += 1;

                    let tree_flags = if include_screenshot {
                        FLAG_HAS_FOLLOWUP
                    } else {
                        0
                    };
                    let (lock, cv) = &*outbox;
                    {
                        let mut q = lock.lock().unwrap();
                        q.bulk.push_back(OutboundMsg {
                            flags: tree_flags,
                            msg_type,
                            req_id: frame.req_id,
                            payload: tree_bytes.into(),
                            offset: 0,
                            enqueued_bulk_chunks: 0,
                        });
                        if include_screenshot {
                            q.bulk.push_back(OutboundMsg {
                                flags: 0,
                                msg_type: MSG_SCREENSHOT_BIN,
                                req_id: frame.req_id,
                                payload: bulk_shot_payload.clone(),
                                offset: 0,
                                enqueued_bulk_chunks: 0,
                            });
                        }
                    }
                    cv.notify_one();
                }
                _ => {}
            }
        }
        {
            let (lock, cv) = &*outbox;
            lock.lock().unwrap().closed = true;
            cv.notify_all();
        }
        let _ = writer_thread.join();
    });

    let stream = TcpStream::connect(addr).unwrap();
    let (client, event_rx) = MuxClient::from_connected_stream(stream, None).unwrap();
    let client = Arc::new(client);

    // 1. Verify progressive tree-then-image delivery & DeltaSnapshot on 2nd snapshot
    let p1 = client
        .fetch_snapshot_progressive(None, true, true, Duration::from_secs(2))
        .unwrap();
    assert!(!p1.used_delta);
    let (_, shot1) = p1.into_complete(Duration::from_secs(2)).unwrap();
    assert_eq!(shot1.len(), 256 * 1024);

    let p2 = client
        .fetch_snapshot_progressive(None, true, true, Duration::from_secs(2))
        .unwrap();
    assert!(p2.used_delta, "second snapshot should use DeltaSnapshot");
    let _ = p2.into_complete(Duration::from_secs(2)).unwrap();

    // 2. Continuously flood heavy Bulk traffic (256 KB snapshots = 8 x 32 KB chunks at 13.6 MB/s)
    //    for the entire duration of the 100 high-priority GetNodeProperties probes.
    let stop_bulk = Arc::new(AtomicBool::new(false));
    let stop_bulk_bg = stop_bulk.clone();
    let bulk_completed = Arc::new(AtomicUsize::new(0));
    let bulk_completed_bg = bulk_completed.clone();
    let bulk_client = client.clone();
    let bulk_handle = thread::spawn(move || {
        while !stop_bulk_bg.load(Ordering::Acquire) || bulk_completed_bg.load(Ordering::Acquire) < 4
        {
            let p = bulk_client
                .fetch_snapshot_progressive(None, true, true, Duration::from_secs(3))
                .unwrap();
            let (_, shot) = p.into_complete(Duration::from_secs(3)).unwrap();
            assert_eq!(shot.len(), 256 * 1024);
            bulk_completed_bg.fetch_add(1, Ordering::AcqRel);
        }
    });

    // Wait briefly so 32 KB Bulk chunks are actively streaming across the throttled link.
    let warmup_end = Instant::now() + Duration::from_millis(8);
    while Instant::now() < warmup_end {
        std::hint::spin_loop();
    }

    // 3. Concurrently fire 100 high-priority GetNodeProperties + 2 single-request timeouts
    let mut prop_latencies_ms = Vec::with_capacity(100);
    for i in 0..100u64 {
        let t0 = Instant::now();
        let msg = client
            .request_json(
                &AgentRequest::GetNodeProperties { node_id: i + 1 },
                true,
                Duration::from_secs(2),
            )
            .unwrap();
        let dt = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(matches!(
            msg,
            AgentMessage::NodeProperties { found: true, .. }
        ));
        prop_latencies_ms.push(dt);

        if i == 25 || i == 75 {
            let err = client
                .request_json(
                    &AgentRequest::GetNodeProperties { node_id: 9999 },
                    true,
                    Duration::from_millis(25),
                )
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        }
    }

    stop_bulk.store(true, Ordering::Release);
    bulk_handle.join().unwrap();
    let total_bulk = bulk_completed.load(Ordering::Acquire);
    assert!(
        total_bulk >= 4,
        "expected >= 4 heavy Bulk snapshots completed under concurrent load, got {total_bulk}"
    );

    while let Ok(ev) = event_rx.try_recv() {
        assert!(
            !matches!(ev, SessionEvent::Disconnected { .. }),
            "single-request timeout must NEVER disconnect session, got {ev:?}"
        );
    }

    let post = client
        .request_json(
            &AgentRequest::GetNodeProperties { node_id: 77 },
            true,
            Duration::from_secs(1),
        )
        .unwrap();
    assert!(matches!(
        post,
        AgentMessage::NodeProperties { node_id: 77, .. }
    ));

    prop_latencies_ms.sort_by(|a, b| a.total_cmp(b));
    let p50 = prop_latencies_ms[prop_latencies_ms.len() / 2];
    let p95 = prop_latencies_ms[(prop_latencies_ms.len() * 95).div_ceil(100) - 1];
    let p99 = prop_latencies_ms[(prop_latencies_ms.len() * 99).div_ceil(100) - 1];
    let max = *prop_latencies_ms.last().unwrap();
    let max_ahead = max_bulk_ahead.load(Ordering::Acquire);
    let overshoot_ms = max_overshoot_us.load(Ordering::Relaxed) as f64 / 1000.0;
    println!(
        "[WP-12 Mux 13.6MB/s] GetNodeProperties under heavy Bulk: p50={p50:.2}ms, p95={p95:.2}ms, p99={p99:.2}ms, max={max:.2}ms, max_bulk_ahead={max_ahead}, writer_overshoot_max={overshoot_ms:.2}ms, bulk={total_bulk}, cancels={}",
        cancels_received.lock().unwrap().len()
    );

    assert!(
        max_ahead <= 1,
        "high-priority frame waited behind {max_ahead} Bulk chunks (max 1 in-flight 32KB chunk)"
    );
    assert!(
        p99 < 6.0,
        "GetNodeProperties P99 under 13.6 MB/s Bulk exceeded 6ms gate: {p99:.2}ms"
    );
    assert_eq!(
        cancels_received.lock().unwrap().len(),
        2,
        "expected exactly 2 CancelReq frames delivered to server"
    );

    client.close_sync();
    drop(client);
    let _ = server.join();
}
