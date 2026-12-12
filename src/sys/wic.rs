//! Pictures as Windows reads and writes them, through its imaging
//! component: the formats a note can show.

use std::path::Path;

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IStream, STREAM_SEEK_SET,
};
use windows::core::Result;

/// An image in memory: its size and its pixels, blue, green, red, alpha,
/// premultiplied, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Four bytes per pixel; `width * 4` per row.
    pub pixels: Vec<u8>,
}

impl Picture {
    /// A picture of one colour.
    pub fn filled(width: u32, height: u32, bgra: [u8; 4]) -> Picture {
        Picture {
            width,
            height,
            pixels: bgra.repeat((width * height) as usize),
        }
    }

    /// The bytes of this picture as a PNG file.
    pub fn png(&self) -> Result<Vec<u8>> {
        // SAFETY: every call gets the arguments it asks for, and the stream
        // owns its memory.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream: IStream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let frame = frame
                .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))?;
            frame.Initialize(options.as_ref())?;
            frame.SetSize(self.width, self.height)?;
            // The encoder may answer with another format; this one it takes.
            let mut format = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut format)?;
            if format != GUID_WICPixelFormat32bppBGRA {
                return Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            frame.WritePixels(self.height, self.width * 4, &self.pixels)?;
            frame.Commit()?;
            encoder.Commit()?;
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 65_536];
            loop {
                let mut read = 0u32;
                stream
                    .Read(
                        chunk.as_mut_ptr() as *mut core::ffi::c_void,
                        chunk.len() as u32,
                        Some(&mut read),
                    )
                    .ok()?;
                if read == 0 {
                    return Ok(bytes);
                }
                bytes.extend_from_slice(&chunk[..read as usize]);
            }
        }
    }

    /// Save this picture as a PNG file.
    pub fn save_png(&self, path: &Path) -> Result<()> {
        let bytes = self.png()?;
        std::fs::write(path, bytes).map_err(windows::core::Error::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_becomes_a_png_file_and_the_file_is_a_png() {
        let _ = crate::sys::com::init(); // the apartment may already be set
        let picture = Picture {
            width: 2,
            height: 2,
            pixels: vec![
                0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255,
            ],
        };
        let bytes = picture.png().unwrap();
        assert_eq!(
            &bytes[..8],
            b"\x89PNG\r\n\x1a\n",
            "a PNG has this signature"
        );
        assert_eq!(&bytes[12..16], b"IHDR", "the first chunk is the header");
        let size = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((size(16), size(20)), (2, 2), "two pixels by two");
        let folder = std::env::temp_dir().join(format!(
            "folio-png-test-{}-{}",
            std::process::id(),
            crate::model::time::Moment::now().0
        ));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("test.png");
        picture.save_png(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
