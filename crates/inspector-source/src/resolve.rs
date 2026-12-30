use crate::index::{
    SourceIndex, is_layout_dir, is_main_source_set, is_primary_layout_dir, strip_xml_comments,
};
use inspector_protocol::{NodeKind, UiNode};
use std::fs;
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

impl SourceIndex {
    /// Resolves the best matching local source file and 1-based line number for a `UiNode`,
    /// using optional `owner_fqcn` (enclosing Activity/Fragment) for multi-module disambiguation.
    pub fn resolve_node_source(
        &self,
        node: &UiNode,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        self.resolve_node_source_with_ancestors(node, &[], owner_fqcn)
    }

    /// Resolves source location for `node`, falling back up `ancestors` (nearest parent first)
    /// when `node` originates from a third-party/framework AAR layout not present locally.
    pub fn resolve_node_source_with_ancestors(
        &self,
        node: &UiNode,
        ancestors: &[&UiNode],
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        let module_hint = owner_fqcn.and_then(|fqcn| self.module_prefix_for_fqcn(fqcn));

        // 1. Compose nodes resolve direct compose_source / testTag, then backtrack ancestors
        // (nearest Compose parent or enclosing ComposeView XML), finally falling back to owner page.
        if node.kind == NodeKind::ComposeNode {
            if let Some(loc) =
                self.resolve_compose_node_direct(node, module_hint.as_deref(), owner_fqcn)
            {
                return Some(loc);
            }
            for anc in ancestors {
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
                            .as_deref()
                            .map(|id| format!("@id/{id}"))
                            .unwrap_or_else(|| anc.simple_name.clone()),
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

        // 3. Ancestor fallback for third-party/AAR internal widgets (e.g. Material BottomNavigation item)
        let missing_layout_hint = node.source_layout_res.as_deref();
        for anc in ancestors {
            if let Some(mut loc) = self.resolve_view_node_direct(anc, module_hint.as_deref(), None)
            {
                if let Some(missing) = missing_layout_hint {
                    loc.reason = format!(
                        "第三方/系统布局 {missing}.xml 本地未找到，已定位父控件 {} ({})",
                        anc.res_id_name
                            .as_deref()
                            .map(|id| format!("@id/{id}"))
                            .unwrap_or_else(|| anc.simple_name.clone()),
                        loc.reason
                    );
                }
                return Some(loc);
            }
        }

        // 4. Owner Fragment/Activity fallback (helps Android 8 and dynamically created Views)
        if let Some(owner) = owner_fqcn
            && !is_framework_class(&normalize_fqcn(owner))
            && let Some(mut loc) = self.resolve_class_fqcn(owner, "Page")
        {
            if let Some(res_id) = node.res_id_name.as_deref()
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
        node: &UiNode,
        module_hint: Option<&Path>,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        if let Some(layout_res) = node.source_layout_res.as_deref()
            && !layout_res.starts_with("android:")
            && let Some(loc) =
                self.resolve_xml_layout(layout_res, node.res_id_name.as_deref(), module_hint)
        {
            return Some(loc);
        }

        if let Some(res_id) = node.res_id_name.as_deref()
            && !res_id.starts_with("android:")
            && let Some(loc) = self.resolve_xml_by_id(res_id, module_hint)
        {
            return Some(loc);
        }

        if let Some(frag) = node.fragment_name.as_deref()
            && let Some(loc) = self.resolve_class_fqcn(frag, "Fragment")
        {
            return Some(loc);
        }

        if !is_framework_class(&node.class_name)
            && let Some(loc) = self.resolve_class_fqcn(&node.class_name, "Class")
        {
            return Some(loc);
        }

        if let Some(owner) = owner_fqcn
            && let Some(res_id) = node.res_id_name.as_deref()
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
        let pkg_hint = pkg_dotted.map(|pkg| pkg.replace('.', std::path::MAIN_SEPARATOR_STR));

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
            let Some(indices) = self.files_by_name.get(fname) else {
                continue;
            };
            for &idx in indices {
                let path = &self.code_files[idx];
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

        // Pass 2: O(1) lookup within the matching package directory to avoid full-repo scans
        if let Some(hint) = pkg_hint.as_deref() {
            let Some(indices) = self.files_by_package_dir.get(hint) else {
                return best.map(|(_, path)| {
                    let line = find_class_decl_line(path, target_symbol)
                        .or_else(|| find_class_decl_line(path, outer_simple))
                        .unwrap_or(1);
                    SourceLocation {
                        path: path.clone(),
                        line,
                        reason: format!("{label}: {fqcn}"),
                    }
                });
            };
            for &idx in indices {
                let path = &self.code_files[idx];
                if let Some(pkg) = pkg_dotted
                    && !file_declares_package(path, pkg)
                {
                    continue;
                }
                if let Some(line) = find_class_decl_line(path, target_symbol).or_else(|| {
                    (target_symbol != outer_simple)
                        .then(|| find_class_decl_line(path, outer_simple))
                        .flatten()
                }) {
                    return Some(SourceLocation {
                        path: path.clone(),
                        line,
                        reason: format!("{label}: {fqcn}"),
                    });
                }
            }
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
        let indices = self.files_by_name.get(file_name)?;

        let mut best: Option<(i32, &PathBuf)> = None;
        for &idx in indices {
            let path = &self.code_files[idx];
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

    fn resolve_compose_node_direct(
        &self,
        node: &UiNode,
        module_hint: Option<&Path>,
        owner_fqcn: Option<&str>,
    ) -> Option<SourceLocation> {
        if let Some(src) = node.compose_source.as_deref()
            && let Some(loc) = self.resolve_compose_source(src, module_hint)
        {
            return Some(loc);
        }
        if let Some(tag) = node.res_id_name.as_deref()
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
        module_hint: Option<&Path>,
    ) -> Option<SourceLocation> {
        let needle = format!("testTag(\"{tag}\")");
        let named_needle = format!("testTag(tag = \"{tag}\")");
        if let Some(owner) = owner_fqcn
            && let Some(loc) = self.resolve_class_fqcn(owner, "Page")
            && let Ok(content) = fs::read_to_string(&loc.path)
            && let Some((idx, _)) = content
                .lines()
                .enumerate()
                .find(|(_, l)| l.contains(&needle) || l.contains(&named_needle))
        {
            return Some(SourceLocation {
                path: loc.path,
                line: idx + 1,
                reason: format!("Compose testTag(\"{tag}\")"),
            });
        }

        let hits = self.kt_test_tag_index().get(tag)?;
        let mut best: Option<(i32, &PathBuf, usize)> = None;
        for &(file_idx, line) in hits {
            let path = &self.code_files[file_idx];
            let mut score = 0;
            if is_main_source_set(path) {
                score += 4;
            }
            if let Some(mod_dir) = module_hint
                && path.starts_with(mod_dir)
            {
                score += 10;
            }
            if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                best = Some((score, path, line));
            }
        }
        best.map(|(_, path, line)| SourceLocation {
            path: path.clone(),
            line,
            reason: format!("Compose testTag(\"{tag}\")"),
        })
    }

    fn resolve_xml_layout(
        &self,
        layout_res: &str,
        res_id_name: Option<&str>,
        module_hint: Option<&Path>,
    ) -> Option<SourceLocation> {
        let target_file = format!("{layout_res}.xml");
        let indices = self.layouts_by_name.get(&target_file)?;

        let mut ranked: Vec<(i32, &PathBuf)> = indices
            .iter()
            .map(|&idx| {
                let p = &self.layouts[idx];
                let mut score = 0;
                if is_layout_dir(p) {
                    score += 8;
                }
                if is_main_source_set(p) {
                    score += 4;
                }
                if is_primary_layout_dir(p) {
                    score += 2;
                }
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
        let hits = self.xml_id_index().get(res_id)?;
        let mut best: Option<(i32, &PathBuf, usize)> = None;
        for &(file_idx, line) in hits {
            let path = &self.layouts[file_idx];
            let mut score = 0;
            if is_layout_dir(path) {
                score += 8;
            }
            if is_main_source_set(path) {
                score += 4;
            }
            if is_primary_layout_dir(path) {
                score += 2;
            }
            if let Some(mod_dir) = module_hint
                && path.starts_with(mod_dir)
            {
                score += 10;
            }
            if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                best = Some((score, path, line));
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
    path.parent()
        .is_some_and(|parent| parent.ends_with(pkg_hint))
}

fn file_declares_package(path: &Path, expected_pkg: &str) -> bool {
    let Ok(content) = fs::read_to_string(path) else {
        return false;
    };
    for line in content.lines().take(24) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("package ") {
            let pkg = rest.trim().trim_end_matches(';').trim();
            return pkg == expected_pkg;
        }
    }
    false
}

fn find_resource_id_usage_line(path: &Path, res_id: &str) -> Option<usize> {
    let content = fs::read_to_string(path).ok()?;
    let needle = format!("R.id.{res_id}");
    content.lines().enumerate().find_map(|(idx, line)| {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('*') {
            return None;
        }
        trimmed.contains(&needle).then_some(idx + 1)
    })
}

/// Prioritizes `android:id="@+id/<res_id>"` definitions over constraint references (`@id/<res_id>`).
fn find_xml_id_line(path: &Path, res_id: &str) -> Option<usize> {
    let content = fs::read_to_string(path).ok()?;
    let mut fallback_id_line = None;
    let mut in_comment = false;
    for (idx, line) in content.lines().enumerate() {
        let cleaned = strip_xml_comments(line, &mut in_comment);
        if cleaned.is_empty() {
            continue;
        }
        if let Some(after_attr) = cleaned.split("android:id").nth(1) {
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
    let mut in_block_comment = false;
    for (idx, line) in content.lines().enumerate() {
        let mut trimmed = line.trim();
        if in_block_comment {
            if let Some(end) = trimmed.find("*/") {
                in_block_comment = false;
                trimmed = trimmed[end + 2..].trim();
            } else {
                continue;
            }
        }
        if trimmed.starts_with("/*") {
            if let Some(end) = trimmed[2..].find("*/") {
                trimmed = trimmed[2 + end + 2..].trim();
            } else {
                in_block_comment = true;
                continue;
            }
        }
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.is_empty() {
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
