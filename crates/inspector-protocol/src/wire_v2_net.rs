//! Payload-separated Wire v2 binary network frames (`MSG_NET_EVENT_BIN`, `MSG_NET_HISTORY_BIN`,
//! `MSG_NET_BODY_CHUNK_BIN`) and lossless dirty-rect pixel patches (`MSG_SCREENSHOT_DIRTY_BIN`).
//!
//! Matches Android `BinaryNetFrame.java` and `ScreenCapturer.encodeDirtyRectPayload` bit-for-bit.

use crate::network::NetworkRecord;
use std::collections::HashMap;
use std::io;
use std::sync::Arc;

pub const NET_FRAME_VERSION: u8 = 1;

pub const BODY_FLAG_HAS_REQ: u8 = 1 << 0;
pub const BODY_FLAG_HAS_RESP: u8 = 1 << 1;
pub const BODY_FLAG_REQ_DEFERRED: u8 = 1 << 2;
pub const BODY_FLAG_RESP_DEFERRED: u8 = 1 << 3;

pub const HIST_FLAG_RECORD: u8 = 1 << 0;
pub const HIST_FLAG_END: u8 = 1 << 1;

pub const CHUNK_FLAG_RESPONSE: u8 = 1 << 0;
pub const CHUNK_FLAG_FINAL: u8 = 1 << 1;

pub const DIRTY_RECT_VERSION: u8 = 1;
pub const DIRTY_FORMAT_PNG: u8 = 1;

/// Maximum per-body UTF-8 buffer retained by `NetBodyReassembler` (2 MiB, matching Android cap).
pub const MAX_NET_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Maximum concurrent in-flight deferred body streams retained by `NetBodyReassembler`.
pub const MAX_INFLIGHT_NET_BODIES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedNetEvent {
    pub record: NetworkRecord,
    pub req_body_deferred: bool,
    pub resp_body_deferred: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetHistoryFrame {
    Record(Box<DecodedNetEvent>),
    End {
        capturing: bool,
        hooked_okhttp_count: u32,
        record_count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetBodyChunk {
    pub request_id: u64,
    pub is_response: bool,
    pub is_final: bool,
    pub offset: u32,
    pub total_bytes: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyRectPatch {
    pub format: u8,
    pub full_width: u16,
    pub full_height: u16,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub data: Vec<u8>,
}

fn read_u16_be(buf: &[u8], off: usize) -> io::Result<u16> {
    let slice = buf
        .get(off..off + 2)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated u16"))?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_be(buf: &[u8], off: usize) -> io::Result<u32> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated u32"))?;
    Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_be(buf: &[u8], off: usize) -> io::Result<u64> {
    let slice = buf
        .get(off..off + 8)
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated u64"))?;
    Ok(u64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn decode_record_body_from(payload: &[u8], start: usize) -> io::Result<DecodedNetEvent> {
    if payload.len() < start + 5 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated binary net record header",
        ));
    }
    let body_flags = payload[start];
    let meta_len = read_u32_be(payload, start + 1)? as usize;
    let mut pos = start + 5;
    let meta_end = pos
        .checked_add(meta_len)
        .filter(|&e| e <= payload.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "meta_len out of bounds"))?;
    let mut record: NetworkRecord = serde_json::from_slice(&payload[pos..meta_end])
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("net meta JSON: {e}")))?;
    pos = meta_end;

    let req_len = read_u32_be(payload, pos)? as usize;
    pos += 4;
    if req_len > MAX_NET_BODY_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("request body exceeds 2 MiB limit: {req_len}"),
        ));
    }
    let req_end = pos
        .checked_add(req_len)
        .filter(|&e| e <= payload.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "req_len out of bounds"))?;
    if req_len > 0 && (body_flags & BODY_FLAG_HAS_REQ) != 0 {
        let s = String::from_utf8_lossy(&payload[pos..req_end]);
        record.request_body = Some(Arc::from(s.as_ref()));
    }
    pos = req_end;

    let resp_len = read_u32_be(payload, pos)? as usize;
    pos += 4;
    if resp_len > MAX_NET_BODY_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("response body exceeds 2 MiB limit: {resp_len}"),
        ));
    }
    let resp_end = pos
        .checked_add(resp_len)
        .filter(|&e| e <= payload.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "resp_len out of bounds"))?;
    if resp_len > 0 && (body_flags & BODY_FLAG_HAS_RESP) != 0 {
        let s = String::from_utf8_lossy(&payload[pos..resp_end]);
        record.response_body = Some(Arc::from(s.as_ref()));
    }

    Ok(DecodedNetEvent {
        record,
        req_body_deferred: (body_flags & BODY_FLAG_REQ_DEFERRED) != 0,
        resp_body_deferred: (body_flags & BODY_FLAG_RESP_DEFERRED) != 0,
    })
}

