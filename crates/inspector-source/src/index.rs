use ignore::WalkBuilder;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Cached file-path + XML `@+id/` inverted index for an Android workspace.
/// Stores each absolute path once inside `layouts` / `code_files` to halve memory usage.
#[derive(Debug, Clone)]
pub struct SourceIndex {
    pub root: PathBuf,
    pub(crate) layouts: Vec<PathBuf>,
    pub(crate) layouts_by_name: HashMap<String, Vec<usize>>,
    pub(crate) xml_id_index: HashMap<String, Vec<(usize, usize)>>,
    pub(crate) code_files: Vec<PathBuf>,
    pub(crate) files_by_name: HashMap<String, Vec<usize>>,
    pub(crate) package_dirs: HashSet<String>,
}

impl SourceIndex {
    pub fn build(project_root: &Path) -> Self {
        let layout_paths = Mutex::new(Vec::<PathBuf>::new());
        let code_paths = Mutex::new(Vec::<PathBuf>::new());

        if project_root.is_dir() {
            let root_owned = project_root.to_path_buf();
            WalkBuilder::new(project_root)
                .hidden(true)
                .git_ignore(true)
                .filter_entry(move |e| {
                    let is_dir = e.file_type().is_some_and(|ft| ft.is_dir());
                    if !is_dir {
                        return true;
                    }
                    let name = e.file_name().to_string_lossy();
                    if matches!(
                        name.as_ref(),
                        ".gradle"
                            | ".git"
                            | ".idea"
                            | "target"
                            | "node_modules"
                            | "captures"
                            | ".cxx"
                            | "out"
                            | "buck-out"
                            | "buildSrc"
                            | "testFixtures"
                    ) || name.starts_with("bazel-")
                    {
                        return false;
                    }
                    if let Ok(rel) = e.path().strip_prefix(&root_owned) {
                        // Skip test source sets inside modules (`src/test`, `src/androidTest`)
                        if matches!(name.as_ref(), "test" | "androidTest")
                            && rel
                                .parent()
                                .and_then(Path::file_name)
                                .is_some_and(|p| p == "src")
                        {
                            return false;
                        }
                        // Skip Gradle module `build/` outputs, but keep `src/.../build/` packages
                        if name == "build" {
                            return rel.components().any(|c| c.as_os_str() == "src");
                        }
                    }
                    true
                })
                .build_parallel()
                .run(|| {
                    let layout_paths = &layout_paths;
                    let code_paths = &code_paths;
                    Box::new(move |res| {
                        let Ok(entry) = res else {
                            return ignore::WalkState::Continue;
                        };
                        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                            return ignore::WalkState::Continue;
                        }
                        let path = entry.into_path();
                        if is_layout_or_menu_xml(&path) {
                            if let Ok(mut g) = layout_paths.lock() {
                                g.push(path);
                            }
                        } else if matches!(
                            path.extension().and_then(|s| s.to_str()),
                            Some("kt" | "java")
                        ) && let Ok(mut g) = code_paths.lock()
                        {
                            g.push(path);
                        }
                        ignore::WalkState::Continue
                    })
                });
        }

        let mut layouts = layout_paths.into_inner().unwrap_or_default();
        // Sort so `src/main` canonical `res/layout/` always beats variants and `res/menu/`
        layouts.sort_by_key(|p| {
            (
                !is_layout_dir(p),
                !is_main_source_set(p),
                !is_primary_layout_dir(p),
                p.clone(),
            )
        });

        let mut layouts_by_name: HashMap<String, Vec<usize>> = HashMap::new();
        let mut xml_id_index: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (idx, path) in layouts.iter().enumerate() {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                layouts_by_name
                    .entry(fname.to_string())
                    .or_default()
                    .push(idx);
            }
            if let Ok(content) = fs::read_to_string(path) {
                index_xml_ids(&content, idx, &mut xml_id_index);
            }
        }

        let mut code_files = code_paths.into_inner().unwrap_or_default();
        code_files.sort();
        let mut files_by_name: HashMap<String, Vec<usize>> = HashMap::new();
        let mut package_dirs: HashSet<String> = HashSet::new();
        for (idx, path) in code_files.iter().enumerate() {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                files_by_name
                    .entry(fname.to_string())
                    .or_default()
                    .push(idx);
            }
            if let Some(pkg_rel) = extract_package_dir(path) {
                package_dirs.insert(pkg_rel);
            }
        }

        Self {
            root: project_root.to_path_buf(),
            layouts,
            layouts_by_name,
            xml_id_index,
            code_files,
            files_by_name,
            package_dirs,
        }
    }
}

pub(crate) fn is_primary_layout_dir(path: &Path) -> bool {
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        == Some("layout")
}

pub(crate) fn is_layout_dir(path: &Path) -> bool {
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|dir| dir == "layout" || dir.starts_with("layout-"))
}

pub(crate) fn is_main_source_set(path: &Path) -> bool {
    let mut prev = None;
    for comp in path.components() {
        let name = comp.as_os_str();
        if prev == Some(std::ffi::OsStr::new("src")) && name == "main" {
            return true;
        }
        prev = Some(name);
    }
    false
}

fn is_layout_or_menu_xml(path: &Path) -> bool {
    if path.extension().and_then(|s| s.to_str()) != Some("xml") {
        return false;
    }
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|dir| {
            dir == "layout"
                || dir.starts_with("layout-")
                || dir == "menu"
                || dir.starts_with("menu-")
        })
}

fn extract_package_dir(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    let mut segs: Vec<&str> = Vec::new();
    let mut found_src_root = false;
    for comp in parent.components() {
        let s = comp.as_os_str().to_str()?;
        if found_src_root {
            segs.push(s);
        } else if matches!(s, "java" | "kotlin") {
            found_src_root = true;
        }
    }
    if found_src_root && !segs.is_empty() {
        Some(segs.join(std::path::MAIN_SEPARATOR_STR))
    } else {
        None
    }
}

fn index_xml_ids(content: &str, file_idx: usize, index: &mut HashMap<String, Vec<(usize, usize)>>) {
    let mut in_comment = false;
    for (line_idx, line) in content.lines().enumerate() {
        let cleaned = strip_xml_comments(line, &mut in_comment);
        if cleaned.is_empty() {
            continue;
        }
        let mut search = cleaned;
        while let Some(pos) = search.find("@+id/") {
            let rest = &search[pos + 5..];
            let end = rest
                .find(|c: char| !c.is_alphanumeric() && c != '_' && c != '.')
                .unwrap_or(rest.len());
            if end > 0 {
                let id_name = &rest[..end];
                index
                    .entry(id_name.to_string())
                    .or_default()
                    .push((file_idx, line_idx + 1));
            }
            search = &rest[end..];
        }
    }
}

pub(crate) fn strip_xml_comments<'a>(mut line: &'a str, in_comment: &mut bool) -> &'a str {
    if *in_comment {
        if let Some(end) = line.find("-->") {
            *in_comment = false;
            line = &line[end + 3..];
        } else {
            return "";
        }
    }
    let trimmed = line.trim();
    if let Some(start) = trimmed.find("<!--") {
        if let Some(end) = trimmed[start + 4..].find("-->") {
            // Single-line comment: keep prefix before `<!--` only if non-empty
            let before = trimmed[..start].trim();
            if !before.is_empty() {
                return before;
            }
            return trimmed[start + 4 + end + 3..].trim();
        }
        *in_comment = true;
        return trimmed[..start].trim();
    }
    trimmed
}
