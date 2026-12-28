//! Enter and Backspace inside lists, tasks and quotes.
//!
//! Ported 1:1 from 1.1.0 `src/lib/continueMarkup.ts`: Enter continues a bullet, increments an ordered marker,
//! restarts a task unchecked, carries indent and quote prefix, exits
//! an empty item, and renumbers the ordered items that follow in the
//! same list. Backspace right after a marker deletes one markup
//! level: checkbox first, then the list marker, then one quote level.
//!
//! Line endings: a CRLF note stays CRLF — breaks Enter inserts
//! use the note's dominant ending, as the format engine does.
//!
//! The result is an [`Edit`] — replace `start..end` (byte offsets)
//! with `insert`, caret at `caret` — instead of 1.1.0's whole new
//! content. The edit is the exact common-prefix/suffix diff of the
//! content 1.1.0 would have produced, so renumbering following items
//! is included in the one edit.

/// Replace `start..end` with `insert`; the caret lands at `caret`
/// (a byte offset in the new text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub insert: String,
    pub caret: usize,
}

impl Edit {
    pub fn apply(&self, text: &str) -> String {
        let mut out =
            String::with_capacity(text.len() - (self.end - self.start) + self.insert.len());
        out.push_str(&text[..self.start]);
        out.push_str(&self.insert);
        out.push_str(&text[self.end..]);
        out
    }
}

/// The exact edit turning `old` into `new`, caret at `caret`.
fn edit_between(old: &str, new: &str, caret: usize) -> Edit {
    let (ob, nb) = (old.as_bytes(), new.as_bytes());
    let mut start = 0;
    while start < ob.len().min(nb.len()) && ob[start] == nb[start] {
        start += 1;
    }
    while start > 0 && !old.is_char_boundary(start) {
        start -= 1;
    }
    let mut old_end = ob.len();
    let mut new_end = nb.len();
    while old_end > start && new_end > start && ob[old_end - 1] == nb[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    while old_end < ob.len() && !old.is_char_boundary(old_end) {
        old_end += 1;
        new_end += 1;
    }
    Edit {
        start,
        end: old_end,
        insert: new[start..new_end].to_string(),
        caret,
    }
}

/// JavaScript's `\s`.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn take_spaces(s: &str, mut i: usize) -> usize {
    while i < s.len() {
        let c = s[i..].chars().next().expect("char boundary");
        if !is_js_space(c) {
            break;
        }
        i += c.len_utf8();
    }
    i
}

/// Consume `(?:>\s?)*` at `i`; returns the end and the level count.
fn take_quotes(s: &str, mut i: usize) -> (usize, usize) {
    let mut levels = 0;
    while s[i..].starts_with('>') {
        i += 1;
        levels += 1;
        if let Some(c) = s[i..].chars().next()
            && is_js_space(c)
        {
            i += c.len_utf8();
        }
    }
    (i, levels)
}

/// A list marker at `i`: `[-*+]` or `\d{1,9}[.)]`. Returns its end.
fn take_marker(s: &str, i: usize) -> Option<usize> {
    let rest = &s[i..];
    let first = rest.chars().next()?;
    if matches!(first, '-' | '*' | '+') {
        return Some(i + 1);
    }
    if first.is_ascii_digit() {
        let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits <= 9 && matches!(rest.as_bytes().get(digits), Some(b'.') | Some(b')')) {
            return Some(i + digits + 1);
        }
    }
    None
}

struct ListMatch {
    indent_end: usize,
    quote_end: usize,
    marker_start: usize,
    marker_end: usize,
    /// End of the whole match (marker, its spaces, any checkbox).
    full_end: usize,
    checkbox: bool,
    checkbox_start: usize,
}

