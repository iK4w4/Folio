//! The editor's text and selection: plain UTF-8, positions in bytes, and
//! every movement by visible character (grapheme), never by byte or by
//! UTF-16 unit. No window types, so every rule is tested directly.
//!
//! The selection is an anchor and a caret. They are equal when nothing is
//! selected; the caret is the end that moves. Both always sit on character
//! boundaries — every entry point snaps an outside position down to the
//! boundary at or before it, so a caller can hand in a stale offset after
//! an edit without splitting a character.

use unicode_segmentation::UnicodeSegmentation;

/// One note being edited: its text and where the caret and selection are.
#[derive(Clone, Debug, Default)]
pub struct Buffer {
    text: String,
    anchor: usize,
    caret: usize,
    /// A number no other text state of any buffer has had: it changes
    /// with every edit, so work derived from the text (find matches,
    /// line starts) is reused until the text really changes.
    revision: u64,
}

/// Two buffers are equal when their text and selection are; the revision
/// only says when the text last changed.
impl PartialEq for Buffer {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.anchor == other.anchor && self.caret == other.caret
    }
}

impl Eq for Buffer {}

/// The next revision number, unique for the life of the program.
fn next_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer::default()
    }

    /// A buffer holding `text`, caret at the start, nothing selected.
    pub fn from_text(text: impl Into<String>) -> Buffer {
        Buffer {
            text: text.into(),
            anchor: 0,
            caret: 0,
            revision: next_revision(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text's revision: equal revisions mean equal text.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Where the moving end of the selection is, in bytes.
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// Where the fixed end of the selection is, in bytes.
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// The selected range, low end first. Empty when nothing is selected.
    pub fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.caret
    }

    pub fn selected_text(&self) -> &str {
        let (start, end) = self.selection();
        &self.text[start..end]
    }

    /// Replace the whole text (a note was opened, a version restored).
    /// Caret goes to the start and the selection clears. The same text
    /// again is not an edit: the revision stays, so callers reading it
    /// to tell whether the note dirtied (a replace-all that replaced
    /// every match with itself) are not told it changed.
    pub fn set_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        if text != self.text {
            self.text = text;
            self.revision = next_revision();
        }
        self.anchor = 0;
        self.caret = 0;
    }

    /// Replace the whole text and put the caret at `caret` (a note
    /// reloaded under the user, keeping their place).
    pub fn set_text_at(&mut self, text: impl Into<String>, caret: usize) {
        let text = text.into();
        if text != self.text {
            self.text = text;
            self.revision = next_revision();
        }
        self.caret = snap(&self.text, caret);
        self.anchor = self.caret;
    }

    /// Put the selection at `anchor..caret`. Positions are clamped to the
    /// text and snapped down to character boundaries.
    pub fn set_selection(&mut self, anchor: usize, caret: usize) {
        self.anchor = snap(&self.text, anchor);
        self.caret = snap(&self.text, caret);
    }

    /// Move the caret to `pos`, clearing the selection unless `extend`.
    pub fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = snap(&self.text, pos);
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    /// Select the word (or run of spaces, or run of punctuation) at `pos`,
    /// as a double click does. At the very end the last run is taken.
    pub fn select_word_at(&mut self, pos: usize) {
        let (start, end) = word_range(&self.text, pos);
        self.anchor = start;
        self.caret = end;
    }

    /// Select the whole line at `pos`, not counting its line break, as a
    /// triple click does.
    pub fn select_line_at(&mut self, pos: usize) {
        let line = self.line_of(pos);
        let (start, end) = self.line_range(line);
        self.anchor = start;
        self.caret = end;
    }

    // --- editing -------------------------------------------------------

    /// Type `insert` over the selection. The caret lands after it.
    pub fn insert(&mut self, insert: &str) {
        let (start, end) = self.selection();
        self.replace_range(start, end, insert);
    }

    /// Replace bytes `start..end` with `insert` as one edit; the caret
    /// lands after the inserted text and the selection clears. This is
    /// the one mutation find/replace and markup continuation build on, so
    /// a replace-all stays a single undo step for the caller.
    pub fn replace_range(&mut self, start: usize, end: usize, insert: &str) {
        let start = snap(&self.text, start);
        let end = snap(&self.text, end).max(start);
        // Replacing text with itself (typing a letter over the same
        // letter selected, a spell fix that changes nothing, an empty
        // insert) is not an edit: the caret still lands after it, but
        // the revision stays so the note is not marked dirty and no
        // undo step is recorded for it.
        if &self.text[start..end] != insert {
            self.text.replace_range(start..end, insert);
            self.revision = next_revision();
        }
        self.caret = start + insert.len();
        self.anchor = self.caret;
    }

    /// Delete the selection, if any. Says whether anything went.
    pub fn delete_selection(&mut self) -> bool {
        let (start, end) = self.selection();
        if start == end {
            return false;
        }
        self.text.replace_range(start..end, "");
        self.revision = next_revision();
        self.anchor = start;
        self.caret = start;
        true
    }

    /// Backspace: the selection, or the visible character before the
    /// caret. A `\r\n` pair is one character and goes together.
    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let start = prev_grapheme(&self.text, self.caret);
        if start == self.caret {
            return false;
        }
        self.text.replace_range(start..self.caret, "");
        self.revision = next_revision();
        self.anchor = start;
        self.caret = start;
        true
    }

    /// Delete: the selection, or the visible character after the caret.
    pub fn delete_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let end = next_grapheme(&self.text, self.caret);
        if end == self.caret {
            return false;
        }
        self.text.replace_range(self.caret..end, "");
        self.revision = next_revision();
        true
    }

    /// Ctrl+Backspace: back to the start of the word before the caret
    /// (spaces before it go too), or the selection.
    pub fn delete_word_back(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let start = prev_word(&self.text, self.caret);
        if start == self.caret {
            return false;
        }
        self.text.replace_range(start..self.caret, "");
        self.revision = next_revision();
        self.anchor = start;
        self.caret = start;
        true
    }

    /// Ctrl+Delete: to the end of the word after the caret, or the
    /// selection.
    pub fn delete_word_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        let end = next_word(&self.text, self.caret);
        if end == self.caret {
            return false;
        }
        self.text.replace_range(self.caret..end, "");
        self.revision = next_revision();
        true
    }

    // --- movement ------------------------------------------------------
    //
    // `extend` is Shift: the anchor stays and the caret moves. Without it,
    // Left/Right first collapse a selection to its near end instead of
    // moving, as every editor does.

    pub fn move_left(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            let (start, _) = self.selection();
            self.move_to(start, false);
            return;
        }
        let pos = prev_grapheme(&self.text, self.caret);
        self.move_to(pos, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            let (_, end) = self.selection();
            self.move_to(end, false);
            return;
        }
        let pos = next_grapheme(&self.text, self.caret);
        self.move_to(pos, extend);
    }

    /// Ctrl+Left: to the start of the word before the caret.
    pub fn move_word_left(&mut self, extend: bool) {
        let pos = prev_word(&self.text, self.caret);
        self.move_to(pos, extend);
    }

    /// Ctrl+Right: to the end of the word after the caret.
    pub fn move_word_right(&mut self, extend: bool) {
        let pos = next_word(&self.text, self.caret);
        self.move_to(pos, extend);
    }

    /// Home: to the start of the caret's line.
    pub fn move_line_start(&mut self, extend: bool) {
        let (start, _) = self.line_bounds(self.caret);
        self.move_to(start, extend);
    }

    /// End: to the end of the caret's line, before its line break.
    pub fn move_line_end(&mut self, extend: bool) {
        let (_, end) = self.line_bounds(self.caret);
        self.move_to(end, extend);
    }

    /// Ctrl+Home / Ctrl+End.
    pub fn move_document_start(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn move_document_end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    /// Up one line, keeping the column counted in visible characters.
    /// The editor's rows are wrapped paragraphs, so the app moves by row
    /// through the layout; this is the plain-text fallback (and what a
    /// single-line field wants). On the first line the caret goes to the
    /// start of the line. Only the two lines involved are looked at.
    pub fn move_up(&mut self, extend: bool) {
        let (start, _) = self.line_bounds(self.caret);
        if start == 0 {
            self.move_to(0, extend);
            return;
        }
        let column = self.text[start..snap(&self.text, self.caret).max(start)]
            .graphemes(true)
            .count();
        let (above_start, above_end) = self.line_bounds(start - 1);
        let pos = column_in(&self.text, above_start, above_end, column);
        self.move_to(pos, extend);
    }

    /// Down one line, keeping the column. On the last line the caret goes
    /// to the end of the line.
    pub fn move_down(&mut self, extend: bool) {
        let (start, end) = self.line_bounds(self.caret);
        let Some(next) = self.text[end..].find('\n').map(|i| end + i + 1) else {
            self.move_to(end, extend);
            return;
        };
        let column = self.text[start..snap(&self.text, self.caret).max(start)]
            .graphemes(true)
            .count();
        let (below_start, below_end) = self.line_bounds(next);
        let pos = column_in(&self.text, below_start, below_end, column);
        self.move_to(pos, extend);
    }

    /// The byte range of the line `pos` is on, without its break; found
    /// by looking outward from `pos`, not by splitting the whole text.
    pub fn line_bounds(&self, pos: usize) -> (usize, usize) {
        let pos = snap(&self.text, pos);
        let start = self.text[..pos].rfind('\n').map_or(0, |i| i + 1);
        let mut end = self.text[pos..]
            .find('\n')
            .map_or(self.text.len(), |i| pos + i);
        if end > start && self.text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        (start, end.max(start))
    }

    // --- lines ---------------------------------------------------------
    //
    // Lines are split on `\n`; a `\r` before it belongs to the break, not
    // to the line. Ranges never include the break. These scan the text,
    // so they cost O(text) — the app caches line starts for a big note
    // with `line_starts` instead of asking per keystroke.

    /// How many lines the text has. Empty text is one empty line, and a
    /// trailing break starts a last empty line.
    pub fn line_count(&self) -> usize {
        self.text.bytes().filter(|byte| *byte == b'\n').count() + 1
    }

    /// The 0-based line `pos` is on. A position on a line break itself
    /// belongs to the line it ends; the position after it starts the next.
    pub fn line_of(&self, pos: usize) -> usize {
        let pos = snap(&self.text, pos);
        self.text[..pos]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count()
    }

    /// Byte range of line `line` without its break. A line past the end
    /// gives the last line.
    pub fn line_range(&self, line: usize) -> (usize, usize) {
        let starts = line_starts(&self.text);
        let line = line.min(starts.len() - 1);
        let start = starts[line];
        let mut end = starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        if end > start && self.text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        (start, end)
    }

    /// The byte offset each line starts at; one entry per line.
    pub fn line_starts(&self) -> Vec<usize> {
        line_starts(&self.text)
    }

    // --- UTF-16 --------------------------------------------------------
    //
    // DirectWrite and the spell checker count UTF-16 units; the buffer
    // counts bytes. These two convert, snapping down when a position
    // falls inside a character (or between the halves of a surrogate
    // pair), so a round trip through either side is stable.

    pub fn byte_to_utf16(&self, pos: usize) -> usize {
        byte_to_utf16(&self.text, pos)
    }

    pub fn utf16_to_byte(&self, units: usize) -> usize {
        utf16_to_byte(&self.text, units)
    }
}

