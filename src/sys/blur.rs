//! Frosting: what lies behind a glass surface, blurred and a little more
//! saturated, then drawn inside the surface's rounded corners. This is the
//! `backdrop-filter: blur() saturate()` of the stylesheet, done with
//! Direct2D's image effects.
//!
//! The program composes everything that can be behind glass into a picture in
//! memory (the *backdrop*), shows that picture, and then asks this module for
//! the frosted copy of it under each glass surface. One blur is computed per
//! frame and reused by every surface.

use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_BORDER_MODE_HARD, D2D1_COMPOSITE_MODE_SOURCE_OVER,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
    D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT, D2D1_ROUNDED_RECT,
    D2D1_SATURATION_PROP_SATURATION, ID2D1Bitmap1, ID2D1DeviceContext4, ID2D1Effect, ID2D1Factory,
    ID2D1Geometry, ID2D1Image, ID2D1Layer,
};
use windows::core::{Interface, Result};
use windows_numerics::Matrix3x2;

use crate::ui::geom::Rect;

/// The blur radius for a glassiness of 0-100, in points (CSS pixels): 6-24.
pub fn radius(glassiness: f32) -> f32 {
    6.0 + 0.18 * glassiness.clamp(0.0, 100.0)
}

/// The saturation multiplier for a glassiness: 1.30-2.00.
pub fn saturation(glassiness: f32) -> f32 {
    1.3 + 0.007 * glassiness.clamp(0.0, 100.0)
}

/// The frosted copy of the backdrop, blur and saturation chained.
pub struct Frost {
    blur: ID2D1Effect,
    saturation: ID2D1Effect,
    /// The end of the chain, what [`frost`](Self::frost) draws.
    result: ID2D1Image,
    /// Reused for the rounded clip of every surface.
    layer: ID2D1Layer,
    factory: ID2D1Factory,
    /// The blur the chain holds for the ordinary glass.
    base: f32,
    /// The blur the chain was last set to, so a surface that needs the same
    /// amount reuses the result instead of blurring again.
    applied: f32,
}

impl Frost {
    pub fn new(context: &ID2D1DeviceContext4) -> Result<Frost> {
        let blur = unsafe { context.CreateEffect(&CLSID_D2D1GaussianBlur) }?;
        unsafe {
            // At the window's edge the pixels outside are not there; repeating
            // the edge pixel is what a CSS backdrop blur does too.
            blur.SetValue(
                D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &D2D1_BORDER_MODE_HARD.0.to_ne_bytes(),
            )?;
            blur.SetValue(
                D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
                D2D1_PROPERTY_TYPE_ENUM,
                &D2D1_GAUSSIANBLUR_OPTIMIZATION_QUALITY.0.to_ne_bytes(),
            )?;
        }
        let saturation = unsafe { context.CreateEffect(&CLSID_D2D1Saturation) }?;
        let blurred = unsafe { blur.GetOutput() }?;
        unsafe { saturation.SetInput(0, &blurred, false) };
        let result = unsafe { saturation.GetOutput() }?;
        let layer = unsafe { context.CreateLayer(None) }?;
        // A layer's mask must come from the same factory as the context, so
        // the geometry is made from the device's own factory, not a new one.
        let factory = unsafe { context.GetFactory() }?;
        Ok(Frost {
            blur,
            saturation,
            result,
            layer,
            factory,
            base: 0.0,
            applied: 0.0,
        })
    }

