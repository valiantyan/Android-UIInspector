use ignore::WalkBuilder;
use inspector_protocol::UiNode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
        #[cfg(target_os = "macos")]
        {
            let home = std::env::var_os("HOME")?;
            Some(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Android-UIInspector")
                    .join("config.json"),
            )
        }
        #[cfg(target_os = "windows")]
        {
            let appdata = std::env::var_os("APPDATA")?;
            Some(
                PathBuf::from(appdata)
                    .join("Android-UIInspector")
                    .join("config.json"),
            )
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
            Some(base.join("Android-UIInspector").join("config.json"))
        }
    }

    pub fn load_from(path: &Path) -> Self {
        let mut cfg: Self = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if cfg.ide_path.is_none() {
            cfg.ide_path = detect_default_ide();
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

fn detect_default_ide() -> Option<PathBuf> {
    let primary = PathBuf::from("/Applications/Android Studio.app");
    if primary.exists() {
        return Some(primary);
    }
    // Check JetBrains Toolbox user-local Applications folder as well
    if let Some(home) = std::env::var_os("HOME") {
        let user_apps = PathBuf::from(home).join("Applications");
        if let Ok(entries) = fs::read_dir(user_apps) {
            for entry in entries.filter_map(Result::ok) {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|s| s.to_str())
                    && name.starts_with("Android Studio")
                    && name.ends_with(".app")
                {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub path: PathBuf,
    pub line: usize,
    pub reason: String,
}

pub fn is_framework_class(class_name: &str) -> bool {
    class_name.starts_with("android.")
        || class_name.starts_with("androidx.")
        || class_name.starts_with("com.android.")
        || class_name.starts_with("com.google.android.material.")
        || class_name.starts_with("java.")
}

/// Normalizes Android window/component titles into a clean Java/Kotlin FQCN:
/// - `com.demo/com.demo.MainActivity` -> `com.demo.MainActivity`
/// - `com.demo/.MainActivity` -> `com.demo.MainActivity`
pub fn normalize_fqcn(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((pkg, cls)) = trimmed.split_once('/') {
        if cls.starts_with('.') {
            format!("{pkg}{cls}")
        } else {
            cls.to_string()
        }
    } else {
        trimmed.to_string()
    }
}

/// Cached file-path index for an Android workspace so repeated source jumps are sub-millisecond.
#[derive(Debug, Clone)]
pub struct SourceIndex {
    pub root: PathBuf,
    layouts_by_name: HashMap<String, Vec<PathBuf>>,
    all_layouts: Vec<PathBuf>,
    files_by_name: HashMap<String, Vec<PathBuf>>,
    code_files: Vec<PathBuf>,
}

impl SourceIndex {
    pub fn build(project_root: &Path) -> Self {
        let mut layouts_by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut all_layouts = Vec::new();
        let mut files_by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut code_files = Vec::new();

        if project_root.is_dir() {
            for entry in walk_project(project_root) {
                let path = entry.into_path();
                let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if is_layout_xml(&path) {
                    layouts_by_name
                        .entry(fname.to_string())
                        .or_default()
                        .push(path.clone());
                    all_layouts.push(path);
                    continue;
                }
                let ext = path.extension().and_then(|s| s.to_str());
                if matches!(ext, Some("kt" | "java")) {
                    files_by_name
                        .entry(fname.to_string())
                        .or_default()
                        .push(path.clone());
                    code_files.push(path);
                }
            }
        }

        // Sort layout lists so canonical `res/layout/` always precedes `res/layout-*` variants
        for list in layouts_by_name.values_mut() {
            list.sort_by_key(|p| (!is_primary_layout_dir(p), p.clone()));
        }
        all_layouts.sort_by_key(|p| (!is_primary_layout_dir(p), p.clone()));

        Self {
            root: project_root.to_path_buf(),
            layouts_by_name,
            all_layouts,
            files_by_name,
            code_files,
        }
    }

    /// Resolves the best matching local source file and 1-based line number for a `UiNode`,
    /// using optional `owner_fqcn` (enclosing Activity/Fragment) for multi-module disambiguation.
    pub fn resolve_node_source(
        &self,
        node: &UiNode,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        let module_hint = owner_fqcn.and_then(|fqcn| self.module_prefix_for_fqcn(fqcn));

        // 1. Compose source location (`HomeScreen.kt:67`)
        if let Some(src) = node.compose_source.as_deref()
            && let Some(loc) = self.resolve_compose_source(src, module_hint.as_deref())
        {
            return Some(loc);
        }

        // 2. Exact XML layout resource (`View.getSourceLayoutResId`) + `@+id/...`
        if let Some(layout_res) = node.source_layout_res.as_deref()
            && let Some(loc) = self.resolve_xml_layout(
                layout_res,
                node.res_id_name.as_deref(),
                module_hint.as_deref(),
            )
        {
            return Some(loc);
        }

        // 3. Fallback XML scan by `android:id="@+id/<res_id_name>"` (skip framework `android:*` IDs)
        if let Some(res_id) = node.res_id_name.as_deref()
            && !res_id.starts_with("android:")
            && let Some(loc) = self.resolve_xml_by_id(res_id, module_hint.as_deref())
        {
            return Some(loc);
        }

        // 4. Fragment class if attached to this node
        if let Some(frag) = node.fragment_name.as_deref()
            && let Some(loc) = self.resolve_class_fqcn(frag, "Fragment")
        {
            return Some(loc);
        }

        // 5. Non-framework class (Activity / Dialog / CustomView)
        if !is_framework_class(&node.class_name)
            && let Some(loc) = self.resolve_class_fqcn(&node.class_name, "Class")
        {
            return Some(loc);
        }

        // 6. Owner Fragment/Activity fallback (helps Compose nodes without debug source info & Android 8)
        if let Some(owner) = owner_fqcn
            && !is_framework_class(&normalize_fqcn(owner))
            && let Some(loc) = self.resolve_class_fqcn(owner, "Page")
        {
            return Some(loc);
        }

        None
    }

    pub fn resolve_class_fqcn(&self, raw_fqcn: &str, label: &str) -> Option<SourceLocation> {
        let fqcn = normalize_fqcn(raw_fqcn);
        if fqcn.is_empty() || is_framework_class(&fqcn) {
            return None;
        }
        let dollar_parts: Vec<&str> = fqcn.split('$').collect();
        let outer_fqcn = *dollar_parts.first()?;
        let outer_simple = outer_fqcn.rsplit('.').next()?;
        // Pick last meaningful named inner class (skip anonymous `$1` / `$lambda` segments)
        let named_inner = dollar_parts[1..]
            .iter()
            .rev()
            .copied()
            .find(|seg| is_named_type_segment(seg));
        let target_symbol = named_inner.unwrap_or(outer_simple);

        let pkg_hint = outer_fqcn
            .rsplit_once('.')
            .map(|(pkg, _)| pkg.replace('.', std::path::MAIN_SEPARATOR_STR));

        let mut candidate_fnames =
            vec![format!("{outer_simple}.kt"), format!("{outer_simple}.java")];
        if let Some(base) = outer_simple.strip_suffix("Kt")
            && !base.is_empty()
        {
            candidate_fnames.push(format!("{base}.kt"));
        }

        // Pass 1: O(1) indexed filename lookup
        let mut best: Option<(i32, &PathBuf)> = None;
        for fname in &candidate_fnames {
            let Some(paths) = self.files_by_name.get(fname) else {
                continue;
            };
            for path in paths {
                let mut score = if fname.ends_with(".kt") { 2 } else { 1 };
                if let Some(hint) = &pkg_hint
                    && path_matches_pkg_hint(path, hint)
                {
                    score += 10;
                }
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    best = Some((score, path));
                }
            }
        }

        // Only short-circuit Pass 1 when package matches (or no package hint exists)
        if let Some((score, path)) = best
            && (pkg_hint.is_none() || score >= 10)
        {
            let line = find_class_decl_line(path, target_symbol)
                .or_else(|| find_class_decl_line(path, outer_simple))
                .unwrap_or(1);
            return Some(SourceLocation {
                path: path.clone(),
                line,
                reason: format!("{label}: {fqcn}"),
            });
        }

        // Pass 2: multi-class `.kt`/`.java` files where class name differs from file name
        let mut content_best: Option<(i32, PathBuf, usize)> = None;
        for path in &self.code_files {
            let in_pkg = pkg_hint
                .as_deref()
                .is_some_and(|hint| path_matches_pkg_hint(path, hint));
            if !in_pkg && best.is_some() {
                continue;
            }
            if let Some(line) = find_class_decl_line(path, target_symbol).or_else(|| {
                (target_symbol != outer_simple)
                    .then(|| find_class_decl_line(path, outer_simple))
                    .flatten()
            }) {
                let ext = path.extension().and_then(|s| s.to_str());
                let score = if in_pkg { 12 } else { 1 } + if ext == Some("kt") { 2 } else { 0 };
                if content_best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    content_best = Some((score, path.clone(), line));
                    if in_pkg {
                        break;
                    }
                }
            }
        }

        if let Some((_, path, line)) = content_best {
            return Some(SourceLocation {
                path,
                line,
                reason: format!("{label}: {fqcn}"),
            });
        }

        best.map(|(_, path)| {
            let line = find_class_decl_line(path, target_symbol)
                .or_else(|| find_class_decl_line(path, outer_simple))
                .unwrap_or(1);
            SourceLocation {
                path: path.clone(),
                line,
                reason: format!("{label}: {fqcn}"),
            }
        })
    }

    fn module_prefix_for_fqcn(&self, owner_fqcn: &str) -> Option<PathBuf> {
        let loc = self.resolve_class_fqcn(owner_fqcn, "Owner")?;
        // Walk upward to the module root containing `src/`
        let mut cur = loc.path.parent()?;
        while cur != self.root {
            if cur.file_name().and_then(|s| s.to_str()) == Some("src") {
                return cur.parent().map(Path::to_path_buf);
            }
            cur = cur.parent()?;
        }
        None
    }

    fn resolve_compose_source(
        &self,
        compose_source: &str,
        module_hint: Option<&Path>,
    ) -> Option<SourceLocation> {
        let (file_name, line_str) = compose_source.rsplit_once(':')?;
        let line = line_str.parse::<usize>().ok().unwrap_or(1).max(1);
        let candidates = self.files_by_name.get(file_name)?;

        let mut best: Option<(i32, &PathBuf)> = None;
        for path in candidates {
            let mut score = 0;
            if let Some(mod_dir) = module_hint
                && path.starts_with(mod_dir)
            {
                score += 10;
            }
            if let Ok(content) = fs::read_to_string(path)
                && line <= content.lines().count().max(1)
            {
                score += 3;
            }
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, path));
            }
        }
        best.map(|(_, path)| SourceLocation {
            path: path.clone(),
            line,
            reason: format!("Compose: {compose_source}"),
        })
    }

    fn resolve_xml_layout(
        &self,
        layout_res: &str,
        res_id_name: Option<&str>,
        module_hint: Option<&Path>,
    ) -> Option<SourceLocation> {
        let target_file = format!("{layout_res}.xml");
        let candidates = self.layouts_by_name.get(&target_file)?;

        // Rank all matching layout files by module affinity and canonical `res/layout/` directory
        let mut ranked: Vec<(i32, &PathBuf)> = candidates
            .iter()
            .map(|p| {
                let mut score = if is_primary_layout_dir(p) { 4 } else { 0 };
                if let Some(mod_dir) = module_hint
                    && p.starts_with(mod_dir)
                {
                    score += 10;
                }
                (score, p)
            })
            .collect();
        ranked.sort_by_key(|a| std::cmp::Reverse(a.0));

        if let Some(id) = res_id_name {
            for (_, path) in &ranked {
                if let Some(line) = find_xml_id_line(path, id) {
                    return Some(SourceLocation {
                        path: (*path).clone(),
                        line,
                        reason: format!("Layout {target_file} (@+id/{id})"),
                    });
                }
            }
            // Handle `<include android:id="@+id/..." layout="@layout/..." />` where ID lives in parent XML
            if !id.starts_with("android:")
                && let Some(parent_loc) = self.resolve_xml_by_id(id, module_hint)
            {
                return Some(parent_loc);
            }
        }

        ranked.first().map(|(_, path)| SourceLocation {
            path: (*path).clone(),
            line: 1,
            reason: format!("Layout {target_file}"),
        })
    }

    fn resolve_xml_by_id(
        &self,
        res_id: &str,
        module_hint: Option<&Path>,
    ) -> Option<SourceLocation> {
        let mut best: Option<(i32, &PathBuf, usize)> = None;
        for path in &self.all_layouts {
            if let Some(line) = find_xml_id_line(path, res_id) {
                let mut score = if is_primary_layout_dir(path) { 4 } else { 0 };
                if let Some(mod_dir) = module_hint
                    && path.starts_with(mod_dir)
                {
                    score += 10;
                }
                if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    best = Some((score, path, line));
                    if score >= 14 {
                        break;
                    }
                }
            }
        }
        best.map(|(_, path, line)| SourceLocation {
            path: path.clone(),
            line,
            reason: format!("XML ID @+id/{res_id}"),
        })
    }
}

