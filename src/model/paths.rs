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

/// True when `folder` is a winget portable install folder
/// (`...\Microsoft\WinGet\Packages\<id>_...`). Winget owns that
/// folder: uninstall deletes it whole, so nothing the user owns may
/// live there.
pub fn is_winget_install(folder: &Path) -> bool {
    // Split on both separators by hand: the tests name Windows
    // paths on any host, where `components` would not split them.
    let parts: Vec<String> = folder
        .to_string_lossy()
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| part.to_ascii_lowercase())
        .collect();
    parts
        .windows(3)
        .any(|w| w == ["microsoft", "winget", "packages"])
}

/// Where the data lives for an exe in `exe_folder`: beside the exe,
/// as always, except a winget install, which keeps it in
/// `Documents\Folio` so `winget uninstall` cannot take the notes.
pub fn data_folder_for(exe_folder: &Path, documents: Option<&Path>) -> PathBuf {
    if is_winget_install(exe_folder)
        && let Some(documents) = documents
    {
        return documents.join("Folio");
    }
    exe_folder.to_path_buf()
}

/// `data_folder_for` with the real Documents folder, falling back to
/// `%LOCALAPPDATA%\Folio` (also outside winget's folder) when Windows
/// reports no Documents.
pub fn data_folder(exe_folder: &Path, documents: Option<&Path>) -> PathBuf {
    let folder = data_folder_for(exe_folder, documents);
    if folder == exe_folder
        && is_winget_install(exe_folder)
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
        && !local.is_empty()
    {
        return PathBuf::from(local).join("Folio");
    }
    folder
}

/// Copy data an older winget copy kept beside its exe into the safe
/// folder. Copy, never move, and never overwrite: anything already
/// in the safe folder wins, and the originals stay until winget
/// removes them. Best effort per file; returns how many files moved.
pub fn migrate_data(from: &Path, to: &Path) -> usize {
    if from == to {
        return 0;
    }
    let mut copied = 0;
    copy_tree(from, to, true, &mut copied);
    copied
}

fn copy_tree(from: &Path, to: &Path, top: bool, copied: &mut usize) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        // The program and its update machinery are not data.
        if top
            && (lower == "folio.exe" || lower.starts_with("folio.exe.") || lower == "folio-update")
        {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let dest = to.join(&name);
        if kind.is_dir() {
            if std::fs::create_dir_all(&dest).is_ok() {
                copy_tree(&entry.path(), &dest, false, copied);
            }
        } else if kind.is_file()
            && !dest.exists()
            && std::fs::create_dir_all(to).is_ok()
            && std::fs::copy(entry.path(), &dest).is_ok()
        {
            *copied += 1;
        }
    }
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
    #[test]
    fn a_winget_install_keeps_its_data_in_documents() {
        let winget = Path::new(
            r"C:\Users\a\AppData\Local\Microsoft\WinGet\Packages\iK4w4.Folio_Microsoft.Winget.Source_8wekyb3d8bbwe",
        );
        assert!(is_winget_install(winget));
        assert!(is_winget_install(Path::new(
            r"c:\users\a\appdata\local\microsoft\winget\packages\x"
        )));
        assert!(!is_winget_install(Path::new(r"C:\Tools\Folio")));
        assert!(!is_winget_install(Path::new(r"C:\Microsoft\WinGet\Links")));
        let documents = Path::new(r"C:\Users\a\Documents");
        assert_eq!(
            data_folder_for(winget, Some(documents)),
            documents.join("Folio")
        );
        // No Documents known: beside the exe, never a guess.
        assert_eq!(data_folder_for(winget, None), winget);
        // A portable copy is untouched by all of this.
        let portable = Path::new(r"D:\Folio");
        assert_eq!(data_folder_for(portable, Some(documents)), portable);
    }

    #[test]
    fn migration_copies_data_once_and_never_overwrites() {
        let base =
            std::env::temp_dir().join(format!("folio-winget-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let from = base.join("from");
        let to = base.join("to");
        std::fs::create_dir_all(from.join("Notes").join("Work")).unwrap();
        std::fs::write(from.join("Notes").join("Work").join("a.md"), "note").unwrap();
        std::fs::write(from.join("settings.json"), "{}").unwrap();
        std::fs::write(from.join("Folio.exe"), "exe").unwrap();
        std::fs::create_dir_all(to.join("Notes")).unwrap();
        std::fs::write(to.join("settings.json"), "mine").unwrap();

        assert_eq!(migrate_data(&from, &to), 1, "only the note is new");
        assert_eq!(
            std::fs::read_to_string(to.join("Notes").join("Work").join("a.md")).unwrap(),
            "note"
        );
        assert_eq!(
            std::fs::read_to_string(to.join("settings.json")).unwrap(),
            "mine",
            "existing data wins"
        );
        assert!(!to.join("Folio.exe").exists());
        assert!(
            from.join("Notes").join("Work").join("a.md").exists(),
            "copy, not move"
        );
        assert_eq!(migrate_data(&from, &to), 0, "second run copies nothing");
        assert_eq!(migrate_data(&to, &to), 0);
        let _ = std::fs::remove_dir_all(&base);
    }
}