/// Snap `pos` down to a character boundary inside `text`.
pub fn snap(text: &str, pos: usize) -> usize {
    let mut pos = pos.min(text.len());
    while pos > 0 && !text.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

/// Start of the visible character before `pos`, or `pos` at the start.
pub fn prev_grapheme(text: &str, pos: usize) -> usize {
    let pos = snap(text, pos);
    text[..pos]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(offset, _)| offset)
}

/// End of the visible character at `pos`, or `pos` at the end.
pub fn next_grapheme(text: &str, pos: usize) -> usize {
    let pos = snap(text, pos);
    match text[pos..].graphemes(true).next() {
        Some(cluster) => pos + cluster.len(),
        None => pos,
    }
}

/// What a character is, for word movement: part of a word, space, or
/// punctuation. Underscore joins words, as in code and file names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Word,
    Space,
    Punct,
}

fn class_of(character: char) -> Class {
    if character.is_alphanumeric() || character == '_' || character == '\u{200c}' {
        Class::Word
    } else if character.is_whitespace() {
        Class::Space
    } else {
        Class::Punct
    }
}

/// Start of the word before `pos`: spaces are skipped, then the run of
/// word or punctuation characters. This is where Ctrl+Left lands and
/// Ctrl+Backspace deletes to.
pub fn prev_word(text: &str, pos: usize) -> usize {
    let mut pos = snap(text, pos);
    let mut class = None;
    while pos > 0 {
        let start = prev_grapheme(text, pos);
        let character = text[start..pos].chars().next().unwrap_or(' ');
        match class {
            None if class_of(character) == Class::Space => {}
            None => class = Some(class_of(character)),
            Some(wanted) if class_of(character) == wanted => {}
            Some(_) => break,
        }
        pos = start;
    }
    pos
}

