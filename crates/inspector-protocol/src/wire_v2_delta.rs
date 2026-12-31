//! Incremental 64-bit fingerprint DeltaSnapshot encoder & applier for AUI Wire v2.

use crate::snapshot::{NO_IDX, NO_STR, Rect, Snapshot, UiNodeFlat, WindowKind, WindowMeta};
use crate::wire_v2::{
    BinReader, DELTA_OP_COPY_SUBTREE, DELTA_OP_FULL_NODE, DELTA_OP_REUSE_NODE, FIELD_COMPOSE_SRC,
    FIELD_CONTENT_DESC, FIELD_FRAGMENT, FIELD_RES_ID, FIELD_SOURCE_LAYOUT, FIELD_TEXT_PREVIEW,
    MAX_WIRE_NODES, MAX_WIRE_WINDOWS, SNAP_FLAG_HAS_SCREENSHOT, SNAP_FLAG_READ_ONLY,
    SNAP_FLAG_TRUNCATED, WIRE_V2_SNAPSHOT_VERSION, compute_fingerprints, decode_embedded_props,
    encode_embedded_props, pack_kind_and_flags, read_string_table, unpack_kind_and_flags,
    write_varint_u32, write_varint_u64, write_zigzag_i32,
};
use std::collections::HashMap;
use std::io;

const SLAB_COMPACT_THRESHOLD_BYTES: usize = 256 * 1024;
const SLAB_COMPACT_THRESHOLD_STRINGS: usize = 16_384;

struct DeltaStringTable {
    slab: Vec<u8>,
    offsets: Vec<u32>,
    map: HashMap<String, u32>,
}

impl DeltaStringTable {
    fn new() -> Self {
        Self {
            slab: Vec::new(),
            offsets: vec![0],
            map: HashMap::new(),
        }
    }

    fn intern(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = (self.offsets.len() - 1) as u32;
        self.slab.extend_from_slice(s.as_bytes());
        self.offsets.push(self.slab.len() as u32);
        self.map.insert(s.to_string(), id);
        id
    }
}

/// Encodes an incremental `DeltaSnapshot` transforming `base` into `next` using 64-bit node
/// content & subtree fingerprints (`OP_COPY_SUBTREE` / `OP_REUSE_NODE` / `OP_FULL_NODE`).
pub fn encode_delta_snapshot_bin(
    base: &Snapshot,
    next: &Snapshot,
    has_screenshot_followup: bool,
) -> Vec<u8> {
    let (base_cfp, base_sfp) = compute_fingerprints(base);
    let (next_cfp, next_sfp) = compute_fingerprints(next);

    let mut base_fp_by_id: HashMap<u64, (u64, u64)> = HashMap::with_capacity(base.nodes.len());
    for (i, n) in base.nodes.iter().enumerate() {
        base_fp_by_id.insert(n.node_id, (base_cfp[i], base_sfp[i]));
    }

    let mut strings = DeltaStringTable::new();
    let pkg_id = strings.intern(next.package_name());
    let mut win_title_ids = Vec::with_capacity(next.windows.len());
    for w in &next.windows {
        win_title_ids.push(strings.intern(next.window_title(w)));
    }

    let mut ops_buf = Vec::with_capacity(256);
    let mut op_count = 0u32;

    for win in &next.windows {
        if win.node_count == 0 {
            continue;
        }
        emit_delta_subtree(
            next,
            win.root_idx,
            &next_cfp,
            &next_sfp,
            &base_fp_by_id,
            &mut strings,
            &mut ops_buf,
            &mut op_count,
        );
    }

    let mut out = Vec::with_capacity(64 + strings.slab.len() + ops_buf.len());
    out.push(WIRE_V2_SNAPSHOT_VERSION);
    let mut sflags = 0u8;
    if next.read_only_mode {
        sflags |= SNAP_FLAG_READ_ONLY;
    }
    if next.truncated {
        sflags |= SNAP_FLAG_TRUNCATED;
    }
    if has_screenshot_followup {
        sflags |= SNAP_FLAG_HAS_SCREENSHOT;
    }
    out.push(sflags);
    out.extend_from_slice(&next.snapshot_gen.to_be_bytes());
    out.extend_from_slice(&base.snapshot_gen.to_be_bytes());
    out.extend_from_slice(&next.pid.to_be_bytes());
    out.extend_from_slice(&next.screen_width.to_be_bytes());
    out.extend_from_slice(&next.screen_height.to_be_bytes());
    out.extend_from_slice(&next.density.to_bits().to_be_bytes());
    write_varint_u32(&mut out, pkg_id);

    write_varint_u32(&mut out, next.dirty_node_ids.len() as u32);
    for &did in &next.dirty_node_ids {
        write_varint_u64(&mut out, did);
    }

    let str_count = strings.offsets.len() - 1;
    write_varint_u32(&mut out, str_count as u32);
    write_varint_u32(&mut out, strings.slab.len() as u32);
    for i in 0..str_count {
        write_varint_u32(&mut out, strings.offsets[i + 1] - strings.offsets[i]);
    }
    out.extend_from_slice(&strings.slab);

    write_varint_u32(&mut out, next.windows.len() as u32);
    for (w, &tid) in next.windows.iter().zip(win_title_ids.iter()) {
        write_varint_u64(&mut out, w.window_id);
        out.push(w.kind as u8);
        write_varint_u32(&mut out, tid);
        write_zigzag_i32(&mut out, w.bounds.left);
        write_zigzag_i32(&mut out, w.bounds.top);
        write_zigzag_i32(&mut out, w.bounds.right);
        write_zigzag_i32(&mut out, w.bounds.bottom);
        write_varint_u32(&mut out, w.node_count);
    }

    write_varint_u32(&mut out, next.nodes.len() as u32);
    write_varint_u32(&mut out, op_count);
    out.extend_from_slice(&ops_buf);
    encode_embedded_props(&mut out, next);
    out
}