/// Convenience one-shot wrapper for callers without a cached `SourceIndex`.
pub fn resolve_node_source(project_root: &Path, node: &UiNode) -> Option<SourceLocation> {
    if !project_root.is_dir() {
        return None;
    }
    SourceIndex::build(project_root).resolve_node_source(node, None)
}

pub fn resolve_class_fqcn(project_root: &Path, fqcn: &str, label: &str) -> Option<SourceLocation> {
    if !project_root.is_dir() {
        return None;
    }
    SourceIndex::build(project_root).resolve_class_fqcn(fqcn, label)
}

fn is_named_type_segment(seg: &str) -> bool {
    !seg.is_empty()
        && !seg.chars().all(|c| c.is_ascii_digit())
        && !seg.starts_with("lambda")
        && seg
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
}

fn path_matches_pkg_hint(path: &Path, pkg_hint: &str) -> bool {
    let sep = std::path::MAIN_SEPARATOR;
    let needle = format!("{sep}{pkg_hint}{sep}");
    path.to_string_lossy().contains(&needle)
}

fn is_primary_layout_dir(path: &Path) -> bool {
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        == Some("layout")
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

/// Prioritizes `android:id="@+id/<res_id>"` definitions over constraint references (`@id/<res_id>`).
fn find_xml_id_line(path: &Path, res_id: &str) -> Option<usize> {
    let content = fs::read_to_string(path).ok()?;
    let mut fallback_id_line = None;
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("<!--") {
            continue;
        }
        if let Some(after_attr) = trimmed.split("android:id").nth(1) {
            let after_eq = after_attr
                .trim_start()
                .strip_prefix('=')
                .map(str::trim_start);
            if let Some(val) = after_eq {
                if val.starts_with(&format!("\"@+id/{res_id}\""))
                    || val.starts_with(&format!("'@+id/{res_id}'"))
                {
                    return Some(idx + 1);
                }
                if fallback_id_line.is_none()
                    && (val.starts_with(&format!("\"@id/{res_id}\""))
                        || val.starts_with(&format!("'@id/{res_id}'")))
                {
                    fallback_id_line = Some(idx + 1);
                }
            }
        }
    }
    fallback_id_line
}