/// End of the word after `pos`: spaces are skipped, then the run of word
/// or punctuation characters. Where Ctrl+Right lands.
pub fn next_word(text: &str, pos: usize) -> usize {
    let mut pos = snap(text, pos);
    let mut class = None;
    // By whole visible characters, as `prev_word` goes: a mark or a
    // zero-width joiner belongs to the letter before it.
    while pos < text.len() {
        let end = next_grapheme(text, pos);
        let character = text[pos..end].chars().next().unwrap_or(' ');
        match class {
            None if class_of(character) == Class::Space => {}
            None => class = Some(class_of(character)),
            Some(wanted) if class_of(character) == wanted => {}
            Some(_) => break,
        }
        pos = end;
    }
    pos
}

/// The run of one class around `pos` — the word a double click selects.
/// A position between two runs takes the run after it; at the end of the
/// text it takes the run before.
pub fn word_range(text: &str, pos: usize) -> (usize, usize) {
    let pos = snap(text, pos);
    if text.is_empty() {
        return (0, 0);
    }
    let probe = if pos < text.len() {
        pos
    } else {
        prev_grapheme(text, pos)
    };
    let class = class_of(text[probe..].chars().next().unwrap_or(' '));
    let mut start = probe;
    while start > 0 {
        let before = prev_grapheme(text, start);
        if class_of(text[before..start].chars().next().unwrap_or(' ')) != class {
            break;
        }
        start = before;
    }
    let mut end = probe;
    while end < text.len() {
        let after = next_grapheme(text, end);
        if class_of(text[end..after].chars().next().unwrap_or(' ')) != class {
            break;
        }
        end = after;
    }
    (start, end)
}

