//! Asking Windows to open things, and asking it where the user's folders
//! are. The known-folder answers follow the user when Documents or
//! Downloads has been moved (OneDrive, another drive) — never guess them
//! from the profile path.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_Downloads, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, PCWSTR, w};

use crate::sys::com::{pcw16, wide};

/// Open a link in the user's browser (or mail program). Only `http`,
/// `https` and `mailto` are opened — a note is untrusted text, and
/// handing the shell an arbitrary scheme would let a link launch
/// programs. Says whether Windows took it.
pub fn open_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:"))
    {
        return false;
    }
    execute(url.trim())
}

/// Open a folder in Explorer. Says whether Windows took it.
pub fn open_folder(path: &Path) -> bool {
    let units: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    execute_wide(&units)
}

fn execute(target: &str) -> bool {
    execute_wide(&wide(target))
}

fn execute_wide(target: &[u16]) -> bool {
    // SAFETY: plain call; both strings outlive it.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            pcw16(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW answers with a fake instance handle: above 32 means
    // it worked, 32 and below is an error code wearing a handle's clothes.
    result.0 as isize > 32
}

/// Ask the person to pick a folder with the standard Windows
/// dialog. `None` when they cancel (or the dialog cannot be made):
/// cancelling is not an error worth a message.
pub fn pick_folder() -> Option<PathBuf> {
    pick(true)
}

/// Ask the person to pick one existing file with the standard
/// Windows dialog. `None` on cancel, as [`pick_folder`].
pub fn pick_file() -> Option<PathBuf> {
    pick(false)
}

fn pick(folder: bool) -> Option<PathBuf> {
    // SAFETY: COM is initialised on this (the window) thread at
    // startup. The dialog is modal to no owner window; the result
    // item's path string is copied out and freed with
    // CoTaskMemFree exactly once, as the API requires. A cancel
    // answers an error HRESULT from Show, which is simply None.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut options = dialog.GetOptions().ok()?;
        options |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
        if folder {
            options |= FOS_PICKFOLDERS;
        } else {
            options |= FOS_FILEMUSTEXIST;
        }
        dialog.SetOptions(options).ok()?;
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        text.filter(|text| !text.is_empty()).map(PathBuf::from)
    }
}

/// The user's Documents folder, wherever Windows keeps it.
pub fn documents_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Documents)
}

/// The user's Downloads folder, wherever Windows keeps it.
pub fn downloads_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Downloads)
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the shell allocates the path string; it is copied out and
    // freed with CoTaskMemFree exactly once, as the API requires.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const core::ffi::c_void));
        text.filter(|text| !text.is_empty()).map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_links_are_opened() {
        assert!(!open_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!open_url("javascript:alert(1)"));
        assert!(!open_url("ms-msdt:/id PCWDiagnostic"));
        assert!(!open_url(""));
    }

    #[test]
    fn the_known_folders_are_found() {
        // A profile with no Documents/Downloads (a build server, say)
        // has nothing to assert; where they exist they are absolute.
        if let Some(documents) = documents_dir() {
            assert!(documents.is_absolute(), "{documents:?}");
        } else {
            eprintln!("skipped: no Documents folder in this profile");
        }
        if let Some(downloads) = downloads_dir() {
            assert!(downloads.is_absolute(), "{downloads:?}");
        } else {
            eprintln!("skipped: no Downloads folder in this profile");
        }
    }
}
