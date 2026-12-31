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

/// True when `folder` is a winget portable install folder. That is
/// the package folder (`...\Microsoft\WinGet\Packages\<id>_...`,
/// or the machine-wide `Program Files\WinGet\Packages\...`) and
/// also the links folder (`...\Microsoft\WinGet\Links`), where
/// winget puts the `Folio.exe` link a launch can resolve through.
/// Winget owns both: uninstall deletes them, so nothing the user
/// owns may live there.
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
        .windows(2)
        .any(|w| w == ["winget", "packages"] || w == ["winget", "links"])
}

/// Whether the Folio whose exe lives in `owner_exe_folder` is the
/// one whose data lives in `data_folder`. A portable copy's two
/// folders are one; a winget copy's exe folder is winget's while
/// its data is in Documents, so the single-instance window match
/// must compare data folders, not exe folders, or a second winget
/// launch never finds the first one's window.
pub fn owner_matches_data_folder(
    owner_exe_folder: &Path,
    wanted_data: &Path,
    documents: Option<&Path>,
) -> bool {
    same_folder(owner_exe_folder, wanted_data)
        || same_folder(&data_folder(owner_exe_folder, documents), wanted_data)
}

/// The folder itself, with every alias spelling resolved: a
/// junction, a symlink, an 8.3 short name or a substituted drive
/// naming the data folder canonicalises to the one real folder,
/// so two launches through different spellings claim the same
/// single instance instead of opening the same library twice.
/// A folder that cannot be canonicalised (not created yet, a
/// share that will not answer) keeps its given spelling.
pub fn canonical_folder(folder: &Path) -> PathBuf {
    std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// Folder equality as Windows sees it: case, separator spelling, a
/// trailing separator and the `\\?\` prefix do not make two
/// folders, and neither do alias spellings (junction, symlink,
/// 8.3) of one real folder when both sides exist to resolve.
fn same_folder(a: &Path, b: &Path) -> bool {
    if let (Ok(a_real), Ok(b_real)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        // Canonical forms still differ in case and prefix
        // spelling across spellings of one folder; compare them
        // with the same normalisation as the raw paths.
        return normal_folder(&a_real) == normal_folder(&b_real);
    }
    normal_folder(a) == normal_folder(b)
}

fn normal_folder(folder: &Path) -> String {
    let text = folder
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.trim_end_matches('\\').to_string()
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

/// The marker left in the data folder once migration from beside
/// the exe has run, so it runs once and never again: without it,
/// every launch re-copied anything missing, and a note the user
/// deleted from Documents came back from the stale copy beside the
/// exe for as long as winget kept that folder.
pub const MIGRATED_MARKER: &str = ".folio-migrated";

/// The data folders Folio itself makes beside the exe. Migration
/// copies these, and only these: anything else in a winget folder
/// is winget's or the user's own stray file, not Folio data.
/// (`Notes/assets/` and `Notes/Archive/` ride inside `Notes/`.)
const MIGRATE_DIRS: [&str; 5] = ["Notes", "Trash", "Drafts", "History", "Exports"];

/// The data files Folio itself makes beside the exe.
const MIGRATE_FILES: [&str; 13] = [
    "settings.json",
    "settings.previous.json",
    "pins.json",
    "folders.json",
    "trash.json",
    "drafts.json",
    "All Notes.txt",
    "All Notes.previous.txt",
    "All Notes.before-heal.txt",
    "folio-window.txt",
    "folio.log",
    "folio.log.old",
    "folio-startup-error.txt",
];

/// Copy data an older winget copy kept beside its exe into the safe
/// folder, once. Copy, never move, and never overwrite: anything
/// already in the safe folder wins, and the originals stay until
/// winget removes them. Each file lands by temp-then-rename, so a
/// copy cut off half way never sits at the real name looking whole
/// (and then winning over the good original on every later launch).
/// When the copy finishes with no failures the marker is written
/// and later launches skip migration entirely; a failure leaves no
/// marker, so the next launch tries the missing files again. A
/// user who already migrated under an older version has no marker:
/// they get one last missing-only copy, then the marker. Returns
/// how many files were copied.
pub fn migrate_data(from: &Path, to: &Path) -> usize {
    if from == to || to.join(MIGRATED_MARKER).symlink_metadata().is_ok() {
        return 0;
    }
    if std::fs::create_dir_all(to).is_err() {
        return 0;
    }
    let mut copied = 0;
    let mut failed = 0;
    // A metadata error other than NotFound is not "nothing to
    // migrate": treating it as success would write the marker and
    // strand the originals when winget removes the old folder.
    for name in MIGRATE_DIRS {
        let source = from.join(name);
        match std::fs::symlink_metadata(&source) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
                copy_tree(&source, &to.join(name), &mut copied, &mut failed);
            }
            // Exists but is a link/wrong type: uncopied data
            // must block the marker, not read as absence.
            Ok(_) => failed += 1,
            Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => failed += 1,
        }
    }
    for name in MIGRATE_FILES {
        let source = from.join(name);
        match std::fs::symlink_metadata(&source) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                copy_missing(&source, &to.join(name), &mut copied, &mut failed);
            }
            // Exists but is a link/wrong type: uncopied data
            // must block the marker, not read as absence.
            Ok(_) => failed += 1,
            Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => failed += 1,
        }
    }
    if failed == 0 {
        // Create-new: two launches racing here both copied the same
        // missing files atomically; the loser just finds the marker.
        use std::io::Write;
        if let Ok(mut marker) = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to.join(MIGRATED_MARKER))
        {
            let _ = marker
                .write_all(b"Migrated from beside Folio.exe. Delete this file to migrate again.\n");
            let _ = marker.sync_all();
        }
    }
    copied
}

