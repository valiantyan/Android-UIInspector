use crate::cache::{
    DirMeta, FILE_FLAG_KOTLIN, FILE_FLAG_XML_LAYOUT, FILE_FLAG_XML_MENU, FileMeta,
    HEADER_FLAG_GIT_PRESENT, HEADER_FLAG_SYMBOLS_INDEXED, HEADER_FLAG_TEST_TAG_INDEXED,
    HEADER_FLAG_XML_INDEXED, HashIdEntry, ImageBuildInput, Posting, atomic_write_cache,
    encode_image_bytes, fnv1a_32,
};
use crate::cache_image::IndexImage;
use crate::index::{
    FreshnessReport, FreshnessStrategy, OverlayDelta, OverlayFile, SourceIndexInner,
    classify_rel_file, compute_dir_module_len, compute_dir_pkg_span, is_ignored_rel_path,
    to_rel_slash,
};
use crate::scanner::{XmlScanFinders, read_file_into, scan_code_symbols_bytes, scan_xml_ids_bytes};
use crate::watcher::{
    WatchEventBatch, compute_git_fingerprint, dir_mtime, schedule_debounced_persist,
};
use ignore::WalkBuilder;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

const PERSIST_DEBOUNCE: Duration = Duration::from_millis(500);

fn scan_overlay_file(
    rel_slash: &str,
    abs_path: &Path,
    flags: u16,
    buf: &mut Vec<u8>,
    finders: &XmlScanFinders,
) -> Option<OverlayFile> {
    read_file_into(abs_path, buf).ok()?;
    let (dir_rel, fname) = match rel_slash.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("", rel_slash),
    };
    let (pkg_off, pkg_len) = compute_dir_pkg_span(dir_rel);
    let pkg_dir =
        (pkg_len > 0).then(|| dir_rel[pkg_off as usize..(pkg_off + pkg_len) as usize].to_string());
    let mod_len = compute_dir_module_len(dir_rel);
    let module_prefix = (mod_len > 0).then(|| dir_rel[..mod_len as usize].to_string());

    let mut xml_ids = Vec::new();
    let mut test_tags = Vec::new();
    let mut symbols = Vec::new();
    let mut primary_decl_line = 0u16;

    if flags & (FILE_FLAG_XML_LAYOUT | FILE_FLAG_XML_MENU) != 0 {
        scan_xml_ids_bytes(buf, finders, |id, line| {
            xml_ids.push((id.to_string(), line));
        });
    } else {
        let stem = fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname);
        let res = scan_code_symbols_bytes(buf, stem, flags & FILE_FLAG_KOTLIN != 0);
        primary_decl_line = res.primary_decl_line;
        test_tags = res.test_tags;
        symbols = res.extra_symbols;
    }

    Some(OverlayFile {
        rel_path: rel_slash.to_string(),
        file_name: fname.to_string(),
        pkg_dir,
        module_prefix,
        flags,
        primary_decl_line,
        xml_ids,
        test_tags,
        symbols,
    })
}

pub(crate) fn apply_single_path_change(
    inner: &Arc<SourceIndexInner>,
    path: &Path,
    schedule_persist: bool,
) -> bool {
    let Some(rel_slash) = to_rel_slash(inner, path) else {
        return false;
    };
    if is_ignored_rel_path(&rel_slash) {
        return false;
    }
    let (dir_rel, fname) = match rel_slash.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("", rel_slash.as_str()),
    };
    let Some(flags) = classify_rel_file(dir_rel, fname) else {
        return false;
    };

    let abs_path = inner.canonical_root.join(&rel_slash);
    let scanned = if abs_path.is_file() {
        let mut buf = Vec::with_capacity(8192);
        let finders = XmlScanFinders::default();
        scan_overlay_file(&rel_slash, &abs_path, flags, &mut buf, &finders)
    } else {
        None
    };

    let changed = {
        let mut state = inner.state.write().unwrap_or_else(|e| e.into_inner());
        let base_id = state.base.find_file_id_by_rel_path(&rel_slash);
        let had_overlay = state.overlay.files.contains_key(&rel_slash);
        if let Some(fid) = base_id {
            state.overlay.tombstones.insert(fid);
        }
        state.overlay.remove_file_entries(&rel_slash);
        if let Some(file) = scanned {
            state.overlay.insert_file(file);
            state.overlay.generation = state.overlay.generation.wrapping_add(1);
            state.overlay.dirty_since_persist = true;
            true
        } else if base_id.is_some() || had_overlay {
            state.overlay.generation = state.overlay.generation.wrapping_add(1);
            state.overlay.dirty_since_persist = true;
            true
        } else {
            false
        }
    };

    if changed && schedule_persist && inner.cache_path.is_some() {
        trigger_debounced_compaction(inner);
    }
    changed
}