/// The byte offset `column` visible characters into `start..end`,
/// clamped to `end`.
fn column_in(text: &str, start: usize, end: usize, column: usize) -> usize {
    match text[start..end].grapheme_indices(true).nth(column) {
        Some((offset, _)) => start + offset,
        None => end,
    }
}

/// The byte offset each line of `text` starts at.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (offset, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(offset + 1);
        }
    }
    starts
}

/// One Tab / Shift+Tab over a block of lines: replace `start..end`
/// with `text`. `first_shift` is how far the first line's start
/// moved (the selection start follows it), `delta` the block's whole
/// length change (the selection end follows that).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reindent {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub first_shift: i64,
    pub delta: i64,
}

/// Indent (`shift` false, two spaces a line) or outdent (`shift`
/// true, two spaces, a tab, or one space a line) every line from the
/// line `start` sits on through `block_end`. Blank lines are not
/// indented: spaces on an empty line are trailing whitespace nobody
/// typed, and in markdown two of them read as a hard break. `None` when nothing
/// would change — Shift+Tab on lines with no indent — so the caller
/// leaves the buffer (and its dirty flag) alone instead of replacing
/// the block with itself.
pub fn reindent_block(text: &str, start: usize, block_end: usize, shift: bool) -> Option<Reindent> {
    let start = snap(text, start);
    let block_end = snap(text, block_end).max(start);
    let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let mut block = String::with_capacity(block_end - line_start + 16);
    let mut first_shift = 0i64;
    for (i, line) in text[line_start..block_end]
        .split_inclusive('\n')
        .enumerate()
    {
        if shift {
            let stripped = line
                .strip_prefix("  ")
                .or_else(|| line.strip_prefix('\t'))
                .or_else(|| line.strip_prefix(' '))
                .unwrap_or(line);
            if i == 0 {
                first_shift = -((line.len() - stripped.len()) as i64);
            }
            block.push_str(stripped);
        } else if line.trim().is_empty() {
            block.push_str(line);
        } else {
            if i == 0 {
                first_shift = 2;
            }
            block.push_str("  ");
            block.push_str(line);
        }
    }
    if block == text[line_start..block_end] {
        return None;
    }
    let delta = block.len() as i64 - (block_end - line_start) as i64;
    Some(Reindent {
        start: line_start,
        end: block_end,
        text: block,
        first_shift,
        delta,
    })
}

