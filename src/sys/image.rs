//! Pictures in notes: decoded by Windows' imaging component (PNG, JPEG,
//! GIF, BMP, WebP and the rest it knows), first frame only — animation
//! is a browser feature 1.1.0 never designed for.
//!
//! Pixels are BGRA with alpha premultiplied, row by row, the shape
//! Direct2D draws without conversion (and the shape `sys::wic::Picture`
//! already uses).

use windows::Win32::Foundation::{E_INVALIDARG, HGLOBAL};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IStream, STREAM_SEEK_SET,
};
use windows::core::Result;

use crate::sys::gfx::Gfx;

/// Largest picture decoded: a note image past this is refused rather
/// than letting a hostile file ask for gigabytes.
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 64 * 1024 * 1024;

/// Decode the first frame of an encoded picture. `None` when Windows
/// cannot read it, or it is larger than Folio will show.
pub fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if bytes.is_empty() {
        return None;
    }
    let _ = crate::sys::com::init();
    // SAFETY: plain WIC calls; the stream owns its copy of the bytes,
    // and every interface is released by dropping it.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let mut written = 0u32;
        stream
            .Write(
                bytes.as_ptr() as *const core::ffi::c_void,
                bytes.len().try_into().ok()?,
                Some(&mut written),
            )
            .ok()
            .ok()?;
        if written as usize != bytes.len() {
            return None;
        }
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let (mut width, mut height) = (0u32, 0u32);
        converter.GetSize(&mut width, &mut height).ok()?;
        if width == 0
            || height == 0
            || width > MAX_SIDE
            || height > MAX_SIDE
            || u64::from(width) * u64::from(height) > MAX_PIXELS
        {
            return None;
        }
        let stride = width.checked_mul(4)?;
        let mut pixels = vec![0u8; stride as usize * height as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
        Some((width, height, pixels))
    }
}

/// A Direct2D bitmap from decoded pixels, ready to draw. The pixels
/// must be the premultiplied BGRA [`decode`] returns, `width * 4` bytes
/// a row.
pub fn bitmap(gfx: &Gfx, pixels: &[u8], width: u32, height: u32) -> Result<ID2D1Bitmap1> {
    let stride = width
        .checked_mul(4)
        .filter(|stride| pixels.len() >= *stride as usize * height as usize)
        .filter(|_| width > 0 && height > 0)
        .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
    let properties = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    // SAFETY: the pixel slice is checked to cover width × height rows
    // at this stride, and Direct2D copies it during the call.
    unsafe {
        gfx.context().CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(pixels.as_ptr() as *const core::ffi::c_void),
            stride,
            &properties,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::wic::Picture;

    #[test]
    fn a_png_decodes_back_to_its_pixels() {
        let _ = crate::sys::com::init(); // the apartment may already be set
        let picture = Picture {
            width: 2,
            height: 1,
            pixels: vec![0, 0, 255, 255, 0, 255, 0, 255],
        };
        let png = picture.png().unwrap();
        let (width, height, pixels) = decode(&png).expect("the PNG decodes");
        assert_eq!((width, height), (2, 1));
        assert_eq!(pixels, picture.pixels);
    }

    #[test]
    fn rubbish_and_nothing_decode_to_nothing() {
        assert_eq!(decode(b"not a picture at all"), None);
        assert_eq!(decode(&[]), None);
    }

    #[test]
    fn decoded_pixels_become_a_bitmap() {
        let _ = crate::sys::com::init(); // the apartment may already be set
        let gfx = Gfx::new().expect("a drawing device");
        let pixels = vec![0u8, 0, 255, 255];
        let made = bitmap(&gfx, &pixels, 1, 1).expect("a 1x1 bitmap");
        // SAFETY: plain getter.
        let size = unsafe { made.GetSize() };
        assert_eq!((size.width, size.height), (1.0, 1.0));
        assert!(bitmap(&gfx, &pixels, 2, 2).is_err(), "too few pixels");
        assert!(bitmap(&gfx, &pixels, 0, 1).is_err(), "no width");
    }
}