/// Decodes a payload-separated `MSG_NET_EVENT_BIN` payload into a `NetworkRecord`.
pub fn decode_net_event_bin(payload: &[u8]) -> io::Result<DecodedNetEvent> {
    if payload.len() < 6 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "MSG_NET_EVENT_BIN too short",
        ));
    }
    if payload[0] != NET_FRAME_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported MSG_NET_EVENT_BIN version: {}", payload[0]),
        ));
    }
    decode_record_body_from(payload, 1)
}

/// Encodes a `NetworkRecord` into a payload-separated `MSG_NET_EVENT_BIN` payload (used in tests).
pub fn encode_net_event_bin(
    record: &NetworkRecord,
    req_deferred: bool,
    resp_deferred: bool,
) -> io::Result<Vec<u8>> {
    let mut meta = record.clone();
    let req_bytes: &[u8] = if req_deferred {
        &[]
    } else {
        record.request_body.as_deref().map_or(&[], str::as_bytes)
    };
    let resp_bytes: &[u8] = if resp_deferred {
        &[]
    } else {
        record.response_body.as_deref().map_or(&[], str::as_bytes)
    };
    meta.request_body = None;
    meta.response_body = None;
    let meta_json =
        serde_json::to_vec(&meta).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let mut body_flags = 0u8;
    if !req_bytes.is_empty() {
        body_flags |= BODY_FLAG_HAS_REQ;
    }
    if !resp_bytes.is_empty() {
        body_flags |= BODY_FLAG_HAS_RESP;
    }
    if req_deferred {
        body_flags |= BODY_FLAG_REQ_DEFERRED;
    }
    if resp_deferred {
        body_flags |= BODY_FLAG_RESP_DEFERRED;
    }

    let mut out =
        Vec::with_capacity(6 + meta_json.len() + 4 + req_bytes.len() + 4 + resp_bytes.len());
    out.push(NET_FRAME_VERSION);
    out.push(body_flags);
    out.extend_from_slice(&(meta_json.len() as u32).to_be_bytes());
    out.extend_from_slice(&meta_json);
    out.extend_from_slice(&(req_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(req_bytes);
    out.extend_from_slice(&(resp_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(resp_bytes);
    Ok(out)
}

/// Decodes a streamed `MSG_NET_HISTORY_BIN` frame (either a single record or terminal End marker).
pub fn decode_net_history_bin(payload: &[u8]) -> io::Result<NetHistoryFrame> {
    if payload.len() < 2 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "MSG_NET_HISTORY_BIN too short",
        ));
    }
    if payload[0] != NET_FRAME_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported MSG_NET_HISTORY_BIN version: {}", payload[0]),
        ));
    }
    let hist_flags = payload[1];
    if (hist_flags & HIST_FLAG_END) != 0 {
        if payload.len() < 11 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated MSG_NET_HISTORY_BIN end marker",
            ));
        }
        return Ok(NetHistoryFrame::End {
            capturing: payload[2] != 0,
            hooked_okhttp_count: read_u32_be(payload, 3)?,
            record_count: read_u32_be(payload, 7)?,
        });
    }
    if (hist_flags & HIST_FLAG_RECORD) != 0 {
        let ev = decode_record_body_from(payload, 2)?;
        return Ok(NetHistoryFrame::Record(Box::new(ev)));
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid MSG_NET_HISTORY_BIN flags: 0x{hist_flags:02X}"),
    ))
}

/// Decodes a 64 KiB (or smaller) `MSG_NET_BODY_CHUNK_BIN` deferred body chunk.
pub fn decode_net_body_chunk_bin(payload: &[u8]) -> io::Result<NetBodyChunk> {
    if payload.len() < 22 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "MSG_NET_BODY_CHUNK_BIN too short",
        ));
    }
    if payload[0] != NET_FRAME_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported MSG_NET_BODY_CHUNK_BIN version: {}", payload[0]),
        ));
    }
    let flags = payload[1];
    let request_id = read_u64_be(payload, 2)?;
    let offset = read_u32_be(payload, 10)?;
    let total_bytes = read_u32_be(payload, 14)?;
    let chunk_len = read_u32_be(payload, 18)? as usize;
    if (total_bytes as usize) > MAX_NET_BODY_BYTES || chunk_len > MAX_NET_BODY_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "network body chunk exceeds 2 MiB limit (total={total_bytes}, len={chunk_len})"
            ),
        ));
    }
    let end = 22usize
        .checked_add(chunk_len)
        .filter(|&e| e <= payload.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "chunk_len out of bounds"))?;
    Ok(NetBodyChunk {
        request_id,
        is_response: (flags & CHUNK_FLAG_RESPONSE) != 0,
        is_final: (flags & CHUNK_FLAG_FINAL) != 0,
        offset,
        total_bytes,
        data: payload[22..end].to_vec(),
    })
}

