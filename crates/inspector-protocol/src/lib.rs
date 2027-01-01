pub mod frame;
pub mod network;
pub mod snapshot;
pub mod snapshot_builder;
pub mod wire_v2;
pub mod wire_v2_delta;
pub mod wire_v2_net;

pub use frame::{
    FLAG_COMPRESSED, FLAG_DELTA, FLAG_HAS_FOLLOWUP, FLAG_HIGH_PRIO, FLAG_MORE_FRAG, FRAME_JSON,
    FRAME_JSON_ZLIB, FRAME_PNG, FragmentReassembler, MAX_FRAME_LEN, MAX_INFLIGHT_REASSEMBLIES,
    MSG_CANCEL_REQ, MSG_DELTA_SNAPSHOT_BIN, MSG_FRAME_UNCHANGED, MSG_JSON_REQ, MSG_JSON_RESP,
    MSG_NET_BODY_CHUNK_BIN, MSG_NET_EVENT_BIN, MSG_NET_HISTORY_BIN, MSG_PUSH_EVENT,
    MSG_SCREENSHOT_BIN, MSG_SCREENSHOT_DIRTY_BIN, MSG_SNAPSHOT_BIN, MUX_BULK_CHUNK_SIZE,
    ReassembledFrame, WIRE_V2_HEADER_LEN, WIRE_V2_MAGIC, WireV2Header, compress_zlib_if_smaller,
    decode_json_payload, decode_v2_json_payload, decompress_gzip_bounded, decompress_zlib_bounded,
    encode_rgba_to_png, read_frame, read_json_frame, read_v2_frame, write_compressed_json_frame,
    write_frame, write_json_frame, write_v2_cancel, write_v2_frame,
};
pub use network::{
    CurlDisplayLine, HttpHeader, NetworkRecord, NetworkState, RequestHeadersStage,
    format_byte_size, try_pretty_json_preview, try_pretty_json_streaming,
};
pub use snapshot::{
    ChildIter, FlatSnapshot, NO_IDX, NO_STR, NODE_FLAG_TRANSPARENT_BG, NODE_FLAG_VISIBLE, NodeKind,
    NodeRef, NodeSourceInfo, NodeSourceRef, Rect, Snapshot, UiNodeFlat, WindowKind, WindowMeta,
};
pub use snapshot_builder::{LegacyUiNode, NodeBuildInput, SnapshotBuilder};
pub use wire_v2::{
    DELTA_OP_COPY_SUBTREE, DELTA_OP_FULL_NODE, DELTA_OP_REUSE_NODE, WIRE_V2_SNAPSHOT_VERSION,
    compute_fingerprints, decode_snapshot_bin, encode_snapshot_bin, node_content_fingerprint,
};
pub use wire_v2_delta::{apply_delta_snapshot_bin, encode_delta_snapshot_bin};
pub use wire_v2_net::{
    BODY_FLAG_HAS_REQ, BODY_FLAG_HAS_RESP, BODY_FLAG_REQ_DEFERRED, BODY_FLAG_RESP_DEFERRED,
    CHUNK_FLAG_FINAL, CHUNK_FLAG_RESPONSE, DIRTY_FORMAT_PNG, DIRTY_RECT_VERSION, DecodedNetEvent,
    DirtyRectPatch, HIST_FLAG_END, HIST_FLAG_RECORD, MAX_NET_BODY_BYTES, NET_FRAME_VERSION,
    NetBodyChunk, NetBodyReassembler, NetHistoryFrame, decode_dirty_rect_bin,
    decode_net_body_chunk_bin, decode_net_event_bin, decode_net_history_bin, encode_dirty_rect_bin,
    encode_net_event_bin,
};

use serde::{Deserialize, Serialize};

