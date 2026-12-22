use ignore::WalkBuilder;
use inspector_protocol::UiNode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceConfig {
    /// User-selected IDE `.app` bundle or CLI executable path.
    #[serde(default)]
    pub ide_path: Option<PathBuf>,
    #[serde(default)]
    pub package_roots: HashMap<String, PathBuf>,
}

impl SourceConfig {
    pub fn ide_display_name(&self) -> String {
        match &self.ide_path {
            Some(p) => p
                .file_stem()
                .or_else(|| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| p.display().to_string()),
            None => "未选择 IDE".to_string(),
        }
    }

    pub fn default_config_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Android-UIInspector")
                .join("config.json"),
        )
    }

    pub fn load_from(path: &Path) -> Self {
        let mut cfg: Self = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if cfg.ide_path.is_none() {
            let default_as = PathBuf::from("/Applications/Android Studio.app");
            if default_as.exists() {
                cfg.ide_path = Some(default_as);
            }
        }
        cfg
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(path, data)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub path: PathBuf,
    pub line: usize,
    pub reason: String,
}

/// Resolves the best matching local source file and 1-based line number for a `UiNode`.
pub fn resolve_node_source(project_root: &Path, node: &UiNode) -> Option<SourceLocation> {
    if !project_root.is_dir() {
        return None;
    }

    // 1. Compose SlotTable source location (`HomeScreen.kt:67`)
    if let Some(src) = node.compose_source.as_deref() {
        if let Some(loc) = resolve_compose_source(project_root, src) {
            return Some(loc);
        }
    }

    // 2. Exact XML layout resource (`View.getSourceLayoutResId`) + `@+id/...`
    if let Some(layout_res) = node.source_layout_res.as_deref() {
        if let Some(loc) = resolve_xml_layout(project_root, layout_res, node.res_id_name.as_deref())
        {
            return Some(loc);
        }
    }

    // 3. Fallback XML scan by `@+id/<res_id_name>` (skip framework `android:*` IDs)
    if let Some(res_id) = node.res_id_name.as_deref() {
        if !res_id.starts_with("android:") {
            if let Some(loc) = resolve_xml_by_id(project_root, res_id) {
                return Some(loc);
            }
        }
    }

    // 4. Fragment class if attached to this node
    if let Some(frag) = node.fragment_name.as_deref() {
        if let Some(loc) = resolve_class_fqcn(project_root, frag, "Fragment") {
            return Some(loc);
        }
    }

    // 5. Non-framework class (Activity / Dialog / CustomView)
    if !is_framework_class(&node.class_name) {
        if let Some(loc) = resolve_class_fqcn(project_root, &node.class_name, "Class") {
            return Some(loc);
        }
    }

    None
}

pub fn resolve_class_fqcn(
    project_root: &Path,
    fqcn: &str,
    label: &str,
) -> Option<SourceLocation> {
    let mut dollar_parts = fqcn.split('$');
    let outer_fqcn = dollar_parts.next().unwrap_or(fqcn);
    let inner_simple = fqcn.rsplit_once('$').map(|(_, inner)| inner);
    let outer_simple = outer_fqcn.rsplit('.').next()?;
    let target_symbol = inner_simple.unwrap_or(outer_simple);
    let pkg_hint = outer_fqcn
        .rsplit_once('.')
        .map(|(pkg, _)| pkg.replace('.', std::path::MAIN_SEPARATOR_STR));

    let kt_name = format!("{outer_simple}.kt");
    let java_name = format!("{outer_simple}.java");
    let mut best: Option<(i32, PathBuf)> = None;

    // Pass 1: fast filename match for `<OuterSimple>.kt` / `.java`
    for entry in walk_project(project_root) {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if fname != kt_name && fname != java_name {
            continue;
        }
        let mut score = if fname == kt_name { 2 } else { 1 };
        if let Some(hint) = &pkg_hint {
            if path.to_string_lossy().contains(hint.as_str()) {
                score += 10;
            }
        }
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, path.to_path_buf()));
        }
    }

    if let Some((_, path)) = best {
        let line = find_class_decl_line(&path, target_symbol)
            .or_else(|| find_class_decl_line(&path, outer_simple))
            .unwrap_or(1);
        return Some(SourceLocation {
            path,
            line,
            reason: format!("{label}: {fqcn}"),
        });
    }

    // Pass 2: Kotlin multi-class files where class name differs from file name
    let mut content_best: Option<(i32, PathBuf, usize)> = None;
    for entry in walk_project(project_root) {
        let path = entry.path();
        let ext = path.extension().and_then(|s| s.to_str());
        if ext != Some("kt") && ext != Some("java") {
            continue;
        }
        let in_pkg = pkg_hint
            .as_deref()
            .is_some_and(|hint| path.to_string_lossy().contains(hint));
        if let Some(line) = find_class_decl_line(path, target_symbol) {
            let score = if in_pkg { 10 } else { 1 } + if ext == Some("kt") { 2 } else { 0 };
            if content_best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                content_best = Some((score, path.to_path_buf(), line));
                if in_pkg {
                    break;
                }
            }
        }
    }

    content_best.map(|(_, path, line)| SourceLocation {
        path,
        line,
        reason: format!("{label}: {fqcn}"),
    })
}