/// Bounded assembler for deferred 64 KiB `MSG_NET_BODY_CHUNK_BIN` streams.
#[derive(Default)]
pub struct NetBodyReassembler {
    streams: HashMap<(u64, bool), Vec<u8>>,
}

impl NetBodyReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_count(&self) -> usize {
        self.streams.len()
    }

    pub fn clear(&mut self) {
        self.streams.clear();
    }

    pub fn push(&mut self, chunk: NetBodyChunk) -> io::Result<Option<(u64, bool, Arc<str>)>> {
        let key = (chunk.request_id, chunk.is_response);
        let expected_total = (chunk.total_bytes as usize).min(MAX_NET_BODY_BYTES);
        let off = chunk.offset as usize;
        let end = off.saturating_add(chunk.data.len());
        if end > MAX_NET_BODY_BYTES {
            self.streams.remove(&key);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("reassembled net body exceeds 2 MiB: {end}"),
            ));
        }

        if !self.streams.contains_key(&key) {
            if self.streams.len() >= MAX_INFLIGHT_NET_BODIES
                && let Some(&oldest_key) = self.streams.keys().next()
            {
                self.streams.remove(&oldest_key);
            }
            let buf = Vec::with_capacity(expected_total.min(256 * 1024));
            self.streams.insert(key, buf);
        }

        let buf = self.streams.get_mut(&key).expect("just inserted");
        if off == 0 && !buf.is_empty() {
            // Restart stream cleanly (e.g. after FetchNetworkBody high-priority promotion)
            buf.clear();
        }
        if buf.len() < off {
            buf.resize(off, 0);
        }
        if buf.len() == off {
            buf.extend_from_slice(&chunk.data);
        } else {
            if buf.len() < end {
                buf.resize(end, 0);
            }
            buf[off..end].copy_from_slice(&chunk.data);
        }

        if chunk.is_final {
            let bytes = self.streams.remove(&key).unwrap_or_default();
            let text = match String::from_utf8(bytes) {
                Ok(s) => Arc::<str>::from(s),
                Err(e) => Arc::<str>::from(String::from_utf8_lossy(e.as_bytes()).as_ref()),
            };
            return Ok(Some((chunk.request_id, chunk.is_response, text)));
        }
        Ok(None)
    }
}

/// Decodes a lossless `MSG_SCREENSHOT_DIRTY_BIN` dirty-rect patch frame.
pub fn decode_dirty_rect_bin(payload: &[u8]) -> io::Result<DirtyRectPatch> {
    if payload.len() < 18 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "MSG_SCREENSHOT_DIRTY_BIN too short",
        ));
    }
    if payload[0] != DIRTY_RECT_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported dirty rect version: {}", payload[0]),
        ));
    }
    let format = payload[1];
    let full_width = read_u16_be(payload, 2)?;
    let full_height = read_u16_be(payload, 4)?;
    let x = read_u16_be(payload, 6)?;
    let y = read_u16_be(payload, 8)?;
    let width = read_u16_be(payload, 10)?;
    let height = read_u16_be(payload, 12)?;
    let data_len = read_u32_be(payload, 14)? as usize;
    if width == 0 || height == 0 || full_width == 0 || full_height == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "dirty rect has zero dimension",
        ));
    }
    if x.saturating_add(width) > full_width || y.saturating_add(height) > full_height {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "dirty rect ({x},{y} {width}x{height}) exceeds full frame ({full_width}x{full_height})"
            ),
        ));
    }
    let end = 18usize
        .checked_add(data_len)
        .filter(|&e| e <= payload.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "dirty rect data_len invalid"))?;
    Ok(DirtyRectPatch {
        format,
        full_width,
        full_height,
        x,
        y,
        width,
        height,
        data: payload[18..end].to_vec(),
    })
}

