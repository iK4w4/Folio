//! Note operations: scan, create, save, read, duplicate, move,
//! pin and repair. Saving only ever updates an existing note; a
//! missing file is refused, never recreated, so a late autosave
//! cannot resurrect a deleted note.

use std::fs;
use std::io::Read;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::fnv::fnv1a_hex;
use crate::model::names::{
    MAX_CONTENT_BYTES, created_moment_from_name, generated_name, is_safe_bare_md_name, md_stem,
    name_identity, sanitize_bare_md_name, stem_fitting,
};
use crate::model::notes::{
    Note, NoteMeta, collect_note_metas, collect_notes, moment_of, name_taken_in_dir,
    note_from_path, read_note_file,
};
use crate::model::registries;
use crate::model::time::Moment;
use crate::store::Store;

/// What a landed save reports back: the new baseline for the next
/// conflict check, and the note's stamps.
#[derive(Debug, Clone)]
pub struct SaveOutcome {
    pub content_hash: String,
    pub modified_at: String,
    pub modified: Moment,
    pub size_bytes: u64,
    /// The previous version could not be kept in History, in
    /// plain words, when that happened. The save itself landed.
    pub revision_warning: Option<String>,
}

/// Whether the file at `path` still holds exactly what `read`
/// saw: same decoded text, same size, same transcode state, and
/// still readable. The save's last check before publishing, so
/// an outside change in the read-to-write gap is a conflict,
/// never a silent overwrite.
fn unchanged_since_read(path: &Path, read: &crate::model::notes::NoteRead) -> bool {
    let now = read_note_file(path);
    now.load_error.is_none()
        && now.size_bytes == read.size_bytes
        && now.needs_transcode == read.needs_transcode
        && fnv1a_hex(now.content.as_bytes()) == fnv1a_hex(read.content.as_bytes())
        && now.content == read.content
}

/// Whether two reads saw the same version: same decoded text,
/// same size, same transcode state, both readable.
fn note_reads_match(a: &crate::model::notes::NoteRead, b: &crate::model::notes::NoteRead) -> bool {
    a.load_error.is_none()
        && a.size_bytes == b.size_bytes
        && a.needs_transcode == b.needs_transcode
        && fnv1a_hex(a.content.as_bytes()) == fnv1a_hex(b.content.as_bytes())
        && a.content == b.content
}

/// Decoded equality is not byte equality for a lossy read: two
/// different invalid-UTF-8 versions can decode identically. A
/// noncanonical version matches only when its raw bytes do; an
/// unavailable comparison fails closed.
fn noncanonical_raw_bytes_match(
    path: &Path,
    read: &crate::model::notes::NoteRead,
    original: Option<&[u8]>,
) -> bool {
    if !read.needs_transcode {
        return true;
    }
    match original {
        Some(expected) => fs::read(path).is_ok_and(|raw| raw.as_slice() == expected),
        None => false,
    }
}

fn append_revision_warning(slot: &mut Option<String>, warning: Option<String>) {
    if let Some(warning) = warning {
        *slot = Some(match slot.take() {
            Some(previous) => format!("{previous} {warning}"),
            None => warning,
        });
    }
}

impl Store {
    /// Preserve a version that reached the note after the final
    /// conflict check but was present when publish rotated the
    /// old file aside. The rotation file is non-temporary and is
    /// kept if preservation fails, so its bytes are never swept
    /// away. Returns the warning to surface, if any.
    fn preserve_publish_divergence(&self, disk_name: &str, rotated: &Path) -> Option<String> {
        let outside = read_note_file(rotated);
        let warning = if outside.load_error.is_none() && !outside.needs_transcode {
            // Only canonical UTF-8 is preserved as decoded text; a
            // lossy read's replacement characters are irreversible,
            // so its original bytes are kept below instead.
            self.snapshot_revision(disk_name, &outside.content, true)
        } else {
            // Bounded: metadata first, hard cap on the read itself,
            // so a huge outside version is never loaded whole.
            let raw = fs::metadata(rotated).and_then(|meta| {
                if meta.len() > MAX_CONTENT_BYTES as u64 {
                    return Ok(None);
                }
                let mut raw = Vec::new();
                fs::File::open(rotated)?
                    .take(MAX_CONTENT_BYTES as u64 + 1)
                    .read_to_end(&mut raw)?;
                Ok(Some(raw))
            });
            match raw {
                Ok(Some(raw)) if raw.len() <= MAX_CONTENT_BYTES => {
                    self.snapshot_raw_bytes(disk_name, &raw)
                }
                Ok(_) => Some(format!(
                    "A version which changed during saving was too large to keep in History; its bytes remain at {}.",
                    rotated.display()
                )),
                Err(cause) => Some(format!(
                    "A version which changed during saving could not be read for History ({cause}); its bytes remain at {}.",
                    rotated.display()
                )),
            }
        };
        if warning.is_none() {
            let _ = fs::remove_file(rotated);
        }
        warning
    }

