use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::ZlibEncoder;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::io::{self, Read, Write};

/// Legacy Wire v1 frame kinds (5-byte header: `[kind: u8][len: u32 BE]`).
pub const FRAME_JSON: u8 = 1;
pub const FRAME_PNG: u8 = 2;
pub const FRAME_JSON_ZLIB: u8 = 3;

/// AUI Wire v2 multiplexed fragment magic byte (`0xA2`).
pub const WIRE_V2_MAGIC: u8 = 0xA2;
/// Fixed AUI Wire v2 header length: `[magic:u8][flags:u8][msg_type:u16][req_id:u32][len:u32]`.
pub const WIRE_V2_HEADER_LEN: usize = 12;
/// Bulk fragment chunk size: 32 KiB (at 13.6 MB/s USB bandwidth, max preemption wait <= 2.35 ms).
pub const MUX_BULK_CHUNK_SIZE: usize = 32 * 1024;
/// Maximum allowed payload size (single frame or reassembled multi-fragment message).
pub const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;
/// Maximum concurrent in-flight multi-fragment reassemblies accepted by a receiver.
pub const MAX_INFLIGHT_REASSEMBLIES: usize = 64;

const INITIAL_FRAME_CAP: usize = 64 * 1024;
const COMPRESS_THRESHOLD: usize = 1024;

// AUI Wire v2 header flags bitmask
pub const FLAG_COMPRESSED: u8 = 1 << 0;
pub const FLAG_HIGH_PRIO: u8 = 1 << 1;
pub const FLAG_MORE_FRAG: u8 = 1 << 2;
pub const FLAG_DELTA: u8 = 1 << 3;
pub const FLAG_HAS_FOLLOWUP: u8 = 1 << 4;

// AUI Wire v2 message types (`msg_type: u16`)
pub const MSG_JSON_REQ: u16 = 1;
pub const MSG_JSON_RESP: u16 = 2;
pub const MSG_SNAPSHOT_BIN: u16 = 3;
pub const MSG_DELTA_SNAPSHOT_BIN: u16 = 4;
pub const MSG_SCREENSHOT_BIN: u16 = 5;
pub const MSG_PUSH_EVENT: u16 = 6;
pub const MSG_CANCEL_REQ: u16 = 7;
pub const MSG_NET_EVENT_BIN: u16 = 8;
pub const MSG_NET_HISTORY_BIN: u16 = 9;
pub const MSG_NET_BODY_CHUNK_BIN: u16 = 10;
pub const MSG_SCREENSHOT_DIRTY_BIN: u16 = 11;
pub const MSG_FRAME_UNCHANGED: u16 = 12;

/// 12-byte AUI Wire v2 multiplexed fragment header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireV2Header {
    pub flags: u8,
    pub msg_type: u16,
    pub req_id: u32,
    pub len: u32,
}

impl WireV2Header {
    pub const fn new(flags: u8, msg_type: u16, req_id: u32, len: u32) -> Self {
        Self {
            flags,
            msg_type,
            req_id,
            len,
        }
    }

    pub const fn encode(self) -> [u8; WIRE_V2_HEADER_LEN] {
        let mt = self.msg_type.to_be_bytes();
        let rid = self.req_id.to_be_bytes();
        let len = self.len.to_be_bytes();
        [
            WIRE_V2_MAGIC,
            self.flags,
            mt[0],
            mt[1],
            rid[0],
            rid[1],
            rid[2],
            rid[3],
            len[0],
            len[1],
            len[2],
            len[3],
        ]
    }

    pub fn decode(buf: &[u8; WIRE_V2_HEADER_LEN]) -> io::Result<Self> {
        if buf[0] != WIRE_V2_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "invalid Wire v2 magic: expected 0x{WIRE_V2_MAGIC:02X}, got 0x{:02X}",
                    buf[0]
                ),
            ));
        }
        let flags = buf[1];
        let msg_type = u16::from_be_bytes([buf[2], buf[3]]);
        let req_id = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
        let len = u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]);
        if (len as usize) > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("incoming Wire v2 frame too large: {len} bytes (max {MAX_FRAME_LEN})"),
            ));
        }
        Ok(Self {
            flags,
            msg_type,
            req_id,
            len,
        })
    }

    pub const fn is_more_frag(self) -> bool {
        (self.flags & FLAG_MORE_FRAG) != 0
    }

    pub const fn is_compressed(self) -> bool {
        (self.flags & FLAG_COMPRESSED) != 0
    }

    pub const fn is_high_prio(self) -> bool {
        (self.flags & FLAG_HIGH_PRIO) != 0
    }

    pub const fn has_followup(self) -> bool {
        (self.flags & FLAG_HAS_FOLLOWUP) != 0
    }
}

