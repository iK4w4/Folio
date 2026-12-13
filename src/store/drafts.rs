//! Drafts: text parked when a save cannot land, so recovery can
//! offer it on the next launch. The body lives in
//! `Drafts/<hash of folder and name>.draft`; an older body under
//! the bare name is adopted once, and recovered as a root draft
//! when no record claims it.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::fnv::fnv1a_hex;
use crate::model::names::{MAX_CONTENT_BYTES, clean_folder_name, is_safe_bare_md_name};
use crate::model::notes::{is_symlink_path, moment_of, read_note_file};
use crate::model::registries::{self, DraftEntry};
use crate::model::time::Moment;
use crate::store::Store;

/// One parked draft, body included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub file_name: String,
    pub folder: String,
    pub content: String,
    pub saved_at: String,
    pub base_hash: String,
    pub content_hash: String,
}

/// True for a draft body name in the hashed shape: 16 hex
/// characters and `.draft`.
pub(crate) fn is_hashed_draft_name(raw_name: &str) -> bool {
    match raw_name.strip_suffix(".draft") {
        Some(stem) => stem.len() == 16 && stem.chars().all(|c| c.is_ascii_hexdigit()),
        None => false,
    }
}

impl Store {
    pub(crate) fn draft_body_path(&self, folder: &str, file_name: &str) -> PathBuf {
        let key = format!("{folder}\n{file_name}");
        self.drafts_dir()
            .join(format!("{}.draft", fnv1a_hex(key.as_bytes())))
    }

    pub(crate) fn legacy_draft_body_path(&self, file_name: &str) -> PathBuf {
        self.drafts_dir().join(format!("{file_name}.draft"))
    }

