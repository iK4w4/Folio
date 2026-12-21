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
use crate::model::fnv::fnv1a_hex;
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

/// Folio's own snapshot name shape: `yyyyMMdd-HHmmss` with an
/// optional `-N` suffix and the given extension. Only these are
/// ever pruned or counted as the kept original.
pub(crate) fn is_history_stamp(name: &str, extension: &str) -> bool {
    let Some(stem) = name.strip_suffix(extension) else {
        return false;
    };
    let (stamp, suffix_ok) = match stem.split_once('-') {
        // yyyyMMdd-HHmmss, optionally -N: split once more.
        Some((date, rest)) => {
            let (time, suffix_ok) = match rest.split_once('-') {
                Some((time, n)) => (time, !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
                None => (rest, true),
            };
            (
                date.len() == 8
                    && date.bytes().all(|b| b.is_ascii_digit())
                    && time.len() == 6
                    && time.bytes().all(|b| b.is_ascii_digit()),
                suffix_ok,
            )
        }
        None => (false, false),
    };
    stamp && suffix_ok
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
    /// standard format, once. Only a timestamp-shaped `.bin`
    /// counts as the kept original; a hand-placed `.bin` does
    /// not suppress keeping the real one. Returns a warning
    /// when the bytes could not be kept.
    pub(crate) fn snapshot_raw_bytes(&self, file_name: &str, bytes: &[u8]) -> Option<String> {
        let dir = self.history_dir().join(file_name);
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if is_history_stamp(&name, ".bin") {
                    return None;
                }
            }
        }
        let id = format!("{}.bin", Moment::now().local().history_name());
        match atomic::write(&dir.join(&id), bytes) {
            Ok(()) => None,
            Err(cause) => {
                let warning = format!(
                    "The original file could not be kept in History ({}).",
                    cause.message
                );
                self.log_line(&format!("snapshot_raw_bytes {file_name}: {warning}"));
                Some(warning)
            }
        }
    }

    /// Keep `previous_content` as a version, unless it is already
    /// the newest snapshot or the merge window says no. `force`
    /// bypasses the window (no history yet, or an outside change
    /// is being overwritten, whose text must not be lost to the
    /// window). A failed snapshot never fails the save it
    /// precedes, but it is reported: the returned warning is
    /// surfaced in the save outcome.
    pub(crate) fn snapshot_revision(
        &self,
        file_name: &str,
        previous_content: &str,
        force: bool,
    ) -> Option<String> {
        if previous_content.len() > MAX_CONTENT_BYTES {
            return Some("The previous version was too large to keep in History.".to_string());
        }
        let dir = self.history_dir().join(file_name);
        let mut snapshots: Vec<PathBuf> = Vec::new();
        let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if path.is_file() && !is_symlink_path(&path) && is_history_stamp(&name, ".md") {
                    if let Ok(meta) = entry.metadata()
                        && let Ok(modified) = meta.modified()
                        && newest.as_ref().is_none_or(|(at, _)| modified > *at)
                    {
                        newest = Some((modified, path.clone()));
                    }
                    snapshots.push(path);
                }
            }
        }
        // An empty previous state is worth keeping only once a
        // history exists to return from; a brand-new note's empty
        // start is not a version.
        if previous_content.is_empty() && snapshots.is_empty() {
            return None;
        }
        // Already the newest snapshot, byte for byte: nothing to
        // keep, whatever the clock says.
        if let Some((_, newest_path)) = &newest {
            let read = read_note_file(newest_path);
            if read.load_error.is_none()
                && fnv1a_hex(read.content.as_bytes()) == fnv1a_hex(previous_content.as_bytes())
                && read.content == previous_content
            {
                return None;
            }
        }
        if !force
            && let Some((newest_at, _)) = &newest
            && newest_at
                .elapsed()
                .map(|age| age < Duration::from_secs(20))
                .unwrap_or(false)
        {
            return None;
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
        if let Err(cause) = atomic::write(&dest, previous_content.as_bytes()) {
            let warning = format!(
                "The previous version could not be kept in History ({}).",
                cause.message
            );
            self.log_line(&format!("snapshot_revision {file_name}: {warning}"));
            return Some(warning);
        }
        snapshots.push(dest.clone());
        // Prune only Folio's own timestamp-shaped snapshots,
        // oldest first, and never the one just written (a clock
        // set backwards must not prune the newest text).
        snapshots.sort();
        if snapshots.len() > 50 {
            let mut excess = snapshots.len() - 50;
            for old in &snapshots {
                if excess == 0 {
                    break;
                }
                if *old != dest && fs::remove_file(old).is_ok() {
                    excess -= 1;
                }
            }
        }
        None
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

#[cfg(test)]
mod lane_a_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn snapshot_failure_is_surfaced_in_the_save_outcome() {
        let scratch = Scratch::new("revision-warning");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "first version").unwrap();
        // This note's history blocked by a plain file.
        fs::create_dir_all(store.history_dir()).unwrap();
        fs::write(store.history_dir().join(&note.file_name), "not a folder").unwrap();
        let outcome = store
            .save_note("", &note.file_name, "second version", None, false)
            .unwrap();
        assert!(
            outcome.revision_warning.is_some(),
            "snapshot failure must surface, not vanish"
        );
    }

    #[test]
    fn prune_never_deletes_hand_placed_files() {
        let scratch = Scratch::new("revision-prune-shape");
        let store = Store::for_test(scratch.path());
        let dir = store.history_dir().join("keep.md");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("my-own-notes.md"), "hand placed").unwrap();
        for n in 0..55 {
            fs::write(
                dir.join(format!("20260101-0000{:02}.md", n % 60)),
                format!("v{n}"),
            )
            .unwrap();
        }
        store.snapshot_revision("keep.md", "newest", true);
        assert!(
            dir.join("my-own-notes.md").is_file(),
            "hand-placed file survives pruning"
        );
    }
}