#[allow(clippy::too_many_arguments)]
fn emit_delta_subtree(
    next: &Snapshot,
    idx: u32,
    next_cfp: &[u64],
    next_sfp: &[u64],
    base_fp_by_id: &HashMap<u64, (u64, u64)>,
    strings: &mut DeltaStringTable,
    ops_buf: &mut Vec<u8>,
    op_count: &mut u32,
) {
    let n = &next.nodes[idx as usize];
    let cfp = next_cfp[idx as usize];
    let sfp = next_sfp[idx as usize];

    if let Some(&(b_cfp, b_sfp)) = base_fp_by_id.get(&n.node_id) {
        if b_sfp == sfp && b_cfp == cfp {
            ops_buf.push(DELTA_OP_COPY_SUBTREE);
            write_varint_u64(ops_buf, n.node_id);
            *op_count += 1;
            return;
        }
        if b_cfp == cfp {
            ops_buf.push(DELTA_OP_REUSE_NODE);
            write_varint_u64(ops_buf, n.node_id);
            write_varint_u32(ops_buf, n.child_count as u32);
            *op_count += 1;
            let mut c = idx + 1;
            while c < n.subtree_end {
                emit_delta_subtree(
                    next,
                    c,
                    next_cfp,
                    next_sfp,
                    base_fp_by_id,
                    strings,
                    ops_buf,
                    op_count,
                );
                c = next.nodes[c as usize].subtree_end;
            }
            return;
        }
    }

    ops_buf.push(DELTA_OP_FULL_NODE);
    write_varint_u64(ops_buf, n.node_id);
    write_zigzag_i32(ops_buf, n.bounds.left);
    write_zigzag_i32(ops_buf, n.bounds.top);
    write_zigzag_i32(ops_buf, n.bounds.right);
    write_zigzag_i32(ops_buf, n.bounds.bottom);
    ops_buf.push(pack_kind_and_flags(n.kind, n.flags));
    write_varint_u32(ops_buf, n.child_count as u32);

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
    ops_buf.push(mask);
    let cls = strings.intern(next.str_at(n.class_name));
    let smp = strings.intern(next.str_at(n.simple_name));
    write_varint_u32(ops_buf, cls);
    write_varint_u32(ops_buf, smp);
    if let Some(s) = next.opt_str_at(n.res_id_name) {
        let id = strings.intern(s);
        write_varint_u32(ops_buf, id);
    }
    if let Some(s) = next.opt_str_at(n.source_layout_res) {
        let id = strings.intern(s);
        write_varint_u32(ops_buf, id);
    }
    if let Some(s) = next.opt_str_at(n.fragment_name) {
        let id = strings.intern(s);
        write_varint_u32(ops_buf, id);
    }
    if let Some(s) = next.opt_str_at(n.compose_source) {
        let id = strings.intern(s);
        write_varint_u32(ops_buf, id);
    }
    if let Some(s) = next.opt_str_at(n.text_preview) {
        let id = strings.intern(s);
        write_varint_u32(ops_buf, id);
    }
    if let Some(s) = next.opt_str_at(n.content_desc) {
        let id = strings.intern(s);
        write_varint_u32(ops_buf, id);
    }
    *op_count += 1;

    let mut c = idx + 1;
    while c < n.subtree_end {
        emit_delta_subtree(
            next,
            c,
            next_cfp,
            next_sfp,
            base_fp_by_id,
            strings,
            ops_buf,
            op_count,
        );
        c = next.nodes[c as usize].subtree_end;
    }
}

