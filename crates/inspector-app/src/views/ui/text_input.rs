use std::collections::VecDeque;
use std::ops::Range;

/// Hard upper bound for undo/redo history entries per single-line input to prevent unbounded
/// memory growth on long-lived inputs (invariants.md §6).
pub const MAX_UNDO_HISTORY: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
struct UndoSnapshot {
    content: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
}

/// Outcome of dispatching a single key press against [`TextBuffer`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KeyDispatchOutcome {
    pub consumed: bool,
    pub changed: bool,
    pub selection_changed: bool,
    pub press_enter: Option<(bool, bool)>,
}

/// Pure-Rust single-line text editing buffer with UTF-8/UTF-16 safe indexing, macOS IME marked
/// composition state, word navigation, and bounded undo/redo history.
#[derive(Debug, Clone, Default)]
pub struct TextBuffer {
    content: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    pre_mark_snapshot: Option<UndoSnapshot>,
    undo_stack: VecDeque<UndoSnapshot>,
    redo_stack: VecDeque<UndoSnapshot>,
}

/// Clamps any byte offset downward to the nearest valid UTF-8 character boundary within `s`.
pub fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Normalizes pasted or committed single-line input by turning CR/LF line breaks into spaces.
pub fn sanitize_single_line(text: &str) -> String {
    if !text.contains(['\n', '\r']) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punctuation,
}

fn classify_char(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punctuation
    }
}

