use crate::cache::{
    FILE_FLAG_IS_LAYOUT_DIR, FILE_FLAG_IS_MAIN_SRC, FILE_FLAG_IS_PRIMARY_LAYOUT, FILE_FLAG_KOTLIN,
    Posting,
};
use crate::index::{OverlayFile, SourceIndex};
use crate::scanner::{
    count_file_lines, file_declares_package, find_class_decl_line, find_resource_id_usage_line,
    find_test_tag_line, find_xml_id_line,
};
use inspector_protocol::{NodeKind, NodeSourceRef};
use std::path::{Path, PathBuf};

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
        || class_name.starts_with("kotlin.")
        || class_name.starts_with("kotlinx.")
        || class_name.starts_with("com.airbnb.lottie.")
        || class_name.starts_with("com.bumptech.glide.")
        || class_name.starts_with("com.squareup.")
        || class_name.starts_with("coil.")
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

fn overlay_layout_priority(ov: &OverlayFile) -> i32 {
    let mut score = 0;
    if ov.flags & FILE_FLAG_IS_LAYOUT_DIR != 0 {
        score += 8;
    }
    if ov.flags & FILE_FLAG_IS_MAIN_SRC != 0 {
        score += 4;
    }
    if ov.flags & FILE_FLAG_IS_PRIMARY_LAYOUT != 0 {
        score += 2;
    }
    score
}

