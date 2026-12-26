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
//!
//! The second half of this module is the editor's text geometry, kept
//! here as plain numbers so it can be tested without a window: one
//! origin and one baseline shared by typed text, the caret,
//! selection and find highlights, spell squiggles, the line number
//! gutter, and the preview's markers. Everything that draws
//! text in the editor takes its vertical placement from these
//! functions rather than re-deriving it, so the pieces cannot drift
//! apart again.

use unicode_segmentation::UnicodeSegmentation;

// ---------------------------------------------------------------------
// Text geometry: the shared origin and baseline.
//
// A line of editor text is laid out with a uniform line spacing of
// `font size × LINE_HEIGHT_RATIO`, and its baseline sits
// `BASELINE_RATIO` of the way down that line box (the ratio
// DirectWrite's own documentation calls reasonable, and the one
// `sys::text` hands to `SetLineSpacing`). Typed text, the placeholder
// shown for an empty note, and the first preview paragraph all draw
// with the same spacing from the same top, so their baselines are
// the same number: `origin_y + baseline_offset(size)`. Only the
// placeholder's left edge moves, clear of the caret (see
// `placeholder_left`); typed text keeps the origin.
// The caret, gutter numbers, list markers and squiggles are placed
// from that baseline, never from a line box's top or bottom, because
// the line box (1.7 em) is much taller than the glyphs in it.

/// Editor line spacing as a multiple of the font size.
pub const LINE_HEIGHT_RATIO: f32 = 1.7;

/// Where the baseline sits inside a uniformly spaced line box, as a
/// fraction of the line height.
pub const BASELINE_RATIO: f32 = 0.8;

/// The height of one editor line at `font_size` (already zoomed).
pub fn line_height(font_size: f32) -> f32 {
    font_size * LINE_HEIGHT_RATIO
}

/// Distance from a line box's top to its baseline at `font_size`.
pub fn baseline_offset(font_size: f32) -> f32 {
    line_height(font_size) * BASELINE_RATIO
}

/// The baseline of the first line drawn at `origin_y`. The placeholder
/// and the first line of typed text share this exactly, at any zoom,
/// because both are the same layout drawn at the same origin.
pub fn first_line_baseline(origin_y: f32, font_size: f32) -> f32 {
    origin_y + baseline_offset(font_size)
}

/// The top at which a single-line layout must be drawn so that its
/// baseline lands on `target_baseline`, given the layout's own
/// baseline offset from its top. Gutter numbers, list markers, tag
/// chips and table cells are placed this way: centred-in-a-rect
/// placement (`label`) puts each font's line box in the middle of the
/// rect, which leaves different fonts on different baselines.
pub fn baseline_aligned_top(target_baseline: f32, layout_baseline: f32) -> f32 {
    target_baseline - layout_baseline
}

/// Digits in the largest line number (`line_count` lines are numbered
/// 1..=line_count). The gutter grows only when this grows.
pub fn line_number_digits(line_count: usize) -> usize {
    let mut digits = 1;
    let mut rest = line_count.max(1) / 10;
    while rest > 0 {
        digits += 1;
        rest /= 10;
    }
    digits
}

/// Clear space left of the number column, logical points.
pub const GUTTER_LEFT_PAD: f32 = 12.0;
/// Clear space between the numbers and the text, logical points.
pub const GUTTER_TEXT_GAP: f32 = 14.0;

/// Width of the line-number gutter for a measured widest number
/// (`number_w`, already zoomed). No slab and no divider: the numbers
/// sit on the editor surface itself, right-aligned in this column,
/// with balanced air on both sides. The old fixed 52-point column
/// plus the full side padding pushed the text far right for a
/// one-digit number; this is exactly as wide as the numbers need.
pub fn gutter_width(number_w: f32, zoom: f32) -> f32 {
    GUTTER_LEFT_PAD * zoom + number_w.max(0.0) + GUTTER_TEXT_GAP * zoom
}

