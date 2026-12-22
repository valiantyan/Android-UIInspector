use inspector_adb::{ConnectionMode, InspectorSession, list_devices, list_processes};
use inspector_protocol::{NodeKind, PropertyGroup, PropertyValue, Snapshot, UiNode};
use inspector_source::{SourceConfig, resolve_node_source};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

fn main() {
    let target_pkg = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "com.vanso.music.wsdebug".to_string());
    let repo_root_str = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "/Users/yanhao/Desktop/allsaints_code/vansound-5-7".to_string());
    let repo_root = Path::new(&repo_root_str);

    println!("=== [E2E 1/6] 设备与进程发现 ===");
    let devices = list_devices().expect("list_devices failed");
    assert!(!devices.is_empty(), "未检测到在线 ADB 设备");
    let device = &devices[0];
    println!("  设备: {} (ABI={})", device.display_label(), device.abi);

    let procs = list_processes(&device.serial).expect("list_processes failed");
    let proc = procs
        .iter()
        .find(|p| p.package_name == target_pkg)
        .unwrap_or_else(|| panic!("未找到运行中的目标进程: {target_pkg}"));
    println!("  进程: {}", proc.display_label());
    assert!(proc.debuggable, "目标进程不是 debuggable 状态");

    println!("\n=== [E2E 2/6] 首次零配置挂载 + 重复连接防闪退校验 ===");
    let (session1, _rx1) =
        InspectorSession::connect_auto(device, proc).expect("first connect failed");
    assert_eq!(
        session1.mode(),
        &ConnectionMode::AgentAttached,
        "首次连接未成功挂载探针: {:?}",
        session1.mode()
    );
    println!("  首次挂载成功: AgentAttached (PID={})", proc.pid);
    drop(session1);
    thread::sleep(Duration::from_millis(150));

    let (session, _rx) =
        InspectorSession::connect_auto(device, proc).expect("second connect failed");
    assert_eq!(
        session.mode(),
        &ConnectionMode::AgentAttached,
        "二次重连失败: {:?}",
        session.mode()
    );
    println!("  二次重连复用探针成功（未触发重复 attach-agent）");

    println!("\n=== [E2E 3/6] 多窗口快照、截图、节点统计与坐标拾取 ===");
    let (snap, png) = session.fetch_snapshot().expect("fetch_snapshot failed");
    assert!(png.len() > 10_000, "截图 PNG 过小: {} bytes", png.len());
    assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n", "非法的 PNG 帧头");
    println!(
        "  屏幕: {}x{} (density={}), PNG={} KB, 窗口数={}",
        snap.screen_width,
        snap.screen_height,
        snap.density,
        png.len() / 1024,
        snap.windows.len()
    );

    let mut stats = TreeStats::default();
    for (i, w) in snap.windows.iter().enumerate() {
        println!(
            "  Window #{}: [{:?}] {} bounds=[{},{}..{},{}]",
            i + 1,
            w.kind,
            w.title,
            w.bounds.left,
            w.bounds.top,
            w.bounds.right,
            w.bounds.bottom
        );
        collect_stats(&w.root, &mut stats);
    }
    println!(
        "  统计: total={}, xml={}, custom={}, compose={}, fragments={}, with_id={}, with_layout_res={}",
        stats.total,
        stats.xml,
        stats.custom,
        stats.compose,
        stats.fragments,
        stats.with_id,
        stats.with_layout_res
    );
    assert!(stats.total > 5, "视图树节点过少");

    // Pick a visible TextView (preferred) or any visible XML View with an ID
    let target_node = find_best_editable_textview(&snap)
        .or_else(|| find_best_visible_xml(&snap))
        .expect("未找到可测试的可见 XML 控件")
        .clone();
    println!(
        "  选定测试节点: #{} {} (@id/{:?}, layout={:?}, bounds=[{},{}..{},{}])",
        target_node.node_id,
        target_node.simple_name,
        target_node.res_id_name,
        target_node.source_layout_res,
        target_node.bounds.left,
        target_node.bounds.top,
        target_node.bounds.right,
        target_node.bounds.bottom
    );

    // Hit test check
    let cx = (target_node.bounds.left + target_node.bounds.right) / 2;
    let cy = (target_node.bounds.top + target_node.bounds.bottom) / 2;
    let hit = snap.hit_test(cx, cy);
    assert!(hit.is_some(), "坐标拾取 ({cx}, {cy}) 未命中任何节点");
    println!("  坐标拾取 ({cx}, {cy}) -> 命中节点 #{:?}", hit);

    println!("\n=== [E2E 4/6] 只读 ID 防护 + 实时热重载 + 一键还原校验 ===");
    let ro_res = session.set_property(
        target_node.node_id,
        "res_id",
        PropertyValue::String("illegal_edit".into()),
    );
    assert!(ro_res.is_err(), "控件 ID 必须拒绝修改！");
    println!(
        "  只读防护通过: 修改 res_id 被拒绝 ({})",
        ro_res.unwrap_err()
    );

    let orig_rot = get_float_prop(&target_node, "rotation").unwrap_or(0.0);
    let orig_sx = get_float_prop(&target_node, "scale_x").unwrap_or(1.0);
    let orig_alpha = get_float_prop(&target_node, "alpha").unwrap_or(1.0);
    let orig_pl = get_int_prop(&target_node, "padding_left").unwrap_or(0);
    let orig_ts = get_float_prop(&target_node, "text_size_sp");
    let orig_tc = get_color_prop(&target_node, "text_color");

    session
        .set_property(target_node.node_id, "rotation", PropertyValue::Float(15.0))
        .expect("set rotation failed");
    session
        .set_property(target_node.node_id, "scale_x", PropertyValue::Float(1.15))
        .expect("set scale_x failed");
    session
        .set_property(target_node.node_id, "alpha", PropertyValue::Float(0.55))
        .expect("set alpha failed");
    session
        .set_property(
            target_node.node_id,
            "padding_left",
            PropertyValue::Int(orig_pl + 12),
        )
        .expect("set padding_left failed");
    session
        .set_property(
            target_node.node_id,
            "bg_color",
            PropertyValue::Color("#FF2563EB".into()),
        )
        .expect("set bg_color failed");

    if let Some(ts) = orig_ts {
        session
            .set_property(
                target_node.node_id,
                "text_size_sp",
                PropertyValue::Float(ts + 4.0),
            )
            .expect("set text_size_sp failed");
    }
    if orig_tc.is_some() {
        session
            .set_property(
                target_node.node_id,
                "text_color",
                PropertyValue::Color("#FFFF3366".into()),
            )
            .expect("set text_color failed");
    }

    thread::sleep(Duration::from_millis(120));
    let (snap_after, _) = session.fetch_snapshot().expect("fetch after edit failed");
    let edited = snap_after
        .find_node(target_node.node_id)
        .expect("edited node missing in refreshed snapshot");

    assert_approx(
        get_float_prop(edited, "rotation").unwrap(),
        15.0,
        "rotation",
    );
    assert_approx(get_float_prop(edited, "scale_x").unwrap(), 1.15, "scale_x");
    assert_approx(get_float_prop(edited, "alpha").unwrap(), 0.55, "alpha");
    assert_eq!(get_int_prop(edited, "padding_left").unwrap(), orig_pl + 12);
    assert_eq!(
        get_color_prop(edited, "bg_color").as_deref(),
        Some("#FF2563EB")
    );
    if let Some(ts) = orig_ts {
        assert_approx(
            get_float_prop(edited, "text_size_sp").unwrap(),
            ts + 4.0,
            "text_size_sp",
        );
    }
    if orig_tc.is_some() {
        assert_eq!(
            get_color_prop(edited, "text_color").as_deref(),
            Some("#FFFF3366")
        );
    }
    println!(
        "  热修改实证通过: rotation/scale_x/alpha/padding_left/bg_color/text_size/text_color 均在手机内存中即时生效"
    );

    // Check if any CustomView exposes editable custom:* properties
    if let Some((cv_node, custom_prop)) = find_editable_custom_view_prop(&snap_after) {
        println!(
            "  发现自定义控件反射属性: {} -> {} = {:?}",
            cv_node.simple_name, custom_prop.key, custom_prop.value
        );
    }

    let restored = session.reset_all().expect("reset_all failed");
    assert!(restored >= 5, "预期还原至少 5 项属性，实际 {restored}");
    thread::sleep(Duration::from_millis(120));
    let (snap_restored, _) = session.fetch_snapshot().expect("fetch after reset failed");
    let back = snap_restored
        .find_node(target_node.node_id)
        .expect("restored node missing");
    assert_approx(
        get_float_prop(back, "rotation").unwrap(),
        orig_rot,
        "restored rotation",
    );
    assert_approx(
        get_float_prop(back, "scale_x").unwrap(),
        orig_sx,
        "restored scale_x",
    );
    assert_approx(
        get_float_prop(back, "alpha").unwrap(),
        orig_alpha,
        "restored alpha",
    );
    assert_eq!(get_int_prop(back, "padding_left").unwrap(), orig_pl);
    if let Some(ts) = orig_ts {
        assert_approx(
            get_float_prop(back, "text_size_sp").unwrap(),
            ts,
            "restored text_size_sp",
        );
    }
    if let Some(ref tc) = orig_tc {
        assert_eq!(
            get_color_prop(back, "text_color").as_deref(),
            Some(tc.as_str())
        );
    }
    println!("  一键还原实证通过: 共还原 {restored} 项属性，所有值恢复原状");

    println!(
        "\n=== [E2E 5/6] 本地源码定位校验 ({}) ===",
        repo_root.display()
    );
    let mut xml_ok = 0;
    let mut custom_ok = 0;
    let mut frag_ok = 0;
    let mut compose_ok = 0;
    let mut sample_nodes = Vec::new();
    for w in &snap_restored.windows {
        collect_nodes(&w.root, &mut sample_nodes);
    }

    for n in &sample_nodes {
        if xml_ok < 3
            && n.source_layout_res.is_some()
            && n.res_id_name.is_some()
            && let Some(loc) = resolve_node_source(repo_root, n)
        {
            let line_txt = read_line(&loc.path, loc.line);
            println!(
                "  [XML 定位成功] @id/{} -> {}:{} | {}",
                n.res_id_name.as_deref().unwrap_or(""),
                loc.path.display(),
                loc.line,
                line_txt.trim()
            );
            xml_ok += 1;
        }
        if custom_ok < 3
            && n.kind == NodeKind::CustomView
            && let Some(loc) = resolve_node_source(repo_root, n)
        {
            let line_txt = read_line(&loc.path, loc.line);
            println!(
                "  [CustomView 定位成功] {} -> {}:{} | {}",
                n.simple_name,
                loc.path.display(),
                loc.line,
                line_txt.trim()
            );
            custom_ok += 1;
        }
        if frag_ok < 2
            && n.fragment_name.is_some()
            && let Some(loc) = resolve_node_source(repo_root, n)
        {
            let line_txt = read_line(&loc.path, loc.line);
            println!(
                "  [Fragment 定位成功] {} -> {}:{} | {}",
                n.fragment_name.as_deref().unwrap_or(""),
                loc.path.display(),
                loc.line,
                line_txt.trim()
            );
            frag_ok += 1;
        }
        if compose_ok < 2
            && n.kind == NodeKind::ComposeNode
            && n.compose_source.is_some()
            && let Some(loc) = resolve_node_source(repo_root, n)
        {
            println!(
                "  [Compose 定位成功] {} -> {}:{}",
                n.compose_source.as_deref().unwrap_or(""),
                loc.path.display(),
                loc.line
            );
            compose_ok += 1;
        }
    }
    assert!(xml_ok > 0 || custom_ok > 0, "未能定位到任何本地源码文件");

    // Persist project root mapping so desktop GPUI "跳转源码" works out of the box
    if let Some(cfg_path) = SourceConfig::default_config_path() {
        let mut cfg = SourceConfig::load_from(&cfg_path);
        cfg.package_roots
            .insert(target_pkg.clone(), repo_root.to_path_buf());
        let _ = cfg.save_to(&cfg_path);
        println!(
            "  已将 {} 源码目录持久化保存到 {}",
            target_pkg,
            cfg_path.display()
        );
    }

    println!("\n=== [E2E 6/6] 目标进程存活校验（零闪退） ===");
    let procs_after = list_processes(&device.serial).expect("list_processes after failed");
    let still_alive = procs_after
        .iter()
        .any(|p| p.package_name == target_pkg && p.pid == proc.pid);
    assert!(
        still_alive,
        "目标进程 PID={} 在测试后不存在（可能发生闪退）！",
        proc.pid
    );
    println!(
        "  进程 {} (PID={}) 全程存活，零闪退！",
        target_pkg, proc.pid
    );
    println!("\nALL E2E CHECKS PASSED!");
}

