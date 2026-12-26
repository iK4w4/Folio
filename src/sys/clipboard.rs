//! The clipboard: text copy and paste as every Windows program does
//! it (`CF_UNICODETEXT` in and out), and picture paste — a screenshot
//! or a copied image read as PNG bytes the app can keep in
//! `Notes/assets/` (see `sys::assets`).
//!
//! Line breaks are translated at this border and nowhere else: the
//! clipboard's convention is `\r\n`, Folio's text is `\n`. Pasting brings
//! `\n` in; copying writes `\r\n` out, so other programs see what they
//! expect.

use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};

use crate::sys::pure;

/// Open the clipboard, retrying briefly: another program may hold it for
/// a moment while it writes. The caller must close it.
fn open() -> bool {
    for attempt in 0..10 {
        // SAFETY: no owner window; the clipboard is opened for this thread.
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    false
}

/// The clipboard's text, or nothing when it holds no text (a picture, a
/// file list, or nothing at all).
pub fn get_text() -> Option<String> {
    if !open() {
        return None;
    }
    // SAFETY: the clipboard is open on this thread until CloseClipboard,
    // and the handle it lends is only read while locked.
    let text = unsafe {
        let read = (|| {
            IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).ok()?;
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let memory = HGLOBAL(handle.0);
            let pointer = GlobalLock(memory) as *const u16;
            if pointer.is_null() {
                return None;
            }
            let room = GlobalSize(memory) / 2;
            // A note holds at most 32 MiB; a larger clipboard is
            // refused whole instead of hanging the paste.
            if room > 32 * 1024 * 1024 {
                let _ = GlobalUnlock(memory);
                return None;
            }
            let units = std::slice::from_raw_parts(pointer, room);
            let end = units.iter().position(|unit| *unit == 0).unwrap_or(room);
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(memory);
            Some(text)
        })();
        let _ = CloseClipboard();
        read
    }?;
    Some(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Put `text` on the clipboard, replacing what was there. Says whether
/// it landed; on failure the old clipboard content may already be gone
/// (EmptyClipboard runs before the new data is set, as Windows requires).
pub fn set_text(text: &str) -> bool {
    let mut units: Vec<u16> = Vec::with_capacity(text.len() + 1);
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                units.extend_from_slice(&[b'\r' as u16, b'\n' as u16]);
            }
            '\n' => units.extend_from_slice(&[b'\r' as u16, b'\n' as u16]),
            other => {
                let mut pair = [0u16; 2];
                units.extend_from_slice(other.encode_utf16(&mut pair));
            }
        }
    }
    units.push(0);
    if !open() {
        return false;
    }
    // SAFETY: the clipboard is open on this thread. The memory is ours
    // until SetClipboardData succeeds, when Windows owns it and it must
    // not be freed; every failure path frees it exactly once.
    unsafe {
        let done = (|| {
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).ok()?;
            let pointer = GlobalLock(memory) as *mut u16;
            if pointer.is_null() {
                let _ = GlobalFree(Some(memory));
                return None;
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), pointer, units.len());
            let _ = GlobalUnlock(memory);
            if EmptyClipboard().is_err() {
                let _ = GlobalFree(Some(memory));
                return None;
            }
            match SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))) {
                Ok(_) => Some(()),
                Err(_) => {
                    let _ = GlobalFree(Some(memory));
                    None
                }
            }
        })();
        let _ = CloseClipboard();
        done.is_some()
    }
}

/// A picture read off the clipboard, as PNG bytes ready to keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastedImage {
    pub width: u32,
    pub height: u32,
    /// The whole PNG file.
    pub png: Vec<u8>,
}

/// Whether the clipboard holds a picture Folio can paste: a `PNG`
/// format (what browsers and screenshot tools offer), or a device-
/// independent bitmap (`CF_DIBV5`/`CF_DIB`, what Paint and Office
/// offer). Cheap enough to ask on every paste keypress; it does not
/// open the clipboard.
pub fn has_image() -> bool {
    // SAFETY: plain availability questions; no handle is lent.
    unsafe {
        png_format().is_some_and(|format| IsClipboardFormatAvailable(format).is_ok())
            || IsClipboardFormatAvailable(CF_DIBV5.0 as u32).is_ok()
            || IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok()
    }
}

