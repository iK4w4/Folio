//! Files dropped on the window (`WM_DROPFILES`): pictures to keep in
//! `Notes/assets/`, notes to import, and everything else refused by
//! name. This module only receives and classifies; what a drop does
//! to the open note is the app's decision.

use std::path::PathBuf;

use windows::Win32::Foundation::LPARAM;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES,
};

use crate::sys::pure::{self, DropKind};
use crate::sys::window::Window;

/// The message Windows sends when files are dropped. The app matches
/// on this in its message handler and hands `lparam` to [`parse`].
pub const DROP_MESSAGE: u32 = WM_DROPFILES;

/// One dropped file, classified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dropped {
    pub path: PathBuf,
    pub kind: DropKind,
}

/// Let the window receive dropped files. Call once the window exists
/// (in `opened`). Also allows the drop and copy-data messages through
/// the integrity-level filter, so dropping still works when Folio was
/// started elevated and Explorer was not — without this the drop is
/// silently refused by Windows, with no error anywhere.
pub fn accept_files(window: Window) {
    // SAFETY: plain calls on the program's own window.
    unsafe {
        DragAcceptFiles(window.0, true);
        for message in [WM_DROPFILES, WM_COPYDATA, 0x0049] {
            // 0x0049 is WM_COPYGLOBALDATA, sent alongside a drop.
            let _ = ChangeWindowMessageFilterEx(window.0, message, MSGFLT_ALLOW, None);
        }
    }
}

/// Stop receiving dropped files.
pub fn refuse_files(window: Window) {
    // SAFETY: plain call on the program's own window.
    unsafe { DragAcceptFiles(window.0, false) };
}

/// Read the paths out of a `WM_DROPFILES` `lparam`, classified.
/// At most [`MAX_DROPPED`] files are read — a drop of a whole drive
/// is a mistake, not an import — and the drop handle is always
/// finished, whatever the paths turn out to be.
pub fn parse(lparam: LPARAM) -> Vec<Dropped> {
    if lparam.0 == 0 {
        return Vec::new();
    }
    let drop = HDROP(lparam.0 as *mut core::ffi::c_void);
    // SAFETY: lparam of WM_DROPFILES is an HDROP for the length of the
    // message. DragQueryFileW with no buffer answers the count, and
    // with a file index and no buffer answers that path's length;
    // each path is then read into a buffer of exactly that length.
    // DragFinish runs on every path out.
    let dropped = unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None).min(MAX_DROPPED);
        let mut dropped = Vec::with_capacity(count as usize);
        for index in 0..count {
            let length = DragQueryFileW(drop, index, None);
            if length == 0 || length > 32_768 {
                continue;
            }
            let mut units = vec![0u16; length as usize + 1];
            let written = DragQueryFileW(drop, index, Some(&mut units));
            if written == 0 {
                continue;
            }
            units.truncate(written as usize);
            let path = PathBuf::from(String::from_utf16_lossy(&units));
            let kind = pure::drop_kind(&path);
            dropped.push(Dropped { path, kind });
        }
        dropped
    };
    // SAFETY: the handle came with the message and is finished once.
    unsafe { DragFinish(drop) };
    dropped
}

/// The most files one drop will read.
pub const MAX_DROPPED: u32 = 256;
