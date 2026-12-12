//! Line and column of the caret, counted as a person sees them.
//!
//! The column counts grapheme clusters from the line start, not UTF-16
//! units, so a Persian letter with a combining mark or an emoji is
//! one column. Positions are byte offsets into the text.
//!
//! The incremental cache is kept: [`line_col_cached`] extends the
//! line count from the last computed (text, pos, line) when it can
//! prove the prefix is unchanged, and falls back to a full scan
//! otherwise. Both numbers are exact on every path.

use unicode_segmentation::UnicodeSegmentation;

/// The last computed line count, for [`line_col_cached`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaretCache {
    pub text: String,
    pub pos: usize,
    pub line: usize,
}

fn count_newlines(text: &str, from: usize, to: usize) -> usize {
    text[from.min(text.len())..to.min(text.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
}

/// Whether `a` and `b` agree on their first `n` bytes. A shorter
/// string diverges at its first missing byte, as in 1.1.0.
fn shares_prefix(a: &str, b: &str, n: usize) -> bool {
    a.as_bytes().get(..n) == b.as_bytes().get(..n) && a.len() >= n && b.len() >= n || (n == 0)
}

fn clamp_pos(text: &str, pos: usize) -> usize {
    let mut pos = pos.min(text.len());
    while pos > 0 && !text.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

/// 1-based (line, column) of byte offset `pos`. The column counts
/// grapheme clusters from the line start.
pub fn line_col(text: &str, pos: usize) -> (usize, usize) {
    let pos = clamp_pos(text, pos);
    let line = 1 + count_newlines(text, 0, pos);
    (line, column(text, pos))
}

fn column(text: &str, pos: usize) -> usize {
    let line_start = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    1 + text[line_start..pos].graphemes(true).count()
}

/// [`line_col`] with the incremental cache of 1.1.0's
/// computeCaretLineCol. Returns (line, column, new cache).
pub fn line_col_cached(
    text: &str,
    pos: usize,
    cache: Option<&CaretCache>,
) -> (usize, usize, CaretCache) {
    let pos = clamp_pos(text, pos);
    let mut line: Option<usize> = None;
    if let Some(cache) = cache {
        if cache.text == text {
            line = Some(if pos >= cache.pos {
                cache.line + count_newlines(text, cache.pos, pos)
            } else {
                cache.line - count_newlines(text, pos, cache.pos)
            });
        } else if pos >= cache.pos && shares_prefix(text, &cache.text, cache.pos) {
            // Edit at or after the cached position.
            line = Some(cache.line + count_newlines(text, cache.pos, pos));
        } else if pos < cache.pos && shares_prefix(text, &cache.text, pos) {
            // Edit at the caret moving it back (Backspace): the old
            // text is authoritative for the removed region.
            line = Some(cache.line - count_newlines(&cache.text, pos, cache.pos));
        }
    }
    let line = line.unwrap_or_else(|| 1 + count_newlines(text, 0, pos));
    let col = column(text, pos);
    (
        line,
        col,
        CaretCache {
            text: text.to_string(),
            pos,
            line,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from caret.test.ts (6 tests). Names sanitised: the
    // "computeCaretLineCol" describe prefix and spaces become
    // underscores; the colon in "chains:" is dropped.

    #[test]
    fn compute_caret_line_col_counts_from_scratch_without_a_cache() {
        let (line, col, _) = line_col_cached("a\nb\nc", 4, None);
        assert_eq!((line, col), (3, 1));
        let (line, col, _) = line_col_cached("hello\nworld", 8, None);
        assert_eq!((line, col), (2, 3));
    }

    #[test]
    fn compute_caret_line_col_extends_the_count_forward_and_backward_on_unchanged_text() {
        let (_, _, cache) = line_col_cached("a\nb\nc", 0, None);
        let (line, col, cache) = line_col_cached("a\nb\nc", 4, Some(&cache));
        assert_eq!((line, col), (3, 1));
        let (line, col, _) = line_col_cached("a\nb\nc", 2, Some(&cache));
        assert_eq!((line, col), (2, 1));
    }

    #[test]
    fn compute_caret_line_col_stays_exact_when_text_is_typed_at_the_caret() {
        let (line, _, cache) = line_col_cached("a\nb", 3, None);
        assert_eq!(line, 2);
        let (line, col, cache) = line_col_cached("a\nbx", 4, Some(&cache));
        assert_eq!((line, col), (2, 3));
        let (line, col, _) = line_col_cached("a\nbx\n", 5, Some(&cache));
        assert_eq!((line, col), (3, 1));
    }

    #[test]
    fn compute_caret_line_col_stays_exact_when_backspace_removes_text_before_the_caret() {
        let (line, _, cache) = line_col_cached("a\nb\nc", 4, None);
        assert_eq!(line, 3);
        // "b\n" deleted: the caret lands on 'c', now on line 2.
        let (line, col, _) = line_col_cached("a\nc", 2, Some(&cache));
        assert_eq!((line, col), (2, 1));
    }

    #[test]
    fn compute_caret_line_col_falls_back_to_a_full_count_when_an_edit_lands_before_the_caret() {
        let (_, _, cache) = line_col_cached("a\nb", 3, None);
        let (line, col, _) = line_col_cached("x\na\nb", 3, Some(&cache));
        assert_eq!((line, col), (2, 2));
    }

    // "the cache it returns chains: repeated moves stay incremental"
    #[test]
    fn compute_caret_line_col_the_cache_it_returns_chains_repeated_moves_stay_incremental() {
        let mut cache: Option<CaretCache> = None;
        let text = "one\ntwo\nthree\nfour";
        for pos in [0, 4, 8, 14, 19, 9, 3] {
            let (line, col, next) = line_col_cached(text, pos, cache.as_ref());
            cache = Some(next);
            assert_eq!((line, col), line_col(text, pos));
        }
    }

    /// Extra: the column counts what the eye
    /// counts.
    #[test]
    fn extra_column_counts_graphemes_not_units() {
        // e + combining acute is one visible character.
        assert_eq!(line_col("cafe\u{301}x", 6), (1, 5));
        // A family emoji joined with ZWJ is one.
        let family = "a\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}b";
        assert_eq!(line_col(family, family.len()), (1, 4));
        // Persian letter with a vowel mark is one.
        assert_eq!(line_col("\u{628}\u{64e}x", 4), (1, 2));
    }
}
