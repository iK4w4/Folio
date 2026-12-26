//! Drawing helpers for the screens: colours from the theme, text with a
//! layout cache, the aurora backdrop, and the small controls every screen
//! shares. Coordinates are points at the current zoom; the caller sets the
//! transform for the screen's density.

use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;

use crate::app::motion::{self, Motion, half};
use crate::model::theme::{Rgb, Theme, state_fill};
use crate::sys::draw::{Color, Painter};
use crate::sys::text::{Direction, Family, Font, Layout, Text, Weight, Wrap};
use crate::ui::geom::{Point, Rect};
use crate::ui::icons::{Icon, IconSet};
use crate::ui::paint::{self, Style};

pub fn color(rgb: Rgb) -> Color {
    Color::rgba(rgb.r, rgb.g, rgb.b, rgb.a)
}

/// `rgb` with its own alpha multiplied by `share` (0..=1).
pub fn dim(rgb: Rgb, share: f32) -> Rgb {
    Rgb {
        a: (f32::from(rgb.a) * share.clamp(0.0, 1.0)).round() as u8,
        ..rgb
    }
}

/// Mix two colours by an animated amount.
pub fn blend(from: Rgb, to: Rgb, amount: f32) -> Rgb {
    from.mix(to, f64::from(amount.clamp(0.0, 1.0)))
}

// ---- Shared alignment geometry -------------------------------------------
//
// One place for the measurements every screen repeats, so a label, an
// icon and a caret agree about where the middle of a row is at every
// zoom. All of these are pure functions of their inputs and are unit
// tested below at zooms 90/100/125/150%.

/// Cap height as a share of the font size, near enough for every face
/// Folio uses (Segoe UI 0.71, Georgia 0.69, Cascadia Mono 0.68). The
/// baseline it is measured from comes from DirectWrite itself, so the
/// only approximation is this ratio, worth a fraction of a point.
pub const CAP_RATIO: f32 = 0.70;

/// Where the optical centre of one line of text sits below the line's
/// top: halfway up the cap height from the baseline. Centring a label
/// by its line box instead puts the glyphs low, because the line box
/// carries more leading above the caps than below the baseline in the
/// sans face (about 0.06em), while the mono face's box is already
/// centred — which is why a mono value and a sans label in the same
/// row never lined up. The shift from the line-box centre is clamped
/// so an unusual fallback face can never throw a label far off.
pub fn cap_centre(line_h: f32, baseline: f32, font_size: f32) -> f32 {
    let optical = baseline - CAP_RATIO * font_size / 2.0;
    let box_centre = line_h / 2.0;
    let limit = 0.12 * font_size;
    box_centre + (optical - box_centre).clamp(-limit, limit)
}

/// The y a one-line layout is drawn at so its optical centre is the
/// centre of a rect `rect_h` tall starting at `rect_top`.
pub fn label_top(rect_top: f32, rect_h: f32, line_h: f32, baseline: f32, font_size: f32) -> f32 {
    rect_top + rect_h / 2.0 - cap_centre(line_h, baseline, font_size)
}

/// A rect of `width`×`height` centred in `container`, exactly.
pub fn centred_in(container: Rect, width: f32, height: f32) -> Rect {
    Rect::new(
        container.left() + (container.width - width) / 2.0,
        container.top() + (container.height - height) / 2.0,
        width,
        height,
    )
}

/// An icon and its label centred as one group in `rect`: the icon
/// square, one `gap`, then the label. Returns (icon rect, label rect);
/// the label rect keeps the full height of `rect` so `label` centres
/// it on the same middle as the icon. When the group is wider than
/// the rect it starts at the left edge and the label clips, rather
/// than the icon being pushed out of the control.
pub fn icon_label_group(rect: Rect, icon_side: f32, gap: f32, text_w: f32) -> (Rect, Rect) {
    let group_w = icon_side + gap + text_w;
    let x = rect.left() + ((rect.width - group_w) / 2.0).max(0.0);
    let icon = Rect::new(
        x,
        rect.top() + (rect.height - icon_side) / 2.0,
        icon_side,
        icon_side,
    );
    let label = Rect::new(
        x + icon_side + gap,
        rect.top(),
        (rect.right() - x - icon_side - gap).max(0.0),
        rect.height,
    );
    (icon, label)
}

/// Caret width in a text field, logical points.
pub const CARET_W: f32 = 1.5;
/// Clear space between the caret and placeholder text, logical
/// points — the editor's number, shared so fields and the editor
/// leave the same gap.
pub use crate::model::caret::PLACEHOLDER_GAP;
/// Clear space between typed text and the caret after it, logical.
pub const TYPED_GAP: f32 = 1.0;

/// Where a field's placeholder and caret sit, given the x typed text
/// starts at. Typed text and the placeholder share one origin — the
/// placeholder is only pushed right by the caret and its gap while
/// the field is empty and focused, so the caret never strikes
/// through the placeholder's first letter, and the gap is the same
/// at every zoom. Returns (placeholder x, caret x, caret width).
pub fn field_caret(text_left: f32, typed_w: f32, zoom: f32) -> (f32, f32, f32) {
    let caret_w = CARET_W * zoom;
    if typed_w <= 0.0 {
        (
            text_left + caret_w + PLACEHOLDER_GAP * zoom,
            text_left,
            caret_w,
        )
    } else {
        (text_left, text_left + typed_w + TYPED_GAP * zoom, caret_w)
    }
}

