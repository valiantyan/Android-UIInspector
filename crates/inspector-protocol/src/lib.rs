use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const FRAME_JSON: u8 = 1;
pub const FRAME_PNG: u8 = 2;
const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;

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
    /// Returns the deepest visible node containing `(x, y)`, checking top-most drawn children first.
    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        if !self.visible {
            return None;
        }
        for child in self.children.iter().rev() {
            if let Some(hit) = child.hit_test(x, y) {
                return Some(hit);
            }
        }
        if self.bounds.contains(x, y) {
            Some(self.node_id)
        } else {
            None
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

    pub fn find_node_mut(&mut self, target_id: u64) -> Option<&mut UiNode> {
        if self.node_id == target_id {
            return Some(self);
        }
        for child in &mut self.children {
            if let Some(found) = child.find_node_mut(target_id) {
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

    pub fn find_node(&self, target_id: u64) -> Option<&UiNode> {
        for window in &self.windows {
            if let Some(found) = window.root.find_node(target_id) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_node_mut(&mut self, target_id: u64) -> Option<&mut UiNode> {
        for window in &mut self.windows {
            if let Some(found) = window.root.find_node_mut(target_id) {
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
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok((kind, payload))
}

pub fn write_json_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_frame(writer, FRAME_JSON, &bytes)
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
    fn frame_roundtrip_json_and_png() {
        let req = AgentRequest::SetProperty {
            node_id: 42,
            key: "text_size_sp".into(),
            value: PropertyValue::Float(18.5),
        };
        let mut buf = Vec::new();
        write_json_frame(&mut buf, &req).unwrap();
        write_frame(&mut buf, FRAME_PNG, b"\x89PNG\r\n").unwrap();

        let mut cursor = Cursor::new(buf);
        let (k1, p1) = read_frame(&mut cursor).unwrap();
        assert_eq!(k1, FRAME_JSON);
        let decoded: AgentRequest = serde_json::from_slice(&p1).unwrap();
        assert_eq!(decoded, req);

        let (k2, p2) = read_frame(&mut cursor).unwrap();
        assert_eq!(k2, FRAME_PNG);
        assert_eq!(p2, b"\x89PNG\r\n");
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
        assert_eq!(snapshot.ancestor_ids(2), vec![1]);
    }
}