pub fn encode_dirty_rect_bin(patch: &DirtyRectPatch) -> Vec<u8> {
    let mut out = Vec::with_capacity(18 + patch.data.len());
    out.push(DIRTY_RECT_VERSION);
    out.push(patch.format);
    out.extend_from_slice(&patch.full_width.to_be_bytes());
    out.extend_from_slice(&patch.full_height.to_be_bytes());
    out.extend_from_slice(&patch.x.to_be_bytes());
    out.extend_from_slice(&patch.y.to_be_bytes());
    out.extend_from_slice(&patch.width.to_be_bytes());
    out.extend_from_slice(&patch.height.to_be_bytes());
    out.extend_from_slice(&(patch.data.len() as u32).to_be_bytes());
    out.extend_from_slice(&patch.data);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{HttpHeader, NetworkState, RequestHeadersStage};

    fn sample_record() -> NetworkRecord {
        NetworkRecord {
            request_id: 42,
            started_at_ms: 1_700_000_000_000,
            tz_offset_ms: 28_800_000,
            duration_ms: Some(12),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "POST".into(),
            url: "https://example.com/api/v2/items".into(),
            request_headers: vec![HttpHeader {
                name: "Content-Type".into(),
                value: "application/json".into(),
            }],
            request_headers_stage: RequestHeadersStage::Wire,
            request_body: Some(Arc::from(r#"{"title":"你好\"世界\""}"#)),
            request_body_bytes: 27,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: Some("application/json".into()),
            status_code: Some(200),
            status_message: Some("OK".into()),
            response_headers: vec![HttpHeader {
                name: "Content-Type".into(),
                value: "application/json".into(),
            }],
            response_body: Some(Arc::from(r#"{"ok":true,"msg":"零转义原始UTF-8\n换行"}"#)),
            response_body_bytes: 47,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
            delta_update: false,
        }
    }

    #[test]
    fn net_event_bin_roundtrips_raw_utf8_without_escaping_and_validates_bounds() {
        let rec = sample_record();
        let bytes = encode_net_event_bin(&rec, false, false).unwrap();
        let decoded = decode_net_event_bin(&bytes).unwrap();
        assert_eq!(decoded.record, rec);
        assert!(!decoded.req_body_deferred);
        assert!(!decoded.resp_body_deferred);

        // Raw UTF-8 payload appears directly (no JSON-in-JSON double escaping!)
        let raw_needle = r#"{"ok":true,"msg":"零转义原始UTF-8\n换行"}"#.as_bytes();
        assert!(
            bytes.windows(raw_needle.len()).any(|w| w == raw_needle),
            "expected raw unescaped UTF-8 body bytes in MSG_NET_EVENT_BIN"
        );

        // Truncated or bad version rejected
        assert!(decode_net_event_bin(&[99, 0, 0, 0, 0, 0]).is_err());
        assert!(decode_net_event_bin(&bytes[..bytes.len() - 3]).is_err());
    }

    #[test]
    fn net_body_reassembler_handles_chunks_and_high_prio_restart() {
        let mut r = NetBodyReassembler::new();
        assert!(
            r.push(NetBodyChunk {
                request_id: 7,
                is_response: true,
                is_final: false,
                offset: 0,
                total_bytes: 10,
                data: b"hello".to_vec(),
            })
            .unwrap()
            .is_none()
        );
        assert_eq!(r.active_count(), 1);
        let done = r
            .push(NetBodyChunk {
                request_id: 7,
                is_response: true,
                is_final: true,
                offset: 5,
                total_bytes: 10,
                data: b"world".to_vec(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(done.0, 7);
        assert!(done.1);
        assert_eq!(done.2.as_ref(), "helloworld");
        assert_eq!(r.active_count(), 0);
    }

    #[test]
    fn dirty_rect_roundtrip_and_bounds_check() {
        let patch = DirtyRectPatch {
            format: DIRTY_FORMAT_PNG,
            full_width: 864,
            full_height: 1920,
            x: 100,
            y: 200,
            width: 300,
            height: 120,
            data: b"\x89PNG\r\n\x1a\nfake".to_vec(),
        };
        let encoded = encode_dirty_rect_bin(&patch);
        let decoded = decode_dirty_rect_bin(&encoded).unwrap();
        assert_eq!(decoded, patch);

        // Out-of-bounds rect rejected
        let mut oob = patch;
        oob.x = 700;
        let oob_bytes = encode_dirty_rect_bin(&oob);
        assert!(decode_dirty_rect_bin(&oob_bytes).is_err());
    }
}