/// The caret rect in a field: `font_size` is the field's text size in
/// points at the current zoom, and the caret is one line tall
/// (4/3 of the size, the sans line height) centred in the field, so
/// it stands on the same middle as the text it belongs to.
pub fn caret_rect(field: Rect, caret_x: f32, caret_w: f32, font_size: f32) -> Rect {
    let height = (font_size * 4.0 / 3.0).min(field.height);
    Rect::new(
        caret_x.min((field.right() - caret_w).max(field.left())),
        field.top() + (field.height - height) / 2.0,
        caret_w,
        height,
    )
}

/// The rect and corner radius a stroke of `width` is drawn with so
/// the stroke lies wholly inside `rect` (whose corner radius is
/// `radius`), instead of straddling its edge by half the width.
/// This is the convention `ui::paint::surface` already uses for its
/// 1-point borders; wider rings follow the same rule.
pub fn inner_stroke(rect: Rect, radius: f32, width: f32) -> (Rect, f32) {
    (rect.inset(width / 2.0), (radius - width / 2.0).max(0.0))
}

/// A surface style written in logical points (the `ui::paint`
/// recipes: radius 14/18, shadow offsets and blurs) scaled to the
/// current zoom. Rects and fonts are already zoomed by the caller;
/// without this the corners and shadows stayed at their 100% size
/// while everything around them grew.
pub fn scaled_style(style: &Style, zoom: f32) -> Style {
    style.clone().scaled(zoom)
}

/// The rect the logo bitmap actually occupies: its side snapped to a
/// whole number of screen pixels (`pixel` per point) and centred on
/// the rect asked for, so neighbours can align to what is drawn
/// rather than to the unsnapped request. Returns the rect and the
/// side in screen pixels.
pub fn logo_rect(rect: Rect, pixel: f32) -> (Rect, u32) {
    let k = pixel.max(0.01);
    let side_px = (rect.width.min(rect.height) * k).round().max(1.0) as u32;
    let side = side_px as f32 / k;
    (centred_in(rect, side, side), side_px)
}

/// What a laid-out piece of text is cached by: the text and everything
/// that changes its shape. Every field is kept whole, so two different
/// widths or sizes can never share a layout.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LayoutKey {
    text: String,
    size: u32,
    width: u32,
    family: u8,
    weight: u8,
    wrap: u8,
    /// Highlight identity (ranges + colour) for styled layouts;
    /// 0 for a plain layout, so the two never share a cache slot.
    style: u64,
}

pub type Layouts = HashMap<LayoutKey, Rc<Layout>>;

/// Everything a screen needs to draw one frame.
pub struct Draw<'a> {
    pub painter: Painter<'a>,
    pub text: &'a Text,
    pub icons: &'a mut IconSet,
    pub theme: &'a Theme,
    pub zoom: f32,
    pub bold_ui: bool,
    pub mouse: Point,
    pub mouse_down: bool,
    pub clicked: bool,
    pub layouts: &'a mut Layouts,
    /// Springs and transitions for this frame.
    pub motion: &'a mut Motion,
    /// The real Folio icon, decoded once from the embedded asset.
    pub logos: &'a [(u32, windows::Win32::Graphics::Direct2D::ID2D1Bitmap1)],
    /// Screen pixels per point.
    pub pixel: f32,
    /// Caret blink phase this frame, for fields drawn in the scene.
    pub caret_on: bool,
}

impl<'a> Draw<'a> {
    pub fn z(&self, value: f32) -> f32 {
        value * self.zoom
    }
    pub fn font(&self, size: f32) -> Font {
        let weight = if self.bold_ui {
            Weight::Semibold
        } else {
            Weight::Regular
        };
        Font::new(Family::Sans, self.z(size)).heavy(weight)
    }
    pub fn font_weight(&self, size: f32, weight: Weight) -> Font {
        Font::new(Family::Sans, self.z(size)).heavy(weight)
    }
    pub fn mono(&self, size: f32) -> Font {
        Font::new(Family::Mono, self.z(size))
    }

    fn layout(&mut self, text: &str, font: Font, width: f32, wrap: Wrap) -> Option<Rc<Layout>> {
        if self.layouts.len() > 4000 {
            self.layouts.clear();
        }
        let key = LayoutKey {
            text: text.to_string(),
            size: font.size.to_bits(),
            width: width.to_bits(),
            family: font.family as u8,
            weight: font.weight as u8,
            wrap: wrap as u8,
            style: 0,
        };
        if !self.layouts.contains_key(&key) {
            let direction = Direction::of(text);
            let layout = self.text.layout(text, font, width, wrap, direction).ok()?;
            self.layouts.insert(key.clone(), Rc::new(layout));
        }
        self.layouts.get(&key).cloned()
    }

    /// One line's layout, cached, for fields that draw their own
    /// caret and selection from it.
    pub fn text_layout(&mut self, text: &str, font: Font) -> Option<Rc<Layout>> {
        self.layout(text, font, 0.0, Wrap::Off)
    }

    /// Width of one line of text, in points.
    pub fn measure(&mut self, text: &str, font: Font) -> f32 {
        self.layout(text, font, 0.0, Wrap::Off)
            .map_or(0.0, |l| l.size().0)
    }

    /// Height wrapped text needs at `width`, measured before layout so
    /// no fixed height can be outgrown by the text.
    pub fn measure_paragraph(&mut self, text: &str, font: Font, width: f32) -> f32 {
        self.layout(text, font, width, Wrap::AtWords)
            .map_or(0.0, |l| l.size().1)
    }

