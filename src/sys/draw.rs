//! The shapes Folio is drawn with: colours the way CSS writes them, solid
//! and gradient fills, rounded corners, lines and clips. Everything is a
//! thin wrapper over the Direct2D context in [`crate::sys::gfx`], so the
//! recipes in [`crate::ui::paint`] can be read as the stylesheet they came
//! from.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, ID2D1DeviceContext4, ID2D1GradientStopCollection, ID2D1Layer,
    ID2D1LinearGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use crate::ui::geom::{Point, Rect};

/// A colour as CSS writes it: red, green, blue and alpha, each 0-255, with
/// alpha stored straight (not premultiplied).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);
    pub const BLACK: Color = Color::rgba(0, 0, 0, 255);
    pub const WHITE: Color = Color::rgba(255, 255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color { r, g, b, a }
    }

    /// The same colour with its alpha set to `fraction` of full (0.0-1.0).
    /// Alphas in the stylesheet are percentages, so this is how they arrive.
    pub fn fade(self, fraction: f32) -> Color {
        Color {
            a: (fraction.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }

    /// `t` of the way from this colour to `other` (0.0-1.0), channel by
    /// channel in sRGB — the `mix` of the stylesheet. `mixHex` rounds the
    /// same way, so a mix built here compares equal to 1.1.0's tokens.
    pub fn mix(self, other: Color, t: f32) -> Color {
        let t64 = f64::from(t.clamp(0.0, 1.0));
        let channel = |a: u8, b: u8| {
            (f64::from(a) + (f64::from(b) - f64::from(a)) * t64)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Color {
            r: channel(self.r, other.r),
            g: channel(self.g, other.g),
            b: channel(self.b, other.b),
            a: channel(self.a, other.a),
        }
    }

    fn direct(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: f32::from(self.r) / 255.0,
            g: f32::from(self.g) / 255.0,
            b: f32::from(self.b) / 255.0,
            a: f32::from(self.a) / 255.0,
        }
    }
}

/// Draws one frame's shapes. Brushes belong to the target they are made for,
/// so a painter lives for one frame (or one picture), and keeps the brushes
/// it has already made by colour.
pub struct Painter<'a> {
    context: &'a ID2D1DeviceContext4,
    solid: HashMap<Color, ID2D1SolidColorBrush>,
    gradients: HashMap<(Color, Color), ID2D1LinearGradientBrush>,
}

impl<'a> Painter<'a> {
    pub fn new(context: &'a ID2D1DeviceContext4) -> Painter<'a> {
        // Shapes get their own pixels; text is left to the text stack.
        unsafe { context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        Painter {
            context,
            solid: HashMap::new(),
            gradients: HashMap::new(),
        }
    }

    /// The context this painter draws with, for text and pictures.
    pub fn context(&self) -> &'a ID2D1DeviceContext4 {
        self.context
    }

    pub fn clear(&self, color: Color) {
        let color = color.direct();
        unsafe { self.context.Clear(Some(&color)) };
    }

    /// A brush of `color`, made once per painter.
    pub fn brush(&mut self, color: Color) -> Result<ID2D1SolidColorBrush> {
        if let Some(brush) = self.solid.get(&color) {
            return Ok(brush.clone());
        }
        let brush = unsafe { self.context.CreateSolidColorBrush(&color.direct(), None) }?;
        self.solid.insert(color, brush.clone());
        Ok(brush)
    }

    /// A straight-sided rectangle.
    pub fn fill(&mut self, rect: Rect, color: Color) -> Result<()> {
        let brush = self.brush(color)?;
        let rect = direct_rect(rect);
        unsafe { self.context.FillRectangle(&rect, &brush) };
        Ok(())
    }

    /// A rectangle with rounded corners; the radius never exceeds half of a
    /// side, as CSS clamps it.
    pub fn fill_rounded(&mut self, rect: Rect, radius: f32, color: Color) -> Result<()> {
        let brush = self.brush(color)?;
        let rect = rounded(rect, radius);
        unsafe { self.context.FillRoundedRectangle(&rect, &brush) };
        Ok(())
    }

    /// The outline of a rounded rectangle, centred on its edge.
    pub fn stroke_rounded(
        &mut self,
        rect: Rect,
        radius: f32,
        width: f32,
        color: Color,
    ) -> Result<()> {
        let brush = self.brush(color)?;
        let rect = rounded(rect, radius);
        unsafe {
            self.context
                .DrawRoundedRectangle(&rect, &brush, width, None::<&ID2D1StrokeStyle>)
        };
        Ok(())
    }

    /// The 135° gradient of the accent button: from the top-left corner
    /// towards the bottom-right, across the whole rectangle.
    pub fn fill_gradient_135(
        &mut self,
        rect: Rect,
        radius: f32,
        from: Color,
        to: Color,
    ) -> Result<()> {
        let brush = self.gradient(from, to)?;
        let (start, end) = diagonal_135(rect);
        unsafe {
            brush.SetStartPoint(start);
            brush.SetEndPoint(end);
        }
        let rect = rounded(rect, radius);
        unsafe { self.context.FillRoundedRectangle(&rect, &brush) };
        Ok(())
    }

    pub fn line(&mut self, from: Point, to: Point, width: f32, color: Color) -> Result<()> {
        let brush = self.brush(color)?;
        let (from, to) = (
            Vector2 {
                x: from.x,
                y: from.y,
            },
            Vector2 { x: to.x, y: to.y },
        );
        unsafe {
            self.context
                .DrawLine(from, to, &brush, width, None::<&ID2D1StrokeStyle>)
        };
        Ok(())
    }

    /// Draw the following shapes only inside `rect`; every clip needs its
    /// [`unclip`](Self::unclip).
    pub fn clip(&self, rect: Rect) {
        let rect = direct_rect(rect);
        unsafe {
            self.context
                .PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE)
        };
    }

