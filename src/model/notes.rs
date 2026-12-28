//! Scanning the Notes folder: root files first, then subfolders in
//! sorted order, links never followed. A hand-placed `Root` folder
//! holds root notes. When two notes share a bare name, the first
//! copy in scan order is the real one and later copies are flagged.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::{Error, Kind, Result};
use crate::model::decode::decode_note_bytes;
use crate::model::fnv::fnv1a_hex;
use crate::model::names::{
    ARCHIVE_FOLDER, MAX_CONTENT_BYTES, clean_folder_name, created_moment_from_name,
    is_safe_bare_md_name, name_identity,
};
use crate::model::registries::pin_matches;
use crate::model::time::Moment;

/// One note, as the library holds it.
#[derive(Debug, Clone)]
pub struct Note {
    /// Empty for a root note, otherwise the subfolder name.
    pub folder: String,
    pub file_name: String,
    pub content: String,
    pub created_at: String,
    pub modified_at: String,
    pub created: Moment,
    pub modified: Moment,
    pub pinned: bool,
    pub size_bytes: u64,
    /// Hash of the content as read; handed back on save so a change
    /// underneath the editor is caught.
    pub content_hash: String,
    /// Why the note cannot be edited as it stands: "unreadable",
    /// "too_large", "duplicate_name" or "invalid_name" (an unsafe
    /// bare name or folder, repaired by renaming). A note with a
    /// load error is shown read-only and never written into the
    /// backup.
    pub load_error: Option<String>,
    /// False when the bare name is unsafe or a duplicate; repairing
    /// the name fixes it.
    pub name_valid: bool,
    /// The file uses an older text format; saving rewrites it in
    /// the standard format.
    pub needs_transcode: bool,
    /// When the note was moved to Trash; only the trash listing
    /// fills this in.
    pub trashed_at: Option<String>,
}

impl Note {
    /// The note's identity key: folder, newline, file name.
    pub fn key(&self) -> String {
        format!("{}\n{}", self.folder, self.file_name)
    }

    /// The note's identity as a pair: (folder, file name).
    pub fn id(&self) -> (String, String) {
        (self.folder.clone(), self.file_name.clone())
    }

    /// Read-only in the editor: any load error, including an
    /// unsafe name or folder, blocks editing until it is fixed.
    pub fn is_read_only(&self) -> bool {
        self.load_error.is_some() || !self.name_valid
    }

    /// The name or folder is unsafe or duplicated and the Repair
    /// action applies.
    pub fn repair_needed(&self) -> bool {
        !self.name_valid
    }

    /// In the Archive folder: hidden from the main scope, still
    /// a plain note on disk.
    pub fn is_archived(&self) -> bool {
        self.folder.eq_ignore_ascii_case(ARCHIVE_FOLDER)
    }
}

/// Is this folder label one Folio can save into? Empty (root) or
/// a clean folder name that is not the reserved Root label.
pub fn is_safe_folder_label(folder: &str) -> bool {
    folder.is_empty()
        || (!folder.eq_ignore_ascii_case("root")
            && clean_folder_name(folder).as_deref() == Some(folder))
}

/// One folder row: its name and how many notes sit directly in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    pub name: String,
    pub count: usize,
}

/// True when the path is a link (a junction counts as one).
pub(crate) fn is_symlink_path(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

/// Case-insensitive `.md` check: `NOTE.MD` is a note too.
pub(crate) fn has_md_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

/// The folder label a Notes subfolder name maps to: a hand-placed
/// `Root` directory holds root notes, so its label is empty.
pub fn folder_label_for(dir_name: &str) -> String {
    if dir_name.eq_ignore_ascii_case("root") {
        String::new()
    } else {
        dir_name.to_string()
    }
}

pub(crate) fn moment_of(time: SystemTime) -> Moment {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => Moment::from_unix(since.as_secs() as i64, since.subsec_nanos() / 100),
        Err(before) => {
            // Before the epoch the fraction counts back from the
            // whole second below: half a second before is
            // -1 second plus half, not 0 plus half.
            let since = before.duration();
            let units = since.subsec_nanos() / 100;
            if units == 0 {
                Moment::from_unix(-(since.as_secs() as i64), 0)
            } else {
                Moment::from_unix(-(since.as_secs() as i64) - 1, 10_000_000 - units)
            }
        }
    }
}