fn copy_tree(from: &Path, to: &Path, copied: &mut usize, failed: &mut usize) {
    let Ok(entries) = std::fs::read_dir(from) else {
        *failed += 1;
        return;
    };
    if std::fs::create_dir_all(to).is_err() {
        *failed += 1;
        return;
    }
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                // An entry that cannot be read may be a note:
                // count it, so the marker waits for a clean pass.
                *failed += 1;
                continue;
            }
        };
        let name = entry.file_name();
        // A staged-write temp is a write that never landed; copying
        // it would plant a truncated file in the safe folder.
        if crate::model::atomic::is_temp_name(&name.to_string_lossy()) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            *failed += 1;
            continue;
        };
        if kind.is_symlink() {
            // The link target may hold the only copy.
            *failed += 1;
            continue;
        }
        let dest = to.join(&name);
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest, copied, failed);
        } else if kind.is_file() {
            copy_missing(&entry.path(), &dest, copied, failed);
        } else {
            *failed += 1;
        }
    }
}

/// `Ok(true)`: the name holds a readable regular file, so the
/// migrated copy is really there. `Ok(false)`: the name is free.
/// Anything else (a folder, a link, an unreadable file, a metadata
/// error) must block the marker: assuming it is valid data could
/// strand the readable source forever.
fn readable_destination(path: &Path) -> std::io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            std::fs::File::open(verbatim(path)).map(|_| true)
        }
        Ok(_) => Err(std::io::Error::other(
            "migration destination is not a regular file",
        )),
        Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(cause) => Err(cause),
    }
}

