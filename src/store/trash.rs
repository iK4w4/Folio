//! Trash: deleting is a move to `Trash/` with the original folder
//! remembered in trash.json, so restore puts the note back where
//! it was. Deleting forever and emptying the trash are the only
//! destroys.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::fnv::fnv1a_hex;
use crate::model::names::{is_safe_bare_md_name, md_stem, stem_fitting};
use crate::model::notes::{
    Note, has_md_extension, is_symlink_path, moment_of, name_taken_in_dir, read_note_file,
};
use crate::model::registries::{self, TrashEntry};
use crate::model::time::Moment;
use crate::store::Store;

/// Delete a file even when it is read-only: clear the flag
/// first (permanent delete is the one destroy the user asked
/// for by name).
fn remove_file_force(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(first) => {
            if let Ok(meta) = fs::metadata(path) {
                let mut permissions = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                let _ = fs::set_permissions(path, permissions);
            }
            fs::remove_file(path).map_err(|_| first)
        }
    }
}

impl Store {
    /// Move one note to Trash. Returns false when it is not there.
    pub fn delete_note(&self, folder: &str, file_name: &str) -> Result<bool> {
        self.check_top_dirs()?;
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        let _guard = self.lock_registry();
        let located = self.locate_in_folder(folder, file_name);
        if let Some((path, folder_label)) = located {
            let disk_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(file_name)
                .to_string();
            self.trash_one(&path, &disk_name, &folder_label)?;
            self.note_removed(&path);
            self.mark_deletions(1);
            return Ok(true);
        }
        Ok(false)
    }

    /// Move the file at `path` into Trash under a free name and
    /// record where it came from. The caller holds the registry
    /// lock. A registry failure rolls the move back.
    pub(crate) fn trash_one(&self, path: &Path, file_name: &str, folder: &str) -> Result<()> {
        let trash_dir = self.trash_dir();
        if !trash_dir.exists() {
            let _ = fs::create_dir_all(&trash_dir);
        }
        let dest = trash_dir.join(file_name);
        let had_collision = name_taken_in_dir(&trash_dir, file_name);
        let dest = if had_collision {
            // Never overwrite a trashed file of the same name: the
            // new one carries the time and a random suffix.
            let stem = md_stem(file_name);
            let civil = Moment::now().local();
            let stamp = format!("{:02}-{:02}-{:02}", civil.hour, civil.minute, civil.second);
            let hex = atomic::random_u32();
            let mut suffix = format!("_{stamp}_{hex:08x}.md");
            let mut candidate = trash_dir.join(format!("{}{suffix}", stem_fitting(stem, &suffix)));
            let mut n = 0u32;
            while name_taken_in_dir(
                &trash_dir,
                candidate.file_name().and_then(|n| n.to_str()).unwrap_or(""),
            ) {
                n += 1;
                suffix = format!("_{stamp}_{hex:08x}_{n}.md");
                candidate = trash_dir.join(format!("{}{suffix}", stem_fitting(stem, &suffix)));
            }
            candidate
        } else {
            dest
        };
        // No-replace: a file planted in Trash under the chosen
        // name in the gap wins it; the note stays where it was.
        atomic::rename_new_with_retry_locked(path, &dest).map_err(|cause| {
            if atomic::is_already_exists(&cause) {
                Error::new(
                    Kind::NameExists,
                    "A file with that name already exists in Trash.",
                )
                .with_path(&dest)
            } else {
                Error::caused(Kind::Io, "cannot move the note to Trash", cause).with_path(path)
            }
        })?;
        // Baseline the trashed copy for the watcher: its arrival
        // in Trash is Folio's own doing, not an outside change.
        self.note_written(&dest, &read_note_file(&dest).content);
        let mut entries = self.read_trash_entries();
        // Drop only a stale entry for this name: when there was a
        // collision, the earlier trashed file's entry must survive.
        entries.retain(|entry| entry.file_name != file_name || had_collision);
        entries.push(TrashEntry {
            file_name: dest
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            folder: folder.to_string(),
            trashed_at: Moment::now().rfc3339(),
            original_name: if had_collision {
                file_name.to_string()
            } else {
                String::new()
            },
        });
        if let Err(cause) = registries::write_trash(&self.trash_registry_path(), &entries) {
            match atomic::rename_new_with_retry_locked(&dest, path) {
                Ok(()) => {
                    self.note_removed(&dest);
                    self.note_written(path, &read_note_file(path).content);
                }
                Err(rollback) => {
                    // Neither the file nor its record moved back: the
                    // note sits in Trash without a folder record.
                    // Said in the log, where it is at least findable.
                    self.log_line(&format!(
                    "the note could not be moved back out of Trash ({}) after its Trash record failed ({}); it is in {} under the name {}",
                    rollback,
                    cause.message,
                    trash_dir.display(),
                    dest.file_name().unwrap_or_default().to_string_lossy()
                ));
                }
            }
            return Err(cause);
        }
        Ok(())
    }