fn find_class_decl_line(path: &Path, simple_name: &str) -> Option<usize> {
    let content = fs::read_to_string(path).ok()?;
    let keywords = ["class ", "object ", "interface "];
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }
        for kw in keywords {
            let needle = format!("{kw}{simple_name}");
            let mut search_start = 0;
            while let Some(pos) = trimmed[search_start..].find(&needle) {
                let abs = search_start + pos;
                let left_ok = abs == 0
                    || trimmed[..abs]
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_alphanumeric() && c != '_');
                let after = abs + needle.len();
                let right_ok = after >= trimmed.len()
                    || trimmed[after..]
                        .chars()
                        .next()
                        .is_some_and(|c| !c.is_alphanumeric() && c != '_');
                if left_ok && right_ok {
                    return Some(idx + 1);
                }
                search_start = after;
            }
        }
    }
    None
}

fn walk_project(project_root: &Path) -> impl Iterator<Item = ignore::DirEntry> {
    WalkBuilder::new(project_root)
        .hidden(true)
        .git_ignore(true)
        .filter_entry(|e| {
            let is_dir = e.file_type().is_some_and(|ft| ft.is_dir());
            if !is_dir {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            if matches!(
                name.as_ref(),
                ".gradle" | ".git" | ".idea" | "target" | "node_modules" | "captures"
            ) {
                return false;
            }
            // Skip Gradle module `build/` output directories, but never skip a `src/.../build/` package
            if name == "build" {
                let inside_src = e.path().components().any(|c| c.as_os_str() == "src");
                return inside_src;
            }
            true
        })
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|ft| ft.is_file()))
}

