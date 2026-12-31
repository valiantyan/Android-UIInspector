//! Full-duplex AUI Wire v2 multiplexed transport (`MuxClient`).
//!
//! Eliminates the global `Mutex<RpcChannel>` bottleneck:
//! - Independent `reader` thread + priority `writer` thread + `inflight: HashMap<u32, Sender>`
//! - Per-request timeout removes `inflight[req_id]` and sends a 12-byte `CancelReq(req_id)`
//!   without ever calling `shutdown(Shutdown::Both)` on the active session
//! - Supports progressive tree-then-image snapshot delivery and transparent `DeltaSnapshot`
//!   application against the latest session baseline

use crate::WakeCallback;
use crate::session::SessionEvent;
use inspector_protocol::{
    AgentMessage, AgentRequest, DirtyRectPatch, FLAG_HAS_FOLLOWUP, FLAG_HIGH_PRIO, FLAG_MORE_FRAG,
    FragmentReassembler, MSG_CANCEL_REQ, MSG_DELTA_SNAPSHOT_BIN, MSG_FRAME_UNCHANGED, MSG_JSON_REQ,
    MSG_JSON_RESP, MSG_NET_BODY_CHUNK_BIN, MSG_NET_EVENT_BIN, MSG_NET_HISTORY_BIN, MSG_PUSH_EVENT,
    MSG_SCREENSHOT_BIN, MSG_SCREENSHOT_DIRTY_BIN, MSG_SNAPSHOT_BIN, MUX_BULK_CHUNK_SIZE,
    NetBodyReassembler, NetHistoryFrame, NetworkRecord, PropertyItem, PropertyValue, Rect,
    Snapshot, apply_delta_snapshot_bin, decode_dirty_rect_bin, decode_net_body_chunk_bin,
    decode_net_event_bin, decode_net_history_bin, decode_snapshot_bin, decode_v2_json_payload,
    read_v2_frame, write_v2_frame,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, BufReader, BufWriter, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::Duration;

/// Screenshot delivery variant returned asynchronously by Wire v2 snapshots or dirty-rect queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenshotUpdate {
    /// Full-frame JPEG or PNG bytes.
    Full(Vec<u8>),
    /// 64-bit content hash matched previous frame (0-byte wire skip; reuse existing desktop surface).
    Unchanged,
    /// Lossless PNG dirty-rect pixel patch composited onto the current desktop surface (`ΔRGB = 0`).
    DirtyRect(DirtyRectPatch),
}

/// Progressive snapshot response delivering the flat UI tree immediately (~4-6ms) while the
/// optional screenshot update arrives asynchronously on `screenshot_rx`.
pub struct ProgressiveSnapshot {
    pub snapshot: Snapshot,
    pub used_delta: bool,
    pub wire_bytes: usize,
    pub req_id: u32,
    pub screenshot_rx: Option<mpsc::Receiver<io::Result<ScreenshotUpdate>>>,
}

impl ProgressiveSnapshot {
    /// Blocks until the asynchronous screenshot arrives (if any) and returns `(Snapshot, bytes)`.
    pub fn into_complete(self, timeout: Duration) -> io::Result<(Snapshot, Vec<u8>)> {
        let (snap, update) = self.into_complete_update(timeout)?;
        let shot = match update {
            Some(ScreenshotUpdate::Full(bytes)) => bytes,
            Some(ScreenshotUpdate::DirtyRect(patch)) => patch.data,
            Some(ScreenshotUpdate::Unchanged) | None => Vec::new(),
        };
        Ok((snap, shot))
    }

    /// Blocks until the asynchronous screenshot update arrives and preserves `Full`/`Unchanged`/`DirtyRect`.
    pub fn into_complete_update(
        self,
        timeout: Duration,
    ) -> io::Result<(Snapshot, Option<ScreenshotUpdate>)> {
        let update = match self.screenshot_rx {
            Some(rx) => match rx.recv_timeout(timeout) {
                Ok(Ok(u)) => Some(u),
                Ok(Err(e)) => return Err(e),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
            },
            None => None,
        };
        Ok((self.snapshot, update))
    }
}

/// Handle returned by [`InspectorSession::start_node_properties_request`] enabling single-slot
/// Latest-Wins cancellation via 12-byte `CancelReq(req_id)`.
pub struct NodePropsHandle {
    pub req_id: u32,
    rx: mpsc::Receiver<InflightEvent>,
    cancel_fn: Option<Arc<dyn Fn(u32) + Send + Sync>>,
}

impl NodePropsHandle {
    pub(crate) fn immediate(props: Vec<PropertyItem>) -> Self {
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(InflightEvent::JsonMessage(Box::new(
            AgentMessage::NodeProperties {
                node_id: 0,
                properties: props,
                found: true,
            },
        )));
        Self {
            req_id: 0,
            rx,
            cancel_fn: None,
        }
    }

    pub fn recv_timeout(self, timeout: Duration) -> io::Result<Vec<PropertyItem>> {
        match self.rx.recv_timeout(timeout) {
            Ok(InflightEvent::JsonMessage(msg)) => match *msg {
                AgentMessage::NodeProperties { properties, .. } => Ok(properties),
                AgentMessage::Error { message } => Err(io::Error::other(message)),
                other => Err(io::Error::other(format!("Unexpected response: {other:?}"))),
            },
            Ok(InflightEvent::Error(e)) => Err(io::Error::other(e)),
            Ok(_) => Err(io::Error::other(
                "Unexpected binary frame for NodeProperties",
            )),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(cancel) = &self.cancel_fn {
                    cancel(self.req_id);
                }
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "GetNodeProperties timed out",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "NodeProperties request cancelled or disconnected",
            )),
        }
    }
}

