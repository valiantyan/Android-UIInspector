use crate::adb_client;
use crate::discovery::run_adb_timeout;
use inspector_protocol::{
    NodeKind, PropertyGroup, PropertyItem, PropertyValue, Rect, Snapshot, UiNode, WindowKind,
    WindowNode,
};
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

const READONLY_REASON: &str = "纯 ADB 只读降级模式（非 Debug 包或系统限制 attach-agent）";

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
    let root = UiNode {
        node_id: 1,
        kind: NodeKind::XmlView,
        class_name: "android.view.View".into(),
        simple_name: "ScreenRoot (只读降级)".into(),
        res_id_name: None,
        source_layout_res: None,
        fragment_name: None,
        compose_source: None,
        text_preview: Some(detail.clone()),
        content_desc: None,
        transparent_bg: false,
        bounds,
        visible: true,
        properties: vec![ro_prop(
            "fallback_note",
            "降级说明",
            PropertyGroup::Identity,
            PropertyValue::String(detail),
        )],
        children: Vec::new(),
    };
    Ok((
        Snapshot {
            package_name: package_name.to_string(),
            pid,
            screen_width: screen_w,
            screen_height: screen_h,
            density,
            read_only_mode: true,
            dirty_node_ids: Vec::new(),
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: package_name.to_string(),
                bounds,
                root,
            }],
        },
        png,
    ))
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
    let mut windows = Vec::new();
    let root_elem = doc.root_element();

    for child in root_elem.children().filter(|n| n.is_element()) {
        let root_node = convert_node(child, &mut next_id);
        let title = child
            .attribute("package")
            .filter(|s| !s.is_empty())
            .unwrap_or(package_name)
            .to_string();
        windows.push(WindowNode {
            window_id: root_node.node_id,
            kind: WindowKind::Activity,
            title,
            bounds: root_node.bounds,
            root: root_node,
        });
    }

    Ok(Snapshot {
        package_name: package_name.to_string(),
        pid,
        screen_width: screen_w,
        screen_height: screen_h,
        density: 3.0,
        read_only_mode: true,
        dirty_node_ids: Vec::new(),
        windows,
    })
}

fn convert_node(elem: roxmltree::Node<'_, '_>, next_id: &mut u64) -> UiNode {
    let id = *next_id;
    *next_id += 1;

    let class_name = elem
        .attribute("class")
        .unwrap_or("android.view.View")
        .to_string();
    let simple_name = class_name
        .rsplit('.')
        .next()
        .unwrap_or(&class_name)
        .to_string();

    let res_id_name = elem
        .attribute("resource-id")
        .filter(|s| !s.is_empty())
        .map(|s| s.rsplit('/').next().unwrap_or(s).to_string());

    let text = elem
        .attribute("text")
        .filter(|s| !s.is_empty())
        .or_else(|| elem.attribute("content-desc").filter(|s| !s.is_empty()))
        .map(ToString::to_string);

    let bounds = elem
        .attribute("bounds")
        .and_then(parse_bounds)
        .unwrap_or_default();

    let visible = elem.attribute("visible-to-user").unwrap_or("true") != "false";

    let mut properties = Vec::new();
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
    if let Some(ref t) = text {
        properties.push(ro_prop(
            "text",
            "Text",
            PropertyGroup::Typography,
            PropertyValue::String(t.clone()),
        ));
    }

    let children = elem
        .children()
        .filter(|n| n.is_element())
        .map(|c| convert_node(c, next_id))
        .collect();

    UiNode {
        node_id: id,
        kind: NodeKind::XmlView,
        class_name,
        simple_name,
        res_id_name,
        source_layout_res: None,
        fragment_name: None,
        compose_source: None,
        text_preview: text,
        content_desc: elem
            .attribute("content-desc")
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        transparent_bg: false,
        bounds,
        visible,
        properties,
        children,
    }
}

fn ro_prop(key: &str, label: &str, group: PropertyGroup, value: PropertyValue) -> PropertyItem {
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
        let btn = &snap.windows[0].root.children[0];
        assert_eq!(btn.res_id_name.as_deref(), Some("btn_buy"));
        assert_eq!(btn.text_preview.as_deref(), Some("Buy Now"));
        assert_eq!(btn.bounds.width(), 400);
        assert_eq!(btn.bounds.height(), 120);
        assert!(btn.properties.iter().all(|p| !p.editable));
    }
}
