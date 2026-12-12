//! Text as DirectWrite makes it: shaped for every script, bidirectional,
//! wrapped, and measured down to the caret.
//!
//! A paragraph is laid out whole, because how its lines break and in which
//! direction its runs flow is decided for the paragraph, not for a line.
//! Positions in a layout count UTF-16 units, as DirectWrite counts them.

use std::collections::HashMap;
use std::sync::Mutex;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    ID2D1DeviceContext4, ID2D1SolidColorBrush, ID2D1SvgGlyphStyle,
};

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_CLUSTER_METRICS, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS,
    DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    IDWriteTextFormat, IDWriteTextLayout,
};
use windows::core::{PCWSTR, Result, w};

use crate::model::caret::{BASELINE_RATIO, baseline_for_position, font_metrics_from_design};
use crate::sys::draw::Color;

pub use crate::model::caret::FontMetrics;

/// A rectangle, in the units a layout is measured in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// The three typefaces Folio offers, by the names 1.1.0 gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// System: Segoe UI.
    Sans,
    /// Serif: Georgia.
    Serif,
    /// Monospace: Cascadia Mono, or Consolas where that is not installed.
    Mono,
}

/// How heavy the strokes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
}

/// A typeface at a size. Sizes and positions are in points of 96 to the
/// inch, whatever the screen's scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub family: Family,
    pub size: f32,
    pub weight: Weight,
}

impl Font {
    pub const fn new(family: Family, size: f32) -> Font {
        Font {
            family,
            size,
            weight: Weight::Regular,
        }
    }

    pub const fn heavy(mut self, weight: Weight) -> Font {
        self.weight = weight;
        self
    }
}

// The same font is the same key.
impl Eq for Font {}

impl std::hash::Hash for Font {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (self.family, self.size.to_bits(), self.weight).hash(state);
    }
}

/// Which way a paragraph reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    LeftToRight,
    RightToLeft,
}

impl Direction {
    /// The direction a paragraph reads in, decided by its first strong
    /// letter — what the `dir="auto"` of 1.1.0 did. Text with no letter
    /// reads left to right.
    pub fn of(text: &str) -> Direction {
        for character in text.chars() {
            if character.is_alphabetic() {
                return if is_rtl(character) {
                    Direction::RightToLeft
                } else {
                    Direction::LeftToRight
                };
            }
        }
        Direction::LeftToRight
    }
}

/// Is this a letter of a script that reads right to left?
fn is_rtl(character: char) -> bool {
    matches!(character as u32,
        0x0590..=0x08FF // Hebrew, Arabic, Syriac, Thaana, NKo, Samaritan, Mandaic
        | 0xFB1D..=0xFDFF // Hebrew and Arabic forms A
        | 0xFE70..=0xFEFF // Arabic forms B
        | 0x10800..=0x10FFF // Cypriot, Phoenician, Kharoshthi, Avestan, and the like
        | 0x1E800..=0x1EFFF) // Mende Kikakui, Adlam, and the like
}

/// Whether long lines break at words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wrap {
    AtWords,
    Off,
}

/// How one run of a paragraph differs from the paragraph's font: a
/// heading's size, a link's colour and underline, code's typeface.
/// Positions count UTF-16 units, as the layout counts them. A field left
/// at its default (`None`, `false`) leaves the paragraph's own setting;
/// in particular `italic: false` does not force upright over an italic
/// base, because the base is never italic.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunStyle {
    pub start: u32,
    pub len: u32,
    pub weight: Option<Weight>,
    pub italic: bool,
    pub size: Option<f32>,
    pub family: Option<Family>,
    pub color: Option<Color>,
    pub underline: bool,
    pub strike: bool,
}

/// A line of a layout. Units `start..end` are shown on it; the `newline`
/// units after `end` are the break that ended it, and the next line
/// starts after them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub start: u32,
    pub end: u32,
    pub newline: u32,
    pub top: f32,
    pub height: f32,
    pub baseline: f32,
}

/// Where the caret stands for a position. `x` is the advance boundary
/// between the glyph before the position and the glyph after it;
/// `top` and `height` are the visual line's box. `baseline` is that
/// line's baseline, which is what the caret bar is hung from: the
/// line box is 1.7 em tall in the editor and a bar that tall hangs
/// below the descenders.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub x: f32,
    pub top: f32,
    pub height: f32,
    pub baseline: f32,
}