/// Complete Wire v2 message reassembled from 1 or more fragments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReassembledFrame {
    pub flags: u8,
    pub msg_type: u16,
    pub req_id: u32,
    pub payload: Vec<u8>,
}

struct PartialMessage {
    flags: u8,
    data: Vec<u8>,
}

/// Bounded multi-fragment reassembler enforcing `MAX_FRAME_LEN` per stream and
/// `MAX_INFLIGHT_REASSEMBLIES` total concurrent streams.
#[derive(Default)]
pub struct FragmentReassembler {
    partials: HashMap<(u32, u16), PartialMessage>,
}

impl FragmentReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_count(&self) -> usize {
        self.partials.len()
    }

    /// Discards any in-progress fragments belonging to a cancelled or timed-out `req_id`.
    pub fn discard_req(&mut self, req_id: u32) {
        self.partials.retain(|&(rid, _), _| rid != req_id);
    }

    pub fn push(
        &mut self,
        header: WireV2Header,
        chunk: Vec<u8>,
    ) -> io::Result<Option<ReassembledFrame>> {
        let key = (header.req_id, header.msg_type);
        let more = header.is_more_frag();

        if !more && !self.partials.contains_key(&key) {
            return Ok(Some(ReassembledFrame {
                flags: header.flags & !FLAG_MORE_FRAG,
                msg_type: header.msg_type,
                req_id: header.req_id,
                payload: chunk,
            }));
        }

        if let Some(partial) = self.partials.get_mut(&key) {
            let new_len = partial.data.len().saturating_add(chunk.len());
            if new_len > MAX_FRAME_LEN {
                self.partials.remove(&key);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "reassembled Wire v2 message exceeds {MAX_FRAME_LEN} bytes ({new_len})"
                    ),
                ));
            }
            partial.data.extend_from_slice(&chunk);
            partial.flags |= header.flags & !FLAG_MORE_FRAG;
            if more {
                return Ok(None);
            }
            let finished = self.partials.remove(&key).expect("partial just checked");
            return Ok(Some(ReassembledFrame {
                flags: finished.flags & !FLAG_MORE_FRAG,
                msg_type: header.msg_type,
                req_id: header.req_id,
                payload: finished.data,
            }));
        }

        if self.partials.len() >= MAX_INFLIGHT_REASSEMBLIES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "too many concurrent Wire v2 fragmented streams (max {MAX_INFLIGHT_REASSEMBLIES})"
                ),
            ));
        }

        self.partials.insert(
            key,
            PartialMessage {
                flags: header.flags & !FLAG_MORE_FRAG,
                data: chunk,
            },
        );
        Ok(None)
    }
}

pub fn write_v2_frame<W: Write>(
    writer: &mut W,
    flags: u8,
    msg_type: u16,
    req_id: u32,
    payload: &[u8],
) -> io::Result<()> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Wire v2 frame payload exceeds 64MB limit",
        ));
    }
    let header = WireV2Header::new(flags, msg_type, req_id, payload.len() as u32).encode();
    writer.write_all(&header)?;
    if !payload.is_empty() {
        writer.write_all(payload)?;
    }
    writer.flush()
}

/// Writes a 12-byte high-priority `CancelReq(req_id)` frame (zero payload).
pub fn write_v2_cancel<W: Write>(writer: &mut W, req_id: u32) -> io::Result<()> {
    write_v2_frame(writer, FLAG_HIGH_PRIO, MSG_CANCEL_REQ, req_id, &[])
}

pub fn read_v2_frame<R: Read>(reader: &mut R) -> io::Result<(WireV2Header, Vec<u8>)> {
    let mut hdr_bytes = [0u8; WIRE_V2_HEADER_LEN];
    reader.read_exact(&mut hdr_bytes)?;
    let header = WireV2Header::decode(&hdr_bytes)?;
    let len = header.len as usize;
    let mut payload = Vec::with_capacity(len.min(INITIAL_FRAME_CAP));
    if len > 0 {
        reader.take(len as u64).read_to_end(&mut payload)?;
        if payload.len() != len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "truncated Wire v2 frame: expected {len} bytes, got {}",
                    payload.len()
                ),
            ));
        }
    }
    Ok((header, payload))
}

pub fn decompress_zlib_bounded(payload: &[u8]) -> io::Result<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(payload).take((MAX_FRAME_LEN + 1) as u64);
    let mut inflated = Vec::with_capacity((payload.len() * 4).min(INITIAL_FRAME_CAP));
    decoder.read_to_end(&mut inflated)?;
    if inflated.len() > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "decompressed frame exceeds 64MB limit",
        ));
    }
    Ok(inflated)
}