/// UTF-16 units before byte `pos` in `text` (snapped down first).
pub fn byte_to_utf16(text: &str, pos: usize) -> usize {
    let pos = snap(text, pos);
    text[..pos].chars().map(char::len_utf16).sum()
}

/// Byte offset of UTF-16 unit `units` in `text`. A unit count landing
/// between the halves of a surrogate pair gives that character's start;
/// past the end gives the end.
pub fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut counted = 0;
    for (offset, character) in text.char_indices() {
        if counted >= units {
            return offset;
        }
        counted += character.len_utf16();
        if counted > units {
            return offset;
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, caret: usize) -> Buffer {
        let mut buffer = Buffer::from_text(text);
        buffer.move_to(caret, false);
        buffer
    }

    #[test]
    fn typing_replaces_the_selection_and_lands_after_it() {
        let mut buffer = Buffer::from_text("hello world");
        buffer.set_selection(6, 11);
        buffer.insert("there");
        assert_eq!(buffer.text(), "hello there");
        assert_eq!(buffer.caret(), 11);
        assert!(!buffer.has_selection());
    }

    #[test]
    fn backspace_takes_a_whole_visible_character() {
        // e + combining acute, a flag, a family: one character each.
        let mut buffer = Buffer::from_text("e\u{301}🇫🇷👨‍👩‍👧‍👦x");
        buffer.move_document_end(false);
        assert!(buffer.backspace());
        assert_eq!(buffer.text(), "e\u{301}🇫🇷👨‍👩‍👧‍👦");
        assert!(buffer.backspace());
        assert_eq!(buffer.text(), "e\u{301}🇫🇷");
        assert!(buffer.backspace());
        assert_eq!(buffer.text(), "e\u{301}");
        assert!(buffer.backspace());
        assert_eq!(buffer.text(), "");
        assert!(!buffer.backspace());
    }

    #[test]
    fn backspace_takes_crlf_together() {
        let mut buffer = at("a\r\nb", 3);
        assert!(buffer.backspace());
        assert_eq!(buffer.text(), "ab");
        assert_eq!(buffer.caret(), 1);
    }

    #[test]
    fn delete_forward_and_at_the_end() {
        let mut buffer = at("abc", 1);
        assert!(buffer.delete_forward());
        assert_eq!(buffer.text(), "ac");
        buffer.move_document_end(false);
        assert!(!buffer.delete_forward());
    }

    #[test]
    fn left_and_right_collapse_a_selection_first() {
        let mut buffer = Buffer::from_text("hello");
        buffer.set_selection(4, 1);
        buffer.move_left(false);
        assert_eq!(buffer.caret(), 1);
        buffer.set_selection(1, 4);
        buffer.move_right(false);
        assert_eq!(buffer.caret(), 4);
        // With Shift the caret itself moves.
        buffer.set_selection(1, 4);
        buffer.move_left(true);
        assert_eq!(buffer.selection(), (1, 3));
    }

    #[test]
    fn movement_never_splits_a_character() {
        let mut buffer = Buffer::from_text("a👨‍👩‍👧‍👦b");
        buffer.move_right(false);
        assert_eq!(buffer.caret(), 1);
        buffer.move_right(false);
        assert_eq!(buffer.caret(), buffer.len() - 1);
        buffer.move_left(false);
        assert_eq!(buffer.caret(), 1);
    }

    #[test]
    fn word_movement_lands_on_word_edges() {
        let text = "foo  bar_baz, qux\nnext line";
        let mut buffer = Buffer::from_text(text);
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), 3, "end of foo");
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), 12, "end of bar_baz");
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), 13, "the comma is its own run");
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), 17, "end of qux");
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), 22, "across the break to next");
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 18, "start of next");
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 14, "start of qux");
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 12, "the comma");
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 5, "start of bar_baz");
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 0);
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 0, "stays at the start");
    }

    #[test]
    fn delete_word_takes_spaces_and_the_word() {
        let mut buffer = at("foo bar   ", 10);
        assert!(buffer.delete_word_back());
        assert_eq!(buffer.text(), "foo ");
        assert!(buffer.delete_word_back());
        assert_eq!(buffer.text(), "");
        let mut other = at("foo   bar", 3);
        assert!(other.delete_word_forward());
        assert_eq!(other.text(), "foo", "spaces and the word go");
    }

    #[test]
    fn select_word_takes_the_run_under_the_point() {
        let mut buffer = Buffer::from_text("foo bar, baz");
        buffer.select_word_at(5);
        assert_eq!(buffer.selected_text(), "bar");
        buffer.select_word_at(7);
        assert_eq!(buffer.selected_text(), ",");
        buffer.select_word_at(3);
        assert_eq!(buffer.selected_text(), " ", "between runs: the next run");
        // Direct ranges: the boundary takes only the following
        // run, an interior point takes the whole run both ways.
        assert_eq!(word_range("foo bar", 3), (3, 4));
        assert_eq!(word_range("foo bar", 5), (4, 7));
        assert_eq!(word_range("foo bar", 7), (4, 7), "at the end: the last run");
        buffer.select_word_at(buffer.len());
        assert_eq!(buffer.selected_text(), "baz", "at the end: the last run");
    }

    #[test]
    fn lines_are_counted_ranged_and_selected_without_the_break() {
        let mut buffer = Buffer::from_text("one\r\ntwo\n\nfour");
        assert_eq!(buffer.line_count(), 4);
        assert_eq!(buffer.line_range(0), (0, 3));
        assert_eq!(buffer.line_range(1), (5, 8));
        assert_eq!(buffer.line_range(2), (9, 9));
        assert_eq!(buffer.line_range(3), (10, 14));
        assert_eq!(buffer.line_range(99), (10, 14), "past the end: last");
        assert_eq!(buffer.line_of(0), 0);
        assert_eq!(buffer.line_of(4), 0, "on the break: the line it ends");
        assert_eq!(buffer.line_of(5), 1);
        assert_eq!(buffer.line_of(14), 3);
        buffer.select_line_at(6);
        assert_eq!(buffer.selected_text(), "two");
        assert_eq!(buffer.line_starts(), vec![0, 5, 9, 10]);
    }

    #[test]
    fn empty_and_trailing_break_line_counts() {
        assert_eq!(Buffer::new().line_count(), 1);
        assert_eq!(Buffer::from_text("a\n").line_count(), 2);
        assert_eq!(Buffer::from_text("a\n").line_range(1), (2, 2));
    }

    #[test]
    fn home_end_and_up_down_keep_the_column() {
        let mut buffer = at("abcd\nxy\nwxyz", 2);
        buffer.move_line_end(false);
        assert_eq!(buffer.caret(), 4);
        buffer.move_line_start(false);
        assert_eq!(buffer.caret(), 0);
        buffer.move_to(3, false);
        buffer.move_down(false);
        assert_eq!(buffer.caret(), 7, "clamped to the short line's end");
        buffer.move_down(false);
        assert_eq!(buffer.caret(), 10, "column 2 of the last line");
        buffer.move_down(false);
        assert_eq!(buffer.caret(), 12, "last line: to its end");
        buffer.move_up(false);
        assert_eq!(buffer.caret(), 7);
        buffer.move_up(false);
        buffer.move_up(false);
        assert_eq!(buffer.caret(), 0, "first line: to its start");
    }

    #[test]
    fn revision_bumps_on_edit_and_only_on_edit() {
        let mut buffer = Buffer::from_text("abc");
        let opened = buffer.revision();
        buffer.move_to(2, false);
        buffer.select_all();
        assert_eq!(buffer.revision(), opened, "moving is not editing");
        buffer.move_to(3, false);
        buffer.insert("d");
        let typed = buffer.revision();
        assert_ne!(typed, opened);
        assert!(buffer.backspace());
        assert_ne!(buffer.revision(), typed);
        // A no-op edit at the edge changes nothing, revision included:
        // callers read the revision to tell whether a key dirtied the
        // note.
        buffer.move_to(0, false);
        let at_start = buffer.revision();
        assert!(!buffer.backspace());
        assert_eq!(buffer.revision(), at_start);
        buffer.set_text("abcd");
        assert_ne!(buffer.revision(), at_start, "a reload is a new text");
    }

    #[test]
    fn replacing_text_with_itself_is_not_an_edit() {
        // The revision is how callers tell whether a key dirtied the
        // note and whether to record an undo step. A replace-all that
        // replaces every match with itself, a letter typed over the
        // same letter selected, and an empty insert change no text,
        // so none of them may bump it — but the caret still lands
        // after the replaced range.
        let mut buffer = Buffer::from_text("abc");
        let opened = buffer.revision();
        buffer.set_selection(1, 2);
        buffer.insert("b");
        assert_eq!(buffer.text(), "abc");
        assert_eq!(buffer.caret(), 2);
        assert_eq!(buffer.revision(), opened);
        buffer.insert("");
        assert_eq!(buffer.caret(), 2);
        assert_eq!(buffer.revision(), opened);
        buffer.replace_range(0, 3, "abc");
        assert_eq!(buffer.caret(), 3);
        assert_eq!(buffer.revision(), opened);
        buffer.set_text("abc");
        assert_eq!(buffer.caret(), 0);
        assert_eq!(buffer.revision(), opened, "the same text reloaded");
        buffer.set_text_at("abc", 2);
        assert_eq!(buffer.caret(), 2);
        assert_eq!(buffer.revision(), opened);
        // A real change still bumps it.
        buffer.insert("d");
        assert_ne!(buffer.revision(), opened);
    }

    #[test]
    fn word_movement_stops_on_grapheme_edges_not_inside_them() {
        // The combining mark belongs to the `e`; Ctrl+Right over the
        // word lands after the whole visible character, and
        // Ctrl+Left comes back to its start, never between the letter
        // and its mark.
        let text = "cafe\u{301} bar";
        let word_end = "cafe\u{301}".len();
        assert_eq!(next_word(text, 0), word_end);
        assert_eq!(prev_word(text, word_end), 0);
        let mut buffer = Buffer::from_text(text);
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), word_end);
        buffer.move_word_left(false);
        assert_eq!(buffer.caret(), 0);
        // A joined family is one visible character: word movement
        // treats it as one stop, not one per person.
        let family = "a 👨‍👩‍👧‍👦 b";
        let family_start = 2;
        let family_end = family_start + "👨‍👩‍👧‍👦".len();
        assert_eq!(next_word(family, family_start), family_end);
        assert_eq!(prev_word(family, family_end), family_start);
    }

    #[test]
    fn shift_tab_on_unindented_lines_changes_nothing() {
        // The caller replaces only on `Some`, so an unchanged block
        // never reaches replace_range and the note stays clean.
        assert_eq!(reindent_block("one\ntwo", 0, 7, true), None);
        assert_eq!(reindent_block("one\ntwo", 5, 7, true), None);
        let outdented = reindent_block("  one\n\ttwo\nthree", 0, 17, true).expect("indented");
        assert_eq!(outdented.text, "one\ntwo\nthree");
        assert_eq!(outdented.first_shift, -2);
        assert_eq!(outdented.delta, -3);
        let indented = reindent_block("one\ntwo", 0, 7, false).expect("indent always changes");
        assert_eq!(indented.text, "  one\n  two");
        assert_eq!(indented.first_shift, 2);
        assert_eq!(indented.delta, 4);
    }

    #[test]
    fn indenting_a_block_leaves_blank_lines_blank() {
        let indented =
            reindent_block("one\n\n   \ntwo", 0, 13, false).expect("indent changes the block");
        assert_eq!(indented.text, "  one\n\n   \n  two");
        assert_eq!(indented.delta, 4, "only the written lines grew");
        // A block of nothing but blank lines does not change at all,
        // so the caller leaves the note clean.
        assert_eq!(reindent_block("\n\n", 0, 2, false), None);
        assert_eq!(reindent_block("   ", 0, 3, false), None);
        // The selection start sits on a blank first line: it does not
        // move, because that line did not.
        let indented = reindent_block("\ntwo", 0, 4, false).expect("second line indents");
        assert_eq!(indented.text, "\n  two");
        assert_eq!(indented.first_shift, 0);
    }

    #[test]
    fn boundaries_do_not_panic() {
        // Empty, one character, emoji only, right-to-left only, no
        // trailing break, and a lone break: every movement and
        // deletion at both ends.
        for text in ["", "x", "👨‍👩‍👧‍👦", "سلام", "abc", "\r\n", "\n", "🇫🇷"]
        {
            let mut buffer = Buffer::from_text(text);
            buffer.move_left(false);
            buffer.move_word_left(true);
            buffer.move_up(false);
            buffer.move_line_start(false);
            assert_eq!(buffer.caret(), 0, "{text:?} at the start");
            buffer.select_all();
            assert_eq!(buffer.selected_text(), text);
            buffer.move_document_end(false);
            buffer.move_right(false);
            buffer.move_word_right(true);
            buffer.move_down(false);
            buffer.move_line_end(false);
            assert_eq!(buffer.caret(), buffer.len(), "{text:?} at the end");
            buffer.select_word_at(usize::MAX);
            buffer.select_line_at(usize::MAX);
            buffer.set_selection(usize::MAX, usize::MAX);
            assert_eq!(buffer.selection(), (buffer.len(), buffer.len()));
            assert_eq!(buffer.line_of(usize::MAX), buffer.line_count() - 1);
            let _ = buffer.line_range(usize::MAX);
            let _ = buffer.byte_to_utf16(usize::MAX);
            assert_eq!(buffer.utf16_to_byte(usize::MAX), buffer.len());
        }
        // Deleting everything, one visible character at a time, from
        // both ends.
        let mut buffer = Buffer::from_text("a👨‍👩‍👧‍👦سلام\r\n🇫🇷");
        buffer.move_document_end(false);
        while buffer.backspace() {}
        assert_eq!(buffer.text(), "");
        let mut buffer = Buffer::from_text("a👨‍👩‍👧‍👦سلام\r\n🇫🇷");
        while buffer.delete_forward() {}
        assert_eq!(buffer.text(), "");
    }

    #[test]
    fn utf8_and_utf16_positions_convert_and_snap() {
        // a(1) é(1) 𐍈(2, surrogate pair) b(1)
        let text = "aé𐍈b";
        assert_eq!(byte_to_utf16(text, 0), 0);
        assert_eq!(byte_to_utf16(text, 1), 1);
        assert_eq!(byte_to_utf16(text, 3), 2);
        assert_eq!(byte_to_utf16(text, 7), 4);
        assert_eq!(byte_to_utf16(text, 8), 5);
        assert_eq!(byte_to_utf16(text, 2), 1, "inside é snaps down");
        assert_eq!(utf16_to_byte(text, 0), 0);
        assert_eq!(utf16_to_byte(text, 2), 3);
        assert_eq!(utf16_to_byte(text, 3), 3, "mid-pair snaps to its start");
        assert_eq!(utf16_to_byte(text, 4), 7);
        assert_eq!(utf16_to_byte(text, 99), 8, "past the end is the end");
        for pos in [0, 1, 3, 7, 8] {
            assert_eq!(utf16_to_byte(text, byte_to_utf16(text, pos)), pos);
        }
    }

    #[test]
    fn stale_positions_snap_instead_of_splitting() {
        let mut buffer = Buffer::from_text("éé");
        buffer.set_selection(1, 3);
        assert_eq!(buffer.selection(), (0, 2));
        buffer.replace_range(1, 99, "x");
        assert_eq!(buffer.text(), "x");
        assert_eq!(buffer.caret(), 1);
    }

    #[test]
    fn rtl_text_moves_in_logical_order() {
        let mut buffer = Buffer::from_text("سلام x");
        buffer.move_right(false);
        assert_eq!(buffer.caret(), "س".len());
        buffer.move_word_right(false);
        assert_eq!(buffer.caret(), "سلام".len());
        assert_eq!(buffer.line_of(buffer.caret()), 0);
    }

    #[test]
    fn zwnj_keeps_a_persian_half_space_word_together() {
        let word = "می\u{200c}روم";
        let text = "می\u{200c}روم بعد";
        let end = word.len();
        let at_zwnj = "می".len();
        assert_eq!(next_word(text, 0), end);
        assert_eq!(prev_word(text, end), 0);
        assert_eq!(word_range(text, at_zwnj), (0, end));
        let mut buffer = Buffer::from_text(text);
        buffer.select_word_at(at_zwnj);
        assert_eq!(buffer.selected_text(), word);
    }
}
