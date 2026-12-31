use crate::builder::{build_image_input, build_lazy_test_tag_map, build_lazy_xml_id_map};
use crate::cache::{
    FILE_FLAG_IS_LAYOUT_DIR, FILE_FLAG_IS_MAIN_SRC, FILE_FLAG_IS_PRIMARY_LAYOUT, FILE_FLAG_JAVA,
    FILE_FLAG_KOTLIN, FILE_FLAG_XML_LAYOUT, FILE_FLAG_XML_MENU, ImageBuildInput, Posting,
    atomic_write_cache, cache_file_path_for_root, encode_image_bytes, fnv1a_64,
};
use crate::cache_image::IndexImage;
use crate::incremental::{
    apply_single_path_change, apply_watch_batch, compact_and_persist_inner, verify_freshness_inner,
};
use crate::watcher::{FsWatcher, WatchEventBatch};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Strategy taken by background freshness validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreshnessStrategy {
    GitFastPath,
    DirMtimeScan,
}

/// Summary returned by `SourceIndex::verify_freshness`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreshnessReport {
    pub strategy: FreshnessStrategy,
    pub changed_dirs: usize,
    pub updated_files: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct OverlayFile {
    pub rel_path: String,
    pub file_name: String,
    pub pkg_dir: Option<String>,
    pub module_prefix: Option<String>,
    pub flags: u16,
    pub primary_decl_line: u16,
    pub xml_ids: Vec<(String, u32)>,
    pub test_tags: Vec<(String, u32)>,
    pub symbols: Vec<(String, u32)>,
}

#[derive(Debug, Default)]
pub(crate) struct OverlayDelta {
    pub tombstones: HashSet<u32>,
    pub files: HashMap<String, OverlayFile>,
    pub layout_by_name: HashMap<String, Vec<String>>,
    pub code_by_name: HashMap<String, Vec<String>>,
    pub by_pkg_dir: HashMap<String, Vec<String>>,
    pub xml_ids: HashMap<String, Vec<(String, u32)>>,
    pub test_tags: HashMap<String, Vec<(String, u32)>>,
    pub symbols: HashMap<String, Vec<(String, u32)>>,
    pub generation: u64,
    pub dirty_since_persist: bool,
}

impl OverlayDelta {
    pub(crate) fn remove_file_entries(&mut self, rel_path: &str) {
        let Some(old) = self.files.remove(rel_path) else {
            return;
        };
        if old.flags & (FILE_FLAG_XML_LAYOUT | FILE_FLAG_XML_MENU) != 0 {
            remove_vec_str(&mut self.layout_by_name, &old.file_name, rel_path);
        } else {
            remove_vec_str(&mut self.code_by_name, &old.file_name, rel_path);
        }
        if let Some(pkg) = &old.pkg_dir {
            remove_vec_str(&mut self.by_pkg_dir, pkg, rel_path);
        }
        for (id, _) in &old.xml_ids {
            remove_vec_pair(&mut self.xml_ids, id, rel_path);
        }
        for (tag, _) in &old.test_tags {
            remove_vec_pair(&mut self.test_tags, tag, rel_path);
        }
        for (sym, _) in &old.symbols {
            remove_vec_pair(&mut self.symbols, sym, rel_path);
        }
    }

    pub(crate) fn insert_file(&mut self, file: OverlayFile) {
        let rel = file.rel_path.clone();
        if file.flags & (FILE_FLAG_XML_LAYOUT | FILE_FLAG_XML_MENU) != 0 {
            self.layout_by_name
                .entry(file.file_name.clone())
                .or_default()
                .push(rel.clone());
        } else {
            self.code_by_name
                .entry(file.file_name.clone())
                .or_default()
                .push(rel.clone());
        }
        if let Some(pkg) = &file.pkg_dir {
            self.by_pkg_dir
                .entry(pkg.clone())
                .or_default()
                .push(rel.clone());
        }
        for (id, line) in &file.xml_ids {
            self.xml_ids
                .entry(id.clone())
                .or_default()
                .push((rel.clone(), *line));
        }
        for (tag, line) in &file.test_tags {
            self.test_tags
                .entry(tag.clone())
                .or_default()
                .push((rel.clone(), *line));
        }
        for (sym, line) in &file.symbols {
            self.symbols
                .entry(sym.clone())
                .or_default()
                .push((rel.clone(), *line));
        }
        self.files.insert(rel, file);
    }