    fn validate_draft_identity(&self, folder: &str, file_name: &str) -> Result<()> {
        if !is_safe_bare_md_name(file_name) {
            return Err(Error::new(Kind::InvalidName, "Invalid note file name"));
        }
        if folder.eq_ignore_ascii_case("root")
            || (!folder.is_empty() && clean_folder_name(folder).as_deref() != Some(folder))
        {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        Ok(())
    }

    /// Park a draft: body first, registry second, so a crash
    /// between them still leaves recoverable text.
    pub fn save_draft(
        &self,
        folder: &str,
        file_name: &str,
        content: &str,
        base_hash: &str,
    ) -> Result<bool> {
        self.validate_draft_identity(folder, file_name)?;
        if content.len() > MAX_CONTENT_BYTES {
            return Err(Error::new(Kind::TooLarge, "Draft is too large to save."));
        }
        let _guard = self.lock_registry();
        let content_hash = fnv1a_hex(content.as_bytes());
        atomic::write_with_budget(
            &self.draft_body_path(folder, file_name),
            content.as_bytes(),
            atomic::RENAME_BUDGET_LOCKED_MS,
        )?;
        let Some(mut metas) = registries::read_drafts_checked(&self.drafts_registry_path()) else {
            // The body is parked; rewriting a corrupt registry
            // from an empty list would orphan every other draft.
            return Err(Error::new(
                Kind::Corrupt,
                "The drafts file could not be read, so the draft was parked without updating it.",
            ));
        };
        metas.retain(|m| !(m.file_name == file_name && m.folder == folder));
        metas.push(DraftEntry {
            file_name: file_name.to_string(),
            folder: folder.to_string(),
            saved_at: Moment::now().rfc3339(),
            base_hash: base_hash.to_string(),
            content_hash,
        });
        registries::write_drafts(&self.drafts_registry_path(), &metas)?;
        Ok(true)
    }

    /// Clear a draft, guarded by content hash: it is deleted only
    /// when the stored hash equals the one passed, so a late clear
    /// cannot delete a newer draft. An empty hash clears
    /// unconditionally. Returns false when the guard kept it.
    pub fn clear_draft(&self, folder: &str, file_name: &str, content_hash: &str) -> Result<bool> {
        self.validate_draft_identity(folder, file_name)?;
        let _guard = self.lock_registry();
        if !content_hash.is_empty() {
            let metas = registries::read_drafts(&self.drafts_registry_path());
            let stored = metas
                .iter()
                .find(|m| m.file_name == file_name && m.folder == folder)
                .map(|m| m.content_hash.clone())
                .filter(|hash| !hash.is_empty())
                .or_else(|| {
                    let hashed = self.draft_body_path(folder, file_name);
                    let legacy = self.legacy_draft_body_path(file_name);
                    let path = if hashed.is_file() { hashed } else { legacy };
                    if path.is_file() {
                        Some(fnv1a_hex(read_note_file(&path).content.as_bytes()))
                    } else {
                        None
                    }
                });
            if let Some(stored_hash) = stored
                && stored_hash != content_hash
            {
                return Ok(false);
            }
        }
        self.clear_draft_entry(folder, file_name);
        Ok(true)
    }

    /// Remove one note's draft with no hash guard. The caller
    /// holds the registry lock.
    pub(crate) fn clear_draft_entry(&self, folder: &str, file_name: &str) {
        let _ = fs::remove_file(self.draft_body_path(folder, file_name));
        let mut metas = registries::read_drafts(&self.drafts_registry_path());
        let before = metas.len();
        metas.retain(|m| !(m.file_name == file_name && m.folder == folder));
        if metas.len() != before {
            let _ = registries::write_drafts(&self.drafts_registry_path(), &metas);
        }
        // The legacy body is shared by every folder's copy of the
        // name: remove it only when no record for the name remains.
        if !metas.iter().any(|m| m.file_name == file_name) {
            let _ = fs::remove_file(self.legacy_draft_body_path(file_name));
        }
    }

    /// Move a parked draft to a new identity, body included. Best
    /// effort: a failed retag never fails the move behind it. The
    /// caller holds the registry lock.
    pub(crate) fn retag_draft(
        &self,
        old_folder: &str,
        old_name: &str,
        new_folder: &str,
        new_name: &str,
    ) {
        if old_folder == new_folder && old_name == new_name {
            return;
        }
        let mut metas = registries::read_drafts(&self.drafts_registry_path());
        let Some(old_at) = metas
            .iter()
            .position(|m| m.file_name == old_name && m.folder == old_folder)
        else {
            return;
        };
        // A draft already parked under the new identity is not
        // overwritten blindly: the newer of the two survives and
        // the older body goes.
        if let Some(new_at) = metas
            .iter()
            .position(|m| m.file_name == new_name && m.folder == new_folder)
        {
            let moment = |m: &DraftEntry| Moment::parse_rfc3339(&m.saved_at).unwrap_or(Moment(0));
            if moment(&metas[new_at]) >= moment(&metas[old_at]) {
                let _ = fs::remove_file(self.draft_body_path(old_folder, old_name));
                metas.remove(old_at);
                let _ = registries::write_drafts(&self.drafts_registry_path(), &metas);
                return;
            }
            let _ = fs::remove_file(self.draft_body_path(new_folder, new_name));
            metas.remove(new_at);
        }
        // Move the body first — the hashed body, or the legacy
        // body when that is where the text lives and no other
        // record still claims the old name. When the move fails
        // the registry keeps naming the old identity, where the
        // body still is.
        let old_body = self.draft_body_path(old_folder, old_name);
        let new_body = self.draft_body_path(new_folder, new_name);
        let legacy = self.legacy_draft_body_path(old_name);
        let source = if old_body.is_file() && !is_symlink_path(&old_body) {
            Some(old_body)
        } else if legacy.is_file()
            && !is_symlink_path(&legacy)
            && !metas
                .iter()
                .any(|m| m.file_name == old_name && m.folder != old_folder)
        {
            Some(legacy)
        } else {
            None
        };
        if let Some(source) = source
            && source != new_body
            && atomic::rename_with_retry_locked(&source, &new_body).is_err()
        {
            return;
        }
        for meta in metas.iter_mut() {
            if meta.file_name == old_name && meta.folder == old_folder {
                meta.file_name = new_name.to_string();
                meta.folder = new_folder.to_string();
            }
        }
        let _ = registries::write_drafts(&self.drafts_registry_path(), &metas);
    }

    pub(crate) fn retag_folder_drafts(&self, old_folder: &str, new_folder: &str) {
        if old_folder == new_folder {
            return;
        }
        let names: Vec<String> = registries::read_drafts(&self.drafts_registry_path())
            .into_iter()
            .filter(|m| m.folder == old_folder)
            .map(|m| m.file_name)
            .collect();
        for name in names {
            self.retag_draft(old_folder, &name, new_folder, &name);
        }
    }

    /// Remove every draft parked under a bare name, and the note's
    /// revision history. The caller holds the registry lock.
    pub(crate) fn remove_history_and_drafts(&self, file_name: &str) {
        let _ = fs::remove_dir_all(self.history_dir().join(file_name));
        let mut metas = registries::read_drafts(&self.drafts_registry_path());
        let doomed: Vec<DraftEntry> = metas
            .iter()
            .filter(|m| m.file_name == file_name)
            .cloned()
            .collect();
        if !doomed.is_empty() {
            metas.retain(|m| m.file_name != file_name);
            let _ = registries::write_drafts(&self.drafts_registry_path(), &metas);
            for meta in &doomed {
                let _ = fs::remove_file(self.draft_body_path(&meta.folder, file_name));
            }
        }
        let _ = fs::remove_file(self.legacy_draft_body_path(file_name));
    }

    /// Every parked draft, newest first by the moment itself.
    /// A body that cannot be read is skipped, never offered empty.
    pub fn drafts(&self) -> Vec<Draft> {
        let _guard = self.lock_registry();
        let metas = registries::read_drafts(&self.drafts_registry_path());
        let mut drafts: Vec<Draft> = Vec::new();
        let mut claimed_paths: HashSet<PathBuf> = HashSet::new();
        for meta in &metas {
            if !is_safe_bare_md_name(&meta.file_name) {
                continue;
            }
            let hashed = self.draft_body_path(&meta.folder, &meta.file_name);
            let legacy = self.legacy_draft_body_path(&meta.file_name);
            // Only the first record may adopt the shared legacy body.
            let path = if hashed.is_file() {
                hashed
            } else if legacy.is_file() && !claimed_paths.contains(&legacy) {
                legacy
            } else {
                continue;
            };
            if is_symlink_path(&path) {
                continue;
            }
            claimed_paths.insert(path.clone());
            let read = read_note_file(&path);
            if read.load_error.is_some() {
                self.log_line(&format!(
                    "list_drafts: skipped unreadable draft body {}",
                    path.display()
                ));
                continue;
            }
            let content_hash = if meta.content_hash.is_empty() {
                fnv1a_hex(read.content.as_bytes())
            } else {
                meta.content_hash.clone()
            };
            drafts.push(Draft {
                file_name: meta.file_name.clone(),
                folder: meta.folder.clone(),
                content: read.content,
                saved_at: meta.saved_at.clone(),
                base_hash: meta.base_hash.clone(),
                content_hash,
            });
        }
        // Orphan legacy bodies are recovered as root drafts; a
        // hashed orphan cannot be attributed and is skipped.
        if let Ok(entries) = fs::read_dir(self.drafts_dir()) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() || is_symlink_path(&path) || claimed_paths.contains(&path) {
                    continue;
                }
                let Some(raw_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if is_hashed_draft_name(raw_name) {
                    continue;
                }
                let Some(file_name) = raw_name.strip_suffix(".draft") else {
                    continue;
                };
                if !is_safe_bare_md_name(file_name) {
                    continue;
                }
                let read = read_note_file(&path);
                if read.load_error.is_some() {
                    self.log_line(&format!(
                        "list_drafts: skipped unreadable orphan draft body {}",
                        path.display()
                    ));
                    continue;
                }
                let saved_at = entry
                    .metadata()
                    .ok()
                    .and_then(|meta| meta.modified().ok())
                    .map(|time| moment_of(time).rfc3339())
                    .unwrap_or_default();
                drafts.push(Draft {
                    file_name: file_name.to_string(),
                    folder: String::new(),
                    content_hash: fnv1a_hex(read.content.as_bytes()),
                    content: read.content,
                    saved_at,
                    base_hash: String::new(),
                });
            }
        }
        drafts.sort_by(|a, b| {
            let key = |draft: &Draft| Moment::parse_rfc3339(&draft.saved_at).unwrap_or(Moment(0));
            key(b)
                .cmp(&key(a))
                .then_with(|| a.file_name.cmp(&b.file_name))
        });
        drafts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn drafts_round_trip() {
        let scratch = Scratch::new("drafts-round-trip");
        let store = Store::for_test(scratch.path());
        let name = "draft-note.md";
        store
            .save_draft("Work", name, "parked text", "abc123")
            .unwrap();
        let drafts = store.drafts();
        let draft = drafts.iter().find(|d| d.file_name == name).unwrap();
        assert_eq!(draft.content, "parked text");
        assert_eq!(draft.folder, "Work");
        assert_eq!(draft.base_hash, "abc123");
        assert_eq!(draft.content_hash, fnv1a_hex(b"parked text"));
        let cleared = store
            .clear_draft("Work", name, &fnv1a_hex(b"parked text"))
            .unwrap();
        assert!(cleared, "a matching hash must clear the draft");
        assert!(store.drafts().iter().all(|d| d.file_name != name));
    }

    #[test]
    fn draft_clear_is_guarded_by_content_hash() {
        let scratch = Scratch::new("draft-clear-guard");
        let store = Store::for_test(scratch.path());
        let name = "guarddraft.md";
        store
            .save_draft("Work", name, "newest parked text", "base")
            .unwrap();
        let cleared = store
            .clear_draft("Work", name, &fnv1a_hex(b"older text"))
            .unwrap();
        assert!(!cleared, "a stale hash must not clear the draft");
        assert!(store.drafts().iter().any(|d| d.file_name == name));
        let cleared = store
            .clear_draft("Work", name, &fnv1a_hex(b"newest parked text"))
            .unwrap();
        assert!(cleared, "the matching hash clears the draft");
        assert!(store.drafts().iter().all(|d| d.file_name != name));
    }

    #[test]
    fn save_note_clears_the_notes_draft() {
        let scratch = Scratch::new("save-clears-draft");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "draft clearing").unwrap();
        store
            .save_draft("", &note.file_name, "parked", "base")
            .unwrap();
        assert!(store.drafts().iter().any(|d| d.file_name == note.file_name));
        store
            .save_note("", &note.file_name, "landed", None, false)
            .unwrap();
        assert!(
            store.drafts().iter().all(|d| d.file_name != note.file_name),
            "a landed save clears the note's draft itself"
        );
    }

