use ignore::WalkBuilder;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

type XmlIdIndex = HashMap<String, Vec<(usize, usize)>>;
type TestTagIndex = HashMap<String, Vec<(usize, usize)>>;

/// Cached file-path index + lazily populated parallel XML `@+id/` & Kotlin `testTag` inverted indices.
/// `SourceIndex::build` reads ZERO XML/Kotlin files so cold indexing stays fast even on 3,000+ layout repos.
#[derive(Debug, Clone)]
pub struct SourceIndex {
    pub root: PathBuf,
    pub(crate) layouts: Vec<PathBuf>,
    pub(crate) layouts_by_name: HashMap<String, Vec<usize>>,
    xml_id_index: Arc<OnceLock<XmlIdIndex>>,
    kt_test_tag_index: Arc<OnceLock<TestTagIndex>>,
    pub(crate) code_files: Vec<PathBuf>,
    pub(crate) files_by_name: HashMap<String, Vec<usize>>,
    pub(crate) files_by_package_dir: HashMap<String, Vec<usize>>,
}

struct ThreadLocalCollector<'a> {
    shared_layouts: &'a Mutex<Vec<PathBuf>>,
    shared_code: &'a Mutex<Vec<PathBuf>>,
    local_layouts: Vec<PathBuf>,
    local_code: Vec<PathBuf>,
}

impl Drop for ThreadLocalCollector<'_> {
    fn drop(&mut self) {
        if !self.local_layouts.is_empty()
            && let Ok(mut g) = self.shared_layouts.lock()
        {
            g.append(&mut self.local_layouts);
        }
        if !self.local_code.is_empty()
            && let Ok(mut g) = self.shared_code.lock()
        {
            g.append(&mut self.local_code);
        }
    }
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
                    let mut collector = ThreadLocalCollector {
                        shared_layouts: &layout_paths,
                        shared_code: &code_paths,
                        local_layouts: Vec::new(),
                        local_code: Vec::new(),
                    };
                    Box::new(move |res| {
                        let Ok(entry) = res else {
                            return ignore::WalkState::Continue;
                        };
                        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                            return ignore::WalkState::Continue;
                        }
                        let path = entry.into_path();
                        if is_layout_or_menu_xml(&path) {
                            collector.local_layouts.push(path);
                        } else if matches!(
                            path.extension().and_then(|s| s.to_str()),
                            Some("kt" | "java")
                        ) {
                            collector.local_code.push(path);
                        }
                        ignore::WalkState::Continue
                    })
                });
        }

        let mut layouts = layout_paths.into_inner().unwrap_or_default();
        // Sort without cloning PathBufs so `src/main` canonical `res/layout/` always wins
        layouts.sort_by(|a, b| {
            let ka = (
                !is_layout_dir(a),
                !is_main_source_set(a),
                !is_primary_layout_dir(a),
            );
            let kb = (
                !is_layout_dir(b),
                !is_main_source_set(b),
                !is_primary_layout_dir(b),
            );
            ka.cmp(&kb).then_with(|| a.cmp(b))
        });

        let mut layouts_by_name: HashMap<String, Vec<usize>> =
            HashMap::with_capacity(layouts.len());
        for (idx, path) in layouts.iter().enumerate() {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                layouts_by_name
                    .entry(fname.to_string())
                    .or_default()
                    .push(idx);
            }
        }

        let mut code_files = code_paths.into_inner().unwrap_or_default();
        code_files.sort();
        let mut files_by_name: HashMap<String, Vec<usize>> =
            HashMap::with_capacity(code_files.len());
        let mut files_by_package_dir: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, path) in code_files.iter().enumerate() {
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                files_by_name
                    .entry(fname.to_string())
                    .or_default()
                    .push(idx);
            }
            if let Some(pkg_rel) = extract_package_dir(path) {
                files_by_package_dir.entry(pkg_rel).or_default().push(idx);
            }
        }

        Self {
            root: project_root.to_path_buf(),
            layouts,
            layouts_by_name,
            xml_id_index: Arc::new(OnceLock::new()),
            kt_test_tag_index: Arc::new(OnceLock::new()),
            code_files,
            files_by_name,
            files_by_package_dir,
        }
    }

    /// Lazily builds the XML `@+id/` inverted index across parallel worker threads only when
    /// a lookup cannot be satisfied directly via `source_layout_res`.
    pub(crate) fn xml_id_index(&self) -> &XmlIdIndex {
        self.xml_id_index
            .get_or_init(|| build_xml_id_index_parallel(&self.layouts))
    }

    /// Lazily builds the Kotlin `testTag("...")` inverted index across parallel worker threads
    /// only when a Compose node's `testTag` is not found in its `owner_fqcn` file.
    pub(crate) fn kt_test_tag_index(&self) -> &TestTagIndex {
        self.kt_test_tag_index
            .get_or_init(|| build_kt_test_tag_index_parallel(&self.code_files))
    }

    #[cfg(test)]
    pub(crate) fn is_xml_id_index_initialized(&self) -> bool {
        self.xml_id_index.get().is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_kt_test_tag_index_initialized(&self) -> bool {
        self.kt_test_tag_index.get().is_some()
    }
}