    /// The trashed notes, most recently trashed first, ordered by
    /// the moment itself rather than its written form.
    pub fn scan_trash(&self) -> Result<Vec<Note>> {
        let dir = self.trash_dir();
        let pins = registries::read_pins(&self.pins_path());
        let entries = self.read_trash_entries();
        let mut earliest: HashMap<&str, (&str, &str)> = HashMap::new();
        for entry in &entries {
            earliest
                .entry(entry.file_name.as_str())
                .or_insert((entry.folder.as_str(), entry.trashed_at.as_str()));
        }
        let mut notes = Vec::new();
        if let Ok(read) = fs::read_dir(&dir) {
            for entry in read.flatten() {
                let path = entry.path();
                if is_symlink_path(&path) {
                    continue;
                }
                if path.is_file()
                    && has_md_extension(&path)
                    && let Some(file_name) = path.file_name().and_then(|n| n.to_str())
                {
                    let read = read_note_file(&path);
                    let modified = entry
                        .metadata()
                        .ok()
                        .and_then(|meta| meta.modified().ok())
                        .map(moment_of)
                        .unwrap_or_else(Moment::now);
                    let (folder, trashed_at) = earliest.get(file_name).copied().unwrap_or_default();
                    notes.push(Note {
                        pinned: registries::pin_matches(&pins, folder, file_name),
                        content_hash: fnv1a_hex(read.content.as_bytes()),
                        file_name: file_name.to_string(),
                        folder: folder.to_string(),
                        content: read.content,
                        created_at: modified.rfc3339(),
                        modified_at: modified.rfc3339(),
                        created: modified,
                        modified,
                        size_bytes: read.size_bytes,
                        load_error: read.load_error,
                        name_valid: is_safe_bare_md_name(file_name),
                        needs_transcode: read.needs_transcode,
                        trashed_at: (!trashed_at.is_empty()).then(|| trashed_at.to_string()),
                    });
                }
            }
        }
        notes.sort_by(|a, b| {
            let key = |note: &Note| {
                note.trashed_at
                    .as_deref()
                    .and_then(Moment::parse_rfc3339)
                    .unwrap_or(note.modified)
            };
            key(b)
                .cmp(&key(a))
                .then_with(|| b.modified.cmp(&a.modified))
                .then_with(|| a.file_name.cmp(&b.file_name))
        });
        Ok(notes)
    }