/// Copy one file only when the destination name is free, landing
/// through a temp beside it so the real name only ever holds the
/// whole file.
fn copy_missing(from: &Path, to: &Path, copied: &mut usize, failed: &mut usize) {
    match readable_destination(to) {
        Ok(true) => return,
        Ok(false) => {}
        Err(_) => {
            *failed += 1;
            return;
        }
    }
    let Some(parent) = to.parent() else {
        *failed += 1;
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        *failed += 1;
        return;
    }
    let temp = parent.join(crate::model::atomic::temp_name());
    let landed = (|| -> std::io::Result<()> {
        let mut input = std::fs::File::open(verbatim(from))?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        std::io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        drop(input);
        // The destination may have appeared while copying (the
        // other racing launch); what is there wins, as always.
        // The publish is no-replace, so a destination appearing
        // even after this check is kept, never overwritten.
        if readable_destination(to)? {
            let _ = std::fs::remove_file(&temp);
            return Ok(());
        }
        match crate::model::atomic::publish_new(
            &temp,
            to,
            crate::model::atomic::RENAME_BUDGET_FULL_MS,
        ) {
            Ok(()) => Ok(()),
            Err(cause) if cause.kind == crate::error::Kind::NameExists => {
                // Losing racer: remove only our duplicate temp.
                let _ = std::fs::remove_file(&temp);
                Ok(())
            }
            Err(cause) => Err(std::io::Error::other(cause.message)),
        }
    })();
    match landed {
        Ok(()) => match readable_destination(to) {
            Ok(true) => *copied += 1,
            Ok(false) | Err(_) => *failed += 1,
        },
        Err(_) => {
            let _ = std::fs::remove_file(&temp);
            *failed += 1;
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
        // The links folder a winget launch resolves through, and
        // the machine-wide package root, are winget's too.
        assert!(is_winget_install(Path::new(
            r"C:\Users\a\AppData\Local\Microsoft\WinGet\Links"
        )));
        assert!(is_winget_install(Path::new(
            r"C:\Program Files\WinGet\Packages\iK4w4.Folio_x"
        )));
        assert!(!is_winget_install(Path::new(r"C:\WinGet")));
        assert!(!is_winget_install(Path::new(
            r"C:\Tools\WinGetTools\Packages"
        )));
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
        assert!(to.join(MIGRATED_MARKER).is_file(), "marker written");
        // Once only: a note deleted from the safe folder stays
        // deleted, even though the stale original still sits beside
        // the exe, and a new stray beside the exe is not pulled in.
        std::fs::remove_file(to.join("Notes").join("Work").join("a.md")).unwrap();
        std::fs::write(from.join("Notes").join("late.md"), "late").unwrap();
        std::fs::write(from.join("random.txt"), "not folio data").unwrap();
        assert_eq!(migrate_data(&from, &to), 0, "second run copies nothing");
        assert!(!to.join("Notes").join("Work").join("a.md").exists());
        assert!(!to.join("Notes").join("late.md").exists());
        assert!(!to.join("random.txt").exists(), "only known data migrates");
        assert_eq!(migrate_data(&to, &to), 0);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn source_metadata_errors_leave_migration_to_retry() {
        let base = std::env::temp_dir().join(format!(
            "folio-winget-migrate-metadata-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        // NUL fails metadata with InvalidInput, not NotFound, on
        // both Windows and Unix.
        let from = base.join("bad\0source");
        let to = base.join("to");
        assert_eq!(migrate_data(&from, &to), 0);
        assert!(!to.join(MIGRATED_MARKER).exists());
        let from = base.join("from");
        std::fs::create_dir_all(from.join("Notes")).unwrap();
        std::fs::write(from.join("Notes").join("a.md"), "note").unwrap();
        assert_eq!(migrate_data(&from, &to), 1);
        assert!(to.join(MIGRATED_MARKER).is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_non_file_destination_blocks_the_migration_marker() {
        let base = std::env::temp_dir().join(format!(
            "folio-winget-migrate-destination-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let from = base.join("from");
        let to = base.join("to");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("settings.json"), "source").unwrap();
        std::fs::create_dir_all(to.join("settings.json")).unwrap();
        assert_eq!(migrate_data(&from, &to), 0);
        assert!(!to.join(MIGRATED_MARKER).exists());
        assert!(from.join("settings.json").is_file(), "source left alone");
        std::fs::remove_dir(to.join("settings.json")).unwrap();
        assert_eq!(migrate_data(&from, &to), 1);
        assert_eq!(
            std::fs::read_to_string(to.join("settings.json")).unwrap(),
            "source"
        );
        assert!(to.join(MIGRATED_MARKER).is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn an_alias_spelling_is_the_same_folder() {
        // A link naming the data folder (a junction or symlink
        // on Windows, an 8.3 name likewise) must resolve to the
        // one real folder, or two launches through the two
        // spellings would open the same library twice.
        let base = std::env::temp_dir().join(format!("folio-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let alias = base.join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        assert_eq!(canonical_folder(&alias), canonical_folder(&real));
        assert!(same_folder(&alias, &real));
        assert!(owner_matches_data_folder(&alias, &real, None));
        // A folder that does not exist keeps its spelling.
        let missing = base.join("missing");
        assert_eq!(canonical_folder(&missing), missing);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_winget_window_is_matched_by_its_data_folder() {
        let documents = Path::new(r"C:\Users\a\Documents");
        let data = documents.join("Folio");
        for owner in [
            r"C:\Users\a\AppData\Local\Microsoft\WinGet\Packages\iK4w4.Folio_x",
            r"C:\Users\a\AppData\Local\Microsoft\WinGet\Links",
            r"C:\Program Files\WinGet\Packages\iK4w4.Folio_x",
        ] {
            assert!(
                owner_matches_data_folder(Path::new(owner), &data, Some(documents)),
                "{owner}"
            );
        }
        // Portable: exe folder is the data folder, spelling aside.
        assert!(owner_matches_data_folder(
            Path::new(r"d:\folio\"),
            Path::new(r"D:\Folio"),
            Some(documents)
        ));
        // Another portable copy never matches.
        assert!(!owner_matches_data_folder(
            Path::new(r"E:\Folio"),
            &data,
            Some(documents)
        ));
        assert!(!owner_matches_data_folder(
            Path::new(r"E:\Folio"),
            Path::new(r"D:\Folio"),
            Some(documents)
        ));
    }
}