/// The registered `PNG` clipboard format, if Windows grants it.
fn png_format() -> Option<u32> {
    // SAFETY: registering the same name always answers the same id.
    let format = unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) };
    (format != 0).then_some(format)
}

/// Read the clipboard's picture as PNG bytes. The `PNG` format is
/// taken as-is when it really is a PNG within the size cap (no
/// re-encode, no quality or alpha loss); a DIB is decoded and
/// re-encoded through WIC, orientation and all. `None` when the
/// clipboard holds no picture, or one past Folio's caps — the caller
/// then falls back to text paste, so Ctrl+V never just does nothing
/// when there was text to paste.
pub fn get_image() -> Option<PastedImage> {
    if !open() {
        return None;
    }
    // SAFETY: the clipboard is open on this thread until
    // CloseClipboard, and each lent handle is only read while locked
    // and copied out before the clipboard closes.
    let read = unsafe {
        let png = png_format().and_then(|format| read_format(format));
        let dib = if png.is_none() {
            read_format(CF_DIBV5.0 as u32).or_else(|| read_format(CF_DIB.0 as u32))
        } else {
            None
        };
        let _ = CloseClipboard();
        (png, dib)
    };
    if let Some(bytes) = read.0 {
        if pure::is_png(&bytes) && pure::encoded_image_within_cap(bytes.len()) {
            // The size is read from the picture itself; a PNG whose
            // header lies about being one is refused by the decode.
            let (width, height, _) = crate::sys::image::decode_thumbnail(&bytes)?;
            // Thumbnail decode proves it is a picture; the stored
            // size comes from a full decode only when the picture is
            // small enough that the thumbnail was not scaled. For a
            // large picture the exact size is read by decoding the
            // header shape WIC reports through decode_bgra would
            // allocate the whole picture — instead the IHDR chunk
            // carries it, checked here.
            let (width, height) = png_size(&bytes).unwrap_or((width, height));
            if pure::image_size_within_cap(width, height) {
                return Some(PastedImage {
                    width,
                    height,
                    png: bytes,
                });
            }
            return None;
        }
    }
    let dib = read.1?;
    if !pure::encoded_image_within_cap(dib.len()) {
        return None;
    }
    let bmp = pure::bmp_from_dib(&dib)?;
    let (width, height, png) = crate::sys::image::to_png(&bmp)?;
    Some(PastedImage { width, height, png })
}

/// The width and height in a PNG's IHDR chunk, when the bytes really
/// start with one. The decode in `get_image` has already proven the
/// file is a picture; this only reads its stated size without
/// allocating its pixels.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if !pure::is_png(bytes) || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

/// Copy one clipboard format's bytes out. The clipboard must be open.
/// Oversized data is refused before copying: the cap is checked on
/// the handle's size, so a giant clipboard picture is never read
/// into memory just to be refused.
///
/// # Safety
/// The clipboard is open on this thread, and the lent handle is only
/// read while locked.
unsafe fn read_format(format: u32) -> Option<Vec<u8>> {
    // SAFETY: as the caller promises; the lock is released on every
    // path after it is taken.
    unsafe {
        if IsClipboardFormatAvailable(format).is_err() {
            return None;
        }
        let handle = GetClipboardData(format).ok()?;
        let memory = HGLOBAL(handle.0);
        let size = GlobalSize(memory);
        if size == 0 || size > pure::MAX_ENCODED_IMAGE_BYTES {
            return None;
        }
        let pointer = GlobalLock(memory) as *const u8;
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer, size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips_through_the_clipboard() {
        // This takes over the real clipboard; it is the only honest test.
        // A session with no desktop (a build server) may refuse the
        // clipboard outright; then there is nothing to assert.
        if !set_text("Folio clipboard test — سلام\nsecond line") {
            eprintln!("skipped: this session has no usable clipboard");
            return;
        }
        // Another program (clipboard history, say) can hold the
        // clipboard for a moment between write and read; retry briefly.
        let mut read = None;
        for _ in 0..50 {
            read = get_text();
            if read.as_deref() == Some("Folio clipboard test — سلام\nsecond line") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            read.as_deref(),
            Some("Folio clipboard test — سلام\nsecond line")
        );
        assert!(set_text(""));
        assert_eq!(get_text().as_deref(), Some(""));
    }
}
