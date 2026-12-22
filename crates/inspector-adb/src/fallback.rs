use crate::discovery::run_adb;
use inspector_protocol::{
    NodeKind, PropertyGroup, PropertyItem, PropertyValue, Rect, Snapshot, UiNode, WindowKind,
    WindowNode,
};
use std::io;

const READONLY_REASON: &str = "纯 ADB 只读降级模式（非 Debug 包或系统限制 attach-agent）";

pub fn capture_screencap_png(serial: &str) -> io::Result<Vec<u8>> {
    run_adb(&["-s", serial, "exec-out", "screencap", "-p"])
}

pub fn capture_fallback_snapshot(
    serial: &str,
    package_name: &str,
    pid: u32,
) -> io::Result<(Snapshot, Vec<u8>)> {
    let png = capture_screencap_png(serial)?;
    let (screen_w, screen_h) = parse_png_dimensions(&png).unwrap_or((1080, 2400));

    // Try `--compressed` first, retry plain dump once (handles transient idle-state timeouts on animated UIs)
    let cmds = [
        "uiautomator dump --compressed /data/local/tmp/_aui_u.xml >/dev/null 2>&1 && cat /data/local/tmp/_aui_u.xml; rm -f /data/local/tmp/_aui_u.xml",
        "uiautomator dump /data/local/tmp/_aui_u.xml >/dev/null 2>&1 && cat /data/local/tmp/_aui_u.xml; rm -f /data/local/tmp/_aui_u.xml",
    ];
    for cmd in cmds {
        if let Ok(raw_xml) = run_adb(&["-s", serial, "shell", cmd]) {
            let xml_str = String::from_utf8_lossy(&raw_xml);
            if let Some(xml_clean) = extract_xml_slice(&xml_str)
                && let Ok(snapshot) =
                    parse_uiautomator_xml(xml_clean, package_name, pid, screen_w, screen_h)
            {
                return Ok((snapshot, png));
            }
        }
    }

    // Screen-only graceful fallback when foreground app animates continuously and blocks uiautomator idle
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
        simple_name: "ScreenRoot (uiautomator 动画繁忙降级)".into(),
        res_id_name: None,
        source_layout_res: None,
        fragment_name: None,
        compose_source: None,
        text_preview: Some("前台页面持续动画导致 uiautomator 未返回静止树，已展示实时截屏".into()),
        bounds,
        visible: true,
        properties: vec![ro_prop(
            "class_name",
            "Note",
            PropertyGroup::Identity,
            PropertyValue::String("请切换到 Debug 包使用零配置探针，或在静止画面下刷新".into()),
        )],
        children: Vec::new(),
    };
    Ok((
        Snapshot {
            package_name: package_name.to_string(),
            pid,
            screen_width: screen_w,
            screen_height: screen_h,
            density: 3.0,
            read_only_mode: true,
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

pub fn parse_uiautomator_xml(
    xml: &str,
    package_name: &str,
    pid: u32,
    screen_w: i32,
    screen_h: i32,
) -> io::Result<Snapshot> {
    let doc = roxmltree::Document::parse(xml)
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
    if let Some(ref rid) = res_id_name {
        properties.push(ro_prop(
            "res_id",
            "View ID",
            PropertyGroup::Identity,
            PropertyValue::String(rid.clone()),
        ));
    }
    properties.push(ro_prop(
        "class_name",
        "Class",
        PropertyGroup::Identity,
        PropertyValue::String(class_name.clone()),
    ));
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

fn parse_png_dimensions(png: &[u8]) -> Option<(i32, i32)> {
    // PNG IHDR width/height live at bytes 16..24
    if png.len() < 24 || &png[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]) as i32;
    let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]) as i32;
    Some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uiautomator_hierarchy_and_bounds() {
        let sample = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.demo.app" bounds="[0,0][1080,2400]">
    <node index="0" text="Buy Now" resource-id="com.demo.app:id/btn_buy" class="android.widget.Button" package="com.demo.app" bounds="[40,200][440,320]" />
  </node>
</hierarchy>UI hierchary dumped to: /dev/tty"#;

        let xml = extract_xml_slice(sample).unwrap();
        let snap = parse_uiautomator_xml(xml, "com.demo.app", 99, 1080, 2400).unwrap();
        assert!(snap.read_only_mode);
        assert_eq!(snap.windows.len(), 1);
        let btn = &snap.windows[0].root.children[0];
        assert_eq!(btn.res_id_name.as_deref(), Some("btn_buy"));
        assert_eq!(btn.bounds.width(), 400);
        assert_eq!(btn.bounds.height(), 120);
        assert!(btn.properties.iter().all(|p| !p.editable));
    }
}
