use crate::cache::{
    DirMeta, FILE_FLAG_IS_LAYOUT_DIR, FILE_FLAG_IS_MAIN_SRC, FILE_FLAG_IS_PRIMARY_LAYOUT,
    FILE_FLAG_KOTLIN, FILE_FLAG_XML_LAYOUT, FileMeta, HEADER_FLAG_GIT_PRESENT,
    HEADER_FLAG_SYMBOLS_INDEXED, HEADER_FLAG_TEST_TAG_INDEXED, HEADER_FLAG_XML_INDEXED,
    HashIdEntry, ImageBuildInput, Posting, atomic_write_cache, cache_file_path_for_root,
    encode_image_bytes, fnv1a_32, fnv1a_64,
};
use crate::cache_image::IndexImage;
use crate::index::{
    canonicalize_root, classify_rel_file, compute_dir_module_len, compute_dir_pkg_span,
    is_ignored_dir_name,
};
use crate::scanner::{
    XmlScanFinders, read_file_into, scan_code_symbols_bytes, scan_kt_test_tags_bytes,
    scan_xml_ids_bytes,
};
use crate::watcher::{compute_git_fingerprint, dir_mtime};
use ignore::WalkBuilder;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct WalkCollector<'a> {
    root: &'a Path,
    shared: &'a Mutex<Vec<(String, String, u16)>>,
    local: Vec<(String, String, u16)>,
}

impl Drop for WalkCollector<'_> {
    fn drop(&mut self) {
        if !self.local.is_empty()
            && let Ok(mut g) = self.shared.lock()
        {
            g.append(&mut self.local);
        }
    }
}

