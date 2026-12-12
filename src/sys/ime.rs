//! Typing Chinese, Japanese and Korean through IMM32: the composition
//! (the half-finished text) is drawn inside the note by the app, and the
//! candidate list — Windows' own window — is told where the caret is.
//!
//! What the app's message handler does with this:
//!
//! - `WM_IME_SETCONTEXT`: answer with [`suppress_composition_window`]
//!   applied to `lParam`, so Windows does not draw its own composition
//!   box over the inline one.
//! - `WM_IME_STARTCOMPOSITION`: [`Ime::on_start`].
//! - `WM_IME_COMPOSITION`: [`Ime::on_composition`] with the message's
//!   `lParam` flags; insert `committed` if present, draw `text` inline
//!   underlined with its caret at `cursor`.
//! - `WM_IME_ENDCOMPOSITION`: [`Ime::on_end`].
//! - Whenever the caret moves while composing: [`set_candidate_window`]
//!   with the caret's rectangle in client pixels.
//! - `WM_CHAR` still arrives for ordinary typing; while composing, the
//!   IME owns the keys and the app must not also insert them.
//!
//! None of this can be proven without a real IME on real Windows; the
//! state tracking and flag handling are unit-tested, the rest is shaped
//! by the documented IMM32 contract.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_CURSORPOS,
    GCS_RESULTSTR, HIMC, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW,
    ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};

pub use windows::Win32::UI::WindowsAndMessaging::{
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_NOTIFY, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION,
};

/// What one `WM_IME_COMPOSITION` brought.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    /// Text the user finished choosing; insert it at the caret. Comes
    /// before `text` when both arrive in one message.
    pub committed: Option<String>,
    /// The same commit as plain text, empty when there was none, for
    /// handlers that only ask "anything to insert?".
    pub result: String,
    /// The composition as it now stands, to draw inline. Empty when the
    /// composition was cleared or only a commit arrived.
    pub text: String,
    /// Caret inside `text`, in bytes.
    pub cursor: usize,
}

/// The composition state of one window.
#[derive(Clone, Debug, Default)]
pub struct Ime {
    composing: bool,
    text: String,
    cursor: usize,
}

impl Ime {
    pub fn new() -> Ime {
        Ime::default()
    }

    pub fn is_composing(&self) -> bool {
        self.composing
    }

    /// The composition being drawn inline, empty when not composing.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Caret inside the composition, in bytes.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn on_start(&mut self) {
        self.composing = true;
        self.text.clear();
        self.cursor = 0;
    }

    pub fn on_end(&mut self) {
        self.composing = false;
        self.text.clear();
        self.cursor = 0;
    }

    /// Read what changed. `flags` is the `lParam` of
    /// `WM_IME_COMPOSITION`; only the strings it names are read, while
    /// the message is being handled, as IMM32 requires.
    pub fn on_composition(&mut self, window: HWND, flags: u32) -> Composition {
        self.composing = true;
        let mut update = Composition::default();
        if flags & GCS_RESULTSTR.0 != 0 {
            update.committed = read_string(window, GCS_RESULTSTR).filter(|text| !text.is_empty());
        }
        if flags & GCS_COMPSTR.0 != 0 {
            self.text = read_string(window, GCS_COMPSTR).unwrap_or_default();
        } else if flags & GCS_RESULTSTR.0 != 0 || flags == 0 {
            // Committed with nothing left composing, or (some IMEs, Korean
            // among them) emptied: the inline text must not linger.
            self.text.clear();
            self.cursor = 0;
        }
        if flags & GCS_CURSORPOS.0 != 0 {
            if let Some(units) = cursor_units(window) {
                self.cursor = utf16_to_byte(&self.text, units);
            }
        } else {
            self.cursor = self.cursor.min(self.text.len());
            while self.cursor > 0 && !self.text.is_char_boundary(self.cursor) {
                self.cursor -= 1;
            }
        }
        update.result = update.committed.clone().unwrap_or_default();
        update.text = self.text.clone();
        update.cursor = self.cursor;
        update
    }
}

/// Clear the bit that makes Windows draw its own composition window.
/// Apply to the `lParam` of `WM_IME_SETCONTEXT` before the default
/// handler sees it; the candidate window stays Windows' to draw.
pub fn suppress_composition_window(lparam: LPARAM) -> LPARAM {
    LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize))
}

