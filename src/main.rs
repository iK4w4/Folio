//! The start of `Folio.exe`. It starts the program; if that fails, the
//! reason is in the log and in `folio-startup-error.txt` beside the
//! exe — and, because a folder Folio cannot write to swallows both of
//! those too, it is also said in a message box naming the folder and
//! the fix. A double-click must never answer with silence.

// No console window behind Folio in a release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    folio::sys::timing::mark("main");
    match folio::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            #[cfg(windows)]
            {
                let folder = std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
                    .unwrap_or_else(|| std::path::PathBuf::from("."));
                folio::sys::dialog::startup_failure(&folder, &error.to_string());
            }
            #[cfg(not(windows))]
            eprintln!("Folio could not start: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
