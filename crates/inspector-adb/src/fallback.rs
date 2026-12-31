use crate::adb_client;
use crate::discovery::run_adb_timeout;
use inspector_protocol::{
    NO_IDX, NodeBuildInput, NodeKind, PropertyGroup, PropertyItem, PropertyValue, Rect, Snapshot,
    SnapshotBuilder, WindowKind, decompress_gzip_bounded, encode_rgba_to_png,
};
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

pub(crate) const READONLY_REASON: &str =
    "纯 ADB 只读降级模式（非 Debug 包或系统限制 attach-agent）";

const MAX_RAW_SCREENCAP_BYTES: usize = 64 * 1024 * 1024;

fn density_cache() -> &'static Mutex<HashMap<String, f32>> {
    static CACHE: OnceLock<Mutex<HashMap<String, f32>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn capture_screencap_png(serial: &str) -> io::Result<Vec<u8>> {
    adb_client::device_exec_out(serial, "screencap -p", Duration::from_secs(12)).or_else(|_| {
        run_adb_timeout(
            &["-s", serial, "exec-out", "screencap", "-p"],
            Duration::from_secs(12),
        )
    })
}

/// Decodes raw Android `screencap` output (`12B` or `16B` LE header + RGBA_8888 pixels) into a
/// standard PNG buffer. Used after `screencap | gzip -1` to avoid ~940ms on-device PNG encoding.
pub(crate) fn decode_raw_screencap_to_png(raw: &[u8]) -> io::Result<Vec<u8>> {
    if raw.len() < 16 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "raw screencap buffer shorter than header",
        ));
    }
    let width = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    let height = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
    let format = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
    // Android PIXEL_FORMAT_RGBA_8888 == 1
    if width == 0 || height == 0 || width > 8192 || height > 8192 || format != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported raw screencap header: {width}x{height} fmt={format}"),
        ));
    }
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "screencap size overflow"))?;
    let header_len = if raw.len() == pixel_bytes + 16 {
        16
    } else if raw.len() == pixel_bytes + 12 {
        12
    } else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "raw screencap length mismatch: got {} bytes for {width}x{height}",
                raw.len()
            ),
        ));
    };
    encode_rgba_to_png(width, height, &raw[header_len..header_len + pixel_bytes])
}

/// Fast screencap fallback used when `VirtualDisplay` is denied or outputs black frames:
/// prefers `screencap | gzip -1` (~250ms vs ~980ms for `screencap -p`) and transparently falls
/// back to `capture_screencap_png` if gzip or raw header decoding fails.
pub fn capture_screencap_fast(serial: &str) -> io::Result<Vec<u8>> {
    if let Ok(gz) =
        adb_client::device_exec_out(serial, "screencap | gzip -1", Duration::from_secs(10))
        && gz.starts_with(&[0x1F, 0x8B])
        && let Ok(raw) = decompress_gzip_bounded(&gz, MAX_RAW_SCREENCAP_BYTES)
        && let Ok(png) = decode_raw_screencap_to_png(&raw)
    {
        return Ok(png);
    }
    capture_screencap_png(serial)
}