/// What a point on the text is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub position: u32,
    /// How many units the character under the point spans (two for an
    /// emoji, more for a letter with marks).
    pub length: u32,
    /// The far edge of that unit, in the reading direction.
    pub trailing: bool,
    pub inside: bool,
}

/// A group of units no caret can split, with its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cluster {
    pub start: u32,
    pub length: u32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// One paragraph, laid out.
pub struct Layout {
    layout: IDWriteTextLayout,
    units: Vec<u16>,
    width: f32,
    height: f32,
    lines: Vec<Line>,
    /// Coloured runs (start, length, colour) in UTF-16 units, drawn by
    /// `draw_styled`. Direct2D's own text drawing takes one brush for a
    /// whole layout and ignores drawing effects, so colour lives here
    /// and is painted run by run.
    colors: Vec<(u32, u32, Color)>,
}

/// The engine: one per drawing device. It keeps a format for every font,
/// direction and wrapping it has been asked for.
pub struct Text {
    factory: IDWriteFactory,
    fonts: IDWriteFontCollection,
    mono: PCWSTR,
    formats: Mutex<HashMap<(Font, Direction, Wrap), IDWriteTextFormat>>,
    metrics: Mutex<HashMap<Font, Option<FontMetrics>>>,
}

const SANS: PCWSTR = w!("Segoe UI");
const SANS_SEMIBOLD: PCWSTR = w!("Segoe UI Semibold");
const SERIF: PCWSTR = w!("Georgia");
const MONO: PCWSTR = w!("Cascadia Mono");
const MONO_FALLBACK: PCWSTR = w!("Consolas");

/// A width no line will ever reach, for text that must not wrap.
const UNBOUNDED: f32 = 1_000_000.0;

