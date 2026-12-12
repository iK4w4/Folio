//! The clipboard, text only: copy and paste as every Windows program
//! does it, `CF_UNICODETEXT` in and out.
//!
//! Line breaks are translated at this border and nowhere else: the
//! clipboard's convention is `\r\n`, Folio's text is `\n`. Pasting brings
//! `\n` in; copying writes `\r\n` out, so other programs see what they
//! expect.

use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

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