pub(crate) fn apply_watch_batch(inner: &Arc<SourceIndexInner>, batch: WatchEventBatch) {
    let mut any_changed = false;
    for path in &batch.changed_paths {
        if path.is_dir() {
            if rescan_single_dir(inner, path) > 0 {
                any_changed = true;
            }
        } else if apply_single_path_change(inner, path, false) {
            any_changed = true;
        }
    }
    for dir in &batch.rescan_dirs {
        if rescan_subtree(inner, dir) > 0 {
            any_changed = true;
        }
    }
    if any_changed && inner.cache_path.is_some() {
        trigger_debounced_compaction(inner);
    }
}

fn rescan_single_dir(inner: &Arc<SourceIndexInner>, dir_path: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir_path) else {
        return 0;
    };
    let mut updated = 0;
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if p.is_file() && apply_single_path_change(inner, &p, false) {
            updated += 1;
        }
    }
    updated
}

fn rescan_subtree(inner: &Arc<SourceIndexInner>, dir_path: &Path) -> usize {
    if !dir_path.is_dir() {
        return 0;
    }
    let mut updated = 0;
    for entry in WalkBuilder::new(dir_path)
        .hidden(true)
        .git_ignore(true)
        .build()
        .filter_map(Result::ok)
    {
        if entry.file_type().is_some_and(|ft| ft.is_file())
            && apply_single_path_change(inner, entry.path(), false)
        {
            updated += 1;
        }
    }
    updated
}

pub(crate) fn verify_freshness_inner(inner: &Arc<SourceIndexInner>) -> FreshnessReport {
    let (base_git_present, base_git_hash, dirs_snapshot) = {
        let state = inner.state.read().unwrap_or_else(|e| e.into_inner());
        let git_present = state.base.has_git_present();
        let git_hash = state.base.git_fingerprint();
        let mut dirs = Vec::with_capacity(state.base.dir_count());
        for dir_id in 0..state.base.dir_count() as u32 {
            if let Some(d) = state.base.dir_meta(dir_id) {
                dirs.push((
                    dir_id,
                    state.base.dir_rel_path(&d).to_string(),
                    d.mtime_sec,
                    d.mtime_nsec,
                    d.first_file,
                    d.file_count,
                ));
            }
        }
        (git_present, git_hash, dirs)
    };

    let current_git = compute_git_fingerprint(&inner.canonical_root);
    if base_git_present && current_git.present && current_git.hash == base_git_hash {
        return FreshnessReport {
            strategy: FreshnessStrategy::GitFastPath,
            changed_dirs: 0,
            updated_files: 0,
        };
    }

    let root_ref = &inner.canonical_root;
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(dirs_snapshot.len().max(1));
    let chunk_size = dirs_snapshot.len().div_ceil(workers).max(1);

    let changed_dirs: Vec<(u32, String, u32, u32, bool)> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in dirs_snapshot.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                for (dir_id, rel, old_sec, old_nsec, first_file, file_count) in chunk {
                    let full = if rel.is_empty() {
                        root_ref.to_path_buf()
                    } else {
                        root_ref.join(rel)
                    };
                    match dir_mtime(&full) {
                        Some((sec, nsec)) if sec == *old_sec && nsec == *old_nsec => {}
                        Some(_) => {
                            local.push((*dir_id, rel.clone(), *first_file, *file_count, true))
                        }
                        None => local.push((*dir_id, rel.clone(), *first_file, *file_count, false)),
                    }
                }
                local
            }));
        }
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    });

    let changed_dir_count = changed_dirs.len();
    let mut updated_files = 0usize;

    for (_dir_id, rel, first_file, file_count, still_exists) in changed_dirs {
        let base_files: Vec<(u32, String)> = {
            let state = inner.state.read().unwrap_or_else(|e| e.into_inner());
            (first_file..first_file + file_count)
                .filter_map(|fid| state.base.file_rel_path(fid).map(|p| (fid, p)))
                .collect()
        };
        for (fid, frel) in base_files {
            if !still_exists || !inner.canonical_root.join(&frel).is_file() {
                let mut state = inner.state.write().unwrap_or_else(|e| e.into_inner());
                if state.overlay.tombstones.insert(fid) {
                    state.overlay.remove_file_entries(&frel);
                    state.overlay.generation = state.overlay.generation.wrapping_add(1);
                    state.overlay.dirty_since_persist = true;
                    updated_files += 1;
                }
            }
        }
        if still_exists {
            let full_dir = if rel.is_empty() {
                inner.canonical_root.clone()
            } else {
                inner.canonical_root.join(&rel)
            };
            if let Ok(entries) = fs::read_dir(&full_dir) {
                for entry in entries.filter_map(Result::ok) {
                    let p = entry.path();
                    if p.is_file() {
                        if apply_single_path_change(inner, &p, false) {
                            updated_files += 1;
                        }
                    } else if p.is_dir()
                        && let Some(sub_rel) = to_rel_slash(inner, &p)
                        && !is_ignored_rel_path(&format!("{sub_rel}/x"))
                        && dirs_snapshot
                            .binary_search_by(|d| d.1.cmp(&sub_rel))
                            .is_err()
                    {
                        updated_files += rescan_subtree(inner, &p);
                    }
                }
            }
        }
    }

    if (updated_files > 0 || current_git.hash != base_git_hash) && inner.cache_path.is_some() {
        trigger_debounced_compaction(inner);
    }

    FreshnessReport {
        strategy: FreshnessStrategy::DirMtimeScan,
        changed_dirs: changed_dir_count,
        updated_files,
    }
}