/// The result of reading one note file.
pub(crate) struct NoteRead {
    pub content: String,
    pub load_error: Option<String>,
    pub needs_transcode: bool,
    pub size_bytes: u64,
    /// The open file's own facts (times included), when it opened:
    /// the scan takes created/modified from here instead of
    /// stat-ing every entry a second time.
    pub metadata: Option<fs::Metadata>,
}

/// Read one note file with a size guard and decoding. The file is
/// measured before it is read: anything over the cap comes back
/// flagged `too_large` with no body read at all, and a read failure
/// comes back flagged `unreadable` with an empty body, never as a
/// silently empty note.
pub(crate) fn read_note_file(path: &Path) -> NoteRead {
    use std::io::Read;
    let unreadable = |size_bytes, metadata| NoteRead {
        content: String::new(),
        load_error: Some("unreadable".to_string()),
        needs_transcode: false,
        size_bytes,
        metadata,
    };
    let mut file = match fs::File::open(crate::model::paths::verbatim(path)) {
        Ok(file) => file,
        Err(_) => return unreadable(0, None),
    };
    let metadata = match file.metadata() {
        Ok(meta) => meta,
        Err(_) => return unreadable(0, None),
    };
    let size_bytes = metadata.len();
    if size_bytes > MAX_CONTENT_BYTES as u64 {
        return NoteRead {
            content: String::new(),
            load_error: Some("too_large".to_string()),
            needs_transcode: false,
            size_bytes,
            metadata: Some(metadata),
        };
    }
    // Read at most one byte past the cap from the open handle, so
    // a file that grows between the measure and the read is
    // flagged, never read whole.
    // Sized from the measure above: an unsized read grows from a
    // few dozen bytes, re-reading and reallocating several times
    // per note, which the scan pays for every file in the library.
    // One byte past the measured size still catches growth.
    let mut bytes = Vec::with_capacity((size_bytes as usize).saturating_add(1));
    match file
        .by_ref()
        .take(MAX_CONTENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
    {
        Ok(_) if bytes.len() > MAX_CONTENT_BYTES => NoteRead {
            content: String::new(),
            load_error: Some("too_large".to_string()),
            needs_transcode: false,
            size_bytes: size_bytes.max(bytes.len() as u64),
            metadata: Some(metadata),
        },
        Ok(_) => {
            let (content, needs_transcode) = decode_note_bytes(&bytes);
            NoteRead {
                content,
                load_error: None,
                needs_transcode,
                size_bytes,
                metadata: Some(metadata),
            }
        }
        Err(_) => unreadable(size_bytes, Some(metadata)),
    }
}

/// Is `file_name` taken in `dir`, by identity (case and
/// normalisation) or by anything at all sitting at that exact
/// path — a folder, a broken link, a file of another kind?
pub(crate) fn name_taken_in_dir(dir: &Path, file_name: &str) -> bool {
    if dir.join(file_name).symlink_metadata().is_ok() {
        return true;
    }
    let wanted = name_identity(file_name);
    if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(dir)) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name_identity(name) == wanted
            {
                return true;
            }
        }
    }
    false
}

