//! One Folio at a time. The first copy claims a named mutex; a second
//! copy finds the first one's window (`FolioWindow`, the class in
//! `sys::window`) and hands it the arguments it was launched with, so
//! opening a `.md` file lands in the Folio that is already open. The
//! first copy should bring itself to the front when the message
//! arrives — Windows may refuse the second copy that favour.
//!
//! The payload is UTF-16 strings closed by zeroes: the working folder
//! first, then each argument, then an empty string to end the list.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SendMessageW, SetForegroundWindow, ShowWindow, WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

/// Marks our payload among any other `WM_COPYDATA` traffic: "FOLI".
const MAGIC: usize = 0x464F_4C49;

/// The claim on being the one Folio. Keep it for the program's life;
/// dropping it lets the next copy in.
pub struct Guard {
    mutex: HANDLE,
}

// The mutex handle may be closed from any thread; it is never shared.
unsafe impl Send for Guard {}

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed once.
        unsafe {
            let _ = CloseHandle(self.mutex);
        }
    }
}

/// Claim the single instance. `None` means another Folio already holds
/// it (or the claim could not be made at all) — hand over with
/// [`send_to_first`] and leave.
pub fn claim() -> Option<Guard> {
    // SAFETY: plain call with a constant name. CreateMutexW returns a
    // handle even when the mutex already exists; the last-error slot is
    // what tells the two apart, and it must be read at once.
    unsafe {
        let mutex = CreateMutexW(None, false, w!("Local\\FolioSingleInstance")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return None;
        }
        Some(Guard { mutex })
    }
}

/// Hand `args` and the working folder `cwd` to the Folio that is
/// already open, and ask Windows to bring its window forward. Says
/// whether the handover landed. The first copy may still be starting
/// (mutex claimed, window not yet made), so this waits a little.
pub fn send_to_first(args: &[String], cwd: &Path) -> bool {
    let payload = encode_payload(args, cwd);
    for attempt in 0..20 {
        // SAFETY: the class name is the one sys::window registers.
        let window = unsafe { FindWindowW(w!("FolioWindow"), PCWSTR::null()) };
        if let Ok(window) = window {
            let data = COPYDATASTRUCT {
                dwData: MAGIC,
                cbData: (payload.len() * 2) as u32,
                lpData: payload.as_ptr() as *mut core::ffi::c_void,
            };
            // WM_COPYDATA must be sent, never posted: Windows copies the
            // payload into the other process during the call, and the
            // answer says whether it was taken.
            let answered = unsafe {
                SendMessageW(
                    window,
                    WM_COPYDATA,
                    Some(WPARAM(0)),
                    Some(LPARAM(&data as *const COPYDATASTRUCT as isize)),
                )
            };
            if answered.0 != 0 {
                unsafe {
                    if IsIconic(window).as_bool() {
                        let _ = ShowWindow(window, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(window);
                }
                return true;
            }
            // No answer yet: the first copy may have made its
            // window but not be handling messages (it is still
            // starting), so keep trying instead of dropping the
            // arguments on the floor.
        }
        if attempt < 19 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    false
}

/// Read a `WM_COPYDATA` payload back into arguments and working folder.
/// Anything that is not ours, or is malformed, gives `None`. The data
/// is only valid while the message is being handled, so it is copied.
pub fn parse_copydata(lparam: LPARAM) -> Option<(Vec<String>, PathBuf)> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: lparam of WM_COPYDATA points at a COPYDATASTRUCT for the
    // length of the message; the fields are checked before use.
    let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
    if data.dwData != MAGIC || data.lpData.is_null() || data.cbData % 2 != 0 {
        return None;
    }
    let units = (data.cbData / 2) as usize;
    if units > 1_048_576 {
        return None;
    }
    let payload = unsafe { std::slice::from_raw_parts(data.lpData as *const u16, units) };
    decode_payload(payload)
}

/// Working folder, then arguments, each zero-closed, one empty string
/// to end. A zero inside a string ends it there — arguments cannot
/// contain one anyway.
pub fn encode_payload(args: &[String], cwd: &Path) -> Vec<u16> {
    let mut payload = Vec::new();
    let mut push = |text: &str| {
        payload.extend(text.encode_utf16().take_while(|unit| *unit != 0));
        payload.push(0);
    };
    push(&cwd.to_string_lossy());
    for arg in args {
        push(arg);
    }
    payload.push(0);
    payload
}

/// The inverse of [`encode_payload`].
pub fn decode_payload(payload: &[u16]) -> Option<(Vec<String>, PathBuf)> {
    let mut strings = Vec::new();
    let mut rest = payload;
    loop {
        let end = rest.iter().position(|unit| *unit == 0)?;
        if end == 0 {
            break;
        }
        strings.push(String::from_utf16_lossy(&rest[..end]));
        rest = &rest[end + 1..];
    }
    let mut strings = strings.into_iter();
    let cwd = PathBuf::from(strings.next()?);
    Some((strings.collect(), cwd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_payload_round_trips() {
        let args = vec![
            "note.md".to_string(),
            "--flag".to_string(),
            "سلام".to_string(),
        ];
        let payload = encode_payload(&args, Path::new("C:\\Users\\x\\Notes"));
        let (back, cwd) = decode_payload(&payload).unwrap();
        assert_eq!(back, args);
        assert_eq!(cwd, PathBuf::from("C:\\Users\\x\\Notes"));
    }

    #[test]
    fn no_arguments_is_just_the_folder() {
        let payload = encode_payload(&[], Path::new("D:\\"));
        let (args, cwd) = decode_payload(&payload).unwrap();
        assert!(args.is_empty());
        assert_eq!(cwd, PathBuf::from("D:\\"));
    }

    #[test]
    fn a_malformed_payload_is_refused() {
        assert_eq!(decode_payload(&[]), None);
        assert_eq!(decode_payload(&[0]), None, "no folder");
        assert_eq!(decode_payload(&[b'a' as u16]), None, "never closed");
        assert_eq!(parse_copydata(LPARAM(0)), None);
    }

    #[test]
    #[allow(unused_assignments)] // the reads happen through the pointer
    fn copydata_is_parsed_only_when_it_is_ours() {
        let payload = encode_payload(&["a.md".to_string()], Path::new("C:\\"));
        let mut data = COPYDATASTRUCT {
            dwData: MAGIC,
            cbData: (payload.len() * 2) as u32,
            lpData: payload.as_ptr() as *mut core::ffi::c_void,
        };
        let lparam = LPARAM(&mut data as *mut COPYDATASTRUCT as isize);
        let (args, cwd) = parse_copydata(lparam).unwrap();
        assert_eq!(args, ["a.md"]);
        assert_eq!(cwd, PathBuf::from("C:\\"));
        data.dwData = 0;
        assert_eq!(parse_copydata(lparam), None, "not our magic");
        data.dwData = MAGIC;
        data.cbData = 3;
        assert_eq!(parse_copydata(lparam), None, "odd byte count");
    }
}