pub fn capture_fallback_snapshot(
    serial: &str,
    package_name: &str,
    pid: u32,
) -> io::Result<(Snapshot, Vec<u8>)> {
    // Capture screenshot and uiautomator XML in parallel to halve latency and reduce skew
    let serial_shot = serial.to_string();
    let shot_handle = thread::spawn(move || capture_screencap_png(&serial_shot));
    let serial_density = serial.to_string();
    let density_handle = thread::spawn(move || query_device_density(&serial_density));

    let unique_tmp = format!("/data/local/tmp/_aui_u_{}_{pid}.xml", std::process::id());
    let cmds = [
        format!(
            "uiautomator dump --compressed {unique_tmp} 2>&1 && cat {unique_tmp}; rm -f {unique_tmp}"
        ),
        format!("uiautomator dump {unique_tmp} 2>&1 && cat {unique_tmp}; rm -f {unique_tmp}"),
    ];

    let mut dump_xml: Option<String> = None;
    let mut last_dump_err = String::new();
    for cmd in &cmds {
        match adb_client::device_shell(serial, cmd, Duration::from_secs(12)) {
            Ok(raw_bytes) => {
                let raw_text = String::from_utf8_lossy(&raw_bytes);
                if let Some(xml_clean) = extract_xml_slice(&raw_text) {
                    dump_xml = Some(xml_clean.to_string());
                    break;
                }
                let trimmed = raw_text.trim();
                if !trimmed.is_empty() {
                    last_dump_err = trimmed.lines().next().unwrap_or(trimmed).to_string();
                    if last_dump_err
                        .to_ascii_lowercase()
                        .contains("could not get idle state")
                    {
                        break;
                    }
                }
            }
            Err(e) => {
                last_dump_err = e.to_string();
                let _ = adb_client::device_shell(
                    serial,
                    &format!("rm -f {unique_tmp}"),
                    Duration::from_secs(2),
                );
            }
        }
    }

    let density = density_handle.join().ok().flatten().unwrap_or(3.0);
    // Tolerate screencap failures (e.g. FLAG_SECURE) so the uiautomator tree remains inspectable
    let raw_png = shot_handle
        .join()
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    let valid_png = parse_png_dimensions(&raw_png);
    let (screen_w, screen_h) = valid_png.unwrap_or((1080, 2400));
    let png = if valid_png.is_some() {
        raw_png
    } else {
        Vec::new()
    };

    if let Some(xml_clean) = dump_xml
        && let Ok(mut snapshot) =
            parse_uiautomator_xml(&xml_clean, package_name, pid, screen_w, screen_h)
        && !snapshot.windows.is_empty()
    {
        snapshot.density = density;
        return Ok((snapshot, png));
    }

    let detail = if !last_dump_err.is_empty() {
        format!("uiautomator 获取层级失败: {last_dump_err}")
    } else if png.is_empty() {
        "当前页面可能开启了 FLAG_SECURE 禁止截屏，且 uiautomator 未返回有效层级".to_string()
    } else {
        "前台页面持续动画或无障碍服务冲突导致 uiautomator 未返回静止树，已展示实时截屏".to_string()
    };

    let bounds = Rect {
        left: 0,
        top: 0,
        right: screen_w,
        bottom: screen_h,
    };
    let mut b =
        SnapshotBuilder::new(package_name, pid, screen_w, screen_h, density).read_only_mode(true);
    let w = b.begin_window(1, WindowKind::Activity, package_name, bounds);
    let r = b.push_node(
        w,
        NO_IDX,
        0,
        NodeBuildInput {
            node_id: 1,
            kind: NodeKind::XmlView,
            class_name: "android.view.View",
            simple_name: "ScreenRoot (只读降级)",
            res_id_name: None,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: Some(&detail),
            content_desc: None,
            transparent_bg: false,
            bounds,
            visible: true,
        },
        vec![ro_prop(
            "fallback_note",
            "降级说明",
            PropertyGroup::Identity,
            PropertyValue::String(detail.clone()),
        )],
    );
    b.finish_node(r);
    b.end_window(w);
    Ok((b.build(), png))
}

fn extract_xml_slice(raw: &str) -> Option<&str> {
    let start = raw.find("<?xml").or_else(|| raw.find("<hierarchy"))?;
    let end = raw.rfind("</hierarchy>")? + "</hierarchy>".len();
    if start < end {
        Some(&raw[start..end])
    } else {
        None
    }
}

/// Strips illegal XML 1.0 control chars (`< 0x20` except `\t`, `\n`, `\r`) that break roxmltree.
fn sanitize_xml_control_chars(xml: &str) -> std::borrow::Cow<'_, str> {
    if xml
        .bytes()
        .all(|b| b >= 0x20 || matches!(b, b'\t' | b'\n' | b'\r'))
    {
        return std::borrow::Cow::Borrowed(xml);
    }
    let cleaned: String = xml
        .chars()
        .filter(|&c| c >= '\u{20}' || matches!(c, '\t' | '\n' | '\r'))
        .collect();
    std::borrow::Cow::Owned(cleaned)
}