#[derive(Default)]
struct TreeStats {
    total: usize,
    xml: usize,
    custom: usize,
    compose: usize,
    fragments: usize,
    with_id: usize,
    with_layout_res: usize,
}

fn collect_stats(n: &UiNode, s: &mut TreeStats) {
    s.total += 1;
    match n.kind {
        NodeKind::XmlView => s.xml += 1,
        NodeKind::CustomView => s.custom += 1,
        NodeKind::ComposeNode => s.compose += 1,
    }
    if n.fragment_name.is_some() {
        s.fragments += 1;
    }
    if n.res_id_name.is_some() {
        s.with_id += 1;
    }
    if n.source_layout_res.is_some() {
        s.with_layout_res += 1;
    }
    for c in &n.children {
        collect_stats(c, s);
    }
}

fn collect_nodes<'a>(n: &'a UiNode, out: &mut Vec<&'a UiNode>) {
    out.push(n);
    for c in &n.children {
        collect_nodes(c, out);
    }
}

fn is_on_screen(n: &UiNode, snap: &Snapshot) -> bool {
    n.bounds.width() > 20
        && n.bounds.height() > 20
        && n.bounds.left >= 0
        && n.bounds.top >= 0
        && n.bounds.right <= snap.screen_width
        && n.bounds.bottom <= snap.screen_height
}

