//! Zero-dependency binary codec for AUI Wire v2 Full Skeleton Snapshots (`MSG_SNAPSHOT_BIN`)
//! and 64-bit Fingerprint Incremental Deltas (`MSG_DELTA_SNAPSHOT_BIN`).

use crate::PropertyItem;
use crate::snapshot::{
    NO_IDX, NO_STR, NODE_FLAG_TRANSPARENT_BG, NODE_FLAG_VISIBLE, NodeKind, Rect, Snapshot,
    UiNodeFlat, WindowKind, WindowMeta,
};
use std::collections::HashMap;
use std::io;

pub const WIRE_V2_SNAPSHOT_VERSION: u8 = 2;

pub(crate) const SNAP_FLAG_READ_ONLY: u8 = 1 << 0;
pub(crate) const SNAP_FLAG_TRUNCATED: u8 = 1 << 1;
pub(crate) const SNAP_FLAG_HAS_SCREENSHOT: u8 = 1 << 2;

pub(crate) const FIELD_RES_ID: u8 = 1 << 0;
pub(crate) const FIELD_SOURCE_LAYOUT: u8 = 1 << 1;
pub(crate) const FIELD_FRAGMENT: u8 = 1 << 2;
pub(crate) const FIELD_COMPOSE_SRC: u8 = 1 << 3;
pub(crate) const FIELD_TEXT_PREVIEW: u8 = 1 << 4;
pub(crate) const FIELD_CONTENT_DESC: u8 = 1 << 5;

pub const DELTA_OP_COPY_SUBTREE: u8 = 0;
pub const DELTA_OP_REUSE_NODE: u8 = 1;
pub const DELTA_OP_FULL_NODE: u8 = 2;

pub(crate) const MAX_WIRE_NODES: usize = 200_000;
pub(crate) const MAX_WIRE_WINDOWS: usize = 4_096;
const MAX_WIRE_STRINGS: usize = 500_000;
const MAX_WIRE_SLAB_BYTES: usize = 32 * 1024 * 1024;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[inline]
fn fnv_u8(h: u64, b: u8) -> u64 {
    (h ^ (b as u64)).wrapping_mul(FNV_PRIME)
}

#[inline]
fn fnv_u32(mut h: u64, v: u32) -> u64 {
    for b in v.to_be_bytes() {
        h = fnv_u8(h, b);
    }
    h
}

#[inline]
fn fnv_u64(mut h: u64, v: u64) -> u64 {
    for b in v.to_be_bytes() {
        h = fnv_u8(h, b);
    }
    h
}

#[inline]
fn fnv_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    h = fnv_u32(h, bytes.len() as u32);
    for &b in bytes {
        h = fnv_u8(h, b);
    }
    h
}

#[inline]
fn fnv_opt_str(h: u64, s: Option<&str>) -> u64 {
    match s {
        Some(v) => {
            let h = fnv_u8(h, 1);
            fnv_bytes(h, v.as_bytes())
        }
        None => fnv_u8(h, 0),
    }
}

/// Computes the deterministic 64-bit FNV-1a content fingerprint of a single node (matches Java
/// `BinarySnapshotWriter.computeContentFingerprint` bit-for-bit).
pub fn node_content_fingerprint(snap: &Snapshot, idx: u32) -> u64 {
    let n = &snap.nodes[idx as usize];
    let mut h = FNV_OFFSET_BASIS;
    h = fnv_u64(h, n.node_id);
    h = fnv_u8(h, n.kind as u8);
    h = fnv_u8(h, n.flags);
    h = fnv_u32(h, n.bounds.left as u32);
    h = fnv_u32(h, n.bounds.top as u32);
    h = fnv_u32(h, n.bounds.right as u32);
    h = fnv_u32(h, n.bounds.bottom as u32);
    h = fnv_bytes(h, snap.str_at(n.class_name).as_bytes());
    h = fnv_bytes(h, snap.str_at(n.simple_name).as_bytes());
    h = fnv_opt_str(h, snap.opt_str_at(n.res_id_name));
    h = fnv_opt_str(h, snap.opt_str_at(n.source_layout_res));
    h = fnv_opt_str(h, snap.opt_str_at(n.fragment_name));
    h = fnv_opt_str(h, snap.opt_str_at(n.compose_source));
    h = fnv_opt_str(h, snap.opt_str_at(n.text_preview));
    h = fnv_opt_str(h, snap.opt_str_at(n.content_desc));
    h
}