pub fn parse_uiautomator_xml(
    xml: &str,
    package_name: &str,
    pid: u32,
    screen_w: i32,
    screen_h: i32,
) -> io::Result<Snapshot> {
    let sanitized = sanitize_xml_control_chars(xml);
    let doc = roxmltree::Document::parse(&sanitized)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;

    let mut next_id: u64 = 1;
    let mut builder =
        SnapshotBuilder::new(package_name, pid, screen_w, screen_h, 3.0).read_only_mode(true);
    let root_elem = doc.root_element();

    for child in root_elem.children().filter(|n| n.is_element()) {
        let win_id = next_id;
        let bounds = child
            .attribute("bounds")
            .and_then(parse_bounds)
            .unwrap_or_default();
        let title = child
            .attribute("package")
            .filter(|s| !s.is_empty())
            .unwrap_or(package_name);
        let w = builder.begin_window(win_id, WindowKind::Activity, title, bounds);
        push_xml_node(&mut builder, w, NO_IDX, 0, child, &mut next_id);
        builder.end_window(w);
    }

    Ok(builder.build())
}

fn push_xml_node(
    builder: &mut SnapshotBuilder,
    win_idx: usize,
    parent_idx: u32,
    depth: u16,
    elem: roxmltree::Node<'_, '_>,
    next_id: &mut u64,
) {
    let id = *next_id;
    *next_id += 1;

    let class_name = elem.attribute("class").unwrap_or("android.view.View");
    let simple_name = class_name.rsplit('.').next().unwrap_or(class_name);

    let res_id_name = elem
        .attribute("resource-id")
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit('/').next().unwrap_or(s));

    let text = elem
        .attribute("text")
        .filter(|s| !s.is_empty())
        .or_else(|| elem.attribute("content-desc").filter(|s| !s.is_empty()));

    let bounds = elem
        .attribute("bounds")
        .and_then(parse_bounds)
        .unwrap_or_default();

    let visible = elem.attribute("visible-to-user").unwrap_or("true") != "false";

    let content_desc = elem.attribute("content-desc").filter(|s| !s.is_empty());
    let package = elem.attribute("package").filter(|s| !s.is_empty());

    let mut state_flags = Vec::new();
    if elem.attribute("clickable") == Some("true") {
        state_flags.push("clickable");
    }
    if elem.attribute("long-clickable") == Some("true") {
        state_flags.push("longClick");
    }
    if elem.attribute("enabled") == Some("false") {
        state_flags.push("disabled");
    }
    if elem.attribute("selected") == Some("true") {
        state_flags.push("selected");
    }
    if elem.attribute("focusable") == Some("true") {
        state_flags.push("focusable");
    }
    if elem.attribute("checked") == Some("true") {
        state_flags.push("checked");
    }

    let mut properties = Vec::new();
    if !state_flags.is_empty() {
        properties.push(ro_prop(
            "interaction_state",
            "State",
            PropertyGroup::Identity,
            PropertyValue::String(state_flags.join(" ")),
        ));
    }
    if let Some(desc) = content_desc {
        properties.push(ro_prop(
            "content_desc",
            "ContentDesc",
            PropertyGroup::Identity,
            PropertyValue::String(desc.to_string()),
        ));
    }
    if let Some(pkg) = package {
        properties.push(ro_prop(
            "package",
            "Package",
            PropertyGroup::Identity,
            PropertyValue::String(pkg.to_string()),
        ));
    }
    properties.push(ro_prop(
        "width",
        "Width (px)",
        PropertyGroup::Layout,
        PropertyValue::Int(bounds.width() as i64),
    ));
    properties.push(ro_prop(
        "height",
        "Height (px)",
        PropertyGroup::Layout,
        PropertyValue::Int(bounds.height() as i64),
    ));
    if let Some(t) = text {
        properties.push(ro_prop(
            "text",
            "Text",
            PropertyGroup::Typography,
            PropertyValue::String(t.to_string()),
        ));
    }

    let idx = builder.push_node(
        win_idx,
        parent_idx,
        depth,
        NodeBuildInput {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name,
            simple_name,
            res_id_name,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: text,
            content_desc,
            transparent_bg: false,
            bounds,
            visible,
        },
        properties,
    );

    for child in elem.children().filter(|n| n.is_element()) {
        push_xml_node(
            builder,
            win_idx,
            idx,
            depth.saturating_add(1),
            child,
            next_id,
        );
    }
    builder.finish_node(idx);
}

