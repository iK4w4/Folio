//! The surfaces of Folio's stylesheet, as recipes: a panel, a note card, the
//! accent button, a chip, a menu. Each recipe is the stylesheet's list of
//! effects in order — shadows first, then the fill, the border, a light line
//! inside the top edge and a dark one inside the bottom.
//!
//! Colours are arguments here. The palette that derives them from the seventeen
//! colours and a mode belongs to the theme layer; this module only knows how
//! a surface is built once its colours are known.

use windows::core::Result;

use crate::sys::draw::{Color, Painter};
use crate::ui::geom::{Point, Rect, hairline_centre};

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
    /// This style at app `zoom`: radius and every shadow length scale,
    /// so a panel's corners and shadow grow with the panel. The border
    /// and inner lines stay one point — they are hairlines, not layout.
    ///
    /// The recipes below are written at zoom 1 (radius 18, shadow
    /// `0 12 40`); a caller that draws at another zoom must scale the
    /// style, exactly as it scales the rectangle. (Accent/ghost take
    /// their radius from the caller, who already scales it — scaling
    /// those styles again would double-count the radius.)
    pub fn scaled(mut self, zoom: f32) -> Style {
        let zoom = zoom.max(0.0);
        // A pill stays a pill: 999 scaled is still clamped by the
        // painter to half the short side.
        self.radius *= zoom;
        for shadow in &mut self.shadows {
            shadow.dx *= zoom;
            shadow.dy *= zoom;
            shadow.blur *= zoom;
            shadow.spread *= zoom;
        }
        self
    }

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
    /// two close shadows (the accent-tinted one and a black 10%): the
    /// shadow hugs the panel instead of pooling far below it.
    pub fn panel(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shade: Some(Color::BLACK.fade(0.08)),
            shadows: vec![
                Shadow::down(shadow, 6.0, 20.0),
                Shadow::down(Color::BLACK.fade(0.10), 1.0, 4.0),
            ],
            ..Style::base(Fill::Solid(fill), 18.0)
        }
    }

    /// A note card at rest: solid glass, radius 12, a real border,
    /// light top line, and a black 5% shadow (`0 1 4`) just under
    /// it. The border is not optional: the card fill and the panel
    /// behind it are the same glass, so without it the card's edge
    /// disappears.
    pub fn card(fill: Color, border: Color, highlight: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![Shadow::down(Color::BLACK.fade(0.05), 1.0, 4.0)],
            ..Style::base(Fill::Solid(fill), 12.0)
        }
    }

    /// A note card under the pointer or chosen: the caller lifts it by 2 px,
    /// mixes the border from the accent, and the shadow deepens.
    pub fn card_raised(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            // Short and soft: a raised card must not throw a dark band
            // onto the card below it.
            shadows: vec![
                Shadow::down(shadow, 2.0, 8.0),
                Shadow::down(Color::BLACK.fade(0.06), 1.0, 4.0),
            ],
            ..Style::base(Fill::Solid(fill), 12.0)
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

    /// A menu: strong glass, radius 14, and two close shadows. The
    /// offset stays small so the shadow reads as attached to the
    /// menu, not as a detached glow pooling below it.
    pub fn menu(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 6.0, 18.0),
                Shadow::down(Color::BLACK.fade(0.18), 2.0, 6.0),
            ],
            ..Style::base(Fill::Solid(fill), 14.0)
        }
    }

    /// A dialog: strong glass, radius 18, shadows a step deeper
    /// than a panel's but still attached to the card.
    pub fn dialog(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 8.0, 24.0),
                Shadow::down(Color::BLACK.fade(0.14), 2.0, 8.0),
            ],
            ..Style::base(Fill::Solid(fill), 18.0)
        }
    }

    /// The view-switch pill and other small glass tiles: glass fill, border,
    /// light top line, shadow 0 4 14 plus black 10%.
    pub fn pill(fill: Color, border: Color, highlight: Color, shadow: Color) -> Style {
        Style {
            border: Some(border),
            highlight: Some(highlight),
            shadows: vec![
                Shadow::down(shadow, 4.0, 14.0),
                Shadow::down(Color::BLACK.fade(0.10), 1.0, 4.0),
            ],
            ..Style::base(Fill::Solid(fill), 999.0)
        }
    }
}

/// The centreline of a surface's one-point border: inset half a point
/// so the stroke spans exactly `[rect edge, rect edge + 1]`, with the
/// corner radius shrunk by the same half point so the border's outer
/// corner is concentric with the fill's. A radius under half a point
/// (a square surface) stays square instead of going negative.
fn border_geometry(rect: Rect, radius: f32) -> (Rect, f32) {
    (rect.inset(0.5), (radius - 0.5).max(0.0))
}