/// Computes `(content_fps, subtree_fps)` bottom-up in O(N) for every node in `snap`.
pub fn compute_fingerprints(snap: &Snapshot) -> (Vec<u64>, Vec<u64>) {
    let n = snap.nodes.len();
    let mut content = vec![0u64; n];
    let mut subtree = vec![0u64; n];
    for i in (0..n).rev() {
        let cf = node_content_fingerprint(snap, i as u32);
        content[i] = cf;
        let node = &snap.nodes[i];
        let mut sh = fnv_u64(FNV_OFFSET_BASIS, cf);
        sh = fnv_u32(sh, node.child_count as u32);
        let mut c = (i as u32) + 1;
        while c < node.subtree_end {
            sh = fnv_u64(sh, subtree[c as usize]);
            c = snap.nodes[c as usize].subtree_end;
        }
        subtree[i] = sh;
    }
    (content, subtree)
}

#[inline]
pub(crate) fn write_varint_u32(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

#[inline]
pub(crate) fn write_varint_u64(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

#[inline]
pub(crate) fn write_zigzag_i32(out: &mut Vec<u8>, v: i32) {
    let zz = ((v << 1) ^ (v >> 31)) as u32;
    write_varint_u32(out, zz);
}

#[inline]
pub(crate) fn pack_kind_and_flags(kind: NodeKind, flags: u8) -> u8 {
    ((kind as u8) & 0x03)
        | (if (flags & NODE_FLAG_VISIBLE) != 0 {
            1 << 2
        } else {
            0
        })
        | (if (flags & NODE_FLAG_TRANSPARENT_BG) != 0 {
            1 << 3
        } else {
            0
        })
}

#[inline]
pub(crate) fn unpack_kind_and_flags(packed: u8) -> io::Result<(NodeKind, u8)> {
    let kind = NodeKind::from_u8(packed & 0x03).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid NodeKind tag: {}", packed & 0x03),
        )
    })?;
    let mut flags = 0u8;
    if (packed & (1 << 2)) != 0 {
        flags |= NODE_FLAG_VISIBLE;
    }
    if (packed & (1 << 3)) != 0 {
        flags |= NODE_FLAG_TRANSPARENT_BG;
    }
    Ok((kind, flags))
}

pub(crate) struct BinReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    #[inline]
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    #[inline]
    pub(crate) fn read_u8(&mut self) -> io::Result<u8> {
        if self.pos >= self.buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF reading u8",
            ));
        }
        let b = self.buf[self.pos];
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    pub(crate) fn read_u32_be(&mut self) -> io::Result<u32> {
        let s = self.read_slice(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    pub(crate) fn read_i32_be(&mut self) -> io::Result<i32> {
        Ok(self.read_u32_be()? as i32)
    }

    #[inline]
    pub(crate) fn read_u64_be(&mut self) -> io::Result<u64> {
        let s = self.read_slice(8)?;
        Ok(u64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    #[inline]
    fn read_slice(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "binary offset overflow"))?;
        if end > self.buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("unexpected EOF reading {len} bytes"),
            ));
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    #[inline]
    pub(crate) fn read_varint_u32(&mut self) -> io::Result<u32> {
        let mut result = 0u32;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            result |= ((b & 0x7F) as u32) << shift;
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
            if shift >= 35 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "varint u32 overflow",
                ));
            }
        }
    }

    #[inline]
    pub(crate) fn read_varint_u64(&mut self) -> io::Result<u64> {
        let mut result = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            result |= ((b & 0x7F) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
            if shift >= 70 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "varint u64 overflow",
                ));
            }
        }
    }

    #[inline]
    pub(crate) fn read_zigzag_i32(&mut self) -> io::Result<i32> {
        let zz = self.read_varint_u32()?;
        Ok(((zz >> 1) as i32) ^ -((zz & 1) as i32))
    }

    #[inline]
    pub(crate) fn read_str_id(&mut self, str_count: u32) -> io::Result<u32> {
        let id = self.read_varint_u32()?;
        if id >= str_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("string id {id} out of range (count {str_count})"),
            ));
        }
        Ok(id)
    }
}