/// Launches the configured IDE at `loc` without blocking until the IDE exits.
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
            spawn_detached(Command::new(jb_bin).args(["--line", &line_str, file_str.as_ref()]))?;
            let _ = spawn_detached(Command::new("open").arg("-a").arg(ide_path));
            return Ok(());
        }

        // 2. VS Code / Cursor / Windsurf / Trae / Antigravity CLI inside Resources/app/bin/
        if let Some(vsc_cli) = find_vscode_family_cli(ide_path) {
            spawn_detached(Command::new(vsc_cli).args(["-g", &file_with_line]))?;
            let _ = spawn_detached(Command::new("open").arg("-a").arg(ide_path));
            return Ok(());
        }

        // 3. Zed (`Contents/MacOS/cli`)
        let zed_cli = ide_path.join("Contents/MacOS/cli");
        if lower_name.contains("zed") && zed_cli.is_file() {
            spawn_detached(Command::new(zed_cli).arg(&file_with_line))?;
            let _ = spawn_detached(Command::new("open").arg("-a").arg(ide_path));
            return Ok(());
        }

        // 4. Sublime Text (`Contents/SharedSupport/bin/subl`)
        let subl = ide_path.join("Contents/SharedSupport/bin/subl");
        if subl.is_file() {
            spawn_detached(Command::new(subl).arg(&file_with_line))?;
            let _ = spawn_detached(Command::new("open").arg("-a").arg(ide_path));
            return Ok(());
        }

        // 5. Generic macOS `.app` fallback
        spawn_detached(
            Command::new("open")
                .arg("-a")
                .arg(ide_path)
                .arg(loc.path.as_os_str()),
        )?;
        return Ok(());
    }

    // Direct CLI executable chosen by user: dispatch flag conventions by basename
    let bin_name = ide_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut cmd = Command::new(ide_path);
    if matches!(
        bin_name.as_str(),
        "studio"
            | "android-studio"
            | "idea"
            | "pycharm"
            | "webstorm"
            | "goland"
            | "clion"
            | "rustrover"
            | "rider"
            | "fleet"
    ) {
        cmd.args(["--line", &line_str, file_str.as_ref()]);
    } else if matches!(
        bin_name.as_str(),
        "code" | "cursor" | "windsurf" | "trae" | "antigravity" | "codium"
    ) {
        cmd.args(["-g", &file_with_line]);
    } else {
        cmd.arg(&file_with_line);
    }
    spawn_detached(&mut cmd)
}

fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

fn find_jetbrains_launcher(app_bundle: &Path) -> Option<PathBuf> {
    let macos_dir = app_bundle.join("Contents/MacOS");
    for candidate in [
        "studio",
        "android-studio",
        "idea",
        "fleet",
        "webstorm",
        "pycharm",
        "goland",
        "clion",
        "rustrover",
        "rider",
    ] {
        let p = macos_dir.join(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn find_vscode_family_cli(app_bundle: &Path) -> Option<PathBuf> {
    let bin_dir = app_bundle.join("Contents/Resources/app/bin");
    for preferred in [
        "code",
        "cursor",
        "windsurf",
        "trae",
        "antigravity",
        "codium",
    ] {
        let p = bin_dir.join(preferred);
        if p.is_file() {
            return Some(p);
        }
    }
    let entries = fs::read_dir(bin_dir).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') || name.contains("tunnel") {
            continue;
        }
        if p.is_file() {
            return Some(p);
        }
    }
    None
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
        fs::create_dir_all(dir.join("app/src/main/res/layout-land")).unwrap();
        fs::create_dir_all(dir.join("app/src/main/java/com/demo/shop/widget")).unwrap();
        fs::create_dir_all(dir.join("app/build/generated/res/layout")).unwrap();
        fs::create_dir_all(dir.join("feature-player/src/main/res/layout")).unwrap();
        fs::create_dir_all(dir.join("feature-player/src/main/java/com/demo/player")).unwrap();

        // Constraint reference appears BEFORE the actual android:id definition
        fs::write(
            dir.join("app/src/main/res/layout/activity_home.xml"),
            "<ConstraintLayout>\n  <View app:layout_constraintBottom_toTopOf=\"@id/tv_title\" />\n  <!-- android:id=\"@+id/tv_title\" -->\n  <TextView\n      android:id=\"@+id/tv_title\" />\n</ConstraintLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/res/layout-land/activity_home.xml"),
            "<LinearLayout>\n  <TextView android:id=\"@+id/tv_title\" />\n</LinearLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/build/generated/res/layout/activity_home.xml"),
            "<FrameLayout android:id=\"@+id/tv_title\" />\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/java/com/demo/shop/widget/PriceBadgeView.kt"),
            "package com.demo.shop.widget\n// class PriceBadgeView comment\nclass PriceBadgeViewModel\nclass PriceBadgeView : View()\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/java/com/demo/shop/BuySection.kt"),
            "package com.demo.shop\n\n@Composable\nfun BuyNowButton() {}\n",
        )
        .unwrap();
        fs::write(
            dir.join("feature-player/src/main/java/com/demo/player/PlayerFragment.kt"),
            "package com.demo.player\nclass PlayerFragment\n",
        )
        .unwrap();
        fs::write(
            dir.join("feature-player/src/main/res/layout/item_row.xml"),
            "<LinearLayout><TextView android:id=\"@+id/tv_row\" /></LinearLayout>\n",
        )
        .unwrap();
        fs::write(
            dir.join("app/src/main/res/layout/item_row.xml"),
            "<LinearLayout><TextView android:id=\"@+id/tv_row\" /></LinearLayout>\n",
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
    fn resolves_xml_id_ignoring_constraint_refs_and_build_dir() {
        let root = make_temp_project("xml");
        let idx = SourceIndex::build(&root);
        let mut node = base_node();
        node.source_layout_res = Some("activity_home".into());
        node.res_id_name = Some("tv_title".into());

        let loc = idx
            .resolve_node_source(&node, None)
            .expect("should find layout");
        assert!(
            loc.path
                .ends_with("app/src/main/res/layout/activity_home.xml")
        );
        // Line 5 is the real `android:id="@+id/tv_title"`, NOT line 2 constraint ref or line 3 comment
        assert_eq!(loc.line, 5);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolves_custom_view_prefix_collision_anonymous_and_multimodule() {
        let root = make_temp_project("custom_compose");
        let idx = SourceIndex::build(&root);

        // Skips comment on line 2 and PriceBadgeViewModel on line 3 -> hits line 4!
        let loc_custom = idx
            .resolve_class_fqcn("com.demo.shop.widget.PriceBadgeView$1", "Class")
            .expect("should resolve anonymous subclass");
        assert!(loc_custom.path.ends_with("PriceBadgeView.kt"));
        assert_eq!(loc_custom.line, 4);

        // Kotlin top-level *Kt class maps to BuySection.kt
        let loc_kt = idx
            .resolve_class_fqcn("com.demo.shop.BuySectionKt", "Class")
            .expect("should resolve *Kt top-level file");
        assert!(loc_kt.path.ends_with("BuySection.kt"));

        // Multi-module disambiguation via owner_fqcn
        let mut row_node = base_node();
        row_node.source_layout_res = Some("item_row".into());
        row_node.res_id_name = Some("tv_row".into());
        let loc_mod = idx
            .resolve_node_source(&row_node, Some("com.demo.player.PlayerFragment"))
            .expect("should resolve in feature-player");
        assert!(
            loc_mod
                .path
                .ends_with("feature-player/src/main/res/layout/item_row.xml")
        );

        // Relative activity name normalization
        assert_eq!(
            normalize_fqcn("com.demo.shop/.MainActivity"),
            "com.demo.shop.MainActivity"
        );
        assert_eq!(
            normalize_fqcn("com.demo.shop/com.demo.shop.MainActivity"),
            "com.demo.shop.MainActivity"
        );

        // VS Code CLI skips .DS_Store
        let fake_app = root.join("FakeCode.app");
        let bin_dir = fake_app.join("Contents/Resources/app/bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::write(bin_dir.join(".DS_Store"), "").unwrap();
        fs::write(bin_dir.join("code"), "#!/bin/sh\n").unwrap();
        let cli = find_vscode_family_cli(&fake_app).unwrap();
        assert_eq!(cli.file_name().unwrap(), "code");

        let _ = fs::remove_dir_all(&root);
    }
}
