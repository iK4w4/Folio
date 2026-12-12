//! Previous versions: every save keeps the text as it was before,
//! in `History/<fileName>/<yyyyMMdd-HHmmss>.md`. Bursts inside
//! twenty seconds merge into one version, the newest fifty stay,
//! and the exact original bytes of an older-format note are kept
//! once as a `.bin` beside them.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::names::{MAX_CONTENT_BYTES, is_safe_bare_md_name};
use crate::model::notes::{has_md_extension, is_symlink_path, moment_of, read_note_file};
use crate::model::time::Moment;
use crate::store::Store;

/// One previous version of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub id: String,
    pub created_at: String,
    pub created: Moment,
    pub size_bytes: u64,
    /// The exact original bytes of an older-format note, kept for
    /// manual recovery and never shown as text.
    pub is_binary: bool,
}

impl Store {
    pub(crate) fn history_has_entries(&self, file_name: &str) -> bool {
        let dir = self.history_dir().join(file_name);
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && !is_symlink_path(&path)
                    && let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && (has_md_extension(&path) || name.to_lowercase().ends_with(".bin"))
                {
                    return true;
                }
            }
        }
        false
    }

    /// Keep the raw bytes of a note about to be rewritten in the
    /// standard format, once. Best effort.
    pub(crate) fn snapshot_raw_bytes(&self, file_name: &str, bytes: &[u8]) {
        let dir = self.history_dir().join(file_name);
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .to_lowercase()
                    .ends_with(".bin")
                {
                    return;
                }
            }
        }
        let id = format!("{}.bin", Moment::now().local().history_name());
        let _ = atomic::write(&dir.join(id), bytes);
    }

    /// Keep `previous_content` as a version, unless the merge
    /// window or the size cap says no. `force` bypasses the
    /// window, for a note with no history yet. Best effort: a
    /// failed snapshot never fails the save it precedes.
    pub(crate) fn snapshot_revision(&self, file_name: &str, previous_content: &str, force: bool) {
        if previous_content.len() > MAX_CONTENT_BYTES {
            return;
        }
        let dir = self.history_dir().join(file_name);
        let mut snapshots: Vec<PathBuf> = Vec::new();
        let mut newest: Option<std::time::SystemTime> = None;
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() && !is_symlink_path(&path) && has_md_extension(&path) {
                    if let Ok(meta) = entry.metadata()
                        && let Ok(modified) = meta.modified()
                    {
                        newest = Some(match newest {
                            Some(current) => current.max(modified),
                            None => modified,
                        });
                    }
                    snapshots.push(path);
                }
            }
        }
        // An empty previous state is worth keeping only once a
        // history exists to return from; a brand-new note's empty
        // start is not a version.
        if previous_content.is_empty() && snapshots.is_empty() {
            return;
        }
        if !force
            && let Some(newest) = newest
            && newest
                .elapsed()
                .map(|age| age < Duration::from_secs(20))
                .unwrap_or(false)
        {
            return;
        }
        // Two forced snapshots inside one second both land: the
        // second takes a suffix instead of being dropped.
        let base = Moment::now().local().history_name();
        let mut dest = dir.join(format!("{base}.md"));
        let mut n = 2u32;
        while dest.symlink_metadata().is_ok() {
            dest = dir.join(format!("{base}-{n}.md"));
            n += 1;
        }
        if atomic::write(&dest, previous_content.as_bytes()).is_err() {
            return;
        }
        snapshots.push(dest);
        snapshots.sort();
        if snapshots.len() > 50 {
            let excess = snapshots.len() - 50;
            for old in &snapshots[..excess] {
                let _ = fs::remove_file(old);
            }
        }
    }

    /// Move a note's history to a new bare name, when the target
    /// does not exist yet, so two histories never merge.
    pub(crate) fn rename_history_dir(&self, old_name: &str, new_name: &str) {
        if old_name == new_name {
            return;
        }
        let old_history = self.history_dir().join(old_name);
        let new_history = self.history_dir().join(new_name);
        if old_history.is_dir()
            && !new_history.exists()
            && let Err(cause) = atomic::rename_with_retry_locked(&old_history, &new_history)
        {
            self.log_line(&format!(
                "could not move history for {old_name} to {new_name}: {cause}"
            ));
        }
    }

    /// A note's previous versions, newest first. History is keyed
    /// by bare name, as 1.1.0 kept it; the folder is accepted for
    /// the caller's convenience and does not narrow the list.
    pub fn revisions(&self, _folder: &str, file_name: &str) -> Vec<Revision> {
        if !is_safe_bare_md_name(file_name) {
            return Vec::new();
        }
        let dir = self.history_dir().join(file_name);
        let mut revisions = Vec::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let is_binary = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_lowercase().ends_with(".bin"));
                if path.is_file()
                    && !is_symlink_path(&path)
                    && (has_md_extension(&path) || is_binary)
                    && let Some(id) = path.file_name().and_then(|n| n.to_str())
                {
                    let metadata = entry.metadata().ok();
                    let size_bytes = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
                    let created = metadata
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .map(moment_of)
                        .unwrap_or(Moment(0));
                    revisions.push(Revision {
                        id: id.to_string(),
                        created_at: if created == Moment(0) {
                            String::new()
                        } else {
                            created.rfc3339()
                        },
                        created,
                        size_bytes,
                        is_binary,
                    });
                }
            }
        }
        revisions.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
        revisions
    }

    /// The text of one previous version. The kept original bytes
    /// of an older-format note are never served as text.
    pub fn read_revision(&self, _folder: &str, file_name: &str, id: &str) -> Result<String> {
        if id.to_lowercase().ends_with(".bin") {
            return Err(Error::new(
                Kind::Io,
                "That version is kept as the original file and cannot be shown as text.",
            ));
        }
        if !is_safe_bare_md_name(file_name) || !is_safe_bare_md_name(id) {
            return Err(Error::new(Kind::InvalidName, "Invalid revision name"));
        }
        let path = self.history_dir().join(file_name).join(id);
        if !path.is_file() || is_symlink_path(&path) {
            return Err(Error::new(Kind::NotFound, "Revision not found."));
        }
        let read = read_note_file(&path);
        if let Some(error) = &read.load_error {
            if error == "too_large" {
                return Err(Error::new(
                    Kind::TooLarge,
                    "This revision is too large to read.",
                ));
            }
            return Err(Error::new(
                Kind::Io,
                format!("Could not read the revision ({error})."),
            ));
        }
        Ok(read.content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn revision_snapshot_throttles_within_a_minute() {
        let scratch = Scratch::new("revision-throttle");
        let store = Store::for_test(scratch.path());
        let name = "revthrottle.md";
        store.snapshot_revision(name, "version one", false);
        let first = store.revisions("", name);
        assert_eq!(first.len(), 1, "the first snapshot must be written");
        // A second snapshot inside the merge window is skipped.
        store.snapshot_revision(name, "version two", false);
        let second = store.revisions("", name);
        assert_eq!(
            second.len(),
            1,
            "snapshots within the 20 s merge window must be throttled"
        );
        let content = store.read_revision("", name, &first[0].id).unwrap();
        assert_eq!(content, "version one");
    }

    #[test]
    fn a_legacy_note_keeps_its_original_bytes_once() {
        let scratch = Scratch::new("revision-legacy-bin");
        let store = Store::for_test(scratch.path());
        // "سلام" in the older single-byte format.
        let bytes: [u8; 4] = [0xD3, 0xE1, 0xC7, 0xE3];
        fs::write(store.notes_dir().join("legacy.md"), bytes).unwrap();
        let notes = store.scan_notes().unwrap();
        assert!(notes[0].needs_transcode);
        assert_eq!(notes[0].content, "سلام");
        store
            .save_note("", "legacy.md", "سلام دنیا", None, false)
            .unwrap();
        let revisions = store.revisions("", "legacy.md");
        let binary: Vec<_> = revisions.iter().filter(|r| r.is_binary).collect();
        assert_eq!(
            binary.len(),
            1,
            "the original bytes are kept: {revisions:?}"
        );
        let kept = fs::read(store.history_dir().join("legacy.md").join(&binary[0].id)).unwrap();
        assert_eq!(kept, bytes);
        assert!(store.read_revision("", "legacy.md", &binary[0].id).is_err());
        // A second save does not add another original.
        store
            .save_note("", "legacy.md", "سلام دنیا دوباره", None, false)
            .unwrap();
        let revisions = store.revisions("", "legacy.md");
        assert_eq!(revisions.iter().filter(|r| r.is_binary).count(), 1);
    }

    #[test]
    fn forced_snapshots_in_one_second_and_empty_states_are_kept() {
        let scratch = Scratch::new("revision-same-second");
        let store = Store::for_test(scratch.path());
        let name = "revsame.md";
        store.snapshot_revision(name, "", true);
        assert!(
            store.revisions("", name).is_empty(),
            "no empty first version"
        );
        store.snapshot_revision(name, "version one", true);
        store.snapshot_revision(name, "version two", true);
        store.snapshot_revision(name, "", true);
        let revisions = store.revisions("", name);
        assert_eq!(revisions.len(), 3, "{revisions:?}");
        let bodies: Vec<String> = revisions
            .iter()
            .map(|r| store.read_revision("", name, &r.id).unwrap())
            .collect();
        assert!(bodies.iter().any(|b| b == "version one"), "{bodies:?}");
        assert!(bodies.iter().any(|b| b == "version two"), "{bodies:?}");
        assert!(bodies.iter().any(|b| b.is_empty()), "{bodies:?}");
    }
}