    /// The picture to frost, and how glassy the window is (0-100). Call once
    /// per frame, after the backdrop has been drawn and is not the target.
    pub fn set_backdrop(&mut self, picture: &ID2D1Bitmap1, glassiness: f32) -> Result<()> {
        // A CSS `blur(r)` is a Gaussian whose standard deviation is r; the
        // effect's deviation is in the same points. (The half-radius rule is
        // box-shadow's, not the filter's.)
        let sigma = radius(glassiness);
        unsafe {
            self.blur.SetInput(0, picture, true);
            self.blur.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_ne_bytes(),
            )?;
            self.saturation.SetValue(
                D2D1_SATURATION_PROP_SATURATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &saturation(glassiness).to_ne_bytes(),
            )?;
        }
        self.applied = sigma;
        self.base = sigma;
        Ok(())
    }

    /// Like [`set_backdrop`](Self::set_backdrop), for a backdrop picture
    /// that is `pixel_scale` times the point size (a window at 150% has
    /// 1.5 pixels per point): the blur grows with the pixels so it looks
    /// the same size on screen.
    pub fn set_backdrop_scaled(
        &mut self,
        picture: &ID2D1Bitmap1,
        glassiness: f32,
        pixel_scale: f32,
    ) -> Result<()> {
        let sigma = radius(glassiness) * pixel_scale;
        unsafe {
            self.blur.SetInput(0, picture, true);
            self.blur.SetValue(
                D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &sigma.to_ne_bytes(),
            )?;
            self.saturation.SetValue(
                D2D1_SATURATION_PROP_SATURATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &saturation(glassiness).to_ne_bytes(),
            )?;
        }
        self.applied = sigma;
        self.base = sigma;
        Ok(())
    }

    /// Draw the frosted backdrop inside `rect`, cut to its rounded corners.
    /// `scale` multiplies the blur: the stylesheet asks for 1.25 on dialogs
    /// and 1.5 on menus. The colours of the glass itself are painted after
    /// this, on top.
    pub fn frost(
        &mut self,
        context: &ID2D1DeviceContext4,
        rect: Rect,
        radius: f32,
        scale: f32,
    ) -> Result<()> {
        if rect.is_empty() {
            return Ok(());
        }
        let wanted = self.base * scale;
        if (wanted - self.applied).abs() > f32::EPSILON {
            unsafe {
                self.blur.SetValue(
                    D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_FLOAT,
                    &wanted.to_ne_bytes(),
                )?;
            }
            self.applied = wanted;
        }
        // The backdrop picture is in device pixels; the caller draws in
        // points under its own transform (the density scale, plus any
        // opening animation's zoom). Draw the picture untransformed so its
        // pixels land where they were taken, and map the clip through the
        // caller's transform so the frost sits exactly under the surface.
        let mut previous = Matrix3x2::identity();
        unsafe { context.GetTransform(&mut previous) };
        let k = if previous.m11 > 0.0 {
            previous.m11
        } else {
            1.0
        };
        let ky = if previous.m22 > 0.0 { previous.m22 } else { k };
        let radius = radius
            .max(0.0)
            .min((rect.width.min(rect.height) / 2.0).max(0.0))
            * k;
        let rounded = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left() * k + previous.m31,
                top: rect.top() * ky + previous.m32,
                right: rect.right() * k + previous.m31,
                bottom: rect.bottom() * ky + previous.m32,
            },
            radiusX: radius,
            radiusY: radius,
        };
        let geometry = unsafe { self.factory.CreateRoundedRectangleGeometry(&rounded) }?;
        let mut parameters = D2D1_LAYER_PARAMETERS1 {
            contentBounds: rounded.rect,
            geometricMask: ManuallyDrop::new(Some(geometry.cast::<ID2D1Geometry>()?)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            ..Default::default()
        };
        unsafe {
            context.SetTransform(&Matrix3x2::identity());
            context.PushLayer(&parameters, &self.layer);
            context.DrawImage(
                &self.result,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            context.PopLayer();
            context.SetTransform(&previous);
            // The parameters hold their mask without dropping it; the layer
            // has copied what it needs by now.
            ManuallyDrop::drop(&mut parameters.geometricMask);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_grows_with_glassiness() {
        assert_eq!(radius(0.0), 6.0);
        assert!((radius(70.0) - 18.6).abs() < 1e-5);
        assert_eq!(radius(100.0), 24.0);
        assert_eq!(radius(-5.0), 6.0);
        assert_eq!(radius(150.0), 24.0);
    }

    #[test]
    fn the_saturation_grows_with_glassiness() {
        assert!((saturation(0.0) - 1.3).abs() < 1e-6);
        assert!((saturation(70.0) - 1.79).abs() < 1e-6);
        assert!((saturation(100.0) - 2.0).abs() < 1e-6);
    }
}