fn trigger_debounced_compaction(inner: &Arc<SourceIndexInner>) {
    let weak: Weak<SourceIndexInner> = Arc::downgrade(inner);
    let key = inner.canonical_root.clone();
    schedule_debounced_persist(
        key,
        PERSIST_DEBOUNCE,
        Box::new(move || {
            if let Some(strong) = weak.upgrade() {
                let _ = compact_and_persist_inner(&strong);
            }
        }),
    );
}

pub(crate) fn compact_and_persist_inner(inner: &Arc<SourceIndexInner>) -> io::Result<()> {
    let Some(ref cache_path) = inner.cache_path else {
        return Ok(());
    };
    let (snapshot_gen, input) = {
        let state = inner.state.read().unwrap_or_else(|e| e.into_inner());
        let overlay_gen = state.overlay.generation;
        let input = build_compacted_input(&inner.canonical_root, &state.base, &state.overlay);
        (overlay_gen, input)
    };
    let root_hash = input.root_hash;
    let bytes = encode_image_bytes(input)?;
    atomic_write_cache(cache_path, &bytes)?;
    drop(bytes);
    let new_base = IndexImage::load_mmap(cache_path, root_hash)?;

    let mut state = inner.state.write().unwrap_or_else(|e| e.into_inner());
    if state.overlay.generation == snapshot_gen {
        state.base = new_base;
        state.overlay.clear_after_compaction();
    } else {
        state.overlay.dirty_since_persist = true;
    }
    Ok(())
}

type CompactFileEntry = (String, u16, u16, Option<u32>);