pub fn decompress_gzip_bounded(payload: &[u8], max_bytes: usize) -> io::Result<Vec<u8>> {
    let cap = max_bytes.min(MAX_FRAME_LEN);
    let mut decoder = GzDecoder::new(payload).take((cap + 1) as u64);
    let mut inflated = Vec::with_capacity((payload.len() * 4).min(INITIAL_FRAME_CAP));
    decoder.read_to_end(&mut inflated)?;
    if inflated.len() > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("decompressed gzip payload exceeds {cap} byte limit"),
        ));
    }
    Ok(inflated)
}

/// Encodes tightly-packed RGBA8888 pixels into a valid fast-compressed PNG (zero extra crates).
pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> io::Result<Vec<u8>> {
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "PNG row overflow"))?;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "PNG size overflow"))?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "invalid RGBA buffer for {width}x{height} PNG: got {} bytes, expected {expected}",
                rgba.len()
            ),
        ));
    }

    fn png_crc32(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in chunk_type.iter().chain(data.iter()) {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn write_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(chunk_type);
        out.extend_from_slice(data);
        out.extend_from_slice(&png_crc32(chunk_type, data).to_be_bytes());
    }

    let mut idat_enc = ZlibEncoder::new(Vec::with_capacity(expected / 8), Compression::fast());
    for y in 0..height as usize {
        idat_enc.write_all(&[0u8])?;
        idat_enc.write_all(&rgba[y * row_bytes..(y + 1) * row_bytes])?;
    }
    let idat = idat_enc.finish()?;

    let mut out = Vec::with_capacity(64 + idat.len());
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // 8-bit depth
    ihdr[9] = 6; // RGBA
    write_chunk(&mut out, b"IHDR", &ihdr);
    write_chunk(&mut out, b"IDAT", &idat);
    write_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

pub fn compress_zlib_if_smaller(payload: &[u8], threshold: usize) -> Option<Vec<u8>> {
    if payload.len() < threshold {
        return None;
    }
    let mut encoder = ZlibEncoder::new(Vec::with_capacity(payload.len() / 4), Compression::fast());
    encoder.write_all(payload).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < payload.len()).then_some(compressed)
}

// ============================================================================
// Legacy Wire v1 framing (retained for backward compatibility with v1 probes)
// ============================================================================

pub fn write_frame<W: Write>(writer: &mut W, kind: u8, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "frame payload exceeds 64MB limit",
        ));
    }
    let mut header = [0u8; 5];
    header[0] = kind;
    header[1..5].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    writer.write_all(&header)?;
    writer.write_all(payload)?;
    writer.flush()
}

pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 5];
    reader.read_exact(&mut header)?;
    let kind = header[0];
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("incoming frame too large: {len} bytes"),
        ));
    }
    let mut payload = Vec::with_capacity(len.min(INITIAL_FRAME_CAP));
    reader.take(len as u64).read_to_end(&mut payload)?;
    if payload.len() != len {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!(
                "truncated frame: expected {len} bytes, got {}",
                payload.len()
            ),
        ));
    }
    Ok((kind, payload))
}

pub fn decode_json_payload<T: DeserializeOwned>(kind: u8, payload: &[u8]) -> io::Result<T> {
    match kind {
        FRAME_JSON => serde_json::from_slice(payload)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        FRAME_JSON_ZLIB => {
            let inflated = decompress_zlib_bounded(payload)?;
            serde_json::from_slice(&inflated)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected JSON frame ({FRAME_JSON}/{FRAME_JSON_ZLIB}), got {other}"),
        )),
    }
}

pub fn decode_v2_json_payload<T: DeserializeOwned>(flags: u8, payload: &[u8]) -> io::Result<T> {
    if (flags & FLAG_COMPRESSED) != 0 {
        let inflated = decompress_zlib_bounded(payload)?;
        serde_json::from_slice(&inflated).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    } else {
        serde_json::from_slice(payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }
}

pub fn write_json_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_frame(writer, FRAME_JSON, &bytes)
}

pub fn write_compressed_json_frame<W: Write, T: Serialize>(
    writer: &mut W,
    value: &T,
) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if let Some(compressed) = compress_zlib_if_smaller(&bytes, COMPRESS_THRESHOLD) {
        return write_frame(writer, FRAME_JSON_ZLIB, &compressed);
    }
    write_frame(writer, FRAME_JSON, &bytes)
}

