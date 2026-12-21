//! Pictures in notes: decoded by Windows' imaging component (PNG, JPEG,
//! GIF, BMP, WebP and the rest it knows), first frame only — animation
//! is a browser feature 1.1.0 never designed for.
//!
//! Pixels from [`decode`] are BGRA with alpha premultiplied, row by
//! row, the shape Direct2D draws without conversion. [`decode_bgra`]
//! is the same picture with alpha left alone, for re-encoding a paste
//! as PNG without darkening its translucent pixels.
//!
//! Three guards run before any pixel is allocated: the encoded bytes
//! are capped (`pure::MAX_ENCODED_IMAGE_BYTES`), the frame's own size
//! is capped (side and pixel count), and a caller that only needs a
//! preview asks for a scaled decode so a 50-megapixel photo never
//! becomes a 200 MB pixel buffer on the way to a 700-pixel column.
//! EXIF orientation is honoured: a phone photo stored sideways with
//! an orientation tag displays upright.

use windows::Win32::Foundation::{E_INVALIDARG, HGLOBAL};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA,
    IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICBitmapTransformOptions, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, PROPVARIANT, PropVariantClear,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IStream, STREAM_SEEK_SET,
};
use windows::core::{GUID, Interface, Result};

use crate::sys::gfx::Gfx;
use crate::sys::pure;

/// Decode the first frame of an encoded picture at its stored size
/// (orientation applied), premultiplied BGRA. `None` when Windows
/// cannot read it, or it is larger than Folio will show.
pub fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    decode_inner(bytes, None, &GUID_WICPixelFormat32bppPBGRA)
}

/// Decode scaled so the longest side is at most `max_dimension`
/// pixels — the preview path. The source is still size-capped before
/// scaling, and the picture is never grown.
pub fn decode_scaled(bytes: &[u8], max_dimension: u32) -> Option<(u32, u32, Vec<u8>)> {
    decode_inner(bytes, Some(max_dimension), &GUID_WICPixelFormat32bppPBGRA)
}

/// Decode a preview thumbnail: [`decode_scaled`] at
/// `pure::THUMBNAIL_MAX_DIMENSION`.
pub fn decode_thumbnail(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    decode_scaled(bytes, pure::THUMBNAIL_MAX_DIMENSION)
}

/// Decode at stored size with alpha NOT premultiplied — the shape a
/// PNG encoder wants, so a pasted picture keeps its colours.
pub fn decode_bgra(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    decode_inner(bytes, None, &GUID_WICPixelFormat32bppBGRA)
}

/// Encode BGRA pixels (alpha not premultiplied) as PNG bytes.
pub fn encode_png(width: u32, height: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    if !pure::image_size_within_cap(width, height)
        || bgra.len() != width as usize * height as usize * 4
    {
        return None;
    }
    let _ = crate::sys::com::init();
    crate::sys::wic::Picture {
        width,
        height,
        pixels: bgra.to_vec(),
    }
    .png()
    .ok()
    .filter(|png| pure::encoded_image_within_cap(png.len()))
}

/// Re-encode any picture Windows can read as PNG bytes, orientation
/// applied — the paste path for a clipboard DIB. A picture whose
/// alpha is zero everywhere (the usual screenshot DIB, where the
/// fourth byte is padding, not transparency) is made opaque first;
/// premultiplying it would turn it black.
pub fn to_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (width, height, mut pixels) = decode_bgra(bytes)?;
    if pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    let png = encode_png(width, height, &pixels)?;
    Some((width, height, png))
}

fn decode_inner(
    bytes: &[u8],
    max_dimension: Option<u32>,
    format: &GUID,
) -> Option<(u32, u32, Vec<u8>)> {
    if !pure::encoded_image_within_cap(bytes.len()) {
        return None;
    }
    let _ = crate::sys::com::init();
    // SAFETY: plain WIC calls; the stream owns its copy of the bytes,
    // and every interface is released by dropping it. Sizes are
    // checked before the pixel buffer is allocated.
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
        let (mut width, mut height) = (0u32, 0u32);
        frame.GetSize(&mut width, &mut height).ok()?;
        if !pure::image_size_within_cap(width, height) {
            return None;
        }
        // Orientation first, so the scaler sees the upright shape.
        let mut source: IWICBitmapSource = frame.cast().ok()?;
        let (transform, swaps) = pure::orientation_transform(exif_orientation(&frame));
        if transform != 0 {
            let rotator = factory.CreateBitmapFlipRotator().ok()?;
            rotator
                .Initialize(&source, WICBitmapTransformOptions(transform))
                .ok()?;
            source = rotator.cast().ok()?;
            if swaps {
                std::mem::swap(&mut width, &mut height);
            }
        }
        if let Some(max_dimension) = max_dimension {
            let (scaled_width, scaled_height) = pure::scaled_to_fit(width, height, max_dimension);
            if (scaled_width, scaled_height) != (width, height) {
                let scaler = factory.CreateBitmapScaler().ok()?;
                scaler
                    .Initialize(
                        &source,
                        scaled_width,
                        scaled_height,
                        WICBitmapInterpolationModeFant,
                    )
                    .ok()?;
                source = scaler.cast().ok()?;
                width = scaled_width;
                height = scaled_height;
            }
        }
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &source,
                format,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let (mut got_width, mut got_height) = (0u32, 0u32);
        converter.GetSize(&mut got_width, &mut got_height).ok()?;
        if (got_width, got_height) != (width, height)
            || !pure::image_size_within_cap(got_width, got_height)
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

/// The EXIF orientation (1–8) of a frame, or 1 when there is none.
/// JPEG keeps it under `/app1/ifd/`, TIFF and PNG under `/ifd/`; both
/// spellings are asked, and any failure simply means "as stored" —
/// orientation is a nicety, never a reason to refuse a picture.
fn exif_orientation(frame: &windows::Win32::Graphics::Imaging::IWICBitmapFrameDecode) -> u16 {
    // SAFETY: plain metadata queries; the variant is cleared on every
    // path that filled it, as PropVariantClear requires.
    unsafe {
        let Ok(reader) = frame.GetMetadataQueryReader() else {
            return 1;
        };
        for name in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let wide = crate::sys::com::wide(name);
            let mut value = PROPVARIANT::default();
            if reader
                .GetMetadataByName(windows::core::PCWSTR(wide.as_ptr()), &mut value)
                .is_err()
            {
                continue;
            }
            // VT_UI2 (18) is the EXIF SHORT orientation is stored as;
            // VT_UI4/VT_I4 appear from some writers. Read only the
            // field the tag says is live.
            let inner = &value.Anonymous.Anonymous;
            let orientation = match inner.vt.0 {
                18 => Some(inner.Anonymous.uiVal),
                19 | 3 => {
                    let wide_value = if inner.vt.0 == 19 {
                        inner.Anonymous.ulVal
                    } else {
                        inner.Anonymous.lVal as u32
                    };
                    u16::try_from(wide_value).ok()
                }
                _ => None,
            };
            let _ = PropVariantClear(&mut value);
            if let Some(orientation) = orientation.filter(|value| (1..=8).contains(value)) {
                return orientation;
            }
        }
        1
    }
}