struct DeltaApplyCtx<'a> {
    base: &'a Snapshot,
    base_str_count: u32,
    delta_str_count: u32,
    combined_slab: &'a [u8],
    combined_offsets: &'a [u32],
    nodes: Vec<UiNodeFlat>,
    id_to_idx: HashMap<u64, u32>,
    ops_remaining: u32,
}

impl<'a> DeltaApplyCtx<'a> {
    #[inline]
    fn is_android_content(&self, str_id: u32) -> bool {
        if str_id == NO_STR {
            return false;
        }
        let i = str_id as usize;
        if i + 1 >= self.combined_offsets.len() {
            return false;
        }
        let start = self.combined_offsets[i] as usize;
        let end = self.combined_offsets[i + 1] as usize;
        end - start == b"android:content".len()
            && &self.combined_slab[start..end] == b"android:content"
    }

    fn apply_subtree(
        &mut self,
        r: &mut BinReader<'_>,
        window_idx: u16,
        parent_idx: u32,
        depth: u16,
        win_android_content: &mut u32,
    ) -> io::Result<()> {
        if self.ops_remaining == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "delta op stream ended prematurely",
            ));
        }
        self.ops_remaining -= 1;
        let op = r.read_u8()?;
        match op {
            DELTA_OP_COPY_SUBTREE => {
                let base_node_id = r.read_varint_u64()?;
                let &base_root = self.base.id_to_idx.get(&base_node_id).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("delta COPY_SUBTREE references unknown base node {base_node_id}"),
                    )
                })?;
                let base_end = self.base.nodes[base_root as usize].subtree_end;
                let base_root_depth = self.base.nodes[base_root as usize].depth;
                let new_root = self.nodes.len() as u32;
                let sub_len = (base_end - base_root) as usize;
                if self.nodes.len() + sub_len > MAX_WIRE_NODES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "delta node count exceeds MAX_WIRE_NODES",
                    ));
                }
                for offset in 0..sub_len {
                    let old = self.base.nodes[base_root as usize + offset];
                    let new_idx = new_root + offset as u32;
                    let new_parent = if offset == 0 {
                        parent_idx
                    } else {
                        new_root + (old.parent_idx - base_root)
                    };
                    let new_end = new_root + (old.subtree_end - base_root);
                    let new_depth = (depth as i32 + (old.depth as i32 - base_root_depth as i32))
                        .clamp(0, u16::MAX as i32) as u16;
                    if *win_android_content == NO_IDX && self.is_android_content(old.res_id_name) {
                        *win_android_content = new_idx;
                    }
                    self.nodes.push(UiNodeFlat {
                        parent_idx: new_parent,
                        subtree_end: new_end,
                        window_idx,
                        depth: new_depth,
                        ..old
                    });
                    self.id_to_idx.insert(old.node_id, new_idx);
                }
                Ok(())
            }
            DELTA_OP_REUSE_NODE => {
                let base_node_id = r.read_varint_u64()?;
                let child_count = r.read_varint_u32()? as u16;
                let &base_idx = self.base.id_to_idx.get(&base_node_id).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("delta REUSE_NODE references unknown base node {base_node_id}"),
                    )
                })?;
                if self.nodes.len() >= MAX_WIRE_NODES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "delta node count exceeds MAX_WIRE_NODES",
                    ));
                }
                let old = self.base.nodes[base_idx as usize];
                let new_idx = self.nodes.len() as u32;
                if *win_android_content == NO_IDX && self.is_android_content(old.res_id_name) {
                    *win_android_content = new_idx;
                }
                self.nodes.push(UiNodeFlat {
                    parent_idx,
                    subtree_end: new_idx + 1,
                    window_idx,
                    depth,
                    child_count,
                    ..old
                });
                self.id_to_idx.insert(old.node_id, new_idx);
                for _ in 0..child_count {
                    self.apply_subtree(
                        r,
                        window_idx,
                        new_idx,
                        depth.saturating_add(1),
                        win_android_content,
                    )?;
                }
                let end = self.nodes.len() as u32;
                self.nodes[new_idx as usize].subtree_end = end;
                Ok(())
            }
            DELTA_OP_FULL_NODE => {
                if self.nodes.len() >= MAX_WIRE_NODES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "delta node count exceeds MAX_WIRE_NODES",
                    ));
                }
                let node_id = r.read_varint_u64()?;
                let bounds = Rect {
                    left: r.read_zigzag_i32()?,
                    top: r.read_zigzag_i32()?,
                    right: r.read_zigzag_i32()?,
                    bottom: r.read_zigzag_i32()?,
                };
                let (kind, flags) = unpack_kind_and_flags(r.read_u8()?)?;
                let child_count = r.read_varint_u32()? as u16;
                let mask = r.read_u8()?;
                let shift = self.base_str_count;
                let dcnt = self.delta_str_count;
                let class_name = shift + r.read_str_id(dcnt)?;
                let simple_name = shift + r.read_str_id(dcnt)?;
                let res_id_name = if (mask & FIELD_RES_ID) != 0 {
                    shift + r.read_str_id(dcnt)?
                } else {
                    NO_STR
                };
                let source_layout_res = if (mask & FIELD_SOURCE_LAYOUT) != 0 {
                    shift + r.read_str_id(dcnt)?
                } else {
                    NO_STR
                };
                let fragment_name = if (mask & FIELD_FRAGMENT) != 0 {
                    shift + r.read_str_id(dcnt)?
                } else {
                    NO_STR
                };
                let compose_source = if (mask & FIELD_COMPOSE_SRC) != 0 {
                    shift + r.read_str_id(dcnt)?
                } else {
                    NO_STR
                };
                let text_preview = if (mask & FIELD_TEXT_PREVIEW) != 0 {
                    shift + r.read_str_id(dcnt)?
                } else {
                    NO_STR
                };
                let content_desc = if (mask & FIELD_CONTENT_DESC) != 0 {
                    shift + r.read_str_id(dcnt)?
                } else {
                    NO_STR
                };

                let new_idx = self.nodes.len() as u32;
                if *win_android_content == NO_IDX && self.is_android_content(res_id_name) {
                    *win_android_content = new_idx;
                }
                self.nodes.push(UiNodeFlat {
                    node_id,
                    bounds,
                    parent_idx,
                    subtree_end: new_idx + 1,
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
                self.id_to_idx.insert(node_id, new_idx);
                for _ in 0..child_count {
                    self.apply_subtree(
                        r,
                        window_idx,
                        new_idx,
                        depth.saturating_add(1),
                        win_android_content,
                    )?;
                }
                let end = self.nodes.len() as u32;
                self.nodes[new_idx as usize].subtree_end = end;
                Ok(())
            }
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown delta opcode: {other}"),
            )),
        }
    }
}