impl SourceIndex {
    /// Resolves the best matching local source file and 1-based line number for a node,
    /// using optional `owner_fqcn` (enclosing Activity/Fragment) for multi-module disambiguation.
    pub fn resolve_node_source<'a>(
        &self,
        node: impl Into<NodeSourceRef<'a>>,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        self.resolve_node_source_with_ancestors(node, &[], owner_fqcn)
    }

    /// Resolves source location for `node`, falling back up `ancestors` (nearest parent first)
    /// when `node` originates from a third-party/framework AAR layout not present locally.
    pub fn resolve_node_source_with_ancestors<'a>(
        &self,
        node: impl Into<NodeSourceRef<'a>>,
        ancestors: &[NodeSourceRef<'a>],
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        let node = node.into();
        let module_hint = owner_fqcn.and_then(|fqcn| self.module_prefix_rel_for_fqcn(fqcn));

        // 1. Compose nodes resolve direct compose_source / testTag, then backtrack ancestors
        // (nearest Compose parent or enclosing ComposeView XML), finally falling back to owner page.
        if node.kind == NodeKind::ComposeNode {
            if let Some(loc) =
                self.resolve_compose_node_direct(node, module_hint.as_deref(), owner_fqcn)
            {
                return Some(loc);
            }
            for &anc in ancestors {
                if anc.kind == NodeKind::ComposeNode {
                    if let Some(mut loc) =
                        self.resolve_compose_node_direct(anc, module_hint.as_deref(), owner_fqcn)
                    {
                        loc.reason = format!("祖先 {}", loc.reason);
                        return Some(loc);
                    }
                } else if let Some(mut loc) =
                    self.resolve_view_node_direct(anc, module_hint.as_deref(), None)
                {
                    loc.reason = format!(
                        "外层 View {} ({})",
                        anc.res_id_name
                            .map(|id| format!("@id/{id}"))
                            .unwrap_or_else(|| anc.simple_name.to_string()),
                        loc.reason
                    );
                    return Some(loc);
                }
            }
            if let Some(owner) = owner_fqcn
                && !is_framework_class(&normalize_fqcn(owner))
                && let Some(loc) = self.resolve_class_fqcn(owner, "Page")
            {
                return Some(loc);
            }
            return None;
        }

        // 2. Direct resolution on target node
        if let Some(loc) = self.resolve_view_node_direct(node, module_hint.as_deref(), owner_fqcn) {
            return Some(loc);
        }

        // 3. Ancestor fallback for third-party/AAR internal widgets
        let missing_layout_hint = node.source_layout_res;
        for &anc in ancestors {
            if let Some(mut loc) = self.resolve_view_node_direct(anc, module_hint.as_deref(), None)
            {
                if let Some(missing) = missing_layout_hint {
                    loc.reason = format!(
                        "第三方/系统布局 {missing}.xml 本地未找到，已定位父控件 {} ({})",
                        anc.res_id_name
                            .map(|id| format!("@id/{id}"))
                            .unwrap_or_else(|| anc.simple_name.to_string()),
                        loc.reason
                    );
                }
                return Some(loc);
            }
        }

        // 4. Owner Fragment/Activity fallback
        if let Some(owner) = owner_fqcn
            && !is_framework_class(&normalize_fqcn(owner))
            && let Some(mut loc) = self.resolve_class_fqcn(owner, "Page")
        {
            if let Some(res_id) = node.res_id_name
                && !res_id.starts_with("android:")
                && let Some(usage_line) = find_resource_id_usage_line(&loc.path, res_id)
            {
                loc.line = usage_line;
                loc.reason = format!("Owner R.id.{res_id} ({})", normalize_fqcn(owner));
            }
            return Some(loc);
        }

        None
    }

    fn resolve_view_node_direct(
        &self,
        node: NodeSourceRef<'_>,
        module_hint: Option<&str>,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        if let Some(layout_res) = node.source_layout_res
            && !layout_res.starts_with("android:")
            && let Some(loc) = self.resolve_xml_layout(layout_res, node.res_id_name, module_hint)
        {
            return Some(loc);
        }

        if let Some(res_id) = node.res_id_name
            && !res_id.starts_with("android:")
            && let Some(loc) = self.resolve_xml_by_id(res_id, module_hint)
        {
            return Some(loc);
        }

        if let Some(frag) = node.fragment_name
            && let Some(loc) = self.resolve_class_fqcn(frag, "Fragment")
        {
            return Some(loc);
        }

        if !is_framework_class(node.class_name)
            && let Some(loc) = self.resolve_class_fqcn(node.class_name, "Class")
        {
            return Some(loc);
        }

        if let Some(owner) = owner_fqcn
            && let Some(res_id) = node.res_id_name
            && !res_id.starts_with("android:")
            && let Some(mut loc) = self.resolve_class_fqcn(owner, "Page")
            && let Some(usage_line) = find_resource_id_usage_line(&loc.path, res_id)
        {
            loc.line = usage_line;
            loc.reason = format!("R.id.{res_id} in {}", normalize_fqcn(owner));
            return Some(loc);
        }

        None
    }

    /// Resolves a Kotlin/Java symbol (class/interface/object or Compose `@Composable` function)
    /// directly from the persisted symbol table in O(log N) without scanning files on disk.
    pub fn resolve_symbol(&self, symbol: &str, owner_fqcn: Option<&str>) -> Option<SourceLocation> {
        if symbol.is_empty() {
            return None;
        }
        let module_hint = owner_fqcn.and_then(|fqcn| self.module_prefix_rel_for_fqcn(fqcn));
        let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        let mut best: Option<(i32, PathBuf, usize)> = None;

        let check_tomb = !state.overlay.tombstones.is_empty();
        state.base.lookup_symbol_postings(symbol, |p| {
            if check_tomb && state.overlay.tombstones.contains(&p.file_id) {
                return;
            }
            if let Some(meta) = state.base.file_meta(p.file_id)
                && let Some(dir) = state.base.dir_meta(meta.dir_id)
                && let Some(full) = state.base.file_full_path(&self.root, p.file_id)
            {
                let mut score = if meta.is_kotlin() { 2 } else { 1 };
                if meta.is_main_source_set() {
                    score += 4;
                }
                if let Some(mh) = module_hint.as_deref()
                    && state.base.dir_module_prefix(&dir) == Some(mh)
                {
                    score += 10;
                }
                if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    best = Some((score, full, p.line_no as usize));
                }
            }
        });

        if let Some(hits) = state.overlay.symbols.get(symbol) {
            for (rel, line) in hits {
                if let Some(ov) = state.overlay.files.get(rel) {
                    let mut score = if ov.flags & FILE_FLAG_KOTLIN != 0 {
                        2
                    } else {
                        1
                    };
                    if ov.flags & FILE_FLAG_IS_MAIN_SRC != 0 {
                        score += 4;
                    }
                    if let Some(mh) = module_hint.as_deref()
                        && ov.module_prefix.as_deref() == Some(mh)
                    {
                        score += 10;
                    }
                    if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                        best = Some((score, self.root.join(rel), *line as usize));
                    }
                }
            }
        }

        best.map(|(_, path, line)| SourceLocation {
            path,
            line: line.max(1),
            reason: format!("Symbol: {symbol}"),
        })
    }

    pub fn resolve_class_fqcn(&self, raw_fqcn: &str, label: &str) -> Option<SourceLocation> {
        let fqcn = normalize_fqcn(raw_fqcn);
        if fqcn.is_empty() || is_framework_class(&fqcn) {
            return None;
        }
        let dollar_parts: Vec<&str> = fqcn.split('$').collect();
        let outer_fqcn = *dollar_parts.first()?;
        let outer_simple = outer_fqcn.rsplit('.').next()?;
        let named_inner = dollar_parts[1..]
            .iter()
            .rev()
            .copied()
            .find(|seg| is_named_type_segment(seg));
        let target_symbol = named_inner.unwrap_or(outer_simple);

        let pkg_dotted = outer_fqcn.rsplit_once('.').map(|(pkg, _)| pkg);
        let pkg_slash = pkg_dotted.map(|pkg| pkg.replace('.', "/"));

        let mut candidate_fnames =
            vec![format!("{outer_simple}.kt"), format!("{outer_simple}.java")];
        if let Some(base) = outer_simple.strip_suffix("Kt")
            && !base.is_empty()
        {
            candidate_fnames.push(format!("{base}.kt"));
        }

        // Snapshot candidates under read lock, then release lock before any disk I/O.
        let (best_pass1, pkg_candidates, sym_hit) = {
            let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            let check_tomb = !state.overlay.tombstones.is_empty();

            // Pass 1: O(log N) filename binary search in mmap + overlay
            let mut best: Option<(i32, PathBuf, u16)> = None;
            for fname in &candidate_fnames {
                let is_kt = fname.ends_with(".kt");
                state.base.lookup_code_by_name(fname, |fid| {
                    if check_tomb && state.overlay.tombstones.contains(&fid) {
                        return;
                    }
                    let Some(meta) = state.base.file_meta(fid) else {
                        return;
                    };
                    let Some(dir) = state.base.dir_meta(meta.dir_id) else {
                        return;
                    };
                    let mut score = if is_kt { 2 } else { 1 };
                    if let Some(hint) = pkg_slash.as_deref()
                        && state.base.dir_pkg_rel(&dir) == Some(hint)
                    {
                        score += 10;
                    }
                    if best.as_ref().is_none_or(|(s, _, _)| score > *s)
                        && let Some(full) = state.base.file_full_path(&self.root, fid)
                    {
                        best = Some((score, full, meta.primary_decl_line));
                    }
                });
                if let Some(ov_paths) = state.overlay.code_by_name.get(fname) {
                    for rel in ov_paths {
                        if let Some(ov) = state.overlay.files.get(rel) {
                            let mut score = if is_kt { 2 } else { 1 };
                            if let Some(hint) = pkg_slash.as_deref()
                                && ov.pkg_dir.as_deref() == Some(hint)
                            {
                                score += 10;
                            }
                            if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                                best = Some((score, self.root.join(rel), ov.primary_decl_line));
                            }
                        }
                    }
                }
            }

            // Pass 1.5: Direct O(log N) persisted symbol table hit when package matches
            let mut sym_hit: Option<(PathBuf, usize)> = None;
            if best
                .as_ref()
                .is_none_or(|(s, _, _)| pkg_slash.is_some() && *s < 10)
                && state.base.has_symbol_index()
            {
                let mut best_sym: Option<(i32, PathBuf, usize)> = None;
                state.base.lookup_symbol_postings(target_symbol, |p| {
                    if check_tomb && state.overlay.tombstones.contains(&p.file_id) {
                        return;
                    }
                    if let Some(meta) = state.base.file_meta(p.file_id)
                        && let Some(dir) = state.base.dir_meta(meta.dir_id)
                        && (pkg_slash.is_none()
                            || state.base.dir_pkg_rel(&dir) == pkg_slash.as_deref())
                        && let Some(full) = state.base.file_full_path(&self.root, p.file_id)
                    {
                        let score = if meta.is_kotlin() { 2 } else { 1 };
                        if best_sym.as_ref().is_none_or(|(s, _, _)| score > *s) {
                            best_sym = Some((score, full, p.line_no as usize));
                        }
                    }
                });
                if let Some(ov_hits) = state.overlay.symbols.get(target_symbol) {
                    for (rel, line) in ov_hits {
                        if let Some(ov) = state.overlay.files.get(rel)
                            && (pkg_slash.is_none()
                                || ov.pkg_dir.as_deref() == pkg_slash.as_deref())
                        {
                            let score = if ov.flags & FILE_FLAG_KOTLIN != 0 {
                                2
                            } else {
                                1
                            };
                            if best_sym.as_ref().is_none_or(|(s, _, _)| score > *s) {
                                best_sym = Some((score, self.root.join(rel), *line as usize));
                            }
                        }
                    }
                }
                if let Some((_, p, l)) = best_sym {
                    sym_hit = Some((p, l));
                }
            }

            // Pass 2 candidate list: only collected if Pass 1 & symbol hit didn't settle it
            let mut pkg_cands: Vec<PathBuf> = Vec::new();
            if sym_hit.is_none()
                && best
                    .as_ref()
                    .is_none_or(|(score, _, _)| pkg_slash.is_some() && *score < 10)
                && let Some(hint) = pkg_slash.as_deref()
            {
                state.base.lookup_dirs_by_pkg(hint, |dir| {
                    for fid in dir.first_file..dir.first_file + dir.file_count {
                        if check_tomb && state.overlay.tombstones.contains(&fid) {
                            continue;
                        }
                        if let Some(meta) = state.base.file_meta(fid)
                            && meta.is_code()
                            && let Some(full) = state.base.file_full_path(&self.root, fid)
                        {
                            pkg_cands.push(full);
                        }
                    }
                });
                if let Some(ov_paths) = state.overlay.by_pkg_dir.get(hint) {
                    for rel in ov_paths {
                        pkg_cands.push(self.root.join(rel));
                    }
                }
            }
            (best, pkg_cands, sym_hit)
        };

        if let Some((score, path, primary_line)) = &best_pass1
            && (pkg_slash.is_none() || *score >= 10)
        {
            let line = if target_symbol == outer_simple && *primary_line > 0 {
                *primary_line as usize
            } else {
                find_class_decl_line(path, target_symbol)
                    .or_else(|| find_class_decl_line(path, outer_simple))
                    .unwrap_or(1)
            };
            return Some(SourceLocation {
                path: path.clone(),
                line,
                reason: format!("{label}: {fqcn}"),
            });
        }

        if let Some((path, line)) = sym_hit {
            return Some(SourceLocation {
                path,
                line: line.max(1),
                reason: format!("{label}: {fqcn}"),
            });
        }

        // Pass 2: scan files in the matching package directory (4 KiB header package check + precompiled patterns)
        for path in pkg_candidates {
            if let Some(pkg) = pkg_dotted
                && !file_declares_package(&path, pkg)
            {
                continue;
            }
            if let Some(line) = find_class_decl_line(&path, target_symbol).or_else(|| {
                (target_symbol != outer_simple)
                    .then(|| find_class_decl_line(&path, outer_simple))
                    .flatten()
            }) {
                return Some(SourceLocation {
                    path,
                    line,
                    reason: format!("{label}: {fqcn}"),
                });
            }
        }

        best_pass1.map(|(_, path, primary_line)| {
            let line = if target_symbol == outer_simple && primary_line > 0 {
                primary_line as usize
            } else {
                find_class_decl_line(&path, target_symbol)
                    .or_else(|| find_class_decl_line(&path, outer_simple))
                    .unwrap_or(1)
            };
            SourceLocation {
                path,
                line,
                reason: format!("{label}: {fqcn}"),
            }
        })
    }

    fn module_prefix_rel_for_fqcn(&self, owner_fqcn: &str) -> Option<String> {
        let loc = self.resolve_class_fqcn(owner_fqcn, "Owner")?;
        let rel = loc
            .path
            .strip_prefix(&self.root)
            .or_else(|_| loc.path.strip_prefix(&self.inner.canonical_root))
            .ok()?;
        let mut parts = Vec::new();
        for comp in rel.components() {
            let s = comp.as_os_str().to_str()?;
            if s == "src" {
                return (!parts.is_empty()).then(|| parts.join("/"));
            }
            parts.push(s);
        }
        None
    }

    fn resolve_compose_source(
        &self,
        compose_source: &str,
        module_hint: Option<&str>,
    ) -> Option<SourceLocation> {
        let (file_name, line_str) = compose_source.rsplit_once(':')?;
        let line = line_str.parse::<usize>().ok().unwrap_or(1).max(1);

        let candidates: Vec<(i32, PathBuf)> = {
            let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            let check_tomb = !state.overlay.tombstones.is_empty();
            let mut out = Vec::new();
            state.base.lookup_code_by_name(file_name, |fid| {
                if check_tomb && state.overlay.tombstones.contains(&fid) {
                    return;
                }
                if let Some(meta) = state.base.file_meta(fid)
                    && let Some(dir) = state.base.dir_meta(meta.dir_id)
                    && let Some(full) = state.base.file_full_path(&self.root, fid)
                {
                    let mut score = 0;
                    if let Some(mh) = module_hint
                        && state.base.dir_module_prefix(&dir) == Some(mh)
                    {
                        score += 10;
                    }
                    out.push((score, full));
                }
            });
            if let Some(ov_paths) = state.overlay.code_by_name.get(file_name) {
                for rel in ov_paths {
                    if let Some(ov) = state.overlay.files.get(rel) {
                        let mut score = 0;
                        if let Some(mh) = module_hint
                            && ov.module_prefix.as_deref() == Some(mh)
                        {
                            score += 10;
                        }
                        out.push((score, self.root.join(rel)));
                    }
                }
            }
            out
        };

        let mut best: Option<(i32, PathBuf)> = None;
        for (mut score, path) in candidates {
            if let Some(total_lines) = count_file_lines(&path)
                && line <= total_lines
            {
                score += 3;
            }
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, path));
            }
        }
        best.map(|(_, path)| SourceLocation {
            path,
            line,
            reason: format!("Compose: {compose_source}"),
        })
    }

    fn resolve_compose_node_direct(
        &self,
        node: NodeSourceRef<'_>,
        module_hint: Option<&str>,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        if let Some(src) = node.compose_source
            && let Some(loc) = self.resolve_compose_source(src, module_hint)
        {
            return Some(loc);
        }
        if let Some(tag) = node.res_id_name
            && let Some(loc) = self.resolve_compose_test_tag(tag, owner_fqcn, module_hint)
        {
            return Some(loc);
        }
        None
    }

    fn resolve_compose_test_tag(
        &self,
        tag: &str,
        owner_fqcn: Option<&str>,
        module_hint: Option<&str>,
    ) -> Option<SourceLocation> {
        if let Some(owner) = owner_fqcn
            && let Some(loc) = self.resolve_class_fqcn(owner, "Page")
            && let Some(line) = find_test_tag_line(&loc.path, tag)
        {
            return Some(SourceLocation {
                path: loc.path,
                line,
                reason: format!("Compose testTag(\"{tag}\")"),
            });
        }

        let has_base_tags = {
            let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            state.base.has_test_tag_index()
        };
        let lazy_hits: Option<&[Posting]> = if has_base_tags {
            None
        } else {
            self.lazy_test_tag_map().get(tag).map(Vec::as_slice)
        };

        let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        let check_tomb = !state.overlay.tombstones.is_empty();
        let mut best: Option<(i32, PathBuf, usize)> = None;

        let mut consider_posting = |p: Posting| {
            if check_tomb && state.overlay.tombstones.contains(&p.file_id) {
                return;
            }
            if let Some(meta) = state.base.file_meta(p.file_id)
                && let Some(dir) = state.base.dir_meta(meta.dir_id)
                && let Some(full) = state.base.file_full_path(&self.root, p.file_id)
            {
                let mut score = 0;
                if meta.is_main_source_set() {
                    score += 4;
                }
                if let Some(mh) = module_hint
                    && state.base.dir_module_prefix(&dir) == Some(mh)
                {
                    score += 10;
                }
                if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    best = Some((score, full, p.line_no as usize));
                }
            }
        };

        if has_base_tags {
            state
                .base
                .lookup_test_tag_postings(tag, &mut consider_posting);
        } else if let Some(hits) = lazy_hits {
            for &p in hits {
                consider_posting(p);
            }
        }

        if let Some(ov_hits) = state.overlay.test_tags.get(tag) {
            for (rel, line) in ov_hits {
                if let Some(ov) = state.overlay.files.get(rel) {
                    let mut score = 0;
                    if ov.flags & FILE_FLAG_IS_MAIN_SRC != 0 {
                        score += 4;
                    }
                    if let Some(mh) = module_hint
                        && ov.module_prefix.as_deref() == Some(mh)
                    {
                        score += 10;
                    }
                    if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                        best = Some((score, self.root.join(rel), *line as usize));
                    }
                }
            }
        }

        best.map(|(_, path, line)| SourceLocation {
            path,
            line,
            reason: format!("Compose testTag(\"{tag}\")"),
        })
    }

    fn resolve_xml_layout(
        &self,
        layout_res: &str,
        res_id_name: Option<&str>,
        module_hint: Option<&str>,
    ) -> Option<SourceLocation> {
        let target_file = format!("{layout_res}.xml");
        let mut ranked: Vec<(i32, PathBuf)> = {
            let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            let check_tomb = !state.overlay.tombstones.is_empty();
            let mut out = Vec::new();
            state.base.lookup_layouts_by_name(&target_file, |fid| {
                if check_tomb && state.overlay.tombstones.contains(&fid) {
                    return;
                }
                if let Some(meta) = state.base.file_meta(fid)
                    && let Some(dir) = state.base.dir_meta(meta.dir_id)
                    && let Some(full) = state.base.file_full_path(&self.root, fid)
                {
                    let mut score = meta.layout_priority_score();
                    if let Some(mh) = module_hint
                        && state.base.dir_module_prefix(&dir) == Some(mh)
                    {
                        score += 10;
                    }
                    out.push((score, full));
                }
            });
            if let Some(ov_paths) = state.overlay.layout_by_name.get(&target_file) {
                for rel in ov_paths {
                    if let Some(ov) = state.overlay.files.get(rel) {
                        let mut score = overlay_layout_priority(ov);
                        if let Some(mh) = module_hint
                            && ov.module_prefix.as_deref() == Some(mh)
                        {
                            score += 10;
                        }
                        out.push((score, self.root.join(rel)));
                    }
                }
            }
            out
        };

        if ranked.is_empty() {
            return None;
        }
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        if let Some(id) = res_id_name {
            for (_, path) in &ranked {
                if let Some(line) = find_xml_id_line(path, id) {
                    return Some(SourceLocation {
                        path: path.clone(),
                        line,
                        reason: format!("Layout {target_file} (@+id/{id})"),
                    });
                }
            }
            if !id.starts_with("android:")
                && let Some(parent_loc) = self.resolve_xml_by_id(id, module_hint)
            {
                return Some(parent_loc);
            }
        }

        ranked.into_iter().next().map(|(_, path)| SourceLocation {
            path,
            line: 1,
            reason: format!("Layout {target_file}"),
        })
    }

    /// Resolves an XML `@+id/<res_id>` definition in O(log N) directly against the `mmap`
    /// dictionary + incremental overlay (zero disk file reads on warm cache hits).
    pub fn resolve_xml_by_id_direct(
        &self,
        res_id: &str,
        module_hint: Option<&str>,
    ) -> Option<SourceLocation> {
        self.resolve_xml_by_id(res_id, module_hint)
    }

    fn resolve_xml_by_id(&self, res_id: &str, module_hint: Option<&str>) -> Option<SourceLocation> {
        let has_base_xml = {
            let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
            state.base.has_xml_id_index()
        };
        let lazy_hits: Option<&[Posting]> = if has_base_xml {
            None
        } else {
            self.lazy_xml_id_map().get(res_id).map(Vec::as_slice)
        };

        let state = self.inner.state.read().unwrap_or_else(|e| e.into_inner());
        let check_tomb = !state.overlay.tombstones.is_empty();
        // Fast path: pick winning (score, file_id, line_no) without constructing PathBufs until the end!
        let mut best_base: Option<(i32, u32, u32)> = None;

        let mut consider_posting = |p: Posting| {
            if check_tomb && state.overlay.tombstones.contains(&p.file_id) {
                return;
            }
            if let Some(meta) = state.base.file_meta(p.file_id) {
                let mut score = meta.layout_priority_score();
                if let Some(mh) = module_hint
                    && let Some(dir) = state.base.dir_meta(meta.dir_id)
                    && state.base.dir_module_prefix(&dir) == Some(mh)
                {
                    score += 10;
                }
                if best_base.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    best_base = Some((score, p.file_id, p.line_no));
                }
            }
        };

        if has_base_xml {
            state
                .base
                .lookup_xml_id_postings(res_id, &mut consider_posting);
        } else if let Some(hits) = lazy_hits {
            for &p in hits {
                consider_posting(p);
            }
        }

        let mut best: Option<(i32, PathBuf, usize)> = best_base.and_then(|(s, fid, line)| {
            state
                .base
                .file_full_path(&self.root, fid)
                .map(|path| (s, path, line as usize))
        });

        if !state.overlay.xml_ids.is_empty()
            && let Some(ov_hits) = state.overlay.xml_ids.get(res_id)
        {
            for (rel, line) in ov_hits {
                if let Some(ov) = state.overlay.files.get(rel) {
                    let mut score = overlay_layout_priority(ov);
                    if let Some(mh) = module_hint
                        && ov.module_prefix.as_deref() == Some(mh)
                    {
                        score += 10;
                    }
                    if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                        best = Some((score, self.root.join(rel), *line as usize));
                    }
                }
            }
        }

        best.map(|(_, path, line)| SourceLocation {
            path,
            line,
            reason: format!("XML ID @+id/{res_id}"),
        })
    }
}

/// Convenience one-shot wrapper for callers without a cached `SourceIndex`.
pub fn resolve_node_source<'a>(
    project_root: &Path,
    node: impl Into<NodeSourceRef<'a>>,
) -> Option<SourceLocation> {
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
