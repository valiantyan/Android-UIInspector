use crate::cache::{
    CACHE_MAGIC, CACHE_VERSION, DICT_STRIDE, DIR_STRIDE, DictEntry, DirMeta, FILE_STRIDE,
    FOOTER_MAGIC, FOOTER_SIZE, FileMeta, HASH_ID_STRIDE, HEADER_FLAG_GIT_PRESENT,
    HEADER_FLAG_SYMBOLS_INDEXED, HEADER_FLAG_TEST_TAG_INDEXED, HEADER_FLAG_XML_INDEXED,
    HEADER_SIZE, POSTING_STRIDE, Posting, SEC_CODE_NAME_IDX, SEC_DIRS, SEC_FILES,
    SEC_LAYOUT_NAME_IDX, SEC_PATH_SLAB, SEC_PKG_DIR_IDX, SEC_STR_SLAB, SEC_SYMBOL_DICT,
    SEC_SYMBOL_POSTINGS, SEC_TEST_TAG_DICT, SEC_TEST_TAG_POSTINGS, SEC_XML_ID_DICT,
    SEC_XML_ID_POSTINGS, SECTION_COUNT, SectionDesc, compute_body_crc32, compute_header_crc32,
    fnv1a_32,
};
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// Read-only memory-mapped file wrapper (Unix `libc::mmap`, safe `fs::read` fallback elsewhere).
#[derive(Debug)]
struct MmapRegion {
    #[cfg(unix)]
    ptr: *mut libc::c_void,
    #[cfg(unix)]
    len: usize,
    #[cfg(not(unix))]
    bytes: Vec<u8>,
}

#[cfg(unix)]
unsafe impl Send for MmapRegion {}
#[cfg(unix)]
unsafe impl Sync for MmapRegion {}

impl MmapRegion {
    #[cfg(unix)]
    fn map_file(file: &File) -> io::Result<Self> {
        use std::os::unix::io::AsRawFd;
        let len = usize::try_from(file.metadata()?.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "cache file size overflow"))?;
        if len < HEADER_SIZE + FOOTER_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cache file truncated",
            ));
        }
        // SAFETY: Valid file descriptor, length > 0, read-only private mapping; unmapped on Drop.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { ptr, len })
    }

    #[cfg(not(unix))]
    fn map_file(file: &File) -> io::Result<Self> {
        use std::io::Read;
        let mut f = file;
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes)?;
        Ok(Self { bytes })
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        #[cfg(unix)]
        {
            // SAFETY: Mapping is live for the entire lifetime of `Self` and `len > 0`.
            unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
        }
        #[cfg(not(unix))]
        {
            &self.bytes
        }
    }
}

#[cfg(unix)]
impl Drop for MmapRegion {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            // SAFETY: `self.ptr` and `self.len` came from a successful `libc::mmap`.
            unsafe {
                libc::munmap(self.ptr, self.len);
            }
        }
    }
}

#[derive(Debug)]
enum BackingBytes {
    Mmap(MmapRegion),
    Owned(Vec<u8>),
}

impl BackingBytes {
    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Mmap(m) => m.as_slice(),
            Self::Owned(v) => v.as_slice(),
        }
    }
}