/// Applies a binary `DeltaSnapshot` onto `base`, producing a complete flat [`Snapshot`] Arena
/// strictly equivalent to the full snapshot.
pub fn apply_delta_snapshot_bin(
    base: &Snapshot,
    delta_bytes: &[u8],
) -> io::Result<(Snapshot, bool)> {
    let mut r = BinReader::new(delta_bytes);
    let ver = r.read_u8()?;
    if ver != WIRE_V2_SNAPSHOT_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported delta snapshot version: {ver}"),
        ));
    }
    let sflags = r.read_u8()?;
    let read_only_mode = (sflags & SNAP_FLAG_READ_ONLY) != 0;
    let truncated = (sflags & SNAP_FLAG_TRUNCATED) != 0;
    let has_screenshot_followup = (sflags & SNAP_FLAG_HAS_SCREENSHOT) != 0;
    let snapshot_gen = r.read_u64_be()?;
    let base_gen = r.read_u64_be()?;
    if base.snapshot_gen != base_gen {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "delta base_gen mismatch: expected {}, base has {}",
                base_gen, base.snapshot_gen
            ),
        ));
    }
    let pid = r.read_u32_be()?;
    let screen_width = r.read_i32_be()?;
    let screen_height = r.read_i32_be()?;
    let density = f32::from_bits(r.read_u32_be()?);
    let pkg_delta_id = r.read_varint_u32()?;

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

    let (delta_slab, delta_offsets) = read_string_table(&mut r)?;
    let delta_str_count = (delta_offsets.len() - 1) as u32;
    if pkg_delta_id >= delta_str_count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "delta package_name string id out of range",
        ));
    }

    let base_str_count = base.string_count() as u32;
    let base_slab_len = base.string_slab.len() as u32;
    let mut combined_slab = Vec::with_capacity(base.string_slab.len() + delta_slab.len());
    combined_slab.extend_from_slice(&base.string_slab);
    combined_slab.extend_from_slice(&delta_slab);

    let mut combined_offsets =
        Vec::with_capacity(base.string_offsets.len() + delta_str_count as usize);
    combined_offsets.extend_from_slice(&base.string_offsets);
    for &off in &delta_offsets[1..] {
        combined_offsets.push(base_slab_len + off);
    }

    let window_count = r.read_varint_u32()? as usize;
    if window_count > MAX_WIRE_WINDOWS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "delta window count exceeds limit",
        ));
    }
    let mut windows = Vec::with_capacity(window_count);
    for _ in 0..window_count {
        let window_id = r.read_varint_u64()?;
        let kind = WindowKind::from_u8(r.read_u8()?)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid WindowKind tag"))?;
        let title = base_str_count + r.read_str_id(delta_str_count)?;
        let bounds = Rect {
            left: r.read_zigzag_i32()?,
            top: r.read_zigzag_i32()?,
            right: r.read_zigzag_i32()?,
            bottom: r.read_zigzag_i32()?,
        };
        let expected_nodes = r.read_varint_u32()?;
        windows.push(WindowMeta {
            window_id,
            kind,
            title,
            bounds,
            root_idx: 0,
            node_count: expected_nodes,
            android_content_idx: NO_IDX,
        });
    }

    let total_new_nodes = r.read_varint_u32()? as usize;
    if total_new_nodes > MAX_WIRE_NODES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "delta total_new_nodes exceeds limit",
        ));
    }
    let op_count = r.read_varint_u32()?;

    let mut ctx = DeltaApplyCtx {
        base,
        base_str_count,
        delta_str_count,
        combined_slab: &combined_slab,
        combined_offsets: &combined_offsets,
        nodes: Vec::with_capacity(total_new_nodes),
        id_to_idx: HashMap::with_capacity(total_new_nodes),
        ops_remaining: op_count,
    };

    for (w_idx, win) in windows.iter_mut().enumerate() {
        win.root_idx = ctx.nodes.len() as u32;
        if win.node_count > 0 {
            let mut ac_idx = NO_IDX;
            ctx.apply_subtree(&mut r, w_idx as u16, NO_IDX, 0, &mut ac_idx)?;
            win.android_content_idx = ac_idx;
            let actual = (ctx.nodes.len() as u32) - win.root_idx;
            if actual != win.node_count {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "delta window #{w_idx} node count mismatch: expected {}, got {actual}",
                        win.node_count
                    ),
                ));
            }
        }
    }

    if ctx.ops_remaining != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("delta had {} trailing unused ops", ctx.ops_remaining),
        ));
    }

    let DeltaApplyCtx {
        nodes, id_to_idx, ..
    } = ctx;
    let node_properties = decode_embedded_props(&mut r)?;

    let mut snap = Snapshot {
        package_name_str: base_str_count + pkg_delta_id,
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
        string_slab: combined_slab,
        string_offsets: combined_offsets,
        id_to_idx,
        node_properties,
    };

    if snap.string_slab.len() > SLAB_COMPACT_THRESHOLD_BYTES
        || snap.string_count() > SLAB_COMPACT_THRESHOLD_STRINGS
    {
        compact_string_slab(&mut snap);
    }

    Ok((snap, has_screenshot_followup))
}

