//! Drawing helpers for the screens: colours from the theme, text with a
//! layout cache, the aurora backdrop, and the small controls every screen
//! shares. Coordinates are points at the current zoom; the caller sets the
//! transform for the screen's density.

use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;

use crate::app::motion::{self, Motion, half};
use crate::model::theme::{BLACK, Rgb, Theme, WHITE};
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
        };
        if !self.layouts.contains_key(&key) {
            let direction = Direction::of(text);
            let layout = self.text.layout(text, font, width, wrap, direction).ok()?;
            self.layouts.insert(key.clone(), Rc::new(layout));
        }
        self.layouts.get(&key).cloned()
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
    pub fn logo(&mut self, rect: Rect) {
        let k = self.pixel.max(0.01);
        let side = (rect.width * k).round() as u32;
        let chosen = self
            .logos
            .iter()
            .find(|(s, _)| *s == side)
            .or_else(|| self.logos.iter().max_by_key(|(s, _)| *s));
        let Some((have, bitmap)) = chosen else {
            return;
        };
        let x = (rect.left() * k).round() / k;
        let y = (rect.top() * k).round() / k;
        let w = side as f32 / k;
        let dest = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + w,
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
    }

    /// Draw one line, clipped to `rect`, vertically centred in it.
    /// Returns the width drawn.
    pub fn label(&mut self, rect: Rect, text: &str, font: Font, rgb: Rgb) -> f32 {
        let width = rect.width;
        let Some(layout) = self.layout(text, font, 0.0, Wrap::Off) else {
            return 0.0;
        };
        let (w, h) = layout.size();
        let rtl = Direction::of(text) == Direction::RightToLeft;
        let x = if rtl {
            rect.right() - w.min(width)
        } else {
            rect.left()
        };
        let y = rect.top() + (rect.height - h) / 2.0;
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

    pub fn icon(&mut self, icon: Icon, rect: Rect, rgb: Rgb) {
        let _ = self.icons.draw(&mut self.painter, icon, rect, color(rgb));
    }

    pub fn surface(&mut self, rect: Rect, style: &Style) {
        let _ = paint::surface(&mut self.painter, rect, style);
    }

    pub fn panel(&mut self, rect: Rect) {
        let t = self.theme;
        self.surface(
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
        let label_rect = Rect::new(
            rect.left() + (rect.width - w) / 2.0,
            rect.top() + p * self.z(0.5),
            w,
            rect.height,
        );
        self.label(label_rect, text, font, fg);
        enabled && hover && self.clicked
    }

    /// The body of a button of `kind`, at hover `h` and press `p` (both
    /// 0..=1). Shared by every button-shaped control so they all answer
    /// the pointer the same way.
    pub fn button_surface(&mut self, rect: Rect, kind: ButtonKind, h: f32, p: f32, enabled: bool) {
        let t = self.theme;
        let radius = self.z(10.0);
        match kind {
            ButtonKind::Accent => {
                // Brighter under the pointer, a touch darker when pressed;
                // the glow under it grows with the hover.
                let lift = 0.10 * h * (1.0 - p);
                let from = blend(blend(t.accent, WHITE, lift), BLACK, 0.10 * p);
                let to = blend(blend(t.accent2, WHITE, lift), BLACK, 0.10 * p);
                let mut style = Style::accent(
                    color(from),
                    color(to),
                    color(blend(t.accent, WHITE, 0.25).fade(0.55)),
                    color(dim(t.accent, 0.20 + 0.25 * h)),
                    radius,
                );
                if let Some(shadow) = style.shadows.first_mut() {
                    shadow.dy = self.z(2.0 + 3.0 * h * (1.0 - p));
                    shadow.blur = self.z(8.0 + 10.0 * h);
                }
                if !enabled {
                    style.shadows.clear();
                }
                self.surface(rect, &style);
            }
            ButtonKind::Danger => {
                let fill = blend(blend(t.danger, WHITE, 0.08 * h), BLACK, 0.12 * p);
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
            let _ = self.painter.stroke_rounded(
                rect.inset(0.5),
                radius,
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
        let fg = if enabled { fg } else { dim(fg, 0.40) };
        let side = self.z(16.0).min(rect.width).min(rect.height);
        let shrink = 1.0 - 0.06 * p;
        let side = side * shrink;
        let icon_rect = Rect::new(
            rect.left() + (rect.width - side) / 2.0,
            rect.top() + (rect.height - side) / 2.0,
            side,
            side,
        );
        self.icon(icon, icon_rect, fg);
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
        let steps = 24;
        for i in (0..steps).rev() {
            let frac = (i as f32 + 1.0) / steps as f32;
            let r = d / 2.0 * 0.65 * frac;
            let alpha = (1.0 - frac) * (1.0 - frac);
            let c = color(rgb).fade(alpha / steps as f32 * 2.2);
            let _ = draw
                .painter
                .fill_rounded(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r, c);
        }
    }
    Ok(())
}
