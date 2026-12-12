//! Where Folio keeps everything: the folder the program itself is in.

use std::path::{Path, PathBuf};

use crate::error::{Error, Kind, Result};

/// The folder Folio keeps its files in: the one `Folio.exe` is in.
///
/// A debug build honours `FOLIO_APP_DIR`, so tests and development runs
/// never touch real notes. A release exe never does: a stray variable must
/// not make a user's notes look gone.
pub fn program_folder() -> Result<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(dir) = std::env::var_os("FOLIO_APP_DIR")
        && !dir.to_string_lossy().trim().is_empty()
    {
        return Ok(PathBuf::from(dir));
    }
    let exe = std::env::current_exe()
        .map_err(|cause| Error::caused(Kind::Io, "cannot find where Folio.exe is", cause))?;
    exe.parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .ok_or_else(|| Error::internal("Folio.exe has no folder of its own"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test for both questions: the override is a setting of the whole
    // process, so no other test may read the folder while it is set.
    #[test]
    fn the_folder_is_where_the_program_is_and_only_a_debug_build_follows_an_override() {
        let exe = std::env::current_exe().unwrap();
        let folder = program_folder().unwrap();
        assert!(
            folder.join(exe.file_name().unwrap()).exists(),
            "{}",
            folder.display()
        );

        let wanted = std::env::temp_dir().join("folio-tests-override");
        // SAFETY: no other thread reads the environment while it is changed,
        // which is why both questions are asked in this one test.
        let (got, blank) = unsafe {
            std::env::set_var("FOLIO_APP_DIR", &wanted);
            let got = program_folder();
            std::env::set_var("FOLIO_APP_DIR", "   ");
            let blank = program_folder();
            std::env::remove_var("FOLIO_APP_DIR");
            (got, blank)
        };

        if cfg!(debug_assertions) {
            assert_eq!(got.unwrap(), wanted, "a debug build follows the override");
        } else {
            assert_eq!(
                got.unwrap(),
                exe.parent().unwrap(),
                "a release exe never follows it"
            );
        }
        assert_ne!(
            blank.unwrap(),
            PathBuf::from("   "),
            "a blank override is none"
        );
    }
}