fn resolve_compose_source(project_root: &Path, compose_source: &str) -> Option<SourceLocation> {
    let (file_name, line_str) = compose_source.rsplit_once(':')?;
    let line = line_str.parse::<usize>().ok().unwrap_or(1).max(1);
    for entry in walk_project(project_root) {
        let path = entry.path();
        if path.file_name().and_then(|s| s.to_str()) == Some(file_name) {
            return Some(SourceLocation {
                path: path.to_path_buf(),
                line,
                reason: format!("Compose: {compose_source}"),
            });
        }
    }
    None
}

fn resolve_xml_layout(
    project_root: &Path,
    layout_res: &str,
    res_id_name: Option<&str>,
) -> Option<SourceLocation> {
    let target_file = format!("{layout_res}.xml");
    for entry in walk_project(project_root) {
        let path = entry.path();
        if path.file_name().and_then(|s| s.to_str()) != Some(target_file.as_str()) {
            continue;
        }
        if !is_layout_xml(path) {
            continue;
        }
        if let Some(id) = res_id_name {
            if let Some(line) = find_xml_id_line(path, id) {
                return Some(SourceLocation {
                    path: path.to_path_buf(),
                    line,
                    reason: format!("Layout {target_file} (@+id/{id})"),
                });
            }
            // Handle `<include android:id="@+id/..." layout="@layout/..." />` where ID lives in parent XML
            if !id.starts_with("android:") {
                if let Some(parent_loc) = resolve_xml_by_id(project_root, id) {
                    return Some(parent_loc);
                }
            }
        }
        return Some(SourceLocation {
            path: path.to_path_buf(),
            line: 1,
            reason: format!("Layout {target_file}"),
        });
    }
    None
}

fn resolve_xml_by_id(project_root: &Path, res_id: &str) -> Option<SourceLocation> {
    for entry in walk_project(project_root) {
        let path = entry.path();
        if !is_layout_xml(path) {
            continue;
        }
        if let Some(line) = find_xml_id_line(path, res_id) {
            return Some(SourceLocation {
                path: path.to_path_buf(),
                line,
                reason: format!("XML ID @+id/{res_id}"),
            });
        }
    }
    None
}

fn is_layout_xml(path: &Path) -> bool {
    let is_xml = path.extension().and_then(|s| s.to_str()) == Some("xml");
    if !is_xml {
        return false;
    }
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|dir| dir == "layout" || dir.starts_with("layout-"))
}

fn find_xml_id_line(path: &Path, res_id: &str) -> Option<usize> {
    let content = fs::read_to_string(path).ok()?;
    let needle_plus = format!("@+id/{res_id}\"");
    let needle_ref = format!("@id/{res_id}\"");
    for (idx, line) in content.lines().enumerate() {
        if line.contains(&needle_plus) || line.contains(&needle_ref) {
            return Some(idx + 1);
        }
    }
    None
}

fn find_class_decl_line(path: &Path, simple_name: &str) -> Option<usize> {
    let content = fs::read_to_string(path).ok()?;
    let needles = [
        format!("class {simple_name}"),
        format!("object {simple_name}"),
        format!("interface {simple_name}"),
    ];
    for (idx, line) in content.lines().enumerate() {
        if needles.iter().any(|n| line.contains(n.as_str())) {
            return Some(idx + 1);
        }
    }
    None
}

fn is_framework_class(class_name: &str) -> bool {
    class_name.starts_with("android.")
        || class_name.starts_with("androidx.")
        || class_name.starts_with("com.android.")
        || class_name.starts_with("com.google.android.material.")
        || class_name.starts_with("java.")
}

fn walk_project(project_root: &Path) -> impl Iterator<Item = ignore::DirEntry> {
    WalkBuilder::new(project_root)
        .hidden(true)
        .git_ignore(true)
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            name != "build" && name != ".gradle" && name != ".git" && name != "target"
        })
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|ft| ft.is_file()))
}