impl Text {
    pub fn new() -> Result<Text> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        let mut fonts: Option<IDWriteFontCollection> = None;
        unsafe { factory.GetSystemFontCollection(&mut fonts, false) }?;
        let fonts = fonts
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
        let mono = if installed(&fonts, MONO) {
            MONO
        } else {
            MONO_FALLBACK
        };
        Ok(Text {
            factory,
            fonts,
            mono,
            formats: Mutex::new(HashMap::new()),
            metrics: Mutex::new(HashMap::new()),
        })
    }

    /// Is a typeface of this family installed?
    pub fn has_family(&self, family: Family) -> bool {
        installed(
            &self.fonts,
            match family {
                Family::Sans => SANS,
                Family::Serif => SERIF,
                Family::Mono => MONO,
            },
        )
    }

    /// Lay out a paragraph. `width` is the width to wrap at, in the units
    /// of [`Font::size`]. The height is never limited.
    pub fn layout(
        &self,
        text: &str,
        font: Font,
        width: f32,
        wrap: Wrap,
        direction: Direction,
    ) -> Result<Layout> {
        let format = self.format(font, wrap, direction)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let width = if wrap == Wrap::AtWords {
            width.max(0.0)
        } else {
            UNBOUNDED
        };
        let layout: IDWriteTextLayout = unsafe {
            self.factory
                .CreateTextLayout(&units, &format, width, UNBOUNDED)
        }?;
        if wrap == Wrap::Off {
            // With no wrapping the box must be exactly as wide as the text.
            // Otherwise a paragraph that reads right to left starts at the
            // far edge of the unbounded box, a million points away.
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut metrics) }?;
            if metrics.widthIncludingTrailingWhitespace > 0.0 {
                unsafe { layout.SetMaxWidth(metrics.widthIncludingTrailingWhitespace) }?;
            }
        }
        Layout::finish(layout, units)
    }

    /// Lay out a paragraph with styled runs and, when asked, a fixed
    /// line height. `line_spacing` is the distance from one line's top
    /// to the next, in the units of [`Font::size`] (the editor's
    /// `font size × 1.7`); the baseline sits at 80% of it, the ratio
    /// DirectWrite's own documentation calls reasonable. Runs are
    /// clamped to the text; a run of length zero styles nothing.
    /// Colour is not a DirectWrite property here — it is kept on the
    /// layout and painted by [`Layout::draw_styled`].
    pub fn layout_styled(
        &self,
        text: &str,
        font: Font,
        width: f32,
        wrap: Wrap,
        direction: Direction,
        line_spacing: Option<f32>,
        styles: &[RunStyle],
    ) -> Result<Layout> {
        let format = self.format(font, wrap, direction)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let box_width = if wrap == Wrap::AtWords {
            width.max(0.0)
        } else {
            UNBOUNDED
        };
        let layout: IDWriteTextLayout = unsafe {
            self.factory
                .CreateTextLayout(&units, &format, box_width, UNBOUNDED)
        }?;
        let total = units.len() as u32;
        let mut colors = Vec::new();
        // SAFETY: plain setter calls with ranges clamped to the text.
        unsafe {
            if let Some(spacing) = line_spacing.filter(|spacing| *spacing > 0.0) {
                layout.SetLineSpacing(
                    DWRITE_LINE_SPACING_METHOD_UNIFORM,
                    spacing,
                    spacing * BASELINE_RATIO,
                )?;
            }
            for style in styles {
                let start = style.start.min(total);
                let len = style.len.min(total - start);
                if len == 0 {
                    continue;
                }
                let range = DWRITE_TEXT_RANGE {
                    startPosition: start,
                    length: len,
                };
                if style.family.is_some() || style.weight.is_some() {
                    // Segoe UI Semibold is its own family, as in
                    // format(): a semibold run on a sans base has to
                    // switch family even when the run names none, or
                    // DirectWrite is asked for a 600 weight Segoe UI
                    // does not have and synthesises or substitutes it.
                    let effective = Font {
                        family: style.family.unwrap_or(font.family),
                        size: font.size,
                        weight: style.weight.unwrap_or(font.weight),
                    };
                    let (name, _) = self.family_and_weight(effective);
                    layout.SetFontFamilyName(name, range)?;
                }
                if let Some(weight) = style.weight {
                    let weight = match weight {
                        Weight::Regular => 400,
                        Weight::Semibold => 600,
                        Weight::Bold => 700,
                    };
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT(weight), range)?;
                }
                if style.italic {
                    layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                }
                if let Some(size) = style.size.filter(|size| *size > 0.0) {
                    layout.SetFontSize(size, range)?;
                }
                if style.underline {
                    layout.SetUnderline(true, range)?;
                }
                if style.strike {
                    layout.SetStrikethrough(true, range)?;
                }
                if let Some(color) = style.color {
                    colors.push((start, len, color));
                }
            }
        }
        if wrap == Wrap::Off {
            // As in layout(): the box must end up exactly as wide as the
            // styled text, or a right-to-left paragraph starts a million
            // points away. Measured after styling, which changes widths.
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut metrics) }?;
            if metrics.widthIncludingTrailingWhitespace > 0.0 {
                unsafe { layout.SetMaxWidth(metrics.widthIncludingTrailingWhitespace) }?;
            }
        }
        let mut finished = Layout::finish(layout, units)?;
        finished.colors = colors;
        Ok(finished)
    }

    fn format(&self, font: Font, wrap: Wrap, direction: Direction) -> Result<IDWriteTextFormat> {
        let mut formats = self
            .formats
            .lock()
            .unwrap_or_else(|taken| taken.into_inner());
        if let Some(found) = formats.get(&(font, direction, wrap)) {
            return Ok(found.clone());
        }
        let (family, weight) = self.family_and_weight(font);
        let reading = if direction == Direction::LeftToRight {
            DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
        } else {
            DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
        };
        let wrapping = if wrap == Wrap::AtWords {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        };
        // SAFETY: plain calls with the arguments they ask for.
        let format: IDWriteTextFormat = unsafe {
            // Folio's words are English, and this DirectWrite refuses a
            // null locale (it answers E_INVALIDARG), so say which one.
            let format = self.factory.CreateTextFormat(
                family,
                &self.fonts,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size,
                w!("en-us"),
            )?;
            // The first line starts at the reading edge and at the top.
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            format.SetReadingDirection(reading)?;
            format.SetWordWrapping(wrapping)?;
            format
        };
        formats.insert((font, direction, wrap), format.clone());
        Ok(format)
    }

    /// The installed family name and numeric weight a font resolves
    /// to. Segoe UI has no half-bold of its own; it is sold as its own
    /// family. Serif and mono have no semibold here, so semibold asks
    /// for their regular face rather than a weight they do not have.
    /// One place decides this, so formats, styled runs and font
    /// metrics can never disagree about which face a font is.
    fn family_and_weight(&self, font: Font) -> (PCWSTR, i32) {
        match (font.family, font.weight) {
            (Family::Sans, Weight::Regular) => (SANS, 400),
            (Family::Sans, Weight::Semibold) => (SANS_SEMIBOLD, 600),
            (Family::Sans, Weight::Bold) => (SANS, 700),
            (Family::Serif, Weight::Bold) => (SERIF, 700),
            (Family::Serif, _) => (SERIF, 400),
            (Family::Mono, Weight::Bold) => (self.mono, 700),
            (Family::Mono, _) => (self.mono, 400),
        }
    }

    /// The vertical metrics of the face `font` resolves to, scaled to
    /// its size: ascent, descent, cap height. This is the font box
    /// the caret bar spans and the cap height preview checkboxes
    /// centre on. `None` when the family is not installed; callers
    /// fall back to [`FontMetrics::fallback`]. Cached per font.
    pub fn font_metrics(&self, font: Font) -> Option<FontMetrics> {
        let mut cache = self
            .metrics
            .lock()
            .unwrap_or_else(|taken| taken.into_inner());
        if let Some(found) = cache.get(&font) {
            return *found;
        }
        let measured = self.measure_font_metrics(font);
        cache.insert(font, measured);
        measured
    }

    fn measure_font_metrics(&self, font: Font) -> Option<FontMetrics> {
        let (name, weight) = self.family_and_weight(font);
        let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
        unsafe { self.fonts.FindFamilyName(name, &mut index, &mut exists) }.ok()?;
        if !exists.as_bool() {
            return None;
        }
        // SAFETY: the family exists in the collection; GetMetrics
        // fills the struct it is handed and cannot fail.
        let raw = unsafe {
            let family = self.fonts.GetFontFamily(index).ok()?;
            let face = family
                .GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )
                .ok()?;
            let mut raw = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut raw);
            raw
        };
        font_metrics_from_design(
            raw.designUnitsPerEm,
            raw.ascent,
            raw.descent,
            raw.capHeight,
            raw.xHeight,
            font.size,
        )
    }

    /// Does this family's typeface have a glyph for this character? Scripts
    /// Segoe UI lacks (Chinese, Japanese, Korean, emoji) answer no, which is
    /// why DirectWrite falls back to another typeface for them.
    pub fn has_glyph(&self, family: Family, character: char) -> Result<bool> {
        let name = match family {
            Family::Sans => SANS,
            Family::Serif => SERIF,
            Family::Mono => self.mono,
        };
        let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
        unsafe { self.fonts.FindFamilyName(name, &mut index, &mut exists) }?;
        if !exists.as_bool() {
            return Ok(false);
        }
        // SAFETY: the family exists in the collection.
        let font = unsafe {
            let family = self.fonts.GetFontFamily(index)?;
            family.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT(400),
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )?
        };
        let has = unsafe { font.HasCharacter(character as u32) }?;
        Ok(has.as_bool())
    }
}

