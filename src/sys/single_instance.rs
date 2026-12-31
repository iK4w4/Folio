//! One Folio per data folder. The first copy claims a named mutex
//! whose name is hashed from the data folder (`pure::mutex_name`);
//! a second launch for the same data folder finds
//! the first one's window and hands it the arguments it was launched
//! with, so opening a `.md` file lands in the Folio that is already
//! open. Two portable copies in different folders (a USB stick and a
//! local copy, say) claim different mutexes and run side by side,
//! each with its own library — the window handed to is matched by
//! the owning process's data folder (derived from its exe folder:
//! beside the exe for a portable copy, Documents\Folio for a
//! winget copy), never just by window class, so a note can never
//! land in the other copy's library. Matching the exe folder alone
//! never found a winget copy's window, whose data folder differs.
//!
//! The mutex is session-local (`Local\`): the same folder opened
//! from another logon session (fast user switching, RDP) is another
//! desktop and gets its own Folio. The one shared surface that
//! leaves is temp files, and the sweep can ask
//! [`temp_belongs_to_live_other`] before deleting one.
//!
//! The handover send has a timeout: a first copy that is hung (a
//! stuck frame, a modal drag) must not hang the second copy forever.
//! A handover that finally fails is said out loud with a message box
//! rather than vanishing — a double-clicked note that opens nothing
//! and explains nothing is the failure this module exists to avoid.
//!
//! The payload is UTF-16 strings closed by zeroes: the working folder
//! first, then each argument, then an empty string to end the list.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsIconic, SMTO_ABORTIFHUNG, SW_RESTORE,
    SendMessageTimeoutW, SetForegroundWindow, ShowWindow, WM_COPYDATA,
};
use windows::core::PWSTR;

use crate::sys::com::wide;
use crate::sys::pure;

/// Marks our payload among any other `WM_COPYDATA` traffic: "FOLI".
const MAGIC: usize = 0x464F_4C49;

/// How long one handover send waits for the first copy to answer.
/// With `SMTO_ABORTIFHUNG` a hung window answers at once with
/// failure; this bounds a merely slow one.
const SEND_TIMEOUT_MS: u32 = 1_000;

/// The claim on being the one Folio for a folder. Keep it for the
/// program's life; dropping it lets the next copy in.
pub struct Guard {
    mutex: HANDLE,
    folder: PathBuf,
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

impl Guard {
    /// The folder this claim is for.
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

/// What claiming the single instance found. "Already running" and
/// "could not claim at all" are different answers: the first hands
/// over and leaves quietly, the second is a failure to report.
pub enum Claim {
    /// This copy is the one Folio for the folder.
    First(Guard),
    /// Another Folio already holds the folder.
    AlreadyRunning,
    /// The mutex could not be created; the system's reason, in words.
    Failed(String),
}

/// Claim the single instance for `folder` (the data folder). Prefer this over [`claim`]: it is the folder the mutex
/// and the window match are hashed from, so a debug run with an
/// overridden data folder still claims the right library.
pub fn claim_for_folder(folder: &Path) -> Claim {
    // Claim the real folder, not its spelling: a launch through
    // a junction, symlink or 8.3 alias of the data folder must
    // find the copy already open on it, not open the same
    // library a second time under a different mutex.
    let folder = &crate::model::paths::canonical_folder(folder);
    let name = wide(&pure::mutex_name(folder));
    // SAFETY: the name is zero-closed and outlives the call.
    // CreateMutexW returns a handle even when the mutex already
    // exists; the last-error slot tells the two apart and must be
    // read at once, before any other call overwrites it.
    unsafe {
        match CreateMutexW(None, false, windows::core::PCWSTR(name.as_ptr())) {
            Ok(mutex) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(mutex);
                    Claim::AlreadyRunning
                } else {
                    Claim::First(Guard {
                        mutex,
                        folder: folder.to_path_buf(),
                    })
                }
            }
            Err(error) => Claim::Failed(error.to_string()),
        }
    }
}

/// Claim the single instance for this copy's data folder. `None` means
/// another Folio for this folder already holds it, or the claim
/// could not be made at all — hand over with [`send_to_first`] and
/// leave. Kept for callers that do not have the data folder yet;
/// [`claim_for_folder`] says which of the two happened.
pub fn claim() -> Option<Guard> {
    match claim_for_folder(&own_data_folder()) {
        Claim::First(guard) => Some(guard),
        Claim::AlreadyRunning | Claim::Failed(_) => None,
    }
}

/// This copy's data folder: beside the exe, or Documents\Folio
/// for a winget install.
fn own_data_folder() -> PathBuf {
    crate::model::paths::data_folder(&exe_folder(), crate::sys::shell::documents_dir().as_deref())
}