/// Tell the candidate list where the caret is, in client pixels, so it
/// opens beside the text instead of in a corner. Call on every caret
/// move while composing. The rectangle is the caret's line box; the
/// list is kept out of it (`CFS_EXCLUDE`, what Japanese and Korean IMEs
/// honour), and the composition window position is set too for IMEs
/// that follow that instead.
pub fn set_candidate_window(window: HWND, x: i32, y: i32, width: i32, height: i32) {
    let Some(context) = context(window) else {
        return;
    };
    let candidate = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: POINT { x, y },
        rcArea: RECT {
            left: x,
            top: y,
            right: x + width.max(1),
            bottom: y + height.max(1),
        },
    };
    let composition = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT { x, y },
        rcArea: candidate.rcArea,
    };
    // SAFETY: the context is this window's and is released below; both
    // forms are plain data read during the call.
    unsafe {
        let _ = ImmSetCandidateWindow(context, &candidate);
        let _ = ImmSetCompositionWindow(context, &composition);
        let _ = ImmReleaseContext(window, context);
    }
}

/// Throw the composition away. The app inserts the composition text
/// itself first when a click or focus loss ends it, so the word
/// lands where it was typed; this only tells the IME it is over.
/// (Completing through the IME instead would park the commit in a
/// later message, after the caret has moved.)
pub fn cancel(window: HWND) {
    notify(window, CPS_CANCEL);
}

fn notify(window: HWND, action: windows::Win32::UI::Input::Ime::NOTIFY_IME_INDEX) {
    let Some(context) = context(window) else {
        return;
    };
    // SAFETY: as in set_candidate_window.
    unsafe {
        let _ = ImmNotifyIME(context, NI_COMPOSITIONSTR, action, 0);
        let _ = ImmReleaseContext(window, context);
    }
}

/// The window's input context, or nothing when no IME is attached.
fn context(window: HWND) -> Option<HIMC> {
    // SAFETY: plain call; a null answer means no context.
    let context = unsafe { ImmGetContext(window) };
    if context.0.is_null() {
        None
    } else {
        Some(context)
    }
}

/// One composition string (`GCS_COMPSTR`, `GCS_RESULTSTR`), read while
/// the message that named it is being handled.
fn read_string(window: HWND, which: IME_COMPOSITION_STRING) -> Option<String> {
    let context = context(window)?;
    // SAFETY: the context is released on every path. The first call
    // asks the byte length; the buffer is sized from it, never guessed.
    unsafe {
        let bytes = ImmGetCompositionStringW(context, which, None, 0);
        let text = if bytes < 0 {
            None
        } else if bytes == 0 {
            Some(String::new())
        } else {
            let mut units = vec![0u16; bytes as usize / 2 + 1];
            let copied = ImmGetCompositionStringW(
                context,
                which,
                Some(units.as_mut_ptr() as *mut core::ffi::c_void),
                bytes as u32,
            );
            if copied < 0 {
                None
            } else {
                let count = (copied as usize / 2).min(units.len());
                Some(String::from_utf16_lossy(&units[..count]))
            }
        };
        let _ = ImmReleaseContext(window, context);
        text
    }
}

/// The composition caret in UTF-16 units. `GCS_CURSORPOS` is the odd
/// one: the return value is the position itself, not a byte count.
fn cursor_units(window: HWND) -> Option<usize> {
    let context = context(window)?;
    // SAFETY: as in read_string.
    let position = unsafe {
        let position = ImmGetCompositionStringW(context, GCS_CURSORPOS, None, 0);
        let _ = ImmReleaseContext(window, context);
        position
    };
    usize::try_from(position).ok()
}

fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut counted = 0;
    for (offset, character) in text.char_indices() {
        if counted >= units {
            return offset;
        }
        counted += character.len_utf16();
        if counted > units {
            return offset;
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_composition_window_bit_is_cleared_and_the_rest_kept() {
        let all = LPARAM(-1);
        let cleared = suppress_composition_window(all);
        assert_eq!(cleared.0 & ISC_SHOWUICOMPOSITIONWINDOW as isize, 0);
        assert_eq!(
            cleared.0 | ISC_SHOWUICOMPOSITIONWINDOW as isize,
            -1,
            "only that bit went"
        );
        assert_eq!(suppress_composition_window(LPARAM(0)).0, 0);
    }

    #[test]
    fn state_tracks_start_and_end() {
        let mut ime = Ime::new();
        assert!(!ime.is_composing());
        ime.on_start();
        assert!(ime.is_composing());
        assert_eq!(ime.text(), "");
        ime.on_end();
        assert!(!ime.is_composing());
        assert_eq!(ime.cursor(), 0);
    }

    #[test]
    fn utf16_cursor_lands_on_a_character() {
        // Two BMP characters and one surrogate pair.
        let text = "中文𐍈x";
        assert_eq!(utf16_to_byte(text, 0), 0);
        assert_eq!(utf16_to_byte(text, 2), 6);
        assert_eq!(utf16_to_byte(text, 3), 6, "mid-pair snaps to its start");
        assert_eq!(utf16_to_byte(text, 4), 10);
        assert_eq!(utf16_to_byte(text, 99), text.len());
    }
}