/// Where one visual line's shown units end and the next line starts,
/// from DirectWrite's metrics: `length` counts every unit in the line
/// including its newline, and `newline` of those units are the break.
/// A wrapped line has `newline` zero and the next line starts where
/// this one ends.
fn line_span(start: u32, length: u32, newline: u32) -> (u32, u32) {
    let next = start + length;
    (next - newline.min(length), next)
}

fn installed(fonts: &IDWriteFontCollection, family: PCWSTR) -> bool {
    let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
    unsafe { fonts.FindFamilyName(family, &mut index, &mut exists) }.is_ok() && exists.as_bool()
}
impl Layout {
    fn finish(layout: IDWriteTextLayout, units: Vec<u16>) -> Result<Layout> {
        // SAFETY: plain calls with the arguments they ask for.
        unsafe {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            // This DirectWrite refuses a null line-metrics pointer
            // (ERROR_INSUFFICIENT_BUFFER), so ask the text metrics how many
            // lines there are and hand it a buffer of exactly that size.
            let mut count = metrics.lineCount;
            let mut raw = vec![DWRITE_LINE_METRICS::default(); count as usize];
            if count > 0 {
                layout.GetLineMetrics(Some(&mut raw), &mut count)?;
            }
            let (mut top, mut start, mut lines) = (0.0, 0u32, Vec::with_capacity(count as usize));
            for line in raw.iter().take(count as usize) {
                // DirectWrite's line length counts the newline too:
                // `newlineLength` is part of `length`, not on top of
                // it. Adding both shifted every line after the first
                // break, so a caret there took the wrong line's
                // baseline.
                let (end, next) = line_span(start, line.length, line.newlineLength);
                lines.push(Line {
                    start,
                    end,
                    newline: line.newlineLength,
                    top,
                    height: line.height,
                    baseline: top + line.baseline,
                });
                start = next;
                top += line.height;
            }
            Ok(Layout {
                layout,
                units,
                width: metrics.widthIncludingTrailingWhitespace,
                height: metrics.height,
                lines,
                colors: Vec::new(),
            })
        }
    }