pub(crate) fn ro_prop(
    key: &str,
    label: &str,
    group: PropertyGroup,
    value: PropertyValue,
) -> PropertyItem {
    PropertyItem {
        key: key.to_string(),
        label: label.to_string(),
        group,
        value,
        editable: false,
        readonly_reason: Some(READONLY_REASON.to_string()),
    }
}

/// Parses `[left,top][right,bottom]` format emitted by `uiautomator`.
pub fn parse_bounds(raw: &str) -> Option<Rect> {
    let s = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    let (lt, rb) = s.split_once("][")?;
    let (l, t) = lt.split_once(',')?;
    let (r, b) = rb.split_once(',')?;
    Some(Rect {
        left: l.parse().ok()?,
        top: t.parse().ok()?,
        right: r.parse().ok()?,
        bottom: b.parse().ok()?,
    })
}

fn query_device_density(serial: &str) -> Option<f32> {
    if let Ok(guard) = density_cache().lock()
        && let Some(&cached) = guard.get(serial)
    {
        return Some(cached);
    }
    let out = adb_client::device_shell_text(serial, "wm density", Duration::from_secs(3)).ok()?;
    let dpi = out
        .lines()
        .find_map(|line| line.strip_prefix("Override density:"))
        .or_else(|| {
            out.lines()
                .find_map(|line| line.strip_prefix("Physical density:"))
        })
        .and_then(|s| s.trim().parse::<f32>().ok())?;
    if dpi > 0.0 {
        let density = dpi / 160.0;
        if let Ok(mut guard) = density_cache().lock() {
            guard.insert(serial.to_string(), density);
        }
        Some(density)
    } else {
        None
    }
}