pub(crate) fn read_string_table(r: &mut BinReader<'_>) -> io::Result<(Vec<u8>, Vec<u32>)> {
    let str_count = r.read_varint_u32()? as usize;
    let slab_len = r.read_varint_u32()? as usize;
    if str_count > MAX_WIRE_STRINGS || slab_len > MAX_WIRE_SLAB_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("string table exceeds limits: count={str_count}, slab={slab_len}"),
        ));
    }
    let mut offsets = Vec::with_capacity(str_count + 1);
    offsets.push(0u32);
    let mut acc = 0usize;
    for _ in 0..str_count {
        let len = r.read_varint_u32()? as usize;
        acc = acc
            .checked_add(len)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "string offset overflow"))?;
        if acc > slab_len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "string lengths exceed slab byte length",
            ));
        }
        offsets.push(acc as u32);
    }
    if acc != slab_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("string slab length mismatch: offsets end at {acc}, header says {slab_len}"),
        ));
    }
    let slab_slice = r.read_slice(slab_len)?;
    let slab_str = std::str::from_utf8(slab_slice).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid UTF-8 slab: {e}"),
        )
    })?;
    for &off in &offsets {
        if !slab_str.is_char_boundary(off as usize) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("string offset {off} splits UTF-8 codepoint"),
            ));
        }
    }
    let mut slab = Vec::with_capacity(slab_len);
    slab.extend_from_slice(slab_slice);
    Ok((slab, offsets))
}

pub(crate) fn find_android_content_str_id(slab: &[u8], offsets: &[u32]) -> u32 {
    let target = b"android:content";
    let count = offsets.len().saturating_sub(1);
    for i in 0..count {
        let start = offsets[i] as usize;
        let end = offsets[i + 1] as usize;
        if end - start == target.len() && &slab[start..end] == target {
            return i as u32;
        }
    }
    NO_STR
}

pub(crate) fn encode_embedded_props(out: &mut Vec<u8>, snap: &Snapshot) {
    write_varint_u32(out, snap.node_properties.len() as u32);
    for (&nid, props) in &snap.node_properties {
        write_varint_u64(out, nid);
        let json = serde_json::to_vec(props).unwrap_or_else(|_| b"[]".to_vec());
        write_varint_u32(out, json.len() as u32);
        out.extend_from_slice(&json);
    }
}

pub(crate) fn decode_embedded_props(
    r: &mut BinReader<'_>,
) -> io::Result<HashMap<u64, Vec<PropertyItem>>> {
    let prop_nodes = r.read_varint_u32()? as usize;
    if prop_nodes == 0 {
        return Ok(HashMap::new());
    }
    if prop_nodes > MAX_WIRE_NODES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many embedded property entries",
        ));
    }
    let mut map = HashMap::with_capacity(prop_nodes);
    for _ in 0..prop_nodes {
        let nid = r.read_varint_u64()?;
        let json_len = r.read_varint_u32()? as usize;
        let bytes = r.read_slice(json_len)?;
        let props: Vec<PropertyItem> = serde_json::from_slice(bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        map.insert(nid, props);
    }
    Ok(map)
}

