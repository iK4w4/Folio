//! The Folio folder: every operation on notes, folders, trash,
//! drafts, previous versions, backup and export. One store owns
//! one data folder; interior locking lets the app call it from
//! worker threads. Notes are never rewritten on open, search or
//! backup: only a save writes a note.

mod archive;
mod drafts;
mod export;
mod folders;
mod html;
mod import;
mod notes;
mod revisions;
mod settings_io;
mod trash;

pub use archive::NoteScope;
pub use drafts::{Draft, DraftParkOutcome};
pub use export::{BackupCopyReport, BackupCopySource, ExportFormat, ExportReport, ExportSkip};
pub use html::render_note_html;
pub use import::{ImportOptions, ImportReport, ImportSkip, ImportedNote};
pub use notes::SaveOutcome;
pub use revisions::Revision;
pub use settings_io::SettingsImportReport;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::backup::{self, Guard};
use crate::model::fnv::fnv1a_hex;
use crate::model::log::Log;
use crate::model::names::{
    clean_folder_name, is_safe_bare_md_name, md_stem, name_identity, stem_fitting,
};
use crate::model::notes::{
    Note, folder_label_for, has_md_extension, is_symlink_path, list_trash_names, read_note_file,
    sorted_subfolders,
};
use crate::model::registries::{self, TrashEntry};
use crate::model::settings::Settings;
use crate::model::time::Moment;

/// One Folio data folder.
pub struct Store {
    root: PathBuf,
    log: Arc<Log>,
    /// Serialises registry read-modify-writes and the mutations
    /// that must not interleave (save against delete, and kin).
    registry: Mutex<()>,
    /// Serialises backup rewrites and restore.
    backup_lock: Mutex<()>,
    guard: Mutex<Guard>,
    /// Path to hash of what Folio itself last wrote there, so the
    /// watcher can tell its own writes from outside changes.
    /// `None` is a tombstone: Folio itself removed the file, so
    /// its absence is Folio's doing, while a file reappearing at
    /// that path is an outside change again.
    own_writes: Mutex<HashMap<PathBuf, Option<String>>>,
    /// Serialises export-all runs among themselves, so the
    /// registry lock is not held for a whole export.
    export_lock: Mutex<()>,
    /// The last backup warning worth showing (a healed shrink,
    /// notes left out), until a clean rewrite clears it.
    backup_warning: Mutex<Option<String>>,
    /// (size, modified) of the backup the guard baseline was
    /// seeded from, so an unchanged backup is not re-read and
    /// re-parsed whole on every rewrite.
    seed_signature: Mutex<Option<(u64, Option<std::time::SystemTime>)>>,
}

// The app calls the store from worker threads.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Store>();
};

/// The folders inside the data folder that must be real
/// folders, never links.
pub(crate) const TOP_DIRS: [&str; 5] = ["Notes", "Trash", "Drafts", "History", "Exports"];

/// Whether two paths name the same folder, by canonical form
/// when both exist (case and link spelling aside), else by the
/// spelling given.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn lock(mutex: &Mutex<()>) -> MutexGuard<'_, ()> {
    mutex.lock().unwrap_or_else(|taken| taken.into_inner())
}

/// Read at most `limit` bytes, without rejecting a larger file:
/// a whole-file bounded read returns `None` past its cap, which
/// once made every Documents mirror over 4 KiB look like a
/// foreign file and left the rescue copy stale forever.
/// Bounded whole-backup read for authentication/comparison: a
/// malformed huge backup is treated as unreadable (never rotated
/// over the previous generation), not loaded into memory whole.
fn read_backup_text(path: &Path) -> Option<String> {
    registries::read_text_lossy_bounded(path, 256 * 1024 * 1024)
}