    /// Copy a shared, name-keyed history without taking it away
    /// from a note that keeps the old name. Existing destination
    /// revisions win; the source remains for the other copy.
    /// Used when a same-name collision suffixes the incoming
    /// note: renaming the directory would strip the note that
    /// stays under the old name of all its revisions.
    pub(crate) fn copy_shared_history_dir(&self, old_name: &str, new_name: &str) {
        if old_name == new_name {
            return;
        }
        let source = self.history_dir().join(old_name);
        let dest = self.history_dir().join(new_name);
        if crate::model::notes::is_symlink_path(&source)
            || crate::model::notes::is_symlink_path(&dest)
        {
            return;
        }
        let Ok(entries) = fs::read_dir(&source) else {
            return;
        };
        if let Err(cause) = fs::create_dir_all(&dest) {
            self.log_line(&format!("could not copy history for {old_name}: {cause}"));
            return;
        }
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let from = entry.path();
            let to = dest.join(entry.file_name());
            if to.symlink_metadata().is_ok() {
                continue;
            }
            if let Err(cause) = atomic::copy_atomic(&from, &to, atomic::RENAME_BUDGET_LOCKED_MS) {
                self.log_line(&format!(
                    "could not copy a history revision for {old_name}: {}",
                    cause.message
                ));
            }
        }
    }

    /// The whole library, full bodies, newest created first.
    pub fn scan_notes(&self) -> Result<Vec<Note>> {
        self.check_top_dirs()?;
        let pins = registries::read_pins(&self.pins_path());
        collect_notes(&self.notes_dir(), &pins)
    }

    /// Every note's listing facts without reading bodies: the
    /// cheap scan for a large library.
    pub fn scan_notes_metadata(&self) -> Result<Vec<NoteMeta>> {
        self.check_top_dirs()?;
        let pins = registries::read_pins(&self.pins_path());
        collect_note_metas(&self.notes_dir(), &pins)
    }

    /// Create a note with a generated name in a folder (empty for
    /// the root). Never overwrites an existing note.
    pub fn create_note(&self, folder: &str, content: &str) -> Result<Note> {
        if content.len() > MAX_CONTENT_BYTES {
            return Err(Error::new(Kind::TooLarge, "Note is too large to save."));
        }
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        let target_dir = self.resolve_folder_dir(folder)?;
        let canonical_folder = self.folder_label_of_dir(&target_dir);
        if !target_dir.exists() {
            fs::create_dir_all(&target_dir).map_err(|cause| {
                Error::caused(Kind::Io, "cannot create the folder", cause).with_path(&target_dir)
            })?;
        }
        // No-replace publish, retried under a fresh generated
        // name: a file planted at the chosen name between the
        // uniqueness check and the write wins and is never
        // overwritten, and the new note simply lands beside it.
        let mut attempt = 0;
        let (file_name, file_path) = loop {
            let file_name = self.unique_bare_name(&generated_name(content, Moment::now()));
            let file_path = target_dir.join(&file_name);
            match atomic::write_new_with_budget(
                &file_path,
                content.as_bytes(),
                atomic::RENAME_BUDGET_LOCKED_MS,
            ) {
                Ok(()) => break (file_name, file_path),
                Err(error) if error.kind == Kind::NameExists && attempt < 16 => {
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        };
        self.note_written(&file_path, content);
        // The creation time is the one in the generated name, so
        // this note already agrees with what a scan reports.
        let created = created_moment_from_name(&file_name).unwrap_or_else(Moment::now);
        let note = Note {
            folder: canonical_folder,
            size_bytes: content.len() as u64,
            content_hash: fnv1a_hex(content.as_bytes()),
            file_name,
            content: content.to_string(),
            created_at: created.rfc3339(),
            modified_at: created.rfc3339(),
            created,
            modified: created,
            pinned: false,
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: None,
        };
        self.mark_changed();
        Ok(note)
    }

    /// Save an existing note. When `base_hash` is given and the
    /// file no longer holds that content, the save is refused as a
    /// conflict unless `force` is set. The previous text is kept
    /// as a revision, a legacy-format original is kept byte for
    /// byte, and the note's parked draft is cleared only when
    /// this save's text is the newest thing parked for the note
    /// (a draft parked newer, from another window, survives).
    pub fn save_note(
        &self,
        folder: &str,
        file_name: &str,
        content: &str,
        base_hash: Option<&str>,
        force: bool,
    ) -> Result<SaveOutcome> {
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        if content.len() > MAX_CONTENT_BYTES {
            return Err(Error::new(Kind::TooLarge, "Note is too large to save."));
        }
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        let (path, folder_label) = self
            .locate_in_folder(folder, file_name)
            .ok_or_else(|| Error::new(Kind::NotFound, "Note not found on disk."))?;
        // The name on disk may differ in case or normalisation.
        let disk_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file_name)
            .to_string();
        let current = read_note_file(&path);
        if let Some(error) = &current.load_error {
            if error == "too_large" {
                return Err(Error::new(
                    Kind::TooLarge,
                    "This note is too large to save.",
                ));
            }
            return Err(Error::new(
                Kind::Io,
                format!("Could not read the current note ({error}); save cancelled."),
            ));
        }
        let mut revision_warning = None;
        let mut legacy_raw_bytes = None;
        if current.needs_transcode {
            // The decoded text is not a byte-for-byte backup of
            // a legacy original. Never transcode over that
            // original when its preservation read failed: leaving
            // the file untouched lets the user retry or recover
            // it manually.
            let raw_bytes = fs::read(&path).map_err(|cause| {
                Error::caused(
                    Kind::Io,
                    "Could not read the original bytes to preserve this legacy note; save cancelled.",
                    cause,
                )
                .with_path(&path)
            })?;
            // Preservation is a prerequisite, not a warning: if the
            // original bytes could not be kept, publishing would
            // destroy them. Abort with the file untouched.
            if let Some(warning) = self.snapshot_raw_bytes(&disk_name, &raw_bytes) {
                return Err(Error::new(
                    Kind::Io,
                    format!("Could not preserve the original bytes; save cancelled: {warning}"),
                ));
            }
            legacy_raw_bytes = Some(raw_bytes);
        }
        if !force
            && let Some(expected) = base_hash
            && fnv1a_hex(current.content.as_bytes()) != expected
        {
            return Err(Error::new(
                Kind::Conflict,
                "This note changed on disk since it was loaded.",
            ));
        }
        if current.content != content {
            // Force past the merge window when there is no
            // history yet, or when the text being overwritten is
            // not the text the editor loaded (an outside change):
            // that version exists nowhere else.
            let outside_change =
                base_hash.is_some_and(|expected| fnv1a_hex(current.content.as_bytes()) != expected);
            let force_snapshot = !self.history_has_entries(&disk_name) || outside_change;
            if let Some(warning) =
                self.snapshot_revision(&disk_name, &current.content, force_snapshot)
            {
                if outside_change {
                    // The text on disk is not the text the editor
                    // loaded and exists nowhere else: keeping it
                    // is a prerequisite, not a warning, exactly
                    // like the legacy-bytes path above. Abort
                    // with the outside version untouched.
                    return Err(Error::new(
                        Kind::Io,
                        format!(
                            "Could not preserve the version changed on disk; save cancelled: {warning}"
                        ),
                    ));
                }
                revision_warning = Some(warning);
            }
        }
        // Stage first, then look again before publishing: an
        // outside edit that landed while the revision snapshot
        // was being written (or in any gap since the read above)
        // must not be silently overwritten by this save, force
        // included — the force was given against the version
        // read above, not against one nobody has seen. The
        // staged temp is dropped, the outside text stays, and
        // the save reports the conflict it is.
        let staged = atomic::stage(&path, content.as_bytes(), atomic::RENAME_BUDGET_LOCKED_MS)?;
        if !unchanged_since_read(&path, &current)
            || !noncanonical_raw_bytes_match(&path, &current, legacy_raw_bytes.as_deref())
        {
            return Err(Error::new(
                Kind::Conflict,
                "This note changed on disk since it was loaded.",
            ));
        }
        // Publish rotating the file actually at the destination
        // aside, rather than assuming it is still `current`: an
        // outside edit landing after the check above is retained
        // in the rotation copy and put into History instead of
        // disappearing in the replace. The rotation name is
        // non-temporary, so a crash before preservation leaves
        // the bytes on disk, never swept.
        let rotated = path.with_file_name(format!(
            ".folio-publish-{}-{}",
            std::process::id(),
            atomic::random_u64()
        ));
        staged.commit_rotating(&rotated)?;
        let published_previous = read_note_file(&rotated);
        if note_reads_match(&published_previous, &current)
            && noncanonical_raw_bytes_match(&rotated, &current, legacy_raw_bytes.as_deref())
        {
            let _ = fs::remove_file(&rotated);
        } else if rotated.symlink_metadata().is_ok() {
            self.log_line(
                "a note changed while its save was publishing; the outside version was preserved",
            );
            let warning = self.preserve_publish_divergence(&disk_name, &rotated);
            append_revision_warning(&mut revision_warning, warning);
        }
        self.note_written(&path, content);
        // The draft clear is guarded by the draft bodies
        // themselves, never by the registry hash: a draft parked
        // newer than this save (another window typed after this
        // one started) is the only copy of text this window never
        // saw, and must survive the clear. The registry cannot
        // vouch for the body — it may be empty or corrupt while a
        // body sits on disk, its hash may be stale when a crash
        // landed between the body and registry writes, and an
        // empty hash vouches for nothing. So every body the clear
        // would delete must hash to exactly the saved text, the
        // same fallback `clear_draft` uses; a missing body holds
        // no text to lose, and an unreadable one is kept. The
        // legacy body is shared by every folder's copy of the
        // name and survives the clear while another copy's record
        // remains, so it only needs the guard when the clear
        // would actually delete it.
        let saved_hash = fnv1a_hex(content.as_bytes());
        let body_clearable = |body: &Path| {
            if body.symlink_metadata().is_err() {
                return true;
            }
            let read = read_note_file(body);
            read.load_error.is_none() && fnv1a_hex(read.content.as_bytes()) == saved_hash
        };
        let legacy_kept = registries::read_drafts(&self.drafts_registry_path())
            .iter()
            .any(|m| m.file_name == disk_name && m.folder != folder_label);
        let clearable = body_clearable(&self.draft_body_path(&folder_label, &disk_name))
            && (legacy_kept || body_clearable(&self.legacy_draft_body_path(&disk_name)));
        if clearable {
            self.clear_draft_entry(&folder_label, &disk_name);
        } else {
            self.log_line("a draft parked after this save was kept instead of cleared");
        }
        self.mark_changed();
        let modified = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .map(moment_of)
            .unwrap_or_else(|_| Moment::now());
        Ok(SaveOutcome {
            content_hash: saved_hash,
            modified_at: modified.rfc3339(),
            modified,
            size_bytes: content.len() as u64,
            revision_warning,
        })
    }

    /// Read one note in full.
    pub fn read_note(&self, folder: &str, file_name: &str) -> Result<Note> {
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        let (path, folder_label) = self
            .locate_in_folder(folder, file_name)
            .ok_or_else(|| Error::new(Kind::NotFound, "Note not found."))?;
        let disk_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file_name)
            .to_string();
        let pins = registries::read_pins(&self.pins_path());
        let metadata = fs::metadata(&path).ok();
        Ok(note_from_path(
            &path,
            &disk_name,
            folder_label,
            metadata,
            &pins,
        ))
    }

    /// Duplicate a note into the same folder under a fresh
    /// generated name, with the same content.
    pub fn duplicate_note(&self, folder: &str, file_name: &str) -> Result<Note> {
        let source = self.read_note(folder, file_name)?;
        if source.load_error.as_deref() == Some("too_large") {
            return Err(Error::new(
                Kind::TooLarge,
                "Note is too large to duplicate.",
            ));
        }
        if let Some(error) = &source.load_error {
            return Err(Error::new(
                Kind::Io,
                format!("Could not read the note ({error}); duplicate cancelled."),
            ));
        }
        self.create_note(&source.folder, &source.content)
    }

    /// Move notes to a folder. A same-name note already there
    /// keeps its file; the incoming note becomes `<stem>_moved.md`,
    /// then `_moved_N.md`, and its pin, draft and history follow.
    /// Returns false when nothing matched.
    pub fn move_notes(&self, notes: &[(String, String)], dest: &str) -> Result<bool> {
        if notes.len() > 500 {
            return Err(Error::internal("Too many notes in one batch."));
        }
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        let dest_dir = self.resolve_folder_dir(dest)?;
        if !dest_dir.exists() {
            fs::create_dir_all(&dest_dir).map_err(|cause| {
                Error::caused(Kind::Io, "cannot create the folder", cause).with_path(&dest_dir)
            })?;
        }
        let dest_label = self.folder_label_of_dir(&dest_dir);
        let mut failures = 0usize;
        let mut matched = 0usize;
        let mut moved_any = false;
        for (folder, name) in notes {
            if !is_safe_bare_md_name(name) {
                continue;
            }
            // Only the named copy: falling back to a same-named
            // note in another folder moves the wrong note when
            // the row the user acted on is stale.
            let located = self.locate_in_folder(folder, name);
            let Some((old_path, old_folder)) = located else {
                continue;
            };
            matched += 1;
            let disk_name = old_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(name)
                .to_string();
            let new_path = dest_dir.join(&disk_name);
            if old_path == new_path {
                continue;
            }
            if new_path.exists()
                && let (Ok(a), Ok(b)) = (old_path.canonicalize(), new_path.canonicalize())
                && a == b
            {
                continue;
            }
            if name_taken_in_dir(&dest_dir, &disk_name) {
                let stem = md_stem(&disk_name);
                let mut suffix = "_moved.md".to_string();
                let mut candidate_name = format!("{}{suffix}", stem_fitting(stem, &suffix));
                let mut candidate = dest_dir.join(&candidate_name);
                let mut n = 0u32;
                while name_taken_in_dir(&dest_dir, &candidate_name) {
                    n += 1;
                    suffix = format!("_moved_{n}.md");
                    candidate_name = format!("{}{suffix}", stem_fitting(stem, &suffix));
                    candidate = dest_dir.join(&candidate_name);
                }
                if atomic::rename_new_with_retry_locked(&old_path, &candidate).is_err() {
                    failures += 1;
                } else {
                    moved_any = true;
                    self.transfer_pin(&old_folder, &disk_name, &dest_label, &candidate_name);
                    self.retag_draft(&old_folder, &disk_name, &dest_label, &candidate_name);
                    // The destination copy keeps disk_name and
                    // its revisions; give the incoming copy its
                    // own copy of the shared history instead of
                    // taking the directory away.
                    self.copy_shared_history_dir(&disk_name, &candidate_name);
                    self.note_removed(&old_path);
                    self.note_written(&candidate, &read_note_file(&candidate).content);
                }
            } else if atomic::rename_new_with_retry_locked(&old_path, &new_path).is_err() {
                failures += 1;
            } else {
                moved_any = true;
                self.transfer_pin(&old_folder, &disk_name, &dest_label, &disk_name);
                self.retag_draft(&old_folder, &disk_name, &dest_label, &disk_name);
                self.note_removed(&old_path);
                self.note_written(&new_path, &read_note_file(&new_path).content);
            }
        }
        if moved_any {
            self.mark_changed();
        }
        if failures > 0 {
            return Err(Error::new(
                Kind::Partial,
                format!(
                    "{failures} note(s) could not be moved (the destination may be locked or read-only)."
                ),
            ));
        }
        Ok(matched > 0)
    }

    /// Pin or unpin one note. Unpinning also drops a legacy bare
    /// entry, which would otherwise keep every copy pinned.
    pub fn toggle_pin(&self, folder: &str, file_name: &str, pinned: bool) -> Result<bool> {
        self.check_top_dirs()?;
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        if folder.eq_ignore_ascii_case("root")
            || (!folder.is_empty()
                && crate::model::names::clean_folder_name(folder).as_deref() != Some(folder))
        {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        let _guard = self.lock_registry();
        // The pin is keyed by the copy that is actually there, in
        // the folder named: a name that lives only in another
        // folder (or in Trash under another folder) is not this
        // note, and pinning it would pin nothing the scan shows.
        let (pin_folder, pin_name) = match self.locate_in_folder(folder, file_name) {
            Some((path, label)) => (
                label,
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(file_name)
                    .to_string(),
            ),
            None if self
                .read_trash_entries()
                .iter()
                .any(|e| e.file_name == file_name && e.folder == folder)
                && self.trash_dir().join(file_name).is_file() =>
            {
                (folder.to_string(), file_name.to_string())
            }
            None => return Err(Error::new(Kind::NotFound, "Note not found.")),
        };
        let mut pins = registries::read_pins(&self.pins_path());
        if pinned {
            pins.insert(registries::pin_key(&pin_folder, &pin_name));
        } else {
            pins.remove(&registries::pin_key(&pin_folder, &pin_name));
            pins.remove(&pin_name);
            pins.remove(file_name);
        }
        registries::write_pins(&self.pins_path(), &pins)?;
        Ok(true)
    }

    /// The copy of `file_name` inside a hand-placed `Notes/Root`
    /// folder, if there is one. Links are never followed.
    fn root_dir_copy(&self, file_name: &str) -> Option<std::path::PathBuf> {
        let notes_dir = self.notes_dir();
        let entries = fs::read_dir(&notes_dir).ok()?;
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("root"))
                && entry.path().is_dir()
                && !crate::model::notes::is_symlink_path(&entry.path())
            {
                let candidate = entry.path().join(file_name);
                if crate::model::paths::verbatim(&candidate).is_file()
                    && !crate::model::notes::is_symlink_path(&candidate)
                {
                    return Some(candidate);
                }
            }
        }
        None
    }

    /// Rename a note whose name is unsafe or duplicated to a
    /// sanitised, unique name in the same folder. Its pin, draft
    /// and history follow.
    pub fn repair_name(&self, folder: &str, file_name: &str) -> Result<Note> {
        if file_name.is_empty()
            || file_name.contains('/')
            || file_name.contains('\\')
            || file_name == "."
            || file_name == ".."
            || !crate::model::notes::has_md_extension(Path::new(file_name))
        {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        // An unsafe folder cannot be resolved as a label; the
        // note is found by its exact disk path and repaired into
        // the root under a safe name, so it becomes saveable.
        let (dir, path, folder_label) = match self.resolve_folder_dir(folder) {
            Ok(dir) => {
                let path = dir.join(file_name);
                let label = self.folder_label_of_dir(&dir);
                // A root note may live in a hand-placed Notes/Root
                // folder, scanned with the root label. Repair must
                // find that file: resolving the label alone looked
                // in Notes/ itself and reported NotFound, and when
                // a root copy also exists the Root copy is the
                // flagged duplicate, so it is the one repaired
                // (into the real root, under a unique name).
                if folder.trim().is_empty() {
                    let root_copy = self.root_dir_copy(file_name);
                    if let Some(actual) = root_copy {
                        (self.notes_dir(), actual, String::new())
                    } else {
                        (dir, path, label)
                    }
                } else {
                    (dir, path, label)
                }
            }
            Err(_) => {
                let path = self
                    .note_disk_path(folder, file_name)
                    .ok_or_else(|| Error::new(Kind::NotFound, "Note not found."))?;
                (self.notes_dir(), path, String::new())
            }
        };
        if !crate::model::paths::verbatim(&path).is_file()
            || crate::model::notes::is_symlink_path(&path)
        {
            return Err(Error::new(Kind::NotFound, "Note not found."));
        }
        let pins = registries::read_pins(&self.pins_path());
        // Already safe and the copy a bare-name lookup resolves to:
        // nothing to repair. A safe duplicate still repairs.
        let identity_twin = fs::read_dir(&dir).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                entry.path() != path
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| name_identity(n) == name_identity(file_name))
            })
        });
        if is_safe_bare_md_name(file_name)
            && crate::model::notes::is_safe_folder_label(folder)
            && !identity_twin
            && let Some((found, _)) = self.find_note_path(file_name)
            && found == path
        {
            let metadata = fs::metadata(&path).ok();
            return Ok(note_from_path(
                &path,
                file_name,
                folder_label,
                metadata,
                &pins,
            ));
        }
        let target_name = self.unique_bare_name(&sanitize_bare_md_name(file_name));
        let dest = dir.join(&target_name);
        atomic::rename_new_with_retry_locked(&path, &dest).map_err(|cause| {
            if atomic::is_already_exists(&cause) {
                Error::new(Kind::NameExists, "A note with that name already exists.")
                    .with_path(&dest)
            } else {
                Error::caused(Kind::Io, "cannot rename the note", cause).with_path(&path)
            }
        })?;
        self.transfer_pin(folder, file_name, &folder_label, &target_name);
        self.transfer_pin(&folder_label, file_name, &folder_label, &target_name);
        self.retag_draft(folder, file_name, &folder_label, &target_name);
        self.retag_draft(&folder_label, file_name, &folder_label, &target_name);
        // Another copy may still carry the old name (the
        // duplicate being repaired away from): it keeps the
        // shared history, and the repaired note gets a copy.
        if self.find_note_path(file_name).is_some() {
            self.copy_shared_history_dir(file_name, &target_name);
        } else {
            self.rename_history_dir(file_name, &target_name);
        }
        self.note_removed(&path);
        self.note_written(&dest, &read_note_file(&dest).content);
        self.mark_changed();
        let metadata = fs::metadata(&dest).ok();
        // The pin moved with the name; read it back so the
        // returned note does not report itself unpinned.
        let pins = registries::read_pins(&self.pins_path());
        Ok(note_from_path(
            &dest,
            &target_name,
            folder_label,
            metadata,
            &pins,
        ))
    }

    #[cfg(test)]
    pub(crate) fn export_path_for(dir: &Path, file_name: &str, content: &str) -> PathBuf {
        // A name is free only when nothing sits there; a file is
        // reused only when it is readable and holds exactly this
        // content — an unreadable or oversized file reads as
        // empty, and must never be reused for an empty note.
        let reusable = |candidate: &Path| {
            let read = read_note_file(candidate);
            read.load_error.is_none() && read.content == content
        };
        let candidate = dir.join(file_name);
        if candidate.symlink_metadata().is_err() {
            return candidate;
        }
        if reusable(&candidate) {
            return candidate;
        }
        let stem = md_stem(file_name);
        let mut n = 1u32;
        loop {
            let candidate = dir.join(format!("{stem}_{n}.md"));
            if candidate.symlink_metadata().is_err() {
                return candidate;
            }
            if reusable(&candidate) {
                return candidate;
            }
            if n == u32::MAX {
                return dir.join(format!("{stem}_{n}_{}.md", atomic::random_u64()));
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn an_outside_change_in_the_read_to_write_gap_is_caught() {
        let scratch = Scratch::new("save-gap-change");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "original text").unwrap();
        let path = store.notes_dir().join(&note.file_name);
        let read = read_note_file(&path);
        assert!(unchanged_since_read(&path, &read), "untouched file matches");
        // The outside edit the re-check exists for.
        fs::write(&path, "outside edit, longer").unwrap();
        assert!(
            !unchanged_since_read(&path, &read),
            "a changed file no longer matches the read"
        );
        // Same length, different text: size alone must not pass.
        let read = read_note_file(&path);
        fs::write(&path, "outside edit, longee").unwrap();
        assert!(!unchanged_since_read(&path, &read));
        // Gone entirely: never a match, so a save cannot
        // resurrect it through the publish.
        let read = read_note_file(&path);
        fs::remove_file(&path).unwrap();
        assert!(!unchanged_since_read(&path, &read));
    }

    #[test]
    fn save_note_round_trips_and_rejects_missing_note() {
        let scratch = Scratch::new("save-round-trip");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "hello world").unwrap();
        store
            .save_note("", &note.file_name, "hello world EDITED", None, false)
            .unwrap();
        let notes = store.scan_notes().unwrap();
        let back = notes
            .iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap();
        assert_eq!(back.content, "hello world EDITED");

        // A missing file must be refused, never recreated: writing
        // it would resurrect a note a late autosave raced with a
        // delete.
        let ghost = "ghost-note.md";
        assert!(
            store
                .save_note("", ghost, "ghost content", None, false)
                .is_err()
        );
        assert!(!store.notes_dir().join(ghost).is_file());
    }

    #[test]
    fn a_version_diverging_at_publish_is_kept_in_history() {
        let scratch = Scratch::new("save-publish-divergence");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "editor base").unwrap();
        let rotated = store.notes_dir().join(".folio-publish-test-divergence");
        fs::write(&rotated, "outside version at publish").unwrap();

        assert_eq!(
            store.preserve_publish_divergence(&note.file_name, &rotated),
            None
        );
        assert!(
            store.history_has_entries(&note.file_name),
            "the outside text must become a revision"
        );
        assert!(
            store.revisions("", &note.file_name).iter().any(|revision| {
                store
                    .read_revision("", &note.file_name, &revision.id)
                    .unwrap()
                    == "outside version at publish"
            }),
            "the preserved revision holds the outside text"
        );
        assert!(
            !rotated.exists(),
            "the rotation copy is removed only after preservation"
        );
    }

    #[test]
    fn save_note_rejects_oversized_content() {
        let scratch = Scratch::new("save-oversized");
        let store = Store::for_test(scratch.path());
        let big = "x".repeat(MAX_CONTENT_BYTES + 1);
        assert!(
            store.save_note("", "big.md", &big, None, false).is_err(),
            "oversized content must be rejected"
        );
        assert!(store.create_note("", &big).is_err());
    }

    #[test]
    fn read_note_content_keeps_invalid_utf8_lossy() {
        // A .md file with invalid bytes must not read as empty: the
        // note would show blank and a save would destroy the
        // original. The readable text survives.
        let scratch = Scratch::new("read-lossy");
        let store = Store::for_test(scratch.path());
        let path = store.notes_dir().join("badutf8.md");
        let mut bytes = b"hello ".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE, 0x80]);
        bytes.extend_from_slice(b" world");
        fs::write(&path, &bytes).unwrap();
        let content = read_note_file(&path).content;
        assert!(content.starts_with("hello "), "{content:?}");
        assert!(content.ends_with(" world"), "{content:?}");
        assert!(!content.is_empty());
        // And through the scan, flagged for the older format.
        let notes = store.scan_notes().unwrap();
        let note = notes.iter().find(|n| n.file_name == "badutf8.md").unwrap();
        assert!(note.content.starts_with("hello "));
        assert!(note.needs_transcode);
    }

    #[test]
    fn save_note_round_trips_a_dotted_file_name() {
        let scratch = Scratch::new("save-dotted");
        let store = Store::for_test(scratch.path());
        let file_name = "dotted..name.md";
        assert!(is_safe_bare_md_name(file_name));
        let path = store.notes_dir().join(file_name);
        fs::write(&path, "first").unwrap();
        store
            .save_note("", file_name, "second", None, false)
            .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
    }

    #[test]
    fn created_at_is_taken_from_the_file_name_and_survives_a_save() {
        let scratch = Scratch::new("created-stable");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "stable creation time").unwrap();
        let before = store
            .scan_notes()
            .unwrap()
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap()
            .created_at;
        store
            .save_note("", &note.file_name, "edited", None, false)
            .unwrap();
        let after = store
            .scan_notes()
            .unwrap()
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap()
            .created_at;
        assert_eq!(before, after, "created_at must not change when edited");
        assert!(!before.is_empty());
    }

    #[test]
    fn create_note_created_at_matches_get_notes() {
        let scratch = Scratch::new("created-matches");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "created at agrees").unwrap();
        let listed = store
            .scan_notes()
            .unwrap()
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap();
        assert_eq!(note.created_at, listed.created_at);
    }

    #[test]
    fn collect_notes_flags_folder_copy_of_duplicate_name() {
        let scratch = Scratch::new("collect-duplicate");
        let store = Store::for_test(scratch.path());
        let folder = "dupfolder";
        let bare = "dupnote.md";
        fs::create_dir_all(store.notes_dir().join(folder)).unwrap();
        fs::write(store.notes_dir().join(bare), "root copy").unwrap();
        fs::write(store.notes_dir().join(folder).join(bare), "folder copy").unwrap();
        let notes = store.scan_notes().unwrap();
        let root = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder.is_empty())
            .unwrap();
        assert!(root.name_valid, "root copy stays canonical");
        assert!(root.load_error.is_none(), "{:?}", root.load_error);
        let copy = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder == folder)
            .unwrap();
        assert!(!copy.name_valid, "folder copy is flagged");
        assert_eq!(copy.load_error.as_deref(), Some("duplicate_name"));
    }

    #[test]
    fn find_note_path_labels_a_root_directory_as_root() {
        let scratch = Scratch::new("find-root-label");
        let store = Store::for_test(scratch.path());
        let dir = store.notes_dir().join("Root");
        fs::create_dir_all(&dir).unwrap();
        let name = "rootlabel.md";
        fs::write(dir.join(name), "in the Root dir").unwrap();
        let (path, folder) = store.find_note_path(name).unwrap();
        assert_eq!(folder, "", "a note in Notes/Root is a root note");
        assert_eq!(path, dir.join(name));
        // The scan labels it the same way, and saving by its label works.
        let notes = store.scan_notes().unwrap();
        assert_eq!(notes[0].folder, "");
        store
            .save_note("", name, "edited in Root", None, false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(name)).unwrap(),
            "edited in Root"
        );
    }

    #[test]
    fn move_notes_keeps_both_files_on_name_collision() {
        let scratch = Scratch::new("move-collision");
        let store = Store::for_test(scratch.path());
        let folder = "movetest";
        assert!(store.create_folder(folder).unwrap());
        let name = "movecollide.md";
        fs::write(store.notes_dir().join(folder).join(name), "IN FOLDER").unwrap();
        fs::write(store.notes_dir().join(name), "IN ROOT").unwrap();
        assert!(
            store
                .move_notes(&[(String::new(), name.to_string())], folder)
                .unwrap()
        );
        let notes = store.scan_notes().unwrap();
        let contents: Vec<String> = notes.iter().map(|n| n.content.clone()).collect();
        assert!(contents.contains(&"IN FOLDER".to_string()), "{contents:?}");
        assert!(contents.contains(&"IN ROOT".to_string()), "{contents:?}");
        let moved_names: Vec<String> = notes
            .iter()
            .filter(|n| n.content == "IN ROOT")
            .map(|n| n.file_name.clone())
            .collect();
        assert_eq!(moved_names.len(), 1, "{moved_names:?}");
        assert_ne!(moved_names[0], name, "moved note must be suffixed");
        assert_eq!(moved_names[0], "movecollide_moved.md");
    }

    #[test]
    fn move_notes_suffix_rename_carries_history() {
        let scratch = Scratch::new("move-history");
        let store = Store::for_test(scratch.path());
        let folder = "movehist";
        assert!(store.create_folder(folder).unwrap());
        let name = "movehist.md";
        fs::write(store.notes_dir().join(folder).join(name), "IN FOLDER").unwrap();
        fs::write(store.notes_dir().join(name), "IN ROOT").unwrap();
        let hist = store.history_dir().join(name);
        fs::create_dir_all(&hist).unwrap();
        fs::write(hist.join("20260101-000000.md"), "an old revision").unwrap();

        assert!(
            store
                .move_notes(&[(String::new(), name.to_string())], folder)
                .unwrap()
        );
        let moved_name = "movehist_moved.md";
        assert!(
            store
                .history_dir()
                .join(moved_name)
                .join("20260101-000000.md")
                .is_file(),
            "the history must follow the suffixed name"
        );
        assert!(
            store
                .history_dir()
                .join(name)
                .join("20260101-000000.md")
                .is_file(),
            "the note retaining the old name must keep its revisions"
        );
    }

    #[test]
    fn toggle_pin_persists_in_get_notes() {
        let scratch = Scratch::new("toggle-pin");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "pin me").unwrap();
        assert!(store.toggle_pin("", &note.file_name, true).unwrap());
        let notes = store.scan_notes().unwrap();
        let back = notes
            .iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap();
        assert!(back.pinned);
        let pins = registries::read_pins(&store.pins_path());
        assert!(pins.contains(&registries::pin_key("", &note.file_name)));
        assert!(store.toggle_pin("", &note.file_name, false).unwrap());
        let notes = store.scan_notes().unwrap();
        let back = notes
            .iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap();
        assert!(!back.pinned);
    }

    #[test]
    fn toggle_pin_rejects_unknown_note() {
        let scratch = Scratch::new("toggle-pin-unknown");
        let store = Store::for_test(scratch.path());
        assert!(store.toggle_pin("", "pin-ghost.md", true).is_err());
        assert!(store.toggle_pin("", "not-a-note.txt", true).is_err());
    }

    #[test]
    fn composite_pins_pin_one_folder_copy_only() {
        let scratch = Scratch::new("composite-pins");
        let store = Store::for_test(scratch.path());
        let folder = "pinfolder";
        let bare = "pinme.md";
        fs::create_dir_all(store.notes_dir().join(folder)).unwrap();
        fs::write(store.notes_dir().join(bare), "root copy").unwrap();
        fs::write(store.notes_dir().join(folder).join(bare), "folder copy").unwrap();

        store.toggle_pin(folder, bare, true).unwrap();
        let notes = store.scan_notes().unwrap();
        let root = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder.is_empty())
            .unwrap();
        let copy = notes
            .iter()
            .find(|n| n.file_name == bare && n.folder == folder)
            .unwrap();
        assert!(
            !root.pinned,
            "the root copy is not pinned by a composite pin"
        );
        assert!(copy.pinned, "the folder copy is pinned");

        // A legacy bare pin pins both copies.
        fs::write(
            store.pins_path(),
            format!("{{\"version\":1,\"pins\":[\"{bare}\"]}}"),
        )
        .unwrap();
        let notes = store.scan_notes().unwrap();
        assert!(
            notes
                .iter()
                .filter(|n| n.file_name == bare)
                .all(|n| n.pinned),
            "a bare legacy pin pins every copy"
        );
    }

    #[test]
    fn save_note_conflict_check() {
        let scratch = Scratch::new("save-conflict");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "conflict check").unwrap();
        let outcome = store
            .save_note(
                "",
                &note.file_name,
                "edited once",
                Some(&note.content_hash),
                false,
            )
            .unwrap();
        assert_ne!(outcome.content_hash, note.content_hash);
        let err = store
            .save_note(
                "",
                &note.file_name,
                "edited twice",
                Some(&note.content_hash),
                false,
            )
            .unwrap_err();
        assert_eq!(err.kind, Kind::Conflict);
        let on_disk = store
            .scan_notes()
            .unwrap()
            .into_iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap();
        assert_eq!(on_disk.content, "edited once");
        // Forcing the save lands it anyway.
        store
            .save_note(
                "",
                &note.file_name,
                "edited twice",
                Some(&note.content_hash),
                true,
            )
            .unwrap();
        assert_eq!(
            fs::read_to_string(store.notes_dir().join(&note.file_name)).unwrap(),
            "edited twice"
        );
    }

    #[test]
    fn save_note_clears_only_a_draft_body_holding_the_saved_text() {
        let scratch = Scratch::new("save-draft-body-guard");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "saved text").unwrap();
        let body = store.draft_body_path("", &note.file_name);

        // The parked draft holds exactly the saved text: cleared.
        store
            .save_draft("", &note.file_name, "saved text", "")
            .unwrap();
        store
            .save_note("", &note.file_name, "saved text", None, false)
            .unwrap();
        assert!(!body.exists(), "a matching draft body is cleared");

        // A newer body under a stale registry hash (the crash
        // between the body and registry writes): the registry
        // still names the saved text, the body does not.
        store
            .save_draft("", &note.file_name, "saved text", "")
            .unwrap();
        fs::write(&body, "newer parked text").unwrap();
        store
            .save_note("", &note.file_name, "saved text", None, false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&body).unwrap(),
            "newer parked text",
            "a body newer than the registry hash survives the save"
        );

        // A corrupt registry claims nothing, but the body is
        // still the only copy of the newer text.
        fs::write(store.drafts_registry_path(), "{ not json").unwrap();
        store
            .save_note("", &note.file_name, "saved text", None, false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&body).unwrap(),
            "newer parked text",
            "a body with no registry record survives the save"
        );

        // An empty registry hash vouches for nothing either.
        fs::write(
            store.drafts_registry_path(),
            format!(
                "{{\"version\":1,\"entries\":[{{\"fileName\":\"{}\",\"folder\":\"\",\"savedAt\":\"x\",\"baseHash\":\"\",\"contentHash\":\"\"}}]}}",
                note.file_name
            ),
        )
        .unwrap();
        store
            .save_note("", &note.file_name, "saved text", None, false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&body).unwrap(),
            "newer parked text",
            "an empty registry hash does not clear a newer body"
        );
    }

    #[test]
    fn save_note_guards_the_legacy_draft_body_too() {
        let scratch = Scratch::new("save-legacy-draft-guard");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "saved text").unwrap();
        let legacy = store.legacy_draft_body_path(&note.file_name);
        fs::create_dir_all(store.drafts_dir()).unwrap();

        // No registry record at all: a newer legacy body survives.
        fs::write(&legacy, "newer legacy text").unwrap();
        store
            .save_note("", &note.file_name, "saved text", None, false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&legacy).unwrap(),
            "newer legacy text",
            "a newer legacy body survives the save"
        );

        // The legacy body holding the saved text is cleared.
        fs::write(&legacy, "saved text").unwrap();
        store
            .save_note("", &note.file_name, "saved text", None, false)
            .unwrap();
        assert!(!legacy.exists(), "a matching legacy body is cleared");
    }

    #[test]
    fn a_note_over_the_cap_is_flagged_not_read() {
        let scratch = Scratch::new("note-too-large");
        let store = Store::for_test(scratch.path());
        let path = store.notes_dir().join("huge.md");
        fs::write(&path, vec![b'x'; MAX_CONTENT_BYTES + 1]).unwrap();
        let notes = store.scan_notes().unwrap();
        let note = notes.iter().find(|n| n.file_name == "huge.md").unwrap();
        assert_eq!(note.load_error.as_deref(), Some("too_large"));
        assert!(note.content.is_empty());
        assert_eq!(note.size_bytes, (MAX_CONTENT_BYTES + 1) as u64);
        // Saving over it is refused with the size kind.
        let err = store
            .save_note("", "huge.md", "small", None, false)
            .unwrap_err();
        assert_eq!(err.kind, Kind::TooLarge);
        // The backup still writes, leaving the oversize note
        // out: refusing would freeze every other note's backup.
        store.mark_changed();
        assert!(store.flush_backup(None).is_ok());
        assert!(store.backup_path().exists());
    }

    #[test]
    fn toggle_pin_needs_the_copy_in_the_named_folder() {
        let scratch = Scratch::new("pin-wrong-folder");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "pin copy").unwrap();
        assert!(store.create_folder("elsewhere").unwrap());
        assert!(
            store
                .toggle_pin("elsewhere", &note.file_name, true)
                .is_err(),
            "the note does not live in that folder"
        );
        assert!(store.toggle_pin("Root", &note.file_name, true).is_err());
        assert!(store.toggle_pin("", &note.file_name, true).unwrap());
    }

    #[test]
    fn move_notes_keeps_identity_collisions_apart() {
        let scratch = Scratch::new("move-identity");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("destfolder").unwrap());
        fs::write(
            store.notes_dir().join("destfolder").join("Café.md"),
            "IN FOLDER",
        )
        .unwrap();
        fs::write(store.notes_dir().join("cafe\u{301}.md"), "IN ROOT").unwrap();
        assert!(
            store
                .move_notes(
                    &[(String::new(), "cafe\u{301}.md".to_string())],
                    "destfolder"
                )
                .unwrap()
        );
        let notes = store.scan_notes().unwrap();
        let moved: Vec<_> = notes.iter().filter(|n| n.content == "IN ROOT").collect();
        assert_eq!(moved.len(), 1);
        assert!(
            moved[0].file_name.contains("_moved"),
            "identity collision must suffix: {}",
            moved[0].file_name
        );
        assert!(moved[0].load_error.is_none(), "{:?}", moved[0].load_error);
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn unsafe_name_and_folder_are_read_only_with_repair() {
        let scratch = Scratch::new("unsafe-read-only");
        let store = Store::for_test(scratch.path());
        Scratch::write_unsafe(&store.notes_dir().join("CON.md"), "reserved");
        Scratch::create_dir_unsafe(&store.notes_dir().join("Work."));
        Scratch::write_unsafe(
            &store.notes_dir().join("Work.").join("plan.md"),
            "in bad folder",
        );
        let notes = store.scan_notes().unwrap();
        let con = notes.iter().find(|n| n.file_name == "CON.md").unwrap();
        assert_eq!(con.load_error.as_deref(), Some("invalid_name"));
        assert!(con.is_read_only() && con.repair_needed());
        let plan = notes.iter().find(|n| n.file_name == "plan.md").unwrap();
        assert_eq!(plan.load_error.as_deref(), Some("invalid_name"));
        assert!(plan.is_read_only() && plan.repair_needed());
        // Repair the name: saveable afterwards.
        let repaired = store.repair_name("", "CON.md").unwrap();
        assert!(repaired.load_error.is_none(), "{repaired:?}");
        store
            .save_note("", &repaired.file_name, "reserved edited", None, false)
            .unwrap();
        // Repair the folder: notes inside become saveable.
        let new_folder = store.repair_folder("Work.").unwrap();
        assert_ne!(new_folder, "Work.");
        let notes = store.scan_notes().unwrap();
        let plan = notes.iter().find(|n| n.file_name == "plan.md").unwrap();
        assert!(plan.load_error.is_none(), "{plan:?}");
        store
            .save_note(&plan.folder, "plan.md", "edited", None, false)
            .unwrap();
    }

    #[test]
    fn repair_finds_a_note_in_the_root_folder() {
        let scratch = Scratch::new("repair-root-dir");
        let store = Store::for_test(scratch.path());
        let root_dir = store.notes_dir().join("Root");
        fs::create_dir_all(&root_dir).unwrap();
        // Unsafe name inside Notes/Root: scanned as a root note,
        // and Repair used to look in Notes/ itself and fail.
        Scratch::write_unsafe(&root_dir.join("CON.md"), "reserved in Root");
        let repaired = store.repair_name("", "CON.md").unwrap();
        assert!(repaired.load_error.is_none(), "{repaired:?}");
        assert_eq!(repaired.folder, "");
        assert_eq!(repaired.content, "reserved in Root");
        store
            .save_note("", &repaired.file_name, "edited", None, false)
            .unwrap();

        // A Root copy duplicating a root note is the flagged one:
        // repairing renames that copy, never the canonical root
        // note, and both texts survive.
        fs::write(store.notes_dir().join("dup.md"), "root copy").unwrap();
        fs::write(root_dir.join("dup.md"), "Root copy").unwrap();
        let repaired = store.repair_name("", "dup.md").unwrap();
        assert_ne!(repaired.file_name, "dup.md");
        assert_eq!(repaired.content, "Root copy");
        assert_eq!(
            fs::read_to_string(store.notes_dir().join("dup.md")).unwrap(),
            "root copy"
        );
        let notes = store.scan_notes().unwrap();
        assert!(
            notes.iter().all(|note| note.load_error.is_none()),
            "{notes:?}"
        );
    }

    #[test]
    fn a_10mb_note_opens_edits_exports_and_backs_up() {
        let scratch = Scratch::new("ten-mb-note");
        let store = Store::for_test(scratch.path());
        let body = "x".repeat(10 * 1024 * 1024);
        fs::write(store.notes_dir().join("big.md"), &body).unwrap();
        let notes = store.scan_notes().unwrap();
        let big = notes.iter().find(|n| n.file_name == "big.md").unwrap();
        assert!(big.load_error.is_none());
        assert_eq!(big.content.len(), body.len());
        let edited = format!("{body}y");
        store.save_note("", "big.md", &edited, None, false).unwrap();
        let exported = store.export_note("", "big.md").unwrap();
        assert_eq!(fs::metadata(&exported).unwrap().len(), edited.len() as u64);
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let backup = fs::read_to_string(store.backup_path()).unwrap();
        assert!(backup.contains("# Total Notes: 1"), "big note backed up");
        assert!(store.backup_warning().is_none());
    }

    #[test]
    fn save_aborts_when_legacy_raw_bytes_cannot_be_preserved() {
        let scratch = Scratch::new("save-legacy-preservation-failure");
        let store = Store::for_test(scratch.path());
        let path = store.notes_dir().join("legacy.md");
        let raw = b"legacy \xFF bytes".to_vec();
        fs::write(&path, &raw).unwrap();
        fs::create_dir_all(store.history_dir()).unwrap();
        fs::write(store.history_dir().join("legacy.md"), "not a directory").unwrap();
        let err = store
            .save_note("", "legacy.md", "replacement", None, false)
            .unwrap_err();
        assert_eq!(err.kind, Kind::Io);
        assert!(err.message.contains("save cancelled"), "{err:?}");
        assert_eq!(fs::read(&path).unwrap(), raw);
    }

    #[test]
    fn noncanonical_publish_equality_requires_identical_raw_bytes() {
        let scratch = Scratch::new("publish-legacy-raw-equality");
        let store = Store::for_test(scratch.path());
        let a = store.notes_dir().join("a.bin");
        let b = store.notes_dir().join("b.bin");
        fs::write(&a, [0xFF, 0xFE, 0x41, 0x00]).unwrap();
        fs::write(&b, [0xFE, 0xFF, 0x00, 0x41]).unwrap();
        let current = read_note_file(&a);
        let outside = read_note_file(&b);
        assert!(current.needs_transcode && outside.needs_transcode);
        assert!(note_reads_match(&current, &outside));
        assert!(!noncanonical_raw_bytes_match(
            &b,
            &current,
            Some(&[0xFF, 0xFE, 0x41, 0x00])
        ));
        assert!(noncanonical_raw_bytes_match(
            &a,
            &current,
            Some(&[0xFF, 0xFE, 0x41, 0x00])
        ));
        assert!(!noncanonical_raw_bytes_match(&a, &current, None));
    }

    #[test]
    fn divergent_legacy_version_is_preserved_byte_for_byte() {
        let scratch = Scratch::new("publish-divergence-legacy-raw");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "editor base").unwrap();
        let rotated = store.notes_dir().join(".folio-publish-test-legacy");
        let raw = b"outside \xFF\xFE version".to_vec();
        fs::write(&rotated, &raw).unwrap();
        assert_eq!(
            store.preserve_publish_divergence(&note.file_name, &rotated),
            None
        );
        let bin = fs::read_dir(store.history_dir().join(&note.file_name))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("bin"))
            .expect("raw revision");
        assert_eq!(fs::read(bin).unwrap(), raw);
        assert!(!rotated.exists());
    }

    #[test]
    fn oversized_publish_divergence_is_retained() {
        let scratch = Scratch::new("publish-divergence-oversized");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "editor base").unwrap();
        let rotated = store.notes_dir().join(".folio-publish-test-oversized");
        fs::write(&rotated, vec![b'x'; MAX_CONTENT_BYTES + 1]).unwrap();
        let warning = store
            .preserve_publish_divergence(&note.file_name, &rotated)
            .expect("warning");
        assert!(warning.contains("too large"), "{warning}");
        assert!(rotated.is_file());
    }

    #[test]
    fn an_outside_change_whose_snapshot_fails_aborts_the_save() {
        let scratch = Scratch::new("save-outside-snapshot-fails");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "editor base").unwrap();
        let path = store.notes_dir().join(&note.file_name);
        let base_hash = fnv1a_hex(b"editor base");
        // An outside edit lands, and History is blocked by a
        // plain file so its snapshot cannot be kept.
        fs::write(&path, "outside version").unwrap();
        fs::create_dir_all(store.history_dir()).unwrap();
        fs::write(store.history_dir().join(&note.file_name), "not a folder").unwrap();
        let err = store
            .save_note(
                "",
                &note.file_name,
                "editor rewrite",
                Some(&base_hash),
                true,
            )
            .unwrap_err();
        assert_eq!(err.kind, Kind::Io, "{}", err.message);
        assert!(err.message.contains("save cancelled"), "{}", err.message);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "outside version",
            "the outside version is untouched"
        );
    }
}