    pub fn unclip(&self) {
        unsafe { self.context.PopAxisAlignedClip() };
    }

    /// Draw what follows at `opacity` (0..=1) as one picture, so shapes
    /// that overlap fade together instead of showing through each other.
    /// Every call needs its [`pop_layer`](Self::pop_layer).
    pub fn push_opacity(&self, opacity: f32) {
        let parameters = D2D1_LAYER_PARAMETERS1 {
            contentBounds: D2D_RECT_F {
                left: -f32::MAX,
                top: -f32::MAX,
                right: f32::MAX,
                bottom: f32::MAX,
            },
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: opacity.clamp(0.0, 1.0),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            ..Default::default()
        };
        unsafe { self.context.PushLayer(&parameters, None::<&ID2D1Layer>) };
    }

    pub fn pop_layer(&self) {
        unsafe { self.context.PopLayer() };
    }

    /// The transform in force now.
    pub fn transform(&self) -> Matrix3x2 {
        let mut current = Matrix3x2::identity();
        unsafe { self.context.GetTransform(&mut current) };
        current
    }

    pub fn set_transform(&self, matrix: &Matrix3x2) {
        unsafe { self.context.SetTransform(matrix) };
    }

    /// Scale what follows by `scale` around `centre` and move it down by
    /// `dy` points, on top of the transform in force. Returns the transform
    /// to put back with [`set_transform`](Self::set_transform).
    pub fn push_zoom(&self, centre: Point, scale: f32, dy: f32) -> Matrix3x2 {
        let previous = self.transform();
        let local = Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: centre.x * (1.0 - scale),
            m32: centre.y * (1.0 - scale) + dy,
        };
        self.set_transform(&(local * previous));
        previous
    }

    fn gradient(&mut self, from: Color, to: Color) -> Result<ID2D1LinearGradientBrush> {
        if let Some(brush) = self.gradients.get(&(from, to)) {
            return Ok(brush.clone());
        }
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: from.direct(),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: to.direct(),
            },
        ];
        // Written through the base interface: the device context's own
        // gradient-stop call makes the newer collection whose default
        // interpolation is not CSS's.
        let target: &ID2D1RenderTarget = self.context;
        let collection: ID2D1GradientStopCollection = unsafe {
            target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
        }?;
        let properties = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: 0.0, y: 0.0 },
            endPoint: Vector2 { x: 1.0, y: 1.0 },
        };
        let brush = unsafe { target.CreateLinearGradientBrush(&properties, None, &collection) }?;
        self.gradients.insert((from, to), brush.clone());
        Ok(brush)
    }
}

fn direct_rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    }
}

fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    // `max` then `min`, never `clamp`: an empty or NaN rect must not panic.
    let radius = radius
        .max(0.0)
        .min((rect.width.min(rect.height) / 2.0).max(0.0));
    D2D1_ROUNDED_RECT {
        rect: direct_rect(rect),
        radiusX: radius,
        radiusY: radius,
    }
}

/// The line a CSS `linear-gradient(135deg, …)` follows: through the centre,
/// running down and to the right, as long as the rectangle's shadow on it.
fn diagonal_135(rect: Rect) -> (Vector2, Vector2) {
    let centre = rect.centre();
    let reach = (rect.width + rect.height) / 4.0;
    (
        Vector2 {
            x: centre.x - reach,
            y: centre.y - reach,
        },
        Vector2 {
            x: centre.x + reach,
            y: centre.y + reach,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mix_is_linear_in_srgb_and_rounds_like_the_stylesheet() {
        assert_eq!(
            Color::BLACK.mix(Color::WHITE, 0.5),
            Color::rgb(128, 128, 128)
        );
        assert_eq!(
            Color::rgb(0, 100, 200).mix(Color::rgb(255, 200, 0), 0.25),
            Color::rgb(64, 125, 150)
        );
        assert_eq!(
            Color::rgb(10, 20, 30).mix(Color::rgb(10, 20, 30), 0.7),
            Color::rgb(10, 20, 30)
        );
    }

    #[test]
    fn a_mix_clamps_its_amount() {
        let black = Color::BLACK;
        let white = Color::WHITE;
        assert_eq!(black.mix(white, -1.0), black);
        assert_eq!(black.mix(white, 2.0), white);
    }

    #[test]
    fn fading_sets_alpha_only() {
        let accent = Color::rgb(107, 127, 103);
        let faint = accent.fade(0.25);
        assert_eq!(faint, Color::rgba(107, 127, 103, 64));
        assert_eq!(accent.fade(2.0).a, 255);
        assert_eq!(accent.fade(-1.0).a, 0);
    }

    #[test]
    fn the_gradient_line_runs_through_the_centre_at_135_degrees() {
        let rect = Rect::new(0.0, 0.0, 100.0, 60.0);
        let (start, end) = diagonal_135(rect);
        assert!(((start.x + end.x) / 2.0 - 50.0).abs() < 0.001);
        assert!(((start.y + end.y) / 2.0 - 30.0).abs() < 0.001);
        assert!(((end.x - start.x) - (end.y - start.y)).abs() < 0.001);
        assert!(((end.x - start.x) - (rect.width + rect.height) / 2.0).abs() < 0.001);
    }

    #[test]
    fn a_rounding_larger_than_the_rectangle_is_clamped_to_half_its_side() {
        let round = rounded(Rect::new(0.0, 0.0, 40.0, 20.0), 900.0);
        assert_eq!(round.radiusX, 10.0);
        assert_eq!(round.radiusY, 10.0);
    }
}