    #[test]
    fn list_drafts_adopts_a_legacy_body_only_once() {
        let scratch = Scratch::new("drafts-legacy-adopt");
        let store = Store::for_test(scratch.path());
        let name = "legacyadopt.md";
        fs::create_dir_all(store.drafts_dir()).unwrap();
        fs::write(store.legacy_draft_body_path(name), "shared legacy text").unwrap();
        let mut metas = registries::read_drafts(&store.drafts_registry_path());
        for folder in ["Work", ""] {
            metas.push(DraftEntry {
                file_name: name.to_string(),
                folder: folder.to_string(),
                saved_at: "2026-01-01T00:00:00+00:00".to_string(),
                base_hash: String::new(),
                content_hash: String::new(),
            });
        }
        registries::write_drafts(&store.drafts_registry_path(), &metas).unwrap();
        let drafts = store.drafts();
        let hits: Vec<&Draft> = drafts.iter().filter(|d| d.file_name == name).collect();
        assert_eq!(hits.len(), 1, "the legacy body is offered once: {hits:?}");
        assert_eq!(hits[0].content, "shared legacy text");
    }

    #[test]
    fn a_corrupt_drafts_registry_salvages_and_orphans_recover() {
        let scratch = Scratch::new("drafts-corrupt");
        let store = Store::for_test(scratch.path());
        fs::create_dir_all(store.drafts_dir()).unwrap();
        // One whole record, one broken, in a damaged envelope.
        fs::write(
            store.drafts_registry_path(),
            "{\"version\":1,\"entries\":[{\"fileName\":\"kept.md\",\"folder\":\"\",\"savedAt\":\"2026-01-01T00:00:00+00:00\",\"baseHash\":\"\",\"contentHash\":\"\"},{\"fileName\":42}]}",
        )
        .unwrap();
        fs::write(store.draft_body_path("", "kept.md"), "kept draft").unwrap();
        // An orphan legacy body with no record at all.
        fs::write(store.legacy_draft_body_path("orphan.md"), "orphan draft").unwrap();
        let drafts = store.drafts();
        assert!(
            drafts
                .iter()
                .any(|d| d.file_name == "kept.md" && d.content == "kept draft")
        );
        assert!(
            drafts
                .iter()
                .any(|d| d.file_name == "orphan.md" && d.folder.is_empty()),
            "{drafts:?}"
        );
    }