/// Build one Note from a `.md` file on disk. The caller has checked
/// the path is a real file with a `.md` ending.
pub(crate) fn note_from_path(
    path: &Path,
    file_name: &str,
    folder: String,
    metadata: Option<fs::Metadata>,
    pins: &HashSet<String>,
) -> Note {
    let read = read_note_file(path);
    // The open file's facts win; the caller's copy is the fallback
    // for a file that could not be opened at all.
    let metadata = read.metadata.as_ref().or(metadata.as_ref());
    // The name prefix is the stable creation time; the file's own
    // times are only a fallback for names without one, and the
    // modified time stands in when there is no birth time, never
    // the scan's "now", which would re-date the note every scan.
    let created = created_moment_from_name(file_name)
        .or_else(|| {
            metadata.and_then(|meta| {
                meta.created()
                    .ok()
                    .or_else(|| meta.modified().ok())
                    .map(moment_of)
            })
        })
        .unwrap_or_else(Moment::now);
    let modified = metadata
        .and_then(|meta| meta.modified().ok())
        .map(moment_of)
        .unwrap_or_else(Moment::now);
    let name_ok = is_safe_bare_md_name(file_name);
    let folder_ok = is_safe_folder_label(&folder);
    let mut load_error = read.load_error;
    if (!name_ok || !folder_ok) && load_error.is_none() {
        // Editable-but-unsaveable is the one state that loses
        // text: an unsafe name or folder is read-only with a
        // Repair path, exactly like a duplicate.
        load_error = Some("invalid_name".to_string());
    }
    Note {
        pinned: pin_matches(pins, &folder, file_name),
        content_hash: fnv1a_hex(read.content.as_bytes()),
        file_name: file_name.to_string(),
        folder,
        content: read.content,
        created_at: created.rfc3339(),
        modified_at: modified.rfc3339(),
        created,
        modified,
        size_bytes: read.size_bytes,
        load_error,
        name_valid: name_ok && folder_ok,
        needs_transcode: read.needs_transcode,
        trashed_at: None,
    }
}

/// The subfolders of Notes in the one canonical scan order: sorted
/// by lowercase name, then exact name. Links are never followed.
pub(crate) fn sorted_subfolders(notes_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut folders: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(notes_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            // DirEntry::file_type comes from the directory listing
            // itself; is_dir/is_symlink would stat every entry.
            // The is_symlink half still matters: a Windows
            // junction reports both is_dir and is_symlink, and a
            // folder link must never be scanned as a folder.
            if entry
                .file_type()
                .is_ok_and(|t| t.is_dir() && !t.is_symlink())
            {
                folders.push((entry.file_name().to_string_lossy().into_owned(), path));
            }
        }
    }
    folders.sort_by_cached_key(|a| (a.0.to_lowercase(), a.0.clone()));
    folders
}

/// Scan the whole library: full bodies, root first, then
/// subfolders in scan order, duplicates flagged, newest created
/// first with ties by file name. A Notes root that cannot be read
/// is an error, never an empty library; a subfolder that vanished
/// mid-scan is skipped.
pub(crate) fn collect_notes(notes_dir: &Path, pins: &HashSet<String>) -> Result<Vec<Note>> {
    let mut notes = Vec::new();
    let mut root_files: Vec<(PathBuf, String)> = Vec::new();
    let root_entries = fs::read_dir(crate::model::paths::verbatim(notes_dir)).map_err(|cause| {
        Error::caused(Kind::Io, "Could not read the Notes folder", cause).with_path(notes_dir)
    })?;
    for entry in root_entries.flatten() {
        let path = entry.path();
        if entry
            .file_type()
            .is_ok_and(|t| t.is_file() && !t.is_symlink())
            && has_md_extension(&path)
        {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string);
            if let Some(file_name) = file_name {
                root_files.push((path, file_name));
            }
        }
    }
    // Sorted, so which identity twin is canonical never depends
    // on directory order.
    root_files.sort_by_cached_key(|a| (name_identity(&a.1), a.1.clone()));
    for (path, file_name) in root_files {
        notes.push(note_from_path(&path, &file_name, String::new(), None, pins));
    }
    for (folder_name, dir_path) in sorted_subfolders(notes_dir) {
        let sub_entries = match fs::read_dir(crate::model::paths::verbatim(&dir_path)) {
            Ok(entries) => entries,
            Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => continue,
            Err(cause) => {
                return Err(Error::caused(
                    Kind::Io,
                    format!("Could not read the folder {folder_name}"),
                    cause,
                )
                .with_path(&dir_path));
            }
        };
        let folder_label = folder_label_for(&folder_name);
        let mut subs: Vec<_> = sub_entries.flatten().collect();
        subs.sort_by_cached_key(|entry| {
            entry
                .file_name()
                .to_str()
                .map(name_identity)
                .unwrap_or_default()
        });
        for sub in subs {
            let sub_path = sub.path();
            if sub
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink())
                && has_md_extension(&sub_path)
                && let Some(file_name) = sub_path.file_name().and_then(|n| n.to_str())
            {
                notes.push(note_from_path(
                    &sub_path,
                    file_name,
                    folder_label.clone(),
                    None,
                    pins,
                ));
            }
        }
    }

    // Duplicate bare names: the first copy in scan order keeps the
    // name; every later copy is flagged so it can be repaired
    // instead of edits landing on the wrong file.
    let mut seen: HashSet<String> = HashSet::new();
    for note in notes.iter_mut() {
        if !seen.insert(name_identity(&note.file_name)) {
            note.name_valid = false;
            if note.load_error.is_none() {
                note.load_error = Some("duplicate_name".to_string());
            }
        }
    }

    notes.sort_by(|a, b| {
        b.created
            .cmp(&a.created)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    Ok(notes)
}

/// The identity keys of every `.md` file in Notes (root and one
/// level of subfolders), without reading bodies.
pub(crate) fn list_note_names(notes_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(notes_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if entry
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink())
                && has_md_extension(&path)
            {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(name_identity(name));
                }
            } else if entry
                .file_type()
                .is_ok_and(|t| t.is_dir() && !t.is_symlink())
                && let Ok(subs) = fs::read_dir(crate::model::paths::verbatim(&path))
            {
                for sub in subs.flatten() {
                    let sub_path = sub.path();
                    if sub
                        .file_type()
                        .is_ok_and(|t| t.is_file() && !t.is_symlink())
                        && has_md_extension(&sub_path)
                        && let Some(name) = sub_path.file_name().and_then(|n| n.to_str())
                    {
                        names.insert(name_identity(name));
                    }
                }
            }
        }
    }
    names
}

