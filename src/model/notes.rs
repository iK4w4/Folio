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
    MAX_CONTENT_BYTES, created_moment_from_name, is_safe_bare_md_name, name_identity,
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
    /// Why the content could not be read: "unreadable",
    /// "too_large" or "duplicate_name". A note with a load error is
    /// shown read-only and never written into the backup.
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
            let since = before.duration();
            Moment::from_unix(-(since.as_secs() as i64), since.subsec_nanos() / 100)
        }
    }
}

/// The result of reading one note file.
pub(crate) struct NoteRead {
    pub content: String,
    pub load_error: Option<String>,
    pub needs_transcode: bool,
    pub size_bytes: u64,
}

/// Read one note file with a size guard and decoding. The file is
/// measured before it is read: anything over the cap comes back
/// flagged `too_large` with no body read at all, and a read failure
/// comes back flagged `unreadable` with an empty body, never as a
/// silently empty note.
pub(crate) fn read_note_file(path: &Path) -> NoteRead {
    let size_bytes = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(_) => {
            return NoteRead {
                content: String::new(),
                load_error: Some("unreadable".to_string()),
                needs_transcode: false,
                size_bytes: 0,
            };
        }
    };
    if size_bytes > MAX_CONTENT_BYTES as u64 {
        return NoteRead {
            content: String::new(),
            load_error: Some("too_large".to_string()),
            needs_transcode: false,
            size_bytes,
        };
    }
    match fs::read(path) {
        Ok(bytes) => {
            let (content, needs_transcode) = decode_note_bytes(&bytes);
            NoteRead {
                content,
                load_error: None,
                needs_transcode,
                size_bytes,
            }
        }
        Err(_) => NoteRead {
            content: String::new(),
            load_error: Some("unreadable".to_string()),
            needs_transcode: false,
            size_bytes,
        },
    }
}

/// Just the decoded content of a file, with no size guard; empty
/// when unreadable. For export comparisons and the like.
pub(crate) fn read_note_content(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => decode_note_bytes(&bytes).0,
        Err(_) => String::new(),
    }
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
    // The name prefix is the stable creation time; the file's own
    // times are only a fallback for names without one, and the
    // modified time stands in when there is no birth time, never
    // the scan's "now", which would re-date the note every scan.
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
        load_error: read.load_error,
        name_valid: is_safe_bare_md_name(file_name),
        needs_transcode: read.needs_transcode,
        trashed_at: None,
    }
}

/// The subfolders of Notes in the one canonical scan order: sorted
/// by lowercase name, then exact name. Links are never followed.
pub(crate) fn sorted_subfolders(notes_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut folders: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && !is_symlink_path(&path) {
                folders.push((entry.file_name().to_string_lossy().into_owned(), path));
            }
        }
    }
    folders.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    folders
}

/// Scan the whole library: full bodies, root first, then
/// subfolders in scan order, duplicates flagged, newest created
/// first with ties by file name. A Notes root that cannot be read
/// is an error, never an empty library; a subfolder that vanished
/// mid-scan is skipped.
pub(crate) fn collect_notes(notes_dir: &Path, pins: &HashSet<String>) -> Result<Vec<Note>> {
    let mut notes = Vec::new();
    let mut root_files: Vec<(PathBuf, String, Option<fs::Metadata>)> = Vec::new();
    let root_entries = fs::read_dir(notes_dir).map_err(|cause| {
        Error::caused(Kind::Io, "Could not read the Notes folder", cause).with_path(notes_dir)
    })?;
    for entry in root_entries.flatten() {
        let path = entry.path();
        if is_symlink_path(&path) {
            continue;
        }
        if path.is_file() && has_md_extension(&path) {
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string);
            if let Some(file_name) = file_name {
                root_files.push((path, file_name, entry.metadata().ok()));
            }
        }
    }
    for (path, file_name, metadata) in root_files {
        notes.push(note_from_path(
            &path,
            &file_name,
            String::new(),
            metadata,
            pins,
        ));
    }
    for (folder_name, dir_path) in sorted_subfolders(notes_dir) {
        let sub_entries = match fs::read_dir(&dir_path) {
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
        for sub in sub_entries.flatten() {
            let sub_path = sub.path();
            if is_symlink_path(&sub_path) {
                continue;
            }
            if sub_path.is_file()
                && has_md_extension(&sub_path)
                && let Some(file_name) = sub_path.file_name().and_then(|n| n.to_str())
            {
                notes.push(note_from_path(
                    &sub_path,
                    file_name,
                    folder_label.clone(),
                    sub.metadata().ok(),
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

/// The bare names of every `.md` file in Notes (root and one level
/// of subfolders), lowercased, without reading bodies.
pub(crate) fn list_note_names(notes_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Ok(entries) = fs::read_dir(notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(name.to_lowercase());
                }
            } else if path.is_dir()
                && let Ok(subs) = fs::read_dir(&path)
            {
                for sub in subs.flatten() {
                    let sub_path = sub.path();
                    if is_symlink_path(&sub_path) {
                        continue;
                    }
                    if sub_path.is_file()
                        && has_md_extension(&sub_path)
                        && let Some(name) = sub_path.file_name().and_then(|n| n.to_str())
                    {
                        names.insert(name.to_lowercase());
                    }
                }
            }
        }
    }
    names
}

/// The bare names of every `.md` file in Trash, lowercased.
pub(crate) fn list_trash_names(trash_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Ok(entries) = fs::read_dir(trash_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file()
                && has_md_extension(&path)
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                names.insert(name.to_lowercase());
            }
        }
    }
    names
}

/// Lowercased bare names of every note anywhere in Notes except
/// inside `except_dir`, a direct child of Notes.
pub(crate) fn note_names_except(notes_dir: &Path, except_dir: &Path) -> HashSet<String> {
    let mut names = HashSet::new();
    let except_name = except_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase());
    if let Ok(entries) = fs::read_dir(notes_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_symlink_path(&path) {
                continue;
            }
            if path.is_file() && has_md_extension(&path) {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    names.insert(name.to_lowercase());
                }
            } else if path.is_dir() {
                let dir_name = entry.file_name().to_string_lossy().to_lowercase();
                if Some(dir_name.as_str()) == except_name.as_deref() {
                    continue;
                }
                if let Ok(subs) = fs::read_dir(&path) {
                    for sub in subs.flatten() {
                        let sub_path = sub.path();
                        if is_symlink_path(&sub_path) {
                            continue;
                        }
                        if sub_path.is_file()
                            && has_md_extension(&sub_path)
                            && let Some(name) = sub_path.file_name().and_then(|n| n.to_str())
                        {
                            names.insert(name.to_lowercase());
                        }
                    }
                }
            }
        }
    }
    names
}