    #[test]
    fn retag_draft_keeps_the_newer_draft_and_carries_a_legacy_body() {
        let scratch = Scratch::new("draft-retag");
        let store = Store::for_test(scratch.path());
        // A newer draft under the new identity survives the retag.
        store
            .save_draft("", "old.md", "older parked", "base")
            .unwrap();
        store
            .save_draft("", "new.md", "newer parked", "base")
            .unwrap();
        store.retag_draft("", "old.md", "", "new.md");
        let drafts = store.drafts();
        let hits: Vec<_> = drafts.iter().filter(|d| d.file_name == "new.md").collect();
        assert_eq!(hits.len(), 1, "{drafts:?}");
        assert_eq!(hits[0].content, "newer parked");
        assert!(drafts.iter().all(|d| d.file_name != "old.md"));
        // A legacy body follows its record to the new name.
        fs::create_dir_all(store.drafts_dir()).unwrap();
        fs::write(store.legacy_draft_body_path("legacy.md"), "legacy parked").unwrap();
        let mut metas = registries::read_drafts(&store.drafts_registry_path());
        metas.push(DraftEntry {
            file_name: "legacy.md".to_string(),
            folder: String::new(),
            saved_at: "2026-01-01T00:00:00+00:00".to_string(),
            base_hash: String::new(),
            content_hash: String::new(),
        });
        registries::write_drafts(&store.drafts_registry_path(), &metas).unwrap();
        store.retag_draft("", "legacy.md", "", "renamed.md");
        let drafts = store.drafts();
        assert!(
            drafts
                .iter()
                .any(|d| d.file_name == "renamed.md" && d.content == "legacy parked"),
            "{drafts:?}"
        );
    }
}