/// Zero-copy validated binary view over a persisted or in-memory source index image.
#[derive(Debug)]
pub(crate) struct IndexImage {
    backing: BackingBytes,
    header_flags: u32,
    root_hash: u64,
    git_fingerprint: u64,
    sections: [SectionDesc; SECTION_COUNT],
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[inline]
fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline]
fn read_i64_le(bytes: &[u8], off: usize) -> i64 {
    i64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

impl IndexImage {
    pub(crate) fn from_owned(bytes: Vec<u8>, expected_root_hash: u64) -> io::Result<Self> {
        Self::parse_and_validate(BackingBytes::Owned(bytes), expected_root_hash, false)
    }

    /// Maps `path` read-only via `mmap` and validates magic, version, root hash, header/body CRC32,
    /// footer, and all section bounds. On corruption or mismatch, safely returns `Err`.
    pub(crate) fn load_mmap(path: &Path, expected_root_hash: u64) -> io::Result<Self> {
        let file = File::open(path)?;
        let region = MmapRegion::map_file(&file)?;
        Self::parse_and_validate(BackingBytes::Mmap(region), expected_root_hash, true)
    }

    fn parse_and_validate(
        backing: BackingBytes,
        expected_root_hash: u64,
        verify_body_crc: bool,
    ) -> io::Result<Self> {
        let bytes = backing.as_slice();
        if bytes.len() < HEADER_SIZE + FOOTER_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cache too short",
            ));
        }
        if bytes[0..8] != CACHE_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid cache magic",
            ));
        }
        let version = read_u32_le(bytes, 8);
        if version != CACHE_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported cache version {version}"),
            ));
        }
        let header_flags = read_u32_le(bytes, 12);
        let root_hash = read_u64_le(bytes, 16);
        if root_hash != expected_root_hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cache root hash mismatch",
            ));
        }
        let git_fingerprint = read_u64_le(bytes, 24);
        let total_file_size = read_u64_le(bytes, 32);
        if total_file_size != bytes.len() as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cache file length mismatch",
            ));
        }
        let body_crc32 = read_u32_le(bytes, 40);
        let header_crc32 = read_u32_le(bytes, 44);
        if compute_header_crc32(&bytes[..HEADER_SIZE]) != header_crc32 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "header crc32 mismatch",
            ));
        }

        let footer_start = bytes.len() - FOOTER_SIZE;
        if bytes[footer_start..footer_start + 8] != FOOTER_MAGIC
            || read_u64_le(bytes, footer_start + 8) != total_file_size
            || read_u32_le(bytes, footer_start + 16) != body_crc32
            || read_u32_le(bytes, footer_start + 20) != header_crc32
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "footer validation failed",
            ));
        }

        let strides = [
            1usize,
            DIR_STRIDE,
            FILE_STRIDE,
            HASH_ID_STRIDE,
            HASH_ID_STRIDE,
            HASH_ID_STRIDE,
            1,
            DICT_STRIDE,
            POSTING_STRIDE,
            DICT_STRIDE,
            POSTING_STRIDE,
            DICT_STRIDE,
            POSTING_STRIDE,
            1,
        ];
        let mut sections = [SectionDesc::default(); SECTION_COUNT];
        for (i, &stride) in strides.iter().enumerate() {
            let base = 48 + i * 8;
            let offset = read_u32_le(bytes, base);
            let count = read_u32_le(bytes, base + 4);
            let byte_len = (count as usize).checked_mul(stride).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "section size overflow")
            })?;
            let start = offset as usize;
            let end = start.checked_add(byte_len).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "section end overflow")
            })?;
            if count > 0 && (start < HEADER_SIZE || end > footer_start) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "section out of file bounds",
                ));
            }
            sections[i] = SectionDesc { offset, count };
        }

        if verify_body_crc {
            let actual_body_crc = compute_body_crc32(&bytes[HEADER_SIZE..footer_start]);
            if actual_body_crc != body_crc32 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "body crc32 mismatch",
                ));
            }
        }

        Ok(Self {
            backing,
            header_flags,
            root_hash,
            git_fingerprint,
            sections,
        })
    }

    #[inline]
    pub(crate) fn byte_len(&self) -> usize {
        self.backing.as_slice().len()
    }

    #[inline]
    pub(crate) fn is_mmap(&self) -> bool {
        matches!(self.backing, BackingBytes::Mmap(_))
    }

    #[inline]
    pub(crate) fn root_hash(&self) -> u64 {
        self.root_hash
    }

    #[inline]
    pub(crate) fn git_fingerprint(&self) -> u64 {
        self.git_fingerprint
    }

    #[inline]
    pub(crate) fn has_git_present(&self) -> bool {
        self.header_flags & HEADER_FLAG_GIT_PRESENT != 0
    }

    #[inline]
    pub(crate) fn has_xml_id_index(&self) -> bool {
        self.header_flags & HEADER_FLAG_XML_INDEXED != 0
    }

    #[inline]
    pub(crate) fn has_test_tag_index(&self) -> bool {
        self.header_flags & HEADER_FLAG_TEST_TAG_INDEXED != 0
    }

    #[inline]
    pub(crate) fn has_symbol_index(&self) -> bool {
        self.header_flags & HEADER_FLAG_SYMBOLS_INDEXED != 0
    }

    #[inline]
    pub(crate) fn dir_count(&self) -> usize {
        self.sections[SEC_DIRS].count as usize
    }

    #[inline]
    pub(crate) fn file_count(&self) -> usize {
        self.sections[SEC_FILES].count as usize
    }

    #[inline]
    fn path_slab(&self) -> &[u8] {
        let s = self.sections[SEC_PATH_SLAB];
        let start = s.offset as usize;
        &self.backing.as_slice()[start..start + s.count as usize]
    }

    #[inline]
    fn str_slab(&self) -> &[u8] {
        let s = self.sections[SEC_STR_SLAB];
        let start = s.offset as usize;
        &self.backing.as_slice()[start..start + s.count as usize]
    }

    #[inline]
    pub(crate) fn dir_meta(&self, dir_id: u32) -> Option<DirMeta> {
        let sec = self.sections[SEC_DIRS];
        if dir_id >= sec.count {
            return None;
        }
        let b = self.backing.as_slice();
        let off = sec.offset as usize + (dir_id as usize) * DIR_STRIDE;
        Some(DirMeta {
            path_off: read_u32_le(b, off),
            first_file: read_u32_le(b, off + 4),
            file_count: read_u32_le(b, off + 8),
            mtime_nsec: read_u32_le(b, off + 12),
            mtime_sec: read_i64_le(b, off + 16),
            path_len: read_u16_le(b, off + 24),
            pkg_off: read_u16_le(b, off + 26),
            pkg_len: read_u16_le(b, off + 28),
            module_len: read_u16_le(b, off + 30),
        })
    }

    #[inline]
    pub(crate) fn file_meta(&self, file_id: u32) -> Option<FileMeta> {
        let sec = self.sections[SEC_FILES];
        if file_id >= sec.count {
            return None;
        }
        let b = self.backing.as_slice();
        let off = sec.offset as usize + (file_id as usize) * FILE_STRIDE;
        Some(FileMeta {
            dir_id: read_u32_le(b, off),
            name_off: read_u32_le(b, off + 4),
            name_len: read_u16_le(b, off + 8),
            flags: read_u16_le(b, off + 10),
            primary_decl_line: read_u16_le(b, off + 12),
            _reserved: read_u16_le(b, off + 14),
        })
    }

    #[inline]
    pub(crate) fn dir_rel_path(&self, dir: &DirMeta) -> &str {
        let slab = self.path_slab();
        let start = dir.path_off as usize;
        let end = start.saturating_add(dir.path_len as usize);
        slab.get(start..end)
            .and_then(|s| std::str::from_utf8(s).ok())
            .unwrap_or("")
    }

    #[inline]
    pub(crate) fn dir_pkg_rel(&self, dir: &DirMeta) -> Option<&str> {
        if dir.pkg_len == 0 {
            return None;
        }
        let rel = self.dir_rel_path(dir);
        let start = dir.pkg_off as usize;
        rel.get(start..start.saturating_add(dir.pkg_len as usize))
    }

    #[inline]
    pub(crate) fn dir_module_prefix(&self, dir: &DirMeta) -> Option<&str> {
        if dir.module_len == 0 {
            return None;
        }
        self.dir_rel_path(dir).get(..dir.module_len as usize)
    }

    #[inline]
    pub(crate) fn file_name(&self, meta: &FileMeta) -> &str {
        let slab = self.path_slab();
        let start = meta.name_off as usize;
        let end = start.saturating_add(meta.name_len as usize);
        slab.get(start..end)
            .and_then(|s| std::str::from_utf8(s).ok())
            .unwrap_or("")
    }

    pub(crate) fn file_rel_path(&self, file_id: u32) -> Option<String> {
        let meta = self.file_meta(file_id)?;
        let dir = self.dir_meta(meta.dir_id)?;
        let dir_rel = self.dir_rel_path(&dir);
        let fname = self.file_name(&meta);
        if dir_rel.is_empty() {
            Some(fname.to_string())
        } else {
            let mut s = String::with_capacity(dir_rel.len() + 1 + fname.len());
            s.push_str(dir_rel);
            s.push('/');
            s.push_str(fname);
            Some(s)
        }
    }

    pub(crate) fn file_full_path(&self, root: &Path, file_id: u32) -> Option<PathBuf> {
        let meta = self.file_meta(file_id)?;
        let dir = self.dir_meta(meta.dir_id)?;
        let dir_rel = self.dir_rel_path(&dir);
        let fname = self.file_name(&meta);
        if dir_rel.is_empty() {
            Some(root.join(fname))
        } else {
            Some(root.join(dir_rel).join(fname))
        }
    }

    fn search_hash_id_section(&self, sec_idx: usize, target_hash: u32, mut on_id: impl FnMut(u32)) {
        let sec = self.sections[sec_idx];
        let count = sec.count as usize;
        if count == 0 {
            return;
        }
        let b = self.backing.as_slice();
        let base = sec.offset as usize;
        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if read_u32_le(b, base + mid * HASH_ID_STRIDE) < target_hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut i = lo;
        while i < count {
            let off = base + i * HASH_ID_STRIDE;
            if read_u32_le(b, off) != target_hash {
                break;
            }
            on_id(read_u32_le(b, off + 4));
            i += 1;
        }
    }

    pub(crate) fn lookup_layouts_by_name(&self, fname: &str, mut on_file: impl FnMut(u32)) {
        let target = fname.as_bytes();
        self.search_hash_id_section(SEC_LAYOUT_NAME_IDX, fnv1a_32(target), |file_id| {
            if let Some(meta) = self.file_meta(file_id)
                && self.file_name(&meta).as_bytes() == target
            {
                on_file(file_id);
            }
        });
    }

    pub(crate) fn lookup_code_by_name(&self, fname: &str, mut on_file: impl FnMut(u32)) {
        let target = fname.as_bytes();
        self.search_hash_id_section(SEC_CODE_NAME_IDX, fnv1a_32(target), |file_id| {
            if let Some(meta) = self.file_meta(file_id)
                && self.file_name(&meta).as_bytes() == target
            {
                on_file(file_id);
            }
        });
    }

    pub(crate) fn lookup_dirs_by_pkg(&self, pkg_rel_slash: &str, mut on_dir: impl FnMut(DirMeta)) {
        let target = pkg_rel_slash.as_bytes();
        self.search_hash_id_section(SEC_PKG_DIR_IDX, fnv1a_32(target), |dir_id| {
            if let Some(dir) = self.dir_meta(dir_id)
                && self.dir_pkg_rel(&dir).map(str::as_bytes) == Some(target)
            {
                on_dir(dir);
            }
        });
    }

    /// Finds the exact `file_id` for a normalized `/` relative path in O(log N) time.
    pub(crate) fn find_file_id_by_rel_path(&self, rel_slash: &str) -> Option<u32> {
        let (dir_rel, fname) = match rel_slash.rsplit_once('/') {
            Some((d, f)) => (d, f),
            None => ("", rel_slash),
        };
        let mut found = None;
        let mut check = |file_id: u32| {
            if found.is_some() {
                return;
            }
            if let Some(meta) = self.file_meta(file_id)
                && let Some(dir) = self.dir_meta(meta.dir_id)
                && self.dir_rel_path(&dir) == dir_rel
            {
                found = Some(file_id);
            }
        };
        if fname.ends_with(".xml") {
            self.lookup_layouts_by_name(fname, &mut check);
        } else {
            self.lookup_code_by_name(fname, &mut check);
        }
        found
    }

    fn read_dict_entry(&self, sec_idx: usize, idx: usize) -> DictEntry {
        let sec = self.sections[sec_idx];
        let b = self.backing.as_slice();
        let off = sec.offset as usize + idx * DICT_STRIDE;
        DictEntry {
            key_hash: read_u32_le(b, off),
            key_off: read_u32_le(b, off + 4),
            post_off: read_u32_le(b, off + 8),
        }
    }

    fn lookup_dict_postings(
        &self,
        dict_sec: usize,
        post_sec: usize,
        key: &str,
        mut on_posting: impl FnMut(Posting),
    ) {
        let sec = self.sections[dict_sec];
        let total_entries = sec.count as usize;
        if total_entries < 2 {
            return;
        }
        let key_count = total_entries - 1;
        let target = key.as_bytes();
        let target_hash = fnv1a_32(target);

        let mut lo = 0usize;
        let mut hi = key_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.read_dict_entry(dict_sec, mid).key_hash < target_hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }

        let str_slab = self.str_slab();
        let p_sec = self.sections[post_sec];
        let b = self.backing.as_slice();
        let p_base = p_sec.offset as usize;
        let p_count = p_sec.count as usize;

        let mut i = lo;
        while i < key_count {
            let cur = self.read_dict_entry(dict_sec, i);
            if cur.key_hash != target_hash {
                break;
            }
            let next = self.read_dict_entry(dict_sec, i + 1);
            if let Some(kbytes) = str_slab.get(cur.key_off as usize..next.key_off as usize)
                && kbytes == target
            {
                let ps = (cur.post_off as usize).min(p_count);
                let pe = (next.post_off as usize).min(p_count);
                for pidx in ps..pe {
                    let poff = p_base + pidx * POSTING_STRIDE;
                    on_posting(Posting {
                        file_id: read_u32_le(b, poff),
                        line_no: read_u32_le(b, poff + 4),
                    });
                }
                return;
            }
            i += 1;
        }
    }

    pub(crate) fn lookup_xml_id_postings(&self, res_id: &str, on_posting: impl FnMut(Posting)) {
        self.lookup_dict_postings(SEC_XML_ID_DICT, SEC_XML_ID_POSTINGS, res_id, on_posting);
    }

    pub(crate) fn lookup_test_tag_postings(&self, tag: &str, on_posting: impl FnMut(Posting)) {
        self.lookup_dict_postings(SEC_TEST_TAG_DICT, SEC_TEST_TAG_POSTINGS, tag, on_posting);
    }

    pub(crate) fn lookup_symbol_postings(&self, symbol: &str, on_posting: impl FnMut(Posting)) {
        self.lookup_dict_postings(SEC_SYMBOL_DICT, SEC_SYMBOL_POSTINGS, symbol, on_posting);
    }

    fn collect_dict_excluding(
        &self,
        dict_sec: usize,
        post_sec: usize,
        is_excluded: impl Fn(u32) -> bool,
    ) -> HashMap<String, Vec<Posting>> {
        let sec = self.sections[dict_sec];
        let total = sec.count as usize;
        if total < 2 {
            return HashMap::new();
        }
        let key_count = total - 1;
        let str_slab = self.str_slab();
        let p_sec = self.sections[post_sec];
        let b = self.backing.as_slice();
        let p_base = p_sec.offset as usize;
        let p_count = p_sec.count as usize;
        let mut out = HashMap::with_capacity(key_count);
        for i in 0..key_count {
            let cur = self.read_dict_entry(dict_sec, i);
            let next = self.read_dict_entry(dict_sec, i + 1);
            let Some(kbytes) = str_slab.get(cur.key_off as usize..next.key_off as usize) else {
                continue;
            };
            let Ok(kstr) = std::str::from_utf8(kbytes) else {
                continue;
            };
            let ps = (cur.post_off as usize).min(p_count);
            let pe = (next.post_off as usize).min(p_count);
            let mut posts = Vec::new();
            for pidx in ps..pe {
                let poff = p_base + pidx * POSTING_STRIDE;
                let file_id = read_u32_le(b, poff);
                if !is_excluded(file_id) {
                    posts.push(Posting {
                        file_id,
                        line_no: read_u32_le(b, poff + 4),
                    });
                }
            }
            if !posts.is_empty() {
                out.insert(kstr.to_string(), posts);
            }
        }
        out
    }

    pub(crate) fn collect_xml_ids_excluding(
        &self,
        is_excluded: impl Fn(u32) -> bool,
    ) -> HashMap<String, Vec<Posting>> {
        self.collect_dict_excluding(SEC_XML_ID_DICT, SEC_XML_ID_POSTINGS, is_excluded)
    }

    pub(crate) fn collect_test_tags_excluding(
        &self,
        is_excluded: impl Fn(u32) -> bool,
    ) -> HashMap<String, Vec<Posting>> {
        self.collect_dict_excluding(SEC_TEST_TAG_DICT, SEC_TEST_TAG_POSTINGS, is_excluded)
    }

    pub(crate) fn collect_symbols_excluding(
        &self,
        is_excluded: impl Fn(u32) -> bool,
    ) -> HashMap<String, Vec<Posting>> {
        self.collect_dict_excluding(SEC_SYMBOL_DICT, SEC_SYMBOL_POSTINGS, is_excluded)
    }
}
