use memchr::{memchr, memmem};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Maximum bytes read when inspecting a Kotlin/Java `package` declaration header.
pub(crate) const PACKAGE_HEADER_READ_LIMIT: usize = 4096;

/// Reusable SIMD-accelerated finders owned per worker thread to avoid re-initializing searchers.
pub(crate) struct XmlScanFinders {
    plus_id: memmem::Finder<'static>,
    android_id: memmem::Finder<'static>,
    comment_open: memmem::Finder<'static>,
    comment_close: memmem::Finder<'static>,
}

impl Default for XmlScanFinders {
    fn default() -> Self {
        Self {
            plus_id: memmem::Finder::new(b"@+id/"),
            android_id: memmem::Finder::new(b"android:id"),
            comment_open: memmem::Finder::new(b"<!--"),
            comment_close: memmem::Finder::new(b"-->"),
        }
    }
}

/// Extracted lightweight symbols and Compose metadata from a single `.kt` / `.java` file.
#[derive(Debug, Default)]
pub(crate) struct CodeScanResult {
    pub primary_decl_line: u16,
    pub extra_symbols: Vec<(String, u32)>,
    pub test_tags: Vec<(String, u32)>,
}

/// Reads an entire file into a reusable byte buffer without UTF-8 validation or per-file allocation.
pub(crate) fn read_file_into(path: &Path, buf: &mut Vec<u8>) -> io::Result<()> {
    buf.clear();
    let mut file = File::open(path)?;
    if let Ok(meta) = file.metadata() {
        let len = usize::try_from(meta.len()).unwrap_or(0);
        if len <= 16 * 1024 * 1024 {
            buf.reserve(len);
        }
    }
    file.read_to_end(buf)?;
    Ok(())
}

/// Iterates over every non-comment byte slice of a single XML line, updating multi-line
/// `in_comment` state across lines. Correctly handles inline comments followed by code
/// (`<!-- note --> android:id="@+id/foo"`) and multiple comments on the same line.
pub(crate) fn for_each_uncommented_xml_segment<'a>(
    line: &'a [u8],
    in_comment: &mut bool,
    open_finder: &memmem::Finder<'_>,
    close_finder: &memmem::Finder<'_>,
    mut on_seg: impl FnMut(&'a [u8]),
) {
    let mut rest = line;
    while !rest.is_empty() {
        if *in_comment {
            if let Some(end) = close_finder.find(rest) {
                *in_comment = false;
                rest = &rest[end + 3..];
            } else {
                return;
            }
        } else if let Some(start) = open_finder.find(rest) {
            if start > 0 {
                on_seg(&rest[..start]);
            }
            let after_open = &rest[start + 4..];
            if let Some(end) = close_finder.find(after_open) {
                rest = &after_open[end + 3..];
            } else {
                *in_comment = true;
                return;
            }
        } else {
            on_seg(rest);
            return;
        }
    }
}

#[inline]
fn is_xml_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.'
}