pub fn open_in_ide(ide_path: &Path, loc: &SourceLocation) -> io::Result<()> {
    let file_str = loc.path.to_string_lossy();
    let line_str = loc.line.to_string();
    let file_with_line = format!("{}:{}", file_str, loc.line);

    let is_app_bundle = ide_path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));

    if is_app_bundle {
        let lower_name = ide_path
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();

        // 1. JetBrains IDEs (Android Studio, IntelliJ IDEA, Fleet, RustRover, etc.)
        if let Some(jb_bin) = find_jetbrains_launcher(ide_path) {
            let status = Command::new(jb_bin)
                .args(["--line", &line_str, file_str.as_ref()])
                .status()?;
            let _ = Command::new("open").arg("-a").arg(ide_path).status();
            return check_status(status, ide_path);
        }

        // 2. VS Code / Cursor / Windsurf / Trae / Antigravity CLI inside Resources/app/bin/
        if let Some(vsc_cli) = find_vscode_family_cli(ide_path) {
            let status = Command::new(vsc_cli)
                .args(["-g", &file_with_line])
                .status()?;
            let _ = Command::new("open").arg("-a").arg(ide_path).status();
            return check_status(status, ide_path);
        }

        // 3. Zed (`Contents/MacOS/cli`)
        let zed_cli = ide_path.join("Contents/MacOS/cli");
        if lower_name.contains("zed") && zed_cli.is_file() {
            let status = Command::new(zed_cli).arg(&file_with_line).status()?;
            let _ = Command::new("open").arg("-a").arg(ide_path).status();
            return check_status(status, ide_path);
        }

        // 4. Sublime Text (`Contents/SharedSupport/bin/subl`)
        let subl = ide_path.join("Contents/SharedSupport/bin/subl");
        if subl.is_file() {
            let status = Command::new(subl).arg(&file_with_line).status()?;
            let _ = Command::new("open").arg("-a").arg(ide_path).status();
            return check_status(status, ide_path);
        }

        // 5. Generic macOS `.app` fallback
        let status = Command::new("open")
            .arg("-a")
            .arg(ide_path)
            .arg(loc.path.as_os_str())
            .status()?;
        return check_status(status, ide_path);
    }

    // Direct CLI executable chosen by user
    let status = Command::new(ide_path).arg(&file_with_line).status()?;
    check_status(status, ide_path)
}

fn find_jetbrains_launcher(app_bundle: &Path) -> Option<PathBuf> {
    let macos_dir = app_bundle.join("Contents/MacOS");
    for candidate in ["studio", "idea", "webstorm", "pycharm", "goland", "clion", "rustrover"] {
        let p = macos_dir.join(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_vscode_family_cli(app_bundle: &Path) -> Option<PathBuf> {
    let bin_dir = app_bundle.join("Contents/Resources/app/bin");
    let entries = fs::read_dir(bin_dir).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn check_status(status: std::process::ExitStatus, ide_path: &Path) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Failed to launch {} (exit status: {status})",
            ide_path.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NodeKind, Rect};

    fn make_temp_project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aui_source_test_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("app/src/main/res/layout")).unwrap();
        fs::create_dir_all(dir.join("app/src/main/java/com/demo/shop/widget")).unwrap();
        fs::create_dir_all(dir.join("app/build/generated/res/layout")).unwrap();

        fs::write(
            dir.join("app/src/main/res/layout/activity_home.xml"),
            "<LinearLayout>\n  <TextView\n      android:id=\"@+id/tv_title\" />\n</LinearLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/build/generated/res/layout/activity_home.xml"),
            "<FrameLayout android:id=\"@+id/tv_title\" />\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/java/com/demo/shop/widget/PriceBadgeView.kt"),
            "package com.demo.shop.widget\n\nclass PriceBadgeView : View()\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/java/com/demo/shop/BuySection.kt"),
            "package com.demo.shop\n\n@Composable\nfun BuyNowButton() {}\n",
        )
        .unwrap();
        dir
    }

    fn base_node() -> UiNode {
        UiNode {
            node_id: 1,
            kind: NodeKind::XmlView,
            class_name: "android.widget.TextView".into(),
            simple_name: "TextView".into(),
            res_id_name: None,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            bounds: Rect::default(),
            visible: true,
            properties: vec![],
            children: vec![],
        }
    }

    #[test]
    fn resolves_xml_layout_skipping_build_dir() {
        let root = make_temp_project("xml");
        let mut node = base_node();
        node.source_layout_res = Some("activity_home".into());
        node.res_id_name = Some("tv_title".into());

        let loc = resolve_node_source(&root, &node).expect("should find layout");
        assert!(loc.path.ends_with("app/src/main/res/layout/activity_home.xml"));
        assert_eq!(loc.line, 3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_custom_view_and_compose_source() {
        let root = make_temp_project("custom_compose");

        let mut custom = base_node();
        custom.kind = NodeKind::CustomView;
        custom.class_name = "com.demo.shop.widget.PriceBadgeView".into();
        let loc_custom = resolve_node_source(&root, &custom).expect("should find custom view");
        assert!(loc_custom.path.ends_with("PriceBadgeView.kt"));
        assert_eq!(loc_custom.line, 3);

        let mut compose = base_node();
        compose.kind = NodeKind::ComposeNode;
        compose.compose_source = Some("BuySection.kt:4".into());
        let loc_compose = resolve_node_source(&root, &compose).expect("should find compose file");
        assert!(loc_compose.path.ends_with("BuySection.kt"));
        assert_eq!(loc_compose.line, 4);

        let _ = fs::remove_dir_all(&root);
    }
}