    /// The number of UTF-16 units in the text.
    pub fn len(&self) -> u32 {
        self.units.len() as u32
    }

    /// Whether the paragraph has no text at all.
    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    /// The text as the layout counts it.
    pub fn units(&self) -> &[u16] {
        &self.units
    }

    /// Centre every line inside the width the layout was made for.
    pub fn centre_lines(&self) {
        // SAFETY: a plain setter on the layout this value owns.
        let _ = unsafe { self.layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
    }

    /// Align every line to the trailing edge of the width the layout
    /// was made for (the right edge of a left-to-right paragraph).
    pub fn align_trailing(&self) {
        // SAFETY: a plain setter on the layout this value owns.
        let _ = unsafe { self.layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING) };
    }

    /// The width the lines take, and the height of all of them together.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The height of one line of this font.
    pub fn line_height(&self) -> f32 {
        self.lines.first().map_or(self.height, |line| line.height)
    }

    /// Where the caret stands between unit `position - 1` and `position`.
    /// Between two units that read in opposite directions a caret has two
    /// places; this is the one reached moving forward through the text.
    pub fn caret(&self, position: u32) -> Result<Caret> {
        // An empty paragraph has no character to hit against. Its
        // caret stands at the origin on the first line's baseline —
        // the same place the first typed character will land — rather
        // than depending on DirectWrite answering a hit at position
        // zero of nothing.
        if self.units.is_empty() {
            let line = self.lines.first();
            return Ok(Caret {
                x: 0.0,
                top: line.map_or(0.0, |line| line.top),
                height: line.map_or(self.height, |line| line.height),
                baseline: line.map_or(self.height * BASELINE_RATIO, |line| line.baseline),
            });
        }
        // DirectWrite positions a hit against a character, not a gap: ask
        // for the leading edge of the character at the caret, and at the end
        // of the text for the trailing edge of the last one.
        let length = self.units.len() as u32;
        let (probe, trailing) = if position >= length {
            (length.saturating_sub(1), true)
        } else {
            (position, false)
        };
        let (mut x, mut y, mut metrics) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe {
            self.layout
                .HitTestTextPosition(probe, trailing, &mut x, &mut y, &mut metrics)
        }?;
        Ok(Caret {
            x,
            top: y,
            height: metrics.height,
            baseline: self
                .baseline_at(position)
                .unwrap_or(y + metrics.height * BASELINE_RATIO),
        })
    }

    /// The baseline of the visual line `position` (UTF-16 units) sits
    /// on. A position at a wrap point belongs to the line it starts,
    /// which is where its caret is drawn; the end of the text belongs
    /// to the last line. This is the one baseline the caret, the
    /// gutter number and the spell squiggle for that line share.
    pub fn baseline_at(&self, position: u32) -> Option<f32> {
        let lines: Vec<(u32, u32, f32)> = self
            .lines
            .iter()
            .map(|line| (line.start, line.end, line.baseline))
            .collect();
        baseline_for_position(&lines, position)
    }

