//! The surfaces of Folio's stylesheet, as recipes: a panel, a note card, the
//! accent button, a chip, a menu. Each recipe is the stylesheet's list of
//! effects in order — shadows first, then the fill, the border, a light line
//! inside the top edge and a dark one inside the bottom.
//!
//! Colours are arguments here. The palette that derives them from the sixteen
//! colours and a mode belongs to the theme layer; this module only knows how
//! a surface is built once its colours are known.

use windows::core::Result;

use crate::sys::draw::{Color, Painter};
use crate::ui::geom::{Point, Rect};

/// A CSS `box-shadow`: the surface's silhouette, moved, blurred and grown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Color,
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
}

impl Shadow {
    pub const fn new(color: Color, dx: f32, dy: f32, blur: f32, spread: f32) -> Shadow {
        Shadow {
            color,
            dx,
            dy,
            blur,
            spread,
        }
    }

    /// A shadow straight below, as CSS writes `0 <dy> <blur>`.
    pub const fn down(color: Color, dy: f32, blur: f32) -> Shadow {
        Shadow::new(color, 0.0, dy, blur, 0.0)
    }
}

/// How the inside of a surface is filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Solid(Color),
    /// A 135° gradient: top-left to bottom-right, like the accent button.
    Gradient(Color, Color),
}

/// One surface, described the way the stylesheet describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub fill: Fill,
    pub radius: f32,
    pub border: Option<Color>,
    /// The 1 px lighter line inside the top edge (CSS `inset 0 1px 0`).
    pub highlight: Option<Color>,
    /// The 1 px darker line inside the bottom edge.
    pub shade: Option<Color>,
    pub shadows: Vec<Shadow>,
}

impl Style {
    fn base(fill: Fill, radius: f32) -> Style {
        Style {
            fill,
            radius,
            border: None,
            highlight: None,
            shade: None,
            shadows: Vec::new(),
        }
    }

    /// A panel: sidebar box, editor header, the editor and preview panes, the
    /// find bar. Solid glass, radius 18, border, light top, dark bottom, and
    /// the two shadows (the accent-tinted one and a black 12%).
    pub fn panel(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shade: Some(Color::BLACK.fade(0.08)),
            shadows: vec![
                Shadow::down(shadow, 12.0, 40.0),
                Shadow::down(Color::BLACK.fade(0.12), 2.0, 8.0),
            ],
            ..Style::base(Fill::Solid(fill), 18.0)
        }
    }

    /// A note card at rest: solid glass, radius 14, light top line, and a
    /// black 10% shadow just under it.
    pub fn card(fill: Color, highlight: Color) -> Style {
        Style {
            highlight: Some(highlight),
            shadows: vec![Shadow::down(Color::BLACK.fade(0.10), 2.0, 10.0)],
            ..Style::base(Fill::Solid(fill), 14.0)
        }
    }

    /// A note card under the pointer or chosen: the caller lifts it by 2 px,
    /// mixes the border from the accent, and the shadow deepens.
    pub fn card_raised(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 10.0, 28.0),
                Shadow::down(Color::BLACK.fade(0.14), 2.0, 8.0),
            ],
            ..Style::base(Fill::Solid(fill), 14.0)
        }
    }

    /// The accent button: the 135° gradient, a border 70% into the accent,
    /// a white 18% top line, shadow 0 4 18. Radii are 8, 12 and 16 by size.
    pub fn accent(from: Color, to: Color, border: Color, shadow: Color, radius: f32) -> Style {
        Style {
            border: Some(border),
            highlight: Some(Color::WHITE.fade(0.18)),
            shadows: vec![Shadow::down(shadow, 4.0, 18.0)],
            ..Style::base(Fill::Gradient(from, to), radius)
        }
    }

    /// A ghost button: solid glass fill, text colour, glass border, light top
    /// line. No shadow.
    pub fn ghost(fill: Color, border: Color, highlight: Color, radius: f32) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            ..Style::base(Fill::Solid(fill), radius)
        }
    }

    /// A chip: a pill of solid glass with a glass border; no shadow, no
    /// light line, 11 px text inside.
    pub fn chip(fill: Color, border: Color) -> Style {
        Style {
            border: Some(border),
            ..Style::base(Fill::Solid(fill), 999.0)
        }
    }

    /// A setting row or control card: raised fill, strong 1 px border, light
    /// top line, shadow 0 1 3 black 5%.
    pub fn setting_row(fill: Color, border: Color, highlight: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![Shadow::down(Color::BLACK.fade(0.05), 1.0, 3.0)],
            ..Style::base(Fill::Solid(fill), 14.0)
        }
    }

    /// A menu: strong glass, radius 14, and the two deep shadows.
    pub fn menu(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 20.0, 56.0),
                Shadow::down(Color::BLACK.fade(0.22), 6.0, 20.0),
            ],
            ..Style::base(Fill::Solid(fill), 14.0)
        }
    }

    /// A dialog: strong glass, radius 18, deeper shadows than a panel.
    pub fn dialog(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 16.0, 48.0),
                Shadow::down(Color::BLACK.fade(0.16), 4.0, 16.0),
            ],
            ..Style::base(Fill::Solid(fill), 18.0)
        }
    }

    /// The view-switch pill and other small glass tiles: glass fill, border,
    /// light top line, shadow 0 8 32 plus black 12%.
    pub fn pill(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 8.0, 32.0),
                Shadow::down(Color::BLACK.fade(0.12), 2.0, 8.0),
            ],
            ..Style::base(Fill::Solid(fill), 999.0)
        }
    }
}