    /// Bring a trashed note back to the folder it came from. A
    /// live note of the same name anywhere refuses the restore.
    pub fn restore_note(&self, file_name: &str) -> Result<bool> {
        self.check_top_dirs()?;
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        let _guard = self.lock_registry();
        let src = self.trash_dir().join(file_name);
        if !src.is_file() || is_symlink_path(&src) {
            return Ok(false);
        }
        let mut entries = self.read_trash_entries();
        let (folder, original_name) = entries
            .iter()
            .find(|entry| entry.file_name == file_name)
            .map(|entry| (entry.folder.clone(), entry.original_name.clone()))
            .unwrap_or_default();
        // The recorded folder is hand-editable: an invalid one
        // lands the note in the root rather than losing it.
        let dest_dir = self
            .resolve_folder_dir(&folder)
            .unwrap_or_else(|_| self.notes_dir());
        if !dest_dir.exists() {
            fs::create_dir_all(&dest_dir).map_err(|cause| {
                Error::caused(Kind::Io, "cannot create the folder", cause).with_path(&dest_dir)
            })?;
        }
        // A collision-suffixed trash name restores under its
        // original name when that is free IN THE DESTINATION
        // FOLDER, so history, drafts and pins keyed by the
        // original reattach. The same name in a different
        // folder is a different note and must not block this.
        let restore_name = if !original_name.is_empty()
            && original_name != file_name
            && is_safe_bare_md_name(&original_name)
            && !dest_dir.join(&original_name).exists()
        {
            original_name
        } else {
            file_name.to_string()
        };
        if dest_dir.join(&restore_name).exists() {
            return Err(Error::new(
                Kind::NameExists,
                "A note with that name already exists.",
            ));
        }
        let dest = dest_dir.join(&restore_name);
        // No-replace: a note planted at the destination in the
        // gap wins the name; the trashed note stays in Trash.
        atomic::rename_new_with_retry_locked(&src, &dest).map_err(|cause| {
            if atomic::is_already_exists(&cause) {
                Error::new(Kind::NameExists, "A note with that name already exists.")
                    .with_path(&dest)
            } else {
                Error::caused(Kind::Io, "cannot restore the note", cause).with_path(&src)
            }
        })?;
        self.note_written(&dest, &read_note_file(&dest).content);
        self.note_removed(&src);
        if restore_name != file_name {
            self.transfer_pin(&folder, file_name, &folder, &restore_name);
            self.retag_draft(&folder, file_name, &folder, &restore_name);
            self.rename_history_dir(file_name, &restore_name);
        }
        entries.retain(|entry| entry.file_name != file_name);
        // The note is restored; a failed registry write must not
        // report it as failed. The stale entry is harmless.
        if let Err(cause) = registries::write_trash(&self.trash_registry_path(), &entries) {
            self.log_line(&format!(
                "restore_note: could not update trash.json: {}",
                cause.message
            ));
        }
        self.mark_changed();
        Ok(true)
    }

    /// Destroy one trashed note for good, only while it still
    /// holds the content the confirmation named (`expected_hash`
    /// from the dialog's opening): a different note that took
    /// the name in between is a conflict, never destroyed on a
    /// confirmation given for another note.
    pub fn delete_permanent_pinned(
        &self,
        file_name: &str,
        expected_hash: Option<&str>,
    ) -> Result<bool> {
        self.check_top_dirs()?;
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        let _guard = self.lock_registry();
        let path = self.trash_dir().join(file_name);
        if path.is_file() && !is_symlink_path(&path) {
            // An empty hash is no pin: a note too large or
            // unreadable to hash at the dialog must still be
            // deletable forever by name.
            if let Some(expected) = expected_hash.filter(|hash| !hash.is_empty()) {
                let read = read_note_file(&path);
                if read.load_error.is_some() || fnv1a_hex(read.content.as_bytes()) != expected {
                    return Err(Error::new(
                        Kind::Conflict,
                        "That note in Trash changed since you were asked. Nothing was deleted.",
                    ));
                }
            }
            remove_file_force(&path).map_err(|cause| {
                Error::caused(Kind::Io, "cannot delete the note", cause).with_path(&path)
            })?;
            self.note_removed(&path);
            let mut entries = self.read_trash_entries();
            entries.retain(|entry| entry.file_name != file_name);
            let _ = registries::write_trash(&self.trash_registry_path(), &entries);
            if self.find_note_path(file_name).is_none() {
                self.unpin(file_name);
                self.remove_history_and_drafts(file_name);
            }
            // No backup tally: the note left the library when it
            // was trashed, and was tallied then. Tallying again
            // would let a later missing note pass the guard.
            return Ok(true);
        }
        Ok(false)
    }

    /// Destroy every trashed note. Returns how many went; files
    /// that could not be deleted are reported after the rest.
    pub fn empty_trash(&self) -> Result<usize> {
        self.empty_trash_pinned(None)
    }