fn build_kt_test_tag_index_parallel(code_files: &[PathBuf]) -> TestTagIndex {
    let kt_entries: Vec<(usize, &PathBuf)> = code_files
        .iter()
        .enumerate()
        .filter(|(_, p)| p.extension().and_then(|s| s.to_str()) == Some("kt"))
        .collect();
    if kt_entries.is_empty() {
        return HashMap::new();
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(kt_entries.len());
    if workers <= 1 || kt_entries.len() < 32 {
        let mut index = HashMap::new();
        for (file_idx, path) in kt_entries {
            if let Ok(content) = fs::read_to_string(path) {
                index_kt_test_tags(&content, file_idx, &mut index);
            }
        }
        return index;
    }

    let chunk_size = kt_entries.len().div_ceil(workers);
    let partials: Vec<TestTagIndex> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in kt_entries.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = HashMap::new();
                for &(file_idx, path) in chunk {
                    if let Ok(content) = fs::read_to_string(path) {
                        index_kt_test_tags(&content, file_idx, &mut local);
                    }
                }
                local
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    let mut merged: TestTagIndex = HashMap::new();
    for partial in partials {
        for (k, mut v) in partial {
            merged.entry(k).or_default().append(&mut v);
        }
    }
    merged
}

fn index_kt_test_tags(content: &str, file_idx: usize, index: &mut TestTagIndex) {
    let mut in_block_comment = false;
    for (line_idx, raw_line) in content.lines().enumerate() {
        let mut line = raw_line.trim();
        if in_block_comment {
            if let Some(end) = line.find("*/") {
                in_block_comment = false;
                line = line[end + 2..].trim();
            } else {
                continue;
            }
        }
        if let Some(start) = line.find("/*") {
            if let Some(end) = line[start + 2..].find("*/") {
                let before = line[..start].trim();
                line = if !before.is_empty() {
                    before
                } else {
                    line[start + 2 + end + 2..].trim()
                };
            } else {
                in_block_comment = true;
                line = line[..start].trim();
            }
        }
        if let Some(comment) = line.find("//") {
            line = line[..comment].trim();
        }
        if line.is_empty() {
            continue;
        }
        let mut search = line;
        while let Some(pos) = search.find("testTag(") {
            let mut rest = search[pos + "testTag(".len()..].trim_start();
            if let Some(after_named) = rest.strip_prefix("tag")
                && let Some(after_eq) = after_named.trim_start().strip_prefix('=')
            {
                rest = after_eq.trim_start();
            }
            if let Some(quoted) = rest.strip_prefix('"')
                && let Some(end_q) = quoted.find('"')
            {
                let tag = &quoted[..end_q];
                if !tag.is_empty() {
                    index
                        .entry(tag.to_string())
                        .or_default()
                        .push((file_idx, line_idx + 1));
                }
                search = &quoted[end_q + 1..];
                continue;
            }
            search = &search[pos + "testTag(".len()..];
        }
    }
}

fn build_xml_id_index_parallel(layouts: &[PathBuf]) -> XmlIdIndex {
    if layouts.is_empty() {
        return HashMap::new();
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(layouts.len());
    if workers <= 1 || layouts.len() < 32 {
        let mut index = HashMap::new();
        for (idx, path) in layouts.iter().enumerate() {
            if let Ok(content) = fs::read_to_string(path) {
                index_xml_ids(&content, idx, &mut index);
            }
        }
        return index;
    }

    let chunk_size = layouts.len().div_ceil(workers);
    let partials: Vec<HashMap<String, Vec<(usize, usize)>>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for (chunk_idx, chunk) in layouts.chunks(chunk_size).enumerate() {
            let base = chunk_idx * chunk_size;
            handles.push(scope.spawn(move || {
                let mut local = HashMap::new();
                for (offset, path) in chunk.iter().enumerate() {
                    if let Ok(content) = fs::read_to_string(path) {
                        index_xml_ids(&content, base + offset, &mut local);
                    }
                }
                local
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    let mut merged: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for partial in partials {
        for (k, mut v) in partial {
            merged.entry(k).or_default().append(&mut v);
        }
    }
    merged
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