/// Left edge of a number of width `number_w` right-aligned in a
/// gutter of `gutter_w` starting at `gutter_left`: every number ends
/// on the same column, one text-gap left of the text.
pub fn gutter_number_left(gutter_left: f32, gutter_w: f32, number_w: f32, zoom: f32) -> f32 {
    gutter_left + gutter_w - GUTTER_TEXT_GAP * zoom - number_w
}

/// The baseline for a position inside a laid-out paragraph, from the
/// paragraph's visual lines as `(start, end, baseline)` in UTF-16
/// units. A position at a wrap point belongs to the line it starts
/// (that is where the caret is drawn); a position at the very end
/// belongs to the last line. `None` only when there are no lines.
pub fn baseline_for_position(lines: &[(u32, u32, f32)], position: u32) -> Option<f32> {
    for &(start, end, baseline) in lines {
        if position >= start && position < end {
            return Some(baseline);
        }
    }
    lines.last().map(|&(_, _, baseline)| baseline)
}

/// Vertical metrics of one typeface at one size, in points: how far
/// the font box reaches above and below the baseline, and the height
/// of a capital letter. From the font's own design metrics, scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub x_height: f32,
}

impl FontMetrics {
    /// Plausible metrics when the real ones cannot be read: the caret
    /// still gets a font-sized box instead of a line-sized one.
    pub fn fallback(font_size: f32) -> FontMetrics {
        FontMetrics {
            ascent: font_size,
            descent: font_size * 0.25,
            cap_height: font_size * 0.69,
            x_height: font_size * 0.52,
        }
    }
}

/// Scale design-unit metrics (`ascent`, `descent`, `cap_height`,
/// `x_height` in a font of `units_per_em`) to `font_size` points.
/// `None` for a font that reports no usable units.
pub fn font_metrics_from_design(
    units_per_em: u16,
    ascent: u16,
    descent: u16,
    cap_height: u16,
    x_height: u16,
    font_size: f32,
) -> Option<FontMetrics> {
    if units_per_em == 0 || font_size <= 0.0 {
        return None;
    }
    let scale = font_size / f32::from(units_per_em);
    Some(FontMetrics {
        ascent: f32::from(ascent) * scale,
        descent: f32::from(descent) * scale,
        cap_height: f32::from(cap_height) * scale,
        x_height: f32::from(x_height) * scale,
    })
}

/// The caret bar's width in points. A caret is a system-width mark,
/// not a glyph: it scales with the app zoom, not with the editor font
/// size, and it is narrow enough to sit in the bearing gap between
/// two glyphs. The old fixed 2 points was wider than the left bearing
/// of most letters at ordinary sizes, so at the start of a line it
/// painted over the first letter's stem.
pub fn caret_width(zoom: f32) -> f32 {
    (1.25 * zoom).clamp(1.0, 2.0)
}