fn read_text_prefix(path: &Path, limit: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

impl Store {
    /// Open a data folder, creating `Notes/` and `Trash/` and
    /// sweeping leftover temp files and orphaned draft bodies.
    pub fn open(root: PathBuf, log: Arc<Log>) -> Result<Store> {
        // A top-level data folder that is a link or junction
        // would redirect every read and write outside the data
        // folder. Refuse to open rather than write through it;
        // the user removes the link or copies the real folder in.
        for name in TOP_DIRS {
            let dir = root.join(name);
            if let Ok(meta) = dir.symlink_metadata()
                && (meta.file_type().is_symlink() || !meta.is_dir())
            {
                return Err(Error::new(
                    Kind::Io,
                    format!(
                        "The {name} folder is a link or a file, not a real folder, so Folio will not use it: {}. Remove it and let Folio create a real {name} folder.",
                        dir.display()
                    ),
                )
                .with_path(&dir));
            }
        }
        for name in ["Notes", "Trash"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir).map_err(|cause| {
                Error::caused(Kind::Io, format!("cannot create the {name} folder"), cause)
                    .with_path(&dir)
            })?;
        }
        let store = Store {
            root,
            log,
            registry: Mutex::new(()),
            backup_lock: Mutex::new(()),
            guard: Mutex::new(Guard::new()),
            own_writes: Mutex::new(HashMap::new()),
            export_lock: Mutex::new(()),
            backup_warning: Mutex::new(None),
            seed_signature: Mutex::new(None),
        };
        store.sweep_temps(None);
        // A backup rewrite is owed from the moment the folder
        // opens. The owed flag is otherwise only in memory: a
        // crash after a save but before the rewrite, or a backup
        // deleted, corrupted or left stale while Folio was
        // closed, would leave All Notes.txt wrong indefinitely,
        // until the next edit inside Folio. The first settled
        // tick (or the close flush) regenerates it from the
        // library as it stands; the guard's floor still refuses
        // a scan that shrank without known deletions, so a
        // gutted library cannot overwrite the last good backup
        // just because Folio reopened.
        store.mark_changed();
        Ok(store)
    }

    /// Refuse a mutation when a top-level data folder has become
    /// a link (or a file) since open: nothing may be written
    /// through an escape from the data folder.
    pub(crate) fn check_top_dirs(&self) -> Result<()> {
        for name in TOP_DIRS {
            let dir = self.root.join(name);
            if let Ok(meta) = dir.symlink_metadata()
                && (meta.file_type().is_symlink() || !meta.is_dir())
            {
                return Err(Error::new(
                    Kind::Io,
                    format!(
                        "The {name} folder is a link or a file, not a real folder, so nothing was written: {}",
                        dir.display()
                    ),
                )
                .with_path(&dir));
            }
        }
        Ok(())
    }

    /// The last backup warning (healed shrink, notes left out),
    /// for a banner; cleared by a clean rewrite.
    pub fn backup_warning(&self) -> Option<String> {
        self.backup_warning
            .lock()
            .unwrap_or_else(|t| t.into_inner())
            .clone()
    }

    pub(crate) fn set_backup_warning(&self, warning: Option<String>) {
        *self
            .backup_warning
            .lock()
            .unwrap_or_else(|t| t.into_inner()) = warning;
    }

    /// Plain-words damage in the registry files, empty when all
    /// parse. A damaged registry is preserved aside before its
    /// next rewrite, never silently wiped.
    pub fn registry_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let checks: [(&str, bool); 4] = [
            (
                "pins.json",
                registries::read_pins_checked(&self.pins_path()).is_none(),
            ),
            (
                "folders.json",
                registries::read_folders_checked(&self.folders_path()).is_none(),
            ),
            (
                "trash.json",
                registries::read_trash_checked(&self.trash_registry_path()).is_none(),
            ),
            (
                "drafts.json",
                registries::read_drafts_checked(&self.drafts_registry_path()).is_none(),
            ),
        ];
        for (name, damaged) in checks {
            if damaged {
                problems.push(format!(
                    "{name} is damaged. What can be read from it is kept, and the damaged file is preserved beside it before it is rewritten."
                ));
            }
        }
        problems
    }

    #[cfg(test)]
    pub(crate) fn for_test(root: &Path) -> Store {
        Store::open(root.to_path_buf(), Arc::new(Log::open(root))).unwrap()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder to open when the user asks for the data folder.
    pub fn open_folder_path(&self) -> &Path {
        &self.root
    }

    pub(crate) fn notes_dir(&self) -> PathBuf {
        self.root.join("Notes")
    }

    pub(crate) fn trash_dir(&self) -> PathBuf {
        self.root.join("Trash")
    }

    pub(crate) fn history_dir(&self) -> PathBuf {
        self.root.join("History")
    }

    pub(crate) fn drafts_dir(&self) -> PathBuf {
        self.root.join("Drafts")
    }

    pub(crate) fn exports_dir(&self) -> PathBuf {
        let dir = self.root.join("Exports");
        if dir.symlink_metadata().is_err() {
            let _ = fs::create_dir_all(&dir);
        }
        dir
    }

    pub(crate) fn pins_path(&self) -> PathBuf {
        self.root.join("pins.json")
    }

    pub(crate) fn folders_path(&self) -> PathBuf {
        self.root.join("folders.json")
    }

    pub(crate) fn trash_registry_path(&self) -> PathBuf {
        self.root.join("trash.json")
    }

    pub(crate) fn drafts_registry_path(&self) -> PathBuf {
        self.root.join("drafts.json")
    }

    pub(crate) fn backup_path(&self) -> PathBuf {
        self.root.join("All Notes.txt")
    }

    pub(crate) fn previous_backup_path(&self) -> PathBuf {
        self.root.join("All Notes.previous.txt")
    }

    pub(crate) fn lock_registry(&self) -> MutexGuard<'_, ()> {
        lock(&self.registry)
    }

    pub(crate) fn lock_backup(&self) -> MutexGuard<'_, ()> {
        lock(&self.backup_lock)
    }

    pub(crate) fn log_line(&self, message: &str) {
        self.log.write(message);
    }

    pub(crate) fn note_written(&self, path: &Path, content: &str) {
        self.own_writes
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .insert(path.to_path_buf(), Some(fnv1a_hex(content.as_bytes())));
    }

    pub(crate) fn note_removed(&self, path: &Path) {
        self.own_writes
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .insert(path.to_path_buf(), None);
    }

    /// Something changed; a backup rewrite is owed.
    pub fn mark_changed(&self) {
        self.guard
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .mark_changed();
    }

    pub(crate) fn tally_restore(&self, signature: &str, not_landed: usize) {
        self.guard
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .tally_restore(signature, not_landed);
    }

    pub(crate) fn mark_deletions(&self, deleted: usize) {
        self.guard
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .mark_changed_with_deletions(deleted);
    }

    /// Is a backup rewrite owed and settled?
    pub fn backup_due(&self) -> bool {
        self.guard
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .due()
    }

    #[cfg(test)]
    pub(crate) fn guard_deletions(&self) -> usize {
        self.guard
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .deletions_since_write()
    }

    #[cfg(test)]
    pub(crate) fn guard_count_floor(&self) -> Option<usize> {
        self.guard
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .count_floor()
    }

    // -----------------------------------------------------------------
    // Folder resolution and note lookup
    // -----------------------------------------------------------------

    /// Resolve a folder label to a directory guaranteed to be a
    /// direct child of Notes. Empty means the root. The on-disk
    /// spelling wins when it differs only by case or normalisation;
    /// links are refused.
    pub(crate) fn resolve_folder_dir(&self, folder: &str) -> Result<PathBuf> {
        let folder_owned = crate::unicode::props::compose_nfc(folder);
        let folder = folder_owned.as_str();
        let notes_dir = self.notes_dir();
        let trimmed = folder.trim();
        if trimmed.is_empty() {
            return Ok(notes_dir);
        }
        if trimmed.eq_ignore_ascii_case("root") {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        // The label must already be a clean folder name: cleaning
        // strips path characters, and resolving "a/b" to the
        // folder "ab" would silently move notes to a folder the
        // caller never named.
        let clean = clean_folder_name(trimmed)
            .filter(|clean| clean == trimmed)
            .ok_or_else(|| Error::new(Kind::InvalidName, "Invalid folder name"))?;
        let mut dir = notes_dir.join(&clean);
        // A link at the exact path is refused even when it points
        // nowhere: `exists` follows it and says no, and creating
        // the folder would then create its target, outside Notes.
        if dir
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        if !dir.exists()
            && let Ok(entries) = fs::read_dir(&notes_dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !is_symlink_path(&path) {
                    let on_disk = entry.file_name().to_string_lossy().into_owned();
                    if name_identity(&on_disk) == name_identity(&clean) {
                        dir = path;
                        break;
                    }
                }
            }
        }
        if dir.exists() && is_symlink_path(&dir) {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        let notes_canon = notes_dir
            .canonicalize()
            .unwrap_or_else(|_| notes_dir.clone());
        let dir_canon = if dir.exists() {
            dir.canonicalize().unwrap_or_else(|_| dir.clone())
        } else {
            notes_canon.join(&clean)
        };
        if !dir_canon.starts_with(&notes_canon) {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        Ok(dir)
    }

    pub(crate) fn folder_label_of_dir(&self, dir: &Path) -> String {
        if dir == self.notes_dir() {
            String::new()
        } else {
            dir.file_name()
                .map(|name| folder_label_for(&name.to_string_lossy()))
                .unwrap_or_default()
        }
    }

    /// Find a note by bare name anywhere in Notes: root first, then
    /// subfolders in scan order, then the same again by identity
    /// (normalisation and case). Returns its path and folder label.
    pub(crate) fn find_note_path(&self, file_name: &str) -> Option<(PathBuf, String)> {
        if !is_safe_bare_md_name(file_name) {
            return None;
        }
        let notes_dir = self.notes_dir();
        let root_path = notes_dir.join(file_name);
        if root_path.is_file() && !is_symlink_path(&root_path) {
            return Some((root_path, String::new()));
        }
        for (folder_name, dir_path) in sorted_subfolders(&notes_dir) {
            let candidate = dir_path.join(file_name);
            if candidate.is_file() && !is_symlink_path(&candidate) {
                return Some((candidate, folder_label_for(&folder_name)));
            }
        }
        let wanted = name_identity(file_name);
        let matches = |path: &Path| {
            path.is_file()
                && !is_symlink_path(path)
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| name_identity(n) == wanted)
        };
        if let Ok(entries) = fs::read_dir(&notes_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_symlink_path(&path) {
                    continue;
                }
                if path.is_file() && has_md_extension(&path) && matches(&path) {
                    return Some((path, String::new()));
                }
            }
        }
        for (folder_name, dir_path) in sorted_subfolders(&notes_dir) {
            if let Ok(subs) = fs::read_dir(&dir_path) {
                for sub in subs.flatten() {
                    let sub_path = sub.path();
                    if has_md_extension(&sub_path) && matches(&sub_path) {
                        return Some((sub_path, folder_label_for(&folder_name)));
                    }
                }
            }
        }
        None
    }

    /// Find a note in one named folder, by exact name then by
    /// identity. The folder label returned is the on-disk one.
    pub(crate) fn locate_in_folder(
        &self,
        folder: &str,
        file_name: &str,
    ) -> Option<(PathBuf, String)> {
        if !is_safe_bare_md_name(file_name) {
            return None;
        }
        let dir = self.resolve_folder_dir(folder).ok()?;
        let candidate = dir.join(file_name);
        if candidate.is_file() && !is_symlink_path(&candidate) {
            let label = self.folder_label_of_dir(&dir);
            return Some((candidate, label));
        }
        let wanted = name_identity(file_name);
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_symlink_path(&path) || !path.is_file() || !has_md_extension(&path) {
                    continue;
                }
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && name_identity(name) == wanted
                {
                    let label = self.folder_label_of_dir(&dir);
                    return Some((path, label));
                }
            }
        }
        // A root note may live in a hand-placed Notes/Root folder.
        if folder.trim().is_empty()
            && let Some(found) = self.find_note_path(file_name)
            && found.1.is_empty()
        {
            return Some(found);
        }
        None
    }

    /// The exact disk path of a note as scanned, including an
    /// unsafe name or folder and a duplicate copy: root, then
    /// the named folder directory as it is spelled on disk.
    /// Links are never followed. For export/repair of notes the
    /// safe-name lookups refuse.
    pub(crate) fn note_disk_path(&self, folder: &str, file_name: &str) -> Option<PathBuf> {
        if file_name.is_empty()
            || file_name.contains('/')
            || file_name.contains('\\')
            || file_name == "."
            || file_name == ".."
        {
            return None;
        }
        let notes_dir = self.notes_dir();
        if folder.is_empty() {
            let root_path = notes_dir.join(file_name);
            if root_path.is_file() && !is_symlink_path(&root_path) {
                return Some(root_path);
            }
            // A root note may live in a hand-placed Notes/Root.
            for (dir_name, dir_path) in sorted_subfolders(&notes_dir) {
                if dir_name.eq_ignore_ascii_case("root") {
                    let candidate = dir_path.join(file_name);
                    if candidate.is_file() && !is_symlink_path(&candidate) {
                        return Some(candidate);
                    }
                }
            }
            return None;
        }
        for (dir_name, dir_path) in sorted_subfolders(&notes_dir) {
            if dir_name == folder || name_identity(&dir_name) == name_identity(folder) {
                let candidate = dir_path.join(file_name);
                if candidate.is_file() && !is_symlink_path(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Find a note for the app: the hinted folder first, then
    /// anywhere. Returns (folder, file name) as they are on disk.
    pub fn find_note(
        &self,
        file_name: &str,
        folder_hint: Option<&str>,
    ) -> Option<(String, String)> {
        if let Some(hint) = folder_hint
            && let Some((path, folder)) = self.locate_in_folder(hint, file_name)
        {
            let name = path.file_name()?.to_str()?.to_string();
            return Some((folder, name));
        }
        let (path, folder) = self.find_note_path(file_name)?;
        let name = path.file_name()?.to_str()?.to_string();
        Some((folder, name))
    }

    /// The path of a note, for opening it outside Folio. An
    /// existing note resolves to its real path; a missing one to
    /// where it would live.
    pub fn note_path(&self, folder: &str, file_name: &str) -> PathBuf {
        if let Some((path, _)) = self.locate_in_folder(folder, file_name) {
            return path;
        }
        match self.resolve_folder_dir(folder) {
            Ok(dir) => dir.join(file_name),
            Err(_) => self.notes_dir().join(file_name),
        }
    }

    /// Lowest free bare name near `base`: itself, then `_2`, `_3`,
    /// and so on, checked against the whole tree.
    pub(crate) fn unique_bare_name(&self, base: &str) -> String {
        if self.find_note_path(base).is_none() {
            return base.to_string();
        }
        let stem = md_stem(base);
        let mut n = 2u32;
        loop {
            let suffix = format!("_{n}.md");
            let candidate = format!("{}{suffix}", stem_fitting(stem, &suffix));
            if self.find_note_path(&candidate).is_none() {
                return candidate;
            }
            if n == u32::MAX {
                let suffix = format!("_{n}_{}.md", atomic::random_u64());
                return format!("{}{suffix}", stem_fitting(stem, &suffix));
            }
            n += 1;
        }
    }

    // -----------------------------------------------------------------
    // Pins following notes
    // -----------------------------------------------------------------

    pub(crate) fn transfer_pin(
        &self,
        old_folder: &str,
        old_name: &str,
        new_folder: &str,
        new_name: &str,
    ) {
        if old_folder == new_folder && old_name == new_name {
            return;
        }
        let mut pins = registries::read_pins(&self.pins_path());
        let mut changed = false;
        if pins.remove(&registries::pin_key(old_folder, old_name)) {
            pins.insert(registries::pin_key(new_folder, new_name));
            changed = true;
        }
        if old_name != new_name && pins.remove(old_name) {
            pins.insert(new_name.to_string());
            changed = true;
        }
        if changed && let Err(cause) = registries::write_pins(&self.pins_path(), &pins) {
            self.log_line(&format!("could not update pins.json: {}", cause.message));
        }
    }

    pub(crate) fn rename_pins_folder(&self, old_folder: &str, new_folder: &str) {
        if old_folder == new_folder {
            return;
        }
        let mut pins = registries::read_pins(&self.pins_path());
        let rewritten: Vec<String> = pins
            .iter()
            .filter_map(|entry| entry.split_once('\n'))
            .filter(|(folder, _)| *folder == old_folder)
            .map(|(_, name)| registries::pin_key(new_folder, name))
            .collect();
        if rewritten.is_empty() {
            return;
        }
        pins.retain(|entry| {
            entry
                .split_once('\n')
                .map(|(folder, _)| folder != old_folder)
                .unwrap_or(true)
        });
        pins.extend(rewritten);
        if let Err(cause) = registries::write_pins(&self.pins_path(), &pins) {
            self.log_line(&format!("could not update pins.json: {}", cause.message));
        }
    }

    pub(crate) fn rename_trash_folder(&self, old_name: &str, new_name: &str) {
        let mut entries = registries::read_trash(&self.trash_registry_path());
        let mut changed = false;
        for entry in entries.iter_mut() {
            if entry.folder == old_name {
                entry.folder = new_name.to_string();
                changed = true;
            }
        }
        if changed
            && let Err(cause) = registries::write_trash(&self.trash_registry_path(), &entries)
        {
            self.log_line(&format!("could not update trash.json: {}", cause.message));
        }
    }

    pub(crate) fn unpin_many(&self, file_names: &[String]) {
        if file_names.is_empty() {
            return;
        }
        let names: HashSet<&str> = file_names.iter().map(|n| n.as_str()).collect();
        let mut pins = registries::read_pins(&self.pins_path());
        let before = pins.len();
        pins.retain(|entry| {
            !names.contains(entry.as_str())
                && entry
                    .split_once('\n')
                    .map(|(_, name)| !names.contains(name))
                    .unwrap_or(true)
        });
        if pins.len() != before
            && let Err(cause) = registries::write_pins(&self.pins_path(), &pins)
        {
            self.log_line(&format!("could not update pins.json: {}", cause.message));
        }
    }

    pub(crate) fn unpin(&self, file_name: &str) {
        self.unpin_many(&[file_name.to_string()]);
    }

    // -----------------------------------------------------------------
    // Settings, with previous-copy recovery
    // -----------------------------------------------------------------

    /// Read the main settings file: the settings when it holds
    /// valid ones, and whether a present file is corrupt. A
    /// missing or empty main file is not corrupt — nothing was
    /// ever written to it. A present file that cannot be read
    /// (unreadable, or past the size cap) is corrupt, never
    /// missing: treating it as missing would hand back defaults
    /// and let the next save overwrite settings that may still
    /// be recoverable.
    fn read_main_settings(path: &Path) -> (Option<Settings>, bool) {
        match registries::read_text_lossy_bounded(path, 4 * 1024 * 1024) {
            Some(data) if data.trim().is_empty() => (None, false),
            Some(data) => match Settings::from_json(&data) {
                Some(settings) => (Some(settings), false),
                None => (None, true),
            },
            None => {
                let missing = path
                    .symlink_metadata()
                    .is_err_and(|cause| cause.kind() == std::io::ErrorKind::NotFound);
                (None, !missing)
            }
        }
    }

    /// Load the settings: the main file, else the previous copy
    /// (reported as recovered), else the defaults on a first run.
    /// Both copies unreadable is an error, never a silent reset.
    pub fn load_settings(&self) -> Result<(Settings, bool)> {
        let main = self.root.join("settings.json");
        let (main_settings, main_corrupt) = Self::read_main_settings(&main);
        if let Some(settings) = main_settings {
            return Ok((settings, false));
        }
        let previous = self.root.join("settings.previous.json");
        // A present but unreadable rescue copy is damage, not a
        // first run. symlink_metadata, so an unreadable file is
        // not mistaken for an absent one by Path::exists.
        let previous_present = previous.symlink_metadata().is_ok();
        if previous_present
            && let Some(data) = registries::read_text_lossy_bounded(&previous, 4 * 1024 * 1024)
            && let Some(settings) = Settings::from_json(&data)
        {
            self.log_line(if main_corrupt {
                "settings.json was corrupt; recovered settings from settings.previous.json"
            } else {
                "settings.json was missing; recovered settings from settings.previous.json"
            });
            return Ok((settings, true));
        }
        if !main_corrupt && !previous_present {
            return Ok((Settings::default(), false));
        }
        Err(Error::new(
            Kind::Corrupt,
            if main_corrupt {
                "Settings file is corrupt and no readable previous settings were found."
            } else {
                "Previous settings are present but unreadable or corrupt; settings were not reset."
            },
        ))
    }

    /// Save the settings, keeping the previous generation. The new
    /// file is written and flushed first, then the old one rotates
    /// away and the new one lands with one rename.
    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let mut settings = settings.clone();
        settings.sanitize();
        if settings.version == 0 {
            settings.version = crate::model::settings::SETTINGS_VERSION;
        }
        // A newer version number and its unknown keys are kept
        // as they are: saving from this build never downgrades
        // a future settings file.
        let _guard = self.lock_registry();
        let path = self.root.join("settings.json");
        let previous = self.root.join("settings.previous.json");
        // Unchanged settings are not rewritten: saving on every
        // close rotated the previous generation into a copy of the
        // main one, launch by launch, until the rescue copy held
        // nothing older. The backup writer guards the same way.
        // A missing previous copy still rotates once, so the
        // rescue generation comes to exist.
        let json = settings.to_json();
        if previous.is_file()
            && registries::read_text_lossy_bounded(&path, 4 * 1024 * 1024)
                .is_some_and(|existing| existing == json)
        {
            return Ok(());
        }
        let staged = atomic::stage(&path, json.as_bytes(), atomic::RENAME_BUDGET_LOCKED_MS)?;
        // Rotate and publish in one step: the previous settings
        // are kept under their verified name before the new file
        // is published, so there is never a moment with neither
        // generation on disk.
        // A corrupt main must not rotate over the previous copy
        // that recovery just used: publish plainly and keep the
        // rescue generation intact. A present main that cannot
        // be read at all (unreadable, or past the size cap) is
        // corrupt for this purpose too, and an empty main holds
        // no settings worth keeping — only a missing or valid
        // main is sound enough to become the previous generation.
        let main_sound = match Self::read_main_settings(&path) {
            (Some(_), _) => true,
            (None, true) => false,
            (None, false) => path
                .symlink_metadata()
                .is_err_and(|cause| cause.kind() == std::io::ErrorKind::NotFound),
        };
        let landed = if main_sound {
            staged.commit_rotating(&previous)
        } else {
            staged.commit()
        };
        if let Err(cause) = landed {
            self.log_line(&format!("could not finish saving settings.json: {cause}"));
            return Err(cause);
        }
        Ok(())
    }

    // -----------------------------------------------------------------
    // Backup rewrite and flush
    // -----------------------------------------------------------------

    /// Rewrite All Notes.txt from this scan, under the guard, and
    /// refresh the Documents copy when a Documents folder is
    /// given. The caller holds the backup lock.
    pub(crate) fn rewrite_backup_locked(
        &self,
        notes: &[Note],
        tally_at_scan: usize,
        documents: Option<&Path>,
    ) -> Result<usize> {
        self.check_top_dirs()?;
        let backup_path = self.backup_path();
        {
            // Seed from the backup on disk, authenticated: the
            // header count alone is never trusted (editing it to
            // 0 must not disable the floor). The previous
            // generation seeds only when the newest holds no
            // trustworthy count. An unchanged backup file is not
            // re-read whole: its (size, modified) signature says
            // the baseline already came from it.
            let signature = fs::metadata(&backup_path)
                .ok()
                .map(|meta| (meta.len(), meta.modified().ok()));
            let already_seeded = signature.is_some()
                && *self
                    .seed_signature
                    .lock()
                    .unwrap_or_else(|t| t.into_inner())
                    == signature
                && self
                    .guard
                    .lock()
                    .unwrap_or_else(|t| t.into_inner())
                    .baseline()
                    .is_some();
            if !already_seeded {
                let count = [backup_path.clone(), self.previous_backup_path()]
                    .iter()
                    .find_map(|path| {
                        read_backup_text(path).and_then(|text| backup::authenticated_count(&text))
                    });
                self.guard
                    .lock()
                    .unwrap_or_else(|t| t.into_inner())
                    .set_baseline(count);
                *self
                    .seed_signature
                    .lock()
                    .unwrap_or_else(|t| t.into_inner()) = signature;
            }
        }
        let (count, heal_log, healed) = {
            let mut guard = self.guard.lock().unwrap_or_else(|t| t.into_inner());
            match guard.check(notes) {
                Ok(done) => done,
                Err(refusal) => {
                    if let Some(line) = &refusal.log {
                        self.log_line(line);
                    }
                    return Err(Error::new(Kind::Io, refusal.message));
                }
            }
        };
        if let Some(line) = &heal_log {
            self.log_line(line);
        }
        let skipped = backup::skipped(notes);
        let output = backup::render(notes, &Moment::now().rfc3339());
        if healed && backup_path.is_file() {
            // A healed shrink keeps one extra generation of the
            // larger backup, so accepting the smaller scan never
            // leaves a single copy of what was there before.
            let keep = self.root.join("All Notes.before-heal.txt");
            if let Err(cause) =
                atomic::copy_atomic(&backup_path, &keep, atomic::RENAME_BUDGET_FULL_MS)
            {
                // Without the extra generation, accepting the
                // smaller scan could leave a single copy of the
                // larger backup: refuse and keep it untouched.
                self.log_line(&format!(
                    "backup rewrite refused: could not keep the pre-heal generation: {}",
                    cause.message
                ));
                return Err(Error::new(
                    Kind::Io,
                    "Backup rewrite refused: the previous backup could not be kept aside.",
                ));
            }
        }
        // A rewrite is owed on every open, so an unchanged
        // library must not churn the generations: republishing
        // identical entries would copy the main backup over the
        // previous one on every launch until both held the same
        // state and the older generation was gone, besides
        // rewriting the whole library for nothing. Identical
        // entries (same verified trailer hash and header count)
        // with a previous generation already kept need no
        // publish at all; a missing previous still gets one.
        let existing_signature = fs::metadata(&backup_path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()));
        let existing = read_backup_text(&backup_path);
        // The verified trailer authenticates the file on disk only
        // if the read belonged to one unchanged file.
        let existing_stable = existing_signature.is_some()
            && fs::metadata(&backup_path)
                .ok()
                .map(|meta| (meta.len(), meta.modified().ok()))
                == existing_signature;
        let mut main_sound =
            existing_stable && existing.as_deref().is_some_and(backup::trailer_verifies);
        let mut unchanged = !healed
            && main_sound
            && existing.as_deref().and_then(backup::trailer_hash) == backup::trailer_hash(&output)
            && existing.as_deref().and_then(backup::total_notes) == Some(count)
            && self.previous_backup_path().is_file();
        if unchanged {
            // A delete/truncate after the read must not turn the
            // skipped publish into a successful flush.
            let main_unchanged = fs::metadata(&backup_path)
                .ok()
                .map(|meta| (meta.len(), meta.modified().ok()))
                == existing_signature;
            if !main_unchanged || !self.previous_backup_path().is_file() {
                unchanged = false;
                if !main_unchanged {
                    main_sound = false;
                }
            }
        }
        if !unchanged {
            // Rotate and publish in one step: the new backup is
            // staged and flushed, the old one is copied aside
            // under its verified name, and the publish renames
            // over the target. There is never a moment with
            // neither the new All Notes.txt nor the old one,
            // whatever the process survives in between. A main
            // backup that does not verify (truncated, corrupt,
            // legacy) never rotates over the previous generation
            // before the new main lands: publish plainly and keep
            // the rescue copy intact, as settings do.
            let staged = atomic::stage(
                &backup_path,
                output.as_bytes(),
                atomic::RENAME_BUDGET_FULL_MS,
            )?;
            if main_sound {
                staged.commit_rotating(&self.previous_backup_path())?;
            } else {
                staged.commit()?;
            }
        }
        *self
            .seed_signature
            .lock()
            .unwrap_or_else(|t| t.into_inner()) = fs::metadata(&backup_path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()));
        self.guard
            .lock()
            .unwrap_or_else(|t| t.into_inner())
            .note_written(count, tally_at_scan);
        // Surface what the backup does not hold, and a healed
        // shrink, as a standing warning until a clean rewrite.
        let mut warnings: Vec<String> = Vec::new();
        if healed {
            warnings.push(
                "The backup now holds fewer notes than before. The earlier, larger backup was kept as All Notes.before-heal.txt."
                    .to_string(),
            );
        }
        if !skipped.is_empty() {
            let names: Vec<String> = skipped
                .iter()
                .take(5)
                .map(|note| note.file_name.clone())
                .collect();
            warnings.push(format!(
                "{} note(s) are not in the backup ({}). Repair or export them separately.",
                skipped.len(),
                names.join(", ")
            ));
            self.log_line(&format!(
                "backup rewrite left out {} note(s): {}",
                skipped.len(),
                skipped
                    .iter()
                    .map(|note| note.file_name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        self.set_backup_warning(if warnings.is_empty() {
            None
        } else {
            Some(warnings.join(" "))
        });
        // The Documents copy is kept in step, best effort: it can
        // never delay or fail the local backup. A healed shrink
        // does not touch it, so the mirror keeps the larger
        // library until a normal rewrite. A linked Folio folder
        // in Documents is never written through. A winget copy's
        // data folder IS Documents/Folio, so its mirror would be
        // the primary backup itself: writing it twice is skipped.
        if let Some(documents) = documents
            && !healed
            && !same_dir(&documents.join("Folio"), &self.root)
        {
            let dir = documents.join("Folio");
            if dir
                .symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_symlink() || !meta.is_dir())
            {
                self.log_line(
                    "could not update the Documents backup copy: Documents/Folio is a link or a file",
                );
            } else {
                let dest = dir.join("All Notes.txt");
                // Never clobber a file that is not a Folio
                // backup: the mirror only replaces its own kind.
                let own_kind = !dest.exists()
                    || read_text_prefix(&dest, 4096)
                        .is_some_and(|head| head.starts_with("# FOLIO BACKUP"));
                // An unchanged library owes no mirror rewrite
                // either, when the mirror already holds these
                // exact entries.
                let mirror_current = unchanged
                    && read_backup_text(&dest).is_some_and(|text| {
                        backup::trailer_verifies(&text)
                            && backup::trailer_hash(&text) == backup::trailer_hash(&output)
                    });
                if mirror_current {
                    // Already in step.
                } else if !own_kind {
                    self.log_line(
                        "could not update the Documents backup copy: Documents/Folio/All Notes.txt is not a Folio backup",
                    );
                } else if let Err(cause) = atomic::write(&dest, output.as_bytes()) {
                    self.log_line(&format!(
                        "could not update the Documents backup copy ({}): {}",
                        dest.display(),
                        cause.message
                    ));
                }
            }
        }
        Ok(count)
    }

    #[cfg(test)]
    pub(crate) fn rewrite_backup(
        &self,
        notes: &[Note],
        tally_at_scan: usize,
        documents: Option<&Path>,
    ) -> Result<usize> {
        let _guard = self.lock_backup();
        self.rewrite_backup_locked(notes, tally_at_scan, documents)
    }

    pub(crate) fn tally_snapshot(&self) -> usize {
        self.guard
            .lock()
            .unwrap_or_else(|t| t.into_inner())
            .tally_snapshot()
    }

    /// Rewrite the backup now if a change is owed. Returns whether
    /// a rewrite happened.
    pub fn flush_backup(&self, documents: Option<&Path>) -> Result<bool> {
        let generation = {
            let guard = self.guard.lock().unwrap_or_else(|t| t.into_inner());
            if !guard.is_dirty() {
                return Ok(false);
            }
            guard.generation()
        };
        let _backup = self.lock_backup();
        // Tally and scan must describe the same library state:
        // note mutations hold the registry lock, so capture both
        // under it (lock order everywhere: backup, then registry).
        let (tally_at_scan, notes) = {
            let _registry = self.lock_registry();
            (self.tally_snapshot(), self.scan_notes()?)
        };
        self.rewrite_backup_locked(&notes, tally_at_scan, documents)?;
        self.guard
            .lock()
            .unwrap_or_else(|t| t.into_inner())
            .mark_flushed(generation);
        Ok(true)
    }

    // -----------------------------------------------------------------
    // Health, temp sweep, own-write filtering
    // -----------------------------------------------------------------

    /// Plain-words problems with the data folder, empty when all
    /// is well. The writability probe uses a `.tmp-` name,
    /// so no other file name ever appears beside the program.
    pub fn health(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let probe = self.root.join(atomic::temp_name());
        match fs::write(&probe, b"ok") {
            Ok(()) => {
                let _ = fs::remove_file(&probe);
            }
            Err(cause) => {
                problems.push(format!(
                    "The data folder is not writable ({}): {}",
                    self.root.display(),
                    cause
                ));
            }
        }
        for name in TOP_DIRS {
            let path = self.root.join(name);
            if let Ok(meta) = path.symlink_metadata()
                && (meta.file_type().is_symlink() || !meta.is_dir())
            {
                problems.push(format!(
                    "{name} is a link or a file, not a real folder, so Folio will not write through it: {}",
                    path.display()
                ));
            }
        }
        problems.extend(self.registry_problems());
        if let Some(warning) = self.backup_warning() {
            problems.push(warning);
        }
        // Notes Folio cannot show: names that are not valid
        // text, and notes nested below one folder level. Counted
        // and reported, never silently invisible.
        let mut invisible = 0usize;
        let mut nested = 0usize;
        if let Ok(entries) = fs::read_dir(self.notes_dir()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_symlink_path(&path) {
                    continue;
                }
                if path.is_file() && has_md_extension(&path) {
                    if entry.file_name().to_str().is_none() {
                        invisible += 1;
                    }
                } else if path.is_dir()
                    && let Ok(subs) = fs::read_dir(&path)
                {
                    for sub in subs.flatten() {
                        let sub_path = sub.path();
                        if is_symlink_path(&sub_path) {
                            continue;
                        }
                        if sub_path.is_file() && has_md_extension(&sub_path) {
                            if sub.file_name().to_str().is_none() {
                                invisible += 1;
                            }
                        } else if sub_path.is_dir()
                            && let Ok(deep) = fs::read_dir(&sub_path)
                        {
                            nested += deep
                                .flatten()
                                .filter(|deep| {
                                    let deep_path = deep.path();
                                    deep_path.is_file()
                                        && !is_symlink_path(&deep_path)
                                        && has_md_extension(&deep_path)
                                })
                                .count();
                        }
                    }
                }
            }
        }
        if invisible > 0 {
            problems.push(format!(
                "{invisible} note file(s) have names Folio cannot read and are not shown. Rename them outside Folio to bring them back."
            ));
        }
        if nested > 0 {
            problems.push(format!(
                "{nested} note(s) sit in folders inside folders and are not shown or backed up. Move them up one level."
            ));
        }
        if self.root.as_os_str().len() > 180 {
            problems.push(
                "The data folder path is very long; saving notes with long names may fail on Windows. Moving the Folio folder closer to the drive root helps."
                    .to_string(),
            );
        }
        problems
    }

    /// Delete leftover temp files from the data folders and
    /// adopt orphaned hashed draft bodies. A crash mid-write can
    /// leave a temp behind; a file that merely starts with
    /// `.tmp-` is a user file and is never swept. Another
    /// instance's fresh temps are left alone (only this
    /// process's, or ones over an hour old, are swept).
    pub fn sweep_temps(&self, documents: Option<&Path>) {
        let mut dirs = vec![
            self.root.clone(),
            self.notes_dir(),
            self.trash_dir(),
            self.drafts_dir(),
            self.root.join("Exports"),
            self.history_dir(),
        ];
        if let Some(documents) = documents {
            dirs.push(documents.join("Folio"));
        }
        for parent in [self.notes_dir(), self.history_dir()] {
            if is_symlink_path(&parent) {
                continue;
            }
            if let Ok(entries) = fs::read_dir(&parent) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() && !is_symlink_path(&path) {
                        dirs.push(path);
                    }
                }
            }
        }
        for dir in dirs {
            if is_symlink_path(&dir) {
                continue;
            }
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if atomic::is_temp_name(&name) && entry.path().is_file() {
                        // Another live Folio's temp is a write in
                        // flight (two copies, or two sessions of
                        // one folder sharing Documents), never a
                        // leftover, however old it looks.
                        #[cfg(windows)]
                        if crate::sys::single_instance::temp_belongs_to_live_other(&name) {
                            continue;
                        }
                        let own = name
                            .strip_prefix(".tmp-")
                            .and_then(|rest| rest.split('-').next())
                            .and_then(|pid| pid.parse::<u32>().ok())
                            == Some(std::process::id());
                        let old = entry
                            .metadata()
                            .ok()
                            .and_then(|meta| meta.modified().ok())
                            .and_then(|at| at.elapsed().ok())
                            .is_some_and(|age| age > std::time::Duration::from_secs(3600));
                        if own || old {
                            let _ = fs::remove_file(entry.path());
                        }
                    }
                }
            }
        }
        self.adopt_orphan_draft_bodies();
    }

    /// Adopt hashed draft bodies no registry record claims: the
    /// crash-between-body-and-registry case. The body is renamed
    /// to a recovered legacy name so the draft banner offers it
    /// as a root draft; it is never deleted. A body that is the
    /// legacy draft of a hex-named note stays where it is.
    ///
    /// Serialised with draft saves under the registry lock: a
    /// save holds that lock across its body write and registry
    /// write, so the sweep can never see a live body whose
    /// record has not landed yet and rename it out from under
    /// the record that follows.
    pub(crate) fn adopt_orphan_draft_bodies(&self) {
        let _guard = self.lock_registry();
        self.adopt_orphan_draft_bodies_locked();
    }

    /// [`Store::adopt_orphan_draft_bodies`] for callers already
    /// holding the registry lock (`drafts()` lists under it; the
    /// mutex is not re-entrant, so locking again would hang).
    pub(crate) fn adopt_orphan_draft_bodies_locked(&self) {
        if is_symlink_path(&self.drafts_dir()) {
            return;
        }
        // A corrupt registry claims nothing on paper; adoption
        // still preserves the text as a recovered draft.
        let metas = registries::read_drafts(&self.drafts_registry_path());
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        for meta in &metas {
            claimed.insert(self.draft_body_path(&meta.folder, &meta.file_name));
            claimed.insert(self.legacy_draft_body_path(&meta.file_name));
        }
        let mut trashed_names: Option<HashSet<String>> = None;
        if let Ok(entries) = fs::read_dir(self.drafts_dir()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() || is_symlink_path(&path) || claimed.contains(&path) {
                    continue;
                }
                let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !drafts::is_hashed_draft_name(raw_name) {
                    continue;
                }
                let stem = raw_name.strip_suffix(".draft").unwrap_or(raw_name);
                let note_name = format!("{stem}.md");
                let trashed =
                    trashed_names.get_or_insert_with(|| list_trash_names(&self.trash_dir()));
                if self.find_note_path(&note_name).is_some()
                    || trashed.contains(&name_identity(&note_name))
                {
                    continue;
                }
                // Recovered name from the hash itself, unique
                // against live notes, trash and other drafts.
                let mut recovered = format!("recovered-{}.md", &stem[..8]);
                let mut n = 2u32;
                while self.find_note_path(&recovered).is_some()
                    || trashed.contains(&name_identity(&recovered))
                    || self.legacy_draft_body_path(&recovered).exists()
                    || metas.iter().any(|meta| meta.file_name == recovered)
                {
                    recovered = format!("recovered-{}-{n}.md", &stem[..8]);
                    n += 1;
                }
                let dest = self.legacy_draft_body_path(&recovered);
                match atomic::rename_new_with_retry_locked(&path, &dest) {
                    Ok(()) => self.log_line(&format!(
                        "recovered an unregistered draft body as {recovered}"
                    )),
                    Err(cause) => self.log_line(&format!(
                        "could not adopt orphan draft body {}: {cause}",
                        path.display()
                    )),
                }
            }
        }
    }

    /// Back-compat name for the adoption sweep.
    #[cfg(test)]
    pub(crate) fn sweep_orphan_draft_bodies(&self) {
        self.adopt_orphan_draft_bodies();
    }

    /// Drop the paths that are Folio's own writes: a path whose
    /// content still hashes to what Folio last wrote there is not
    /// an outside change, and neither is the absence of a file
    /// Folio itself removed (a tombstone). A baselined path whose
    /// file has vanished without Folio removing it is an outside
    /// delete and is reported, as is a file reappearing where a
    /// tombstone stands.
    pub fn filter_external_paths(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let snapshot = self
            .own_writes
            .lock()
            .unwrap_or_else(|t| t.into_inner())
            .clone();
        let mut external = Vec::new();
        let mut drop_from_table: Vec<PathBuf> = Vec::new();
        for path in paths {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(atomic::is_temp_name)
            {
                continue;
            }
            match snapshot.get(&path) {
                Some(Some(expected)) => {
                    if !path.is_file() {
                        drop_from_table.push(path.clone());
                        external.push(path);
                        continue;
                    }
                    if fnv1a_hex(read_note_file(&path).content.as_bytes()) == *expected {
                        continue;
                    }
                    drop_from_table.push(path.clone());
                    external.push(path);
                }
                Some(None) => {
                    if path.symlink_metadata().is_err() {
                        continue;
                    }
                    drop_from_table.push(path.clone());
                    external.push(path);
                }
                None => external.push(path),
            }
        }
        if !drop_from_table.is_empty() {
            let mut table = self.own_writes.lock().unwrap_or_else(|t| t.into_inner());
            for path in &drop_from_table {
                if table.get(path) == snapshot.get(path) {
                    table.remove(path);
                }
            }
        }
        external
    }

    /// Whether a burst of watcher paths (absolute, under the
    /// data folder) needs a library rescan. Folio's own note
    /// writes and removals, its drafts, history, settings, log
    /// and backup do not: rescanning the whole library after
    /// every autosave burst was the cost this avoids (a full
    /// scan reads every note body). Anything the filter cannot
    /// vouch for — an outside note change, a folder appearing
    /// or going, a registry the list reads — rescans, exactly
    /// as before. Callers pass `unknown` bursts (watcher
    /// overflow, paths lost) straight to a rescan themselves.
    pub fn watcher_needs_rescan(&self, paths: &[PathBuf]) -> bool {
        let mut candidates: Vec<PathBuf> = Vec::new();
        for path in paths {
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(atomic::is_temp_name)
            {
                continue;
            }
            let Ok(relative) = path.strip_prefix(&self.root) else {
                return true;
            };
            let parts: Vec<String> = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let is_md = parts
                .last()
                .is_some_and(|name| name.to_ascii_lowercase().ends_with(".md"));
            match parts
                .first()
                .map(|part| part.to_ascii_lowercase())
                .as_deref()
            {
                // The registries the list itself reads.
                _ if parts.len() == 1
                    && matches!(
                        parts[0].to_ascii_lowercase().as_str(),
                        "pins.json" | "folders.json" | "trash.json"
                    ) =>
                {
                    return true;
                }
                Some("notes") => {
                    if parts.len() == 1 {
                        return true;
                    }
                    if parts[1].eq_ignore_ascii_case("assets") {
                        continue;
                    }
                    if parts.len() == 2 && !is_md {
                        // A folder appearing, going or renamed
                        // (or a stray file, rarely): the folder
                        // list may have changed.
                        return true;
                    }
                    if is_md && parts.len() <= 3 {
                        candidates.push(path.clone());
                    }
                    // Deeper or non-note files are outside the
                    // scan's reach and change nothing it shows.
                }
                Some("trash") => {
                    if parts.len() == 1 {
                        return true;
                    }
                    if is_md && parts.len() == 2 {
                        candidates.push(path.clone());
                    }
                }
                // Drafts, History, Exports, settings, the log,
                // the backup and everything else at the root:
                // a rescan reads none of it.
                _ => {}
            }
        }
        !self.filter_external_paths(candidates).is_empty()
    }

    pub(crate) fn read_trash_entries(&self) -> Vec<TrashEntry> {
        registries::read_trash(&self.trash_registry_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn settings_corrupt_main_recovers_from_previous() {
        let scratch = Scratch::new("settings-corrupt");
        let store = Store::for_test(scratch.path());
        let main = scratch.path().join("settings.json");
        let prev = scratch.path().join("settings.previous.json");

        // A valid previous generation (theme light) + a corrupt main.
        let previous = Settings {
            theme: "light".to_string(),
            ..Settings::default()
        };
        fs::write(&prev, previous.to_json()).unwrap();
        fs::write(&main, "{ not json at all").unwrap();
        let (recovered, was_recovered) = store.load_settings().unwrap();
        assert_eq!(recovered.theme, "light");
        assert!(was_recovered);

        // Both corrupt: the dedicated kind, not silent defaults.
        fs::write(&prev, "also not json").unwrap();
        let err = store.load_settings().unwrap_err();
        assert_eq!(err.kind, Kind::Corrupt);

        // A missing main does not hide the damaged rescue copy:
        // defaults here would let a later save cement the reset.
        let _ = fs::remove_file(&main);
        let err = store.load_settings().unwrap_err();
        assert_eq!(err.kind, Kind::Corrupt);

        // With neither generation present, this really is a
        // first run: defaults.
        let _ = fs::remove_file(&prev);
        let (defaults, _) = store.load_settings().unwrap();
        assert_eq!(defaults.theme, Settings::default().theme);

        // Saving rotates: after two saves the previous file holds
        // the first save's values.
        let first = Settings {
            theme: "light".to_string(),
            ..Settings::default()
        };
        store.save_settings(&first).unwrap();
        let second = Settings {
            theme: "dark".to_string(),
            ..Settings::default()
        };
        store.save_settings(&second).unwrap();
        let prev_settings = Settings::from_json(&fs::read_to_string(&prev).unwrap()).unwrap();
        assert_eq!(
            prev_settings.theme, "light",
            "rotation keeps the prior generation"
        );

        // Saving the same settings again (every close does) must
        // not rotate: the previous generation stays the older one
        // instead of collapsing into a copy of the main file.
        store.save_settings(&second).unwrap();
        store.save_settings(&second).unwrap();
        let prev_settings = Settings::from_json(&fs::read_to_string(&prev).unwrap()).unwrap();
        assert_eq!(
            prev_settings.theme, "light",
            "unchanged save does not rotate"
        );
        let main_settings = Settings::from_json(&fs::read_to_string(&main).unwrap()).unwrap();
        assert_eq!(main_settings.theme, "dark");
    }

    #[test]
    fn settings_missing_main_recovers_from_previous() {
        let scratch = Scratch::new("settings-missing");
        let store = Store::for_test(scratch.path());
        let main = scratch.path().join("settings.json");
        let prev = scratch.path().join("settings.previous.json");

        let previous = Settings {
            theme: "light".to_string(),
            ..Settings::default()
        };
        fs::write(&prev, previous.to_json()).unwrap();
        let _ = fs::remove_file(&main);
        let (recovered, was_recovered) = store.load_settings().unwrap();
        assert_eq!(recovered.theme, "light");
        assert!(was_recovered);

        // An empty main counts as missing too: same recovery.
        fs::write(&main, "   \n").unwrap();
        let (recovered, _) = store.load_settings().unwrap();
        assert_eq!(recovered.theme, "light");

        // Empty main plus a corrupt previous copy is damage to
        // report, not a first run, and neither file is rewritten.
        fs::write(&prev, "not valid settings").unwrap();
        let err = store.load_settings().unwrap_err();
        assert_eq!(err.kind, Kind::Corrupt);
        assert_eq!(fs::read_to_string(&main).unwrap(), "   \n");
        assert_eq!(fs::read_to_string(&prev).unwrap(), "not valid settings");
    }

    #[test]
    fn reopening_owes_a_backup_rewrite() {
        let scratch = Scratch::new("backup-owed-on-open");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "first body").unwrap();
        assert!(store.flush_backup(None).unwrap());
        assert!(
            !store.flush_backup(None).unwrap(),
            "a landed rewrite clears what was owed"
        );
        drop(store);

        // The note changed outside Folio and the backup was
        // deleted while it was closed: reopening alone must owe
        // the rewrite, with no edit inside Folio to trigger it.
        fs::write(
            scratch.path().join("Notes").join(&note.file_name),
            "edited outside",
        )
        .unwrap();
        let _ = fs::remove_file(scratch.path().join("All Notes.txt"));
        let _ = fs::remove_file(scratch.path().join("All Notes.previous.txt"));
        let store = Store::for_test(scratch.path());
        assert!(
            store.flush_backup(None).unwrap(),
            "opening owes a backup rewrite"
        );
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(text.contains("edited outside"), "{text}");
        assert!(!store.flush_backup(None).unwrap());
    }

    #[test]
    fn an_unchanged_reopen_keeps_both_backup_generations() {
        let scratch = Scratch::new("backup-unchanged-reopen");
        let store = Store::for_test(scratch.path());
        let _first = store.create_note("", "first body").unwrap();
        assert!(store.flush_backup(None).unwrap());
        let _second = store.create_note("", "second body").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let main_before = fs::read_to_string(store.backup_path()).unwrap();
        let prev_before = fs::read_to_string(store.previous_backup_path()).unwrap();
        assert!(main_before.contains("second body"));
        assert!(!prev_before.contains("second body"));
        drop(store);

        // Reopening owes a rewrite, but the library is unchanged:
        // neither generation may move, or the previous copy
        // collapses into the main one launch by launch.
        let store = Store::for_test(scratch.path());
        assert!(store.flush_backup(None).unwrap());
        assert_eq!(
            fs::read_to_string(store.backup_path()).unwrap(),
            main_before
        );
        assert_eq!(
            fs::read_to_string(store.previous_backup_path()).unwrap(),
            prev_before,
            "the older generation survives an unchanged reopen"
        );
    }

    #[test]
    fn a_large_documents_mirror_is_recognised_by_its_prefix() {
        let scratch = Scratch::new("backup-large-mirror");
        let store = Store::for_test(scratch.path());
        let documents = scratch.path().join("Documents");
        let folio = documents.join("Folio");
        fs::create_dir_all(&folio).unwrap();
        let mirror = folio.join("All Notes.txt");
        // Past the old 4096-byte whole-file cap: the mirror must
        // still be recognised as Folio's own and kept in step.
        fs::write(
            &mirror,
            format!("# FOLIO BACKUP\nstale\n{}", "x".repeat(5000)),
        )
        .unwrap();
        let _note = store.create_note("", "fresh mirror body").unwrap();

        assert!(store.flush_backup(Some(&documents)).unwrap());
        let mirrored = fs::read_to_string(&mirror).unwrap();
        assert!(mirrored.starts_with("# FOLIO BACKUP"));
        assert!(
            mirrored.contains("fresh mirror body"),
            "a backup larger than 4096 bytes must not be left stale"
        );
    }

    #[test]
    fn a_corrupt_main_backup_never_rotates_over_the_previous() {
        let scratch = Scratch::new("backup-corrupt-no-rotate");
        let store = Store::for_test(scratch.path());
        let _note = store.create_note("", "live body").unwrap();
        assert!(store.flush_backup(None).unwrap());
        let _second = store.create_note("", "second body").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let prev_before = fs::read_to_string(store.previous_backup_path()).unwrap();
        // The main backup is truncated while Folio is closed.
        // The owed rewrite regenerates it from the library, but
        // the corrupt bytes must not rotate over the previous
        // generation on the way.
        let main = fs::read_to_string(store.backup_path()).unwrap();
        fs::write(store.backup_path(), &main[..main.len() / 2]).unwrap();
        drop(store);
        let store = Store::for_test(scratch.path());
        assert!(store.flush_backup(None).unwrap());
        let healed = fs::read_to_string(store.backup_path()).unwrap();
        assert!(healed.contains("second body"), "{healed}");
        assert_eq!(
            fs::read_to_string(store.previous_backup_path()).unwrap(),
            prev_before,
            "the rescue generation stays intact"
        );
    }

    #[test]
    fn settings_oversize_main_recovers_and_never_rotates() {
        let scratch = Scratch::new("settings-oversize");
        let store = Store::for_test(scratch.path());
        let main = scratch.path().join("settings.json");
        let prev = scratch.path().join("settings.previous.json");
        let previous = Settings {
            theme: "light".to_string(),
            ..Settings::default()
        };
        fs::write(&prev, previous.to_json()).unwrap();
        // Past the read cap: present, but unreadable as settings.
        fs::write(&main, vec![b'x'; 4 * 1024 * 1024 + 1]).unwrap();

        let (recovered, was_recovered) = store.load_settings().unwrap();
        assert_eq!(recovered.theme, "light");
        assert!(was_recovered);

        // Saving must not rotate the oversize main over the
        // rescue generation recovery just used.
        let next = Settings {
            theme: "dark".to_string(),
            ..Settings::default()
        };
        store.save_settings(&next).unwrap();
        let prev_settings = Settings::from_json(&fs::read_to_string(&prev).unwrap()).unwrap();
        assert_eq!(
            prev_settings.theme, "light",
            "the rescue generation stays intact"
        );
        let (loaded, _) = store.load_settings().unwrap();
        assert_eq!(loaded.theme, "dark");

        // Oversize main with no previous copy is corrupt, never
        // silent defaults a later save would cement.
        fs::write(&main, vec![b'x'; 4 * 1024 * 1024 + 1]).unwrap();
        let _ = fs::remove_file(&prev);
        let err = store.load_settings().unwrap_err();
        assert_eq!(err.kind, Kind::Corrupt);
    }

    #[test]
    fn settings_empty_main_never_rotates_over_the_rescue_copy() {
        let scratch = Scratch::new("settings-empty-main");
        let store = Store::for_test(scratch.path());
        let main = scratch.path().join("settings.json");
        let prev = scratch.path().join("settings.previous.json");
        let previous = Settings {
            theme: "light".to_string(),
            ..Settings::default()
        };
        fs::write(&prev, previous.to_json()).unwrap();
        // An empty main recovers from the previous copy, and the
        // next save must not rotate that emptiness over it.
        fs::write(&main, "").unwrap();
        let (recovered, was_recovered) = store.load_settings().unwrap();
        assert_eq!(recovered.theme, "light");
        assert!(was_recovered);
        let next = Settings {
            theme: "dark".to_string(),
            ..Settings::default()
        };
        store.save_settings(&next).unwrap();
        let prev_settings = Settings::from_json(&fs::read_to_string(&prev).unwrap()).unwrap();
        assert_eq!(prev_settings.theme, "light", "the rescue copy stays intact");
        let (loaded, _) = store.load_settings().unwrap();
        assert_eq!(loaded.theme, "dark");
    }

    #[test]
    fn sweep_keeps_legacy_body_of_a_hex_named_note() {
        let scratch = Scratch::new("sweep-hex");
        let store = Store::for_test(scratch.path());
        // A note named with exactly 16 hex chars: its legacy draft
        // body looks hashed by name alone.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let hex = format!(
            "{:08x}{:08x}",
            std::process::id(),
            (nanos & 0xffff_ffff) as u32
        );
        assert_eq!(hex.len(), 16);
        let note_name = format!("{hex}.md");
        fs::write(store.notes_dir().join(&note_name), "hex note body").unwrap();
        fs::create_dir_all(store.drafts_dir()).unwrap();
        let legacy_body = store.drafts_dir().join(format!("{hex}.draft"));
        fs::write(&legacy_body, "parked hex draft").unwrap();
        let orphan_hex = format!(
            "{:08x}{:08x}",
            std::process::id().wrapping_add(1),
            (nanos & 0xffff_ffff) as u32
        );
        let orphan_body = store.drafts_dir().join(format!("{orphan_hex}.draft"));
        fs::write(&orphan_body, "true orphan").unwrap();

        store.sweep_orphan_draft_bodies();
        assert!(
            legacy_body.is_file(),
            "the hex-named note's legacy body survives"
        );
        assert!(
            !orphan_body.is_file(),
            "a hashed body naming no note is adopted, not left hashed"
        );
        let drafts = store.drafts();
        assert!(
            drafts
                .iter()
                .any(|d| d.recovered_orphan && d.content == "true orphan"),
            "the orphan body is offered as a recovered draft: {drafts:?}"
        );
    }

    #[test]
    fn filter_external_paths_reports_a_vanished_baselined_file() {
        let scratch = Scratch::new("filter-external");
        let store = Store::for_test(scratch.path());
        let path = store.notes_dir().join("watcher-note.md");
        fs::write(&path, "watched body").unwrap();
        store.note_written(&path, "watched body");
        assert!(store.filter_external_paths(vec![path.clone()]).is_empty());
        let _ = fs::remove_file(&path);
        assert_eq!(
            store.filter_external_paths(vec![path.clone()]),
            vec![path.clone()],
            "a vanished file with a standing baseline is an external delete"
        );
        // Folio's own removal is a tombstone: the absence is its
        // doing, a reappearance is an outside change.
        store.note_removed(&path);
        assert!(store.filter_external_paths(vec![path.clone()]).is_empty());
        fs::write(&path, "back again").unwrap();
        assert_eq!(
            store.filter_external_paths(vec![path.clone()]),
            vec![path.clone()]
        );
    }

    #[test]
    fn watcher_paths_decide_rescan_without_reading_the_library() {
        let scratch = Scratch::new("watcher-decision");
        let store = Store::for_test(scratch.path());
        let root = scratch.path().to_path_buf();
        let note = store.create_note("", "own text").unwrap();
        let note_path = store.notes_dir().join(&note.file_name);
        // Folio's own save, draft, history, settings, log and
        // backup writes: no rescan.
        assert!(!store.watcher_needs_rescan(&[
            note_path.clone(),
            root.join("Drafts").join("x.draft"),
            root.join("drafts.json"),
            root.join("History").join(&note.file_name).join("2026.md"),
            root.join("settings.json"),
            root.join("folio.log"),
            root.join("All Notes.txt"),
            store.notes_dir().join(".tmp-1-abc-def"),
        ]));
        // An outside edit of that same note: rescan.
        fs::write(&note_path, "outside text").unwrap();
        assert!(store.watcher_needs_rescan(std::slice::from_ref(&note_path)));
        // A note Folio never wrote, a folder change and a
        // registry the list reads: rescan.
        assert!(store.watcher_needs_rescan(&[store.notes_dir().join("new.md")]));
        assert!(store.watcher_needs_rescan(&[store.notes_dir().join("Work")]));
        assert!(store.watcher_needs_rescan(&[root.join("pins.json")]));
        // A path outside the data folder cannot be vouched for.
        assert!(store.watcher_needs_rescan(&[PathBuf::from("/elsewhere/note.md")]));
    }

    #[test]
    fn health_probe_leaves_no_file_behind() {
        let scratch = Scratch::new("health");
        let store = Store::for_test(scratch.path());
        assert!(store.health().is_empty());
        let names: Vec<String> = fs::read_dir(scratch.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names.iter().any(|n| n.contains("health-probe")),
            "no probe file name ever appears: {names:?}"
        );
        assert!(!names.iter().any(|n| atomic::is_temp_name(n)), "{names:?}");
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[cfg(unix)]
    #[test]
    fn a_linked_top_folder_refuses_open_and_writes() {
        let scratch = Scratch::new("top-dir-link");
        let outside = scratch.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        let root = scratch.path().join("data");
        fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Notes")).unwrap();
        let log = Arc::new(Log::open(&root));
        assert!(Store::open(root.clone(), log).is_err());
        assert!(
            fs::read_dir(&outside).unwrap().next().is_none(),
            "nothing written through the link"
        );
        // Swapped after open: mutations refuse, health reports.
        let root2 = scratch.path().join("data2");
        fs::create_dir_all(&root2).unwrap();
        let store = Store::for_test(&root2);
        let _ = fs::remove_dir_all(store.drafts_dir());
        std::os::unix::fs::symlink(&outside, store.drafts_dir()).unwrap();
        assert!(store.save_draft("", "x.md", "text", "").is_err());
        assert!(store.health().iter().any(|p| p.contains("Drafts")));
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
    }

    #[test]
    fn registry_damage_is_surfaced_in_health() {
        let scratch = Scratch::new("health-registry");
        let store = Store::for_test(scratch.path());
        fs::write(store.pins_path(), "{ not json").unwrap();
        assert!(
            store
                .health()
                .iter()
                .any(|problem| problem.contains("pins.json")),
            "{:?}",
            store.health()
        );
    }
}