/// Folio's own icon, decoded from the resources `build.rs` embedded —
/// the largest image the `.ico` holds (256 px PNG), scaled to at most
/// `max_dimension`. This is the About logo without embedding
/// `assets/icon.png` a second time in the exe (88 KB for a picture
/// the icon resource already carries). Premultiplied BGRA, as
/// [`decode`] returns.
pub fn app_icon(max_dimension: u32) -> Option<(u32, u32, Vec<u8>)> {
    let bytes = app_icon_bytes()?;
    if pure::is_png(&bytes) {
        decode_scaled(&bytes, max_dimension)
    } else {
        // A DIB icon image: give it the BMP file header a decoder
        // wants, then decode the same way.
        decode_scaled(&pure::bmp_from_dib(&bytes)?, max_dimension)
    }
}

/// The largest single image inside the embedded group icon.
fn app_icon_bytes() -> Option<Vec<u8>> {
    // RT_GROUP_ICON (14), id 1: the group build.rs embeds. Its entries
    // name the RT_ICON (3) ids and their sizes.
    let group = resource_bytes(14, 1)?;
    if group.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([group[4], group[5]]) as usize;
    let mut best: Option<(u32, u16)> = None; // (byte size, icon id)
    for index in 0..count {
        let at = 6 + 14 * index;
        let entry = group.get(at..at + 14)?;
        let size = u32::from_le_bytes(entry[8..12].try_into().ok()?);
        let id = u16::from_le_bytes(entry[12..14].try_into().ok()?);
        if best.is_none_or(|(best_size, _)| size > best_size) {
            best = Some((size, id));
        }
    }
    let (_, id) = best?;
    resource_bytes(3, id)
}

/// One embedded resource's bytes, copied out. The resource itself
/// belongs to the exe image and is never freed.
fn resource_bytes(kind: u16, id: u16) -> Option<Vec<u8>> {
    use windows::Win32::System::LibraryLoader::{
        FindResourceW, LoadResource, LockResource, SizeofResource,
    };
    // SAFETY: MAKEINTRESOURCE-style ordinals for kind and id, as
    // build.rs wrote them; the size is asked before the bytes are
    // read, and they are copied while the image is mapped (it always
    // is, for the program's own exe).
    unsafe {
        let found = FindResourceW(
            None,
            windows::core::PCWSTR(id as usize as *const u16),
            windows::core::PCWSTR(kind as usize as *const u16),
        );
        if found.0.is_null() {
            return None;
        }
        let size = SizeofResource(None, found) as usize;
        if size == 0 || size > pure::MAX_ENCODED_IMAGE_BYTES {
            return None;
        }
        let loaded = LoadResource(None, found).ok()?;
        let pointer = LockResource(loaded) as *const u8;
        if pointer.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(pointer, size).to_vec())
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
        assert_eq!(decode_thumbnail(b"not a picture"), None);
    }

    #[test]
    fn a_scaled_decode_caps_the_longest_side() {
        let _ = crate::sys::com::init();
        let picture = Picture::filled(64, 32, [10, 20, 30, 255]);
        let png = picture.png().unwrap();
        let (width, height, pixels) = decode_scaled(&png, 16).expect("scaled");
        assert_eq!((width, height), (16, 8));
        assert_eq!(pixels.len(), 16 * 8 * 4);
        let (width, height, _) = decode_scaled(&png, 1_024).expect("never grown");
        assert_eq!((width, height), (64, 32));
    }

    #[test]
    fn a_picture_re_encodes_as_png_with_its_colours_kept() {
        let _ = crate::sys::com::init();
        // Half-transparent red: premultiplying would halve the red.
        let picture = Picture {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 255, 128],
        };
        let png = picture.png().unwrap();
        let (width, height, again) = to_png(&png).expect("re-encoded");
        assert_eq!((width, height), (1, 1));
        let (_, _, pixels) = decode_bgra(&again).expect("decodes back");
        assert_eq!(pixels, vec![0, 0, 255, 128]);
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