pub(crate) fn build_image_input(
    project_root: &Path,
    canonical_root: &Path,
    root_hash: u64,
    with_content: bool,
) -> ImageBuildInput {
    let git = compute_git_fingerprint(canonical_root);
    let collected = Mutex::new(Vec::<(String, String, u16)>::new());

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
                if is_ignored_dir_name(name.as_ref()) {
                    return false;
                }
                if let Ok(rel) = e.path().strip_prefix(&root_owned) {
                    if matches!(name.as_ref(), "test" | "androidTest")
                        && rel
                            .parent()
                            .and_then(Path::file_name)
                            .is_some_and(|p| p == "src")
                    {
                        return false;
                    }
                    if name == "build" {
                        return rel.components().any(|c| c.as_os_str() == "src");
                    }
                }
                true
            })
            .build_parallel()
            .run(|| {
                let mut collector = WalkCollector {
                    root: project_root,
                    shared: &collected,
                    local: Vec::new(),
                };
                Box::new(move |res| {
                    let Ok(entry) = res else {
                        return ignore::WalkState::Continue;
                    };
                    if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                        return ignore::WalkState::Continue;
                    }
                    let path = entry.path();
                    let Ok(rel) = path.strip_prefix(collector.root) else {
                        return ignore::WalkState::Continue;
                    };
                    let Some(fname) = rel.file_name().and_then(|s| s.to_str()) else {
                        return ignore::WalkState::Continue;
                    };
                    let dir_rel = rel
                        .parent()
                        .map(|p| {
                            p.components()
                                .filter_map(|c| c.as_os_str().to_str())
                                .collect::<Vec<_>>()
                                .join("/")
                        })
                        .unwrap_or_default();
                    if let Some(flags) = classify_rel_file(&dir_rel, fname) {
                        collector.local.push((dir_rel, fname.to_string(), flags));
                    }
                    ignore::WalkState::Continue
                })
            });
    }

    let mut raw_files = collected.into_inner().unwrap_or_default();
    raw_files.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    raw_files.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);

    let mut path_slab = Vec::with_capacity(raw_files.len() * 24);
    let mut dirs: Vec<DirMeta> = Vec::new();
    let mut files: Vec<FileMeta> = Vec::with_capacity(raw_files.len());
    let mut layout_name_idx: Vec<HashIdEntry> = Vec::new();
    let mut code_name_idx: Vec<HashIdEntry> = Vec::new();
    let mut pkg_dir_idx: Vec<HashIdEntry> = Vec::new();

    let mut idx = 0usize;
    while idx < raw_files.len() {
        let dir_rel = raw_files[idx].0.as_str();
        let group_start = idx;
        while idx < raw_files.len() && raw_files[idx].0 == dir_rel {
            idx += 1;
        }
        let dir_id = dirs.len() as u32;
        let path_off = path_slab.len() as u32;
        let path_len = u16::try_from(dir_rel.len()).unwrap_or(u16::MAX);
        path_slab.extend_from_slice(&dir_rel.as_bytes()[..path_len as usize]);
        let (pkg_off, pkg_len) = compute_dir_pkg_span(dir_rel);
        let module_len = compute_dir_module_len(dir_rel);
        let full_dir = if dir_rel.is_empty() {
            canonical_root.to_path_buf()
        } else {
            canonical_root.join(dir_rel)
        };
        let (mtime_sec, mtime_nsec) = dir_mtime(&full_dir).unwrap_or((0, 0));
        let first_file = files.len() as u32;
        let file_count = (idx - group_start) as u32;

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

        for (_, fname, flags) in &raw_files[group_start..idx] {
            let file_id = files.len() as u32;
            let name_off = path_slab.len() as u32;
            let name_len = u16::try_from(fname.len()).unwrap_or(u16::MAX);
            path_slab.extend_from_slice(&fname.as_bytes()[..name_len as usize]);
            let meta = FileMeta {
                dir_id,
                name_off,
                name_len,
                flags: *flags,
                primary_decl_line: 0,
                _reserved: 0,
            };
            let name_hash = fnv1a_32(&fname.as_bytes()[..name_len as usize]);
            if meta.is_xml() {
                layout_name_idx.push(HashIdEntry {
                    hash: name_hash,
                    id: file_id,
                });
            } else {
                code_name_idx.push(HashIdEntry {
                    hash: name_hash,
                    id: file_id,
                });
            }
            files.push(meta);
        }
    }

    layout_name_idx.sort_unstable_by_key(|e| (e.hash, e.id));
    code_name_idx.sort_unstable_by_key(|e| (e.hash, e.id));
    pkg_dir_idx.sort_unstable_by_key(|e| (e.hash, e.id));

    let mut header_flags = if git.present {
        HEADER_FLAG_GIT_PRESENT
    } else {
        0
    };
    let mut xml_ids = HashMap::new();
    let mut test_tags = HashMap::new();
    let mut symbols = HashMap::new();

    if with_content && !files.is_empty() {
        let (x, t, s, primary_lines) =
            scan_all_content_parallel(canonical_root, &path_slab, &dirs, &files);
        for (file_id, line) in primary_lines {
            files[file_id as usize].primary_decl_line = line;
        }
        xml_ids = x;
        test_tags = t;
        symbols = s;
        header_flags |=
            HEADER_FLAG_XML_INDEXED | HEADER_FLAG_TEST_TAG_INDEXED | HEADER_FLAG_SYMBOLS_INDEXED;
    }

    ImageBuildInput {
        root_hash,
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

type ContentScanOutput = (
    HashMap<String, Vec<Posting>>,
    HashMap<String, Vec<Posting>>,
    HashMap<String, Vec<Posting>>,
    Vec<(u32, u16)>,
);

fn scan_all_content_parallel(
    canonical_root: &Path,
    path_slab: &[u8],
    dirs: &[DirMeta],
    files: &[FileMeta],
) -> ContentScanOutput {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(files.len());
    let chunk_size = files.len().div_ceil(workers);

    let partials: Vec<ContentScanOutput> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for (chunk_idx, chunk) in files.chunks(chunk_size).enumerate() {
            let base_id = chunk_idx * chunk_size;
            handles.push(scope.spawn(move || {
                let mut buf = Vec::with_capacity(16 * 1024);
                let finders = XmlScanFinders::default();
                let mut local_xml: HashMap<String, Vec<Posting>> = HashMap::new();
                let mut local_tags: HashMap<String, Vec<Posting>> = HashMap::new();
                let mut local_syms: HashMap<String, Vec<Posting>> = HashMap::new();
                let mut local_primary: Vec<(u32, u16)> = Vec::new();
                let mut path_buf = PathBuf::with_capacity(160);

                for (offset, meta) in chunk.iter().enumerate() {
                    let file_id = (base_id + offset) as u32;
                    let dir = &dirs[meta.dir_id as usize];
                    let dir_rel = std::str::from_utf8(
                        &path_slab[dir.path_off as usize
                            ..(dir.path_off as usize + dir.path_len as usize)],
                    )
                    .unwrap_or("");
                    let fname = std::str::from_utf8(
                        &path_slab[meta.name_off as usize
                            ..(meta.name_off as usize + meta.name_len as usize)],
                    )
                    .unwrap_or("");
                    path_buf.clear();
                    path_buf.push(canonical_root);
                    if !dir_rel.is_empty() {
                        path_buf.push(dir_rel);
                    }
                    path_buf.push(fname);
                    if read_file_into(&path_buf, &mut buf).is_err() {
                        continue;
                    }
                    if meta.is_xml() {
                        scan_xml_ids_bytes(&buf, &finders, |id, line| {
                            local_xml.entry(id.to_string()).or_default().push(Posting {
                                file_id,
                                line_no: line,
                            });
                        });
                    } else if meta.is_code() {
                        let stem = fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname);
                        let res = scan_code_symbols_bytes(&buf, stem, meta.is_kotlin());
                        if res.primary_decl_line > 0 {
                            local_primary.push((file_id, res.primary_decl_line));
                        }
                        for (tag, line) in res.test_tags {
                            local_tags.entry(tag).or_default().push(Posting {
                                file_id,
                                line_no: line,
                            });
                        }
                        for (sym, line) in res.extra_symbols {
                            local_syms.entry(sym).or_default().push(Posting {
                                file_id,
                                line_no: line,
                            });
                        }
                    }
                }
                (local_xml, local_tags, local_syms, local_primary)
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    let mut xml = HashMap::new();
    let mut tags = HashMap::new();
    let mut syms = HashMap::new();
    let mut primary = Vec::new();
    for (x, t, s, mut p) in partials {
        merge_posting_map(&mut xml, x);
        merge_posting_map(&mut tags, t);
        merge_posting_map(&mut syms, s);
        primary.append(&mut p);
    }
    (xml, tags, syms, primary)
}

fn merge_posting_map(dst: &mut HashMap<String, Vec<Posting>>, src: HashMap<String, Vec<Posting>>) {
    for (k, mut v) in src {
        dst.entry(k).or_default().append(&mut v);
    }
}

pub(crate) fn build_lazy_xml_id_map(
    root: &Path,
    base: &IndexImage,
) -> HashMap<String, Vec<Posting>> {
    let xml_ids: Vec<u32> = (0..base.file_count() as u32)
        .filter(|&fid| base.file_meta(fid).is_some_and(|m| m.is_xml()))
        .collect();
    if xml_ids.is_empty() {
        return HashMap::new();
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(xml_ids.len());
    if workers <= 1 || xml_ids.len() < 32 {
        let mut buf = Vec::with_capacity(16 * 1024);
        let finders = XmlScanFinders::default();
        let mut map: HashMap<String, Vec<Posting>> = HashMap::new();
        for fid in xml_ids {
            if let Some(p) = base.file_full_path(root, fid)
                && read_file_into(&p, &mut buf).is_ok()
            {
                scan_xml_ids_bytes(&buf, &finders, |id, line| {
                    map.entry(id.to_string()).or_default().push(Posting {
                        file_id: fid,
                        line_no: line,
                    });
                });
            }
        }
        return map;
    }

    let chunk_size = xml_ids.len().div_ceil(workers);
    let partials: Vec<HashMap<String, Vec<Posting>>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in xml_ids.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut buf = Vec::with_capacity(16 * 1024);
                let finders = XmlScanFinders::default();
                let mut local: HashMap<String, Vec<Posting>> = HashMap::new();
                for &fid in chunk {
                    if let Some(p) = base.file_full_path(root, fid)
                        && read_file_into(&p, &mut buf).is_ok()
                    {
                        scan_xml_ids_bytes(&buf, &finders, |id, line| {
                            local.entry(id.to_string()).or_default().push(Posting {
                                file_id: fid,
                                line_no: line,
                            });
                        });
                    }
                }
                local
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut merged = HashMap::new();
    for p in partials {
        merge_posting_map(&mut merged, p);
    }
    merged
}

pub(crate) fn build_lazy_test_tag_map(
    root: &Path,
    base: &IndexImage,
) -> HashMap<String, Vec<Posting>> {
    let kt_ids: Vec<u32> = (0..base.file_count() as u32)
        .filter(|&fid| base.file_meta(fid).is_some_and(|m| m.is_kotlin()))
        .collect();
    if kt_ids.is_empty() {
        return HashMap::new();
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(1)
        .min(kt_ids.len());
    let chunk_size = kt_ids.len().div_ceil(workers.max(1));
    let partials: Vec<HashMap<String, Vec<Posting>>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in kt_ids.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut buf = Vec::with_capacity(16 * 1024);
                let mut tags_buf = Vec::new();
                let mut local: HashMap<String, Vec<Posting>> = HashMap::new();
                for &fid in chunk {
                    if let Some(p) = base.file_full_path(root, fid)
                        && read_file_into(&p, &mut buf).is_ok()
                    {
                        tags_buf.clear();
                        scan_kt_test_tags_bytes(&buf, &mut tags_buf);
                        for (tag, line) in tags_buf.drain(..) {
                            local.entry(tag).or_default().push(Posting {
                                file_id: fid,
                                line_no: line,
                            });
                        }
                    }
                }
                local
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut merged = HashMap::new();
    for p in partials {
        merge_posting_map(&mut merged, p);
    }
    merged
}

/// Helper used by Debug CI tests to verify 200,000-entry binary cache size, `mmap` load,
/// O(log N) XML ID queries, and `< 25 MB` memory without writing 200,000 APFS inodes on every run.
#[doc(hidden)]
pub fn write_synthetic_scale_cache(project_root: &Path, total_files: usize) -> io::Result<PathBuf> {
    let canonical_root = canonicalize_root(project_root);
    let root_hash = fnv1a_64(canonical_root.to_string_lossy().as_bytes());
    let cache_path = cache_file_path_for_root(&canonical_root)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cache directory unavailable"))?;

    let xml_count = total_files / 5;
    let code_count = total_files - xml_count;
    let num_modules = 100usize;
    let mut path_slab = Vec::with_capacity(total_files * 20);
    let mut dirs = Vec::with_capacity(num_modules * 11);
    let mut files = Vec::with_capacity(total_files);
    let mut layout_name_idx = Vec::with_capacity(xml_count);
    let mut code_name_idx = Vec::with_capacity(code_count);
    let mut pkg_dir_idx = Vec::with_capacity(num_modules * 10);
    let mut xml_ids: HashMap<String, Vec<Posting>> = HashMap::with_capacity(xml_count);
    let mut test_tags: HashMap<String, Vec<Posting>> = HashMap::with_capacity(2048);
    let mut symbols: HashMap<String, Vec<Posting>> = HashMap::with_capacity(4096);

    let xml_per_mod = xml_count / num_modules;
    for m in 0..num_modules {
        let dir_rel = format!("modules/mod_{m:03}/src/main/res/layout");
        let dir_id = dirs.len() as u32;
        let path_off = path_slab.len() as u32;
        let path_len = dir_rel.len() as u16;
        path_slab.extend_from_slice(dir_rel.as_bytes());
        let first_file = files.len() as u32;
        let count = if m + 1 == num_modules {
            xml_count - m * xml_per_mod
        } else {
            xml_per_mod
        };
        dirs.push(DirMeta {
            path_off,
            first_file,
            file_count: count as u32,
            mtime_nsec: 0,
            mtime_sec: 1_700_000_000,
            path_len,
            pkg_off: 0,
            pkg_len: 0,
            module_len: compute_dir_module_len(&dir_rel),
        });
        for i in 0..count {
            let fid = files.len() as u32;
            let fname = format!("lay_{m:03}_{i:04}.xml");
            let name_off = path_slab.len() as u32;
            let name_len = fname.len() as u16;
            path_slab.extend_from_slice(fname.as_bytes());
            let flags = FILE_FLAG_XML_LAYOUT
                | FILE_FLAG_IS_LAYOUT_DIR
                | FILE_FLAG_IS_MAIN_SRC
                | FILE_FLAG_IS_PRIMARY_LAYOUT;
            files.push(FileMeta {
                dir_id,
                name_off,
                name_len,
                flags,
                primary_decl_line: 0,
                _reserved: 0,
            });
            layout_name_idx.push(HashIdEntry {
                hash: fnv1a_32(fname.as_bytes()),
                id: fid,
            });
            xml_ids
                .entry(format!("tv_m{m:03}_{i:04}"))
                .or_default()
                .push(Posting {
                    file_id: fid,
                    line_no: 4,
                });
        }
    }

    let pkgs_per_mod = 10usize;
    let total_code_dirs = num_modules * pkgs_per_mod;
    let code_per_dir = code_count / total_code_dirs;
    let mut created_code = 0usize;
    for m in 0..num_modules {
        for p in 0..pkgs_per_mod {
            let dir_rel = format!("modules/mod_{m:03}/src/main/java/com/corp/m{m:03}/p{p:02}");
            let dir_id = dirs.len() as u32;
            let path_off = path_slab.len() as u32;
            let path_len = dir_rel.len() as u16;
            path_slab.extend_from_slice(dir_rel.as_bytes());
            let (pkg_off, pkg_len) = compute_dir_pkg_span(&dir_rel);
            let first_file = files.len() as u32;
            let is_last = m + 1 == num_modules && p + 1 == pkgs_per_mod;
            let count = if is_last {
                code_count - created_code
            } else {
                code_per_dir
            };
            created_code += count;
            dirs.push(DirMeta {
                path_off,
                first_file,
                file_count: count as u32,
                mtime_nsec: 0,
                mtime_sec: 1_700_000_000,
                path_len,
                pkg_off,
                pkg_len,
                module_len: compute_dir_module_len(&dir_rel),
            });
            pkg_dir_idx.push(HashIdEntry {
                hash: fnv1a_32(&dir_rel.as_bytes()[pkg_off as usize..(pkg_off + pkg_len) as usize]),
                id: dir_id,
            });
            for i in 0..count {
                let fid = files.len() as u32;
                let fname = format!("Screen{m:03}_{p:02}_{i:04}.kt");
                let name_off = path_slab.len() as u32;
                let name_len = fname.len() as u16;
                path_slab.extend_from_slice(fname.as_bytes());
                files.push(FileMeta {
                    dir_id,
                    name_off,
                    name_len,
                    flags: FILE_FLAG_KOTLIN | FILE_FLAG_IS_MAIN_SRC,
                    primary_decl_line: 3,
                    _reserved: 0,
                });
                code_name_idx.push(HashIdEntry {
                    hash: fnv1a_32(fname.as_bytes()),
                    id: fid,
                });
                if i == 0 {
                    test_tags
                        .entry(format!("tag_m{m:03}_p{p:02}"))
                        .or_default()
                        .push(Posting {
                            file_id: fid,
                            line_no: 6,
                        });
                    symbols
                        .entry(format!("CardM{m:03}P{p:02}"))
                        .or_default()
                        .push(Posting {
                            file_id: fid,
                            line_no: 5,
                        });
                }
            }
        }
    }

    layout_name_idx.sort_unstable_by_key(|e| (e.hash, e.id));
    code_name_idx.sort_unstable_by_key(|e| (e.hash, e.id));
    pkg_dir_idx.sort_unstable_by_key(|e| (e.hash, e.id));

    let bytes = encode_image_bytes(ImageBuildInput {
        root_hash,
        git_fingerprint: 0,
        header_flags: HEADER_FLAG_XML_INDEXED
            | HEADER_FLAG_TEST_TAG_INDEXED
            | HEADER_FLAG_SYMBOLS_INDEXED,
        path_slab,
        dirs,
        files,
        layout_name_idx,
        code_name_idx,
        pkg_dir_idx,
        xml_ids,
        test_tags,
        symbols,
    })?;
    atomic_write_cache(&cache_path, &bytes)?;
    Ok(cache_path)
}
