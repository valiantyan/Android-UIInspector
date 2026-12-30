pub mod network;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
pub use network::{
    CurlDisplayLine, HttpHeader, NetworkRecord, NetworkState, RequestHeadersStage,
    format_byte_size, try_pretty_json_preview, try_pretty_json_streaming,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};

pub const FRAME_JSON: u8 = 1;
pub const FRAME_PNG: u8 = 2;
pub const FRAME_JSON_ZLIB: u8 = 3;
/// Wire protocol version negotiated via `Ping`/`Pong` handshake (`0` = legacy unversioned probe).
pub const PROTOCOL_VERSION: u32 = 1;
const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;
const INITIAL_FRAME_CAP: usize = 64 * 1024;
const COMPRESS_THRESHOLD: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowKind {
    Activity,
    Dialog,
    PopupWindow,
    Toast,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    XmlView,
    CustomView,
    ComposeNode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropertyGroup {
    Identity,
    Layout,
    Spacing,
    Appearance,
    Typography,
    Transform,
    Custom,
    Compose,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "val")]
pub enum PropertyValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Color(String),
}

impl PropertyValue {
    pub fn display_text(&self) -> String {
        match self {
            PropertyValue::Int(v) => v.to_string(),
            PropertyValue::Float(v) => format!("{:.2}", v),
            PropertyValue::Bool(v) => v.to_string(),
            PropertyValue::String(v) => v.clone(),
            PropertyValue::Color(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropertyItem {
    pub key: String,
    pub label: String,
    pub group: PropertyGroup,
    pub value: PropertyValue,
    pub editable: bool,
    #[serde(default)]
    pub readonly_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiNode {
    pub node_id: u64,
    pub kind: NodeKind,
    pub class_name: String,
    pub simple_name: String,
    #[serde(default)]
    pub res_id_name: Option<String>,
    #[serde(default)]
    pub source_layout_res: Option<String>,
    #[serde(default)]
    pub fragment_name: Option<String>,
    #[serde(default)]
    pub compose_source: Option<String>,
    #[serde(default)]
    pub text_preview: Option<String>,
    #[serde(default)]
    pub content_desc: Option<String>,
    #[serde(default)]
    pub transparent_bg: bool,
    pub bounds: Rect,
    pub visible: bool,
    #[serde(default)]
    pub properties: Vec<PropertyItem>,
    #[serde(default)]
    pub children: Vec<UiNode>,
}

impl UiNode {
    fn hit_test_ranked(
        &self,
        x: i32,
        y: i32,
        depth: usize,
        root_area: i64,
    ) -> Option<(u64, usize)> {
        if !self.visible {
            return None;
        }
        let has_bounds = self.bounds.width() > 0 && self.bounds.height() > 0;
        if has_bounds && !self.bounds.contains(x, y) {
            return None;
        }

        let mut fallback_container: Option<(u64, usize)> = None;
        for child in self.children.iter().rev() {
            if let Some(hit @ (hit_id, hit_depth)) =
                child.hit_test_ranked(x, y, depth + 1, root_area)
            {
                let child_area = child.bounds.width() as i64 * child.bounds.height() as i64;
                let is_transparent_full_leaf = child.children.is_empty()
                    && root_area > 0
                    && child_area * 10 >= root_area * 9
                    && child.text_preview.is_none()
                    && (child.transparent_bg
                        || child.properties.iter().any(|p| {
                            p.key == "bg_color"
                                && matches!(&p.value, PropertyValue::Color(c) if c.eq_ignore_ascii_case("#00000000") || c.starts_with("#00"))
                        }));
                let is_empty_overlay_container = hit_id == child.node_id
                    && (!child.children.is_empty() || is_transparent_full_leaf);
                if !is_empty_overlay_container {
                    return Some(hit);
                }
                if fallback_container.is_none_or(|(_, d)| hit_depth > d) {
                    fallback_container = Some(hit);
                }
            }
        }
        if let Some(hit) = fallback_container {
            return Some(hit);
        }
        if has_bounds {
            Some((self.node_id, depth))
        } else {
            None
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        let root_area = self.bounds.width() as i64 * self.bounds.height() as i64;
        self.hit_test_ranked(x, y, 0, root_area).map(|(id, _)| id)
    }

    /// Collects all visible nodes containing `(x, y)` in top-to-bottom drawing order (deepest/last drawn first).
    pub fn hit_test_stack(&self, x: i32, y: i32) -> Vec<u64> {
        let mut out = Vec::new();
        self.collect_hit_stack(x, y, &mut out);
        out
    }

    pub fn collect_hit_stack(&self, x: i32, y: i32, out: &mut Vec<u64>) {
        if !self.visible {
            return;
        }
        let has_bounds = self.bounds.width() > 0 && self.bounds.height() > 0;
        if has_bounds && !self.bounds.contains(x, y) {
            return;
        }
        for child in self.children.iter().rev() {
            child.collect_hit_stack(x, y, out);
        }
        if has_bounds {
            out.push(self.node_id);
        }
    }

    pub fn find_node(&self, target_id: u64) -> Option<&UiNode> {
        if self.node_id == target_id {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find_node(target_id) {
                return Some(found);
            }
        }
        None
    }

    pub fn collect_ancestors(&self, target_id: u64, out: &mut Vec<u64>) -> bool {
        if self.node_id == target_id {
            return true;
        }
        for child in &self.children {
            if child.collect_ancestors(target_id, out) {
                out.push(self.node_id);
                return true;
            }
        }
        false
    }

    pub fn collect_ancestor_nodes<'a>(&'a self, target_id: u64, out: &mut Vec<&'a UiNode>) -> bool {
        if self.node_id == target_id {
            out.push(self);
            return true;
        }
        for child in &self.children {
            if child.collect_ancestor_nodes(target_id, out) {
                out.push(self);
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowNode {
    pub window_id: u64,
    pub kind: WindowKind,
    pub title: String,
    pub bounds: Rect,
    pub root: UiNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub package_name: String,
    pub pid: u32,
    pub screen_width: i32,
    pub screen_height: i32,
    pub density: f32,
    #[serde(default)]
    pub read_only_mode: bool,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub dirty_node_ids: Vec<u64>,
    pub windows: Vec<WindowNode>,
}

impl Snapshot {
    /// Hit-tests windows from top-most (last) to bottom-most (first) so Dialog/PopupWindow wins.
    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        for window in self.windows.iter().rev() {
            if let Some(hit) = window.root.hit_test(x, y) {
                return Some(hit);
            }
        }
        None
    }

    /// Returns all visible nodes overlapping `(x, y)` across windows from top-most to bottom-most.
    pub fn hit_test_stack(&self, x: i32, y: i32) -> Vec<u64> {
        let mut out = Vec::new();
        for window in self.windows.iter().rev() {
            window.root.collect_hit_stack(x, y, &mut out);
        }
        out
    }

    pub fn find_node(&self, target_id: u64) -> Option<&UiNode> {
        for window in &self.windows {
            if let Some(found) = window.root.find_node(target_id) {
                return Some(found);
            }
        }
        None
    }

    pub fn ancestor_ids(&self, target_id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        for window in &self.windows {
            if window.root.collect_ancestors(target_id, &mut out) {
                break;
            }
        }
        out
    }

    /// Returns `(enclosing_window, [target, parent, ..., root])` in a single O(N) traversal.
    pub fn node_path_with_window(&self, target_id: u64) -> Option<(&WindowNode, Vec<&UiNode>)> {
        for window in &self.windows {
            let mut chain = Vec::new();
            if window.root.collect_ancestor_nodes(target_id, &mut chain) {
                return Some((window, chain));
            }
        }
        None
    }
}

#[derive(Debug, Clone)]
struct NodeIndexEntry {
    window_idx: usize,
    parent_id: Option<u64>,
    bounds: Rect,
    child_path: Vec<usize>,
}

/// Zero-allocation case-insensitive ASCII substring search (assumes `needle_lower` is ASCII lowercase).
pub fn contains_ignore_ascii_case(haystack: &str, needle_lower: &str) -> bool {
    let nb = needle_lower.as_bytes();
    if nb.is_empty() {
        return true;
    }
    let hb = haystack.as_bytes();
    if nb.len() > hb.len() {
        return false;
    }
    let first = nb[0];
    let limit = hb.len() - nb.len();
    let mut i = 0;
    while i <= limit {
        if hb[i].to_ascii_lowercase() == first {
            let mut matched = true;
            for j in 1..nb.len() {
                if hb[i + j].to_ascii_lowercase() != nb[j] {
                    matched = false;
                    break;
                }
            }
            if matched {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Precomputed per-snapshot index turning repeated O(N) tree walks into O(1) metadata lookups
/// and O(depth) direct node access.
#[derive(Debug, Clone, Default)]
pub struct SnapshotIndex {
    entries: HashMap<u64, NodeIndexEntry>,
    android_content_ids: Vec<Option<u64>>,
}

impl SnapshotIndex {
    pub fn build(snap: &Snapshot) -> Self {
        let mut entries = HashMap::new();
        let mut android_content_ids = vec![None; snap.windows.len()];
        let mut path = Vec::new();
        for (window_idx, win) in snap.windows.iter().enumerate() {
            path.clear();
            Self::index_node(
                &win.root,
                window_idx,
                None,
                &mut path,
                &mut entries,
                &mut android_content_ids[window_idx],
            );
        }
        Self {
            entries,
            android_content_ids,
        }
    }

    fn index_node(
        node: &UiNode,
        window_idx: usize,
        parent_id: Option<u64>,
        path: &mut Vec<usize>,
        entries: &mut HashMap<u64, NodeIndexEntry>,
        content_id_slot: &mut Option<u64>,
    ) {
        if content_id_slot.is_none() && node.res_id_name.as_deref() == Some("android:content") {
            *content_id_slot = Some(node.node_id);
        }
        entries.insert(
            node.node_id,
            NodeIndexEntry {
                window_idx,
                parent_id,
                bounds: node.bounds,
                child_path: path.clone(),
            },
        );
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            Self::index_node(
                child,
                window_idx,
                Some(node.node_id),
                path,
                entries,
                content_id_slot,
            );
            path.pop();
        }
    }

    pub fn android_content_id(&self, window_idx: usize) -> Option<u64> {
        self.android_content_ids.get(window_idx).copied().flatten()
    }

    /// Returns true if `node_id` equals `ancestor_id` or lies inside `ancestor_id`'s subtree (O(depth)).
    pub fn is_descendant_of(&self, ancestor_id: u64, node_id: u64) -> bool {
        let mut cur = Some(node_id);
        while let Some(id) = cur {
            if id == ancestor_id {
                return true;
            }
            cur = self.entries.get(&id).and_then(|e| e.parent_id);
        }
        false
    }

    pub fn get_node<'a>(&self, snap: &'a Snapshot, id: u64) -> Option<&'a UiNode> {
        let entry = self.entries.get(&id)?;
        let mut cur = &snap.windows.get(entry.window_idx)?.root;
        for &idx in &entry.child_path {
            cur = cur.children.get(idx)?;
        }
        Some(cur)
    }

    pub fn get_node_mut<'a>(&self, snap: &'a mut Snapshot, id: u64) -> Option<&'a mut UiNode> {
        let entry = self.entries.get(&id)?;
        let mut cur = &mut snap.windows.get_mut(entry.window_idx)?.root;
        for &idx in &entry.child_path {
            cur = cur.children.get_mut(idx)?;
        }
        Some(cur)
    }

    pub fn merge_node_properties(
        &self,
        snap: &mut Snapshot,
        node_id: u64,
        properties: Vec<PropertyItem>,
    ) -> bool {
        if let Some(node) = self.get_node_mut(snap, node_id) {
            node.properties = properties;
            true
        } else {
            false
        }
    }

    pub fn parent_id(&self, id: u64) -> Option<u64> {
        self.entries.get(&id)?.parent_id
    }

    pub fn bounds(&self, id: u64) -> Option<Rect> {
        Some(self.entries.get(&id)?.bounds)
    }

    pub fn window_idx(&self, id: u64) -> Option<usize> {
        Some(self.entries.get(&id)?.window_idx)
    }

    pub fn ancestor_ids(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut cur = self.parent_id(id);
        while let Some(pid) = cur {
            out.push(pid);
            cur = self.parent_id(pid);
        }
        out
    }

    /// Returns `(enclosing_window, [target, parent, ..., root])` in O(depth).
    pub fn node_path_with_window<'a>(
        &self,
        snap: &'a Snapshot,
        id: u64,
    ) -> Option<(&'a WindowNode, Vec<&'a UiNode>)> {
        let entry = self.entries.get(&id)?;
        let win = snap.windows.get(entry.window_idx)?;
        let mut chain = Vec::with_capacity(entry.child_path.len() + 1);
        let mut cur = &win.root;
        chain.push(cur);
        for &idx in &entry.child_path {
            cur = cur.children.get(idx)?;
            chain.push(cur);
        }
        chain.reverse();
        Some((win, chain))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd")]
pub enum AgentRequest {
    Ping,
    GetSnapshot {
        #[serde(default = "default_true")]
        include_screenshot: bool,
        #[serde(default)]
        include_properties: bool,
        #[serde(default)]
        property_node_id: Option<u64>,
    },
    GetNodeProperties {
        node_id: u64,
    },
    SetProperty {
        node_id: u64,
        key: String,
        value: PropertyValue,
    },
    ResetProperty {
        node_id: u64,
        key: String,
    },
    ResetNode {
        node_id: u64,
    },
    ResetAll,
    SetAutoSync {
        enabled: bool,
    },
    SetNetworkCapture {
        enabled: bool,
    },
    GetNetworkHistory,
    RescanNetworkClients,
    ClearNetworkHistory,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "msg")]
pub enum AgentMessage {
    Pong {
        #[serde(default)]
        protocol_version: u32,
        #[serde(default)]
        probe_hash: Option<String>,
    },
    Snapshot {
        snapshot: Snapshot,
        has_screenshot_frame: bool,
    },
    NodeProperties {
        node_id: u64,
        #[serde(default)]
        properties: Vec<PropertyItem>,
        #[serde(default)]
        found: bool,
    },
    PropertyUpdated {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        node: Option<UiNode>,
    },
    ResetDone {
        ok: bool,
        restored_count: usize,
    },
    PageChanged {
        reason: String,
    },
    NetworkEvent {
        record: NetworkRecord,
    },
    NetworkHistory {
        records: Vec<NetworkRecord>,
        capturing: bool,
        #[serde(default)]
        hooked_okhttp_count: u32,
    },
    Error {
        message: String,
    },
}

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
    // Grow incrementally instead of upfront-allocating up to 64MB on corrupted headers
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
            let mut decoder = ZlibDecoder::new(payload).take((MAX_FRAME_LEN + 1) as u64);
            let mut inflated = Vec::with_capacity((payload.len() * 4).min(INITIAL_FRAME_CAP));
            decoder.read_to_end(&mut inflated)?;
            if inflated.len() > MAX_FRAME_LEN {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "decompressed JSON frame exceeds 64MB limit",
                ));
            }
            serde_json::from_slice(&inflated)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected JSON frame ({FRAME_JSON}/{FRAME_JSON_ZLIB}), got {other}"),
        )),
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
    if bytes.len() >= COMPRESS_THRESHOLD {
        let mut encoder =
            ZlibEncoder::new(Vec::with_capacity(bytes.len() / 4), Compression::fast());
        encoder.write_all(&bytes)?;
        let compressed = encoder.finish()?;
        if compressed.len() < bytes.len() {
            return write_frame(writer, FRAME_JSON_ZLIB, &compressed);
        }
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

    fn sample_node(id: u64, bounds: Rect, children: Vec<UiNode>) -> UiNode {
        UiNode {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.TextView".into(),
            simple_name: "TextView".into(),
            res_id_name: Some(format!("view_{id}")),
            source_layout_res: Some("activity_main".into()),
            fragment_name: None,
            compose_source: None,
            text_preview: Some("Hello".into()),
            content_desc: None,
            transparent_bg: false,
            bounds,
            visible: true,
            properties: vec![PropertyItem {
                key: "bg_color".into(),
                label: "Background".into(),
                group: PropertyGroup::Appearance,
                value: PropertyValue::Color("#FF112233".into()),
                editable: true,
                readonly_reason: None,
            }],
            children,
        }
    }

    #[test]
    fn frame_roundtrip_and_truncated_error() {
        let req = AgentRequest::SetProperty {
            node_id: 42,
            key: "text_size_sp".into(),
            value: PropertyValue::Float(18.5),
        };
        let mut buf = Vec::new();
        write_json_frame(&mut buf, &req).unwrap();
        write_frame(&mut buf, FRAME_PNG, b"\x89PNG\r\n").unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded: AgentRequest = read_json_frame(&mut cursor).unwrap();
        assert_eq!(decoded, req);

        let (k2, p2) = read_frame(&mut cursor).unwrap();
        assert_eq!(k2, FRAME_PNG);
        assert_eq!(p2, b"\x89PNG\r\n");

        // Truncated payload must return UnexpectedEof without huge allocation
        let mut bad = vec![FRAME_JSON, 0x00, 0x10, 0x00, 0x00, b'{'];
        let err = read_frame(&mut Cursor::new(&mut bad)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn hit_test_clips_to_parent_and_penetrates_empty_overlay() {
        let toolbar_btn = sample_node(
            10,
            Rect {
                left: 0,
                top: 0,
                right: 200,
                bottom: 100,
            },
            vec![],
        );
        // Item scrolled above its RecyclerView parent's top (120)
        let scrolled_off_item = sample_node(
            21,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 150,
            },
            vec![],
        );
        let recycler = sample_node(
            20,
            Rect {
                left: 0,
                top: 120,
                right: 1080,
                bottom: 2400,
            },
            vec![scrolled_off_item],
        );
        // Transparent full-screen overlay container with an invisible/elsewhere child
        let mut hidden_hud = sample_node(
            31,
            Rect {
                left: 400,
                top: 400,
                right: 600,
                bottom: 600,
            },
            vec![],
        );
        hidden_hud.visible = false;
        let overlay = sample_node(
            30,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![hidden_hud],
        );
        let root = sample_node(
            1,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![toolbar_btn, recycler, overlay],
        );

        // Clicking Toolbar at (50, 50) penetrates empty overlay AND ignores clipped RecyclerView item
        assert_eq!(root.hit_test(50, 50), Some(10));
        // Clicking inside RecyclerView bounds hits the scrolled item
        assert_eq!(root.hit_test(50, 130), Some(21));
    }

    #[test]
    fn hit_test_prefers_top_window_and_deepest_child() {
        let base_child = sample_node(
            2,
            Rect {
                left: 10,
                top: 10,
                right: 200,
                bottom: 200,
            },
            vec![],
        );
        let base_root = sample_node(
            1,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![base_child],
        );
        let popup_root = sample_node(
            3,
            Rect {
                left: 50,
                top: 50,
                right: 300,
                bottom: 300,
            },
            vec![],
        );

        let snapshot = Snapshot {
            package_name: "com.demo.app".into(),
            pid: 1234,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            truncated: false,
            dirty_node_ids: vec![],
            windows: vec![
                WindowNode {
                    window_id: 1,
                    kind: WindowKind::Activity,
                    title: "MainActivity".into(),
                    bounds: base_root.bounds,
                    root: base_root,
                },
                WindowNode {
                    window_id: 2,
                    kind: WindowKind::PopupWindow,
                    title: "CouponPopup".into(),
                    bounds: popup_root.bounds,
                    root: popup_root,
                },
            ],
        };

        assert_eq!(snapshot.hit_test(100, 100), Some(3));
        assert_eq!(snapshot.hit_test(20, 20), Some(2));
        assert_eq!(snapshot.hit_test(500, 500), Some(1));
        assert_eq!(snapshot.hit_test_stack(100, 100), vec![3, 2, 1]);
        assert_eq!(snapshot.ancestor_ids(2), vec![1]);
    }

    #[test]
    fn hit_test_penetrates_transparent_full_screen_leaf_and_decodes_defaults() {
        let btn = sample_node(
            10,
            Rect {
                left: 100,
                top: 100,
                right: 300,
                bottom: 200,
            },
            vec![],
        );
        let mut glass_leaf = sample_node(
            99,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![],
        );
        glass_leaf.text_preview = None;
        glass_leaf.properties = vec![PropertyItem {
            key: "bg_color".into(),
            label: "Background".into(),
            group: PropertyGroup::Appearance,
            value: PropertyValue::Color("#00000000".into()),
            editable: true,
            readonly_reason: None,
        }];
        let root = sample_node(
            1,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![btn, glass_leaf],
        );
        assert_eq!(root.hit_test(150, 150), Some(10));
        assert_eq!(root.hit_test_stack(150, 150), vec![99, 10, 1]);

        let raw = r#"{"package_name":"p","pid":1,"screen_width":10,"screen_height":20,"density":2.0,"windows":[]}"#;
        let snap: Snapshot = serde_json::from_str(raw).unwrap();
        assert!(snap.dirty_node_ids.is_empty());
        assert!(!snap.truncated);

        let raw_trunc = r#"{"package_name":"p","pid":1,"screen_width":10,"screen_height":20,"density":2.0,"windows":[],"truncated":true}"#;
        let snap_trunc: Snapshot = serde_json::from_str(raw_trunc).unwrap();
        assert!(snap_trunc.truncated);

        let legacy_hist: AgentMessage =
            serde_json::from_str(r#"{"msg":"NetworkHistory","capturing":true,"records":[]}"#)
                .unwrap();
        assert!(matches!(
            legacy_hist,
            AgentMessage::NetworkHistory {
                capturing: true,
                hooked_okhttp_count: 0,
                ..
            }
        ));
        let new_hist: AgentMessage = serde_json::from_str(
            r#"{"msg":"NetworkHistory","capturing":true,"hooked_okhttp_count":3,"records":[]}"#,
        )
        .unwrap();
        assert!(matches!(
            new_hist,
            AgentMessage::NetworkHistory {
                capturing: true,
                hooked_okhttp_count: 3,
                ..
            }
        ));

        let req = AgentRequest::SetAutoSync { enabled: false };
        let mut buf = Vec::new();
        write_json_frame(&mut buf, &req).unwrap();
        let decoded: AgentRequest = read_json_frame(&mut Cursor::new(buf)).unwrap();
        assert_eq!(decoded, req);
    }

    #[test]
    fn compressed_json_roundtrip_skeleton_transparency_and_snapshot_index() {
        // 1. transparent_bg flag penetrates overlay even with empty properties
        let btn = sample_node(
            10,
            Rect {
                left: 100,
                top: 100,
                right: 300,
                bottom: 200,
            },
            vec![],
        );
        let mut glass_leaf = sample_node(
            99,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![],
        );
        glass_leaf.text_preview = None;
        glass_leaf.properties.clear();
        glass_leaf.transparent_bg = true;
        let root = sample_node(
            1,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            vec![btn, glass_leaf],
        );
        assert_eq!(root.hit_test(150, 150), Some(10));

        // 2. GetNodeProperties / NodeProperties roundtrip
        let req = AgentRequest::GetNodeProperties { node_id: 42 };
        let mut buf = Vec::new();
        write_json_frame(&mut buf, &req).unwrap();
        let decoded_req: AgentRequest = read_json_frame(&mut Cursor::new(buf)).unwrap();
        assert_eq!(decoded_req, req);

        // 3. Build 1,500-node tree: verify SnapshotIndex parity + >50x compression ratio vs full JSON
        let mut children = Vec::with_capacity(1499);
        let mut full_children = Vec::with_capacity(1499);
        for id in 2..=1500u64 {
            let mut n = sample_node(
                id,
                Rect {
                    left: 0,
                    top: (id as i32) * 2,
                    right: 1080,
                    bottom: (id as i32) * 2 + 40,
                },
                vec![],
            );
            n.properties = (0..20)
                .map(|p| PropertyItem {
                    key: format!("prop_{p}"),
                    label: format!("Property {p}"),
                    group: PropertyGroup::Layout,
                    value: PropertyValue::Int(p),
                    editable: true,
                    readonly_reason: None,
                })
                .collect();
            full_children.push(n.clone());
            n.properties.clear();
            children.push(n);
        }
        let full_root = sample_node(
            1,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 4000,
            },
            full_children,
        );
        let skel_root = sample_node(
            1,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 4000,
            },
            children,
        );
        let full_snap = Snapshot {
            package_name: "com.demo.perf".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            truncated: false,
            dirty_node_ids: vec![],
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "MainActivity".into(),
                bounds: full_root.bounds,
                root: full_root,
            }],
        };
        let mut skel_snap = Snapshot {
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "MainActivity".into(),
                bounds: skel_root.bounds,
                root: skel_root,
            }],
            ..full_snap.clone()
        };

