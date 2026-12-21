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
use crate::model::names::{MAX_DRAFT_BYTES, is_safe_bare_md_name, sanitize_bare_md_name};
use crate::model::notes::is_safe_folder_label;
use crate::model::notes::{is_symlink_path, moment_of};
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
    /// Recovered from an unregistered body (a crash between the
    /// body and registry writes): offered as a new note, since
    /// the note it belonged to is unknown.
    pub recovered_orphan: bool,
}

/// Where a parked draft landed. When the note's own name or
/// folder is unsafe, the draft is parked under a safe derived
/// name instead of being refused and losing the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftParkOutcome {
    pub folder: String,
    pub file_name: String,
    pub derived: bool,
}

/// True for a draft body name in the hashed shape: 16 hex
/// characters and `.draft`.
pub(crate) fn is_hashed_draft_name(raw_name: &str) -> bool {
    match raw_name.strip_suffix(".draft") {
        Some(stem) => stem.len() == 16 && stem.chars().all(|c| c.is_ascii_hexdigit()),
        None => false,
    }
}

/// Read a draft body up to the draft cap (past the note cap, so
/// over-cap parked text is still offered). `None` when it
/// cannot be read or is past even the draft cap.
fn read_draft_body(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_DRAFT_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_DRAFT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_DRAFT_BYTES {
        return None;
    }
    Some(crate::model::decode::decode_note_bytes(&bytes).0)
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

    /// The identity a draft for this note is parked under: the
    /// note's own when safe, else a safe derived name in the
    /// root, so parking never refuses and loses the text.
    fn draft_identity(&self, folder: &str, file_name: &str) -> (String, String, bool) {
        let name_ok = is_safe_bare_md_name(file_name);
        let folder_ok = is_safe_folder_label(folder);
        if name_ok && folder_ok {
            return (folder.to_string(), file_name.to_string(), false);
        }
        let derived_name = if name_ok {
            file_name.to_string()
        } else {
            sanitize_bare_md_name(file_name)
        };
        let derived_folder = if folder_ok {
            folder.to_string()
        } else {
            String::new()
        };
        (derived_folder, derived_name, true)
    }

    /// Park a draft: body first, registry second, so a crash
    /// between them still leaves recoverable text (adopted on
    /// the next open). An unsafe name or folder parks under a
    /// safe derived name; content past the note cap still parks
    /// up to the draft cap.
    pub fn save_draft_parked(
        &self,
        folder: &str,
        file_name: &str,
        content: &str,
        base_hash: &str,
    ) -> Result<DraftParkOutcome> {
        self.check_top_dirs()?;
        if content.len() > MAX_DRAFT_BYTES {
            return Err(Error::new(Kind::TooLarge, "Draft is too large to save."));
        }
        let (folder, file_name, derived) = self.draft_identity(folder, file_name);
        let _guard = self.lock_registry();
        let content_hash = fnv1a_hex(content.as_bytes());
        atomic::write_with_budget(
            &self.draft_body_path(&folder, &file_name),
            content.as_bytes(),
            atomic::RENAME_BUDGET_LOCKED_MS,
        )?;
        let Some(mut metas) = registries::read_drafts_checked(&self.drafts_registry_path()) else {
            // The body is parked; rewriting a corrupt registry
            // from an empty list would orphan every other draft.
            // The unregistered body is adopted as a recovered
            // draft on the next listing.
            return Err(Error::new(
                Kind::Corrupt,
                "The drafts file could not be read, so the draft was parked without updating it.",
            ));
        };
        metas.retain(|m| !(m.file_name == file_name && m.folder == folder));
        metas.push(DraftEntry {
            file_name: file_name.clone(),
            folder: folder.clone(),
            saved_at: Moment::now().rfc3339(),
            base_hash: base_hash.to_string(),
            content_hash,
        });
        registries::write_drafts(&self.drafts_registry_path(), &metas)?;
        Ok(DraftParkOutcome {
            folder,
            file_name,
            derived,
        })
    }

    /// Park a draft. See [`Store::save_draft_parked`].
    pub fn save_draft(
        &self,
        folder: &str,
        file_name: &str,
        content: &str,
        base_hash: &str,
    ) -> Result<bool> {
        self.save_draft_parked(folder, file_name, content, base_hash)
            .map(|_| true)
    }

    /// Clear a draft, guarded by content hash: it is deleted only
    /// when the stored hash equals the one passed, so a late clear
    /// cannot delete a newer draft. An empty hash clears
    /// unconditionally. Returns false when the guard kept it.
    pub fn clear_draft(&self, folder: &str, file_name: &str, content_hash: &str) -> Result<bool> {
        let (folder_owned, file_name_owned, _) = self.draft_identity(folder, file_name);
        let folder = folder_owned.as_str();
        let file_name = file_name_owned.as_str();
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
                        read_draft_body(&path).map(|content| fnv1a_hex(content.as_bytes()))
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
        // the older body goes. The registry is rewritten first:
        // a body deleted before a failed registry write would
        // leave a record naming text that no longer exists.
        if let Some(new_at) = metas
            .iter()
            .position(|m| m.file_name == new_name && m.folder == new_folder)
        {
            let moment = |m: &DraftEntry| Moment::parse_rfc3339(&m.saved_at).unwrap_or(Moment(0));
            if moment(&metas[new_at]) >= moment(&metas[old_at]) {
                metas.remove(old_at);
                if registries::write_drafts(&self.drafts_registry_path(), &metas).is_ok() {
                    let _ = fs::remove_file(self.draft_body_path(old_folder, old_name));
                }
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
        self.adopt_orphan_draft_bodies();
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
            let Some(content) = read_draft_body(&path) else {
                self.log_line(&format!(
                    "list_drafts: skipped unreadable draft body {}",
                    path.display()
                ));
                continue;
            };
            let content_hash = if meta.content_hash.is_empty() {
                fnv1a_hex(content.as_bytes())
            } else {
                meta.content_hash.clone()
            };
            drafts.push(Draft {
                file_name: meta.file_name.clone(),
                folder: meta.folder.clone(),
                content,
                saved_at: meta.saved_at.clone(),
                base_hash: meta.base_hash.clone(),
                content_hash,
                recovered_orphan: false,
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
                let Some(content) = read_draft_body(&path) else {
                    self.log_line(&format!(
                        "list_drafts: skipped unreadable orphan draft body {}",
                        path.display()
                    ));
                    continue;
                };
                let saved_at = entry
                    .metadata()
                    .ok()
                    .and_then(|meta| meta.modified().ok())
                    .map(|time| moment_of(time).rfc3339())
                    .unwrap_or_default();
                drafts.push(Draft {
                    file_name: file_name.to_string(),
                    folder: String::new(),
                    content_hash: fnv1a_hex(content.as_bytes()),
                    content,
                    saved_at,
                    base_hash: String::new(),
                    recovered_orphan: file_name.starts_with("recovered-"),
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
        // The draft holds exactly what the save lands: the
        // draft-first park wrote these bytes, so the landed
        // save clears it.
        store
            .save_draft("", &note.file_name, "landed", "base")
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
    fn save_note_keeps_a_draft_parked_after_it() {
        let scratch = Scratch::new("save-keeps-newer-draft");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "newer draft").unwrap();
        // Window A parks newer text; window B's save lands older
        // text. The parked draft is the only copy of A's text and
        // must survive B's save.
        store
            .save_draft("", &note.file_name, "newer parked text", "base")
            .unwrap();
        store
            .save_note("", &note.file_name, "older landed text", None, false)
            .unwrap();
        assert!(
            store.drafts().iter().any(|d| d.file_name == note.file_name),
            "a draft parked after the save is never cleared by it"
        );
        let draft = store
            .drafts()
            .into_iter()
            .find(|d| d.file_name == note.file_name)
            .unwrap();
        assert_eq!(draft.content, "newer parked text");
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

#[cfg(test)]
mod lane_a_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn crash_between_body_and_registry_recovers_the_draft() {
        let scratch = Scratch::new("draft-orphan-adopt");
        let store = Store::for_test(scratch.path());
        // Body written, registry never updated: the power-cut case.
        fs::create_dir_all(store.drafts_dir()).unwrap();
        let body = store.draft_body_path("", "lost.md");
        fs::write(&body, "text that must survive").unwrap();
        // Reopen: adoption happens at open, never a sweep-delete.
        let store = Store::for_test(scratch.path());
        let drafts = store.drafts();
        let recovered = drafts
            .iter()
            .find(|d| d.content == "text that must survive")
            .expect("orphan draft offered");
        assert!(recovered.recovered_orphan, "{recovered:?}");
        // Clearing the recovered draft removes it.
        assert!(
            store
                .clear_draft("", &recovered.file_name, &recovered.content_hash)
                .unwrap()
        );
        assert!(store.drafts().is_empty());
    }

    #[test]
    fn unsafe_identity_parks_under_a_derived_name() {
        let scratch = Scratch::new("draft-derived");
        let store = Store::for_test(scratch.path());
        let outcome = store
            .save_draft_parked("Work.", "CON.md", "parked anyway", "base")
            .unwrap();
        assert!(outcome.derived);
        assert!(is_safe_bare_md_name(&outcome.file_name));
        let drafts = store.drafts();
        assert!(
            drafts.iter().any(|d| d.content == "parked anyway"),
            "{drafts:?}"
        );
        // The old entry point also parks instead of refusing.
        assert!(store.save_draft("", "a|b.md", "also parked", "").unwrap());
        assert!(store.drafts().iter().any(|d| d.content == "also parked"));
    }
}