/// Draw one surface: its shadows, fill, border and inner lines.
pub fn surface(painter: &mut Painter, rect: Rect, style: &Style) -> Result<()> {
    if rect.is_empty() {
        return Ok(());
    }
    for shadow in &style.shadows {
        shadow_of(painter, rect, style.radius, *shadow)?;
    }
    match style.fill {
        Fill::Solid(color) => painter.fill_rounded(rect, style.radius, color)?,
        Fill::Gradient(from, to) => painter.fill_gradient_135(rect, style.radius, from, to)?,
    }
    if let Some(border) = style.border {
        painter.stroke_rounded(rect.inset(0.5), style.radius - 0.5, 1.0, border)?;
    }
    if let Some(highlight) = style.highlight {
        // The stroke follows the corners; the clip keeps only the part that
        // lies in the top pixel row, which is what an inset line is.
        painter.clip(Rect::new(rect.x, rect.y, rect.width, 1.0));
        painter.stroke_rounded(rect.inset(0.5), style.radius - 0.5, 1.0, highlight)?;
        painter.unclip();
    }
    if let Some(shade) = style.shade {
        painter.clip(Rect::new(rect.x, rect.bottom() - 1.0, rect.width, 1.0));
        painter.stroke_rounded(rect.inset(0.5), style.radius - 0.5, 1.0, shade)?;
        painter.unclip();
    }
    Ok(())
}

/// A keyboard focus ring: 2 px, two pixels outside the surface.
pub fn focus_ring(painter: &mut Painter, rect: Rect, radius: f32, color: Color) -> Result<()> {
    painter.stroke_rounded(rect.inflate(3.0), radius + 3.0, 2.0, color)
}

/// A divider: a hairline `height` tall.
pub fn divider(painter: &mut Painter, at: Point, height: f32, color: Color) -> Result<()> {
    painter.line(at, at.offset(0.0, height), 1.0, color)
}

/// A scrollbar thumb: the pill inside its track.
pub fn thumb(painter: &mut Painter, rect: Rect, color: Color) -> Result<()> {
    let radius = rect.width.min(rect.height) / 2.0;
    painter.fill_rounded(rect, radius, color)
}

/// A shadow, drawn as nested fills whose alphas add up to the Gaussian a
/// real blur would leave. This is an approximation until the blur effect
/// can blur a shape; it keeps every edge inside the CPU path, so a
/// machine whose effects are unavailable still gets soft shadows.
fn shadow_of(painter: &mut Painter, rect: Rect, radius: f32, shadow: Shadow) -> Result<()> {
    let alpha = f32::from(shadow.color.a) / 255.0;
    if alpha <= 0.0 {
        return Ok(());
    }
    let rect = rect.offset(shadow.dx, shadow.dy);
    let sigma = shadow.blur / 2.0;
    if sigma < 0.5 {
        let grown = rect.inflate(shadow.spread);
        return painter.fill_rounded(grown, radius + shadow.spread, shadow.color);
    }
    // The shadow reaches three standard deviations out, in roughly 1 px
    // steps; more than 24 layers gains nothing at 8 bits of alpha.
    let reach = 3.0 * sigma;
    let steps = (reach.ceil() as usize).clamp(1, 24);
    let step = reach / steps as f32;
    // Fill from the outside in; each new fill covers the middle of the one
    // before, so the visible alpha at a distance is the composite of the
    // layers whose edge is still outside it.
    let mut inside = 0.0f32;
    for layer in 0..steps {
        let distance = reach - layer as f32 * step;
        let target = alpha * 0.5 * erfc(distance / (sigma * std::f32::consts::SQRT_2));
        let added = ((target - inside) / (1.0 - inside)).clamp(0.0, 1.0);
        inside = inside + (1.0 - inside) * added;
        if added <= 0.0 {
            continue;
        }
        let grown = rect.inflate(shadow.spread + distance);
        painter.fill_rounded(
            grown,
            radius + shadow.spread + distance,
            shadow.color.fade(added),
        )?;
    }
    Ok(())
}

/// The complementary error function, to 1.5e-7 (Abramowitz & Stegun 7.1.26).
fn erfc(x: f32) -> f32 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_7 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let value = poly * (-z * z).exp();
    if x >= 0.0 { value } else { 2.0 - value }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erfc_has_the_values_a_blur_needs() {
        assert!((erfc(0.0) - 1.0).abs() < 1e-6);
        assert!(erfc(3.0) > 0.0 && erfc(3.0) < 0.001);
        assert!(erfc(-3.0) > 1.999 && erfc(-3.0) <= 2.0);
    }

    #[test]
    fn a_panel_has_the_stylesheets_two_shadows_and_a_shade() {
        let style = Style::panel(
            Color::rgb(30, 58, 46),
            Color::rgb(199, 203, 184).fade(0.16),
            Color::rgb(199, 203, 184).fade(0.10),
            Color::rgb(107, 127, 103).fade(0.25),
        );
        assert_eq!(style.radius, 18.0);
        assert_eq!(style.shadows.len(), 2);
        assert_eq!(style.shadows[1].dy, 2.0);
        assert!(style.shade.is_some());
        assert!(style.border.is_some() && style.highlight.is_some());
    }

    #[test]
    fn a_chip_is_a_pill_with_no_shadow() {
        let style = Style::chip(Color::rgb(30, 58, 46), Color::rgb(199, 203, 184).fade(0.16));
        assert_eq!(style.radius, 999.0);
        assert!(style.shadows.is_empty());
        assert!(style.border.is_some());
        assert!(style.highlight.is_none());
    }
}
