//! The start of `Folio.exe`. It starts the program; if that fails, the
//! reason is already in the log and in `folio-startup-error.txt` beside the
//! exe, so it only has to say so by how it ends.

// No console window behind Folio in a release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    match folio::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}