/// Wire protocol version negotiated via `Ping`/`Pong` handshake:
/// - `0`: legacy unversioned probe (v1 JSON)
/// - `1`: Wire v1 JSON + Zlib
/// - `2`: AUI Wire v2 multiplexed 12B binary + 72B `UiNodeFlat` Arena + `DeltaSnapshot`
pub const PROTOCOL_VERSION: u32 = 2;
pub const PROTOCOL_VERSION_V1: u32 = 1;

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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_snapshot_gen: Option<u64>,
    },
    GetNodeProperties {
        node_id: u64,
    },
    SetProperty {
        node_id: u64,
        key: String,
        value: PropertyValue,
        #[serde(default = "default_true")]
        await_frame: bool,
    },
    SetPropertyAndSync {
        node_id: u64,
        key: String,
        value: PropertyValue,
        #[serde(default = "default_true")]
        include_screenshot: bool,
        #[serde(default)]
        prefer_dirty_rect: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_snapshot_gen: Option<u64>,
    },
    GetDirtyScreenshot {
        node_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dirty_rect: Option<Rect>,
        #[serde(default = "default_true")]
        await_frame: bool,
    },
    FetchNetworkBody {
        request_id: u64,
    },
    ResetCircuitBreaker,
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
        node: Option<LegacyUiNode>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::{Cursor, Write};

    fn sample_input(id: u64, bounds: Rect) -> NodeBuildInput<'static> {
        NodeBuildInput {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.TextView",
            simple_name: "TextView",
            res_id_name: Some("view_item"),
            source_layout_res: Some("activity_main"),
            fragment_name: None,
            compose_source: None,
            text_preview: Some("Hello"),
            content_desc: None,
            transparent_bg: false,
            bounds,
            visible: true,
        }
    }

    #[test]
    fn ui_node_flat_is_exact_72_bytes_and_frame_roundtrips() {
        assert_eq!(std::mem::size_of::<UiNodeFlat>(), 72);

        let req = AgentRequest::SetProperty {
            node_id: 42,
            key: "text_size_sp".into(),
            value: PropertyValue::Float(18.5),
            await_frame: true,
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

        let mut bad = vec![FRAME_JSON, 0x00, 0x10, 0x00, 0x00, b'{'];
        let err = read_frame(&mut Cursor::new(&mut bad)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn hit_test_clips_to_parent_penetrates_empty_and_transparent_overlays() {
        let mut b = SnapshotBuilder::new("com.demo", 1, 1080, 2400, 3.0);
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
        let root = b.push_node(
            w,
            NO_IDX,
            0,
            sample_input(
                1,
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 2400,
                },
            ),
            vec![],
        );
        let btn = b.push_node(
            w,
            root,
            1,
            sample_input(
                10,
                Rect {
                    left: 0,
                    top: 0,
                    right: 200,
                    bottom: 100,
                },
            ),
            vec![],
        );
        b.finish_node(btn);

        let recycler = b.push_node(
            w,
            root,
            1,
            sample_input(
                20,
                Rect {
                    left: 0,
                    top: 120,
                    right: 1080,
                    bottom: 2400,
                },
            ),
            vec![],
        );
        let scrolled_off = b.push_node(
            w,
            recycler,
            2,
            sample_input(
                21,
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 150,
                },
            ),
            vec![],
        );
        b.finish_node(scrolled_off);
        b.finish_node(recycler);

        let overlay = b.push_node(
            w,
            root,
            1,
            sample_input(
                30,
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 2400,
                },
            ),
            vec![],
        );
        let mut hidden_in = sample_input(
            31,
            Rect {
                left: 400,
                top: 400,
                right: 600,
                bottom: 600,
            },
        );
        hidden_in.visible = false;
        let hidden = b.push_node(w, overlay, 2, hidden_in, vec![]);
        b.finish_node(hidden);
        b.finish_node(overlay);

        let mut glass_in = sample_input(
            99,
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
        );
        glass_in.text_preview = None;
        glass_in.transparent_bg = true;
        let glass = b.push_node(w, root, 1, glass_in, vec![]);
        b.finish_node(glass);
        b.finish_node(root);
        b.end_window(w);

        let snap = b.build();
        assert_eq!(snap.hit_test(50, 50), Some(10));
        assert_eq!(snap.hit_test(50, 130), Some(21));
        assert!(snap.is_descendant_of(20, 21));
        assert!(snap.is_descendant_of(20, 20));
        assert!(!snap.is_descendant_of(20, 10));
        assert!(!snap.is_descendant_of(10, 21));
        assert_eq!(snap.ancestor_ids(21), vec![20, 1]);
    }

    #[test]
    fn hit_test_prefers_top_window_and_o1_subtree_membership() {
        let mut b = SnapshotBuilder::new("com.demo.app", 1234, 1080, 2400, 3.0);
        let w0 = b.begin_window(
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
        let r0 = b.push_node(
            w0,
            NO_IDX,
            0,
            sample_input(
                1,
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 2400,
                },
            ),
            vec![],
        );
        let mut content_in = sample_input(
            2,
            Rect {
                left: 10,
                top: 10,
                right: 200,
                bottom: 200,
            },
        );
        content_in.res_id_name = Some("android:content");
        let c0 = b.push_node(w0, r0, 1, content_in, vec![]);
        let leaf = b.push_node(
            w0,
            c0,
            2,
            sample_input(
                4,
                Rect {
                    left: 15,
                    top: 15,
                    right: 50,
                    bottom: 50,
                },
            ),
            vec![],
        );
        b.finish_node(leaf);
        b.finish_node(c0);
        b.finish_node(r0);
        b.end_window(w0);

        let w1 = b.begin_window(
            2,
            WindowKind::PopupWindow,
            "CouponPopup",
            Rect {
                left: 50,
                top: 50,
                right: 300,
                bottom: 300,
            },
        );
        let r1 = b.push_node(
            w1,
            NO_IDX,
            0,
            sample_input(
                3,
                Rect {
                    left: 50,
                    top: 50,
                    right: 300,
                    bottom: 300,
                },
            ),
            vec![],
        );
        b.finish_node(r1);
        b.end_window(w1);

        let snap = b.build();
        assert_eq!(snap.android_content_id(0), Some(2));
        assert_eq!(snap.android_content_id(1), None);
        assert!(snap.is_descendant_of(2, 4));
        assert!(snap.is_descendant_of(2, 2));
        assert!(!snap.is_descendant_of(2, 1));
        assert!(!snap.is_descendant_of(2, 3));
        assert_eq!(snap.hit_test(100, 100), Some(3));
        assert_eq!(snap.hit_test(20, 20), Some(4));
        assert_eq!(snap.hit_test(500, 500), Some(1));
        assert_eq!(snap.hit_test_stack(100, 100), vec![3, 2, 1]);
        assert_eq!(snap.ancestor_ids(4), vec![2, 1]);
    }

    #[test]
    fn binary_snapshot_and_delta_roundtrip_and_v1_json_compat() {
        let mut b1 = SnapshotBuilder::new("com.demo.v2", 77, 1080, 2400, 3.0)
            .snapshot_gen(10)
            .dirty_node_ids(vec![2]);
        let w = b1.begin_window(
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
        let r = b1.push_node(
            w,
            NO_IDX,
            0,
            sample_input(
                1,
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 2400,
                },
            ),
            vec![],
        );
        let c1 = b1.push_node(
            w,
            r,
            1,
            sample_input(
                2,
                Rect {
                    left: 10,
                    top: 20,
                    right: 200,
                    bottom: 80,
                },
            ),
            vec![],
        );
        b1.finish_node(c1);
        let c2 = b1.push_node(
            w,
            r,
            1,
            sample_input(
                3,
                Rect {
                    left: 10,
                    top: 100,
                    right: 200,
                    bottom: 160,
                },
            ),
            vec![],
        );
        b1.finish_node(c2);
        b1.finish_node(r);
        b1.end_window(w);
        let s1 = b1.build();

        let bin = encode_snapshot_bin(&s1, true);
        let (decoded, has_shot) = decode_snapshot_bin(&bin).unwrap();
        assert!(has_shot);
        assert_eq!(decoded, s1);
        assert_eq!(decoded.snapshot_gen, 10);

        // Mutate node 3 text and add node 4 -> verify Delta applies identically
        let mut b2 = SnapshotBuilder::new("com.demo.v2", 77, 1080, 2400, 3.0)
            .snapshot_gen(11)
            .dirty_node_ids(vec![2]);
        let w = b2.begin_window(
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
        let r = b2.push_node(
            w,
            NO_IDX,
            0,
            sample_input(
                1,
                Rect {
                    left: 0,
                    top: 0,
                    right: 1080,
                    bottom: 2400,
                },
            ),
            vec![],
        );
        let c1 = b2.push_node(
            w,
            r,
            1,
            sample_input(
                2,
                Rect {
                    left: 10,
                    top: 20,
                    right: 200,
                    bottom: 80,
                },
            ),
            vec![],
        );
        b2.finish_node(c1);
        let mut mod3 = sample_input(
            3,
            Rect {
                left: 10,
                top: 100,
                right: 200,
                bottom: 160,
            },
        );
        mod3.text_preview = Some("Updated 🚀");
        let c2 = b2.push_node(w, r, 1, mod3, vec![]);
        let c4 = b2.push_node(
            w,
            c2,
            2,
            sample_input(
                4,
                Rect {
                    left: 20,
                    top: 110,
                    right: 80,
                    bottom: 150,
                },
            ),
            vec![],
        );
        b2.finish_node(c4);
        b2.finish_node(c2);
        b2.finish_node(r);
        b2.end_window(w);
        let s2 = b2.build();

        let delta = encode_delta_snapshot_bin(&s1, &s2, false);
        let (applied, has_shot2) = apply_delta_snapshot_bin(&s1, &delta).unwrap();
        assert!(!has_shot2);
        assert_eq!(applied, s2);
        assert_eq!(applied.snapshot_gen, 11);

        // V1 JSON serde roundtrip
        let json = serde_json::to_vec(&s2).unwrap();
        let from_v1: Snapshot = serde_json::from_slice(&json).unwrap();
        assert_eq!(from_v1, s2);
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
        assert_eq!(snapshot.package_name(), "com.example.contract");
        assert_eq!(snapshot.pid, 1234);
        assert_eq!(snapshot.dirty_node_ids, vec![7]);
        assert_eq!(snapshot.windows.len(), 1);
        let root = snapshot.window_root(&snapshot.windows[0]).unwrap();
        assert_eq!(root.node_id(), 7);
        assert_eq!(root.text_preview(), Some("你好 \"UI\"\n🚀"));
        assert_eq!(root.properties().len(), 3);
        assert_eq!(root.properties()[0].value, PropertyValue::Int(255));
        assert_eq!(
            root.properties()[1].value,
            PropertyValue::Color("#FF112233".into())
        );
        assert_eq!(
            root.properties()[2].value,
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
        assert_eq!(records[0].state, NetworkState::Completed);
        assert_eq!(records[0].request_headers_stage, RequestHeadersStage::Wire);
        assert_eq!(records[1].state, NetworkState::Failed);
        assert_eq!(records[1].request_headers_stage, RequestHeadersStage::Wire);
        assert_eq!(records[2].state, NetworkState::Failed);
        assert_eq!(
            records[2].request_headers_stage,
            RequestHeadersStage::Application
        );
    }

    #[test]
    fn pong_handshake_is_backward_compatible_and_set_property_and_sync_roundtrips() {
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

        let sync_req = AgentRequest::SetPropertyAndSync {
            node_id: 99,
            key: "alpha".into(),
            value: PropertyValue::Float(0.5),
            include_screenshot: true,
            prefer_dirty_rect: true,
            base_snapshot_gen: Some(42),
        };
        let mut req_buf = Vec::new();
        write_json_frame(&mut req_buf, &sync_req).unwrap();
        let decoded_req: AgentRequest = read_json_frame(&mut Cursor::new(req_buf)).unwrap();
        assert_eq!(decoded_req, sync_req);

        // Ping JSON carrying optional `"wire_v2": true` still deserializes to `AgentRequest::Ping`
        let ping_v2: AgentRequest =
            serde_json::from_slice(br#"{"cmd":"Ping","wire_v2":true}"#).unwrap();
        assert_eq!(ping_v2, AgentRequest::Ping);
    }

    #[test]
    fn rejects_over_64mb_frames_zlib_decompression_bomb_and_invalid_kinds() {
        let over_len = (MAX_FRAME_LEN as u32) + 1;
        let mut hdr = [0u8; 5];
        hdr[0] = FRAME_JSON;
        hdr[1..5].copy_from_slice(&over_len.to_be_bytes());
        let read_err = read_frame(&mut Cursor::new(&hdr)).unwrap_err();
        assert_eq!(read_err.kind(), std::io::ErrorKind::InvalidData);

        let oversized = vec![0u8; MAX_FRAME_LEN + 1];
        let mut sink = Vec::new();
        let write_err = write_frame(&mut sink, FRAME_JSON, &oversized).unwrap_err();
        assert_eq!(write_err.kind(), std::io::ErrorKind::InvalidInput);
        drop(oversized);

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        let zero_chunk = [0u8; 64 * 1024];
        for _ in 0..((MAX_FRAME_LEN / zero_chunk.len()) + 1) {
            enc.write_all(&zero_chunk).unwrap();
        }
        let bomb = enc.finish().unwrap();
        assert!(bomb.len() < 128 * 1024);
        let bomb_err = decode_json_payload::<AgentMessage>(FRAME_JSON_ZLIB, &bomb).unwrap_err();
        assert_eq!(bomb_err.kind(), std::io::ErrorKind::InvalidData);
        assert!(bomb_err.to_string().contains("exceeds 64MB limit"));

        assert!(decode_json_payload::<AgentMessage>(FRAME_JSON_ZLIB, b"bad").is_err());
        assert_eq!(
            decode_json_payload::<AgentMessage>(FRAME_PNG, b"{}")
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn java_frame_io_binary_interop_fixture_decodes_cleanly() {
        let bytes = if let Ok(path) = std::env::var("AUI_JAVA_FRAME_CONTRACT_BIN") {
            std::fs::read(&path).unwrap_or_else(|e| {
                panic!("failed to read AUI_JAVA_FRAME_CONTRACT_BIN={path}: {e}")
            })
        } else {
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
        let (k1, p1) = read_frame(&mut cursor).unwrap();
        assert_eq!(k1, FRAME_JSON);
        let m1: AgentMessage = decode_json_payload(k1, &p1).unwrap();
        assert!(matches!(
            m1,
            AgentMessage::Pong {
                probe_hash: Some(ref h),
                ..
            } if h == "feedface"
        ));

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

        let (k3, p3) = read_frame(&mut cursor).unwrap();
        assert_eq!(k3, FRAME_JSON);
        assert_eq!(p3.len(), 1500);

        let (k4, p4) = read_frame(&mut cursor).unwrap();
        assert_eq!(k4, FRAME_PNG);
        assert_eq!(p4, b"\x89PNG\r\n\x1a\n\x01\x02\x03\x04");
        assert_eq!(cursor.position() as usize, cursor.get_ref().len());
    }

    #[test]
    fn java_wire_v2_binary_contract_fixture_decodes_and_applies_delta() {
        let Ok(path) = std::env::var("AUI_JAVA_WIRE_V2_CONTRACT_BIN") else {
            // Standalone unit-test fallback when run outside check-project.sh
            let mut b =
                SnapshotBuilder::new("com.example.wirev2", 4321, 1080, 2400, 2.75).snapshot_gen(1);
            let w = b.begin_window(
                1,
                WindowKind::Activity,
                "Main",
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
                    node_id: 100,
                    kind: NodeKind::XmlView,
                    class_name: "android.widget.FrameLayout",
                    simple_name: "FrameLayout",
                    res_id_name: Some("android:content"),
                    source_layout_res: None,
                    fragment_name: None,
                    compose_source: None,
                    text_preview: Some("你好 🚀"),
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
            let base = b.build();
            let raw = encode_snapshot_bin(&base, true);
            let (dec, has_shot) = decode_snapshot_bin(&raw).unwrap();
            assert!(has_shot);
            assert_eq!(dec, base);
            return;
        };

        let bytes = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("failed to read AUI_JAVA_WIRE_V2_CONTRACT_BIN={path}: {e}"));
        let mut cur = Cursor::new(bytes);

        // 1. Java BinarySnapshotWriter full snapshot frame
        let (h1, p1) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h1.msg_type, MSG_SNAPSHOT_BIN);
        assert_eq!(h1.req_id, 101);
        assert_ne!(h1.flags & FLAG_HAS_FOLLOWUP, 0);
        let (base_snap, base_has_shot) = decode_snapshot_bin(&p1).unwrap();
        assert!(base_has_shot);
        assert_eq!(base_snap.package_name(), "com.example.wirev2");
        assert_eq!(base_snap.pid, 4321);
        assert_eq!(base_snap.snapshot_gen, 1);
        assert_eq!(base_snap.dirty_node_ids, vec![102]);
        assert_eq!(base_snap.nodes.len(), 6);
        assert_eq!(
            base_snap.get_node(102).unwrap().text_preview(),
            Some("你好 Wire v2 🚀")
        );
        assert_eq!(
            base_snap.get_node(104).unwrap().compose_source(),
            Some("ProfileScreen.kt:42")
        );
        assert_eq!(base_snap.android_content_node(0).unwrap().node_id(), 100);

        // 2. Java BinarySnapshotWriter DeltaSnapshot frame
        let (h2, p2) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h2.msg_type, MSG_DELTA_SNAPSHOT_BIN);
        assert_eq!(h2.req_id, 102);
        assert_ne!(h2.flags & FLAG_DELTA, 0);
        let (applied_snap, delta_has_shot) = apply_delta_snapshot_bin(&base_snap, &p2).unwrap();
        assert!(!delta_has_shot);

        // 3. Java expected full snapshot after mutation -> must equal apply_delta(base) 100%
        let (h3, p3) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h3.msg_type, MSG_SNAPSHOT_BIN);
        assert_eq!(h3.req_id, 103);
        let (expected_snap, _) = decode_snapshot_bin(&p3).unwrap();
        assert_eq!(
            applied_snap, expected_snap,
            "Java DeltaSnapshot applied in Rust must match full snapshot 100%"
        );
        assert_eq!(
            applied_snap.get_node(102).unwrap().text_preview(),
            Some("已热更 🎉")
        );
        assert!(applied_snap.get_node(103).is_none());
        assert_eq!(
            applied_snap.get_node(106).unwrap().text_preview(),
            Some("新增按钮")
        );
        assert_eq!(
            applied_snap.get_node(102).unwrap().properties()[0].value,
            PropertyValue::String("已热更 🎉".into())
        );

        // 4. Java MuxTransport 80 KiB 32 KiB-chunked Bulk interleaved by high-prio req_id=105
        let mut reasm = FragmentReassembler::new();
        let (mh1, mp1) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(mh1.msg_type, MSG_SCREENSHOT_BIN);
        assert_eq!(mp1.len(), MUX_BULK_CHUNK_SIZE);
        assert!(reasm.push(mh1, mp1).unwrap().is_none());

        let (mh2, mp2) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(mh2.msg_type, MSG_JSON_RESP);
        assert_eq!(mh2.req_id, 105);
        let hi_frame = reasm.push(mh2, mp2).unwrap().unwrap();
        let hi_msg: AgentMessage =
            decode_v2_json_payload(hi_frame.flags, &hi_frame.payload).unwrap();
        assert_eq!(
            hi_msg,
            AgentMessage::Pong {
                protocol_version: PROTOCOL_VERSION,
                probe_hash: None,
            }
        );

        let (mh3, mp3) = read_v2_frame(&mut cur).unwrap();
        assert!(reasm.push(mh3, mp3).unwrap().is_none());
        let (mh4, mp4) = read_v2_frame(&mut cur).unwrap();
        let bulk_frame = reasm.push(mh4, mp4).unwrap().unwrap();
        assert_eq!(bulk_frame.req_id, 104);
        assert_eq!(bulk_frame.payload.len(), 80 * 1024);
        for (i, &b) in bulk_frame.payload.iter().enumerate() {
            assert_eq!(b, ((i * 31 + 7) & 0xFF) as u8);
        }

        // 5. Java WireV2Codec 12-byte CancelReq frame
        let (hc, pc) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(hc.msg_type, MSG_CANCEL_REQ);
        assert_eq!(hc.req_id, 106);
        assert!(pc.is_empty());
        assert_eq!(cur.position() as usize, cur.get_ref().len());
    }

    #[test]
    fn java_wp13_net_and_dirty_rect_binary_contract_fixture_decodes_cleanly() {
        let Some(path) = std::env::var_os("AUI_JAVA_WP13_CONTRACT_BIN") else {
            return;
        };
        let bytes = std::fs::read(&path).expect("read Java WP-13 binary contract fixture");
        let mut cur = Cursor::new(bytes);

        // 1. MSG_NET_EVENT_BIN with raw unescaped UTF-8 ASCII + CJK bodies
        let (h1, p1) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h1.msg_type, MSG_NET_EVENT_BIN);
        let ev = decode_net_event_bin(&p1).unwrap();
        assert_eq!(ev.record.request_id, 701);
        assert_eq!(ev.record.method, "POST");
        assert_eq!(ev.record.url, "https://api.example.com/v2/wp13");
        assert_eq!(
            ev.record.request_body.as_deref(),
            Some(r#"{"k":"请求\"引号\"中文"}"#)
        );
        assert_eq!(
            ev.record.response_body.as_deref(),
            Some(r#"{"ok":true,"note":"载荷分离零转义\n换行"}"#)
        );
        // Raw UTF-8 bytes exist verbatim in wire frame without JSON-in-JSON double escaping
        let verbatim = r#"{"ok":true,"note":"载荷分离零转义\n换行"}"#.as_bytes();
        assert!(
            p1.windows(verbatim.len()).any(|w| w == verbatim),
            "Java MSG_NET_EVENT_BIN must transmit raw UTF-8 body bytes verbatim"
        );

        // 2 & 3. Streamed MSG_NET_HISTORY_BIN (record + end marker)
        let (h2, p2) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h2.msg_type, MSG_NET_HISTORY_BIN);
        assert_ne!(h2.flags & FLAG_HAS_FOLLOWUP, 0);
        match decode_net_history_bin(&p2).unwrap() {
            NetHistoryFrame::Record(rec) => assert_eq!(rec.record.request_id, 701),
            other => panic!("expected NetHistoryFrame::Record, got {other:?}"),
        }
        let (h3, p3) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h3.msg_type, MSG_NET_HISTORY_BIN);
        assert_eq!(h3.flags & FLAG_HAS_FOLLOWUP, 0);
        assert_eq!(
            decode_net_history_bin(&p3).unwrap(),
            NetHistoryFrame::End {
                capturing: true,
                hooked_okhttp_count: 3,
                record_count: 1,
            }
        );

        // 4 & 5. MSG_NET_BODY_CHUNK_BIN reassembly across 2 chunks
        let mut reasm = NetBodyReassembler::new();
        let (h4, p4) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h4.msg_type, MSG_NET_BODY_CHUNK_BIN);
        assert!(
            reasm
                .push(decode_net_body_chunk_bin(&p4).unwrap())
                .unwrap()
                .is_none()
        );
        let (h5, p5) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h5.msg_type, MSG_NET_BODY_CHUNK_BIN);
        let (rid, is_resp, body) = reasm
            .push(decode_net_body_chunk_bin(&p5).unwrap())
            .unwrap()
            .expect("final chunk completes body");
        assert_eq!(rid, 702);
        assert!(is_resp);
        assert_eq!(
            body.as_ref(),
            r#"{"part1":"上半段","part2":"下半段-中文OK"}"#
        );

        // 6. MSG_SCREENSHOT_DIRTY_BIN lossless PNG patch
        let (h6, p6) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h6.msg_type, MSG_SCREENSHOT_DIRTY_BIN);
        let patch = decode_dirty_rect_bin(&p6).unwrap();
        assert_eq!(patch.format, DIRTY_FORMAT_PNG);
        assert_eq!((patch.full_width, patch.full_height), (864, 1920));
        assert_eq!(
            (patch.x, patch.y, patch.width, patch.height),
            (40, 80, 120, 60)
        );
        assert!(patch.data.starts_with(b"\x89PNG\r\n\x1a\n"));

        // 7. MSG_FRAME_UNCHANGED 0-byte static frame skip
        let (h7, p7) = read_v2_frame(&mut cur).unwrap();
        assert_eq!(h7.msg_type, MSG_FRAME_UNCHANGED);
        assert!(p7.is_empty());
        assert_eq!(cur.position() as usize, cur.get_ref().len());
    }

    #[test]
    fn ascii_case_insensitive_search_handles_edges() {
        assert!(contains_ignore_ascii_case("MaterialTextView", "textview"));
        assert!(contains_ignore_ascii_case(
            "https://API.Example.com/V1/Item",
            "api.example"
        ));
        assert!(!contains_ignore_ascii_case("TextView", "imageview"));
        assert!(contains_ignore_ascii_case("abc", ""));
        assert!(!contains_ignore_ascii_case("ab", "abc"));
    }
}
