pub mod network;

pub use network::{CurlDisplayLine, HttpHeader, NetworkRecord, NetworkState, format_byte_size};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const FRAME_JSON: u8 = 1;
pub const FRAME_PNG: u8 = 2;
const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;
const INITIAL_FRAME_CAP: usize = 64 * 1024;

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
                    && child.properties.iter().any(|p| {
                        p.key == "bg_color"
                            && matches!(&p.value, PropertyValue::Color(c) if c.eq_ignore_ascii_case("#00000000") || c.starts_with("#00"))
                    });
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd")]
pub enum AgentRequest {
    Ping,
    GetSnapshot {
        #[serde(default = "default_true")]
        include_screenshot: bool,
    },
    SetProperty {
        node_id: u64,
        key: String,
        value: PropertyValue,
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
    ClearNetworkHistory,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "msg")]
pub enum AgentMessage {
    Pong,
    Snapshot {
        snapshot: Snapshot,
        has_screenshot_frame: bool,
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

pub fn write_json_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_frame(writer, FRAME_JSON, &bytes)
}

pub fn read_json_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> io::Result<T> {
    let (kind, payload) = read_frame(reader)?;
    if kind != FRAME_JSON {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected JSON frame ({FRAME_JSON}), got {kind}"),
        ));
    }
    serde_json::from_slice(&payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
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

        let req = AgentRequest::SetAutoSync { enabled: false };
        let mut buf = Vec::new();
        write_json_frame(&mut buf, &req).unwrap();
        let decoded: AgentRequest = read_json_frame(&mut Cursor::new(buf)).unwrap();
        assert_eq!(decoded, req);
    }
}
