use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const CACHE_MAGIC: [u8; 8] = *b"AUISRC01";
pub(crate) const FOOTER_MAGIC: [u8; 8] = *b"AUISEND1";
pub(crate) const CACHE_VERSION: u32 = 1;
pub(crate) const HEADER_SIZE: usize = 160;
pub(crate) const FOOTER_SIZE: usize = 24;
pub(crate) const SECTION_COUNT: usize = 14;

pub(crate) const HEADER_FLAG_XML_INDEXED: u32 = 1 << 0;
pub(crate) const HEADER_FLAG_TEST_TAG_INDEXED: u32 = 1 << 1;
pub(crate) const HEADER_FLAG_SYMBOLS_INDEXED: u32 = 1 << 2;
pub(crate) const HEADER_FLAG_GIT_PRESENT: u32 = 1 << 3;

pub const FILE_FLAG_XML_LAYOUT: u16 = 1 << 0;
pub const FILE_FLAG_XML_MENU: u16 = 1 << 1;
pub const FILE_FLAG_KOTLIN: u16 = 1 << 2;
pub const FILE_FLAG_JAVA: u16 = 1 << 3;
pub const FILE_FLAG_IS_LAYOUT_DIR: u16 = 1 << 4;
pub const FILE_FLAG_IS_MAIN_SRC: u16 = 1 << 5;
pub const FILE_FLAG_IS_PRIMARY_LAYOUT: u16 = 1 << 6;

pub(crate) const SEC_PATH_SLAB: usize = 0;
pub(crate) const SEC_DIRS: usize = 1;
pub(crate) const SEC_FILES: usize = 2;
pub(crate) const SEC_LAYOUT_NAME_IDX: usize = 3;
pub(crate) const SEC_CODE_NAME_IDX: usize = 4;
pub(crate) const SEC_PKG_DIR_IDX: usize = 5;
pub(crate) const SEC_STR_SLAB: usize = 6;
pub(crate) const SEC_XML_ID_DICT: usize = 7;
pub(crate) const SEC_XML_ID_POSTINGS: usize = 8;
pub(crate) const SEC_TEST_TAG_DICT: usize = 9;
pub(crate) const SEC_TEST_TAG_POSTINGS: usize = 10;
pub(crate) const SEC_SYMBOL_DICT: usize = 11;
pub(crate) const SEC_SYMBOL_POSTINGS: usize = 12;

pub(crate) const DIR_STRIDE: usize = 32;
pub(crate) const FILE_STRIDE: usize = 16;
pub(crate) const HASH_ID_STRIDE: usize = 8;
pub(crate) const DICT_STRIDE: usize = 12;
pub(crate) const POSTING_STRIDE: usize = 8;

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Compact fixed-size per-file metadata stored directly in the binary cache.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMeta {
    pub dir_id: u32,
    pub name_off: u32,
    pub name_len: u16,
    pub flags: u16,
    pub primary_decl_line: u16,
    pub _reserved: u16,
}

const _: () = assert!(std::mem::size_of::<FileMeta>() <= 24);
const _: () = assert!(std::mem::size_of::<FileMeta>() == FILE_STRIDE);

/// Compact per-directory metadata with nanosecond `mtime` for parallel incremental validation.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirMeta {
    pub path_off: u32,
    pub first_file: u32,
    pub file_count: u32,
    pub mtime_nsec: u32,
    pub mtime_sec: i64,
    pub path_len: u16,
    pub pkg_off: u16,
    pub pkg_len: u16,
    pub module_len: u16,
}

const _: () = assert!(std::mem::size_of::<DirMeta>() == DIR_STRIDE);

/// 8-byte XML ID / Compose `testTag` / Kotlin-Java symbol inverted posting `(file_id, line_no)`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Posting {
    pub file_id: u32,
    pub line_no: u32,
}

const _: () = assert!(std::mem::size_of::<Posting>() == POSTING_STRIDE);

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HashIdEntry {
    pub hash: u32,
    pub id: u32,
}

const _: () = assert!(std::mem::size_of::<HashIdEntry>() == HASH_ID_STRIDE);

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DictEntry {
    pub key_hash: u32,
    pub key_off: u32,
    pub post_off: u32,
}

