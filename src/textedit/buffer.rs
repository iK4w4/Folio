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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Buffer {
    text: String,
    anchor: usize,
    caret: usize,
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
        }
    }

    pub fn text(&self) -> &str {
        &self.text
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
    /// Caret goes to the start and the selection clears.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.anchor = 0;
        self.caret = 0;
    }

    /// Replace the whole text and put the caret at `caret` (a note
    /// reloaded under the user, keeping their place).
    pub fn set_text_at(&mut self, text: impl Into<String>, caret: usize) {
        self.text = text.into();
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
        self.text.replace_range(start..end, insert);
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
        let line = self.line_of(self.caret);
        let (start, _) = self.line_range(line);
        self.move_to(start, extend);
    }

    /// End: to the end of the caret's line, before its line break.
    pub fn move_line_end(&mut self, extend: bool) {
        let line = self.line_of(self.caret);
        let (_, end) = self.line_range(line);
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
    /// start of the line.
    pub fn move_up(&mut self, extend: bool) {
        let line = self.line_of(self.caret);
        if line == 0 {
            self.move_line_start(extend);
            return;
        }
        let column = self.column_of(self.caret);
        let pos = self.position_at(line - 1, column);
        self.move_to(pos, extend);
    }

    /// Down one line, keeping the column. On the last line the caret goes
    /// to the end of the line.
    pub fn move_down(&mut self, extend: bool) {
        let line = self.line_of(self.caret);
        if line + 1 >= self.line_count() {
            self.move_line_end(extend);
            return;
        }
        let column = self.column_of(self.caret);
        let pos = self.position_at(line + 1, column);
        self.move_to(pos, extend);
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

    /// The column of `pos` in its line, counted in visible characters.
    pub fn column_of(&self, pos: usize) -> usize {
        let line = self.line_of(pos);
        let (start, _) = self.line_range(line);
        let pos = snap(&self.text, pos).max(start);
        self.text[start..pos].graphemes(true).count()
    }

    /// The byte offset at `column` visible characters into line `line`,
    /// clamped to the line's end.
    pub fn position_at(&self, line: usize, column: usize) -> usize {
        let (start, end) = self.line_range(line);
        match self.text[start..end].grapheme_indices(true).nth(column) {
            Some((offset, _)) => start + offset,
            None => end,
        }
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

    pub fn caret_utf16(&self) -> usize {
        self.byte_to_utf16(self.caret)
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
    if character.is_alphanumeric() || character == '_' {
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
    while pos < text.len() {
        let character = text[pos..].chars().next().unwrap_or(' ');
        match class {
            None if class_of(character) == Class::Space => {}
            None => class = Some(class_of(character)),
            Some(wanted) if class_of(character) == wanted => {}
            Some(_) => break,
        }
        pos += character.len_utf8();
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
        let character = text[end..].chars().next().unwrap_or(' ');
        if class_of(character) != class {
            break;
        }
        end += character.len_utf8();
    }
    (start, end)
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
    fn columns_count_visible_characters() {
        let buffer = Buffer::from_text("e\u{301}🇫🇷x\ny");
        assert_eq!(buffer.column_of(0), 0);
        assert_eq!(buffer.column_of(3), 1);
        assert_eq!(buffer.position_at(0, 2), 3 + "🇫🇷".len());
        assert_eq!(buffer.position_at(0, 99), buffer.line_range(0).1);
        assert_eq!(buffer.position_at(1, 0), buffer.line_range(1).0);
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
}