/// Encodes a [`Snapshot`] into uncompressed zero-dependency Wire v2 binary (`MSG_SNAPSHOT_BIN`).
pub fn encode_snapshot_bin(snap: &Snapshot, has_screenshot_followup: bool) -> Vec<u8> {
    let est = 64 + snap.string_slab.len() + snap.nodes.len() * 26 + snap.windows.len() * 24;
    let mut out = Vec::with_capacity(est);

    out.push(WIRE_V2_SNAPSHOT_VERSION);
    let mut sflags = 0u8;
    if snap.read_only_mode {
        sflags |= SNAP_FLAG_READ_ONLY;
    }
    if snap.truncated {
        sflags |= SNAP_FLAG_TRUNCATED;
    }
    if has_screenshot_followup {
        sflags |= SNAP_FLAG_HAS_SCREENSHOT;
    }
    out.push(sflags);
    out.extend_from_slice(&snap.snapshot_gen.to_be_bytes());
    out.extend_from_slice(&snap.pid.to_be_bytes());
    out.extend_from_slice(&snap.screen_width.to_be_bytes());
    out.extend_from_slice(&snap.screen_height.to_be_bytes());
    out.extend_from_slice(&snap.density.to_bits().to_be_bytes());
    write_varint_u32(&mut out, snap.package_name_str);

    write_varint_u32(&mut out, snap.dirty_node_ids.len() as u32);
    for &did in &snap.dirty_node_ids {
        write_varint_u64(&mut out, did);
    }

    let str_count = snap.string_count();
    write_varint_u32(&mut out, str_count as u32);
    write_varint_u32(&mut out, snap.string_slab.len() as u32);
    for i in 0..str_count {
        let len = snap.string_offsets[i + 1] - snap.string_offsets[i];
        write_varint_u32(&mut out, len);
    }
    out.extend_from_slice(&snap.string_slab);

    write_varint_u32(&mut out, snap.windows.len() as u32);
    for win in &snap.windows {
        write_varint_u64(&mut out, win.window_id);
        out.push(win.kind as u8);
        write_varint_u32(&mut out, win.title);
        write_zigzag_i32(&mut out, win.bounds.left);
        write_zigzag_i32(&mut out, win.bounds.top);
        write_zigzag_i32(&mut out, win.bounds.right);
        write_zigzag_i32(&mut out, win.bounds.bottom);
        write_varint_u32(&mut out, win.root_idx);
        write_varint_u32(&mut out, win.node_count);
    }

    write_varint_u32(&mut out, snap.nodes.len() as u32);
    for (idx, n) in snap.nodes.iter().enumerate() {
        let idx_u32 = idx as u32;
        write_varint_u64(&mut out, n.node_id);
        let parent_delta = if n.parent_idx == NO_IDX {
            0
        } else {
            idx_u32 - n.parent_idx
        };
        write_varint_u32(&mut out, parent_delta);
        write_varint_u32(&mut out, n.subtree_end - idx_u32);
        write_zigzag_i32(&mut out, n.bounds.left);
        write_zigzag_i32(&mut out, n.bounds.top);
        write_zigzag_i32(&mut out, n.bounds.right);
        write_zigzag_i32(&mut out, n.bounds.bottom);
        write_varint_u32(&mut out, n.window_idx as u32);
        write_varint_u32(&mut out, n.depth as u32);
        out.push(pack_kind_and_flags(n.kind, n.flags));
        write_varint_u32(&mut out, n.child_count as u32);

        let mut mask = 0u8;
        if n.res_id_name != NO_STR {
            mask |= FIELD_RES_ID;
        }
        if n.source_layout_res != NO_STR {
            mask |= FIELD_SOURCE_LAYOUT;
        }
        if n.fragment_name != NO_STR {
            mask |= FIELD_FRAGMENT;
        }
        if n.compose_source != NO_STR {
            mask |= FIELD_COMPOSE_SRC;
        }
        if n.text_preview != NO_STR {
            mask |= FIELD_TEXT_PREVIEW;
        }
        if n.content_desc != NO_STR {
            mask |= FIELD_CONTENT_DESC;
        }
        out.push(mask);
        write_varint_u32(&mut out, n.class_name);
        write_varint_u32(&mut out, n.simple_name);
        if n.res_id_name != NO_STR {
            write_varint_u32(&mut out, n.res_id_name);
        }
        if n.source_layout_res != NO_STR {
            write_varint_u32(&mut out, n.source_layout_res);
        }
        if n.fragment_name != NO_STR {
            write_varint_u32(&mut out, n.fragment_name);
        }
        if n.compose_source != NO_STR {
            write_varint_u32(&mut out, n.compose_source);
        }
        if n.text_preview != NO_STR {
            write_varint_u32(&mut out, n.text_preview);
        }
        if n.content_desc != NO_STR {
            write_varint_u32(&mut out, n.content_desc);
        }
    }

    encode_embedded_props(&mut out, snap);
    out
}