        let full_raw_len = serde_json::to_vec(&full_snap).unwrap().len();
        let msg = AgentMessage::Snapshot {
            snapshot: skel_snap.clone(),
            has_screenshot_frame: true,
        };
        let mut zbuf = Vec::new();
        write_compressed_json_frame(&mut zbuf, &msg).unwrap();
        assert_eq!(zbuf[0], FRAME_JSON_ZLIB);
        let ratio = full_raw_len as f64 / zbuf.len() as f64;
        assert!(
            ratio > 50.0,
            "expected >50x skeleton+zlib reduction, got {ratio:.1}x ({full_raw_len} -> {})",
            zbuf.len()
        );
        let decoded_msg: AgentMessage = read_json_frame(&mut Cursor::new(zbuf)).unwrap();
        assert!(matches!(decoded_msg, AgentMessage::Snapshot { .. }));

        // SnapshotIndex parity and merge_node_properties
        let idx = SnapshotIndex::build(&skel_snap);
        assert_eq!(
            idx.get_node(&skel_snap, 777).map(|n| n.node_id),
            skel_snap.find_node(777).map(|n| n.node_id)
        );
        assert_eq!(idx.ancestor_ids(777), skel_snap.ancestor_ids(777));
        assert_eq!(
            idx.node_path_with_window(&skel_snap, 777)
                .map(|(w, c)| (w.window_id, c.iter().map(|n| n.node_id).collect::<Vec<_>>())),
            skel_snap
                .node_path_with_window(777)
                .map(|(w, c)| (w.window_id, c.iter().map(|n| n.node_id).collect::<Vec<_>>()))
        );
        assert!(idx.merge_node_properties(
            &mut skel_snap,
            777,
            vec![PropertyItem {
                key: "alpha".into(),
                label: "Alpha".into(),
                group: PropertyGroup::Appearance,
                value: PropertyValue::Float(0.5),
                editable: true,
                readonly_reason: None,
            }],
        ));
        assert_eq!(idx.get_node(&skel_snap, 777).unwrap().properties.len(), 1);
    }

    #[test]
    fn snapshot_index_tracks_android_content_and_ascii_case_insensitive_search() {
        let leaf = sample_node(3, Rect::default(), vec![]);
        let mut content = sample_node(2, Rect::default(), vec![leaf]);
        content.res_id_name = Some("android:content".into());
        let root = sample_node(1, Rect::default(), vec![content]);
        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            truncated: false,
            dirty_node_ids: vec![],
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "MainActivity".into(),
                bounds: Rect::default(),
                root,
            }],
        };
        let idx = SnapshotIndex::build(&snap);
        assert_eq!(idx.android_content_id(0), Some(2));
        assert!(idx.is_descendant_of(2, 2));
        assert!(idx.is_descendant_of(2, 3));
        assert!(!idx.is_descendant_of(2, 1));

        assert!(contains_ignore_ascii_case("MaterialTextView", "textview"));
        assert!(contains_ignore_ascii_case(
            "https://API.Example.com/V1/Item",
            "api.example"
        ));
        assert!(!contains_ignore_ascii_case("TextView", "imageview"));
        assert!(contains_ignore_ascii_case("abc", ""));
        assert!(!contains_ignore_ascii_case("ab", "abc"));
    }

    #[test]
    fn java_fast_json_writer_contract_fixture_deserializes() {
        let embedded = r##"{"msg":"Snapshot","has_screenshot_frame":true,"snapshot":{"package_name":"com.example.contract","pid":1234,"screen_width":1080,"screen_height":2400,"density":2.75,"read_only_mode":false,"dirty_node_ids":[7],"windows":[{"window_id":1,"kind":"Activity","title":"MainActivity","bounds":{"left":0,"top":0,"right":1080,"bottom":2400},"root":{"node_id":7,"kind":"XmlView","class_name":"android.widget.TextView","simple_name":"TextView","res_id_name":"title","source_layout_res":"activity_main","text_preview":"你好 \"UI\"\n🚀","transparent_bg":false,"bounds":{"left":10,"top":20,"right":300,"bottom":90},"visible":true,"properties":[{"key":"alpha_int","label":"AlphaInt","group":"Appearance","value":{"type":"Int","val":255},"editable":true},{"key":"bg_color","label":"Background","group":"Appearance","value":{"type":"Color","val":"#FF112233"},"editable":true},{"key":"text","label":"Text","group":"Typography","value":{"type":"String","val":"你好 🚀"},"editable":true}],"children":[]}}]}}"##;
        let raw = if let Ok(path) = std::env::var("AUI_JAVA_CONTRACT_JSON") {
            std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed to read AUI_JAVA_CONTRACT_JSON={path}: {e}"))
        } else {
            embedded.to_string()
        };
        let msg: AgentMessage = decode_json_payload(FRAME_JSON, raw.as_bytes())
            .expect("Java FastJsonWriter Snapshot fixture must deserialize into AgentMessage");
        let AgentMessage::Snapshot {
            snapshot,
            has_screenshot_frame,
        } = msg
        else {
            panic!("expected AgentMessage::Snapshot");
        };
        assert!(has_screenshot_frame);
        assert_eq!(snapshot.package_name, "com.example.contract");
        assert_eq!(snapshot.pid, 1234);
        assert_eq!(snapshot.dirty_node_ids, vec![7]);
        assert_eq!(snapshot.windows.len(), 1);
        let root = &snapshot.windows[0].root;
        assert_eq!(root.node_id, 7);
        assert_eq!(root.text_preview.as_deref(), Some("你好 \"UI\"\n🚀"));
        assert_eq!(root.properties.len(), 3);
        assert_eq!(root.properties[0].value, PropertyValue::Int(255));
        assert_eq!(
            root.properties[1].value,
            PropertyValue::Color("#FF112233".into())
        );
        assert_eq!(
            root.properties[2].value,
            PropertyValue::String("你好 🚀".into())
        );
    }

    #[test]
    fn java_okhttp_network_contract_fixture_deserializes_with_header_stages() {
        let embedded = r##"{"msg":"NetworkHistory","capturing":true,"records":[{"request_id":1,"started_at_ms":1700000000000,"tz_offset_ms":28800000,"duration_ms":45,"state":"Completed","stack":"OkHttp","method":"GET","url":"https://qa-bff.vansound.com/api/messages/unread/stats","request_headers":[{"name":"dev-uid","value":"u_test_1"},{"name":"Host","value":"qa-bff.vansound.com"},{"name":"User-Agent","value":"okhttp/4.11.0"},{"name":"dev-trace-id","value":"e58992d624544ef68a1daedf0b539706"}],"request_headers_stage":"Wire","status_code":200,"response_headers":[]},{"request_id":2,"started_at_ms":1700000000001,"tz_offset_ms":28800000,"duration_ms":45,"state":"Failed","stack":"OkHttp","method":"GET","url":"https://qa-bff.vansound.com/api/messages/unread/stats","request_headers":[{"name":"dev-uid","value":"u_test_1"},{"name":"Host","value":"qa-bff.vansound.com"},{"name":"User-Agent","value":"okhttp/4.11.0"},{"name":"dev-trace-id","value":"e58992d624544ef68a1daedf0b539706"}],"request_headers_stage":"Wire","error":"Read timed out","response_headers":[]},{"request_id":3,"started_at_ms":1700000000002,"tz_offset_ms":28800000,"duration_ms":45,"state":"Failed","stack":"OkHttp","method":"GET","url":"https://10.90.1.50:30402/api/messages/unread/stats","request_headers":[{"name":"traceId","value":""},{"name":"rawTraceId","value":""},{"name":"businessTag","value":"APP-API"},{"name":"dev-uid","value":"u_test_1"}],"request_headers_stage":"Application","error":"SSLHandshakeException: Trust anchor not found","response_headers":[]}]}"##;
        let raw = if let Ok(path) = std::env::var("AUI_JAVA_NETWORK_CONTRACT_JSON") {
            std::fs::read_to_string(&path).unwrap_or_else(|e| {
                panic!("failed to read AUI_JAVA_NETWORK_CONTRACT_JSON={path}: {e}")
            })
        } else {
            embedded.to_string()
        };
        let msg: AgentMessage = decode_json_payload(FRAME_JSON, raw.as_bytes())
            .expect("Java OkHttpHook NetworkHistory fixture must deserialize into AgentMessage");
        let AgentMessage::NetworkHistory {
            records, capturing, ..
        } = msg
        else {
            panic!("expected AgentMessage::NetworkHistory");
        };
        assert!(capturing);
        assert_eq!(records.len(), 3);

        // 1. Completed wire request: Wire stage, has Host & dev-trace-id, no internal placeholder headers
        let r1 = &records[0];
        assert_eq!(r1.state, NetworkState::Completed);
        assert_eq!(r1.request_headers_stage, RequestHeadersStage::Wire);
        assert!(
            r1.request_headers
                .iter()
                .any(|h| h.name == "dev-trace-id" && !h.value.is_empty())
        );
        assert!(
            !r1.request_headers
                .iter()
                .any(|h| matches!(h.name.as_str(), "traceId" | "rawTraceId" | "businessTag"))
        );

        // 2. Post-connect failed request on derived client: Wire stage, has dev-trace-id, no placeholders
        let r2 = &records[1];
        assert_eq!(r2.state, NetworkState::Failed);
        assert_eq!(r2.request_headers_stage, RequestHeadersStage::Wire);
        assert!(
            r2.request_headers
                .iter()
                .any(|h| h.name == "dev-trace-id" && !h.value.is_empty())
        );
        assert!(
            !r2.request_headers
                .iter()
                .any(|h| matches!(h.name.as_str(), "traceId" | "rawTraceId" | "businessTag"))
        );

        // 3. Pre-connect failed request (TLS error before networkInterceptors): Application stage
        let r3 = &records[2];
        assert_eq!(r3.state, NetworkState::Failed);
        assert_eq!(r3.request_headers_stage, RequestHeadersStage::Application);
    }

    #[test]
    fn pong_handshake_is_backward_compatible_and_reset_property_roundtrips() {
        // Legacy probe omitting protocol_version & probe_hash must still deserialize cleanly
        let legacy: AgentMessage = decode_json_payload(FRAME_JSON, br#"{"msg":"Pong"}"#).unwrap();
        assert_eq!(
            legacy,
            AgentMessage::Pong {
                protocol_version: 0,
                probe_hash: None,
            }
        );

        let modern = AgentMessage::Pong {
            protocol_version: PROTOCOL_VERSION,
            probe_hash: Some("a1b2c3d4".into()),
        };
        let mut buf = Vec::new();
        write_json_frame(&mut buf, &modern).unwrap();
        let decoded: AgentMessage = read_json_frame(&mut Cursor::new(buf)).unwrap();
        assert_eq!(decoded, modern);

        let reset_req = AgentRequest::ResetProperty {
            node_id: 99,
            key: "bg_color".into(),
        };
        let mut req_buf = Vec::new();
        write_json_frame(&mut req_buf, &reset_req).unwrap();
        let decoded_req: AgentRequest = read_json_frame(&mut Cursor::new(req_buf)).unwrap();
        assert_eq!(decoded_req, reset_req);
    }

    #[test]
    fn rejects_over_64mb_frames_zlib_decompression_bomb_and_invalid_kinds() {
        // 1. Incoming header declaring >64MB must be rejected immediately without allocating 64MB
        let over_len = (MAX_FRAME_LEN as u32) + 1;
        let mut hdr = [0u8; 5];
        hdr[0] = FRAME_JSON;
        hdr[1..5].copy_from_slice(&over_len.to_be_bytes());
        let read_err = read_frame(&mut Cursor::new(&hdr)).unwrap_err();
        assert_eq!(read_err.kind(), io::ErrorKind::InvalidData);
        assert!(read_err.to_string().contains("too large"));

        // 2. Outgoing frame payload >64MB must be rejected before writing
        let oversized = vec![0u8; MAX_FRAME_LEN + 1];
        let mut sink = Vec::new();
        let write_err = write_frame(&mut sink, FRAME_JSON, &oversized).unwrap_err();
        assert_eq!(write_err.kind(), io::ErrorKind::InvalidInput);
        assert!(sink.is_empty());
        drop(oversized);

        // 3. Zlib decompression bomb (>64MB of zeros compresses to ~65KB at best level) must be blocked by take(MAX_FRAME_LEN + 1)
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        let zero_chunk = [0u8; 64 * 1024];
        for _ in 0..((MAX_FRAME_LEN / zero_chunk.len()) + 1) {
            enc.write_all(&zero_chunk).unwrap();
        }
        let bomb = enc.finish().unwrap();
        assert!(
            bomb.len() < 128 * 1024,
            "compressed bomb should stay tiny in memory (got {} bytes)",
            bomb.len()
        );
        let bomb_err = decode_json_payload::<AgentMessage>(FRAME_JSON_ZLIB, &bomb).unwrap_err();
        assert_eq!(bomb_err.kind(), io::ErrorKind::InvalidData);
        assert!(
            bomb_err.to_string().contains("exceeds 64MB limit"),
            "unexpected bomb error: {bomb_err}"
        );

        // 4. Corrupted zlib payload & non-JSON frame kinds return InvalidData
        assert!(decode_json_payload::<AgentMessage>(FRAME_JSON_ZLIB, b"not-valid-zlib").is_err());
        let kind_err = decode_json_payload::<AgentMessage>(FRAME_PNG, b"{}").unwrap_err();
        assert_eq!(kind_err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn java_frame_io_binary_interop_fixture_decodes_cleanly() {
        let bytes = if let Ok(path) = std::env::var("AUI_JAVA_FRAME_CONTRACT_BIN") {
            std::fs::read(&path).unwrap_or_else(|e| {
                panic!("failed to read AUI_JAVA_FRAME_CONTRACT_BIN={path}: {e}")
            })
        } else {
            // Standalone cargo test fallback mirroring Java FrameIo's 4-frame sequence
            let mut wire = Vec::new();
            write_compressed_json_frame(
                &mut wire,
                &AgentMessage::Pong {
                    protocol_version: PROTOCOL_VERSION,
                    probe_hash: Some("feedface".into()),
                },
            )
            .unwrap();
            write_compressed_json_frame(
                &mut wire,
                &AgentMessage::Error {
                    message: "Z".repeat(1400),
                },
            )
            .unwrap();
            write_frame(&mut wire, FRAME_JSON, &vec![0xA5u8; 1500]).unwrap();
            write_frame(&mut wire, FRAME_PNG, b"\x89PNG\r\n\x1a\n\x01\x02\x03\x04").unwrap();
            wire
        };

        let mut cursor = Cursor::new(bytes);

        // Frame 1: <1KB JSON -> uncompressed FRAME_JSON
        let (k1, p1) = read_frame(&mut cursor).unwrap();
        assert_eq!(k1, FRAME_JSON);
        let m1: AgentMessage = decode_json_payload(k1, &p1).unwrap();
        assert_eq!(
            m1,
            AgentMessage::Pong {
                protocol_version: PROTOCOL_VERSION,
                probe_hash: Some("feedface".into()),
            }
        );

        // Frame 2: >=1KB compressible JSON -> FRAME_JSON_ZLIB
        let (k2, p2) = read_frame(&mut cursor).unwrap();
        assert_eq!(k2, FRAME_JSON_ZLIB);
        assert!(p2.len() < 1400);
        let m2: AgentMessage = decode_json_payload(k2, &p2).unwrap();
        assert_eq!(
            m2,
            AgentMessage::Error {
                message: "Z".repeat(1400),
            }
        );

        // Frame 3: >=1KB incompressible random payload -> falls back to FRAME_JSON
        let (k3, p3) = read_frame(&mut cursor).unwrap();
        assert_eq!(k3, FRAME_JSON);
        assert_eq!(p3.len(), 1500);

        // Frame 4: raw PNG binary frame
        let (k4, p4) = read_frame(&mut cursor).unwrap();
        assert_eq!(k4, FRAME_PNG);
        assert_eq!(p4, b"\x89PNG\r\n\x1a\n\x01\x02\x03\x04");
        assert_eq!(cursor.position() as usize, cursor.get_ref().len());
    }
}
