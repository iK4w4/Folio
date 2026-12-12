//! Export and restore: copies into `Exports/` or Downloads under
//! a free name, never over a different note; the backup copy into
//! Documents; and restoring missing notes from the backup without
//! overwriting anything live, with 1.1.0's exact messages.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::backup::{self, Integrity};
use crate::model::names::{MAX_CONTENT_BYTES, is_safe_bare_md_name, name_identity};
use crate::model::notes::{list_note_names, list_trash_names, read_note_file};
use crate::model::registries::read_text_lossy;
use crate::store::Store;

impl Store {
    fn readable_note_content(&self, folder: &str, file_name: &str) -> Result<(String, String)> {
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        let (path, _) = self
            .locate_in_folder(folder, file_name)
            .or_else(|| self.find_note_path(file_name))
            .ok_or_else(|| Error::new(Kind::NotFound, "Note not found."))?;
        let disk_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file_name)
            .to_string();
        let read = read_note_file(&path);
        if read.load_error.as_deref() == Some("too_large") {
            return Err(Error::new(Kind::TooLarge, "Note is too large to export."));
        }
        if let Some(error) = &read.load_error {
            return Err(Error::new(
                Kind::Io,
                format!("Could not read the note ({error}); export cancelled."),
            ));
        }
        Ok((disk_name, read.content))
    }

    /// Export one note into `Exports/` under a free name; a file
    /// already holding exactly this content is reused.
    pub fn export_note(&self, folder: &str, file_name: &str) -> Result<PathBuf> {
        let _guard = self.lock_registry();
        let (disk_name, content) = self.readable_note_content(folder, file_name)?;
        let dest = Self::export_path_for(&self.exports_dir(), &disk_name, &content);
        atomic::write(&dest, content.as_bytes())?;
        Ok(dest)
    }

    /// Write one note into the Downloads folder under a free name
    /// Folio writes the file itself and says where.
    pub fn download_note(
        &self,
        folder: &str,
        file_name: &str,
        downloads: &Path,
    ) -> Result<PathBuf> {
        let _guard = self.lock_registry();
        let (disk_name, content) = self.readable_note_content(folder, file_name)?;
        if !downloads.exists() {
            fs::create_dir_all(downloads).map_err(|cause| {
                Error::caused(Kind::Io, "cannot create the Downloads folder", cause)
                    .with_path(downloads)
            })?;
        }
        let dest = Self::export_path_for(downloads, &disk_name, &content);
        atomic::write(&dest, content.as_bytes())?;
        Ok(dest)
    }

    /// Export every readable note into `Exports/`.
    pub fn export_all(&self) -> Result<String> {
        // Scan first, then lock for the writes, so a large library
        // does not park every other change behind the scan.
        let notes = self.scan_notes()?;
        let _guard = self.lock_registry();
        let dir = self.exports_dir();
        let mut count = 0usize;
        let mut failures = 0usize;
        for note in &notes {
            if note.load_error.is_some() || note.content.len() > MAX_CONTENT_BYTES {
                failures += 1;
                continue;
            }
            let dest = Self::export_path_for(&dir, &note.file_name, &note.content);
            if atomic::write(&dest, note.content.as_bytes()).is_ok() {
                count += 1;
            } else {
                failures += 1;
            }
        }
        let suffix = if failures > 0 {
            format!(" ({failures} failed)")
        } else {
            String::new()
        };
        Ok(format!(
            "{} note{} exported to {}{}",
            count,
            if count == 1 { "" } else { "s" },
            dir.display(),
            suffix
        ))
    }

    /// Where a backup copy goes: `Documents/Folio/All Notes.txt`
    /// when a Documents folder is given and can be made, else
    /// `Exports/`.
    fn backup_copy_dest(&self, documents: Option<&Path>) -> PathBuf {
        if let Some(documents) = documents {
            let dir = documents.join("Folio");
            if fs::create_dir_all(&dir).is_ok() {
                return dir.join("All Notes.txt");
            }
        }
        self.exports_dir().join("All Notes.txt")
    }

    /// Save a copy of the backup outside the data folder. The
    /// backup is regenerated first when missing; when regeneration
    /// is refused, the previous generation is copied instead.
    pub fn save_backup_copy(&self, documents: Option<&Path>) -> Result<PathBuf> {
        let _backup = self.lock_backup();
        let src = self.backup_path();
        if !src.is_file() {
            let tally_at_scan = self.tally_snapshot();
            let notes = self.scan_notes()?;
            if let Err(cause) = self.rewrite_backup_locked(&notes, tally_at_scan, documents) {
                let previous = self.previous_backup_path();
                if !previous.is_file() {
                    return Err(cause);
                }
                self.log_line(
                    "export_backup: regeneration was refused; exporting the previous backup generation instead",
                );
                // Copied byte for byte: a lossy read would
                // rewrite any byte that is not valid UTF-8.
                let content = fs::read(&previous).unwrap_or_default();
                let dest = self.backup_copy_dest(documents);
                atomic::write(&dest, &content)?;
                return Ok(dest);
            }
        }
        let content = fs::read(&src).unwrap_or_default();
        let dest = self.backup_copy_dest(documents);
        atomic::write(&dest, &content)?;
        Ok(dest)
    }

    /// Restore missing notes from the backup, falling back to the
    /// previous generation when the newest fails its integrity
    /// check or holds no entries. A live note is never
    /// overwritten and a trashed note is never resurrected. The
    /// message is 1.1.0's, word for word.
    pub fn restore_backup(&self) -> Result<String> {
        let _registry = self.lock_registry();
        let _backup = self.lock_backup();
        let main_path = self.backup_path();
        let prev_path = self.previous_backup_path();
        if !main_path.exists() && !prev_path.exists() {
            return Ok("No backup file 'All Notes.txt' found next to the executable.".to_string());
        }
        let main_content = if main_path.exists() {
            read_text_lossy(&main_path).unwrap_or_default()
        } else {
            String::new()
        };
        let prev_content = if prev_path.exists() {
            read_text_lossy(&prev_path).unwrap_or_default()
        } else {
            String::new()
        };
        let mut used_previous_for_corruption = false;
        let mut entries: Vec<backup::BackupEntry> = Vec::new();
        if main_path.exists() && backup::integrity(&main_content) == Integrity::Invalid {
            self.log_line(
                "All Notes.txt failed its integrity check; falling back to All Notes.previous.txt",
            );
            if backup::integrity(&prev_content) != Integrity::Invalid {
                let prev_entries = backup::parse(&prev_content);
                if !prev_entries.is_empty() {
                    entries = prev_entries;
                    used_previous_for_corruption = true;
                }
            }
        } else {
            entries = backup::parse(&main_content);
            if entries.is_empty() {
                let prev_entries = backup::parse(&prev_content);
                if !prev_entries.is_empty() {
                    entries = prev_entries;
                    if main_path.exists() {
                        used_previous_for_corruption = true;
                    }
                }
            }
        }
        if entries.is_empty() && main_content.trim().is_empty() && prev_content.trim().is_empty() {
            return Ok("The backup file 'All Notes.txt' is empty.".to_string());
        }
        let entries_empty = entries.is_empty();
        let mut existing_names = list_note_names(&self.notes_dir());
        let trashed_names = list_trash_names(&self.trash_dir());
        let mut restored_count = 0usize;
        let mut failures = 0usize;
        let mut skipped_trashed = 0usize;
        let mut skipped_oversize = 0usize;
        for entry in entries {
            if !is_safe_bare_md_name(&entry.file_name) {
                continue;
            }
            let key = name_identity(&entry.file_name);
            if existing_names.contains(&key) {
                continue;
            }
            if trashed_names.contains(&key) {
                skipped_trashed += 1;
                continue;
            }
            if entry.content.len() > MAX_CONTENT_BYTES {
                skipped_oversize += 1;
                continue;
            }
            // An invalid folder lands the note in the root rather
            // than skipping it.
            let target_dir = self
                .resolve_folder_dir(&entry.folder)
                .unwrap_or_else(|_| self.notes_dir());
            if !target_dir.exists() {
                let _ = fs::create_dir_all(&target_dir);
            }
            let file_path = target_dir.join(&entry.file_name);
            if atomic::write_with_budget(
                &file_path,
                entry.content.as_bytes(),
                atomic::RENAME_BUDGET_LOCKED_MS,
            )
            .is_ok()
            {
                restored_count += 1;
                self.note_written(&file_path, &entry.content);
                existing_names.insert(key);
            } else {
                failures += 1;
            }
        }
        // Every entry that did not land is tallied as a known
        // departure, so the next backup rewrite passes its guard.
        // The tally is keyed by the backup it came from, so
        // restoring the same backup twice cannot tally twice.
        let not_landed = skipped_trashed + skipped_oversize + failures;
        if restored_count > 0 || not_landed > 0 {
            let signature = crate::model::fnv::fnv1a_hex(
                format!("{main_content}\u{0}{prev_content}").as_bytes(),
            );
            self.tally_restore(&signature, not_landed);
        }
        let message = if used_previous_for_corruption && restored_count > 0 {
            let suffix = if failures > 0 {
                format!(
                    " ({failures} note(s) could not be restored — the destination may be locked or read-only)."
                )
            } else {
                String::new()
            };
            format!(
                "The newest backup failed its integrity check, so the previous backup was used. Successfully restored {restored_count} missing note(s) without overwriting existing files.{suffix}"
            )
        } else if used_previous_for_corruption {
            "The newest backup failed its integrity check, and the previous backup had no missing notes to restore."
                .to_string()
        } else if main_path.exists()
            && backup::integrity(&main_content) == Integrity::Invalid
            && entries_empty
        {
            "The backup file 'All Notes.txt' failed its integrity check, and no usable previous backup was found."
                .to_string()
        } else if restored_count > 0 {
            let suffix = if failures > 0 {
                format!(
                    " ({failures} note(s) could not be restored — the destination may be locked or read-only)."
                )
            } else {
                String::new()
            };
            format!(
                "Successfully restored {restored_count} missing note(s) from All Notes.txt without overwriting existing files.{suffix}"
            )
        } else if failures > 0 {
            format!(
                "{failures} note(s) in the backup could not be restored (the destination may be locked or read-only). No files were overwritten."
            )
        } else {
            "All notes in backup are already present. No missing notes to restore.".to_string()
        };
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::notes::Note;
    use crate::model::scratch::Scratch;
    use crate::model::time::Moment;

    fn make_note(file_name: &str, content: &str) -> Note {
        Note {
            folder: String::new(),
            file_name: file_name.to_string(),
            content: content.to_string(),
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            modified_at: "2026-01-01T00:00:00+00:00".to_string(),
            created: Moment(0),
            modified: Moment(0),
            pinned: false,
            size_bytes: content.len() as u64,
            content_hash: crate::model::fnv::fnv1a_hex(content.as_bytes()),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: None,
        }
    }

    #[test]
    fn export_path_does_not_overwrite_a_different_note() {
        let scratch = Scratch::new("export-collision");
        let store = Store::for_test(scratch.path());
        let dir = store.exports_dir();
        let name = "exportcollide.md";
        let first = Store::export_path_for(&dir, name, "first content");
        fs::write(&first, "first content").unwrap();
        assert_eq!(Store::export_path_for(&dir, name, "first content"), first);
        let second = Store::export_path_for(&dir, name, "second content");
        assert_ne!(second, first);
        assert!(!second.exists());
        assert_eq!(Store::export_path_for(&dir, name, "second content"), second);
    }

    #[test]
    fn backup_round_trip_with_fake_triplet_in_body() {
        let scratch = Scratch::new("backup-fake-triplet");
        let store = Store::for_test(scratch.path());
        let divider = "=".repeat(80);
        let body = format!(
            "before\n{divider}\nFILE: phantom.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\nafter"
        );
        let note = make_note("2026-01-01_00-00-00_round-trip_abc123.md", &body);
        store
            .rewrite_backup(&[note], store.tally_snapshot(), None)
            .unwrap();
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(text.contains("LINES: "), "writer emits the count line");
        let entries = backup::parse(&text);
        assert_eq!(entries.len(), 1, "one real entry, no phantom: {entries:?}");
        assert!(
            entries[0]
                .header
                .contains("FILE: 2026-01-01_00-00-00_round-trip_abc123.md")
        );
        assert_eq!(entries[0].content, body);
    }

    #[test]
    fn backup_rewrite_keeps_exact_format() {
        let scratch = Scratch::new("backup-format");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "format check").unwrap();
        let notes = store.scan_notes().unwrap();
        store
            .rewrite_backup(&notes, store.tally_snapshot(), None)
            .unwrap();
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(text.starts_with("# FOLIO BACKUP - ATOMIC ALL NOTES\n"));
        assert!(text.contains("# Total Notes: 1\n"));
        assert!(text.contains("# Format: Plain Markdown with dividers\n\n"));
        assert!(text.contains(&format!("FILE: {} | FOLDER: Root |", note.file_name)));
        assert!(text.contains(&"=".repeat(80)));
        assert!(text.contains("format check"));
        assert_eq!(backup::integrity(&text), Integrity::Valid);
    }

    #[test]
    fn restore_backup_survives_invalid_utf8() {
        let scratch = Scratch::new("restore-invalid-utf8");
        let store = Store::for_test(scratch.path());
        let divider = "=".repeat(80);
        let name = "lossyrestore.md";
        let mut bytes = format!(
            "{divider}\nFILE: {name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nhello "
        )
        .into_bytes();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(b" world\n");
        fs::write(store.backup_path(), &bytes).unwrap();
        let message = store.restore_backup().unwrap();
        assert!(
            message.contains("Successfully restored 1 missing note(s)"),
            "{message}"
        );
        assert!(store.notes_dir().join(name).is_file());
    }

    #[test]
    fn restore_falls_back_to_previous_when_main_has_zero_entries() {
        let scratch = Scratch::new("restore-previous-zero");
        let store = Store::for_test(scratch.path());
        let name = "prevfallback.md";
        let divider = "=".repeat(80);
        fs::write(store.backup_path(), "not a folio backup at all").unwrap();
        fs::write(
            store.previous_backup_path(),
            format!(
                "{divider}\nFILE: {name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nfrom the previous generation\n"
            ),
        )
        .unwrap();
        let message = store.restore_backup().unwrap();
        assert!(message.contains("restored 1 missing note(s)"), "{message}");
        assert!(store.notes_dir().join(name).is_file());
    }

    #[test]
    fn backup_rewrite_refuses_a_degraded_scan() {
        let scratch = Scratch::new("backup-refuses-degraded");
        let store = Store::for_test(scratch.path());
        let healthy = make_note("2026-01-01_00-00-00_healthy_abc123.md", "healthy body");
        store
            .rewrite_backup(std::slice::from_ref(&healthy), store.tally_snapshot(), None)
            .unwrap();
        let good_bytes = fs::read(store.backup_path()).unwrap();

        let mut degraded = healthy.clone();
        degraded.load_error = Some("unreadable".to_string());
        let err = store
            .rewrite_backup(&[degraded], store.tally_snapshot(), None)
            .unwrap_err();
        assert!(err.message.contains("refused"), "{}", err.message);
        assert_eq!(fs::read(store.backup_path()).unwrap(), good_bytes);

        // An unexplained shrink refuses too.
        let two = vec![
            healthy.clone(),
            make_note("2026-01-01_00-00-00_second_abc123.md", "healthy body"),
        ];
        store
            .rewrite_backup(&two, store.tally_snapshot(), None)
            .unwrap();
        let grown_bytes = fs::read(store.backup_path()).unwrap();
        let err = store
            .rewrite_backup(&[healthy], store.tally_snapshot(), None)
            .unwrap_err();
        assert!(err.message.contains("refused"), "{}", err.message);
        assert_eq!(fs::read(store.backup_path()).unwrap(), grown_bytes);
    }

    #[test]
    fn backup_follows_legitimate_deletions() {
        let scratch = Scratch::new("backup-follows-deletions");
        let store = Store::for_test(scratch.path());
        let _keep = store.create_note("", "keeper body").unwrap();
        let drop = store.create_note("", "droppable body").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let text = fs::read_to_string(store.backup_path()).unwrap();
        let baseline = backup::total_notes(&text).unwrap();
        assert_eq!(baseline, 2);
        assert!(text.contains("droppable body"));

        assert!(store.delete_note("", &drop.file_name).unwrap());
        // The flush follows the deletion instead of refusing.
        assert!(store.flush_backup(None).unwrap());
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert_eq!(backup::total_notes(&text), Some(baseline - 1));
        assert!(!text.contains("droppable body"));
        assert!(text.contains("keeper body"));

        // An unexplained shrink is still refused.
        let err = store
            .rewrite_backup(&[], store.tally_snapshot(), None)
            .unwrap_err();
        assert!(err.message.contains("refused"), "{}", err.message);
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert_eq!(backup::total_notes(&text), Some(baseline - 1));
    }

    #[test]
    fn backup_flush_keeps_deletion_tallied_mid_flush() {
        let scratch = Scratch::new("backup-mid-flush");
        let store = Store::for_test(scratch.path());
        let _keep = store.create_note("", "midflush keeper body").unwrap();
        let drop = store.create_note("", "midflush droppable body").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let baseline =
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()).unwrap();
        assert_eq!(baseline, 2);

        // A flush starts, tally snapshot taken, then the deletion
        // lands. The in-flight scan still holds the dropped note.
        let snapshot = store.tally_snapshot();
        assert!(store.delete_note("", &drop.file_name).unwrap());
        let mut scan = store.scan_notes().unwrap();
        scan.push(drop.clone());
        store.rewrite_backup(&scan, snapshot, None).unwrap();
        assert_eq!(
            store.guard_count_floor(),
            Some(baseline - 1),
            "the mid-flush deletion stays tallied after the write"
        );
        assert!(store.flush_backup(None).unwrap());
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert_eq!(backup::total_notes(&text), Some(baseline - 1));
        assert!(!text.contains("midflush droppable body"));
    }

    #[test]
    fn backup_guard_heals_after_repeated_stable_refusals() {
        let scratch = Scratch::new("backup-guard-heals");
        let store = Store::for_test(scratch.path());
        let a = make_note("heala.md", "heal a body");
        let b = make_note("healb.md", "heal b body");
        store
            .rewrite_backup(&[a.clone(), b.clone()], store.tally_snapshot(), None)
            .unwrap();
        assert_eq!(
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()),
            Some(2)
        );
        assert!(
            store
                .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
                .is_err()
        );
        assert!(
            store
                .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
                .is_err()
        );
        store
            .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
            .unwrap();
        assert_eq!(
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()),
            Some(1),
            "the healed write makes the stable scan the new baseline"
        );

        // A load-error refusal resets the streak.
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err()
        );
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err()
        );
        let mut degraded = a.clone();
        degraded.load_error = Some("unreadable".to_string());
        assert!(
            store
                .rewrite_backup(&[degraded], store.tally_snapshot(), None)
                .is_err()
        );
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err(),
            "the load-error refusal must have reset the streak"
        );
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err()
        );
        store
            .rewrite_backup(&[], store.tally_snapshot(), None)
            .unwrap();
        assert_eq!(
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()),
            Some(0)
        );
    }

    #[test]
    fn backup_trailer_verifies_and_corruption_falls_back() {
        let scratch = Scratch::new("backup-trailer");
        let store = Store::for_test(scratch.path());
        let prev_name = "trailerprev.md";
        store
            .rewrite_backup(
                &[make_note(prev_name, "previous generation body")],
                store.tally_snapshot(),
                None,
            )
            .unwrap();
        fs::rename(store.backup_path(), store.previous_backup_path()).unwrap();
        let prev_text = fs::read_to_string(store.previous_backup_path()).unwrap();
        assert_eq!(backup::integrity(&prev_text), Integrity::Valid);

        let main_name = "trailermain.md";
        store
            .rewrite_backup(
                &[make_note(main_name, "main generation body")],
                store.tally_snapshot(),
                None,
            )
            .unwrap();
        let main_text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(main_text.contains("# Entries-FNV1a: "));
        assert_eq!(backup::integrity(&main_text), Integrity::Valid);

        let corrupted = main_text.replacen("main generation body", "mXin generation body", 1);
        assert_eq!(backup::integrity(&corrupted), Integrity::Invalid);
        fs::write(store.backup_path(), &corrupted).unwrap();

        let message = store.restore_backup().unwrap();
        assert!(message.contains("restored 1 missing note(s)"), "{message}");
        assert!(message.contains("integrity check"), "{message}");
        assert!(store.notes_dir().join(prev_name).is_file());
        assert!(!store.notes_dir().join(main_name).exists());
    }

    #[test]
    fn restore_tallies_every_entry_that_does_not_land() {
        let scratch = Scratch::new("restore-tallies");
        let store = Store::for_test(scratch.path());
        let trashed = store.create_note("", "restore tally trashed body").unwrap();
        assert!(store.delete_note("", &trashed.file_name).unwrap());
        let big_name = "oversize-entry.md";
        let big_body = "x".repeat(MAX_CONTENT_BYTES + 1);
        let divider = "=".repeat(80);
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 2\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{divider}\nFILE: {} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsmall body\n\n{divider}\nFILE: {big_name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\n{big_body}\n",
            trashed.file_name
        );
        fs::write(store.backup_path(), &text).unwrap();
        let tally_before = store.guard_deletions();
        let message = store.restore_backup().unwrap();
        assert!(
            message.contains("already present") || message.contains("no missing"),
            "neither entry may land: {message}"
        );
        assert_eq!(
            store.guard_deletions(),
            tally_before + 2,
            "the trash skip and the oversize skip are both tallied"
        );
    }

    #[test]
    fn export_download_and_backup_copy_land_under_free_names() {
        let scratch = Scratch::new("export-download");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "export me").unwrap();
        let exported = store.export_note("", &note.file_name).unwrap();
        assert_eq!(fs::read_to_string(&exported).unwrap(), "export me");
        // Exporting again reuses the same file.
        assert_eq!(store.export_note("", &note.file_name).unwrap(), exported);
        let downloads = scratch.path().join("Downloads");
        let downloaded = store
            .download_note("", &note.file_name, &downloads)
            .unwrap();
        assert_eq!(downloaded.parent(), Some(downloads.as_path()));
        assert_eq!(fs::read_to_string(&downloaded).unwrap(), "export me");
        let message = store.export_all().unwrap();
        assert!(message.starts_with("1 note exported to "), "{message}");
        // The backup copy regenerates a missing backup.
        let documents = scratch.path().join("Documents");
        let copy = store.save_backup_copy(Some(&documents)).unwrap();
        assert_eq!(copy, documents.join("Folio").join("All Notes.txt"));
        assert!(fs::read_to_string(&copy).unwrap().contains("export me"));
        assert!(store.backup_path().is_file());
    }

    #[test]
    fn a_corrupt_backup_with_no_previous_says_so() {
        let scratch = Scratch::new("restore-corrupt-only");
        let store = Store::for_test(scratch.path());
        // No backup at all.
        assert_eq!(
            store.restore_backup().unwrap(),
            "No backup file 'All Notes.txt' found next to the executable."
        );
        // A corrupt backup and no usable previous generation.
        let note = make_note("only.md", "only body");
        store
            .rewrite_backup(&[note], store.tally_snapshot(), None)
            .unwrap();
        let text = fs::read_to_string(store.backup_path()).unwrap();
        fs::write(
            store.backup_path(),
            text.replacen("only body", "0nly body", 1),
        )
        .unwrap();
        let _ = fs::remove_file(store.previous_backup_path());
        assert_eq!(
            store.restore_backup().unwrap(),
            "The backup file 'All Notes.txt' failed its integrity check, and no usable previous backup was found."
        );
    }

    #[test]
    fn restoring_the_same_backup_twice_tallies_once() {
        let scratch = Scratch::new("restore-twice-tally");
        let store = Store::for_test(scratch.path());
        let trashed = store.create_note("", "tally trashed body").unwrap();
        assert!(store.delete_note("", &trashed.file_name).unwrap());
        let divider = "=".repeat(80);
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{divider}\nFILE: {} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsmall body\n\n",
            trashed.file_name
        );
        fs::write(store.backup_path(), &text).unwrap();
        let before = store.guard_deletions();
        let _ = store.restore_backup().unwrap();
        let after_first = store.guard_deletions();
        let _ = store.restore_backup().unwrap();
        assert_eq!(after_first, before + 1);
        assert_eq!(
            store.guard_deletions(),
            after_first,
            "the same backup must not tally its skipped entry twice"
        );
    }
}