    /// What the point (`x`, `y`) is over.
    pub fn hit(&self, x: f32, y: f32) -> Result<Hit> {
        let (mut trailing, mut inside, mut metrics) = (
            windows::core::BOOL(0),
            windows::core::BOOL(0),
            DWRITE_HIT_TEST_METRICS::default(),
        );
        unsafe {
            self.layout
                .HitTestPoint(x, y, &mut trailing, &mut inside, &mut metrics)
        }?;
        Ok(Hit {
            position: metrics.textPosition,
            length: metrics.length.max(1),
            trailing: trailing.as_bool(),
            inside: inside.as_bool(),
        })
    }

    /// Rectangles that together cover the units `start..start + length`.
    pub fn rectangles(&self, start: u32, length: u32) -> Result<Vec<Rect>> {
        // No call may ask DirectWrite for a count first: this build answers a
        // null buffer with ERROR_INSUFFICIENT_BUFFER. Start small and
        // grow if the answer says there are more: a selection over a
        // huge line is a handful of rectangles, and room for one per
        // unit was tens of megabytes allocated every frame.
        let mut room = (length as usize + 2).min(16);
        loop {
            let mut raw = vec![DWRITE_HIT_TEST_METRICS::default(); room];
            let mut count = room as u32;
            match unsafe {
                self.layout
                    .HitTestTextRange(start, length, 0.0, 0.0, Some(&mut raw), &mut count)
            } {
                Ok(()) => {
                    return Ok(raw
                        .iter()
                        .take(count as usize)
                        .map(|rect| Rect {
                            left: rect.left,
                            top: rect.top,
                            right: rect.left + rect.width,
                            bottom: rect.top + rect.height,
                        })
                        .collect());
                }
                // The answer came with the number it needs.
                Err(_) if count as usize > room => room = count as usize,
                Err(error) => return Err(error),
            }
        }
    }

    /// The groups of units no caret can split, with their boxes.
    pub fn clusters(&self) -> Result<Vec<Cluster>> {
        // Every group takes at least one unit, so there are never more
        // groups than units.
        let mut raw = vec![DWRITE_CLUSTER_METRICS::default(); self.units.len().max(1)];
        let mut count = raw.len() as u32;
        unsafe { self.layout.GetClusterMetrics(Some(&mut raw), &mut count) }?;
        // The boxes come from the caret, not from adding up widths: shaping
        // moves letters off their nominal boxes (kerning, marks, ligatures).
        let mut clusters = Vec::with_capacity(count as usize);
        let mut position = 0u32;
        for cluster in raw.iter().take(count as usize) {
            let length = u32::from(cluster.length);
            let start = self.caret(position)?;
            let end = self.caret(position + length)?;
            // A group that ends a line has its far caret on the next line;
            // then the width DirectWrite measured is the only honest one.
            let (left, width) = if end.top == start.top {
                (start.x.min(end.x), (start.x - end.x).abs())
            } else {
                (start.x.min(end.x), cluster.width)
            };
            clusters.push(Cluster {
                start: position,
                length,
                left,
                top: start.top,
                width,
                height: start.height,
            });
            position += length;
        }
        Ok(clusters)
    }

    /// The name of the typeface this layout was asked to draw the unit at
    /// `position` in. DirectWrite answers with the requested family, not the
    /// one it fell back to; [`has_glyph`](Self::has_glyph) is how a missing
    /// script is proved to have fallen back.
    pub fn family_at(&self, position: u32) -> Result<String> {
        let mut length = 0u32;
        unsafe {
            self.layout
                .GetFontFamilyNameLength(position, &mut length, None)
        }?;
        // The length is in characters and does not count the closing zero
        // that the copy adds.
        let mut name = vec![0u16; length as usize + 1];
        unsafe { self.layout.GetFontFamilyName(position, &mut name, None) }?;
        Ok(String::from_utf16_lossy(&name)
            .trim_end_matches('\0')
            .to_string())
    }