/// The centreline and clip row of an inner edge line (the highlight
/// inside the top, the shade inside the bottom). CSS `inset 0 1px 0`
/// sits inside the border, in the row below it — stroking the border
/// geometry itself, clipped to the top row, paints over the border:
/// in light mode the highlight is white at 75% and the top border
/// vanished while the other three sides stayed. So a bordered
/// surface's line moves one point in, clear of the border's row. A
/// borderless surface keeps the line on its edge, where it is the
/// only top line there is.
fn inner_line_geometry(rect: Rect, radius: f32, bordered: bool, top: bool) -> (Rect, f32, Rect) {
    let inset = if bordered { 1.5 } else { 0.5 };
    let line_rect = rect.inset(inset);
    let line_radius = (radius - inset).max(0.0);
    let row_h = rect.height.min(1.0);
    let row_y = if top {
        rect.top() + if bordered { 1.0 } else { 0.0 }
    } else {
        rect.bottom() - row_h - if bordered { 1.0 } else { 0.0 }
    };
    let clip = Rect::new(rect.x, row_y, rect.width, row_h);
    (line_rect, line_radius, clip)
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
    let (border_rect, border_radius) = border_geometry(rect, style.radius);
    if let Some(border) = style.border {
        painter.stroke_rounded(border_rect, border_radius, 1.0, border)?;
    }
    if let Some(highlight) = style.highlight {
        // The stroke follows the corners; the clip keeps only the part
        // that lies in the line's row, which is what an inset line is.
        let (line_rect, line_radius, clip) =
            inner_line_geometry(rect, style.radius, style.border.is_some(), true);
        painter.clip(clip);
        let stroked = painter.stroke_rounded(line_rect, line_radius, 1.0, highlight);
        painter.unclip();
        stroked?;
    }
    if let Some(shade) = style.shade {
        let (line_rect, line_radius, clip) =
            inner_line_geometry(rect, style.radius, style.border.is_some(), false);
        painter.clip(clip);
        let stroked = painter.stroke_rounded(line_rect, line_radius, 1.0, shade);
        painter.unclip();
        stroked?;
    }
    Ok(())
}