impl TextBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn selected_range(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    pub fn selection_reversed(&self) -> bool {
        self.selection_reversed
    }

    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked_range.clone()
    }

    pub fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub fn selected_text(&self) -> &str {
        let range = self.clamp_range(&self.selected_range);
        &self.content[range]
    }

    fn snapshot(&self) -> UndoSnapshot {
        UndoSnapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
            selection_reversed: self.selection_reversed,
        }
    }

    fn push_undo_snapshot(&mut self, snap: UndoSnapshot) {
        if self.undo_stack.back() == Some(&snap) {
            return;
        }
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(snap);
        self.redo_stack.clear();
    }

    fn clamp_range(&self, range: &Range<usize>) -> Range<usize> {
        let a = clamp_char_boundary(&self.content, range.start);
        let b = clamp_char_boundary(&self.content, range.end);
        if a <= b { a..b } else { b..a }
    }

    /// Programmatically replaces content (e.g. initialization or external reset) without recording
    /// a user undo entry or keeping stale IME state.
    pub fn set_text_programmatic(&mut self, value: &str) {
        let clean = sanitize_single_line(value);
        let len = clean.len();
        self.content = clean;
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        self.pre_mark_snapshot = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Replaces the entire text as a user/accessibility edit (`AccessibleAction::SetValue` / clear).
    pub fn replace_all_user(&mut self, value: &str) -> bool {
        let clean = sanitize_single_line(value);
        if self.content == clean && self.marked_range.is_none() {
            let len = self.content.len();
            self.selected_range = len..len;
            self.selection_reversed = false;
            return false;
        }
        let undo_snap = self
            .pre_mark_snapshot
            .take()
            .unwrap_or_else(|| self.snapshot());
        self.push_undo_snapshot(undo_snap);
        let len = clean.len();
        self.content = clean;
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        true
    }

    pub fn offset_from_utf16(&self, utf16_offset: usize) -> usize {
        let mut utf8_off = 0usize;
        let mut utf16_count = 0usize;
        for ch in self.content.chars() {
            if utf16_count >= utf16_offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_off += ch.len_utf8();
        }
        utf8_off
    }

    pub fn offset_to_utf16(&self, utf8_offset: usize) -> usize {
        let target = clamp_char_boundary(&self.content, utf8_offset);
        let mut utf16_off = 0usize;
        let mut utf8_count = 0usize;
        for ch in self.content.chars() {
            if utf8_count >= target {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_off += ch.len_utf16();
        }
        utf16_off
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(range_utf16.start);
        let end = self.offset_from_utf16(range_utf16.end);
        if start <= end { start..end } else { end..start }
    }

    pub fn text_length_utf16(&self) -> usize {
        self.content.encode_utf16().count()
    }

    pub fn text_for_range_utf16(&self, range_utf16: Range<usize>) -> (Range<usize>, String) {
        let utf8_range = self.range_from_utf16(&range_utf16);
        let adjusted = self.range_to_utf16(&utf8_range);
        (adjusted, self.content[utf8_range].to_string())
    }

    pub fn selected_range_utf16(&self) -> (Range<usize>, bool) {
        (
            self.range_to_utf16(&self.selected_range),
            self.selection_reversed,
        )
    }

    pub fn marked_range_utf16(&self) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    pub fn set_selected_range_utf16(&mut self, range_utf16: Range<usize>) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
    }

    pub fn prev_char_boundary(&self, offset: usize) -> usize {
        let off = clamp_char_boundary(&self.content, offset);
        self.content[..off]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    pub fn next_char_boundary(&self, offset: usize) -> usize {
        let off = clamp_char_boundary(&self.content, offset);
        self.content[off..]
            .chars()
            .next()
            .map(|ch| off + ch.len_utf8())
            .unwrap_or(self.content.len())
    }

    pub fn prev_word_boundary(&self, offset: usize) -> usize {
        let off = clamp_char_boundary(&self.content, offset);
        let chars: Vec<(usize, char)> = self.content[..off].char_indices().collect();
        let mut idx = chars.len();
        while idx > 0 && classify_char(chars[idx - 1].1) == CharClass::Whitespace {
            idx -= 1;
        }
        if idx == 0 {
            return 0;
        }
        let target_class = classify_char(chars[idx - 1].1);
        while idx > 0 && classify_char(chars[idx - 1].1) == target_class {
            idx -= 1;
        }
        chars[idx].0
    }

    pub fn next_word_boundary(&self, offset: usize) -> usize {
        let off = clamp_char_boundary(&self.content, offset);
        let chars: Vec<(usize, char)> = self.content[off..]
            .char_indices()
            .map(|(i, ch)| (off + i, ch))
            .collect();
        let mut idx = 0usize;
        while idx < chars.len() && classify_char(chars[idx].1) == CharClass::Whitespace {
            idx += 1;
        }
        if idx >= chars.len() {
            return self.content.len();
        }
        let target_class = classify_char(chars[idx].1);
        while idx < chars.len() && classify_char(chars[idx].1) == target_class {
            idx += 1;
        }
        if idx < chars.len() {
            chars[idx].0
        } else {
            self.content.len()
        }
    }

    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        if self.content.is_empty() {
            return 0..0;
        }
        let off = clamp_char_boundary(&self.content, offset);
        let probe = if off == self.content.len() {
            self.prev_char_boundary(off)
        } else {
            off
        };
        let Some(ch) = self.content[probe..].chars().next() else {
            return 0..0;
        };
        let cls = classify_char(ch);

        let mut start = probe;
        for (i, c) in self.content[..probe].char_indices().rev() {
            if classify_char(c) == cls {
                start = i;
            } else {
                break;
            }
        }
        let mut end = probe + ch.len_utf8();
        for (rel, c) in self.content[end..].char_indices() {
            if classify_char(c) == cls {
                end = probe + ch.len_utf8() + rel + c.len_utf8();
            } else {
                break;
            }
        }
        start..end
    }

    pub fn move_to(&mut self, offset: usize) {
        let clamped = clamp_char_boundary(&self.content, offset);
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
    }

    pub fn select_to(&mut self, offset: usize) {
        let clamped = clamp_char_boundary(&self.content, offset);
        if self.selection_reversed {
            self.selected_range.start = clamped;
        } else {
            self.selected_range.end = clamped;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
    }

    pub fn select_all(&mut self) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
    }

    pub fn move_left(&mut self, extend: bool) {
        if extend {
            let target = self.prev_char_boundary(self.cursor_offset());
            self.select_to(target);
        } else if self.selected_range.is_empty() {
            let target = self.prev_char_boundary(self.cursor_offset());
            self.move_to(target);
        } else {
            let start = self.selected_range.start;
            self.move_to(start);
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        if extend {
            let target = self.next_char_boundary(self.cursor_offset());
            self.select_to(target);
        } else if self.selected_range.is_empty() {
            let target = self.next_char_boundary(self.cursor_offset());
            self.move_to(target);
        } else {
            let end = self.selected_range.end;
            self.move_to(end);
        }
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let target = self.prev_word_boundary(self.cursor_offset());
        if extend {
            self.select_to(target);
        } else {
            self.move_to(target);
        }
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let target = self.next_word_boundary(self.cursor_offset());
        if extend {
            self.select_to(target);
        } else {
            self.move_to(target);
        }
    }

    pub fn move_home(&mut self, extend: bool) {
        if extend {
            self.select_to(0);
        } else {
            self.move_to(0);
        }
    }

    pub fn move_end(&mut self, extend: bool) {
        let end = self.content.len();
        if extend {
            self.select_to(end);
        } else {
            self.move_to(end);
        }
    }

    pub fn backspace(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let prev = self.prev_char_boundary(cursor);
            if prev == cursor {
                return false;
            }
            self.selected_range = prev..cursor;
            self.selection_reversed = false;
        }
        self.replace_text_utf16(None, "")
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let next = self.next_char_boundary(cursor);
            if next == cursor {
                return false;
            }
            self.selected_range = cursor..next;
            self.selection_reversed = false;
        }
        self.replace_text_utf16(None, "")
    }

    pub fn backspace_word(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let prev = self.prev_word_boundary(cursor);
            if prev == cursor {
                return false;
            }
            self.selected_range = prev..cursor;
            self.selection_reversed = false;
        }
        self.replace_text_utf16(None, "")
    }

    pub fn delete_word_forward(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let next = self.next_word_boundary(cursor);
            if next == cursor {
                return false;
            }
            self.selected_range = cursor..next;
            self.selection_reversed = false;
        }
        self.replace_text_utf16(None, "")
    }

    pub fn delete_to_line_start(&mut self) -> bool {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            if cursor == 0 {
                return false;
            }
            self.selected_range = 0..cursor;
            self.selection_reversed = false;
        }
        self.replace_text_utf16(None, "")
    }

    /// Commits IME text or inserts plain text at `range_utf16` (or active `marked_range`, or
    /// `selected_range`). Returns `true` if `content` changed.
    pub fn replace_text_utf16(&mut self, range_utf16: Option<Range<usize>>, text: &str) -> bool {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let range = self.clamp_range(&range);
        let clean = sanitize_single_line(text);

        let before_undo = self
            .pre_mark_snapshot
            .take()
            .unwrap_or_else(|| self.snapshot());

        let mut next = String::with_capacity(self.content.len() - range.len() + clean.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(&clean);
        next.push_str(&self.content[range.end..]);

        let changed = next != self.content;
        let new_cursor = range.start + clean.len();
        if changed || before_undo.content != next {
            self.push_undo_snapshot(before_undo);
        }
        self.content = next;
        self.selected_range = new_cursor..new_cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        changed
    }

    /// Updates active macOS IME composition text (`setMarkedText:`) without polluting undo history
    /// with intermediate pinyin keystrokes.
    pub fn replace_and_mark_utf16(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) -> bool {
        if self.marked_range.is_none() && self.pre_mark_snapshot.is_none() {
            self.pre_mark_snapshot = Some(self.snapshot());
        }
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let range = self.clamp_range(&range);
        let clean = sanitize_single_line(new_text);

        let mut next = String::with_capacity(self.content.len() - range.len() + clean.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(&clean);
        next.push_str(&self.content[range.end..]);

        let changed = next != self.content;
        self.content = next;
        if !clean.is_empty() {
            self.marked_range = Some(range.start..range.start + clean.len());
        } else {
            self.marked_range = None;
            self.pre_mark_snapshot = None;
        }

        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_len_utf16 = clean.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                let s = insertion_start_utf16 + sel.start.min(inserted_len_utf16);
                let e = insertion_start_utf16 + sel.end.min(inserted_len_utf16);
                self.range_from_utf16(&(s..e))
            })
            .unwrap_or_else(|| range.start + clean.len()..range.start + clean.len());
        self.selection_reversed = false;
        changed
    }

    pub fn unmark_text(&mut self) -> bool {
        let had_mark = self.marked_range.take().is_some();
        if let Some(pre) = self.pre_mark_snapshot.take()
            && pre.content != self.content
        {
            self.push_undo_snapshot(pre);
        }
        had_mark
    }

    pub fn undo(&mut self) -> bool {
        self.marked_range = None;
        self.pre_mark_snapshot = None;
        let Some(prev) = self.undo_stack.pop_back() else {
            return false;
        };
        let cur = self.snapshot();
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(cur);
        self.content = prev.content;
        self.selected_range = self.clamp_range(&prev.selected_range);
        self.selection_reversed = prev.selection_reversed;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.marked_range = None;
        self.pre_mark_snapshot = None;
        let Some(next) = self.redo_stack.pop_back() else {
            return false;
        };
        let cur = self.snapshot();
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(cur);
        self.content = next.content;
        self.selected_range = self.clamp_range(&next.selected_range);
        self.selection_reversed = next.selection_reversed;
        true
    }

    /// Handles editing shortcuts, cursor/selection movement, clipboard, undo/redo, and Enter.
    /// Leaves printable keys, Escape, Up/Down, and window shortcuts unconsumed so IME and
    /// ancestor window handlers work cleanly.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_key_command(
        &mut self,
        key: &str,
        shift: bool,
        alt: bool,
        control: bool,
        platform: bool,
        is_macos: bool,
        clipboard_read: impl FnOnce() -> Option<String>,
        clipboard_write: impl FnOnce(String),
    ) -> KeyDispatchOutcome {
        let primary = platform || control;
        let word_mod = alt || (!is_macos && control);
        let mut out = KeyDispatchOutcome::default();

        match key {
            "enter" => {
                // Allow propagation so Workspace tree search Enter-to-select-first-match works.
                out.press_enter = Some((primary, shift));
            }
            "left" => {
                if platform {
                    self.move_home(shift);
                } else if word_mod {
                    self.move_word_left(shift);
                } else {
                    self.move_left(shift);
                }
                out.consumed = true;
                out.selection_changed = true;
            }
            "right" => {
                if platform {
                    self.move_end(shift);
                } else if word_mod {
                    self.move_word_right(shift);
                } else {
                    self.move_right(shift);
                }
                out.consumed = true;
                out.selection_changed = true;
            }
            "home" => {
                self.move_home(shift);
                out.consumed = true;
                out.selection_changed = true;
            }
            "end" => {
                self.move_end(shift);
                out.consumed = true;
                out.selection_changed = true;
            }
            "backspace" => {
                out.changed = if platform {
                    self.delete_to_line_start()
                } else if word_mod {
                    self.backspace_word()
                } else {
                    self.backspace()
                };
                out.consumed = true;
            }
            "delete" => {
                out.changed = if word_mod {
                    self.delete_word_forward()
                } else {
                    self.delete_forward()
                };
                out.consumed = true;
            }
            k if primary && k.eq_ignore_ascii_case("a") => {
                self.select_all();
                out.consumed = true;
                out.selection_changed = true;
            }
            k if primary && k.eq_ignore_ascii_case("c") => {
                let sel = self.selected_text();
                if !sel.is_empty() {
                    clipboard_write(sel.to_string());
                }
                out.consumed = true;
            }
            k if primary && k.eq_ignore_ascii_case("x") => {
                let sel = self.selected_text();
                if !sel.is_empty() {
                    clipboard_write(sel.to_string());
                    out.changed = self.replace_text_utf16(None, "");
                }
                out.consumed = true;
            }
            k if primary && k.eq_ignore_ascii_case("v") => {
                if let Some(text) = clipboard_read() {
                    out.changed = self.replace_text_utf16(None, &text);
                }
                out.consumed = true;
            }
            k if primary && k.eq_ignore_ascii_case("z") => {
                out.changed = if shift { self.redo() } else { self.undo() };
                out.consumed = true;
            }
            k if primary && k.eq_ignore_ascii_case("y") => {
                out.changed = self.redo();
                out.consumed = true;
            }
            _ => {}
        }
        out
    }

    /// Simulates focus loss: clears any active IME composition mark so callers can emit Blur.
    pub fn on_blur(&mut self) -> bool {
        self.unmark_text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_pinyin_ime_composition_commit_unmark_and_single_step_undo() {
        let mut buf = TextBuffer::new();
        assert!(buf.replace_text_utf16(None, "prefix "));
        assert_eq!(buf.text(), "prefix ");

        // Step 1: IME starts composing "ni"
        buf.replace_and_mark_utf16(None, "ni", None);
        assert_eq!(buf.text(), "prefix ni");
        assert_eq!(buf.marked_range_utf16(), Some(7..9));

        // Step 2: IME updates marked composition to "ni'hao"
        buf.replace_and_mark_utf16(None, "ni'hao", Some(6..6));
        assert_eq!(buf.text(), "prefix ni'hao");
        assert_eq!(buf.marked_range_utf16(), Some(7..13));
        assert_eq!(buf.selected_range_utf16(), (13..13, false));

        // Step 3: Candidate committed via replace_text_in_range(None, "你好")
        assert!(buf.replace_text_utf16(None, "你好"));
        assert_eq!(buf.text(), "prefix 你好");
        assert_eq!(buf.marked_range(), None);
        assert_eq!(buf.marked_range_utf16(), None);
        assert_eq!(buf.selected_range_utf16(), (9..9, false));

        // Step 4: Undo reverts the entire committed CJK phrase in one step (not intermediate pinyin)
        assert!(buf.undo());
        assert_eq!(buf.text(), "prefix ");
        assert!(buf.redo());
        assert_eq!(buf.text(), "prefix 你好");

        // Step 5: Start another composition and unmark_text keeps text while clearing marked range
        buf.replace_and_mark_utf16(None, "shijie", None);
        assert_eq!(buf.marked_range_utf16(), Some(9..15));
        assert!(buf.unmark_text());
        assert_eq!(buf.marked_range(), None);
        assert_eq!(buf.text(), "prefix 你好shijie");
    }

    #[test]
    fn mixed_cjk_ascii_and_emoji_utf8_utf16_cursor_and_selection_never_panic() {
        let mut buf = TextBuffer::new();
        // '🚀' is 4 bytes UTF-8 and 2 units UTF-16; '中' is 3 bytes UTF-8 and 1 unit UTF-16
        buf.replace_text_utf16(None, "a中🚀b文");
        assert_eq!(buf.text_length_utf16(), 1 + 1 + 2 + 1 + 1);

        // Selecting UTF-16 range covering '中🚀' (1..4) extracts exact UTF-8 slice
        let (adj, slice) = buf.text_for_range_utf16(1..4);
        assert_eq!(adj, 1..4);
        assert_eq!(slice, "中🚀");

        // Deleting that UTF-16 range leaves "ab文" on clean char boundaries
        buf.set_selected_range_utf16(1..4);
        assert_eq!(buf.selected_text(), "中🚀");
        assert!(buf.backspace());
        assert_eq!(buf.text(), "ab文");

        // Move left/right across CJK + ASCII boundaries
        buf.move_end(false);
        buf.move_left(true);
        assert_eq!(buf.selected_text(), "文");
        buf.move_left(true);
        assert_eq!(buf.selected_text(), "b文");
        assert!(buf.replace_text_utf16(None, "🎉"));
        assert_eq!(buf.text(), "a🎉");

        // Clamping mid-byte indices must land safely on valid UTF-8 boundaries
        assert_eq!(clamp_char_boundary("a🎉", 2), 1);
        assert_eq!(clamp_char_boundary("a🎉", 3), 1);
        assert_eq!(clamp_char_boundary("a🎉", 4), 1);
        assert_eq!(clamp_char_boundary("a🎉", 5), 5);
        assert_eq!(clamp_char_boundary("a🎉", 99), 5);
    }

    #[test]
    fn word_navigation_double_click_selection_and_newline_sanitization() {
        let mut buf = TextBuffer::new();
        buf.replace_text_utf16(None, "shell\ndumpsys\r\nactivity_top");
        assert_eq!(buf.text(), "shell dumpsys activity_top");

        buf.move_end(false);
        buf.move_word_left(false);
        assert_eq!(buf.cursor_offset(), "shell dumpsys ".len());
        buf.move_word_left(true);
        assert_eq!(buf.selected_text(), "dumpsys ");

        let word = buf.word_range_at(7);
        assert_eq!(&buf.text()[word], "dumpsys");

        buf.move_end(false);
        assert!(buf.backspace_word());
        assert_eq!(buf.text(), "shell dumpsys ");
        assert!(buf.delete_to_line_start());
        assert_eq!(buf.text(), "");
    }

    #[test]
    fn undo_redo_stack_is_bounded_and_clears_redo_on_new_edit() {
        let mut buf = TextBuffer::new();
        for i in 0..(MAX_UNDO_HISTORY + 30) {
            buf.replace_text_utf16(None, &format!("{},", i % 10));
        }
        assert!(buf.undo_stack.len() <= MAX_UNDO_HISTORY);

        let before_undo = buf.text().to_string();
        assert!(buf.undo());
        assert_ne!(buf.text(), before_undo);
        assert!(buf.redo());
        assert_eq!(buf.text(), before_undo);

        // New edit after undo invalidates redo branch
        assert!(buf.undo());
        buf.replace_text_utf16(None, "Z");
        assert!(!buf.redo());
    }

    #[test]
    fn key_command_supports_copy_cut_paste_undo_redo_enter_blur_and_escape_propagation() {
        let mut buf = TextBuffer::new();
        let mut clipboard: Option<String> = None;

        // Chinese IME composition -> commit
        buf.replace_and_mark_utf16(None, "zhongwen", None);
        assert!(buf.replace_text_utf16(None, "中文UI"));

        // Cmd+A -> Cmd+C -> Cmd+X -> Cmd+V
        let a = buf.handle_key_command("a", false, false, false, true, true, || None, |_| {});
        assert!(a.consumed && a.selection_changed);
        let c = buf.handle_key_command(
            "c",
            false,
            false,
            false,
            true,
            true,
            || None,
            |s| clipboard = Some(s),
        );
        assert!(c.consumed && !c.changed);
        assert_eq!(clipboard.as_deref(), Some("中文UI"));

        let x = buf.handle_key_command(
            "x",
            false,
            false,
            false,
            true,
            true,
            || None,
            |s| clipboard = Some(s),
        );
        assert!(x.consumed && x.changed);
        assert_eq!(buf.text(), "");

        let v = buf.handle_key_command(
            "v",
            false,
            false,
            false,
            true,
            true,
            || clipboard.clone(),
            |_| {},
        );
        assert!(v.consumed && v.changed);
        assert_eq!(buf.text(), "中文UI");

        // Cmd+Z / Shift+Cmd+Z
        let u = buf.handle_key_command("z", false, false, false, true, true, || None, |_| {});
        assert!(u.consumed && u.changed);
        assert_eq!(buf.text(), "");
        let r = buf.handle_key_command("z", true, false, false, true, true, || None, |_| {});
        assert!(r.consumed && r.changed);
        assert_eq!(buf.text(), "中文UI");

        // Enter emits PressEnter without stopping propagation; Escape & printable stay unconsumed
        let enter =
            buf.handle_key_command("enter", true, false, false, false, true, || None, |_| {});
        assert!(!enter.consumed);
        assert_eq!(enter.press_enter, Some((false, true)));
        let esc =
            buf.handle_key_command("escape", false, false, false, false, true, || None, |_| {});
        assert!(!esc.consumed && esc.press_enter.is_none());

        // Blur clears active IME composition mark cleanly
        buf.replace_and_mark_utf16(None, "ce", None);
        assert!(buf.marked_range().is_some());
        assert!(buf.on_blur());
        assert!(buf.marked_range().is_none());
    }
}