/// The identity keys of every `.md` file in Trash.
pub(crate) fn list_trash_names(trash_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(trash_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if entry
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink())
                && has_md_extension(&path)
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                names.insert(name_identity(name));
            }
        }
    }
    names
}

/// Identity keys of every note anywhere in Notes except
/// inside `except_dir`, a direct child of Notes.
pub(crate) fn note_names_except(notes_dir: &Path, except_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let except_name = except_dir
        .file_name()
        .map(|n| name_identity(&n.to_string_lossy()));
    if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(notes_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if entry
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink())
                && has_md_extension(&path)
            {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(name_identity(name));
                }
            } else if entry
                .file_type()
                .is_ok_and(|t| t.is_dir() && !t.is_symlink())
            {
                let dir_name = name_identity(&entry.file_name().to_string_lossy());
                if Some(dir_name.as_str()) == except_name.as_deref() {
                    continue;
                }
                if let Ok(subs) = fs::read_dir(crate::model::paths::verbatim(&path)) {
                    for sub in subs.flatten() {
                        let sub_path = sub.path();
                        if sub
                            .file_type()
                            .is_ok_and(|t| t.is_file() && !t.is_symlink())
                            && has_md_extension(&sub_path)
                            && let Some(name) = sub_path.file_name().and_then(|n| n.to_str())
                        {
                            names.insert(name_identity(name));
                        }
                    }
                }
            }
        }
    }
    names
}

/// One note's listing facts, without its body: the cheap scan a
/// large library can afford on every watcher tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteMeta {
    pub folder: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub created: Moment,
    pub modified: Moment,
    pub pinned: bool,
    pub name_valid: bool,
    /// "too_large" or "invalid_name" when either is already
    /// known from the name and size alone; readability is not
    /// probed here.
    pub load_error: Option<String>,
}

impl NoteMeta {
    pub fn is_archived(&self) -> bool {
        self.folder.eq_ignore_ascii_case(ARCHIVE_FOLDER)
    }
}