/// A divider: a hairline `height` tall. The line is centred on the
/// nearest device pixel (from the transform in force: points to screen
/// pixels), so it fills one pixel column instead of smearing half
/// strength across two — separators sit at fractional x whenever the
/// groups beside them were solved from fractional widths. Under a
/// translated transform (an opening animation) the caller's x is used
/// as-is; snapping there would fight the animation.
pub fn divider(painter: &mut Painter, at: Point, height: f32, color: Color) -> Result<()> {
    let transform = painter.transform();
    let x = if transform.m31 == 0.0 && transform.m32 == 0.0 {
        hairline_centre(at.x, transform.m11)
    } else {
        at.x
    };
    let at = Point::new(x, at.y);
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
    let radius = radius.max(0.0);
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
    // The shadow reaches three standard deviations out. Each fill's
    // alpha is solved to hit the Gaussian target at its distance, so
    // wider bands keep the same alpha curve: 12 layers (was 24) halve
    // the fill count with no visible banding at shadow alphas.
    let reach = 3.0 * sigma;
    let steps = crate::ui::core::shadow_steps(reach);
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
        assert_eq!(style.shadows[1].dy, 1.0);
        assert!(style.shade.is_some());
        assert!(style.border.is_some() && style.highlight.is_some());
    }

    #[test]
    fn a_scaled_style_grows_radius_and_shadows_with_zoom() {
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let style = Style::panel(
                Color::rgb(30, 58, 46),
                Color::rgb(199, 203, 184).fade(0.16),
                Color::rgb(199, 203, 184).fade(0.10),
                Color::rgb(107, 127, 103).fade(0.25),
            )
            .scaled(zoom);
            assert!((style.radius - 18.0 * zoom).abs() < 0.001, "z{zoom}");
            assert!((style.shadows[0].dy - 6.0 * zoom).abs() < 0.001);
            assert!((style.shadows[0].blur - 20.0 * zoom).abs() < 0.001);
            assert!((style.shadows[1].dy - 1.0 * zoom).abs() < 0.001);
            assert!((style.shadows[1].blur - 4.0 * zoom).abs() < 0.001);
        }
        // Zoom 1 is the recipe as written.
        let style = Style::menu(
            Color::rgb(30, 58, 46),
            Color::rgb(199, 203, 184),
            Color::rgb(199, 203, 184),
            Color::rgb(107, 127, 103),
        )
        .scaled(1.0);
        assert_eq!(style.radius, 14.0);
        assert_eq!(style.shadows[0].dy, 6.0);
    }

    #[test]
    fn border_centreline_is_concentric_with_the_fill() {
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let rect = Rect::new(10.0 * zoom, 20.0 * zoom, 200.0 * zoom, 100.0 * zoom);
            let radius = 18.0 * zoom;
            let (border, border_radius) = border_geometry(rect, radius);
            // Stroke spans [edge, edge + 1] on every side.
            assert_eq!(border.left() - 0.5, rect.left());
            assert_eq!(border.right() + 0.5, rect.right());
            assert_eq!(border.top() - 0.5, rect.top());
            assert_eq!(border.bottom() + 0.5, rect.bottom());
            // Outer corner arc centre matches the fill's.
            assert_eq!(
                border.left() + border_radius,
                rect.left() + radius,
                "z{zoom}"
            );
            assert_eq!(border.top() + border_radius, rect.top() + radius);
        }
        // Square and pill surfaces stay sane.
        assert_eq!(border_geometry(Rect::new(0.0, 0.0, 40.0, 20.0), 0.0).1, 0.0);
        assert_eq!(
            border_geometry(Rect::new(0.0, 0.0, 40.0, 20.0), 999.0).1,
            998.5
        );
    }

    #[test]
    fn inner_lines_never_paint_over_the_border() {
        // Regression: the highlight stroked the border geometry clipped
        // to the top row, so light mode's white 75% highlight erased
        // the top border of every button and card.
        for zoom in [0.9, 1.0, 1.25, 1.5] {
            let rect = Rect::new(10.0 * zoom, 20.0 * zoom, 200.0 * zoom, 100.0 * zoom);
            let radius = 14.0 * zoom;
            // Bordered: highlight row is [top + 1, top + 2], shade row
            // [bottom - 2, bottom - 1] — disjoint from the border rows
            // [top, top + 1] and [bottom - 1, bottom].
            let (line, line_radius, clip) = inner_line_geometry(rect, radius, true, true);
            assert_eq!(clip.top(), rect.top() + 1.0, "z{zoom}");
            assert_eq!(clip.bottom(), rect.top() + 2.0);
            // Stroke spans exactly the clip row.
            assert_eq!(line.top() - 0.5, clip.top());
            assert_eq!(line.top() + 0.5, clip.bottom());
            assert_eq!(line_radius, radius - 1.5);
            let (line, _, clip) = inner_line_geometry(rect, radius, true, false);
            assert_eq!(clip.bottom(), rect.bottom() - 1.0);
            assert_eq!(clip.top(), rect.bottom() - 2.0);
            assert_eq!(line.bottom() + 0.5, clip.bottom());
            assert_eq!(line.bottom() - 0.5, clip.top());
            // Borderless: the line stays on the edge itself.
            let (line, _, clip) = inner_line_geometry(rect, radius, false, true);
            assert_eq!(clip.top(), rect.top());
            assert_eq!(line.top() - 0.5, rect.top());
        }
    }

    #[test]
    fn popup_shadows_stay_attached_to_their_surface() {
        // Regression: the menu shadow was offset 20 points with a
        // 56-point blur, so it pooled far below the menu as a
        // detached glow. Every floating recipe keeps its shadow
        // close: small offset, modest blur, at every zoom.
        let fill = Color::rgb(30, 58, 46);
        let border = Color::rgb(199, 203, 184);
        let highlight = Color::rgb(199, 203, 184).fade(0.10);
        let shadow = Color::rgb(107, 127, 103).fade(0.25);
        let recipes = [
            Style::panel(fill, border, highlight, shadow),
            Style::menu(fill, border, highlight, shadow),
            Style::dialog(fill, border, highlight, shadow),
            Style::pill(fill, border, highlight, shadow),
            Style::card_raised(fill, border, highlight, shadow),
        ];
        for style in &recipes {
            assert!(!style.shadows.is_empty());
            for shadow in &style.shadows {
                assert!(shadow.dy <= 8.0, "shadow offset {} detached", shadow.dy);
                assert!(shadow.blur <= 24.0, "shadow blur {} detached", shadow.blur);
                // Reach below the surface: offset plus three sigma.
                assert!(shadow.dy + 1.5 * shadow.blur <= 44.0);
            }
        }
    }

    #[test]
    fn a_resting_card_has_a_border() {
        // Regression: resting note cards were borderless and their
        // fill matched the panel behind them, so the card edge
        // disappeared until hover or selection.
        let style = Style::card(
            Color::rgb(30, 58, 46),
            Color::rgb(120, 140, 120),
            Color::rgb(199, 203, 184).fade(0.10),
        );
        assert!(style.border.is_some());
        assert_eq!(style.radius, 12.0);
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