/// Where the caret bar is painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaretBar {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl CaretBar {
    pub fn right(&self) -> f32 {
        self.left + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

/// The caret bar for an insertion point at `boundary_x` on a line
/// whose baseline is `baseline_y`.
///
/// Horizontally the bar is centred on the boundary DirectWrite
/// reports. That boundary is the advance edge between two glyphs: the
/// ink of the glyph before it ends one right-bearing short of it and
/// the ink of the glyph after it starts one left-bearing past it, so
/// a narrow bar centred there sits in the bearing gap. The same rule
/// covers every position with no special cases: line start (half the
/// bar in the side padding, half in the first letter's bearing),
/// after a space or tab (whitespace on both sides), line end (half
/// past the last advance, into the padding), a wrapped line's start,
/// and right-to-left text, where the boundary is still the advance
/// edge and centring is direction-blind.
///
/// Vertically the bar spans the font box, ascent above the baseline
/// to descent below it — the height a native edit control gives its
/// caret. It is not the line box: at 1.7 em spacing a line-tall caret
/// hangs far below the descenders and reads as taller than the text.
pub fn caret_bar(
    boundary_x: f32,
    baseline_y: f32,
    font_size: f32,
    metrics: FontMetrics,
    zoom: f32,
) -> CaretBar {
    let metrics = if metrics.ascent + metrics.descent > 0.0 {
        metrics
    } else {
        FontMetrics::fallback(font_size)
    };
    let width = caret_width(zoom);
    CaretBar {
        left: boundary_x - width / 2.0,
        top: baseline_y - metrics.ascent,
        width,
        height: metrics.ascent + metrics.descent,
    }
}

/// Clear space between the caret and placeholder text, logical
/// points. One number for the editor and the fields, so the caret
/// stands the same distance clear of a placeholder everywhere.
pub const PLACEHOLDER_GAP: f32 = 2.5;

/// Where the empty editor's placeholder starts, given the x typed
/// text starts at. Only the placeholder moves: typed text keeps the
/// origin, the placeholder shifts right so the caret bar (centred on
/// the origin) sits clear before its first letter by
/// [`PLACEHOLDER_GAP`], the same gap a field leaves. Its font and
/// baseline are the typed text's, unchanged.
pub fn placeholder_left(origin_x: f32, zoom: f32) -> f32 {
    origin_x + caret_width(zoom) / 2.0 + PLACEHOLDER_GAP * zoom
}

/// How many visual rows a paragraph of `text` wraps to at `width`,
/// estimated from character widths. The editor lays out only the
/// rows near the viewport exactly and estimates the rest with this,
/// so a long note opens at once; the estimate is also what places a
/// caret that jumped outside the laid-out rows.
pub fn estimated_line_rows(text: &str, width: f32, font_size: f32) -> usize {
    if text.is_empty() || width <= 0.0 {
        return 1;
    }
    let mut units = 0.0f32;
    for ch in text.chars() {
        units += if (ch as u32) >= 0x1100 { 1.0 } else { 0.52 };
    }
    if font_size <= 0.0 {
        return 1;
    }
    // Units are ems (a narrow character is 0.52 of one); a row
    // holds width/font_size ems, and never fewer than eight
    // narrow characters' worth.
    let ems_per_row = (width / font_size).max(8.0 * 0.52);
    // The hair off keeps a row that is exactly full at one row,
    // float dust notwithstanding.
    (((units / ems_per_row) - 1e-4).ceil() as usize).max(1)
}

/// The `(top, height)` of the paragraph holding `caret`, for
/// scrolling it into view. `rows` is the last frame's laid-out
/// segment as `(start, end, top, height)`; when the caret is inside
/// it the answer is exact. When it jumped outside (Ctrl+End in a
/// long note) the segment's nearest row anchors the estimate and
/// the paragraphs between are measured with [`estimated_line_rows`],
/// the same estimate the painter used for their heights, so the
/// scroll lands where the next frame paints the caret. With no rows
/// at all the estimate runs from the top of the note.
pub fn caret_row(
    content: &str,
    caret: usize,
    rows: &[(usize, usize, f32, f32)],
    width: f32,
    font_size: f32,
) -> Option<(f32, f32)> {
    if font_size <= 0.0 {
        return None;
    }
    if let Some((_, _, top, height)) = rows.iter().find(|(s, e, _, _)| caret >= *s && caret <= *e) {
        return Some((*top, *height));
    }
    let caret = caret.min(content.len());
    // The anchor: the last laid-out row at or before the caret, else
    // the first one after it.
    let anchor = rows
        .iter()
        .rev()
        .find(|(s, _, _, _)| *s <= caret)
        .or_else(|| rows.first());
    let line_h = line_height(font_size);
    let mut est_y = 0.0f32;
    let mut anchor_est = None;
    let mut caret_est = None;
    let mut start = 0usize;
    loop {
        let end = content[start..]
            .find('\n')
            .map_or(content.len(), |at| start + at);
        let height = estimated_line_rows(&content[start..end], width, font_size) as f32 * line_h;
        if let Some((anchor_start, _, _, _)) = anchor {
            if start == *anchor_start {
                anchor_est = Some(est_y);
            }
        }
        if caret >= start && caret <= end {
            caret_est = Some((est_y, height));
        }
        if end >= content.len() {
            break;
        }
        est_y += height;
        start = end + 1;
    }
    let (caret_y, height) = caret_est?;
    let top = match (anchor, anchor_est) {
        (Some((_, _, anchor_top, _)), Some(anchor_y)) => anchor_top + (caret_y - anchor_y),
        _ => caret_y,
    };
    Some((top.max(0.0), height))
}

/// The vertical span of a selection or find highlight on one visual
/// line: the whole line box, so highlights on neighbouring lines
/// tile with no gap and no overlap. Returns `(top, height)` for a
/// line whose box starts at `line_top`. The baseline inside the span
/// is at `BASELINE_RATIO` of the height, the same baseline the glyphs
/// and the caret use.
pub fn highlight_span(line_top: f32, font_size: f32) -> (f32, f32) {
    (line_top, line_height(font_size))
}

/// How far below the baseline a spell squiggle's lowest point sits.
/// Derived from the baseline, not from the line box's bottom: the old
/// `rect.bottom - 2` floated further from the text the larger the
/// font and zoom, because the line box grows at 1.7 em while the
/// glyphs grow at 1 em.
pub fn squiggle_drop(font_size: f32) -> f32 {
    (font_size * 0.14).clamp(1.5, 4.0)
}

/// The squiggle's vertical extent `(top, bottom)` for a line on
/// `baseline_y`: a shallow wave just under the baseline, crossing
/// descenders the way every spell checker draws it.
pub fn squiggle_span(baseline_y: f32, font_size: f32) -> (f32, f32) {
    let bottom = baseline_y + squiggle_drop(font_size);
    let amplitude = (font_size * 0.1).clamp(1.0, 2.5);
    (bottom - amplitude, bottom)
}

/// The squiggle's horizontal period at `font_size`.
pub fn squiggle_step(font_size: f32) -> f32 {
    (font_size * 0.28).clamp(3.0, 7.0)
}

/// How far a single-line field's text must shift left so its end (and
/// the caret after it) stays visible when the text is wider than the
/// field. Zero when it fits; the placeholder never shifts, so it and
/// short typed text share the field's origin.
pub fn field_text_shift(text_width: f32, inner_width: f32) -> f32 {
    (text_width - inner_width).max(0.0)
}

/// Where a single-line field draws its text: the shift subtracted
/// from the field's left edge, given the text width, the field's
/// inner width, the caret's x in layout space, and the reading
/// direction. `margin` is the clear space kept ahead of the caret
/// (the side new characters appear on).
///
/// Left-to-right text starts at the left edge and shifts left only
/// as far as the caret needs. Right-to-left text is the mirror:
/// it ends at the right edge when it fits, and when it overflows
/// the shift keeps the margin on the caret's left instead. The
/// old left-to-right formula put an RTL caret at the logical start
/// a margin past the field's right edge, clipped away.
pub fn field_shift(text_width: f32, inner_width: f32, caret_x: f32, rtl: bool, margin: f32) -> f32 {
    let inner_width = inner_width.max(0.0);
    let margin = margin.max(0.0);
    if rtl {
        if text_width <= inner_width {
            // Right-aligned: the shift is negative (drawn right of
            // the left edge by the spare width).
            return text_width - inner_width;
        }
        (caret_x - margin).clamp(-margin, text_width - inner_width)
    } else if text_width <= inner_width {
        0.0
    } else {
        (caret_x - inner_width + margin).clamp(0.0, text_width - inner_width)
    }
}

/// A caret bar clamped wholly inside `[left, right]`: centred on
/// its boundary everywhere except at a field's edges, where half
/// of it would otherwise be clipped away.
pub fn clamp_caret_bar(bar: CaretBar, left: f32, right: f32) -> CaretBar {
    let max_left = (right - bar.width).max(left);
    CaretBar {
        left: bar.left.clamp(left, max_left),
        ..bar
    }
}

/// A task checkbox in the preview, as `(top, side)` for a list item
/// whose first line box starts at `line_top` and whose text is set at
/// `base` points. The box scales with the text and is centred on the
/// first line's cap height, so it sits beside the words at any editor
/// font size instead of floating at a fixed offset from the line top.
pub fn task_checkbox(line_top: f32, base: f32, cap_height: f32) -> (f32, f32) {
    let side = (16.0 * base / 14.0).max(1.0);
    let cap = if cap_height > 0.0 {
        cap_height
    } else {
        base * 0.69
    };
    let centre = line_top + baseline_offset(base) - cap / 2.0;
    (centre - side / 2.0, side)
}

/// Fit an image of `width`×`height` inside `max_width`×`max_height`
/// without enlarging it and without changing its shape. Capping the
/// width and height separately, as the preview once did, stretches
/// any image whose scaled height still exceeds the cap.
pub fn fit_within(width: f32, height: f32, max_width: f32, max_height: f32) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 || max_width <= 0.0 || max_height <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = (max_width / width).min(max_height / height).min(1.0);
    (width * scale, height * scale)
}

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

    // -- Text geometry -------------------------------------------------
    //
    // The zooms the settings allow, and a 14-point editor font. Every
    // assertion below is about the shared origin: the placeholder, the
    // first typed line, the caret, the gutter and the squiggle must
    // all agree on where the baseline is, at every zoom.

    const ZOOMS: [f32; 4] = [0.9, 1.0, 1.25, 1.5];

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn placeholder_and_typed_text_share_one_baseline_at_every_zoom() {
        // Both are the same layout at the same origin with the same
        // spacing, so the first baseline is one number. The old
        // placeholder was centred in a fixed 24-point rect in the UI
        // font, which put its baseline points above this one.
        for zoom in ZOOMS {
            let size = 14.0 * zoom;
            let origin_y = 100.0;
            let baseline = first_line_baseline(origin_y, size);
            assert!(close(baseline, origin_y + size * 1.7 * 0.8), "zoom {zoom}");
            // The line box the highlight paints contains that baseline
            // at the same ratio the layout was given.
            let (top, height) = highlight_span(origin_y, size);
            assert!(
                close(top + height * BASELINE_RATIO, baseline),
                "zoom {zoom}"
            );
            // The caret on the empty first line hangs from the same
            // baseline: its font box, not the line box.
            let metrics = FontMetrics::fallback(size);
            let bar = caret_bar(40.0, baseline, size, metrics, zoom);
            assert!(
                close(bar.bottom(), baseline + metrics.descent),
                "zoom {zoom}"
            );
            assert!(bar.height < height, "caret shorter than the line box");
        }
    }

    #[test]
    fn caret_is_centred_on_the_boundary_at_every_position() {
        // Line start, after a space, line end, wrapped-line start and
        // an RTL boundary are all the same rule: the bar's centre is
        // the advance boundary, so it sits in the bearing gap and
        // never paints over the next glyph's stem the way the old
        // 2-point bar did at the placeholder's F.
        for zoom in ZOOMS {
            for boundary in [40.0, 47.5, 320.0] {
                let bar = caret_bar(
                    boundary,
                    120.0,
                    14.0 * zoom,
                    FontMetrics::fallback(14.0 * zoom),
                    zoom,
                );
                assert!(close(bar.left + bar.width / 2.0, boundary), "zoom {zoom}");
                assert!(bar.width <= 2.0 && bar.width >= 1.0, "zoom {zoom}");
            }
        }
        // Width follows zoom, not the editor font size: a 26-point
        // font at zoom 100 gets the same bar as a 12-point one.
        let small = caret_bar(0.0, 0.0, 12.0, FontMetrics::fallback(12.0), 1.0);
        let large = caret_bar(0.0, 0.0, 26.0, FontMetrics::fallback(26.0), 1.0);
        assert!(close(small.width, large.width));
        assert!(large.height > small.height);
    }

    #[test]
    fn caret_height_is_the_font_box_not_the_line_box() {
        // Segoe UI's design metrics at 14 points: ascent and descent
        // from the font, scaled. The bar must end at the descent, not
        // at the bottom of the 1.7 em line box.
        let metrics =
            font_metrics_from_design(2048, 2210, 514, 1434, 1060, 14.0).expect("usable metrics");
        assert!(close(metrics.ascent, 2210.0 * 14.0 / 2048.0));
        assert!(close(metrics.descent, 514.0 * 14.0 / 2048.0));
        let baseline = first_line_baseline(0.0, 14.0);
        let bar = caret_bar(0.0, baseline, 14.0, metrics, 1.0);
        assert!(close(bar.top, baseline - metrics.ascent));
        assert!(close(bar.bottom(), baseline + metrics.descent));
        assert!(
            bar.bottom() < line_height(14.0),
            "above the line-box bottom"
        );
        assert!(bar.top > 0.0, "below the line-box top");
        // A font reporting nothing usable falls back, never to zero.
        assert!(font_metrics_from_design(0, 1, 1, 1, 1, 14.0).is_none());
        let bar = caret_bar(
            0.0,
            baseline,
            14.0,
            FontMetrics {
                ascent: 0.0,
                descent: 0.0,
                cap_height: 0.0,
                x_height: 0.0,
            },
            1.0,
        );
        assert!(bar.height > 0.0);
    }

    #[test]
    fn gutter_numbers_land_on_the_text_baseline() {
        // A gutter number in a smaller mono font, drawn so its own
        // baseline meets the editor line's baseline, at every zoom.
        // Centring its line box in the row (the old way) left it
        // points above the text it numbered.
        for zoom in ZOOMS {
            let size = 14.0 * zoom;
            let row_top = 200.0;
            let text_baseline = row_top + baseline_offset(size);
            // The number layout's baseline offset from its own top,
            // whatever the mono font reports.
            let number_baseline = 11.0 * zoom * 0.95;
            let top = baseline_aligned_top(text_baseline, number_baseline);
            assert!(close(top + number_baseline, text_baseline), "zoom {zoom}");
            // Wrapped paragraphs number their first visual line.
            assert!(top < row_top + line_height(size), "zoom {zoom}");
        }
    }

    #[test]
    fn gutter_width_follows_digit_count_and_zoom() {
        // Grows only when the digit count grows.
        assert_eq!(line_number_digits(1), 1);
        assert_eq!(line_number_digits(9), 1);
        assert_eq!(line_number_digits(10), 2);
        assert_eq!(line_number_digits(99), 2);
        assert_eq!(line_number_digits(100), 3);
        assert_eq!(line_number_digits(1000), 4);
        for zoom in ZOOMS {
            // A mono digit at 11 points, measured widths scale with zoom.
            let digit_w = 6.6 * zoom;
            let one = gutter_width(digit_w, zoom);
            let two = gutter_width(digit_w * 2.0, zoom);
            let three = gutter_width(digit_w * 3.0, zoom);
            assert!(close(two - one, digit_w), "zoom {zoom}");
            assert!(close(three - two, digit_w), "zoom {zoom}");
            // One digit is far narrower than the old fixed 52 + padding.
            assert!(one < 40.0 * zoom, "zoom {zoom}");
            // Numbers right-align on one column: 9 and 10 end together,
            // one text-gap left of the text, clear of the left pad.
            let left9 = gutter_number_left(0.0, two, digit_w, zoom);
            let left10 = gutter_number_left(0.0, two, digit_w * 2.0, zoom);
            assert!(
                close(left9 + digit_w, left10 + digit_w * 2.0),
                "zoom {zoom}"
            );
            assert!(close(two - (left9 + digit_w), GUTTER_TEXT_GAP * zoom));
            assert!(left10 >= GUTTER_LEFT_PAD * zoom - 0.001, "zoom {zoom}");
        }
    }

    #[test]
    fn squiggle_hangs_from_the_baseline_not_the_line_box() {
        for zoom in ZOOMS {
            let size = 14.0 * zoom;
            let baseline = first_line_baseline(0.0, size);
            let (top, bottom) = squiggle_span(baseline, size);
            assert!(top > baseline, "below the baseline, zoom {zoom}");
            assert!(
                bottom < line_height(size),
                "inside the line box, zoom {zoom}"
            );
            // The gap under the baseline grows with the font, but far
            // slower than the line box does: at the largest editor
            // size and zoom it is still a few points, where the old
            // line-box-bottom rule left it floating below descenders.
            let big = 26.0 * 1.5;
            let (_, big_bottom) = squiggle_span(first_line_baseline(0.0, big), big);
            assert!(big_bottom - first_line_baseline(0.0, big) <= 4.0);
            assert!(squiggle_step(size) >= 3.0);
        }
    }

    #[test]
    fn selection_spans_tile_without_gaps() {
        // Neighbouring lines' highlights meet exactly, and each
        // contains its line's baseline at the shared ratio.
        let size = 14.0;
        let (top0, h0) = highlight_span(0.0, size);
        let (top1, _) = highlight_span(h0, size);
        assert!(close(top0 + h0, top1));
        assert!(close(
            top0 + h0 * BASELINE_RATIO,
            first_line_baseline(0.0, size)
        ));
    }

    #[test]
    fn baseline_for_position_follows_wrapped_lines() {
        // One paragraph, two visual lines: units 0..10 and 10..18.
        let lines = [(0, 10, 19.04), (10, 18, 42.84)];
        assert_eq!(baseline_for_position(&lines, 0), Some(19.04));
        assert_eq!(baseline_for_position(&lines, 9), Some(19.04));
        // The wrap point starts the second line; the caret goes there.
        assert_eq!(baseline_for_position(&lines, 10), Some(42.84));
        // The end of the text stays on the last line.
        assert_eq!(baseline_for_position(&lines, 18), Some(42.84));
        assert_eq!(baseline_for_position(&[], 0), None);
    }

    #[test]
    fn field_text_shifts_only_when_it_overflows() {
        assert_eq!(field_text_shift(50.0, 100.0), 0.0);
        assert_eq!(field_text_shift(100.0, 100.0), 0.0);
        assert_eq!(field_text_shift(130.0, 100.0), 30.0);
    }

    #[test]
    fn field_shift_mirrors_for_right_to_left() {
        // Fits: LTR at the left edge, RTL at the right edge.
        assert_eq!(field_shift(50.0, 100.0, 50.0, false, 8.0), 0.0);
        assert_eq!(field_shift(50.0, 100.0, 0.0, true, 8.0), -50.0);
        // Overflow, caret at the logical end: LTR shows the end
        // with the margin after it; RTL (end at layout x 0) shows
        // it with the margin before it.
        assert_eq!(field_shift(130.0, 100.0, 130.0, false, 8.0), 30.0);
        assert_eq!(field_shift(130.0, 100.0, 0.0, true, 8.0), -8.0);
        // Overflow, caret at the logical start: LTR at the left
        // edge; RTL start is layout x = text width and lands
        // exactly on the right edge, never a margin past it.
        assert_eq!(field_shift(130.0, 100.0, 0.0, false, 8.0), 0.0);
        let shift = field_shift(130.0, 100.0, 130.0, true, 8.0);
        assert_eq!(130.0 - shift, 100.0);
        // Every caret position stays inside the field both ways.
        for rtl in [false, true] {
            for caret in [0.0, 20.0, 65.0, 110.0, 130.0] {
                let shift = field_shift(130.0, 100.0, caret, rtl, 8.0);
                let x = caret - shift;
                assert!((0.0..=100.0).contains(&x), "rtl {rtl} caret {caret} at {x}");
            }
        }
    }

    #[test]
    fn caret_bar_clamps_inside_the_field() {
        let bar = CaretBar {
            left: -0.75,
            top: 0.0,
            width: 1.5,
            height: 16.0,
        };
        assert_eq!(clamp_caret_bar(bar, 0.0, 100.0).left, 0.0);
        let bar = CaretBar { left: 99.25, ..bar };
        assert_eq!(clamp_caret_bar(bar, 0.0, 100.0).right(), 100.0);
        let bar = CaretBar { left: 40.0, ..bar };
        assert_eq!(clamp_caret_bar(bar, 0.0, 100.0).left, 40.0);
    }

    #[test]
    fn task_checkbox_centres_on_the_first_lines_cap_height() {
        for zoom in ZOOMS {
            let base = 14.0 * zoom;
            let (top, side) = task_checkbox(0.0, base, base * 0.69);
            let centre = top + side / 2.0;
            let cap_centre = baseline_offset(base) - base * 0.69 / 2.0;
            assert!(close(centre, cap_centre), "zoom {zoom}");
            assert!(close(side, 16.0 * zoom), "zoom {zoom}");
        }
        // A larger editor font gets a larger box, still centred.
        let (top, side) = task_checkbox(0.0, 26.0, 0.0);
        assert!(side > 16.0);
        assert!(close(
            top + side / 2.0,
            baseline_offset(26.0) - 26.0 * 0.69 / 2.0
        ));
    }

    #[test]
    fn placeholder_sits_clear_of_the_caret_at_every_zoom() {
        for zoom in ZOOMS {
            let origin = 40.0 * zoom;
            // The caret bar is centred on the origin; the placeholder
            // starts one gap past its right edge, never under it.
            let bar = caret_bar(origin, 50.0, 14.0 * zoom, FontMetrics::fallback(14.0), zoom);
            let left = placeholder_left(origin, zoom);
            assert!(close(left - bar.right(), PLACEHOLDER_GAP * zoom), "z{zoom}");
            assert!(left > origin, "typed text keeps the origin, z{zoom}");
        }
    }

    #[test]
    fn caret_row_reaches_past_the_laid_out_segment() {
        // A long note: only lines 10..13 were laid out last frame.
        let content = (0..100).map(|_| "line").collect::<Vec<_>>().join("\n");
        let size = 14.0;
        let lh = line_height(size);
        let rows: Vec<(usize, usize, f32, f32)> = (10..13)
            .map(|line| (line * 5, line * 5 + 4, line as f32 * lh, lh))
            .collect();
        // Inside the segment: exact.
        assert_eq!(
            caret_row(&content, 11 * 5 + 2, &rows, 400.0, size),
            Some((11.0 * lh, lh))
        );
        // Ctrl+End: past the segment, anchored on its last row.
        let (top, height) = caret_row(&content, content.len(), &rows, 400.0, size).unwrap();
        assert!(
            (top - 99.0 * lh).abs() < 0.01 && close(height, lh),
            "{top} {height}"
        );
        // Ctrl+Home from mid-note: before the segment.
        let (top, _) = caret_row(&content, 0, &rows, 400.0, size).unwrap();
        assert!(close(top, 0.0), "{top}");
        // No rows yet: estimated from the top of the note.
        let (top, _) = caret_row(&content, content.len(), &[], 400.0, size).unwrap();
        assert!((top - 99.0 * lh).abs() < 0.01, "{top}");
        // A wrapped paragraph estimates taller than one line.
        let long = "word ".repeat(60);
        let (_, height) = caret_row(&long, long.len(), &[], 200.0, size).unwrap();
        assert!(height > lh, "{height}");
        assert_eq!(caret_row(&content, 0, &rows, 400.0, 0.0), None);
    }

    #[test]
    fn images_fit_without_stretching() {
        // Wider than the pane: scaled by width.
        let (w, h) = fit_within(800.0, 400.0, 400.0, 208.0);
        assert!(close(w / h, 2.0) && w <= 400.0 && h <= 208.0);
        // Taller than the cap: scaled by height, shape kept. Capping
        // each side separately would have squashed this one.
        let (w, h) = fit_within(400.0, 800.0, 400.0, 208.0);
        assert!(close(w / h, 0.5) && close(h, 208.0));
        // Smaller than the pane: drawn at its own size.
        assert_eq!(fit_within(100.0, 50.0, 400.0, 208.0), (100.0, 50.0));
        assert_eq!(fit_within(0.0, 50.0, 400.0, 208.0), (0.0, 0.0));
    }

    #[test]
    fn estimated_rows_count_full_rows() {
        // 200 narrow characters at 0.52em in a 52em row: two rows.
        assert_eq!(estimated_line_rows(&"a".repeat(200), 520.0, 10.0), 2);
        assert_eq!(estimated_line_rows(&"a".repeat(100), 520.0, 10.0), 1);
        assert_eq!(estimated_line_rows(&"a".repeat(101), 520.0, 10.0), 2);
        assert_eq!(estimated_line_rows("hello", 520.0, 0.0), 1);
    }
}