pub(crate) enum InflightEvent {
    JsonMessage(Box<AgentMessage>),
    BinaryTree {
        msg_type: u16,
        payload: Vec<u8>,
        has_followup: bool,
    },
    Screenshot(ScreenshotUpdate),
    NetHistory(Vec<u8>),
    Error(String),
}

struct OutboundMsg {
    flags: u8,
    msg_type: u16,
    req_id: u32,
    payload: Vec<u8>,
    offset: usize,
}

#[derive(Default)]
struct MuxOutbox {
    high_prio: VecDeque<OutboundMsg>,
    bulk: VecDeque<OutboundMsg>,
    closed: bool,
}

pub(crate) struct MuxClient {
    next_req_id: AtomicU32,
    inflight: Arc<Mutex<HashMap<u32, mpsc::Sender<InflightEvent>>>>,
    cancelled_reqs: Arc<Mutex<HashSet<u32>>>,
    outbox: Arc<(Mutex<MuxOutbox>, Condvar)>,
    last_snapshot: Mutex<Option<Arc<Snapshot>>>,
    closed: Arc<AtomicBool>,
    shutdown_handle: TcpStream,
}

impl MuxClient {
    pub(crate) fn from_connected_stream(
        stream: TcpStream,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let reader_sock = stream.try_clone()?;
        let shutdown_handle = stream.try_clone()?;

        let inflight: Arc<Mutex<HashMap<u32, mpsc::Sender<InflightEvent>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let cancelled_reqs: Arc<Mutex<HashSet<u32>>> = Arc::new(Mutex::new(HashSet::new()));
        let outbox = Arc::new((Mutex::new(MuxOutbox::default()), Condvar::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let (event_tx, event_rx) = mpsc::channel();

        // Dedicated Writer thread: drains all high-priority frames (including 12B CancelReq)
        // before each 32 KB Bulk chunk so Bulk traffic never starves interactive RPCs.
        {
            let outbox_w = outbox.clone();
            let closed_w = closed.clone();
            let shutdown_w = shutdown_handle.try_clone()?;
            thread::Builder::new()
                .name("aui-mux-writer".into())
                .spawn(move || {
                    let mut writer = BufWriter::with_capacity(32 * 1024, stream);
                    let (lock, cv) = &*outbox_w;
                    loop {
                        let next_item = {
                            let mut q = match lock.lock() {
                                Ok(g) => g,
                                Err(_) => break,
                            };
                            while q.high_prio.is_empty() && q.bulk.is_empty() && !q.closed {
                                q = match cv.wait(q) {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                            }
                            if q.closed {
                                break;
                            }
                            if let Some(hp) = q.high_prio.pop_front() {
                                Some((hp, true))
                            } else {
                                q.bulk.pop_front().map(|b| (b, false))
                            }
                        };
                        let Some((mut msg, is_hp)) = next_item else {
                            continue;
                        };
                        if is_hp || msg.payload.len() <= MUX_BULK_CHUNK_SIZE {
                            if write_v2_frame(
                                &mut writer,
                                msg.flags,
                                msg.msg_type,
                                msg.req_id,
                                &msg.payload,
                            )
                            .is_err()
                            {
                                closed_w.store(true, Ordering::Release);
                                let _ = shutdown_w.shutdown(Shutdown::Both);
                                break;
                            }
                        } else {
                            let remaining = msg.payload.len() - msg.offset;
                            let chunk_len = remaining.min(MUX_BULK_CHUNK_SIZE);
                            let more = msg.offset + chunk_len < msg.payload.len();
                            let chunk_flags = if more {
                                msg.flags | FLAG_MORE_FRAG
                            } else {
                                msg.flags & !FLAG_MORE_FRAG
                            };
                            if write_v2_frame(
                                &mut writer,
                                chunk_flags,
                                msg.msg_type,
                                msg.req_id,
                                &msg.payload[msg.offset..msg.offset + chunk_len],
                            )
                            .is_err()
                            {
                                closed_w.store(true, Ordering::Release);
                                let _ = shutdown_w.shutdown(Shutdown::Both);
                                break;
                            }
                            if more {
                                msg.offset += chunk_len;
                                if let Ok(mut q) = lock.lock()
                                    && !q.closed
                                {
                                    q.bulk.push_front(msg);
                                }
                            }
                        }
                    }
                    let _ = writer.flush();
                })?;
        }

        // Dedicated Reader thread: demultiplexes fragments by `req_id`, routes push events
        // directly to `WakeCallback`, and silently discards late responses to cancelled `req_id`s.
        {
            let inflight_r = inflight.clone();
            let cancelled_r = cancelled_reqs.clone();
            let outbox_r = outbox.clone();
            let closed_r = closed.clone();
            let emit_event = move |ev: SessionEvent| {
                if event_tx.send(ev).is_ok()
                    && let Some(cb) = &wake
                {
                    cb();
                }
            };
            thread::Builder::new()
                .name("aui-mux-reader".into())
                .spawn(move || {
                    let mut reader = BufReader::with_capacity(64 * 1024, reader_sock);
                    let mut reassembler = FragmentReassembler::new();
                    let mut net_body_reassembler = NetBodyReassembler::new();
                    let disconnect_reason: String = loop {
                        // Purge any cancelled partial reassemblies promptly
                        if let Ok(mut cset) = cancelled_r.lock()
                            && !cset.is_empty()
                        {
                            for &rid in cset.iter() {
                                reassembler.discard_req(rid);
                            }
                            if cset.len() > 256 {
                                cset.clear();
                            }
                        }
                        let (hdr, chunk) = match read_v2_frame(&mut reader) {
                            Ok(v) => v,
                            Err(e) => break e.to_string(),
                        };
                        let frame = match reassembler.push(hdr, chunk) {
                            Ok(Some(f)) => f,
                            Ok(None) => continue,
                            Err(e) => break format!("Wire v2 reassembly error: {e}"),
                        };
                        match frame.msg_type {
                            MSG_PUSH_EVENT => {
                                match decode_v2_json_payload::<AgentMessage>(
                                    frame.flags,
                                    &frame.payload,
                                ) {
                                    Ok(AgentMessage::PageChanged { reason }) => {
                                        emit_event(SessionEvent::PageChanged { reason });
                                    }
                                    Ok(AgentMessage::NetworkEvent { record }) => {
                                        emit_event(SessionEvent::NetworkEvent(Box::new(record)));
                                    }
                                    Ok(_) => {}
                                    Err(e) => break format!("Push decode error: {e}"),
                                }
                            }
                            MSG_JSON_RESP => {
                                let sender = inflight_r
                                    .lock()
                                    .ok()
                                    .and_then(|mut m| m.remove(&frame.req_id));
                                if let Some(tx) = sender {
                                    match decode_v2_json_payload::<AgentMessage>(
                                        frame.flags,
                                        &frame.payload,
                                    ) {
                                        Ok(msg) => {
                                            let _ =
                                                tx.send(InflightEvent::JsonMessage(Box::new(msg)));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(InflightEvent::Error(format!(
                                                "JSON decode error: {e}"
                                            )));
                                        }
                                    }
                                }
                            }
                            MSG_SNAPSHOT_BIN | MSG_DELTA_SNAPSHOT_BIN => {
                                let has_followup =
                                    (frame.flags & inspector_protocol::FLAG_HAS_FOLLOWUP) != 0;
                                let sender = inflight_r.lock().ok().and_then(|mut m| {
                                    if has_followup {
                                        m.get(&frame.req_id).cloned()
                                    } else {
                                        m.remove(&frame.req_id)
                                    }
                                });
                                if let Some(tx) = sender {
                                    let _ = tx.send(InflightEvent::BinaryTree {
                                        msg_type: frame.msg_type,
                                        payload: frame.payload,
                                        has_followup,
                                    });
                                }
                            }
                            MSG_NET_EVENT_BIN => match decode_net_event_bin(&frame.payload) {
                                Ok(ev) => {
                                    emit_event(SessionEvent::NetworkEvent(Box::new(ev.record)));
                                }
                                Err(e) => break format!("Binary net event decode error: {e}"),
                            },
                            MSG_NET_BODY_CHUNK_BIN => {
                                match decode_net_body_chunk_bin(&frame.payload)
                                    .and_then(|chunk| net_body_reassembler.push(chunk))
                                {
                                    Ok(Some((request_id, is_response, body))) => {
                                        emit_event(SessionEvent::NetworkBodyReady {
                                            request_id,
                                            is_response,
                                            body,
                                        });
                                    }
                                    Ok(None) => {}
                                    Err(e) => break format!("Binary net body chunk error: {e}"),
                                }
                            }
                            MSG_NET_HISTORY_BIN => {
                                let has_more = (frame.flags & FLAG_HAS_FOLLOWUP) != 0;
                                let sender = inflight_r.lock().ok().and_then(|mut m| {
                                    if has_more {
                                        m.get(&frame.req_id).cloned()
                                    } else {
                                        m.remove(&frame.req_id)
                                    }
                                });
                                if let Some(tx) = sender {
                                    let _ = tx.send(InflightEvent::NetHistory(frame.payload));
                                }
                            }
                            MSG_SCREENSHOT_BIN => {
                                let sender = inflight_r
                                    .lock()
                                    .ok()
                                    .and_then(|mut m| m.remove(&frame.req_id));
                                if let Some(tx) = sender {
                                    let _ = tx.send(InflightEvent::Screenshot(
                                        ScreenshotUpdate::Full(frame.payload),
                                    ));
                                }
                            }
                            MSG_SCREENSHOT_DIRTY_BIN => {
                                let sender = inflight_r
                                    .lock()
                                    .ok()
                                    .and_then(|mut m| m.remove(&frame.req_id));
                                if let Some(tx) = sender {
                                    match decode_dirty_rect_bin(&frame.payload) {
                                        Ok(patch) => {
                                            let _ = tx.send(InflightEvent::Screenshot(
                                                ScreenshotUpdate::DirtyRect(patch),
                                            ));
                                        }
                                        Err(e) => {
                                            let _ = tx.send(InflightEvent::Error(format!(
                                                "Dirty rect decode error: {e}"
                                            )));
                                        }
                                    }
                                }
                            }
                            MSG_FRAME_UNCHANGED => {
                                let sender = inflight_r
                                    .lock()
                                    .ok()
                                    .and_then(|mut m| m.remove(&frame.req_id));
                                if let Some(tx) = sender {
                                    let _ = tx.send(InflightEvent::Screenshot(
                                        ScreenshotUpdate::Unchanged,
                                    ));
                                }
                            }
                            MSG_CANCEL_REQ => {
                                reassembler.discard_req(frame.req_id);
                                if let Some(tx) = inflight_r
                                    .lock()
                                    .ok()
                                    .and_then(|mut m| m.remove(&frame.req_id))
                                {
                                    let _ = tx.send(InflightEvent::Error(
                                        "Request cancelled by peer".into(),
                                    ));
                                }
                            }
                            _ => {}
                        }
                    };

                    closed_r.store(true, Ordering::Release);
                    {
                        let (lock, cv) = &*outbox_r;
                        if let Ok(mut q) = lock.lock() {
                            q.closed = true;
                            cv.notify_all();
                        }
                    }
                    if let Ok(mut map) = inflight_r.lock() {
                        for (_, tx) in map.drain() {
                            let _ = tx.send(InflightEvent::Error(disconnect_reason.clone()));
                        }
                    }
                    emit_event(SessionEvent::Disconnected {
                        reason: disconnect_reason,
                    });
                })?;
        }

        Ok((
            Self {
                next_req_id: AtomicU32::new(1),
                inflight,
                cancelled_reqs,
                outbox,
                last_snapshot: Mutex::new(None),
                closed,
                shutdown_handle,
            },
            event_rx,
        ))
    }

    fn alloc_req_id(&self) -> u32 {
        loop {
            let id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                return id;
            }
        }
    }

    fn enqueue(&self, msg: OutboundMsg, high_prio: bool) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "Wire v2 connection closed",
            ));
        }
        let (lock, cv) = &*self.outbox;
        let mut q = lock
            .lock()
            .map_err(|_| io::Error::other("Wire v2 outbox poisoned"))?;
        if q.closed {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "Wire v2 connection closed",
            ));
        }
        if high_prio {
            q.high_prio.push_back(msg);
        } else {
            q.bulk.push_back(msg);
        }
        cv.notify_one();
        Ok(())
    }

    /// Cancels an in-flight request by removing `inflight[req_id]` and sending a 12-byte
    /// high-priority `CancelReq(req_id)` frame — NEVER shuts down the live socket!
    pub(crate) fn cancel_request(&self, req_id: u32) {
        if req_id == 0 {
            return;
        }
        if let Ok(mut map) = self.inflight.lock() {
            map.remove(&req_id);
        }
        if let Ok(mut cset) = self.cancelled_reqs.lock() {
            cset.insert(req_id);
        }
        let _ = self.enqueue(
            OutboundMsg {
                flags: FLAG_HIGH_PRIO,
                msg_type: MSG_CANCEL_REQ,
                req_id,
                payload: Vec::new(),
                offset: 0,
            },
            true,
        );
    }

    fn send_request(
        &self,
        req: &AgentRequest,
        high_prio: bool,
    ) -> io::Result<(u32, mpsc::Receiver<InflightEvent>)> {
        let payload =
            serde_json::to_vec(req).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let req_id = self.alloc_req_id();
        let (tx, rx) = mpsc::channel();
        {
            let mut map = self
                .inflight
                .lock()
                .map_err(|_| io::Error::other("inflight map poisoned"))?;
            if self.closed.load(Ordering::Acquire) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "Wire v2 connection closed",
                ));
            }
            map.insert(req_id, tx);
        }
        let flags = if high_prio { FLAG_HIGH_PRIO } else { 0 };
        if let Err(e) = self.enqueue(
            OutboundMsg {
                flags,
                msg_type: MSG_JSON_REQ,
                req_id,
                payload,
                offset: 0,
            },
            high_prio,
        ) {
            if let Ok(mut map) = self.inflight.lock() {
                map.remove(&req_id);
            }
            return Err(e);
        }
        Ok((req_id, rx))
    }

    pub(crate) fn request_json(
        &self,
        req: &AgentRequest,
        high_prio: bool,
        timeout: Duration,
    ) -> io::Result<AgentMessage> {
        let (req_id, rx) = self.send_request(req, high_prio)?;
        match rx.recv_timeout(timeout) {
            Ok(InflightEvent::JsonMessage(msg)) => Ok(*msg),
            Ok(InflightEvent::Error(err)) => Err(io::Error::other(err)),
            Ok(_) => Err(io::Error::other("Unexpected binary frame for JSON request")),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Single-request timeout cancels ONLY this req_id without killing the session!
                self.cancel_request(req_id);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Agent Wire v2 response timed out",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "Agent Wire v2 connection closed",
            )),
        }
    }

    pub(crate) fn start_node_properties_request(
        &self,
        node_id: u64,
    ) -> io::Result<NodePropsHandle> {
        let (req_id, rx) = self.send_request(&AgentRequest::GetNodeProperties { node_id }, true)?;
        let inflight = self.inflight.clone();
        let cancelled = self.cancelled_reqs.clone();
        let outbox = self.outbox.clone();
        let closed = self.closed.clone();
        let cancel_fn: Arc<dyn Fn(u32) + Send + Sync> = Arc::new(move |rid| {
            if let Ok(mut m) = inflight.lock() {
                m.remove(&rid);
            }
            if let Ok(mut c) = cancelled.lock() {
                c.insert(rid);
            }
            if !closed.load(Ordering::Acquire) {
                let (lock, cv) = &*outbox;
                if let Ok(mut q) = lock.lock()
                    && !q.closed
                {
                    q.high_prio.push_back(OutboundMsg {
                        flags: FLAG_HIGH_PRIO,
                        msg_type: MSG_CANCEL_REQ,
                        req_id: rid,
                        payload: Vec::new(),
                        offset: 0,
                    });
                    cv.notify_one();
                }
            }
        });
        Ok(NodePropsHandle {
            req_id,
            rx,
            cancel_fn: Some(cancel_fn),
        })
    }

    fn decode_progressive_tree_response(
        &self,
        req_id: u32,
        rx: mpsc::Receiver<InflightEvent>,
        base: Option<Arc<Snapshot>>,
        timeout: Duration,
    ) -> io::Result<ProgressiveSnapshot> {
        let first = match rx.recv_timeout(timeout) {
            Ok(ev) => ev,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.cancel_request(req_id);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Snapshot tree response timed out",
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "Agent Wire v2 connection closed",
                ));
            }
        };

        match first {
            InflightEvent::BinaryTree {
                msg_type,
                payload,
                has_followup,
            } => {
                let wire_bytes = payload.len();
                let (snap, used_delta, bin_has_shot) = if msg_type == MSG_DELTA_SNAPSHOT_BIN {
                    let base_snap = base.as_deref().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "received DeltaSnapshot without local baseline",
                        )
                    })?;
                    let (applied, shot_flag) = apply_delta_snapshot_bin(base_snap, &payload)?;
                    (applied, true, shot_flag)
                } else {
                    let (full, shot_flag) = decode_snapshot_bin(&payload)?;
                    (full, false, shot_flag)
                };

                if let Ok(mut guard) = self.last_snapshot.lock() {
                    *guard = Some(Arc::new(snap.clone()));
                }

                let screenshot_rx = if has_followup || bin_has_shot {
                    let (shot_tx, shot_rx) = mpsc::channel();
                    thread::Builder::new()
                        .name(format!("aui-shot-wait-{req_id}"))
                        .spawn(move || match rx.recv_timeout(Duration::from_secs(8)) {
                            Ok(InflightEvent::Screenshot(update)) => {
                                let _ = shot_tx.send(Ok(update));
                            }
                            Ok(InflightEvent::Error(e)) => {
                                let _ = shot_tx.send(Err(io::Error::other(e)));
                            }
                            Ok(_) => {
                                let _ = shot_tx.send(Ok(ScreenshotUpdate::Full(Vec::new())));
                            }
                            Err(_) => {
                                let _ = shot_tx.send(Ok(ScreenshotUpdate::Full(Vec::new())));
                            }
                        })
                        .ok();
                    Some(shot_rx)
                } else {
                    None
                };

                Ok(ProgressiveSnapshot {
                    snapshot: snap,
                    used_delta,
                    wire_bytes,
                    req_id,
                    screenshot_rx,
                })
            }
            InflightEvent::JsonMessage(msg) => match *msg {
                AgentMessage::PropertyUpdated {
                    ok: false, error, ..
                } => Err(io::Error::other(
                    error.unwrap_or_else(|| "Property update failed".into()),
                )),
                AgentMessage::Error { message } => Err(io::Error::other(message)),
                other => Err(io::Error::other(format!(
                    "Unexpected JSON reply for binary snapshot: {other:?}"
                ))),
            },
            InflightEvent::Error(e) => Err(io::Error::other(e)),
            InflightEvent::Screenshot(_) | InflightEvent::NetHistory(_) => Err(io::Error::other(
                "Received unexpected binary frame before snapshot tree",
            )),
        }
    }

    pub(crate) fn fetch_snapshot_progressive(
        &self,
        property_node_id: Option<u64>,
        include_screenshot: bool,
        allow_delta: bool,
        timeout: Duration,
    ) -> io::Result<ProgressiveSnapshot> {
        let base = if allow_delta {
            self.last_snapshot.lock().ok().and_then(|g| g.clone())
        } else {
            None
        };
        let base_gen = base.as_ref().map(|s| s.snapshot_gen).filter(|&g| g != 0);
        let req = AgentRequest::GetSnapshot {
            include_screenshot,
            include_properties: false,
            property_node_id,
            base_snapshot_gen: base_gen,
        };
        let (req_id, rx) = self.send_request(&req, false)?;
        match self.decode_progressive_tree_response(req_id, rx, base, timeout) {
            Ok(prog) => Ok(prog),
            Err(e) if allow_delta && e.kind() == io::ErrorKind::InvalidData => {
                // Baseline drift recovery: request a clean full binary snapshot once
                if let Ok(mut guard) = self.last_snapshot.lock() {
                    *guard = None;
                }
                let full_req = AgentRequest::GetSnapshot {
                    include_screenshot,
                    include_properties: false,
                    property_node_id,
                    base_snapshot_gen: None,
                };
                let (rid2, rx2) = self.send_request(&full_req, false)?;
                self.decode_progressive_tree_response(rid2, rx2, None, timeout)
            }
            Err(e) => Err(e),
        }
    }

    pub(crate) fn set_property_and_sync_progressive(
        &self,
        node_id: u64,
        key: &str,
        value: PropertyValue,
        include_screenshot: bool,
        prefer_dirty_rect: bool,
        timeout: Duration,
    ) -> io::Result<ProgressiveSnapshot> {
        let base = self.last_snapshot.lock().ok().and_then(|g| g.clone());
        let base_gen = base.as_ref().map(|s| s.snapshot_gen).filter(|&g| g != 0);
        let req = AgentRequest::SetPropertyAndSync {
            node_id,
            key: key.to_string(),
            value,
            include_screenshot,
            prefer_dirty_rect,
            base_snapshot_gen: base_gen,
        };
        let (req_id, rx) = self.send_request(&req, true)?;
        self.decode_progressive_tree_response(req_id, rx, base, timeout)
    }

    pub(crate) fn fetch_dirty_screenshot(
        &self,
        node_id: u64,
        dirty_rect: Option<Rect>,
        await_frame: bool,
        timeout: Duration,
    ) -> io::Result<ScreenshotUpdate> {
        let req = AgentRequest::GetDirtyScreenshot {
            node_id,
            dirty_rect,
            await_frame,
        };
        let (req_id, rx) = self.send_request(&req, true)?;
        match rx.recv_timeout(timeout) {
            Ok(InflightEvent::Screenshot(update)) => Ok(update),
            Ok(InflightEvent::Error(e)) => Err(io::Error::other(e)),
            Ok(InflightEvent::JsonMessage(msg)) => match *msg {
                AgentMessage::Error { message } => Err(io::Error::other(message)),
                other => Err(io::Error::other(format!(
                    "Unexpected reply for GetDirtyScreenshot: {other:?}"
                ))),
            },
            Ok(_) => Err(io::Error::other("Unexpected frame for GetDirtyScreenshot")),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.cancel_request(req_id);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "GetDirtyScreenshot timed out",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "Agent Wire v2 connection closed",
            )),
        }
    }

    /// Streams per-record `MSG_NET_HISTORY_BIN` frames until `HIST_FLAG_END` (or falls back to
    /// legacy `AgentMessage::NetworkHistory` JSON when talking to older v2 probes).
    pub(crate) fn request_network_history(
        &self,
        req: &AgentRequest,
        timeout: Duration,
    ) -> io::Result<(Vec<NetworkRecord>, bool, u32)> {
        let (req_id, rx) = self.send_request(req, false)?;
        let mut records = Vec::new();
        loop {
            match rx.recv_timeout(timeout) {
                Ok(InflightEvent::NetHistory(payload)) => match decode_net_history_bin(&payload)? {
                    NetHistoryFrame::Record(ev) => records.push(ev.record),
                    NetHistoryFrame::End {
                        capturing,
                        hooked_okhttp_count,
                        ..
                    } => return Ok((records, capturing, hooked_okhttp_count)),
                },
                Ok(InflightEvent::JsonMessage(msg)) => match *msg {
                    AgentMessage::NetworkHistory {
                        records,
                        capturing,
                        hooked_okhttp_count,
                    } => return Ok((records, capturing, hooked_okhttp_count)),
                    AgentMessage::Error { message } => return Err(io::Error::other(message)),
                    other => {
                        return Err(io::Error::other(format!(
                            "Unexpected history response: {other:?}"
                        )));
                    }
                },
                Ok(InflightEvent::Error(e)) => return Err(io::Error::other(e)),
                Ok(_) => return Err(io::Error::other("Unexpected binary frame during history")),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.cancel_request(req_id);
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "GetNetworkHistory timed out",
                    ));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionReset,
                        "Agent Wire v2 connection closed",
                    ));
                }
            }
        }
    }

    pub(crate) fn close_sync(&self) {
        self.closed.store(true, Ordering::Release);
        let (lock, cv) = &*self.outbox;
        if let Ok(mut q) = lock.lock() {
            q.closed = true;
            cv.notify_all();
        }
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
    }
}