    pub(crate) fn clear_after_compaction(&mut self) {
        self.tombstones.clear();
        self.files.clear();
        self.layout_by_name.clear();
        self.code_by_name.clear();
        self.by_pkg_dir.clear();
        self.xml_ids.clear();
        self.test_tags.clear();
        self.symbols.clear();
        self.dirty_since_persist = false;
    }

    pub(crate) fn estimated_heap_bytes(&self) -> usize {
        let mut bytes = self.tombstones.capacity() * std::mem::size_of::<u32>();
        for (k, v) in &self.files {
            bytes += k.capacity()
                + v.rel_path.capacity()
                + v.file_name.capacity()
                + v.pkg_dir.as_ref().map_or(0, String::capacity)
                + v.module_prefix.as_ref().map_or(0, String::capacity)
                + (v.xml_ids.len() + v.test_tags.len() + v.symbols.len()) * 32
                + std::mem::size_of::<OverlayFile>();
        }
        bytes
    }
}

fn remove_vec_str(map: &mut HashMap<String, Vec<String>>, key: &str, rel_path: &str) {
    if let Some(vec) = map.get_mut(key) {
        vec.retain(|p| p != rel_path);
        if vec.is_empty() {
            map.remove(key);
        }
    }
}

fn remove_vec_pair(map: &mut HashMap<String, Vec<(String, u32)>>, key: &str, rel_path: &str) {
    if let Some(vec) = map.get_mut(key) {
        vec.retain(|(p, _)| p != rel_path);
        if vec.is_empty() {
            map.remove(key);
        }
    }
}

#[derive(Debug)]
pub(crate) struct IndexState {
    pub base: IndexImage,
    pub overlay: OverlayDelta,
}

#[derive(Debug)]
pub(crate) struct SourceIndexInner {
    pub root: PathBuf,
    pub canonical_root: PathBuf,
    pub cache_path: Option<PathBuf>,
    pub state: RwLock<IndexState>,
    pub lazy_xml_ids: OnceLock<HashMap<String, Vec<Posting>>>,
    pub lazy_test_tags: OnceLock<HashMap<String, Vec<Posting>>>,
    pub watcher: Mutex<Option<FsWatcher>>,
    pub freshness_checked: AtomicBool,
}

/// Persistent, `mmap`-backed, incrementally updated source index for Android repositories
/// (scales cleanly to 200,000+ files with `< 2 ms` warm load and `< 25 MB` memory).
#[derive(Debug, Clone)]
pub struct SourceIndex {
    pub root: PathBuf,
    pub(crate) inner: Arc<SourceIndexInner>,
}

impl SourceIndex {
    /// Cold path-only build (does not eagerly read XML/Kotlin files until queried; does not touch
    /// disk cache). Preserves full compatibility for one-shot callers and unit tests.
    pub fn build(project_root: &Path) -> Self {
        let canonical_root = canonicalize_root(project_root);
        let root_hash = fnv1a_64(canonical_root.to_string_lossy().as_bytes());
        let input = build_image_input(project_root, &canonical_root, root_hash, false);
        let bytes = encode_image_bytes(input).unwrap_or_default();
        let base =
            IndexImage::from_owned(bytes, root_hash).unwrap_or_else(|_| empty_image(root_hash));
        Self::from_image(project_root.to_path_buf(), canonical_root, None, base)
    }