    /// The real icon in a square rect. The rect is snapped to whole screen
    /// pixels and the copy made for that exact size is drawn one to one,
    /// so the icon is sharp; with no such copy the nearest is smoothed in.
    /// Returns the rect actually drawn (snapped, centred on the rect
    /// asked for) so text beside it aligns to the drawn icon.
    pub fn logo(&mut self, rect: Rect) -> Rect {
        let (drawn, side) = logo_rect(rect, self.pixel);
        let chosen = self
            .logos
            .iter()
            .find(|(s, _)| *s == side)
            .or_else(|| self.logos.iter().max_by_key(|(s, _)| *s));
        let Some((have, bitmap)) = chosen else {
            return drawn;
        };
        let dest = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: drawn.left(),
            top: drawn.top(),
            right: drawn.right(),
            bottom: drawn.bottom(),
        };
        let mode = if *have == side {
            windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_LINEAR
        } else {
            windows::Win32::Graphics::Direct2D::D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        };
        unsafe {
            self.painter
                .context()
                .DrawBitmap(bitmap, Some(&dest), 1.0, mode, None, None);
        }
        drawn
    }

    /// Draw one line, clipped to `rect`, vertically centred in it by
    /// the glyphs' optical centre (see `cap_centre`), so a label
    /// lines up with the icon beside it and with labels in other
    /// faces and sizes sharing the row. Text wider than the rect
    /// clips at the reading end: left-to-right keeps its start,
    /// right-to-left keeps its start at the right edge.
    /// Returns the width drawn.
    pub fn label(&mut self, rect: Rect, text: &str, font: Font, rgb: Rgb) -> f32 {
        let Some(layout) = self.layout(text, font, 0.0, Wrap::Off) else {
            return 0.0;
        };
        let (w, h) = layout.size();
        let rtl = Direction::of(text) == Direction::RightToLeft;
        let x = if rtl { rect.right() - w } else { rect.left() };
        let y = match layout.lines() {
            [line] => label_top(
                rect.top(),
                rect.height,
                line.height,
                line.baseline,
                font.size,
            ),
            _ => rect.top() + (rect.height - h) / 2.0,
        };
        self.painter.clip(rect);
        if let Ok(brush) = self.painter.brush(color(rgb)) {
            // The layout borrow ends before the painter borrow is used again
            // by drawing through the raw context pointer the painter holds.
            let context = self.painter.context();
            layout.draw(context, x, y, &brush);
        }
        self.painter.unclip();
        w
    }

    /// Draw wrapped text in `rect`, top aligned. Returns height used.
    pub fn paragraph(&mut self, rect: Rect, text: &str, font: Font, rgb: Rgb) -> f32 {
        let Some(layout) = self.layout(text, font, rect.width, Wrap::AtWords) else {
            return 0.0;
        };
        let h = layout.size().1;
        self.painter.clip(rect);
        if let Ok(brush) = self.painter.brush(color(rgb)) {
            let context = self.painter.context();
            layout.draw(context, rect.left(), rect.top(), &brush);
        }
        self.painter.unclip();
        h
    }

    /// Draw wrapped text in `rect` with the byte `ranges` picked
    /// out in `highlight` and semibold: a search snippet's match,
    /// shown where it matched. Ranges are clamped to the text and
    /// to character boundaries; an empty set is a plain paragraph.
    pub fn paragraph_highlighted(
        &mut self,
        rect: Rect,
        text: &str,
        ranges: &[(usize, usize)],
        font: Font,
        rgb: Rgb,
        highlight: Rgb,
    ) -> f32 {
        if ranges.is_empty() {
            return self.paragraph(rect, text, font, rgb);
        }
        if self.layouts.len() > 4000 {
            self.layouts.clear();
        }
        // The cache identity carries the ranges and the colour:
        // the same snippet text under another query (or theme)
        // must never reuse this layout's highlighting.
        let mut style = crate::model::fnv::fnv1a(text.as_bytes());
        for &(start, end) in ranges {
            style = crate::model::fnv::fnv1a_mix(style, &start.to_le_bytes());
            style = crate::model::fnv::fnv1a_mix(style, &end.to_le_bytes());
        }
        style = crate::model::fnv::fnv1a_mix(
            style,
            &[highlight.r, highlight.g, highlight.b, highlight.a],
        );
        let key = LayoutKey {
            text: text.to_string(),
            size: font.size.to_bits(),
            width: rect.width.to_bits(),
            family: font.family as u8,
            weight: font.weight as u8,
            wrap: Wrap::AtWords as u8,
            style: style.max(1),
        };
        if !self.layouts.contains_key(&key) {
            let utf16_len = |byte: usize| -> u32 {
                text.get(..byte.min(text.len()))
                    .map_or(0, |head| head.encode_utf16().count() as u32)
            };
            let styles: Vec<crate::sys::text::RunStyle> = ranges
                .iter()
                .filter(|&&(start, end)| start < end && start < text.len())
                .map(|&(start, end)| {
                    let start16 = utf16_len(start);
                    crate::sys::text::RunStyle {
                        start: start16,
                        len: utf16_len(end).saturating_sub(start16),
                        weight: Some(Weight::Semibold),
                        color: Some(color(highlight)),
                        ..Default::default()
                    }
                })
                .filter(|run| run.len > 0)
                .collect();
            let direction = Direction::of(text);
            let Ok(layout) = self.text.layout_styled(
                text,
                font,
                rect.width,
                Wrap::AtWords,
                direction,
                None,
                &styles,
            ) else {
                return 0.0;
            };
            self.layouts.insert(key.clone(), Rc::new(layout));
        }
        let Some(layout) = self.layouts.get(&key).cloned() else {
            return 0.0;
        };
        let h = layout.size().1;
        self.painter.clip(rect);
        if let Ok(brush) = self.painter.brush(color(rgb)) {
            let context = self.painter.context();
            layout.draw(context, rect.left(), rect.top(), &brush);
        }
        self.painter.unclip();
        h
    }

    /// Draw wrapped text in `rect` with every line centred, top aligned.
    /// For the few short messages that stand alone (empty states), so it
    /// lays out fresh rather than sharing the cache. Returns height used.
    pub fn paragraph_centred(&mut self, rect: Rect, text: &str, font: Font, rgb: Rgb) -> f32 {
        let direction = Direction::of(text);
        let Ok(layout) = self
            .text
            .layout(text, font, rect.width, Wrap::AtWords, direction)
        else {
            return 0.0;
        };
        layout.centre_lines();
        let h = layout.size().1;
        self.painter.clip(rect);
        if let Ok(brush) = self.painter.brush(color(rgb)) {
            let context = self.painter.context();
            layout.draw(context, rect.left(), rect.top(), &brush);
        }
        self.painter.unclip();
        h
    }

    /// Draw wrapped text centred vertically in `rect` by its optical
    /// centre, for a short message standing beside a control (a
    /// dialog title beside its icon chip, a footer note beside its
    /// button) where the line box's leading would leave it sitting
    /// high against the control. Returns height used.
    pub fn paragraph_mid(&mut self, rect: Rect, text: &str, font: Font, rgb: Rgb) -> f32 {
        let Some(layout) = self.layout(text, font, rect.width, Wrap::AtWords) else {
            return 0.0;
        };
        let h = layout.size().1;
        let shift = layout.lines().first().map_or(0.0, |line| {
            line.height / 2.0 - cap_centre(line.height, line.baseline, font.size)
        });
        let y = rect.top() + (rect.height - h) / 2.0 + shift;
        self.painter.clip(rect);
        if let Ok(brush) = self.painter.brush(color(rgb)) {
            let context = self.painter.context();
            layout.draw(context, rect.left(), y, &brush);
        }
        self.painter.unclip();
        h
    }

    pub fn icon(&mut self, icon: Icon, rect: Rect, rgb: Rgb) {
        let _ = self.icons.draw(&mut self.painter, icon, rect, color(rgb));
    }

    /// An icon turned `degrees` clockwise about its centre (the
    /// title bar's restore glyph is the copy icon turned half round).
    pub fn icon_turned(&mut self, icon: Icon, rect: Rect, rgb: Rgb, degrees: f32) {
        let _ = self
            .icons
            .draw_turned(&mut self.painter, icon, rect, color(rgb), degrees);
    }

    /// A surface whose style is already in points at the current
    /// zoom (a button's radius, a pill's half-height).
    pub fn surface(&mut self, rect: Rect, style: &Style) {
        let _ = paint::surface(&mut self.painter, rect, style);
    }

    /// A surface whose style is a `ui::paint` recipe in logical
    /// points; its radius and shadows scale with the zoom, like the
    /// rect it fills.
    pub fn surface_scaled(&mut self, rect: Rect, style: &Style) {
        let _ = paint::surface(&mut self.painter, rect, &scaled_style(style, self.zoom));
    }

    pub fn panel(&mut self, rect: Rect) {
        let t = self.theme;
        self.surface_scaled(
            rect,
            &Style::panel(
                color(t.glass_solid),
                color(t.glass_border),
                color(t.glass_highlight),
                color(t.shadow),
            ),
        );
    }

    pub fn hovered(&self, rect: Rect) -> bool {
        rect.contains(self.mouse)
    }

    /// The one scrollbar every surface draws: a quiet track lane at
    /// the viewport's right edge and a rounded, accent-tinted thumb
    /// inside it. Hovering the lane widens and brightens the thumb.
    /// `thumb` comes from `layout::Scroll::thumb`, so size and
    /// position math lives in one tested place; this only paints.
    pub fn scrollbar(&mut self, viewport: Rect, thumb: Rect) {
        if thumb.is_empty() || viewport.is_empty() {
            return;
        }
        let t = self.theme;
        let lane_w = crate::ui::layout::space::SCROLL_LANE * self.zoom;
        let lane = Rect::new(
            viewport.right() - lane_w,
            viewport.top(),
            lane_w,
            viewport.height,
        );
        let h = self.hover("scrollbar", lane, true);
        let track_w = self.z(7.0) + self.z(3.0) * h;
        let track = Rect::new(
            lane.left() + (lane.width - track_w) / 2.0,
            lane.top() + self.z(2.0),
            track_w,
            (lane.height - self.z(4.0)).max(0.0),
        );
        let _ = self.painter.fill_rounded(
            track,
            track.width / 2.0,
            color(t.text.fade(0.07 + 0.05 * f64::from(h))),
        );
        let grow = self.z(1.5) * h;
        // The thumb travels the track, not the whole viewport:
        // inset by the track's own 2-point ends so it never
        // overhangs the track it sits in.
        let thumb = Rect::new(
            thumb.left() - grow,
            thumb.top() + self.z(2.0),
            thumb.width + grow * 2.0,
            (thumb.height - self.z(4.0)).max(0.0),
        );
        let fill = blend(
            t.muted.mix(t.accent, 0.35).fade(0.72),
            t.accent.fade(0.9),
            h,
        );
        let _ = paint::thumb(&mut self.painter, thumb, color(fill));
    }

    /// How hovered the control at `rect` is, 0..=1, easing in and out.
    pub fn hover(&mut self, tag: &str, rect: Rect, enabled: bool) -> f32 {
        let target = if enabled && self.hovered(rect) {
            1.0
        } else {
            0.0
        };
        self.motion.to(motion::key(tag, rect), target, half::HOVER)
    }

    /// How pressed the control at `rect` is, 0..=1.
    pub fn press(&mut self, tag: &str, rect: Rect, enabled: bool) -> f32 {
        let target = if enabled && self.mouse_down && self.hovered(rect) {
            1.0
        } else {
            0.0
        };
        self.motion.to(motion::key(tag, rect), target, half::PRESS)
    }

    /// A spring keyed by anything: eases toward `target`.
    pub fn spring(&mut self, key: u64, target: f32, half_life: f32) -> f32 {
        self.motion.to(key, target, half_life)
    }

    /// A text button. Returns true on the frame it is clicked.
    pub fn button(&mut self, rect: Rect, text: &str, kind: ButtonKind, enabled: bool) -> bool {
        let t = self.theme;
        let h = self.hover("btn", rect, enabled);
        let p = self.press("btn-press", rect, enabled);
        let hover = enabled && self.hovered(rect);
        self.button_surface(rect, kind, h, p, enabled);
        let fg = match kind {
            ButtonKind::Accent => t.on_accent,
            ButtonKind::Danger => t.danger_text,
            ButtonKind::DangerGhost => t.danger,
            ButtonKind::Ghost => t.text,
        };
        let fg = if enabled { fg } else { dim(fg, 0.45) };
        let font = self.font_weight(12.0, Weight::Semibold);
        let w = self.measure(text, font).min(rect.width);
        let label_rect = centred_in(rect, w, rect.height).offset(0.0, p * self.z(0.5));
        self.label(label_rect, text, font, fg);
        enabled && hover && self.clicked
    }

    /// A toggle or choice button: a ghost that eases into a soft accent
    /// tint as `on` goes 0 to 1, never a jump to a solid fill. Returns
    /// the foreground colour for the same `on`.
    pub fn choice_surface(&mut self, rect: Rect, on: f32, h: f32, p: f32) -> Rgb {
        let t = self.theme;
        let radius = self.z(10.0);
        let rest = blend(t.glass_solid, t.accent, 0.04 + 0.08 * h + 0.06 * p);
        let chosen = blend(t.glass_solid, t.accent, 0.14 + 0.06 * h + 0.06 * p);
        let border = blend(
            blend(t.glass_border, t.accent, 0.40 * h),
            t.accent.fade(0.45 + 0.15 * f64::from(h)),
            on,
        );
        self.surface(
            rect,
            &Style::ghost(
                color(blend(rest, chosen, on)),
                color(border),
                color(t.glass_highlight),
                radius,
            ),
        );
        blend(t.text, t.accent_text, on)
    }

    /// The body of a button of `kind`, at hover `h` and press `p` (both
    /// 0..=1). Shared by every button-shaped control so they all answer
    /// the pointer the same way.
    pub fn button_surface(&mut self, rect: Rect, kind: ButtonKind, h: f32, p: f32, enabled: bool) {
        let t = self.theme;
        let radius = self.z(10.0);
        match kind {
            ButtonKind::Accent => {
                // Hover and press step away from the text colour's
                // pole, so the change shows and the label's
                // contrast only grows; the glow grows with hover.
                let from = state_fill(t.accent, t.on_accent, h, p, 0.10, 0.18);
                let to = state_fill(t.accent2, t.on_accent, h, p, 0.10, 0.18);
                let mut style = Style::accent(
                    color(from),
                    color(to),
                    color(blend(t.accent, t.on_accent, 0.25).fade(0.55)),
                    color(dim(t.accent, 0.20 + 0.25 * h)),
                    radius,
                );
                if let Some(shadow) = style.shadows.first_mut() {
                    shadow.dy = self.z(2.0 + 2.0 * h * (1.0 - p));
                    shadow.blur = self.z(8.0 + 6.0 * h);
                }
                if !enabled {
                    style.shadows.clear();
                }
                self.surface(rect, &style);
            }
            ButtonKind::Danger => {
                let fill = state_fill(t.danger, t.danger_text, h, p, 0.08, 0.16);
                let _ = self.painter.fill_rounded(rect, radius, color(fill));
            }
            ButtonKind::Ghost => {
                let fill = blend(t.glass_solid, t.accent, 0.04 + 0.08 * h + 0.06 * p);
                let border = blend(t.glass_border, t.accent, 0.40 * h);
                self.surface(
                    rect,
                    &Style::ghost(color(fill), color(border), color(t.glass_highlight), radius),
                );
            }
            ButtonKind::DangerGhost => {
                let fill = blend(t.glass_solid, t.danger, 0.04 + 0.10 * h + 0.06 * p);
                self.surface(
                    rect,
                    &Style::ghost(
                        color(fill),
                        color(dim(t.danger, 0.35 + 0.35 * h)),
                        color(t.glass_highlight),
                        radius,
                    ),
                );
            }
        }
    }

    /// An icon-only button. `active` marks a toggle that is on.
    pub fn icon_button(&mut self, rect: Rect, icon: Icon, active: bool, enabled: bool) -> bool {
        self.icon_button_tinted(rect, icon, active, enabled, None)
    }

    /// An icon-only button whose hover takes `tint` (the trash button's
    /// red) instead of the neutral raised fill.
    pub fn icon_button_tinted(
        &mut self,
        rect: Rect,
        icon: Icon,
        active: bool,
        enabled: bool,
        tint: Option<Rgb>,
    ) -> bool {
        let t = self.theme;
        let h = self.hover("icon", rect, enabled);
        let p = self.press("icon-press", rect, enabled);
        let on = self.spring(
            motion::key("icon-on", rect),
            if active { 1.0 } else { 0.0 },
            half::SLIDE,
        );
        let hover = enabled && self.hovered(rect);
        let radius = self.z(9.0);
        if on > 0.01 {
            let _ = self
                .painter
                .fill_rounded(rect, radius, color(dim(t.accent.fade(0.18), on)));
            let (ring_rect, ring_radius) = inner_stroke(rect, radius, 1.0);
            let _ = self.painter.stroke_rounded(
                ring_rect,
                ring_radius,
                1.0,
                color(dim(t.ring.fade(0.45), on)),
            );
        }
        if h > 0.01 {
            let base = match tint {
                Some(tint) => tint.fade(0.14),
                None => t.raised.mix(t.text, 0.06),
            };
            let _ = self
                .painter
                .fill_rounded(rect, radius, color(dim(base, h * (1.0 - 0.5 * on))));
        }
        if p > 0.01 {
            let _ = self
                .painter
                .fill_rounded(rect, radius, color(dim(t.text.fade(0.08), p)));
        }
        let rest = blend(t.muted, t.accent_text, on);
        let lit = match tint {
            Some(tint) => tint,
            None => blend(t.text, t.accent_text, on),
        };
        let fg = blend(rest, lit, h);
        let fg = if enabled { fg } else { dim(fg, 0.58) };
        let side = self.z(16.0).min(rect.width).min(rect.height);
        let shrink = 1.0 - 0.06 * p;
        let side = side * shrink;
        self.icon(icon, centred_in(rect, side, side), fg);
        enabled && hover && self.clicked
    }

    pub fn divider_v(&mut self, x: f32, y: f32, height: f32) {
        let _ = paint::divider(
            &mut self.painter,
            Point::new(x, y),
            height,
            color(self.theme.glass_border),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Accent,
    Ghost,
    Danger,
    DangerGhost,
}

/// Draw one single-line field's text inside `rect` (already inset to
/// the text area): placeholder when empty, selection highlight, caret
/// at the field's caret (not always the end), and a horizontal shift
/// that keeps the caret visible when the text outgrows the field.
/// `composition` is IME text shown after the caret's text, underlined.
/// Returns nothing; the caller drew the field's surface and border.
#[allow(clippy::too_many_arguments)]
pub fn field_text(
    draw: &mut Draw,
    rect: Rect,
    text: &str,
    edit: crate::ui::core::FieldEdit,
    placeholder: &str,
    font: Font,
    focused: bool,
    caret_on: bool,
    composition: Option<(&str, usize)>,
) {
    let t = draw.theme;
    let composition = composition.filter(|(comp, _)| focused && !comp.is_empty());
    let (shown, caret_byte, comp_range, placeholder_shown) = match composition {
        Some((comp, cursor)) => {
            let at = edit.caret.min(text.len());
            let shown = format!("{}{comp}{}", &text[..at], &text[at..]);
            (
                shown,
                Some(at + crate::textedit::buffer::snap(comp, cursor)),
                Some((at, at + comp.len())),
                false,
            )
        }
        None if text.is_empty() => (placeholder.to_string(), None, None, true),
        None => (
            text.to_string(),
            Some(edit.caret.min(text.len())),
            None,
            false,
        ),
    };
    let Some(layout) = draw.text_layout(&shown, font) else {
        return;
    };
    let (text_w, text_h) = layout.size();
    let rtl = crate::sys::text::Direction::of(&shown) == crate::sys::text::Direction::RightToLeft;
    // Caret x in layout space, so the shift can keep it in view.
    let caret_layout_x = caret_byte.map(|caret| {
        let pos16 = crate::textedit::buffer::byte_to_utf16(&shown, caret) as u32;
        layout.caret(pos16).map_or(text_w, |c| c.x)
    });
    // The shift keeps the caret in view, mirrored for
    // right-to-left text (see `field_shift`); a placeholder shows
    // its start, at the reading edge.
    let x = if placeholder_shown && focused {
        crate::model::caret::placeholder_left(rect.left(), draw.zoom)
    } else if placeholder_shown {
        if rtl {
            rect.right() - text_w
        } else {
            rect.left()
        }
    } else {
        let caret_x = caret_layout_x.unwrap_or(if rtl { 0.0 } else { text_w });
        let shift = crate::model::caret::field_shift(text_w, rect.width, caret_x, rtl, draw.z(8.0));
        rect.left() - shift
    };
    let cap = draw
        .text
        .font_metrics(font)
        .map_or(font.size * 0.69, |m| m.cap_height);
    let baseline = rect.top() + rect.height / 2.0 + cap / 2.0;
    let layout_baseline = layout.lines().first().map_or(text_h * 0.8, |l| l.baseline);
    let y = crate::model::caret::baseline_aligned_top(baseline, layout_baseline);
    draw.painter.clip(rect);
    // Selection first, under the words. The highlight is one and a
    // half em tall, so it grows with the field's font instead of
    // staying at the 12-point field's 18.
    let mut selection_rects: Vec<Rect> = Vec::new();
    if focused && edit.has_selection() && composition.is_none() {
        let (start, end) = edit.selection();
        let start16 = crate::textedit::buffer::byte_to_utf16(&shown, start) as u32;
        let len16 = crate::textedit::buffer::byte_to_utf16(&shown, end) as u32 - start16;
        if let Ok(rects) = layout.rectangles(start16, len16) {
            let height = (font.size * 1.5).min(rect.height);
            for r in rects {
                let highlight = Rect::new(
                    x + r.left,
                    rect.top() + (rect.height - height) / 2.0,
                    (r.right - r.left).max(draw.z(2.0)),
                    height,
                );
                let _ = draw
                    .painter
                    .fill_rounded(highlight, font.size * 0.25, color(t.selection));
                selection_rects.push(highlight);
            }
        }
    }
    let rgb = if placeholder_shown { t.faint } else { t.text };
    if let Ok(brush) = draw.painter.brush(color(rgb)) {
        let context = draw.painter.context();
        layout.draw(context, x, y, &brush);
    }
    // The selected run again in the selection's own text colour,
    // clipped to the highlight: the plain text colour on the
    // selection fill fell under 4.5:1 in half the palettes, and
    // the pair is derived to clear it.
    if !selection_rects.is_empty() {
        if let Ok(brush) = draw.painter.brush(color(t.selection_text)) {
            for highlight in &selection_rects {
                draw.painter.clip(*highlight);
                let context = draw.painter.context();
                layout.draw(context, x, y, &brush);
                draw.painter.unclip();
            }
        }
    }
    if let Some((start, end)) = comp_range {
        let start16 = crate::textedit::buffer::byte_to_utf16(&shown, start) as u32;
        let len16 = crate::textedit::buffer::byte_to_utf16(&shown, end) as u32 - start16;
        if let Ok(rects) = layout.rectangles(start16, len16) {
            for r in rects {
                let _ = draw.painter.fill(
                    Rect::new(
                        x + r.left,
                        baseline + draw.z(2.0),
                        r.right - r.left,
                        draw.z(1.0),
                    ),
                    color(t.accent_text),
                );
            }
        }
    }
    if focused && caret_on {
        let boundary = match caret_layout_x {
            None => rect.left(),
            Some(cx) => x + cx,
        };
        let metrics = draw
            .text
            .font_metrics(font)
            .unwrap_or_else(|| crate::model::caret::FontMetrics::fallback(font.size));
        // Clamped inside the field: centred on a boundary at the
        // field's edge, half the bar would be clipped away.
        let bar = crate::model::caret::clamp_caret_bar(
            crate::model::caret::caret_bar(boundary, baseline, font.size, metrics, draw.zoom),
            rect.left(),
            rect.right(),
        );
        let _ = draw.painter.fill(
            Rect::new(bar.left, bar.top, bar.width, bar.height),
            color(t.accent_text),
        );
    }
    draw.painter.unclip();
}

/// The liquid-glass backdrop: the window colour with four soft radial glows,
/// static as in 1.1.0 (it never animates, so idle cost is zero).
pub fn aurora(draw: &mut Draw, rect: Rect) -> Result<()> {
    let t = draw.theme;
    draw.painter.clear(color(t.bg));
    let glows = [
        (0.18, 0.12, 608.0, t.aurora_a),
        (0.82, 0.18, 672.0, t.aurora_b),
        (0.72, 0.88, 544.0, t.aurora_a),
        (0.22, 0.85, 480.0, t.aurora_b),
    ];
    for (fx, fy, diameter, rgb) in glows {
        let d = draw.z(diameter);
        let cx = rect.left() + rect.width * fx;
        let cy = rect.top() + rect.height * fy;
        // Concentric fills whose alpha accumulates to a soft falloff.
        // 12 fills, each twice the alpha of the old 24: the same
        // composite glow for half the fill count (ui::core proves
        // the centre alpha matches).
        let steps = crate::ui::core::AURORA_STEPS;
        for i in (0..steps).rev() {
            let frac = (i as f32 + 1.0) / steps as f32;
            let r = d / 2.0 * 0.65 * frac;
            let c = color(rgb).fade(crate::ui::core::aurora_fill_alpha(i, steps));
            let _ = draw
                .painter
                .fill_rounded(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r, c);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::theme::BLACK;

    const ZOOMS: [f32; 4] = [0.9, 1.0, 1.25, 1.5];

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    // Segoe UI-like metrics: line box 1.33em, baseline 1.08em.
    // Cascadia Mono-like: line box 1.17em, baseline 0.93em.
    #[test]
    fn labels_in_different_faces_share_one_optical_centre() {
        for zoom in ZOOMS {
            let row = Rect::new(10.0, 20.0, 200.0, 32.0 * zoom);
            let sans_size = 12.0 * zoom;
            let sans_top = label_top(
                row.top(),
                row.height,
                1.33 * sans_size,
                1.08 * sans_size,
                sans_size,
            );
            let sans_centre = sans_top + cap_centre(1.33 * sans_size, 1.08 * sans_size, sans_size);
            let mono_size = 11.0 * zoom;
            let mono_top = label_top(
                row.top(),
                row.height,
                1.17 * mono_size,
                0.93 * mono_size,
                mono_size,
            );
            let mono_centre = mono_top + cap_centre(1.17 * mono_size, 0.93 * mono_size, mono_size);
            assert!(near(sans_centre, row.centre().y), "sans z{zoom}");
            assert!(near(mono_centre, row.centre().y), "mono z{zoom}");
            // The sans label no longer sits low by its leading: it is
            // drawn above where line-box centring put it.
            let box_top = row.top() + (row.height - 1.33 * sans_size) / 2.0;
            assert!(sans_top < box_top - 0.3 * zoom, "shift z{zoom}");
        }
    }

    #[test]
    fn cap_centre_shift_is_clamped_for_unusual_faces() {
        // A fallback face with a huge ascent cannot throw the label
        // more than 0.12em from the line-box centre.
        let centre = cap_centre(40.0, 39.0, 12.0);
        assert!(near(centre, 20.0 + 0.12 * 12.0));
        let centre = cap_centre(40.0, 1.0, 12.0);
        assert!(near(centre, 20.0 - 0.12 * 12.0));
    }

    #[test]
    fn centred_in_is_exact_at_every_zoom() {
        for zoom in ZOOMS {
            let outer = Rect::new(13.0, 7.0, 101.0 * zoom, 43.0 * zoom);
            let inner = centred_in(outer, 16.0 * zoom, 16.0 * zoom);
            assert!(near(inner.centre().x, outer.centre().x));
            assert!(near(inner.centre().y, outer.centre().y));
        }
    }

    #[test]
    fn icon_label_group_centres_as_one_and_never_pushes_the_icon_out() {
        for zoom in ZOOMS {
            let rect = Rect::new(0.0, 0.0, 80.0 * zoom, 30.0 * zoom);
            let (icon, label) = icon_label_group(rect, 14.0 * zoom, 6.0 * zoom, 24.0 * zoom);
            // Equal clear space either side of the group.
            assert!(near(
                icon.left() - rect.left(),
                rect.right() - label.left() - 24.0 * zoom
            ));
            assert!(near(label.left() - icon.right(), 6.0 * zoom));
            assert!(near(icon.centre().y, rect.centre().y));
            assert!(near(label.centre().y, rect.centre().y));
            // Too wide: icon stays at the left edge, label clips.
            let (icon, label) = icon_label_group(rect, 14.0 * zoom, 6.0 * zoom, 200.0 * zoom);
            assert!(near(icon.left(), rect.left()));
            assert!(near(label.right(), rect.right()));
        }
    }

    #[test]
    fn field_caret_never_overlaps_the_placeholder_at_any_zoom() {
        for zoom in ZOOMS {
            let text_left = 32.0 * zoom;
            let (placeholder_x, caret_x, caret_w) = field_caret(text_left, 0.0, zoom);
            assert!(near(caret_x, text_left));
            assert!(near(caret_w, CARET_W * zoom));
            // The same clear gap at every zoom, never an overlap.
            assert!(near(
                placeholder_x - (caret_x + caret_w),
                PLACEHOLDER_GAP * zoom
            ));
            // Typed: caret after the text with the same scaled gap,
            // and the placeholder origin is the typed origin.
            let typed_w = 50.0 * zoom;
            let (placeholder_x, caret_x, _) = field_caret(text_left, typed_w, zoom);
            assert!(near(placeholder_x, text_left));
            assert!(near(caret_x - (text_left + typed_w), TYPED_GAP * zoom));
        }
    }

    #[test]
    fn caret_rect_is_centred_and_clamped_inside_the_field() {
        for zoom in ZOOMS {
            let field = Rect::new(0.0, 0.0, 200.0 * zoom, 36.0 * zoom);
            let caret = caret_rect(field, 32.0 * zoom, CARET_W * zoom, 12.0 * zoom);
            assert!(near(caret.centre().y, field.centre().y));
            assert!(near(caret.height, 16.0 * zoom));
            // A caret past the end (long text) stays inside.
            let caret = caret_rect(field, 9999.0, CARET_W * zoom, 12.0 * zoom);
            assert!(near(caret.right(), field.right()));
        }
    }

    #[test]
    fn inner_stroke_lies_wholly_inside_its_rect() {
        for zoom in ZOOMS {
            let rect = Rect::new(5.0, 5.0, 100.0 * zoom, 38.0 * zoom);
            let radius = 12.0 * zoom;
            for width in [1.0, 1.5] {
                let (stroke, stroke_radius) = inner_stroke(rect, radius, width);
                assert!(near(stroke.left() - width / 2.0, rect.left()));
                assert!(near(stroke.right() + width / 2.0, rect.right()));
                assert!(near(stroke_radius, radius - width / 2.0));
            }
        }
    }

    #[test]
    fn scaled_style_scales_radius_and_shadows_with_zoom() {
        let style = Style::panel(color(BLACK), color(BLACK), color(BLACK), color(BLACK));
        for zoom in ZOOMS {
            let scaled = scaled_style(&style, zoom);
            assert!(near(scaled.radius, style.radius * zoom));
            for (a, b) in scaled.shadows.iter().zip(&style.shadows) {
                assert!(near(a.dy, b.dy * zoom));
                assert!(near(a.blur, b.blur * zoom));
            }
        }
        assert!(near(scaled_style(&style, 1.0).radius, style.radius));
    }

    #[test]
    fn logo_rect_snaps_to_pixels_and_stays_centred() {
        for zoom in ZOOMS {
            for pixel in [1.0, 1.25, 1.5, 2.0] {
                let rect = Rect::new(14.0 * zoom, 10.0 * zoom, 24.0 * zoom, 24.0 * zoom);
                let (drawn, side_px) = logo_rect(rect, pixel);
                assert!(near(drawn.width * pixel, side_px as f32));
                assert!(near(drawn.centre().x, rect.centre().x));
                assert!(near(drawn.centre().y, rect.centre().y));
                assert!(near(drawn.width, drawn.height));
            }
        }
    }
}