/// Extracts `android:id="@+id/<name>"` definitions (and optionally `android:id="@id/<name>"`
/// fallback references) from an uncommented XML segment. Strictly excludes non-`android:id`
/// attributes such as `app:layout_constraintTop_toBottomOf="@+id/bar"`.
fn extract_android_ids_from_segment(
    seg: &[u8],
    android_id_finder: &memmem::Finder<'_>,
    allow_at_id_ref: bool,
    mut on_hit: impl FnMut(&str, bool),
) {
    let mut offset = 0;
    while let Some(pos) = android_id_finder.find(&seg[offset..]) {
        let abs = offset + pos;
        offset = abs + b"android:id".len();
        // Left boundary must be segment start or ASCII whitespace (rejects `foo_android:id`).
        if abs > 0 && !seg[abs - 1].is_ascii_whitespace() {
            continue;
        }
        let mut i = offset;
        while i < seg.len() && seg[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= seg.len() || seg[i] != b'=' {
            continue;
        }
        i += 1;
        while i < seg.len() && seg[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= seg.len() {
            continue;
        }
        let quote = seg[i];
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        i += 1;
        let (is_plus, prefix_len) = if seg[i..].starts_with(b"@+id/") {
            (true, 5)
        } else if allow_at_id_ref && seg[i..].starts_with(b"@id/") {
            (false, 4)
        } else {
            continue;
        };
        i += prefix_len;
        let id_start = i;
        while i < seg.len() && is_xml_id_byte(seg[i]) {
            i += 1;
        }
        if i > id_start && i < seg.len() && seg[i] == quote {
            if let Ok(id_str) = std::str::from_utf8(&seg[id_start..i]) {
                on_hit(id_str, is_plus);
            }
            offset = i + 1;
        }
    }
}

/// Scans raw XML file bytes with `memchr` NEON SIMD and invokes `on_id(id_name, line_no_1based)`
/// for every real `android:id="@+id/<name>"` definition outside XML comments.
pub(crate) fn scan_xml_ids_bytes(
    bytes: &[u8],
    finders: &XmlScanFinders,
    mut on_id: impl FnMut(&str, u32),
) {
    if finders.plus_id.find(bytes).is_none() || finders.android_id.find(bytes).is_none() {
        return;
    }
    let mut in_comment = false;
    let mut line_no: u32 = 0;
    let mut cursor = 0;
    while cursor <= bytes.len() {
        let line_end = match memchr(b'\n', &bytes[cursor..]) {
            Some(rel) => cursor + rel,
            None => bytes.len(),
        };
        line_no = line_no.saturating_add(1);
        let mut line = &bytes[cursor..line_end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        if !line.is_empty() {
            for_each_uncommented_xml_segment(
                line,
                &mut in_comment,
                &finders.comment_open,
                &finders.comment_close,
                |seg| {
                    extract_android_ids_from_segment(seg, &finders.android_id, false, |id, _| {
                        on_id(id, line_no);
                    });
                },
            );
        }
        if line_end == bytes.len() {
            break;
        }
        cursor = line_end + 1;
    }
}

/// Locates a specific `res_id` definition (`android:id="@+id/<res_id>"`, with fallback to
/// `android:id="@id/<res_id>"`) inside raw XML bytes.
pub(crate) fn find_xml_id_line_bytes(bytes: &[u8], res_id: &str) -> Option<usize> {
    let finders = XmlScanFinders::default();
    finders.android_id.find(bytes)?;
    let mut in_comment = false;
    let mut fallback_line = None;
    let mut line_no: usize = 0;
    let mut cursor = 0;
    while cursor <= bytes.len() {
        let line_end = match memchr(b'\n', &bytes[cursor..]) {
            Some(rel) => cursor + rel,
            None => bytes.len(),
        };
        line_no += 1;
        let mut line = &bytes[cursor..line_end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        let mut exact_hit = None;
        if !line.is_empty() {
            for_each_uncommented_xml_segment(
                line,
                &mut in_comment,
                &finders.comment_open,
                &finders.comment_close,
                |seg| {
                    if exact_hit.is_some() {
                        return;
                    }
                    extract_android_ids_from_segment(seg, &finders.android_id, true, |id, plus| {
                        if id == res_id {
                            if plus {
                                exact_hit = Some(line_no);
                            } else if fallback_line.is_none() {
                                fallback_line = Some(line_no);
                            }
                        }
                    });
                },
            );
        }
        if let Some(hit) = exact_hit {
            return Some(hit);
        }
        if line_end == bytes.len() {
            break;
        }
        cursor = line_end + 1;
    }
    fallback_line
}

pub(crate) fn find_xml_id_line(path: &Path, res_id: &str) -> Option<usize> {
    let mut buf = Vec::new();
    read_file_into(path, &mut buf).ok()?;
    find_xml_id_line_bytes(&buf, res_id)
}

#[inline]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

/// Finds the byte offset of `//` outside double-quoted string literals.
fn find_line_comment_outside_strings(seg: &[u8]) -> Option<usize> {
    let mut i = 0;
    let mut in_string = false;
    while i < seg.len() {
        let b = seg[i];
        if in_string {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
        } else if b == b'"' {
            in_string = true;
            i += 1;
        } else if b == b'/' && i + 1 < seg.len() && seg[i + 1] == b'/' {
            return Some(i);
        } else {
            i += 1;
        }
    }
    None
}

/// Strips `/* ... */` and `// ...` comments from a single Kotlin/Java source line, yielding
/// uncommented byte slices without allocation.
fn for_each_uncommented_code_segment<'a>(
    line: &'a [u8],
    in_block_comment: &mut bool,
    mut on_seg: impl FnMut(&'a [u8]),
) {
    let mut rest = line;
    while !rest.is_empty() {
        if *in_block_comment {
            if let Some(end) = memmem::find(rest, b"*/") {
                *in_block_comment = false;
                rest = &rest[end + 2..];
            } else {
                return;
            }
        } else {
            let line_comment = find_line_comment_outside_strings(rest);
            let block_start = memmem::find(rest, b"/*");
            match (line_comment, block_start) {
                (Some(lc), Some(bs)) if lc < bs => {
                    if lc > 0 {
                        on_seg(&rest[..lc]);
                    }
                    return;
                }
                (Some(lc), None) => {
                    if lc > 0 {
                        on_seg(&rest[..lc]);
                    }
                    return;
                }
                (_, Some(bs)) => {
                    if bs > 0 {
                        on_seg(&rest[..bs]);
                    }
                    let after_open = &rest[bs + 2..];
                    if let Some(end) = memmem::find(after_open, b"*/") {
                        rest = &after_open[end + 2..];
                    } else {
                        *in_block_comment = true;
                        return;
                    }
                }
                (None, None) => {
                    on_seg(rest);
                    return;
                }
            }
        }
    }
}

fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if first.is_ascii_whitespace() {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if last.is_ascii_whitespace() {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn extract_keyword_ident<'a>(
    seg: &'a [u8],
    keyword: &[u8],
    start_from: usize,
) -> Option<(usize, &'a str)> {
    let mut offset = start_from;
    while let Some(pos) = memmem::find(&seg[offset..], keyword) {
        let abs = offset + pos;
        let after_kw = abs + keyword.len();
        offset = after_kw;
        if abs > 0 && is_ident_byte(seg[abs - 1]) {
            continue;
        }
        let mut i = after_kw;
        while i < seg.len() && seg[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= seg.len() || !is_ident_start_byte(seg[i]) {
            continue;
        }
        let id_start = i;
        while i < seg.len() && is_ident_byte(seg[i]) {
            i += 1;
        }
        if let Ok(name) = std::str::from_utf8(&seg[id_start..i]) {
            return Some((i, name));
        }
    }
    None
}

fn extract_composable_fun_name(seg: &[u8]) -> Option<&str> {
    let mut offset = 0;
    while let Some(pos) = memmem::find(&seg[offset..], b"fun ") {
        let abs = offset + pos;
        offset = abs + 4;
        if abs > 0 && is_ident_byte(seg[abs - 1]) {
            continue;
        }
        let mut i = abs + 4;
        while i < seg.len() && seg[i].is_ascii_whitespace() {
            i += 1;
        }
        // Skip optional Kotlin generic parameter list `fun <T> Foo(`
        if i < seg.len() && seg[i] == b'<' {
            let mut depth = 0usize;
            while i < seg.len() {
                if seg[i] == b'<' {
                    depth += 1;
                } else if seg[i] == b'>' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                }
                i += 1;
            }
            while i < seg.len() && seg[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        if i >= seg.len() || !is_ident_start_byte(seg[i]) {
            continue;
        }
        let id_start = i;
        while i < seg.len() && is_ident_byte(seg[i]) {
            i += 1;
        }
        let id_end = i;
        // Skip receiver extension prefix `fun Scope.Foo(`
        while i < seg.len() && seg[i] == b'.' {
            i += 1;
            let next_start = i;
            while i < seg.len() && is_ident_byte(seg[i]) {
                i += 1;
            }
            if i > next_start {
                let mut k = i;
                while k < seg.len() && seg[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < seg.len() && seg[k] == b'(' {
                    return std::str::from_utf8(&seg[next_start..i]).ok();
                }
            }
        }
        while i < seg.len() && seg[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < seg.len() && seg[i] == b'(' {
            return std::str::from_utf8(&seg[id_start..id_end]).ok();
        }
    }
    None
}

fn extract_test_tags_from_segment(seg: &[u8], line_no: u32, out: &mut Vec<(String, u32)>) {
    let mut offset = 0;
    while let Some(pos) = memmem::find(&seg[offset..], b"testTag(") {
        let after = offset + pos + b"testTag(".len();
        let mut rest = trim_ascii(&seg[after..]);
        if let Some(after_named) = rest.strip_prefix(b"tag") {
            let after_named = trim_ascii(after_named);
            if let Some(after_eq) = after_named.strip_prefix(b"=") {
                rest = trim_ascii(after_eq);
            }
        }
        if let Some(quoted) = rest.strip_prefix(b"\"")
            && let Some(end_q) = memchr(b'"', quoted)
        {
            if end_q > 0
                && let Ok(tag) = std::str::from_utf8(&quoted[..end_q])
            {
                out.push((tag.to_string(), line_no));
            }
            let consumed = (quoted.as_ptr() as usize - seg.as_ptr() as usize) + end_q + 1;
            offset = consumed.min(seg.len());
            continue;
        }
        offset = after;
    }
}

/// Scans a Kotlin or Java file's raw bytes in a single pass to extract:
/// - `primary_decl_line`: 1-based line of `class`/`interface`/`object` matching `file_stem`
/// - `extra_symbols`: non-stem type declarations + Compose `@Composable` function names
/// - `test_tags`: Compose `Modifier.testTag("...")` literals (Kotlin files only)
pub(crate) fn scan_code_symbols_bytes(
    bytes: &[u8],
    file_stem: &str,
    is_kotlin: bool,
) -> CodeScanResult {
    let mut res = CodeScanResult::default();
    let has_test_tag = is_kotlin && memmem::find(bytes, b"testTag(").is_some();
    let has_composable = is_kotlin && memmem::find(bytes, b"@Composable").is_some();
    let mut in_block_comment = false;
    let mut composable_window: u8 = 0;
    let mut line_no: u32 = 0;
    let mut cursor = 0;

    while cursor <= bytes.len() {
        let line_end = match memchr(b'\n', &bytes[cursor..]) {
            Some(rel) => cursor + rel,
            None => bytes.len(),
        };
        line_no = line_no.saturating_add(1);
        let mut line = &bytes[cursor..line_end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }

        let mut saw_non_empty = false;
        let mut saw_composable_here = false;
        for_each_uncommented_code_segment(line, &mut in_block_comment, |seg| {
            let trimmed = trim_ascii(seg);
            if trimmed.is_empty() {
                return;
            }
            saw_non_empty = true;
            if has_test_tag {
                extract_test_tags_from_segment(trimmed, line_no, &mut res.test_tags);
            }
            if has_composable && memmem::find(trimmed, b"@Composable").is_some() {
                composable_window = 4;
                saw_composable_here = true;
            }
            if composable_window > 0
                && let Some(fun_name) = extract_composable_fun_name(trimmed)
            {
                res.extra_symbols.push((fun_name.to_string(), line_no));
                composable_window = 0;
            }
            for kw in [
                b"class ".as_slice(),
                b"interface ".as_slice(),
                b"object ".as_slice(),
            ] {
                let mut pos = 0;
                while let Some((next_pos, name)) = extract_keyword_ident(trimmed, kw, pos) {
                    pos = next_pos;
                    if name == file_stem && res.primary_decl_line == 0 {
                        res.primary_decl_line = line_no.min(u16::MAX as u32) as u16;
                    } else if name != file_stem {
                        res.extra_symbols.push((name.to_string(), line_no));
                    }
                }
            }
        });

        if saw_non_empty && !saw_composable_here && composable_window > 0 {
            composable_window -= 1;
        }

        if line_end == bytes.len() {
            break;
        }
        cursor = line_end + 1;
    }

    res
}

/// Scans only Compose `testTag(...)` literals from raw Kotlin bytes (used for lazy cold scans).
pub(crate) fn scan_kt_test_tags_bytes(bytes: &[u8], out: &mut Vec<(String, u32)>) {
    if memmem::find(bytes, b"testTag(").is_none() {
        return;
    }
    let mut in_block_comment = false;
    let mut line_no: u32 = 0;
    let mut cursor = 0;
    while cursor <= bytes.len() {
        let line_end = match memchr(b'\n', &bytes[cursor..]) {
            Some(rel) => cursor + rel,
            None => bytes.len(),
        };
        line_no = line_no.saturating_add(1);
        let mut line = &bytes[cursor..line_end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        if !line.is_empty() {
            for_each_uncommented_code_segment(line, &mut in_block_comment, |seg| {
                extract_test_tags_from_segment(seg, line_no, out);
            });
        }
        if line_end == bytes.len() {
            break;
        }
        cursor = line_end + 1;
    }
}

/// Reads ONLY the first 4 KiB of a source file to check its `package` declaration.
pub(crate) fn file_declares_package(path: &Path, expected_pkg: &str) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut buf = [0u8; PACKAGE_HEADER_READ_LIMIT];
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    bytes_declare_package(&buf[..filled], expected_pkg)
}

pub(crate) fn bytes_declare_package(bytes: &[u8], expected_pkg: &str) -> bool {
    let expected = expected_pkg.as_bytes();
    let mut cursor = 0;
    for _ in 0..24 {
        if cursor > bytes.len() {
            break;
        }
        let line_end = match memchr(b'\n', &bytes[cursor..]) {
            Some(rel) => cursor + rel,
            None => bytes.len(),
        };
        let trimmed = trim_ascii(&bytes[cursor..line_end]);
        if let Some(rest) = trimmed.strip_prefix(b"package ") {
            let mut pkg = trim_ascii(rest);
            if let Some(stripped) = pkg.strip_suffix(b";") {
                pkg = trim_ascii(stripped);
            }
            return pkg == expected;
        }
        if line_end == bytes.len() {
            break;
        }
        cursor = line_end + 1;
    }
    false
}

/// Pre-builds keyword patterns outside the line loop (zero per-line `format!` allocations)
/// and locates the 1-based declaration line of `simple_name`.
pub(crate) fn find_class_decl_line(path: &Path, simple_name: &str) -> Option<usize> {
    let mut buf = Vec::new();
    read_file_into(path, &mut buf).ok()?;
    find_class_decl_line_bytes(&buf, simple_name)
}

pub(crate) fn find_class_decl_line_bytes(bytes: &[u8], simple_name: &str) -> Option<usize> {
    let class_pat = format!("class {simple_name}");
    let object_pat = format!("object {simple_name}");
    let iface_pat = format!("interface {simple_name}");
    let finders = [
        (memmem::Finder::new(class_pat.as_bytes()), class_pat.len()),
        (memmem::Finder::new(object_pat.as_bytes()), object_pat.len()),
        (memmem::Finder::new(iface_pat.as_bytes()), iface_pat.len()),
    ];

    let mut in_block_comment = false;
    let mut line_no = 0usize;
    let mut cursor = 0;
    while cursor <= bytes.len() {
        let line_end = match memchr(b'\n', &bytes[cursor..]) {
            Some(rel) => cursor + rel,
            None => bytes.len(),
        };
        line_no += 1;
        let mut line = &bytes[cursor..line_end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        let mut found = false;
        if !line.is_empty() {
            for_each_uncommented_code_segment(line, &mut in_block_comment, |seg| {
                if found {
                    return;
                }
                let trimmed = trim_ascii(seg);
                if trimmed.is_empty() || trimmed.starts_with(b"*") {
                    return;
                }
                for (finder, pat_len) in &finders {
                    let mut search_start = 0;
                    while let Some(pos) = finder.find(&trimmed[search_start..]) {
                        let abs = search_start + pos;
                        let left_ok = abs == 0 || !is_ident_byte(trimmed[abs - 1]);
                        let after = abs + *pat_len;
                        let right_ok = after >= trimmed.len() || !is_ident_byte(trimmed[after]);
                        if left_ok && right_ok {
                            found = true;
                            return;
                        }
                        search_start = after;
                    }
                }
            });
        }
        if found {
            return Some(line_no);
        }
        if line_end == bytes.len() {
            break;
        }
        cursor = line_end + 1;
    }
    None
}

/// Counts total lines in a file using `memchr` SIMD without allocating a `String`.
pub(crate) fn count_file_lines(path: &Path) -> Option<usize> {
    let mut buf = Vec::new();
    read_file_into(path, &mut buf).ok()?;
    if buf.is_empty() {
        return Some(1);
    }
    let newlines = memchr::memchr_iter(b'\n', &buf).count();
    let lines = if buf.last() == Some(&b'\n') {
        newlines
    } else {
        newlines + 1
    };
    Some(lines.max(1))
}

/// Locates a specific `testTag("<tag>")` / `testTag(tag = "<tag>")` outside comments in `path`.
pub(crate) fn find_test_tag_line(path: &Path, target_tag: &str) -> Option<usize> {
    let mut buf = Vec::new();
    read_file_into(path, &mut buf).ok()?;
    let mut tags = Vec::new();
    scan_kt_test_tags_bytes(&buf, &mut tags);
    tags.into_iter()
        .find(|(t, _)| t == target_tag)
        .map(|(_, line)| line as usize)
}

/// Locates `R.id.<res_id>` usage outside comments without allocating per-line strings.
pub(crate) fn find_resource_id_usage_line(path: &Path, res_id: &str) -> Option<usize> {
    let mut buf = Vec::new();
    read_file_into(path, &mut buf).ok()?;
    let needle = format!("R.id.{res_id}");
    let finder = memmem::Finder::new(needle.as_bytes());
    finder.find(&buf)?;
    let mut line_no = 0usize;
    let mut cursor = 0;
    while cursor <= buf.len() {
        let line_end = match memchr(b'\n', &buf[cursor..]) {
            Some(rel) => cursor + rel,
            None => buf.len(),
        };
        line_no += 1;
        let trimmed = trim_ascii(&buf[cursor..line_end]);
        if !trimmed.starts_with(b"//")
            && !trimmed.starts_with(b"*")
            && finder.find(trimmed).is_some()
        {
            return Some(line_no);
        }
        if line_end == buf.len() {
            break;
        }
        cursor = line_end + 1;
    }
    None
}