    /// Attempts a zero-copy `mmap` load from `idx-<hash>-v1.bin` without falling back to a build.
    pub fn open_cached_only(project_root: &Path) -> io::Result<Self> {
        let canonical_root = canonicalize_root(project_root);
        let root_hash = fnv1a_64(canonical_root.to_string_lossy().as_bytes());
        let cache_path = cache_file_path_for_root(&canonical_root).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "cache directory unavailable")
        })?;
        let base = IndexImage::load_mmap(&cache_path, root_hash)?;
        Ok(Self::from_image(
            project_root.to_path_buf(),
            canonical_root,
            Some(cache_path),
            base,
        ))
    }

    /// Loads the persisted `mmap` cache if valid; otherwise safely discards any corrupted or
    /// incompatible cache, performs a full SIMD build, atomically persists `idx-<hash>-v1.bin`,
    /// and maps it read-only.
    pub fn open_or_build(project_root: &Path) -> Self {
        Self::open_or_build_with_origin(project_root).0
    }

    /// Like `open_or_build`, also returning `true` when loaded directly from an existing disk cache.
    pub(crate) fn open_or_build_with_origin(project_root: &Path) -> (Self, bool) {
        let canonical_root = canonicalize_root(project_root);
        let root_hash = fnv1a_64(canonical_root.to_string_lossy().as_bytes());
        let cache_path = cache_file_path_for_root(&canonical_root);
        if let Some(ref cp) = cache_path {
            match IndexImage::load_mmap(cp, root_hash) {
                Ok(base) => {
                    return (
                        Self::from_image(
                            project_root.to_path_buf(),
                            canonical_root,
                            cache_path,
                            base,
                        ),
                        true,
                    );
                }
                Err(_) if cp.exists() => {
                    let _ = fs::remove_file(cp);
                }
                Err(_) => {}
            }
        }
        (
            Self::build_and_persist_inner(project_root, canonical_root, root_hash, cache_path),
            false,
        )
    }

    /// Forces a fresh full SIMD scan (ignoring any existing disk cache) and atomically writes a
    /// new `idx-<hash>-v1.bin`.
    pub fn build_and_persist(project_root: &Path) -> Self {
        let canonical_root = canonicalize_root(project_root);
        let root_hash = fnv1a_64(canonical_root.to_string_lossy().as_bytes());
        let cache_path = cache_file_path_for_root(&canonical_root);
        if let Some(ref cp) = cache_path {
            let _ = fs::remove_file(cp);
        }
        Self::build_and_persist_inner(project_root, canonical_root, root_hash, cache_path)
    }

    fn build_and_persist_inner(
        project_root: &Path,
        canonical_root: PathBuf,
        root_hash: u64,
        cache_path: Option<PathBuf>,
    ) -> Self {
        let input = build_image_input(project_root, &canonical_root, root_hash, true);
        let bytes = encode_image_bytes(input).unwrap_or_default();
        let base = if let Some(ref cp) = cache_path
            && atomic_write_cache(cp, &bytes).is_ok()
        {
            drop(bytes);
            IndexImage::load_mmap(cp, root_hash).unwrap_or_else(|_| empty_image(root_hash))
        } else {
            IndexImage::from_owned(bytes, root_hash).unwrap_or_else(|_| empty_image(root_hash))
        };
        Self::from_image(project_root.to_path_buf(), canonical_root, cache_path, base)
    }

    fn from_image(
        root: PathBuf,
        canonical_root: PathBuf,
        cache_path: Option<PathBuf>,
        base: IndexImage,
    ) -> Self {
        let inner = Arc::new(SourceIndexInner {
            root: root.clone(),
            canonical_root,
            cache_path,
            state: RwLock::new(IndexState {
                base,
                overlay: OverlayDelta::default(),
            }),
            lazy_xml_ids: OnceLock::new(),
            lazy_test_tags: OnceLock::new(),
            watcher: Mutex::new(None),
            freshness_checked: AtomicBool::new(false),
        });
        Self { root, inner }
    }

    /// Starts the native OS file watcher (macOS FSEvents) for live incremental updates.
    pub fn start_watching(&self) -> bool {
        let mut guard = self.inner.watcher.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(FsWatcher::is_active) {
            return true;
        }
        let weak = Arc::downgrade(&self.inner);
        let cb = Arc::new(move |batch: WatchEventBatch| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            apply_watch_batch(&inner, batch);
        });
        if let Some(watcher) = FsWatcher::start(&self.inner.canonical_root, cb) {
            *guard = Some(watcher);
            true
        } else {
            false
        }
    }

    /// Explicitly stops the OS file watcher (also runs automatically when the last clone drops).
    pub fn stop_watching(&self) {
        let mut guard = self.inner.watcher.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut w) = guard.take() {
            w.stop();
        }
    }

    pub fn is_watching(&self) -> bool {
        let guard = self.inner.watcher.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().is_some_and(FsWatcher::is_active)
    }

    /// Applies an incremental create/modify/delete update for a single path in `< 3 ms`.
    pub fn apply_file_change(&self, path: &Path) -> bool {
        apply_single_path_change(&self.inner, path, true)
    }

    /// Runs the two-tier freshness verifier (`.git/HEAD`+`index` fast path, else parallel dir `mtime`).
    pub fn verify_freshness(&self) -> FreshnessReport {
        verify_freshness_inner(&self.inner)
    }

    /// Spawns a non-blocking background freshness verification task holding only a `Weak` handle.
    pub fn spawn_background_freshness_check(&self) {
        if self.inner.freshness_checked.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        let _ = std::thread::Builder::new()
            .name("aui-source-verify".into())
            .spawn(move || {
                if let Some(inner) = weak.upgrade() {
                    let _ = verify_freshness_inner(&inner);
                }
            });
    }

    /// Compacts any pending incremental overlay back into the persisted `idx-<hash>-v1.bin`
    /// atomically without re-reading unchanged files on disk.
    pub fn compact_and_persist(&self) -> io::Result<()> {
        compact_and_persist_inner(&self.inner)
    }

    pub fn is_mmap_backed(&self) -> bool {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        guard.base.is_mmap()
    }

    pub fn file_count(&self) -> usize {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        guard
            .base
            .file_count()
            .saturating_sub(guard.overlay.tombstones.len())
            + guard.overlay.files.len()
    }

    pub fn cache_byte_len(&self) -> usize {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        guard.base.byte_len()
    }

    pub fn estimated_memory_bytes(&self) -> usize {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        let mut total = guard.base.byte_len()
            + guard.overlay.estimated_heap_bytes()
            + std::mem::size_of::<SourceIndexInner>();
        if let Some(lazy) = self.inner.lazy_xml_ids.get() {
            total += lazy.len() * 48;
        }
        if let Some(lazy) = self.inner.lazy_test_tags.get() {
            total += lazy.len() * 48;
        }
        total
    }

    pub fn overlay_generation(&self) -> u64 {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        guard.overlay.generation
    }

    pub(crate) fn lazy_xml_id_map(&self) -> &HashMap<String, Vec<Posting>> {
        self.inner.lazy_xml_ids.get_or_init(|| {
            let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            build_lazy_xml_id_map(&self.inner.canonical_root, &guard.base)
        })
    }

    pub(crate) fn lazy_test_tag_map(&self) -> &HashMap<String, Vec<Posting>> {
        self.inner.lazy_test_tags.get_or_init(|| {
            let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            build_lazy_test_tag_map(&self.inner.canonical_root, &guard.base)
        })
    }

    #[cfg(test)]
    pub(crate) fn is_xml_id_index_initialized(&self) -> bool {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        guard.base.has_xml_id_index() || self.inner.lazy_xml_ids.get().is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_kt_test_tag_index_initialized(&self) -> bool {
        let guard = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        guard.base.has_test_tag_index() || self.inner.lazy_test_tags.get().is_some()
    }
}