fn parse_png_dimensions(png: &[u8]) -> Option<(i32, i32)> {
    if png.len() < 24 || &png[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]) as i32;
    let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]) as i32;
    if w > 0 && h > 0 { Some((w, h)) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uiautomator_hierarchy_and_strips_illegal_control_chars() {
        let sample = "UI hierchary dumped to: /tmp/x.xml\n<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>\n<hierarchy rotation=\"0\">\n  <node index=\"0\" text=\"\" resource-id=\"\" class=\"android.widget.FrameLayout\" package=\"com.demo.app\" bounds=\"[0,0][1080,2400]\">\n    <node index=\"0\" text=\"Buy\x07 Now\" resource-id=\"com.demo.app:id/btn_buy\" class=\"android.widget.Button\" package=\"com.demo.app\" bounds=\"[40,200][440,320]\" />\n  </node>\n</hierarchy>";

        let xml = extract_xml_slice(sample).unwrap();
        let snap = parse_uiautomator_xml(xml, "com.demo.app", 99, 1080, 2400).unwrap();
        assert!(snap.read_only_mode);
        assert_eq!(snap.windows.len(), 1);
        let root = snap.window_root(&snap.windows[0]).unwrap();
        let btn = root.children().next().unwrap();
        assert_eq!(btn.res_id_name(), Some("btn_buy"));
        assert_eq!(btn.text_preview(), Some("Buy Now"));
        assert_eq!(btn.bounds().width(), 400);
        assert_eq!(btn.bounds().height(), 120);
        assert!(btn.properties().iter().all(|p| !p.editable));
    }

    #[test]
    fn rejects_malformed_xml_and_handles_bounds_and_escaped_attributes() {
        assert_eq!(extract_xml_slice(""), None);
        assert_eq!(extract_xml_slice("ERROR: could not get idle state"), None);
        assert_eq!(extract_xml_slice("<hierarchy><node/>"), None);
        assert_eq!(extract_xml_slice("</hierarchy><hierarchy>"), None);

        let err = parse_uiautomator_xml(
            "<hierarchy><node bounds=\"[0,0][10,10]\"></hierarchy>",
            "p",
            1,
            1080,
            2400,
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        assert_eq!(
            parse_bounds(" [-10,-20][100,200] "),
            Some(Rect {
                left: -10,
                top: -20,
                right: 100,
                bottom: 200
            })
        );
        let reversed = parse_bounds("[500,600][100,200]").unwrap();
        assert_eq!(reversed.width(), 0);
        assert_eq!(reversed.height(), 0);
        for bad in [
            "",
            "[0,0][100]",
            "[0,0](100,100)",
            "(0,0][100,100)",
            "[0,0][100,100)",
            "0,0][100,100",
            "[999999999999,0][10,10]",
            "[a,0][10,10]",
            "0,0,10,10",
        ] {
            assert_eq!(parse_bounds(bad), None, "expected None for bounds {bad:?}");
        }

        let xml = concat!(
            "<hierarchy rotation=\"0\">",
            "<node class=\"android.widget.LinearLayout\" package=\"\" bounds=\"[0,0][1080,2400]\">",
            "<node text=\"A &amp; B &lt;3&gt; &quot;ok&quot; &#39;hi&#39;\" resource-id=\"com.demo:id/lbl\" class=\"android.widget.TextView\" bounds=\"[10,20][210,70]\" />",
            "<node text=\"\" content-desc=\"Close &amp; Back\" visible-to-user=\"false\" bounds=\"invalid\" />",
            "</node>",
            "</hierarchy>"
        );
        let snap = parse_uiautomator_xml(xml, "com.fallback.pkg", 7, 1080, 2400).unwrap();
        assert_eq!(snap.windows.len(), 1);
        assert_eq!(snap.window_title(&snap.windows[0]), "com.fallback.pkg");
        let root = snap.window_root(&snap.windows[0]).unwrap();
        let mut children = root.children();
        let lbl = children.next().unwrap();
        assert_eq!(lbl.text_preview(), Some("A & B <3> \"ok\" 'hi'"));
        assert_eq!(lbl.res_id_name(), Some("lbl"));
        assert!(lbl.visible());

        let hidden = children.next().unwrap();
        assert_eq!(hidden.class_name(), "android.view.View");
        assert_eq!(hidden.text_preview(), Some("Close & Back"));
        assert_eq!(hidden.content_desc(), Some("Close & Back"));
        assert!(!hidden.visible());
        assert_eq!(hidden.bounds(), Rect::default());
    }

    #[test]
    fn handles_empty_multi_window_deep_hierarchies_and_png_headers() {
        let empty = parse_uiautomator_xml("<hierarchy/>", "com.demo", 1, 1080, 2400).unwrap();
        assert!(empty.windows.is_empty());

        let mut deep =
            String::from("<hierarchy><node package=\"com.a\" bounds=\"[0,0][100,100]\"/>");
        for _ in 0..50 {
            deep.push_str("<node package=\"com.b\" bounds=\"[0,0][100,100]\">");
        }
        for _ in 0..50 {
            deep.push_str("</node>");
        }
        deep.push_str("</hierarchy>");
        let snap = parse_uiautomator_xml(&deep, "com.demo", 2, 1080, 2400).unwrap();
        assert_eq!(snap.windows.len(), 2);
        assert_eq!(snap.window_title(&snap.windows[0]), "com.a");
        assert_eq!(snap.window_title(&snap.windows[1]), "com.b");
        let mut cur = snap.window_root(&snap.windows[1]).unwrap();
        let mut depth = 1usize;
        while let Some(child) = cur.children().next() {
            assert_eq!(child.node_id(), cur.node_id() + 1);
            cur = child;
            depth += 1;
        }
        assert_eq!(depth, 50);

        let mut valid_png = Vec::from(&b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR"[..]);
        valid_png.extend_from_slice(&1080u32.to_be_bytes());
        valid_png.extend_from_slice(&2400u32.to_be_bytes());
        assert_eq!(parse_png_dimensions(&valid_png), Some((1080, 2400)));
        assert_eq!(parse_png_dimensions(&valid_png[..20]), None);
        assert_eq!(parse_png_dimensions(b"not a png header at all!!"), None);

        let zero_png = [
            &b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR"[..],
            &0u32.to_be_bytes()[..],
            &2400u32.to_be_bytes()[..],
        ]
        .concat();
        assert_eq!(parse_png_dimensions(&zero_png), None);
    }

    #[test]
    fn extracts_interaction_state_content_desc_and_package_from_uiautomator_xml() {
        let xml = concat!(
            "<hierarchy rotation=\"0\">",
            "<node class=\"android.widget.FrameLayout\" package=\"com.demo.release\" bounds=\"[0,0][1080,2400]\">",
            "<node class=\"android.widget.CheckBox\" package=\"com.demo.release\" text=\"Accept\" ",
            "content-desc=\"Terms checkbox\" clickable=\"true\" long-clickable=\"true\" ",
            "enabled=\"false\" selected=\"true\" focusable=\"true\" checked=\"true\" ",
            "bounds=\"[20,40][220,120]\" />",
            "</node>",
            "</hierarchy>"
        );
        let snap = parse_uiautomator_xml(xml, "com.demo.release", 55, 1080, 2400).unwrap();
        assert!(!snap.truncated);
        let root = snap.window_root(&snap.windows[0]).unwrap();
        let cb = root.children().next().unwrap();
        let prop_val = |key: &str| {
            cb.properties()
                .iter()
                .find(|p| p.key == key)
                .map(|p| p.value.display_text())
        };
        assert_eq!(
            prop_val("interaction_state").as_deref(),
            Some("clickable longClick disabled selected focusable checked")
        );
        assert_eq!(prop_val("content_desc").as_deref(), Some("Terms checkbox"));
        assert_eq!(prop_val("package").as_deref(), Some("com.demo.release"));
        assert!(cb.properties().iter().all(|p| !p.editable));
    }

    #[test]
    fn decodes_raw_screencap_12b_and_16b_headers_into_valid_png_and_rejects_corrupt_inputs() {
        // 16-byte API 28+ raw screencap header (2x2 RGBA_8888)
        let mut raw16 = Vec::new();
        raw16.extend_from_slice(&2u32.to_le_bytes());
        raw16.extend_from_slice(&2u32.to_le_bytes());
        raw16.extend_from_slice(&1u32.to_le_bytes()); // RGBA_8888
        raw16.extend_from_slice(&1u32.to_le_bytes()); // sRGB colorspace
        raw16.extend_from_slice(&[
            0xFF, 0x00, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x11, 0x22,
            0x33, 0xFF,
        ]);
        let png16 = decode_raw_screencap_to_png(&raw16).unwrap();
        assert_eq!(parse_png_dimensions(&png16), Some((2, 2)));

        // 12-byte pre-API 28 raw screencap header (2x2 RGBA_8888)
        let mut raw12 = Vec::new();
        raw12.extend_from_slice(&2u32.to_le_bytes());
        raw12.extend_from_slice(&2u32.to_le_bytes());
        raw12.extend_from_slice(&1u32.to_le_bytes());
        raw12.extend_from_slice(&raw16[16..]);
        let png12 = decode_raw_screencap_to_png(&raw12).unwrap();
        assert_eq!(parse_png_dimensions(&png12), Some((2, 2)));
        assert_eq!(png16, png12);

        // Reject unsupported format (RGBX / RGB565) and truncated buffer
        let mut bad_fmt = raw16.clone();
        bad_fmt[8..12].copy_from_slice(&4u32.to_le_bytes());
        assert!(decode_raw_screencap_to_png(&bad_fmt).is_err());
        assert!(decode_raw_screencap_to_png(&raw16[..20]).is_err());
    }
}