const _: () = assert!(std::mem::size_of::<DictEntry>() == DICT_STRIDE);

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SectionDesc {
    pub offset: u32,
    pub count: u32,
}

#[derive(Debug, Default)]
pub(crate) struct ImageBuildInput {
    pub root_hash: u64,
    pub git_fingerprint: u64,
    pub header_flags: u32,
    pub path_slab: Vec<u8>,
    pub dirs: Vec<DirMeta>,
    pub files: Vec<FileMeta>,
    pub layout_name_idx: Vec<HashIdEntry>,
    pub code_name_idx: Vec<HashIdEntry>,
    pub pkg_dir_idx: Vec<HashIdEntry>,
    pub xml_ids: HashMap<String, Vec<Posting>>,
    pub test_tags: HashMap<String, Vec<Posting>>,
    pub symbols: HashMap<String, Vec<Posting>>,
}

impl FileMeta {
    #[inline]
    pub fn is_xml(&self) -> bool {
        self.flags & (FILE_FLAG_XML_LAYOUT | FILE_FLAG_XML_MENU) != 0
    }

    #[inline]
    pub fn is_code(&self) -> bool {
        self.flags & (FILE_FLAG_KOTLIN | FILE_FLAG_JAVA) != 0
    }

    #[inline]
    pub fn is_kotlin(&self) -> bool {
        self.flags & FILE_FLAG_KOTLIN != 0
    }

    #[inline]
    pub fn layout_priority_score(&self) -> i32 {
        let mut score = 0;
        if self.flags & FILE_FLAG_IS_LAYOUT_DIR != 0 {
            score += 8;
        }
        if self.flags & FILE_FLAG_IS_MAIN_SRC != 0 {
            score += 4;
        }
        if self.flags & FILE_FLAG_IS_PRIMARY_LAYOUT != 0 {
            score += 2;
        }
        score
    }

    #[inline]
    pub fn is_main_source_set(&self) -> bool {
        self.flags & FILE_FLAG_IS_MAIN_SRC != 0
    }
}

/// Stable 32-bit FNV-1a hash used for sorted lookup tables (always exact-verified against slab bytes).
#[inline]
pub(crate) fn fnv1a_32(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for &b in bytes {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Stable 64-bit FNV-1a hash used for cache filenames and root path / git fingerprints.
#[inline]
pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Resolves the cache directory (`AUI_SOURCE_CACHE_DIR` override or platform cache root).
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("AUI_SOURCE_CACHE_DIR")
        && !override_dir.is_empty()
    {
        return Some(PathBuf::from(override_dir));
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Caches")
                .join("Android-UIInspector"),
        )
    }
    #[cfg(target_os = "windows")]
    {
        let local = std::env::var_os("LOCALAPPDATA")?;
        Some(
            PathBuf::from(local)
                .join("Android-UIInspector")
                .join("cache"),
        )
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
        Some(base.join("Android-UIInspector"))
    }
}

pub fn cache_file_path_for_root(canonical_root: &Path) -> Option<PathBuf> {
    let dir = default_cache_dir()?;
    let hash = fnv1a_64(canonical_root.to_string_lossy().as_bytes());
    Some(dir.join(format!("idx-{hash:016x}-v{CACHE_VERSION}.bin")))
}

pub(crate) fn compute_header_crc32(hdr: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&hdr[..44]);
    hasher.update(&hdr[48..HEADER_SIZE]);
    hasher.finalize()
}

/// Computes CRC32 over `body` using hardware SIMD `crc32fast`, splitting large payloads across
/// worker threads via `Hasher::combine` so 15–20 MB warm `mmap` validation stays well under 1 ms.
pub(crate) fn compute_body_crc32(body: &[u8]) -> u32 {
    const PARALLEL_THRESHOLD: usize = 2 * 1024 * 1024;
    if body.len() < PARALLEL_THRESHOLD {
        return crc32fast::hash(body);
    }
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4))
        .unwrap_or(1);
    if workers <= 1 {
        return crc32fast::hash(body);
    }
    let chunk_size = body.len().div_ceil(workers);
    let partials: Vec<crc32fast::Hasher> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in body.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut h = crc32fast::Hasher::new();
                h.update(chunk);
                h
            }));
        }
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut combined = crc32fast::Hasher::new();
    for part in partials {
        combined.combine(&part);
    }
    combined.finalize()
}