    /// Draw the paragraph with the top of its first line at (`x`, `y`).
    /// Emoji come out in colour, as the window of 1.1.0 showed them.
    /// Coloured runs from [`Text::layout_styled`] are painted in their
    /// colours too, with brushes made for the occasion; a caller with a
    /// brush cache uses [`Layout::draw_styled`] instead.
    pub fn draw(
        &self,
        context: &ID2D1DeviceContext4,
        x: f32,
        y: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        self.draw_base(context, x, y, brush);
        if !self.colors.is_empty() {
            self.draw_colors(context, x, y, &|color| {
                let direct = D2D1_COLOR_F {
                    r: f32::from(color.r) / 255.0,
                    g: f32::from(color.g) / 255.0,
                    b: f32::from(color.b) / 255.0,
                    a: f32::from(color.a) / 255.0,
                };
                // SAFETY: plain brush creation on this context.
                unsafe { context.CreateSolidColorBrush(&direct, None) }.ok()
            });
        }
    }

    fn draw_base(
        &self,
        context: &ID2D1DeviceContext4,
        x: f32,
        y: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            context.DrawTextLayout(
                windows_numerics::Vector2 { x, y },
                &self.layout,
                brush,
                None::<&ID2D1SvgGlyphStyle>,
                0,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            )
        };
    }
    /// Draw the paragraph with its coloured runs. The whole layout is
    /// drawn in `brush` first, then each coloured run is drawn again in
    /// its own brush, clipped to the run's rectangles — Direct2D takes
    /// one brush per layout and ignores drawing effects, so this is how
    /// a run gets its colour. `colors` turns a run's colour into a
    /// brush (the painter's cache, usually); a colour it answers `None`
    /// for keeps the base brush. Later runs paint over earlier ones.
    pub fn draw_styled(
        &self,
        context: &ID2D1DeviceContext4,
        x: f32,
        y: f32,
        brush: &ID2D1SolidColorBrush,
        colors: &dyn Fn(Color) -> Option<ID2D1SolidColorBrush>,
    ) {
        self.draw_base(context, x, y, brush);
        self.draw_colors(context, x, y, colors);
    }

    fn draw_colors(
        &self,
        context: &ID2D1DeviceContext4,
        x: f32,
        y: f32,
        colors: &dyn Fn(Color) -> Option<ID2D1SolidColorBrush>,
    ) {
        for &(start, len, color) in &self.colors {
            let Some(run_brush) = colors(color) else {
                continue;
            };
            let Ok(rectangles) = self.rectangles(start, len) else {
                continue;
            };
            for rect in rectangles {
                // Half a point of grace each side: a glyph's ink can
                // lean just past its advance box (an italic f), and a
                // hard clip would shave it.
                let clip = D2D_RECT_F {
                    left: x + rect.left - 0.5,
                    top: y + rect.top,
                    right: x + rect.right + 0.5,
                    bottom: y + rect.bottom,
                };
                // SAFETY: clip and draw are paired on this context.
                unsafe {
                    context.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    self.draw_base(context, x, y, &run_brush);
                    context.PopAxisAlignedClip();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_strong_letter_decides_the_direction() {
        assert_eq!(Direction::of("hello"), Direction::LeftToRight);
        assert_eq!(Direction::of("שלום"), Direction::RightToLeft);
        assert_eq!(Direction::of("مرحبا"), Direction::RightToLeft);
    }

    #[test]
    fn leading_numbers_and_marks_do_not_decide_it() {
        assert_eq!(Direction::of("123 שלום"), Direction::RightToLeft);
        assert_eq!(Direction::of("«...» hello"), Direction::LeftToRight);
        assert_eq!(Direction::of("  42 مرحبا"), Direction::RightToLeft);
    }

    #[test]
    fn a_line_length_already_counts_its_newline() {
        // "ab\r\ncd": DirectWrite reports the first line as length 4
        // with newlineLength 2 — the break is inside the length.
        assert_eq!(line_span(0, 4, 2), (2, 4));
        // The second line starts at 4, not 6, and shows 4..6.
        assert_eq!(line_span(4, 2, 0), (6, 6));
        // A wrapped line: no newline, the next line starts at its end.
        assert_eq!(line_span(0, 10, 0), (10, 10));
        assert_eq!(line_span(10, 5, 1), (14, 15));
    }

    #[test]
    fn text_with_no_letters_reads_left_to_right() {
        assert_eq!(Direction::of(""), Direction::LeftToRight);
        assert_eq!(Direction::of("123 456 !? %"), Direction::LeftToRight);
        assert_eq!(Direction::of("👨‍👩‍👧‍👦"), Direction::LeftToRight);
    }
}