pub fn read_json_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> io::Result<T> {
    let (kind, payload) = read_frame(reader)?;
    decode_json_payload(kind, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn wire_v2_header_roundtrip_rejects_bad_magic_and_over_max_len() {
        let hdr = WireV2Header::new(FLAG_HIGH_PRIO | FLAG_MORE_FRAG, MSG_SNAPSHOT_BIN, 42, 32768);
        let raw = hdr.encode();
        assert_eq!(raw.len(), 12);
        assert_eq!(raw[0], WIRE_V2_MAGIC);
        assert_eq!(WireV2Header::decode(&raw).unwrap(), hdr);

        let mut bad_magic = raw;
        bad_magic[0] = 0x01;
        let err = WireV2Header::decode(&bad_magic).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("magic"));

        let over = (MAX_FRAME_LEN as u32) + 1;
        let mut bad_len = raw;
        bad_len[8..12].copy_from_slice(&over.to_be_bytes());
        let err = WireV2Header::decode(&bad_len).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("too large"));
    }

    #[test]
    fn wire_v2_cancel_is_exact_12_bytes_and_reassembler_interleaves_and_bounds() {
        let mut buf = Vec::new();
        write_v2_cancel(&mut buf, 99).unwrap();
        assert_eq!(buf.len(), 12);
        let (hdr, payload) = read_v2_frame(&mut Cursor::new(&buf)).unwrap();
        assert_eq!(hdr.msg_type, MSG_CANCEL_REQ);
        assert_eq!(hdr.req_id, 99);
        assert_eq!(hdr.len, 0);
        assert!(hdr.is_high_prio());
        assert!(payload.is_empty());

        // Interleaved Bulk fragments + high-prio response
        let mut r = FragmentReassembler::new();
        assert!(
            r.push(
                WireV2Header::new(FLAG_MORE_FRAG, MSG_SCREENSHOT_BIN, 10, 4),
                b"ABCD".to_vec()
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(r.active_count(), 1);

        let hp = r
            .push(
                WireV2Header::new(FLAG_HIGH_PRIO, MSG_JSON_RESP, 11, 2),
                b"{}".to_vec(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(hp.req_id, 11);
        assert_eq!(hp.payload, b"{}");
        assert_eq!(r.active_count(), 1);

        let done = r
            .push(
                WireV2Header::new(0, MSG_SCREENSHOT_BIN, 10, 3),
                b"EFG".to_vec(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(done.req_id, 10);
        assert_eq!(done.payload, b"ABCDEFG");
        assert_eq!(r.active_count(), 0);

        // Enforce MAX_INFLIGHT_REASSEMBLIES
        for req_id in 1..=(MAX_INFLIGHT_REASSEMBLIES as u32) {
            r.push(
                WireV2Header::new(FLAG_MORE_FRAG, MSG_SCREENSHOT_BIN, req_id, 1),
                vec![1],
            )
            .unwrap();
        }
        let overflow_err = r
            .push(
                WireV2Header::new(FLAG_MORE_FRAG, MSG_SCREENSHOT_BIN, 9999, 1),
                vec![1],
            )
            .unwrap_err();
        assert_eq!(overflow_err.kind(), io::ErrorKind::InvalidData);
        r.discard_req(1);
        assert_eq!(r.active_count(), MAX_INFLIGHT_REASSEMBLIES - 1);
    }

    #[test]
    fn reassembler_blocks_cumulative_size_over_64mb() {
        let mut r = FragmentReassembler::new();
        let half = vec![0u8; MAX_FRAME_LEN / 2 + 1];
        r.push(
            WireV2Header::new(FLAG_MORE_FRAG, MSG_SCREENSHOT_BIN, 7, half.len() as u32),
            half.clone(),
        )
        .unwrap();
        let err = r
            .push(
                WireV2Header::new(0, MSG_SCREENSHOT_BIN, 7, half.len() as u32),
                half,
            )
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(r.active_count(), 0);
    }

    #[test]
    fn gzip_bounded_decompress_and_rgba_png_encode_roundtrip() {
        use flate2::write::GzEncoder;

        let raw = b"hello shell helper gzip fallback payload".repeat(64);
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&raw).unwrap();
        let gz = enc.finish().unwrap();

        let out = decompress_gzip_bounded(&gz, raw.len()).unwrap();
        assert_eq!(out, raw);
        let bomb = decompress_gzip_bounded(&gz, raw.len() - 1).unwrap_err();
        assert_eq!(bomb.kind(), io::ErrorKind::InvalidData);

        let rgba = [0x10u8, 0x20, 0x30, 0xFF, 0x40, 0x50, 0x60, 0xFF];
        let png = encode_rgba_to_png(2, 1, &rgba).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([png[16], png[17], png[18], png[19]]), 2);
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 1);
        assert!(encode_rgba_to_png(2, 1, &rgba[..4]).is_err());
    }
}