    /// Destroy the trashed notes a confirmation named, pinned by
    /// (file name, content hash): arrivals and replacements after
    /// the dialog opened were never confirmed and survive. An
    /// empty hash is no pin. `None` empties the whole Trash.
    pub fn empty_trash_pinned(&self, only: Option<&[(String, String)]>) -> Result<usize> {
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        let dir = self.trash_dir();
        let mut emptied: Vec<String> = Vec::new();
        let mut failures = 0usize;
        let mut conflicts = 0usize;
        if let Ok(read) = fs::read_dir(&dir) {
            for entry in read.flatten() {
                let path = entry.path();
                if is_symlink_path(&path) {
                    continue;
                }
                if path.is_file() && has_md_extension(&path) {
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    // Pinned by (name, content hash) like
                    // delete_permanent_pinned: a replacement that
                    // took the name after confirmation survives.
                    let expected = match only {
                        None => None,
                        Some(pins) => match pins.iter().find(|pin| pin.0 == name) {
                            Some(pin) => Some(pin.1.as_str()),
                            None => continue,
                        },
                    };
                    if let Some(expected) = expected.filter(|hash| !hash.is_empty()) {
                        let read = read_note_file(&path);
                        if read.load_error.is_some()
                            || fnv1a_hex(read.content.as_bytes()) != expected
                        {
                            conflicts += 1;
                            continue;
                        }
                    }
                    if remove_file_force(&path).is_ok() {
                        emptied.push(name.to_string());
                    } else {
                        failures += 1;
                    }
                }
            }
        }
        // The registry goes only when no note remains in Trash;
        // survivors keep their folder records.
        let remaining = fs::read_dir(&dir).map(|read| {
            read.flatten().any(|entry| {
                let path = entry.path();
                path.is_file() && has_md_extension(&path)
            })
        });
        if matches!(remaining, Ok(false)) {
            let _ = fs::remove_file(self.trash_registry_path());
        } else if matches!(remaining, Ok(true)) {
            let survivors: Vec<TrashEntry> = self
                .read_trash_entries()
                .into_iter()
                .filter(|entry| self.trash_dir().join(&entry.file_name).is_file())
                .collect();
            let _ = registries::write_trash(&self.trash_registry_path(), &survivors);
        }
        for name in &emptied {
            self.note_removed(&dir.join(name));
        }
        let orphaned: Vec<String> = emptied
            .iter()
            .filter(|name| self.find_note_path(name).is_none())
            .cloned()
            .collect();
        self.unpin_many(&orphaned);
        for name in &orphaned {
            self.remove_history_and_drafts(name);
        }
        // No backup tally, for the same reason as delete_permanent.
        if conflicts > 0 {
            return Err(Error::new(
                Kind::Conflict,
                format!(
                    "{conflicts} note(s) in Trash changed since confirmation and were left in Trash."
                ),
            ));
        }
        if failures > 0 {
            return Err(Error::new(
                Kind::Partial,
                format!(
                    "{failures} note(s) in Trash could not be permanently deleted (the destination may be locked or read-only)."
                ),
            ));
        }
        Ok(emptied.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn trash_one_generates_unique_names_on_rapid_calls() {
        let scratch = Scratch::new("trash-unique");
        let store = Store::for_test(scratch.path());
        let file_name = "trashuniq.md";
        let dir = store.trash_dir();
        let seed = dir.join(file_name);
        fs::write(&seed, "first").unwrap();
        let mut entries = store.read_trash_entries();
        entries.push(TrashEntry {
            file_name: file_name.to_string(),
            folder: String::new(),
            trashed_at: Moment::now().rfc3339(),
            original_name: String::new(),
        });
        registries::write_trash(&store.trash_registry_path(), &entries).unwrap();
        let src = store.notes_dir().join(file_name);
        fs::write(&src, "second").unwrap();
        store.trash_one(&src, file_name, "").unwrap();
        assert_eq!(fs::read_to_string(dir.join(file_name)).unwrap(), "first");
        let trashed = store.scan_trash().unwrap();
        let matches: Vec<_> = trashed
            .iter()
            .filter(|n| n.content == "second" || n.content == "first")
            .collect();
        assert_eq!(matches.len(), 2, "both contents must be in trash");
        assert!(!src.exists(), "source must be gone after trash_one");
    }

    #[test]
    fn trash_one_keeps_first_trashed_notes_folder() {
        let scratch = Scratch::new("trash-keeps-folder");
        let store = Store::for_test(scratch.path());
        let folder = "trashfolder";
        assert!(store.create_folder(folder).unwrap());
        let file_name = "trashkeep.md";
        let seed = store.trash_dir().join(file_name);
        fs::write(&seed, "first").unwrap();
        let mut entries = store.read_trash_entries();
        entries.push(TrashEntry {
            file_name: file_name.to_string(),
            folder: folder.to_string(),
            trashed_at: Moment::now().rfc3339(),
            original_name: String::new(),
        });
        registries::write_trash(&store.trash_registry_path(), &entries).unwrap();
        let src = store.notes_dir().join(file_name);
        fs::write(&src, "second").unwrap();
        store.trash_one(&src, file_name, "").unwrap();
        let entries = store.read_trash_entries();
        assert!(
            entries
                .iter()
                .any(|e| e.file_name == file_name && e.folder == folder),
            "the first trashed note's folder entry must survive; got {entries:?}"
        );
    }

    #[test]
    fn trash_round_trip_and_empty() {
        let scratch = Scratch::new("trash-round-trip");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("Work").unwrap());
        let note = store.create_note("Work", "to trash and back").unwrap();
        assert!(store.delete_note("Work", &note.file_name).unwrap());
        assert!(store.scan_notes().unwrap().is_empty());
        let trashed = store.scan_trash().unwrap();
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].folder, "Work");
        assert!(trashed[0].trashed_at.is_some());
        assert!(store.restore_note(&note.file_name).unwrap());
        let notes = store.scan_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].folder, "Work");
        // Emptying destroys and drops the registry.
        assert!(store.delete_note("Work", &note.file_name).unwrap());
        assert_eq!(store.empty_trash().unwrap(), 1);
        assert!(store.scan_trash().unwrap().is_empty());
        assert!(!store.trash_registry_path().exists());
    }

    #[test]
    fn pinned_destroy_only_takes_what_was_confirmed() {
        let scratch = Scratch::new("trash-pinned");
        let store = Store::for_test(scratch.path());
        let dir = store.trash_dir();
        fs::write(dir.join("asked.md"), "the asked note").unwrap();
        fs::write(dir.join("later.md"), "arrived after the dialog").unwrap();
        // Emptying only the confirmed names leaves the later
        // arrival in Trash.
        let gone = store
            .empty_trash_pinned(Some(&[("asked.md".to_string(), String::new())]))
            .unwrap();
        assert_eq!(gone, 1);
        assert!(!dir.join("asked.md").exists());
        assert!(
            dir.join("later.md").exists(),
            "never confirmed, never destroyed"
        );
        // A name whose content changed since the confirmation
        // is refused whole.
        let hash = fnv1a_hex(b"arrived after the dialog");
        fs::write(dir.join("later.md"), "a different note took the name").unwrap();
        let err = store
            .delete_permanent_pinned("later.md", Some(&hash))
            .unwrap_err();
        assert_eq!(err.kind, Kind::Conflict);
        assert!(dir.join("later.md").exists());
        // The matching hash destroys it.
        let hash = fnv1a_hex(b"a different note took the name");
        assert!(
            store
                .delete_permanent_pinned("later.md", Some(&hash))
                .unwrap()
        );
        assert!(!dir.join("later.md").exists());
    }

    #[test]
    fn permanent_delete_does_not_tally_against_the_backup_guard() {
        let scratch = Scratch::new("trash-tally");
        let store = Store::for_test(scratch.path());
        let keep = store.create_note("", "keeper").unwrap();
        let drop = store.create_note("", "droppable").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        assert!(store.delete_note("", &drop.file_name).unwrap());
        assert_eq!(store.guard_deletions(), 1, "trashing tallies once");
        assert!(store.flush_backup(None).unwrap());
        assert_eq!(store.guard_deletions(), 0);
        // Destroying the trashed copy is not another departure
        // from the library.
        assert!(
            store
                .delete_permanent_pinned(&drop.file_name, None)
                .unwrap()
        );
        assert_eq!(store.guard_deletions(), 0);
        assert_eq!(store.guard_count_floor(), Some(1));
        let _ = keep;
    }

    #[test]
    fn bulk_empty_skips_replacements() {
        let scratch = Scratch::new("trash-bulk-content-pin");
        let store = Store::for_test(scratch.path());
        let dir = store.trash_dir();
        fs::write(dir.join("changed.md"), "confirmed").unwrap();
        fs::write(dir.join("ordinary.md"), "ordinary").unwrap();
        let pins = vec![
            ("changed.md".to_string(), fnv1a_hex(b"confirmed")),
            ("ordinary.md".to_string(), fnv1a_hex(b"ordinary")),
        ];
        fs::write(dir.join("changed.md"), "replacement").unwrap();
        let err = store.empty_trash_pinned(Some(&pins)).unwrap_err();
        assert_eq!(err.kind, Kind::Conflict);
        assert_eq!(
            fs::read_to_string(dir.join("changed.md")).unwrap(),
            "replacement"
        );
        assert!(!dir.join("ordinary.md").exists());
    }
}
