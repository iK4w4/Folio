//! The one system dialog Folio shows: a message box, for the failures
//! that happen when there is no Folio window to say it in — above all
//! a data folder Folio cannot write to, where the startup-error file
//! cannot be written either and silence would be the whole report.

use std::path::Path;

use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
};

use crate::sys::com::wide;
use crate::sys::window::Window;

/// Show a plain message box and wait for OK. `owner` is the Folio
/// window when there is one; before startup there is none.
pub fn message(owner: Option<Window>, title: &str, text: &str, error: bool) {
    let text = wide(text);
    let title = wide(title);
    let style = MB_OK
        | MB_SETFOREGROUND
        | if error {
            MB_ICONERROR | MB_TOPMOST
        } else {
            MB_ICONINFORMATION
        };
    // SAFETY: both strings are zero-closed and outlive the call. A
    // message box runs its own modal loop; callers use it only where
    // blocking is the point (startup failure, a dead graphics device).
    unsafe {
        MessageBoxW(
            owner.map(|window| window.0),
            windows::core::PCWSTR(text.as_ptr()),
            windows::core::PCWSTR(title.as_ptr()),
            style,
        );
    }
}

/// Whether `folder` can be written to, proven by writing: a probe file
/// with a temp name (so the startup sweep knows it if the process dies
/// mid-probe) is created and removed. The error is the system's own.
pub fn folder_writable(folder: &Path) -> std::io::Result<()> {
    let probe = folder.join(format!(
        ".tmp-{}-{:x}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        // Not a secret; only uniqueness inside the folder matters.
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0),
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// The startup failure, said out loud: what failed, the exact folder,
/// and the fix. Called when Folio cannot start — most importantly
/// when the folder beside the exe is read-only (Program Files, a
/// read-only USB stick, a protected folder), where writing
/// `folio-startup-error.txt` into that same folder also fails and the
/// old behaviour was a double-click and then nothing.
///
/// Folio never silently moves its data elsewhere: the fix offered is
/// the portable one, move the exe to a folder it can write to.
pub fn startup_failure(folder: &Path, error: &str) {
    let writable = folder_writable(folder);
    let text = match &writable {
        Err(cause) => format!(
            "Folio could not start because it cannot write to its folder:\n\n{}\n\n\
             Windows said: {cause}\n\n\
             Folio keeps its notes beside Folio.exe, so move Folio.exe to a \
             folder you can write to (your Documents or Desktop, for example) \
             and start it there. Nothing was moved or changed.",
            folder.display()
        ),
        Ok(()) => format!(
            "Folio could not start.\n\n{error}\n\n\
             Its folder is:\n{}\n\n\
             Details were written to folio-startup-error.txt and folio.log \
             in that folder, if they could be written.",
            folder.display()
        ),
    };
    message(None, "Folio", &text, true);
}

/// The graphics device died and bounded recovery could not bring it
/// back. The text on screen is the caller's to have saved first (the
/// draft mechanism); this only says what happened and what to do.
pub fn device_lost(owner: Option<Window>) {
    message(
        owner,
        "Folio",
        "The graphics device was reset and Folio could not recover its \
         window. Your text is kept in Folio's drafts.\n\n\
         Close Folio and start it again. If this keeps happening, update \
         or reinstall the graphics driver.",
        true,
    );
}