impl Drop for MuxClient {
    fn drop(&mut self) {
        self.close_sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{
        FLAG_HAS_FOLLOWUP, NO_IDX, NodeBuildInput, NodeKind, PropertyGroup, Rect, SnapshotBuilder,
        WindowKind, encode_delta_snapshot_bin, encode_snapshot_bin,
    };
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    struct TokenBucketWriter<W: Write> {
        inner: W,
        bytes_per_sec: f64,
        next_ready: Instant,
    }

    impl<W: Write> TokenBucketWriter<W> {
        fn new(inner: W, bytes_per_sec: f64) -> Self {
            Self {
                inner,
                bytes_per_sec,
                next_ready: Instant::now(),
            }
        }
    }

    impl<W: Write> Write for TokenBucketWriter<W> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let n = self.inner.write(buf)?;
            let wire_time = Duration::from_secs_f64(n as f64 / self.bytes_per_sec);
            let now = Instant::now();
            // Leaky-bucket pacing: cap idle burst credit at 0 and avoid macOS nanosleep
            // timer-coalescing oversleep (which can stretch a 2.35ms sleep to 10ms+ on busy CI VMs).
            let target = self.next_ready.max(now) + wire_time;
            self.next_ready = target;
            loop {
                let current = Instant::now();
                if current >= target {
                    break;
                }
                let rem = target - current;
                if rem > Duration::from_millis(1) {
                    thread::sleep(Duration::from_micros(250));
                } else {
                    thread::yield_now();
                }
            }
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    /// Throttled 13.6 MB/s (USB 2.0 ADB measured bandwidth) loopback mixed load stress test:
    /// - Heavy Bulk responses (256 KB each, chunked at 32 KB with high-prio yield between chunks)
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

        let server = thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            let _ = sock.set_nodelay(true);
            let reader_sock = sock.try_clone().unwrap();

            let outbox = Arc::new((Mutex::new(MuxOutbox::default()), Condvar::new()));
            let outbox_w = outbox.clone();
            let cancelled = Arc::new(Mutex::new(HashSet::<u32>::new()));
            let cancelled_w = cancelled.clone();

            // Server MuxWriter throttled to exact 13.6 MB/s with 32 KB Bulk chunk preemption
            let writer_thread = thread::spawn(move || {
                let mut writer = TokenBucketWriter::new(sock, USB_BYTES_PER_SEC);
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
                    if is_hp || msg.payload.len() <= MUX_BULK_CHUNK_SIZE {
                        if write_v2_frame(
                            &mut writer,
                            msg.flags,
                            msg.msg_type,
                            msg.req_id,
                            &msg.payload,
                        )
                        .is_err()
                        {
                            break;
                        }
                    } else {
                        let rem = msg.payload.len() - msg.offset;
                        let n = rem.min(MUX_BULK_CHUNK_SIZE);
                        let more = msg.offset + n < msg.payload.len();
                        let fl = if more {
                            msg.flags | FLAG_MORE_FRAG
                        } else {
                            msg.flags & !FLAG_MORE_FRAG
                        };
                        if write_v2_frame(
                            &mut writer,
                            fl,
                            msg.msg_type,
                            msg.req_id,
                            &msg.payload[msg.offset..msg.offset + n],
                        )
                        .is_err()
                        {
                            break;
                        }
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
                        // Node 9999 simulates a stalled request that client times out & cancels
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
                            payload: bytes,
                            offset: 0,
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
                                payload: tree_bytes,
                                offset: 0,
                            });
                            if include_screenshot {
                                // Heavy 256 KB Bulk screenshot payload (8 x 32 KB fragments)
                                q.bulk.push_back(OutboundMsg {
                                    flags: 0,
                                    msg_type: MSG_SCREENSHOT_BIN,
                                    req_id: frame.req_id,
                                    payload: vec![0xABu8; 256 * 1024],
                                    offset: 0,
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

        // 2. Flood concurrent heavy Bulk traffic (10 x 256 KB = 2.5 MB at 13.6 MB/s -> ~185ms)
        let bulk_client = client.clone();
        let bulk_handle = thread::spawn(move || {
            for _ in 0..10 {
                let p = bulk_client
                    .fetch_snapshot_progressive(None, true, true, Duration::from_secs(3))
                    .unwrap();
                let (_, shot) = p.into_complete(Duration::from_secs(3)).unwrap();
                assert_eq!(shot.len(), 256 * 1024);
            }
        });

        // Give bulk traffic a brief head start so 32 KB chunks are actively in flight
        thread::sleep(Duration::from_millis(8));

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
            thread::sleep(Duration::from_millis(1));
        }

        bulk_handle.join().unwrap();

        // Assert ZERO disconnects occurred despite 2 timeouts!
        while let Ok(ev) = event_rx.try_recv() {
            assert!(
                !matches!(ev, SessionEvent::Disconnected { .. }),
                "single-request timeout must NEVER disconnect session, got {ev:?}"
            );
        }

        // Session stays 100% live after timeouts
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
        let p99 = prop_latencies_ms[(prop_latencies_ms.len() * 99).div_ceil(100) - 1];
        let max = *prop_latencies_ms.last().unwrap();
        println!(
            "[WP-12 Mux 13.6MB/s] GetNodeProperties under heavy Bulk: p50={p50:.2}ms, p99={p99:.2}ms, max={max:.2}ms, cancels={}",
            cancels_received.lock().unwrap().len()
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

    #[test]
    fn mux_client_handles_streamed_net_history_deferred_chunks_dirty_rect_and_frame_unchanged() {
        use inspector_protocol::{
            CHUNK_FLAG_FINAL, CHUNK_FLAG_RESPONSE, DIRTY_FORMAT_PNG, DirtyRectPatch, HIST_FLAG_END,
            HIST_FLAG_RECORD, NET_FRAME_VERSION, NetworkState, RequestHeadersStage,
            encode_dirty_rect_bin, encode_net_event_bin,
        };

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();

            // 1. Push live MSG_NET_EVENT_BIN (deferred response body) + 2 MSG_NET_BODY_CHUNK_BIN
            let rec = NetworkRecord {
                request_id: 99,
                started_at_ms: 1_700_000_000_000,
                tz_offset_ms: 0,
                duration_ms: Some(10),
                state: NetworkState::Completed,
                stack: "OkHttp".into(),
                method: "GET".into(),
                url: "https://example.com/big".into(),
                request_headers: vec![],
                request_headers_stage: RequestHeadersStage::Wire,
                request_body: None,
                request_body_bytes: 0,
                request_body_truncated: false,
                request_body_binary: false,
                request_content_type: None,
                status_code: Some(200),
                status_message: Some("OK".into()),
                response_headers: vec![],
                response_body: None,
                response_body_bytes: 10,
                response_body_truncated: false,
                response_body_binary: false,
                response_content_type: Some("application/json".into()),
                error: None,
                delta_update: false,
            };
            let ev_payload = encode_net_event_bin(&rec, false, true).unwrap();
            write_v2_frame(&mut sock, 0, MSG_NET_EVENT_BIN, 0, &ev_payload).unwrap();

            let mut c1 = vec![NET_FRAME_VERSION, CHUNK_FLAG_RESPONSE];
            c1.extend_from_slice(&99u64.to_be_bytes());
            c1.extend_from_slice(&0u32.to_be_bytes());
            c1.extend_from_slice(&10u32.to_be_bytes());
            c1.extend_from_slice(&5u32.to_be_bytes());
            c1.extend_from_slice(b"{\"a\":");
            write_v2_frame(&mut sock, 0, MSG_NET_BODY_CHUNK_BIN, 0, &c1).unwrap();

            let mut c2 = vec![NET_FRAME_VERSION, CHUNK_FLAG_RESPONSE | CHUNK_FLAG_FINAL];
            c2.extend_from_slice(&99u64.to_be_bytes());
            c2.extend_from_slice(&5u32.to_be_bytes());
            c2.extend_from_slice(&10u32.to_be_bytes());
            c2.extend_from_slice(&5u32.to_be_bytes());
            c2.extend_from_slice(b"true}");
            write_v2_frame(&mut sock, 0, MSG_NET_BODY_CHUNK_BIN, 0, &c2).unwrap();

            // 2. GetNetworkHistory -> streamed MSG_NET_HISTORY_BIN record + end marker
            let (h1, p1) = read_v2_frame(&mut sock).unwrap();
            assert!(matches!(
                serde_json::from_slice::<AgentRequest>(&p1).unwrap(),
                AgentRequest::GetNetworkHistory
            ));
            let mut hrec = vec![NET_FRAME_VERSION, HIST_FLAG_RECORD];
            hrec.extend_from_slice(&ev_payload[1..]);
            write_v2_frame(
                &mut sock,
                FLAG_HAS_FOLLOWUP,
                MSG_NET_HISTORY_BIN,
                h1.req_id,
                &hrec,
            )
            .unwrap();
            let mut hend = vec![NET_FRAME_VERSION, HIST_FLAG_END, 1];
            hend.extend_from_slice(&2u32.to_be_bytes());
            hend.extend_from_slice(&1u32.to_be_bytes());
            write_v2_frame(&mut sock, 0, MSG_NET_HISTORY_BIN, h1.req_id, &hend).unwrap();

            // 3. GetDirtyScreenshot #1 -> DirtyRectPatch
            let (h2, _) = read_v2_frame(&mut sock).unwrap();
            let dirty_bin = encode_dirty_rect_bin(&DirtyRectPatch {
                format: DIRTY_FORMAT_PNG,
                full_width: 864,
                full_height: 1920,
                x: 10,
                y: 20,
                width: 100,
                height: 50,
                data: b"\x89PNG\r\n\x1a\n".to_vec(),
            });
            write_v2_frame(
                &mut sock,
                0,
                MSG_SCREENSHOT_DIRTY_BIN,
                h2.req_id,
                &dirty_bin,
            )
            .unwrap();

            // 4. GetDirtyScreenshot #2 -> FrameUnchanged (0B)
            let (h3, _) = read_v2_frame(&mut sock).unwrap();
            write_v2_frame(&mut sock, 0, MSG_FRAME_UNCHANGED, h3.req_id, &[]).unwrap();
        });

        let stream = TcpStream::connect(addr).unwrap();
        let (client, event_rx) = MuxClient::from_connected_stream(stream, None).unwrap();

        let (hist, cap, hooked) = client
            .request_network_history(&AgentRequest::GetNetworkHistory, Duration::from_secs(2))
            .unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].request_id, 99);
        assert!(cap);
        assert_eq!(hooked, 2);

        let u1 = client
            .fetch_dirty_screenshot(1, None, true, Duration::from_secs(2))
            .unwrap();
        assert!(matches!(u1, ScreenshotUpdate::DirtyRect(p) if p.x == 10 && p.width == 100));

        let u2 = client
            .fetch_dirty_screenshot(1, None, true, Duration::from_secs(2))
            .unwrap();
        assert_eq!(u2, ScreenshotUpdate::Unchanged);

        let mut saw_ev = false;
        let mut saw_body = false;
        for _ in 0..4 {
            if let Ok(ev) = event_rx.recv_timeout(Duration::from_millis(500)) {
                match ev {
                    SessionEvent::NetworkEvent(r) if r.request_id == 99 => saw_ev = true,
                    SessionEvent::NetworkBodyReady {
                        request_id: 99,
                        is_response: true,
                        body,
                    } => {
                        assert_eq!(body.as_ref(), "{\"a\":true}");
                        saw_body = true;
                    }
                    _ => {}
                }
            }
            if saw_ev && saw_body {
                break;
            }
        }
        assert!(
            saw_ev && saw_body,
            "expected both NetworkEvent and NetworkBodyReady"
        );

        client.close_sync();
        drop(client);
        let _ = server.join();
    }
}