/// Builds a merged `ImageBuildInput` from an existing `base` + `overlay` without re-reading
/// unchanged files on disk.
fn build_compacted_input(
    canonical_root: &Path,
    base: &IndexImage,
    overlay: &OverlayDelta,
) -> ImageBuildInput {
    let git = compute_git_fingerprint(canonical_root);
    let mut dir_files: HashMap<String, Vec<CompactFileEntry>> = HashMap::new();

    for fid in 0..base.file_count() as u32 {
        if overlay.tombstones.contains(&fid) {
            continue;
        }
        let Some(meta) = base.file_meta(fid) else {
            continue;
        };
        let Some(dir) = base.dir_meta(meta.dir_id) else {
            continue;
        };
        let dir_rel = base.dir_rel_path(&dir).to_string();
        let fname = base.file_name(&meta).to_string();
        dir_files.entry(dir_rel).or_default().push((
            fname,
            meta.flags,
            meta.primary_decl_line,
            Some(fid),
        ));
    }

    for (rel, ov) in &overlay.files {
        let dir_rel = rel
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or("")
            .to_string();
        dir_files.entry(dir_rel).or_default().push((
            ov.file_name.clone(),
            ov.flags,
            ov.primary_decl_line,
            None,
        ));
    }

    let mut dir_keys: Vec<String> = dir_files.keys().cloned().collect();
    dir_keys.sort_unstable();

    let mut path_slab = Vec::with_capacity(base.file_count() * 24);
    let mut dirs = Vec::with_capacity(dir_keys.len());
    let mut files = Vec::with_capacity(base.file_count() + overlay.files.len());
    let mut layout_name_idx = Vec::new();
    let mut code_name_idx = Vec::new();
    let mut pkg_dir_idx = Vec::new();
    let mut old_to_new_id: Vec<u32> = vec![u32::MAX; base.file_count()];
    let mut rel_to_new_id: HashMap<String, u32> = HashMap::with_capacity(overlay.files.len());

    for dir_rel in dir_keys {
        let mut entries = dir_files.remove(&dir_rel).unwrap_or_default();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let dir_id = dirs.len() as u32;
        let path_off = path_slab.len() as u32;
        let path_len = u16::try_from(dir_rel.len()).unwrap_or(u16::MAX);
        path_slab.extend_from_slice(&dir_rel.as_bytes()[..path_len as usize]);
        let (pkg_off, pkg_len) = compute_dir_pkg_span(&dir_rel);
        let module_len = compute_dir_module_len(&dir_rel);
        let full_dir = if dir_rel.is_empty() {
            canonical_root.to_path_buf()
        } else {
            canonical_root.join(&dir_rel)
        };
        let (mtime_sec, mtime_nsec) = dir_mtime(&full_dir).unwrap_or((0, 0));
        let first_file = files.len() as u32;
        let file_count = entries.len() as u32;
        dirs.push(DirMeta {
            path_off,
            first_file,
            file_count,
            mtime_nsec,
            mtime_sec,
            path_len,
            pkg_off,
            pkg_len,
            module_len,
        });
        if pkg_len > 0 {
            let pkg_slice = &dir_rel.as_bytes()[pkg_off as usize..(pkg_off + pkg_len) as usize];
            pkg_dir_idx.push(HashIdEntry {
                hash: fnv1a_32(pkg_slice),
                id: dir_id,
            });
        }
        for (fname, flags, primary_decl_line, old_fid) in entries {
            let new_fid = files.len() as u32;
            if let Some(ofid) = old_fid {
                old_to_new_id[ofid as usize] = new_fid;
            } else {
                let rel = if dir_rel.is_empty() {
                    fname.clone()
                } else {
                    format!("{dir_rel}/{fname}")
                };
                rel_to_new_id.insert(rel, new_fid);
            }
            let name_off = path_slab.len() as u32;
            let name_len = u16::try_from(fname.len()).unwrap_or(u16::MAX);
            path_slab.extend_from_slice(&fname.as_bytes()[..name_len as usize]);
            let meta = FileMeta {
                dir_id,
                name_off,
                name_len,
                flags,
                primary_decl_line,
                _reserved: 0,
            };
            let h = fnv1a_32(&fname.as_bytes()[..name_len as usize]);
            if meta.is_xml() {
                layout_name_idx.push(HashIdEntry {
                    hash: h,
                    id: new_fid,
                });
            } else {
                code_name_idx.push(HashIdEntry {
                    hash: h,
                    id: new_fid,
                });
            }
            files.push(meta);
        }
    }

    layout_name_idx.sort_unstable_by_key(|e| (e.hash, e.id));
    code_name_idx.sort_unstable_by_key(|e| (e.hash, e.id));
    pkg_dir_idx.sort_unstable_by_key(|e| (e.hash, e.id));

    let remap = |mut map: HashMap<String, Vec<Posting>>| -> HashMap<String, Vec<Posting>> {
        for posts in map.values_mut() {
            posts.retain_mut(|p| {
                let mapped = old_to_new_id
                    .get(p.file_id as usize)
                    .copied()
                    .unwrap_or(u32::MAX);
                if mapped == u32::MAX {
                    false
                } else {
                    p.file_id = mapped;
                    true
                }
            });
        }
        map.retain(|_, v| !v.is_empty());
        map
    };

    let mut xml_ids =
        remap(base.collect_xml_ids_excluding(|fid| overlay.tombstones.contains(&fid)));
    let mut test_tags =
        remap(base.collect_test_tags_excluding(|fid| overlay.tombstones.contains(&fid)));
    let mut symbols =
        remap(base.collect_symbols_excluding(|fid| overlay.tombstones.contains(&fid)));

    for (rel, ov) in &overlay.files {
        let Some(&fid) = rel_to_new_id.get(rel) else {
            continue;
        };
        for (id, line) in &ov.xml_ids {
            xml_ids.entry(id.clone()).or_default().push(Posting {
                file_id: fid,
                line_no: *line,
            });
        }
        for (tag, line) in &ov.test_tags {
            test_tags.entry(tag.clone()).or_default().push(Posting {
                file_id: fid,
                line_no: *line,
            });
        }
        for (sym, line) in &ov.symbols {
            symbols.entry(sym.clone()).or_default().push(Posting {
                file_id: fid,
                line_no: *line,
            });
        }
    }

    let mut header_flags =
        HEADER_FLAG_XML_INDEXED | HEADER_FLAG_TEST_TAG_INDEXED | HEADER_FLAG_SYMBOLS_INDEXED;
    if git.present {
        header_flags |= HEADER_FLAG_GIT_PRESENT;
    }

    ImageBuildInput {
        root_hash: base.root_hash(),
        git_fingerprint: git.hash,
        header_flags,
        path_slab,
        dirs,
        files,
        layout_name_idx,
        code_name_idx,
        pkg_dir_idx,
        xml_ids,
        test_tags,
        symbols,
    }
}