pub(crate) fn canonicalize_root(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

fn empty_image(root_hash: u64) -> IndexImage {
    let bytes = encode_image_bytes(ImageBuildInput {
        root_hash,
        ..Default::default()
    })
    .expect("encoding empty index image must succeed");
    IndexImage::from_owned(bytes, root_hash).expect("empty index image must validate")
}

pub(crate) fn to_rel_slash(inner: &SourceIndexInner, path: &Path) -> Option<String> {
    let rel = if path.is_relative() {
        path
    } else if let Ok(r) = path.strip_prefix(&inner.canonical_root) {
        r
    } else if let Ok(r) = path.strip_prefix(&inner.root) {
        r
    } else {
        return None;
    };
    let mut parts = Vec::new();
    for c in rel.components() {
        if let std::path::Component::Normal(os) = c {
            parts.push(os.to_str()?);
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

pub(crate) fn is_ignored_dir_name(name: &str) -> bool {
    matches!(
        name,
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
}

/// Shared ignore predicate ensuring incremental updates and directory rescans obey the exact
/// same build/test/hidden skip rules as `WalkBuilder`.
pub(crate) fn is_ignored_rel_path(rel_slash: &str) -> bool {
    let mut saw_src = false;
    let mut prev = "";
    let mut parts = rel_slash.split('/').peekable();
    while let Some(seg) = parts.next() {
        let is_file = parts.peek().is_none();
        if !is_file {
            if seg.starts_with('.') || is_ignored_dir_name(seg) {
                return true;
            }
            if prev == "src" && matches!(seg, "test" | "androidTest") {
                return true;
            }
            if seg == "build" && !saw_src {
                return true;
            }
            if seg == "src" {
                saw_src = true;
            }
        } else if seg.starts_with('.') {
            return true;
        }
        prev = seg;
    }
    false
}

pub(crate) fn classify_rel_file(dir_rel: &str, fname: &str) -> Option<u16> {
    let parent_name = dir_rel.rsplit('/').next().unwrap_or("");
    let is_main = is_main_source_set_str(dir_rel);
    if fname.ends_with(".xml") {
        let is_layout = parent_name == "layout" || parent_name.starts_with("layout-");
        let is_menu = parent_name == "menu" || parent_name.starts_with("menu-");
        if !is_layout && !is_menu {
            return None;
        }
        let mut flags = if is_layout {
            FILE_FLAG_XML_LAYOUT | FILE_FLAG_IS_LAYOUT_DIR
        } else {
            FILE_FLAG_XML_MENU
        };
        if is_main {
            flags |= FILE_FLAG_IS_MAIN_SRC;
        }
        if parent_name == "layout" {
            flags |= FILE_FLAG_IS_PRIMARY_LAYOUT;
        }
        Some(flags)
    } else if fname.ends_with(".kt") {
        let mut flags = FILE_FLAG_KOTLIN;
        if is_main {
            flags |= FILE_FLAG_IS_MAIN_SRC;
        }
        Some(flags)
    } else if fname.ends_with(".java") {
        let mut flags = FILE_FLAG_JAVA;
        if is_main {
            flags |= FILE_FLAG_IS_MAIN_SRC;
        }
        Some(flags)
    } else {
        None
    }
}

fn is_main_source_set_str(dir_rel: &str) -> bool {
    let mut prev = "";
    for seg in dir_rel.split('/') {
        if prev == "src" && seg == "main" {
            return true;
        }
        prev = seg;
    }
    false
}

/// Extracts `(pkg_off, pkg_len)` relative to `dir_rel` for segments following `/java/` or `/kotlin/`.
pub(crate) fn compute_dir_pkg_span(dir_rel: &str) -> (u16, u16) {
    let mut offset = 0usize;
    for seg in dir_rel.split('/') {
        let seg_end = offset + seg.len();
        if matches!(seg, "java" | "kotlin") && seg_end + 1 < dir_rel.len() {
            let pkg_start = seg_end + 1;
            let pkg_len = dir_rel.len() - pkg_start;
            if let (Ok(off), Ok(len)) = (u16::try_from(pkg_start), u16::try_from(pkg_len)) {
                return (off, len);
            }
            return (0, 0);
        }
        offset = seg_end + 1;
    }
    (0, 0)
}

/// Extracts the byte length of the module prefix (path before `/src`) inside `dir_rel`.
pub(crate) fn compute_dir_module_len(dir_rel: &str) -> u16 {
    let mut offset = 0usize;
    for seg in dir_rel.split('/') {
        if seg == "src" && offset > 0 {
            return u16::try_from(offset - 1).unwrap_or(0);
        }
        offset += seg.len() + 1;
    }
    0
}