fn encode_dict_and_postings(
    map: HashMap<String, Vec<Posting>>,
    str_slab: &mut Vec<u8>,
) -> (Vec<DictEntry>, Vec<Posting>) {
    if map.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut items: Vec<(u32, String, Vec<Posting>)> = map
        .into_iter()
        .map(|(k, v)| (fnv1a_32(k.as_bytes()), k, v))
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut dict = Vec::with_capacity(items.len() + 1);
    let mut postings = Vec::new();
    for (hash, key, mut posts) in items {
        let key_off = str_slab.len() as u32;
        str_slab.extend_from_slice(key.as_bytes());
        let post_off = postings.len() as u32;
        posts.sort_unstable_by_key(|p| (p.file_id, p.line_no));
        posts.dedup();
        postings.extend_from_slice(&posts);
        dict.push(DictEntry {
            key_hash: hash,
            key_off,
            post_off,
        });
    }
    dict.push(DictEntry {
        key_hash: u32::MAX,
        key_off: str_slab.len() as u32,
        post_off: postings.len() as u32,
    });
    (dict, postings)
}

fn align4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

/// Serializes an `ImageBuildInput` into the compact `idx-<hash>-v1.bin` byte layout.
pub(crate) fn encode_image_bytes(input: ImageBuildInput) -> io::Result<Vec<u8>> {
    let mut str_slab = Vec::new();
    let (xml_dict, xml_postings) = encode_dict_and_postings(input.xml_ids, &mut str_slab);
    let (tag_dict, tag_postings) = encode_dict_and_postings(input.test_tags, &mut str_slab);
    let (sym_dict, sym_postings) = encode_dict_and_postings(input.symbols, &mut str_slab);

    let est_size = HEADER_SIZE
        + input.path_slab.len()
        + input.dirs.len() * DIR_STRIDE
        + input.files.len() * FILE_STRIDE
        + (input.layout_name_idx.len() + input.code_name_idx.len() + input.pkg_dir_idx.len())
            * HASH_ID_STRIDE
        + str_slab.len()
        + (xml_dict.len() + tag_dict.len() + sym_dict.len()) * DICT_STRIDE
        + (xml_postings.len() + tag_postings.len() + sym_postings.len()) * POSTING_STRIDE
        + FOOTER_SIZE
        + 64;

    let mut out = Vec::with_capacity(est_size);
    out.resize(HEADER_SIZE, 0);
    let mut sections = [SectionDesc::default(); SECTION_COUNT];

    let check_u32 = |v: usize| -> io::Result<u32> {
        u32::try_from(v)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "cache section exceeds 4 GiB"))
    };

    align4(&mut out);
    sections[SEC_PATH_SLAB] = SectionDesc {
        offset: check_u32(out.len())?,
        count: check_u32(input.path_slab.len())?,
    };
    out.extend_from_slice(&input.path_slab);

    align4(&mut out);
    sections[SEC_DIRS] = SectionDesc {
        offset: check_u32(out.len())?,
        count: check_u32(input.dirs.len())?,
    };
    for d in &input.dirs {
        out.extend_from_slice(&d.path_off.to_le_bytes());
        out.extend_from_slice(&d.first_file.to_le_bytes());
        out.extend_from_slice(&d.file_count.to_le_bytes());
        out.extend_from_slice(&d.mtime_nsec.to_le_bytes());
        out.extend_from_slice(&d.mtime_sec.to_le_bytes());
        out.extend_from_slice(&d.path_len.to_le_bytes());
        out.extend_from_slice(&d.pkg_off.to_le_bytes());
        out.extend_from_slice(&d.pkg_len.to_le_bytes());
        out.extend_from_slice(&d.module_len.to_le_bytes());
    }

    align4(&mut out);
    sections[SEC_FILES] = SectionDesc {
        offset: check_u32(out.len())?,
        count: check_u32(input.files.len())?,
    };
    for f in &input.files {
        out.extend_from_slice(&f.dir_id.to_le_bytes());
        out.extend_from_slice(&f.name_off.to_le_bytes());
        out.extend_from_slice(&f.name_len.to_le_bytes());
        out.extend_from_slice(&f.flags.to_le_bytes());
        out.extend_from_slice(&f.primary_decl_line.to_le_bytes());
        out.extend_from_slice(&f._reserved.to_le_bytes());
    }

    for (sec_idx, entries) in [
        (SEC_LAYOUT_NAME_IDX, &input.layout_name_idx),
        (SEC_CODE_NAME_IDX, &input.code_name_idx),
        (SEC_PKG_DIR_IDX, &input.pkg_dir_idx),
    ] {
        align4(&mut out);
        sections[sec_idx] = SectionDesc {
            offset: check_u32(out.len())?,
            count: check_u32(entries.len())?,
        };
        for e in entries {
            out.extend_from_slice(&e.hash.to_le_bytes());
            out.extend_from_slice(&e.id.to_le_bytes());
        }
    }

    align4(&mut out);
    sections[SEC_STR_SLAB] = SectionDesc {
        offset: check_u32(out.len())?,
        count: check_u32(str_slab.len())?,
    };
    out.extend_from_slice(&str_slab);

    for (dict_sec, dict_entries, post_sec, post_entries) in [
        (
            SEC_XML_ID_DICT,
            &xml_dict,
            SEC_XML_ID_POSTINGS,
            &xml_postings,
        ),
        (
            SEC_TEST_TAG_DICT,
            &tag_dict,
            SEC_TEST_TAG_POSTINGS,
            &tag_postings,
        ),
        (
            SEC_SYMBOL_DICT,
            &sym_dict,
            SEC_SYMBOL_POSTINGS,
            &sym_postings,
        ),
    ] {
        align4(&mut out);
        sections[dict_sec] = SectionDesc {
            offset: check_u32(out.len())?,
            count: check_u32(dict_entries.len())?,
        };
        for d in dict_entries {
            out.extend_from_slice(&d.key_hash.to_le_bytes());
            out.extend_from_slice(&d.key_off.to_le_bytes());
            out.extend_from_slice(&d.post_off.to_le_bytes());
        }
        align4(&mut out);
        sections[post_sec] = SectionDesc {
            offset: check_u32(out.len())?,
            count: check_u32(post_entries.len())?,
        };
        for p in post_entries {
            out.extend_from_slice(&p.file_id.to_le_bytes());
            out.extend_from_slice(&p.line_no.to_le_bytes());
        }
    }

    align4(&mut out);
    let body_end = out.len();
    let total_file_size = (body_end + FOOTER_SIZE) as u64;
    let body_crc32 = compute_body_crc32(&out[HEADER_SIZE..body_end]);

    out[0..8].copy_from_slice(&CACHE_MAGIC);
    out[8..12].copy_from_slice(&CACHE_VERSION.to_le_bytes());
    out[12..16].copy_from_slice(&input.header_flags.to_le_bytes());
    out[16..24].copy_from_slice(&input.root_hash.to_le_bytes());
    out[24..32].copy_from_slice(&input.git_fingerprint.to_le_bytes());
    out[32..40].copy_from_slice(&total_file_size.to_le_bytes());
    out[40..44].copy_from_slice(&body_crc32.to_le_bytes());
    for (i, sec) in sections.iter().enumerate() {
        let base = 48 + i * 8;
        out[base..base + 4].copy_from_slice(&sec.offset.to_le_bytes());
        out[base + 4..base + 8].copy_from_slice(&sec.count.to_le_bytes());
    }
    let header_crc32 = compute_header_crc32(&out[..HEADER_SIZE]);
    out[44..48].copy_from_slice(&header_crc32.to_le_bytes());

    out.extend_from_slice(&FOOTER_MAGIC);
    out.extend_from_slice(&total_file_size.to_le_bytes());
    out.extend_from_slice(&body_crc32.to_le_bytes());
    out.extend_from_slice(&header_crc32.to_le_bytes());
    debug_assert_eq!(out.len() as u64, total_file_size);
    Ok(out)
}

/// Atomically writes `bytes` to `target_path` via a sibling temp file + `rename`.
pub(crate) fn atomic_write_cache(target_path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("idx.bin");
    let tmp = target_path.with_file_name(format!("{fname}.tmp.{}.{seq}", std::process::id()));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, target_path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}