/// The folder the running exe is in, or the working folder when even
/// that cannot be asked.
fn exe_folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Hand `args` and the working folder `cwd` to the Folio already open
/// for `folder`, and ask Windows to bring its window forward. Says
/// whether the handover landed. The first copy may still be starting
/// (mutex claimed, window not yet made), so this waits a little —
/// bounded, always: each send times out, and the whole attempt ends
/// within a few seconds whatever the first copy is doing.
pub fn send_to_first_in(folder: &Path, args: &[String], cwd: &Path) -> bool {
    let folder = &crate::model::paths::canonical_folder(folder);
    let payload = encode_payload(args, cwd);
    // Bounded overall: retries for transient send failures end
    // by this deadline plus one in-flight send timeout.
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    for attempt in 0..20 {
        if std::time::Instant::now() >= deadline {
            break;
        }
        if let Some(window) = window_for_folder(folder) {
            let data = COPYDATASTRUCT {
                dwData: MAGIC,
                cbData: (payload.len() * 2) as u32,
                lpData: payload.as_ptr() as *mut core::ffi::c_void,
            };
            let mut answered = 0usize;
            // WM_COPYDATA must be sent, never posted: Windows copies
            // the payload into the other process during the call, and
            // the answer says whether it was taken. The timeout form
            // with ABORTIFHUNG: a hung first copy fails this at once
            // instead of hanging the second copy with it.
            // SAFETY: the payload and the structure outlive the call;
            // Windows copies what it needs during it.
            let sent = unsafe {
                SendMessageTimeoutW(
                    window,
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM(&data as *const COPYDATASTRUCT as isize),
                    SMTO_ABORTIFHUNG,
                    SEND_TIMEOUT_MS,
                    Some(&mut answered),
                )
            };
            if sent.0 != 0 && answered != 0 {
                // SAFETY: plain calls on the first copy's window.
                unsafe {
                    if IsIconic(window).as_bool() {
                        let _ = ShowWindow(window, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(window);
                }
                return true;
            }
            // Timeout/transient failure or answered-but-not-taken:
            // the first copy may still be starting or briefly
            // busy. Retry within the deadline; each pass
            // re-enumerates, so a destroyed window is not reused.
        }
        if attempt < 19 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    false
}

/// [`send_to_first_in`] for this copy's data folder. A handover that
/// fails is surfaced here with a message box naming the folder,
/// because the caller this shape exists for has no window of its own
/// and would otherwise leave in silence.
pub fn send_to_first(args: &[String], cwd: &Path) -> bool {
    let folder = own_data_folder();
    let landed = send_to_first_in(&folder, args, cwd);
    if !landed {
        crate::sys::dialog::message(
            None,
            "Folio",
            &format!(
                "Folio is already open from this folder, but it did not answer:\n\n{}\n\n\
                 Bring that Folio to the front, or close it and start Folio again.                  Nothing was opened.",
                folder.display()
            ),
            true,
        );
    }
    landed
}

/// The window of the Folio whose data lives in `folder`, if there
/// is one. Every `FolioWindow` is asked which process owns it and
/// where that process's exe lives; the owner's data folder is
/// derived from its exe folder (a winget owner's data is in
/// Documents, not beside its exe) and only an exact match counts,
/// so with two portable copies open the handover cannot land in
/// the wrong library. A window whose owner cannot be asked is
/// skipped, never guessed at.
fn window_for_folder(folder: &Path) -> Option<HWND> {
    let documents = crate::sys::shell::documents_dir();
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: the callback receives the vector pointer passed here
    // and only pushes to it while the call runs.
    unsafe {
        let _ = EnumWindows(
            Some(collect_folio_window),
            LPARAM(&mut windows as *mut Vec<HWND> as isize),
        );
    }
    windows.into_iter().find(|window| {
        process_folder_of_window(*window).is_some_and(|owner| {
            crate::model::paths::owner_matches_data_folder(&owner, folder, documents.as_deref())
        })
    })
}

unsafe extern "system" fn collect_folio_window(window: HWND, data: LPARAM) -> windows::core::BOOL {
    // SAFETY: data is the vector pointer `window_for_folder` passed,
    // alive for the whole enumeration.
    unsafe {
        let mut name = [0u16; 64];
        let written = GetClassNameW(window, &mut name);
        if written > 0 && String::from_utf16_lossy(&name[..written as usize]) == "FolioWindow" {
            let windows = &mut *(data.0 as *mut Vec<HWND>);
            windows.push(window);
        }
        windows::core::BOOL(1)
    }
}

/// The exe folder of the process that owns `window`.
fn process_folder_of_window(window: HWND) -> Option<PathBuf> {
    let mut pid = 0u32;
    // SAFETY: plain call; the pid slot is ours.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    process_exe_path(pid)?.parent().map(Path::to_path_buf)
}

/// Where a process's exe lives, asked with the least access Windows
/// allows. `None` when the process is gone or cannot be asked (a
/// different integrity level, say).
fn process_exe_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is closed on every path out; the buffer and
    // its length slot are ours, and the length is read back before
    // the buffer is touched.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut units = vec![0u16; 32_768];
        let mut length = units.len() as u32;
        let asked = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(units.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        asked.ok()?;
        units.truncate(length as usize);
        Some(PathBuf::from(String::from_utf16_lossy(&units)))
    }
}

/// Whether a temp file name belongs to another Folio that is still
/// running. The startup sweep asks this before deleting: with two
/// portable copies (or two sessions of one folder) a temp in a shared
/// place — the Documents backup folder above all — may be a write in
/// flight, not a leftover. A name that is not a Folio temp, our own
/// temp, and a dead owner's temp all answer `false` (sweepable by
/// the caller's own rules).
pub fn temp_belongs_to_live_other(name: &str) -> bool {
    let Some(pid) = pure::temp_owner_pid(name) else {
        return false;
    };
    pid != std::process::id() && process_is_alive(pid)
}

/// Whether a process with this id exists and can be asked about. A
/// process that exists but refuses the question (another session or
/// integrity level) counts as alive: leaving its temp is the safe
/// side to err on.
fn process_is_alive(pid: u32) -> bool {
    // SAFETY: the handle, when granted, is closed at once.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(process) => {
                let _ = CloseHandle(process);
                true
            }
            Err(error) => {
                // ERROR_ACCESS_DENIED (5): it exists, we may not ask.
                // Anything else (no such process, above all) is dead.
                error.code().0 as u32 & 0xFFFF == 5
            }
        }
    }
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
