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

/// The same path in Windows extended-length form (`\\?\C:\\...`).
///
/// Plain Win32 paths refuse reserved device names (`CON.md`) and
/// strip trailing dots (`Work.`) before the filesystem is asked, so
/// a note that arrived with such a name (a zip, another program)
/// cannot even be read or renamed away through its plain path. The
/// extended form skips that parsing and names the file itself.
/// Only absolute paths can take the prefix; anything else, and
/// every path off Windows, comes back unchanged.
pub(crate) fn verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        // Only a path Win32 parsing would mangle needs the prefix;
        // every other path stays exactly as it was, so path
        // comparisons elsewhere never see two spellings of one file.
        let mangled = path.components().any(|part| {
            let name = part.as_os_str().to_string_lossy();
            name.ends_with('.')
                || name.ends_with(' ')
                || crate::model::names::is_reserved_device_name(
                    name.split('.').next().unwrap_or(""),
                )
        });
        if !mangled {
            return path.to_path_buf();
        }
        let text = path.to_string_lossy();
        if text.starts_with(r"\\?\") {
            return path.to_path_buf();
        }
        if let Some(rest) = text.strip_prefix(r"\\") {
            return PathBuf::from(format!(r"\\?\UNC\{rest}"));
        }
        let bytes = text.as_bytes();
        if bytes.len() > 2 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
            return PathBuf::from(format!(r"\\?\{}", text.replace('/', r"\")));
        }
    }
    path.to_path_buf()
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