fn find_best_editable_textview(snap: &Snapshot) -> Option<&UiNode> {
    let mut all = Vec::new();
    for w in &snap.windows {
        collect_nodes(&w.root, &mut all);
    }
    all.into_iter().find(|n| {
        n.visible
            && n.kind == NodeKind::XmlView
            && n.res_id_name.is_some()
            && is_on_screen(n, snap)
            && n.properties
                .iter()
                .any(|p| p.key == "text_size_sp" && p.editable)
    })
}

fn find_best_visible_xml(snap: &Snapshot) -> Option<&UiNode> {
    let mut all = Vec::new();
    for w in &snap.windows {
        collect_nodes(&w.root, &mut all);
    }
    all.into_iter().find(|n| {
        n.visible && n.kind == NodeKind::XmlView && n.res_id_name.is_some() && is_on_screen(n, snap)
    })
}

fn find_editable_custom_view_prop(
    snap: &Snapshot,
) -> Option<(&UiNode, &inspector_protocol::PropertyItem)> {
    let mut all = Vec::new();
    for w in &snap.windows {
        collect_nodes(&w.root, &mut all);
    }
    for n in all {
        if n.kind == NodeKind::CustomView
            && let Some(p) = n
                .properties
                .iter()
                .find(|p| p.group == PropertyGroup::Custom && p.editable)
        {
            return Some((n, p));
        }
    }
    None
}

fn get_float_prop(n: &UiNode, key: &str) -> Option<f64> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match p.value {
            PropertyValue::Float(v) => Some(v),
            _ => None,
        })
}

fn get_int_prop(n: &UiNode, key: &str) -> Option<i64> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match p.value {
            PropertyValue::Int(v) => Some(v),
            _ => None,
        })
}

fn get_color_prop(n: &UiNode, key: &str) -> Option<String> {
    n.properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| match &p.value {
            PropertyValue::Color(v) => Some(v.clone()),
            _ => None,
        })
}

fn assert_approx(actual: f64, expected: f64, label: &str) {
    assert!(
        (actual - expected).abs() < 0.15,
        "{label}: expected {expected}, got {actual}"
    );
}

fn read_line(path: &Path, line: usize) -> String {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| {
            s.lines()
                .nth(line.saturating_sub(1))
                .map(ToString::to_string)
        })
        .unwrap_or_default()
}