fn compact_string_slab(snap: &mut Snapshot) {
    let mut table = DeltaStringTable::new();
    let old_slab = std::mem::take(&mut snap.string_slab);
    let old_offsets = std::mem::take(&mut snap.string_offsets);
    let resolve = |id: u32| -> &str {
        if id == NO_STR {
            return "";
        }
        let i = id as usize;
        let s = old_offsets[i] as usize;
        let e = old_offsets[i + 1] as usize;
        std::str::from_utf8(&old_slab[s..e]).unwrap_or("")
    };
    let mut remap = |id: u32| -> u32 {
        if id == NO_STR {
            NO_STR
        } else {
            table.intern(resolve(id))
        }
    };

    snap.package_name_str = remap(snap.package_name_str);
    for w in &mut snap.windows {
        w.title = remap(w.title);
    }
    for n in &mut snap.nodes {
        n.class_name = remap(n.class_name);
        n.simple_name = remap(n.simple_name);
        n.res_id_name = remap(n.res_id_name);
        n.source_layout_res = remap(n.source_layout_res);
        n.fragment_name = remap(n.fragment_name);
        n.compose_source = remap(n.compose_source);
        n.text_preview = remap(n.text_preview);
        n.content_desc = remap(n.content_desc);
    }
    snap.string_slab = table.slab;
    snap.string_offsets = table.offsets;
}