/// `^(\s*)((?:>\s?)*)([-*+]|\d{1,9}[.)])(\s+)(\[[ xX]\](?:\s+|$))?`
/// on one line. The checkbox's trailing space is optional at line
/// end: a bare `- [ ]` is still an (empty) task item.
fn match_list(line: &str) -> Option<ListMatch> {
    let indent_end = take_spaces(line, 0);
    let (quote_end, _) = take_quotes(line, indent_end);
    let marker_start = quote_end;
    let marker_end = take_marker(line, marker_start)?;
    let after_spaces = take_spaces(line, marker_end);
    if after_spaces == marker_end {
        return None;
    }
    let mut full_end = after_spaces;
    let mut checkbox = false;
    let mut checkbox_start = after_spaces;
    let rest = &line[after_spaces..];
    let bytes = rest.as_bytes();
    if bytes.len() >= 3
        && bytes[0] == b'['
        && matches!(bytes[1], b' ' | b'x' | b'X')
        && bytes[2] == b']'
    {
        let after_box = after_spaces + 3;
        if after_box == line.len() {
            checkbox = true;
            checkbox_start = after_spaces;
            full_end = after_box;
        } else {
            let after_box_spaces = take_spaces(line, after_box);
            if after_box_spaces > after_box {
                checkbox = true;
                checkbox_start = after_spaces;
                full_end = after_box_spaces;
            }
        }
    }
    Some(ListMatch {
        indent_end,
        quote_end,
        marker_start,
        marker_end,
        full_end,
        checkbox,
        checkbox_start,
    })
}

/// `^(\s*)((?:>\s?)+)` on one line: (indent_end, full_end, levels).
fn match_quote(line: &str) -> Option<(usize, usize, usize)> {
    let indent_end = take_spaces(line, 0);
    let (full_end, levels) = take_quotes(line, indent_end);
    if levels == 0 {
        None
    } else {
        Some((indent_end, full_end, levels))
    }
}

fn line_bounds(text: &str, pos: usize) -> (usize, usize) {
    let start = if pos == 0 {
        0
    } else {
        text[..pos].rfind('\n').map_or(0, |i| i + 1)
    };
    let end = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
    (start, end)
}