/// List every note's metadata without reading a single body.
/// Same order and duplicate flagging as [`collect_notes`].
pub(crate) fn collect_note_metas(
    notes_dir: &Path,
    pins: &HashSet<String>,
) -> Result<Vec<NoteMeta>> {
    let mut metas: Vec<NoteMeta> = Vec::new();
    let mut push =
        |path: &Path, file_name: &str, folder: String, metadata: Option<fs::Metadata>| {
            let size_bytes = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
            let created = created_moment_from_name(file_name)
                .or_else(|| {
                    metadata.as_ref().and_then(|meta| {
                        meta.created()
                            .ok()
                            .or_else(|| meta.modified().ok())
                            .map(moment_of)
                    })
                })
                .unwrap_or_else(Moment::now);
            let modified = metadata
                .as_ref()
                .and_then(|meta| meta.modified().ok())
                .map(moment_of)
                .unwrap_or_else(Moment::now);
            let name_valid = is_safe_bare_md_name(file_name) && is_safe_folder_label(&folder);
            let load_error = if !name_valid {
                Some("invalid_name".to_string())
            } else if size_bytes > MAX_CONTENT_BYTES as u64 {
                Some("too_large".to_string())
            } else {
                None
            };
            metas.push(NoteMeta {
                pinned: pin_matches(pins, &folder, file_name),
                folder,
                file_name: file_name.to_string(),
                size_bytes,
                created,
                modified,
                name_valid,
                load_error,
            });
            let _ = path;
        };
    let root_entries = fs::read_dir(crate::model::paths::verbatim(notes_dir)).map_err(|cause| {
        Error::caused(Kind::Io, "Could not read the Notes folder", cause).with_path(notes_dir)
    })?;
    let mut root_files: Vec<(PathBuf, String, Option<fs::Metadata>)> = Vec::new();
    for entry in root_entries.flatten() {
        let path = entry.path();
        if entry
            .file_type()
            .is_ok_and(|t| t.is_file() && !t.is_symlink())
            && has_md_extension(&path)
            && let Some(file_name) = path.file_name().and_then(|n| n.to_str())
        {
            root_files.push((path.clone(), file_name.to_string(), entry.metadata().ok()));
        }
    }
    root_files.sort_by_cached_key(|a| (name_identity(&a.1), a.1.clone()));
    for (path, file_name, metadata) in root_files {
        push(&path, &file_name, String::new(), metadata);
    }
    for (folder_name, dir_path) in sorted_subfolders(notes_dir) {
        let Ok(sub_entries) = fs::read_dir(crate::model::paths::verbatim(&dir_path)) else {
            continue;
        };
        let folder_label = folder_label_for(&folder_name);
        let mut subs: Vec<_> = sub_entries.flatten().collect();
        subs.sort_by_cached_key(|entry| {
            entry
                .file_name()
                .to_str()
                .map(name_identity)
                .unwrap_or_default()
        });
        for sub in subs {
            let sub_path = sub.path();
            if sub
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink())
                && has_md_extension(&sub_path)
                && let Some(file_name) = sub_path.file_name().and_then(|n| n.to_str())
            {
                let file_name = file_name.to_string();
                push(
                    &sub_path,
                    &file_name,
                    folder_label.clone(),
                    sub.metadata().ok(),
                );
            }
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    for meta in metas.iter_mut() {
        if !seen.insert(name_identity(&meta.file_name)) {
            meta.name_valid = false;
            if meta.load_error.is_none() {
                meta.load_error = Some("duplicate_name".to_string());
            }
        }
    }
    metas.sort_by(|a, b| {
        b.created
            .cmp(&a.created)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    Ok(metas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;
    use std::time::Duration;

    #[test]
    fn a_moment_before_the_epoch_keeps_its_fraction() {
        let half_before = SystemTime::UNIX_EPOCH - Duration::from_millis(500);
        assert_eq!(moment_of(half_before).to_unix(), (-1, 5_000_000));
        let exact = SystemTime::UNIX_EPOCH - Duration::from_secs(3);
        assert_eq!(moment_of(exact).to_unix(), (-3, 0));
    }

    #[test]
    fn identity_collisions_count_as_taken() {
        let scratch = Scratch::new("name-taken");
        fs::write(scratch.path().join("Café.md"), "x").unwrap();
        assert!(name_taken_in_dir(scratch.path(), "cafe\u{301}.MD"));
        assert!(!name_taken_in_dir(scratch.path(), "other.md"));
        // A folder sitting at the exact path is taken too.
        fs::create_dir(scratch.path().join("blocked.md")).unwrap();
        assert!(name_taken_in_dir(scratch.path(), "blocked.md"));
    }
}
