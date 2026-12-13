//! The Folio folder: every operation on notes, folders, trash,
//! drafts, previous versions, backup and export. One store owns
//! one data folder; interior locking lets the app call it from
//! worker threads. Notes are never rewritten on open, search or
//! backup: only a save writes a note.

mod drafts;
mod export;
mod folders;
mod notes;
mod revisions;
mod trash;

pub use drafts::Draft;
pub use notes::SaveOutcome;
pub use revisions::Revision;

use std::collections::{HashMap, HashSet};
use std::fs;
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
    own_writes: Mutex<HashMap<PathBuf, String>>,
}

// The app calls the store from worker threads.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Store>();
};

fn lock(mutex: &Mutex<()>) -> MutexGuard<'_, ()> {
    mutex.lock().unwrap_or_else(|taken| taken.into_inner())
}

impl Store {
    /// Open a data folder, creating `Notes/` and `Trash/` and
    /// sweeping leftover temp files and orphaned draft bodies.
    pub fn open(root: PathBuf, log: Arc<Log>) -> Result<Store> {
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
        };
        store.sweep_temps(None);
        Ok(store)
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
        if !dir.exists() {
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
            .insert(path.to_path_buf(), fnv1a_hex(content.as_bytes()));
    }

    pub(crate) fn note_removed(&self, path: &Path) {
        self.own_writes
            .lock()
            .unwrap_or_else(|taken| taken.into_inner())
            .remove(path);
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
        if changed {
            let _ = registries::write_pins(&self.pins_path(), &pins);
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
        let _ = registries::write_pins(&self.pins_path(), &pins);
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
        if changed {
            let _ = registries::write_trash(&self.trash_registry_path(), &entries);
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
        if pins.len() != before {
            let _ = registries::write_pins(&self.pins_path(), &pins);
        }
    }

    pub(crate) fn unpin(&self, file_name: &str) {
        self.unpin_many(&[file_name.to_string()]);
    }

    // -----------------------------------------------------------------
    // Settings, with previous-copy recovery
    // -----------------------------------------------------------------

    /// Load the settings: the main file, else the previous copy
    /// (reported as recovered), else the defaults on a first run.
    /// Both copies unreadable is an error, never a silent reset.
    pub fn load_settings(&self) -> Result<(Settings, bool)> {
        let main = self.root.join("settings.json");
        // An empty main file is a missing one, not a corrupt one:
        // nothing was ever written to it.
        let main_data = registries::read_text_lossy(&main);
        let main_exists = main_data
            .as_deref()
            .is_some_and(|data| !data.trim().is_empty());
        if main_exists
            && let Some(data) = &main_data
            && let Some(settings) = Settings::from_json(data)
        {
            return Ok((settings, false));
        }
        let previous = self.root.join("settings.previous.json");
        if previous.exists()
            && let Some(data) = registries::read_text_lossy(&previous)
            && let Some(settings) = Settings::from_json(&data)
        {
            self.log_line(if main_exists {
                "settings.json was corrupt; recovered settings from settings.previous.json"
            } else {
                "settings.json was missing; recovered settings from settings.previous.json"
            });
            return Ok((settings, true));
        }
        if !main_exists {
            return Ok((Settings::default(), false));
        }
        Err(Error::new(
            Kind::Corrupt,
            "Settings file is corrupt and no readable previous settings were found.",
        ))
    }

    /// Save the settings, keeping the previous generation. The new
    /// file is written and flushed first, then the old one rotates
    /// away and the new one lands with one rename.
    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let mut settings = settings.clone();
        settings.sanitize();
        if settings.version == 0 {
            settings.version = 1;
        }
        let _guard = self.lock_registry();
        let path = self.root.join("settings.json");
        let staged = atomic::stage(
            &path,
            settings.to_json().as_bytes(),
            atomic::RENAME_BUDGET_LOCKED_MS,
        )?;
        if path.exists() {
            let previous = self.root.join("settings.previous.json");
            if let Err(cause) = atomic::rename_with_retry_locked(&path, &previous) {
                self.log_line(&format!("could not rotate settings.json: {cause}"));
            }
        }
        staged.commit()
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
        let backup_path = self.backup_path();
        {
            // Seed from the backup on disk, or from the previous
            // generation when the newest is missing or its header
            // is unreadable: a rewrite that died after rotating
            // the old file away must not drop the guard's floor.
            let count = [backup_path.clone(), self.previous_backup_path()]
                .iter()
                .find_map(|path| {
                    registries::read_text_lossy(path).and_then(|text| backup::total_notes(&text))
                });
            self.guard
                .lock()
                .unwrap_or_else(|t| t.into_inner())
                .set_baseline(count);
        }
        let (count, heal_log) = {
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
        if let Some(line) = heal_log {
            self.log_line(&line);
        }
        let output = backup::render(notes, &Moment::now().rfc3339());
        // Write and flush the new file first, then rotate, then one
        // rename: the gap with no All Notes.txt is a single rename
        // Rotation is best effort.
        let staged = atomic::stage(
            &backup_path,
            output.as_bytes(),
            atomic::RENAME_BUDGET_FULL_MS,
        )?;
        if backup_path.exists() {
            let _ = atomic::rename_with_retry(&backup_path, &self.previous_backup_path());
        }
        staged.commit()?;
        self.guard
            .lock()
            .unwrap_or_else(|t| t.into_inner())
            .note_written(count, tally_at_scan);
        // The Documents copy is kept in step, best effort: it can
        // never delay or fail the local backup.
        if let Some(documents) = documents {
            let dest = documents.join("Folio").join("All Notes.txt");
            if let Err(cause) = atomic::write(&dest, output.as_bytes()) {
                self.log_line(&format!(
                    "could not update the Documents backup copy ({}): {}",
                    dest.display(),
                    cause.message
                ));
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
        let tally_at_scan = self.tally_snapshot();
        let notes = self.scan_notes()?;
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
        for (label, path) in [("Notes", self.notes_dir()), ("Trash", self.trash_dir())] {
            if path.exists() && (!path.is_dir() || is_symlink_path(&path)) {
                problems.push(format!(
                    "{label} exists but is not a usable folder: {}",
                    path.display()
                ));
            }
        }
        problems
    }

    /// Delete leftover temp files from the data folders and
    /// orphaned hashed draft bodies. A crash mid-write can leave a
    /// temp behind; a file that merely starts with `.tmp-` is a
    /// user file and is never swept.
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
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if atomic::is_temp_name(&name) && entry.path().is_file() {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
        self.sweep_orphan_draft_bodies();
    }

    pub(crate) fn sweep_orphan_draft_bodies(&self) {
        // A corrupt registry claims nothing on paper; sweeping
        // then would delete every parked draft body.
        let Some(metas) = registries::read_drafts_checked(&self.drafts_registry_path()) else {
            return;
        };
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        for meta in metas {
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
                // A legacy body for a note named with exactly 16 hex
                // characters looks hashed. When such a note exists,
                // live or trashed, the body is its legacy draft.
                let stem = raw_name.strip_suffix(".draft").unwrap_or(raw_name);
                let note_name = format!("{stem}.md");
                let trashed =
                    trashed_names.get_or_insert_with(|| list_trash_names(&self.trash_dir()));
                if self.find_note_path(&note_name).is_some()
                    || trashed.contains(&name_identity(&note_name))
                {
                    continue;
                }
                let _ = fs::remove_file(&path);
            }
        }
    }

    /// Drop the paths that are Folio's own writes: a path whose
    /// content still hashes to what Folio last wrote there is not
    /// an outside change. A baselined path whose file has vanished
    /// is an outside delete and is reported.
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
            if let Some(expected) = snapshot.get(&path) {
                if !path.is_file() {
                    drop_from_table.push(path.clone());
                    external.push(path);
                    continue;
                }
                if fnv1a_hex(read_note_file(&path).content.as_bytes()) == *expected {
                    continue;
                }
                drop_from_table.push(path.clone());
            }
            external.push(path);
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

        // Missing main: defaults.
        let _ = fs::remove_file(&main);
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
            "a hashed body naming no note is swept"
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
            vec![path],
            "a vanished file with a standing baseline is an external delete"
        );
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
