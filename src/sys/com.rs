//! Small COM plumbing every system module needs: the apartment, UTF-16
//! strings, and the error of a call that reports nothing but a flag.

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::core::{Error, PCWSTR, Result};

/// Start COM for this thread the way a window program does. Calling it a
/// second time is harmless.
pub fn init() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()
}

/// A Rust string as the UTF-16 Windows wants, closed with a zero.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Points at a string from [`wide`]. The string must outlive the pointer.
pub fn pcw16(units: &[u16]) -> PCWSTR {
    PCWSTR(units.as_ptr())
}

/// The error of a call that only says "no" by its result, leaving the reason
/// in the system's last-error slot.
pub fn last_error() -> Error {
    Error::from_thread()
}