fn clamp_boundary(text: &str, pos: usize) -> usize {
    let mut pos = pos.min(text.len());
    while pos > 0 && !text.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

/// The note's dominant line ending, for breaks Enter inserts.
fn dominant_eol(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.bytes().filter(|b| *b == b'\n').count();
    if crlf > 0 && crlf * 2 >= lf {
        "\r\n"
    } else {
        "\n"
    }
}

/// Enter with the selection `start..end` (byte offsets). `None`
/// means the plain newline should run.
pub fn enter(text: &str, start: usize, end: usize) -> Option<Edit> {
    let start = clamp_boundary(text, start);
    let end = clamp_boundary(text, end).max(start);
    let caret = end;
    let (line_start, line_end) = line_bounds(text, caret);
    // A selection reaching in from an earlier line is the plain
    // Enter's to replace; markup continuation is for a caret (or
    // a selection) inside this line.
    if start < line_start {
        return None;
    }
    // The line's content without its break: a trailing \r belongs
    // to the CRLF, never to the item text.
    let content_end = if line_end > line_start && text.as_bytes()[line_end - 1] == b'\r' {
        line_end - 1
    } else {
        line_end
    };
    let line = &text[line_start..content_end];
    let eol = dominant_eol(text);

    if let Some(m) = match_list(line) {
        let indent = &line[..m.indent_end];
        let quote = &line[m.indent_end..m.quote_end];
        let marker = &line[m.marker_start..m.marker_end];
        // Caret at or before the marker start: a plain newline.
        if caret <= line_start + m.quote_end {
            return None;
        }
        // Empty item: Enter exits the list (the quote prefix stays).
        // A selection reaching in from before the line is the plain
        // Enter's to replace, not the exit's to keep.
        if line[m.full_end..].trim().is_empty()
            && caret >= line_start + m.full_end
            && start >= line_start
        {
            let kept = format!("{indent}{quote}");
            let new = format!("{}{kept}{}", &text[..line_start], &text[content_end..]);
            return Some(edit_between(text, &new, line_start + kept.len()));
        }
        let ordered = parse_ordered(marker);
        let next_marker = match ordered {
            Some((n, delim)) => format!("{}{delim}", n + 1),
            None => marker.to_string(),
        };
        let continuation = format!(
            "{eol}{indent}{quote}{next_marker} {}",
            if m.checkbox { "[ ] " } else { "" }
        );
        let mut new = format!("{}{continuation}{}", &text[..start], &text[end..]);
        let cursor = start + continuation.len();
        if let Some((n, delim)) = ordered {
            // Renumber the ordered items that follow in the same
            // list; the run ends at the first line that is not an
            // ordered item with the same indent, quote and delimiter.
            let mut expected = n + 2;
            let mut scan = cursor;
            // Renumbering is collected and spliced once at the
            // end: rebuilding the whole note per following item
            // made Enter in a long ordered list quadratic.
            let mut renumber: Vec<(usize, usize, u64)> = Vec::new();
            while let Some(nl) = new[scan..].find('\n').map(|i| scan + i) {
                let next_start = nl + 1;
                let next_end = new[next_start..]
                    .find('\n')
                    .map_or(new.len(), |i| next_start + i);
                let next_line = &new[next_start..next_end];
                // ^(\s*)((?:>\s?)*)(\d{1,9})([.)])(\s+)
                let ind_end = take_spaces(next_line, 0);
                let (q_end, _) = take_quotes(next_line, ind_end);
                let digits_start = q_end;
                let digits = next_line[digits_start..]
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let delim_at = digits_start + digits;
                let ok = (1..=9).contains(&digits)
                    && next_line.as_bytes().get(delim_at) == Some(&(delim as u8))
                    && take_spaces(next_line, delim_at + 1) > delim_at + 1
                    && &next_line[..ind_end] == indent
                    && &next_line[ind_end..q_end] == quote;
                if !ok {
                    // A loose list separates items with a blank
                    // line; renumbering must cross it or the next
                    // item keeps a duplicate number.
                    if next_line.trim().is_empty() {
                        // Cross only when the item after the blank
                        // was next in sequence (a loose list), not
                        // a different list starting elsewhere.
                        let after = &new[next_end..];
                        let after = after.strip_prefix('\n').unwrap_or(after);
                        let ind = take_spaces(after, 0);
                        let (q, _) = take_quotes(after, ind);
                        let num: String = after[q..]
                            .chars()
                            .take_while(|c| c.is_ascii_digit())
                            .collect();
                        if num.parse::<u64>().ok() == Some(expected - 1)
                            && &after[..ind] == indent
                            && &after[ind..q] == quote
                        {
                            scan = next_end;
                            continue;
                        }
                    }
                    break;
                }
                renumber.push((next_start + digits_start, digits, expected));
                expected += 1;
                scan = next_end;
            }
            if !renumber.is_empty() {
                let mut spliced = String::with_capacity(new.len() + renumber.len() * 2);
                let mut at = 0;
                for (num_start, digits, number) in renumber {
                    spliced.push_str(&new[at..num_start]);
                    spliced.push_str(&number.to_string());
                    at = num_start + digits;
                }
                spliced.push_str(&new[at..]);
                new = spliced;
            }
        }
        return Some(edit_between(text, &new, cursor));
    }

    if let Some((indent_end, full_end, levels)) = match_quote(line) {
        let indent = &line[..indent_end];
        if caret <= line_start + indent_end {
            return None;
        }
        // An empty quote line: Enter leaves the quote.
        if line[full_end..].trim().is_empty()
            && caret >= line_start + full_end
            && start >= line_start
        {
            let new = format!("{}{indent}{}", &text[..line_start], &text[content_end..]);
            return Some(edit_between(text, &new, line_start + indent.len()));
        }
        let continuation = format!("{eol}{indent}{}", "> ".repeat(levels));
        let new = format!("{}{continuation}{}", &text[..start], &text[end..]);
        return Some(edit_between(text, &new, start + continuation.len()));
    }

    None
}

fn parse_ordered(marker: &str) -> Option<(u64, char)> {
    let (digits, delim) = marker.split_at(marker.len() - 1);
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let delim = delim.chars().next()?;
    if delim != '.' && delim != ')' {
        return None;
    }
    Some((digits.parse().ok()?, delim))
}

/// Backspace with a collapsed caret at `caret` (byte offset).
/// `None` means the plain Backspace should run.
pub fn backspace(text: &str, caret: usize) -> Option<Edit> {
    let caret = clamp_boundary(text, caret);
    let (line_start, _) = line_bounds(text, caret);
    let prefix = &text[line_start..caret];
    if prefix.is_empty() {
        return None;
    }

    // Level 1: caret right after a task checkbox (trailing spaces
    // optional, so a bare `- [ ]` at line end deletes too).
    if let Some(m) = match_list(prefix) {
        if m.checkbox && m.full_end == prefix.len() {
            let removed_start = line_start + m.checkbox_start;
            let new = format!("{}{}", &text[..removed_start], &text[caret..]);
            return Some(edit_between(text, &new, removed_start));
        }
        // Level 2: caret right after a list marker and its spaces.
        if !m.checkbox && m.full_end == prefix.len() {
            let kept = &prefix[..m.quote_end];
            let new = format!("{}{kept}{}", &text[..line_start], &text[caret..]);
            return Some(edit_between(text, &new, line_start + kept.len()));
        }
    }

    // Level 3: caret right after quote prefix(es) — remove one level.
    if let Some((indent_end, full_end, levels)) = match_quote(prefix)
        && full_end == prefix.len()
    {
        let kept = format!("{}{}", &prefix[..indent_end], "> ".repeat(levels - 1));
        let new = format!("{}{kept}{}", &text[..line_start], &text[caret..]);
        return Some(edit_between(text, &new, line_start + kept.len()));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from continueMarkup.test.ts (22 tests). Name mapping:
    // the "enterContinuation"/"backspaceMarkup" describe prefix is
    // snake_cased, spaces become underscores, "(9 -> 10)" becomes
    // "9_to_10". 1.1.0 returned {content, cursor}; here the edit is
    // applied and both are compared.

    fn entered(text: &str, start: usize, end: usize) -> Option<(String, usize)> {
        enter(text, start, end).map(|e| (e.apply(text), e.caret))
    }
    fn backed(text: &str, caret: usize) -> Option<(String, usize)> {
        backspace(text, caret).map(|e| (e.apply(text), e.caret))
    }
    fn some(content: &str, cursor: usize) -> Option<(String, usize)> {
        Some((content.to_string(), cursor))
    }

    #[test]
    fn enter_continuation_continues_a_bullet_list() {
        assert_eq!(entered("- buy milk", 10, 10), some("- buy milk\n- ", 13));
    }

    #[test]
    fn enter_continuation_splits_an_item_at_the_caret() {
        assert_eq!(entered("- buy milk", 6, 6), some("- buy \n- milk", 9));
    }

    #[test]
    fn enter_continuation_increments_an_ordered_list() {
        assert_eq!(entered("3. third", 8, 8), some("3. third\n4. ", 12));
        assert_eq!(entered("3) third", 8, 8), some("3) third\n4) ", 12));
    }

    #[test]
    fn enter_continuation_restarts_a_task_item_unchecked() {
        assert_eq!(
            entered("- [x] done thing", 16, 16),
            some("- [x] done thing\n- [ ] ", 23)
        );
    }

    #[test]
    fn enter_continuation_exits_the_list_on_an_empty_item() {
        assert_eq!(entered("- one\n- ", 8, 8), some("- one\n", 6));
    }

    #[test]
    fn enter_continuation_exits_an_empty_task_item() {
        assert_eq!(entered("- [ ] ", 6, 6), some("", 0));
    }

    #[test]
    fn enter_continuation_exits_a_bare_task_item_with_no_trailing_space() {
        assert_eq!(entered("- [ ]", 5, 5), some("", 0));
        assert_eq!(entered("- [x]", 5, 5), some("", 0));
    }

    #[test]
    fn enter_continuation_returns_null_when_the_caret_is_at_or_before_the_marker_start() {
        assert_eq!(entered("- item", 0, 0), None);
        assert_eq!(entered("  - item", 2, 2), None);
        assert_eq!(entered("  - item", 1, 1), None);
        assert_eq!(entered("> quote", 0, 0), None);
    }

    #[test]
    fn enter_continuation_renumbers_following_ordered_items_after_enter() {
        assert_eq!(
            entered("1. a\n2. b\n3. c", 4, 4),
            some("1. a\n2. \n3. b\n4. c", 8)
        );
    }

    #[test]
    fn enter_continuation_replaces_an_active_selection_instead_of_splitting_at_the_caret() {
        assert_eq!(entered("- hello world", 2, 7), some("- \n-  world", 5));
    }

    // "renumbers across a digit-width change (9 -> 10) mid-run"
    #[test]
    fn enter_continuation_renumbers_across_a_digit_width_change_9_to_10_mid_run() {
        assert_eq!(
            entered("9. a\n9. b\n9. c", 4, 4),
            some("9. a\n10. \n11. b\n12. c", 9)
        );
    }

    #[test]
    fn enter_continuation_renumbering_stops_at_an_item_with_no_trailing_space() {
        assert_eq!(entered("1. a\n2.", 4, 4), some("1. a\n2. \n2.", 8));
    }

    #[test]
    fn enter_continuation_renumbering_stops_at_a_different_list_or_a_blank_separated_block() {
        assert_eq!(
            entered("1. a\n- bullet\n2. b", 4, 4),
            some("1. a\n2. \n- bullet\n2. b", 8)
        );
        assert_eq!(entered("1. a\n\n5. b", 4, 4), some("1. a\n2. \n\n5. b", 8));
    }

    #[test]
    fn enter_continuation_keeps_indentation() {
        assert_eq!(entered("  - nested", 10, 10), some("  - nested\n  - ", 15));
    }

    #[test]
    fn enter_continuation_continues_a_blockquote() {
        assert_eq!(
            entered("> quoted words", 14, 14),
            some("> quoted words\n> ", 17)
        );
    }

    #[test]
    fn enter_continuation_continues_a_list_inside_a_blockquote() {
        assert_eq!(entered("> - item", 8, 8), some("> - item\n> - ", 13));
    }

    #[test]
    fn enter_continuation_returns_null_on_a_plain_line() {
        assert_eq!(entered("just text", 9, 9), None);
        assert_eq!(entered("# heading", 9, 9), None);
        assert_eq!(entered("", 0, 0), None);
    }

    #[test]
    fn backspace_markup_removes_the_checkbox_level_first() {
        assert_eq!(backed("- [ ] task", 6), some("- task", 2));
    }

    #[test]
    fn backspace_markup_removes_the_checkbox_level_on_a_bare_task_marker_at_line_end() {
        assert_eq!(backed("- [ ]", 5), some("- ", 2));
    }

    #[test]
    fn backspace_markup_removes_the_list_marker_level() {
        assert_eq!(backed("- task", 2), some("task", 0));
    }

    #[test]
    fn backspace_markup_removes_one_quote_level() {
        assert_eq!(backed("> > deep", 4), some("> deep", 2));
    }

    #[test]
    fn backspace_markup_returns_null_when_the_caret_is_not_after_a_marker() {
        assert_eq!(backed("- task", 4), None);
        assert_eq!(backed("plain", 3), None);
        assert_eq!(backed("- task", 0), None);
    }

    #[test]
    fn enter_exit_keeps_no_selection_from_before_the_line() {
        let text = "keep this\n- ";
        assert_eq!(enter(text, 0, text.len()), None);
        let text = "keep this\n> ";
        assert_eq!(enter(text, 0, text.len()), None);
        // A collapsed caret still exits.
        let text = "- ";
        assert!(enter(text, text.len(), text.len()).is_some());
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    fn entered(text: &str, caret: usize) -> (String, usize) {
        let edit = enter(text, caret, caret).expect("continuation");
        (edit.apply(text), edit.caret)
    }

    #[test]
    fn crlf_notes_stay_crlf() {
        let text = "- item one\r\n- item two\r\n";
        let (out, _) = entered(text, 10);
        assert_eq!(out, "- item one\r\n- \r\n- item two\r\n");
        // Ordered renumbering in CRLF.
        let text = "1. one\r\n2. two\r\n";
        let (out, _) = entered(text, 6);
        assert_eq!(out, "1. one\r\n2. \r\n3. two\r\n");
        // Task continuation.
        let (out, _) = entered("- [x] done\r\n", 10);
        assert_eq!(out, "- [x] done\r\n- [ ] \r\n");
        // Quote continuation.
        let (out, _) = entered("> quoted\r\n", 8);
        assert_eq!(out, "> quoted\r\n> \r\n");
        // Exiting an empty item keeps the CRLF break.
        let (out, _) = entered("- one\r\n- \r\n", 10);
        assert_eq!(out, "- one\r\n\r\n");
        // LF notes are unchanged.
        let (out, _) = entered("- one\n- two\n", 5);
        assert_eq!(out, "- one\n- \n- two\n");
    }
}

#[cfg(test)]
mod long_list_tests {
    use super::*;

    #[test]
    fn renumbering_a_long_list_stays_exact() {
        let text: String = (1..=2_000).map(|i| format!("{i}. item\n")).collect();
        let edit = enter(&text, 7, 7).unwrap();
        let out = edit.apply(&text);
        assert!(
            out.starts_with("1. item\n2. \n3. item\n4. item\n"),
            "{}",
            &out[..60]
        );
        assert!(out.ends_with("2001. item\n"));
        // A loose list still renumbers across the blank line.
        let text = "1. a\n\n2. b\n";
        let edit = enter(text, 4, 4).unwrap();
        assert_eq!(edit.apply(text), "1. a\n2. \n\n3. b\n");
    }
}