/// Single-pass sequential decoder producing a flat [`Snapshot`] Arena with `<= 6` heap allocations.
pub fn decode_snapshot_bin(bytes: &[u8]) -> io::Result<(Snapshot, bool)> {
    let mut r = BinReader::new(bytes);
    let ver = r.read_u8()?;
    if ver != WIRE_V2_SNAPSHOT_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported binary snapshot version: {ver}"),
        ));
    }
    let sflags = r.read_u8()?;
    let read_only_mode = (sflags & SNAP_FLAG_READ_ONLY) != 0;
    let truncated = (sflags & SNAP_FLAG_TRUNCATED) != 0;
    let has_screenshot_followup = (sflags & SNAP_FLAG_HAS_SCREENSHOT) != 0;
    let snapshot_gen = r.read_u64_be()?;
    let pid = r.read_u32_be()?;
    let screen_width = r.read_i32_be()?;
    let screen_height = r.read_i32_be()?;
    let density = f32::from_bits(r.read_u32_be()?);
    let package_name_str = r.read_varint_u32()?;

    let dirty_count = r.read_varint_u32()? as usize;
    if dirty_count > MAX_WIRE_NODES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "dirty_node_ids count exceeds limit",
        ));
    }
    let mut dirty_node_ids = if dirty_count == 0 {
        Vec::new()
    } else {
        Vec::with_capacity(dirty_count)
    };
    for _ in 0..dirty_count {
        dirty_node_ids.push(r.read_varint_u64()?);
    }

    let (string_slab, string_offsets) = read_string_table(&mut r)?;
    let str_count = (string_offsets.len() - 1) as u32;
    if package_name_str >= str_count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "package_name string id out of range",
        ));
    }
    let android_content_str_id = find_android_content_str_id(&string_slab, &string_offsets);

    let window_count = r.read_varint_u32()? as usize;
    if window_count > MAX_WIRE_WINDOWS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "window count exceeds limit",
        ));
    }
    let mut windows = Vec::with_capacity(window_count);
    for _ in 0..window_count {
        let window_id = r.read_varint_u64()?;
        let kind = WindowKind::from_u8(r.read_u8()?)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid WindowKind tag"))?;
        let title = r.read_str_id(str_count)?;
        let bounds = Rect {
            left: r.read_zigzag_i32()?,
            top: r.read_zigzag_i32()?,
            right: r.read_zigzag_i32()?,
            bottom: r.read_zigzag_i32()?,
        };
        let root_idx = r.read_varint_u32()?;
        let node_count = r.read_varint_u32()?;
        windows.push(WindowMeta {
            window_id,
            kind,
            title,
            bounds,
            root_idx,
            node_count,
            android_content_idx: NO_IDX,
        });
    }

    let node_count = r.read_varint_u32()? as usize;
    if node_count > MAX_WIRE_NODES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "node count exceeds limit",
        ));
    }
    for win in &windows {
        let end = win.root_idx.checked_add(win.node_count).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "window node range overflow")
        })?;
        if (end as usize) > node_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "window root_idx + node_count exceeds total nodes",
            ));
        }
    }

    let mut nodes = Vec::with_capacity(node_count);
    let mut id_to_idx = HashMap::with_capacity(node_count);
    for i in 0..node_count {
        let idx = i as u32;
        let node_id = r.read_varint_u64()?;
        let parent_delta = r.read_varint_u32()?;
        let parent_idx = if parent_delta == 0 {
            NO_IDX
        } else if parent_delta <= idx {
            idx - parent_delta
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "parent_delta exceeds node index",
            ));
        };
        let subtree_size = r.read_varint_u32()?;
        if subtree_size == 0 || (idx as usize + subtree_size as usize) > node_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid subtree_size",
            ));
        }
        let subtree_end = idx + subtree_size;
        let bounds = Rect {
            left: r.read_zigzag_i32()?,
            top: r.read_zigzag_i32()?,
            right: r.read_zigzag_i32()?,
            bottom: r.read_zigzag_i32()?,
        };
        let window_idx = r.read_varint_u32()? as u16;
        if (window_idx as usize) >= window_count && window_count > 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "node window_idx out of bounds",
            ));
        }
        let depth = r.read_varint_u32()? as u16;
        let (kind, flags) = unpack_kind_and_flags(r.read_u8()?)?;
        let child_count = r.read_varint_u32()? as u16;
        let mask = r.read_u8()?;
        let class_name = r.read_str_id(str_count)?;
        let simple_name = r.read_str_id(str_count)?;
        let res_id_name = if (mask & FIELD_RES_ID) != 0 {
            r.read_str_id(str_count)?
        } else {
            NO_STR
        };
        let source_layout_res = if (mask & FIELD_SOURCE_LAYOUT) != 0 {
            r.read_str_id(str_count)?
        } else {
            NO_STR
        };
        let fragment_name = if (mask & FIELD_FRAGMENT) != 0 {
            r.read_str_id(str_count)?
        } else {
            NO_STR
        };
        let compose_source = if (mask & FIELD_COMPOSE_SRC) != 0 {
            r.read_str_id(str_count)?
        } else {
            NO_STR
        };
        let text_preview = if (mask & FIELD_TEXT_PREVIEW) != 0 {
            r.read_str_id(str_count)?
        } else {
            NO_STR
        };
        let content_desc = if (mask & FIELD_CONTENT_DESC) != 0 {
            r.read_str_id(str_count)?
        } else {
            NO_STR
        };

        if android_content_str_id != NO_STR
            && res_id_name == android_content_str_id
            && let Some(win) = windows.get_mut(window_idx as usize)
            && win.android_content_idx == NO_IDX
        {
            win.android_content_idx = idx;
        }

        nodes.push(UiNodeFlat {
            node_id,
            bounds,
            parent_idx,
            subtree_end,
            class_name,
            simple_name,
            res_id_name,
            source_layout_res,
            fragment_name,
            compose_source,
            text_preview,
            content_desc,
            window_idx,
            depth,
            kind,
            flags,
            child_count,
        });
        id_to_idx.insert(node_id, idx);
    }

    let node_properties = decode_embedded_props(&mut r)?;

    Ok((
        Snapshot {
            package_name_str,
            pid,
            screen_width,
            screen_height,
            density,
            read_only_mode,
            truncated,
            snapshot_gen,
            dirty_node_ids,
            windows,
            nodes,
            string_slab,
            string_offsets,
            id_to_idx,
            node_properties,
        },
        has_screenshot_followup,
    ))
}
