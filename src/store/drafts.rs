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
use crate::model::names::{
    MAX_DRAFT_BYTES, is_safe_bare_md_name, name_identity, sanitize_bare_md_name,
};
use crate::model::notes::is_safe_folder_label;
use crate::model::notes::{is_symlink_path, list_trash_names, moment_of};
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
    /// note's own when safe, else a safe derived name, so
    /// parking never refuses and loses the text. A derived name
    /// carries a hash of the complete original identity:
    /// mapping every unsafe folder to the root and keeping a
    /// safe name unchanged once made `("", "note.md")` and
    /// `("Work.", "note.md")` share one draft, and sanitised
    /// names collided the same way. Drafts parked under the old
    /// derivation keep their registry records and bodies, so
    /// they are still listed and offered; only new parks use
    /// the hashed name.
    fn draft_identity(&self, folder: &str, file_name: &str) -> (String, String, bool) {
        let name_ok = is_safe_bare_md_name(file_name);
        let folder_ok = is_safe_folder_label(folder);
        if name_ok && folder_ok {
            return (folder.to_string(), file_name.to_string(), false);
        }
        let readable = sanitize_bare_md_name(file_name);
        let stem = readable.strip_suffix(".md").unwrap_or(readable.as_str());
        let prefix: String = stem.chars().take(32).collect();
        let prefix = if prefix.is_empty() {
            "draft"
        } else {
            prefix.as_str()
        };
        let key = format!("{folder}\n{file_name}");
        let derived_name =
            sanitize_bare_md_name(&format!("{prefix}-{}.md", fnv1a_hex(key.as_bytes())));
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
            // The registry hash can describe an older body-write
            // generation (a crash between the body and registry
            // writes leaves newer text under the old hash). Only
            // the bytes that would actually be deleted can
            // authorise a guarded clear; an unreadable or missing
            // body is always kept.
            // Every body the clear would delete must match: the
            // hashed body always, and the shared legacy body
            // when no other folder's record would keep it.
            let hashed = self.draft_body_path(folder, file_name);
            let legacy = self.legacy_draft_body_path(file_name);
            let legacy_kept = registries::read_drafts(&self.drafts_registry_path())
                .iter()
                .any(|m| m.file_name == file_name && m.folder != folder);
            let mut bodies: Vec<PathBuf> = Vec::new();
            if hashed.symlink_metadata().is_ok() {
                bodies.push(hashed);
            }
            if !legacy_kept && legacy.symlink_metadata().is_ok() {
                bodies.push(legacy);
            }
            if bodies.is_empty() {
                return Ok(false);
            }
            for path in &bodies {
                let current_hash = if path.is_file() && !is_symlink_path(path) {
                    read_draft_body(path).map(|content| fnv1a_hex(content.as_bytes()))
                } else {
                    None
                };
                if current_hash.as_deref() != Some(content_hash) {
                    return Ok(false);
                }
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
        // Drafts are parked under their derived identity when
        // the note's own is unsafe; retagging must look there,
        // the same derivation save and clear use.
        let (old_folder_owned, old_name_owned, _) = self.draft_identity(old_folder, old_name);
        let (new_folder_owned, new_name_owned, _) = self.draft_identity(new_folder, new_name);
        let old_folder = old_folder_owned.as_str();
        let old_name = old_name_owned.as_str();
        let new_folder = new_folder_owned.as_str();
        let new_name = new_name_owned.as_str();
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
        // overwritten blindly. When the destination is the newer
        // of the two it survives, with the registry rewritten
        // before the old body is removed. When the old record is
        // newer, keep both drafts instead: deleting the
        // destination body first (the old shape) destroyed the
        // surviving draft whenever the source body was missing
        // or the rename then failed, and renaming cannot
        // atomically replace a live destination on every target.
        // Retagging is best effort; both texts stay offered.
        if let Some(new_at) = metas
            .iter()
            .position(|m| m.file_name == new_name && m.folder == new_folder)
        {
            // Only valid, strictly-ordered timestamps prove the
            // destination newer; damaged/equal keeps both drafts.
            let destination_newer = match (
                Moment::parse_rfc3339(&metas[new_at].saved_at),
                Moment::parse_rfc3339(&metas[old_at].saved_at),
            ) {
                (Some(new), Some(old)) => new > old,
                _ => false,
            };
            if destination_newer {
                metas.remove(old_at);
                if registries::write_drafts(&self.drafts_registry_path(), &metas).is_ok() {
                    let _ = fs::remove_file(self.draft_body_path(old_folder, old_name));
                }
                return;
            }
            return;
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
            && atomic::rename_new_with_retry_locked(&source, &new_body).is_err()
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
        // History/drafts are shared by bare name: another folder's
        // copy may still be recoverable from Trash (collision-
        // suffixed, recorded by original_name). Defer until the
        // last claimant is gone. A trashed file with no registry
        // record claims its name too: the record may be the part
        // that was lost, and the file on disk is still a note
        // that can come back under this name.
        if self.find_note_path(file_name).is_some()
            || self
                .read_trash_entries()
                .iter()
                .any(|e| e.file_name == file_name || e.original_name == file_name)
            || list_trash_names(&self.trash_dir()).contains(&name_identity(file_name))
        {
            return;
        }
        let mut metas = registries::read_drafts(&self.drafts_registry_path());
        let doomed: Vec<DraftEntry> = metas
            .iter()
            .filter(|m| m.file_name == file_name)
            .cloned()
            .collect();
        if !doomed.is_empty() {
            metas.retain(|m| m.file_name != file_name);
            // Registry first, bodies only once it lands: if the
            // write fails the records still name these bodies,
            // and deleting them would destroy drafts the
            // registry still offers. History is kept too, so a
            // later call can finish the whole removal.
            if let Err(cause) = registries::write_drafts(&self.drafts_registry_path(), &metas) {
                self.log_line(&format!(
                    "remove_history_and_drafts {file_name}: drafts registry write failed ({}); draft bodies and history kept",
                    cause.message
                ));
                return;
            }
            for meta in &doomed {
                let _ = fs::remove_file(self.draft_body_path(&meta.folder, file_name));
            }
        }
        let _ = fs::remove_file(self.legacy_draft_body_path(file_name));
        let _ = fs::remove_dir_all(self.history_dir().join(file_name));
    }

    /// Every parked draft, newest first by the moment itself.
    /// A body that cannot be read is skipped, never offered empty.
    pub fn drafts(&self) -> Vec<Draft> {
        let _guard = self.lock_registry();
        self.adopt_orphan_draft_bodies_locked();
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
            // The hash of the body actually read, never the
            // registry's: after a crash between the body and
            // registry writes the registry hash describes older
            // text, and a clear guarded by it must not pass.
            let content_hash = fnv1a_hex(content.as_bytes());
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
        let mut metas = registries::read_drafts(&store.drafts_registry_path());
        for meta in &mut metas {
            meta.saved_at = if meta.file_name == "old.md" {
                "2026-01-01T00:00:00+00:00".to_string()
            } else {
                "2026-02-01T00:00:00+00:00".to_string()
            };
        }
        registries::write_drafts(&store.drafts_registry_path(), &metas).unwrap();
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
mod extra_tests {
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

    #[test]
    fn derived_draft_identities_do_not_collide() {
        let scratch = Scratch::new("draft-derived-unique");
        let store = Store::for_test(scratch.path());
        let root = store
            .save_draft_parked("", "shared.md", "root text", "")
            .unwrap();
        let work = store
            .save_draft_parked("Work.", "shared.md", "work text", "")
            .unwrap();
        let other = store
            .save_draft_parked("Other.", "shared.md", "other text", "")
            .unwrap();
        assert!(!root.derived);
        assert!(work.derived && other.derived);
        assert_ne!(root.file_name, work.file_name);
        assert_ne!(work.file_name, other.file_name);
        assert!(is_safe_bare_md_name(&work.file_name));
        assert!(is_safe_bare_md_name(&other.file_name));

        // These sanitize to the same readable prefix, but remain
        // distinct drafts.
        let first = store
            .save_draft_parked("", "a|b.md", "first sanitized", "")
            .unwrap();
        let second = store
            .save_draft_parked("", "a?b.md", "second sanitized", "")
            .unwrap();
        assert_ne!(first.file_name, second.file_name);

        let drafts = store.drafts();
        for content in [
            "root text",
            "work text",
            "other text",
            "first sanitized",
            "second sanitized",
        ] {
            assert!(drafts.iter().any(|d| d.content == content), "{drafts:?}");
        }
    }

    #[test]
    fn a_draft_parked_under_the_old_derivation_is_still_offered() {
        let scratch = Scratch::new("draft-derived-legacy");
        let store = Store::for_test(scratch.path());
        // The pre-hash derivation parked ("Work.", "shared.md")
        // as the root draft "shared.md": that record and body
        // must survive the identity change, still listed.
        store
            .save_draft("", "shared.md", "old derived text", "")
            .unwrap();
        let drafts = store.drafts();
        assert!(
            drafts
                .iter()
                .any(|d| d.file_name == "shared.md" && d.content == "old derived text"),
            "{drafts:?}"
        );
        // A new park for the unsafe identity lands beside it,
        // never over it.
        store
            .save_draft("Work.", "shared.md", "new derived text", "")
            .unwrap();
        let drafts = store.drafts();
        assert!(drafts.iter().any(|d| d.content == "old derived text"));
        assert!(drafts.iter().any(|d| d.content == "new derived text"));
    }

    #[test]
    fn clear_guard_uses_the_body_after_a_partial_registry_update() {
        let scratch = Scratch::new("draft-clear-current-body");
        let store = Store::for_test(scratch.path());
        let name = "partial-registry.md";
        store
            .save_draft("Work", name, "registry generation", "base")
            .unwrap();
        let stale_hash = fnv1a_hex(b"registry generation");

        // Simulate a crash after the body write but before the
        // registry write: the registry still holds stale_hash.
        fs::write(store.draft_body_path("Work", name), "newer body generation").unwrap();
        assert!(!store.clear_draft("Work", name, &stale_hash).unwrap());

        let draft = store
            .drafts()
            .into_iter()
            .find(|d| d.file_name == name)
            .unwrap();
        assert_eq!(draft.content, "newer body generation");
        assert_eq!(draft.content_hash, fnv1a_hex(b"newer body generation"));
        assert!(
            store
                .clear_draft("Work", name, &draft.content_hash)
                .unwrap()
        );
        assert!(store.drafts().iter().all(|d| d.file_name != name));
    }

    #[test]
    fn retag_with_a_missing_source_preserves_the_destination() {
        let scratch = Scratch::new("draft-retag-missing-source");
        let store = Store::for_test(scratch.path());
        store
            .save_draft("", "old.md", "missing source", "")
            .unwrap();
        store
            .save_draft("", "new.md", "destination survives", "")
            .unwrap();

        // Make the old record deterministically newer, selecting
        // the replacement branch that used to delete the
        // destination body first.
        let mut metas = registries::read_drafts(&store.drafts_registry_path());
        for meta in &mut metas {
            meta.saved_at = match meta.file_name.as_str() {
                "old.md" => "2026-02-01T00:00:00+00:00".to_string(),
                "new.md" => "2026-01-01T00:00:00+00:00".to_string(),
                _ => meta.saved_at.clone(),
            };
        }
        registries::write_drafts(&store.drafts_registry_path(), &metas).unwrap();
        fs::remove_file(store.draft_body_path("", "old.md")).unwrap();

        store.retag_draft("", "old.md", "", "new.md");
        assert_eq!(
            fs::read_to_string(store.draft_body_path("", "new.md")).unwrap(),
            "destination survives"
        );
        let drafts = store.drafts();
        assert!(
            drafts
                .iter()
                .any(|d| d.file_name == "new.md" && d.content == "destination survives"),
            "{drafts:?}"
        );
        let metas = registries::read_drafts(&store.drafts_registry_path());
        assert!(metas.iter().any(|m| m.file_name == "old.md"));
        assert!(metas.iter().any(|m| m.file_name == "new.md"));
    }

    #[test]
    fn retag_keeps_both_when_timestamps_damaged_or_tied() {
        let scratch = Scratch::new("draft-retag-unresolved-time");
        let store = Store::for_test(scratch.path());
        for (name, content) in [
            ("old-broken.md", "broken source"),
            ("new-broken.md", "broken destination"),
            ("old-tied.md", "tied source"),
            ("new-tied.md", "tied destination"),
        ] {
            store.save_draft("", name, content, "").unwrap();
        }
        let mut metas = registries::read_drafts(&store.drafts_registry_path());
        for meta in &mut metas {
            meta.saved_at = match meta.file_name.as_str() {
                "old-broken.md" => "damaged".to_string(),
                _ => "2026-01-01T00:00:00+00:00".to_string(),
            };
        }
        registries::write_drafts(&store.drafts_registry_path(), &metas).unwrap();
        store.retag_draft("", "old-broken.md", "", "new-broken.md");
        store.retag_draft("", "old-tied.md", "", "new-tied.md");
        let drafts = store.drafts();
        for content in [
            "broken source",
            "broken destination",
            "tied source",
            "tied destination",
        ] {
            assert!(
                drafts.iter().any(|d| d.content == content),
                "{content}: {drafts:?}"
            );
        }
    }

    #[test]
    fn permanent_delete_preserves_other_folders_trashed_draft() {
        let scratch = Scratch::new("draft-delete-trash-claimant");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("Work").unwrap());
        let name = "shared-delete.md";
        fs::write(store.notes_dir().join(name), "root note").unwrap();
        fs::write(store.notes_dir().join("Work").join(name), "work note").unwrap();
        store
            .save_draft("Work", name, "sole unsaved work text", "")
            .unwrap();
        assert!(store.delete_note("", name).unwrap());
        assert!(store.delete_note("Work", name).unwrap());
        assert!(store.delete_permanent_pinned(name, None).unwrap());
        assert!(
            store
                .drafts()
                .iter()
                .any(|d| d.folder == "Work" && d.content == "sole unsaved work text"),
            "surviving Work draft kept"
        );
    }

    #[test]
    fn retag_never_clobbers_an_unregistered_body_at_the_new_identity() {
        let scratch = Scratch::new("draft-retag-planted");
        let store = Store::for_test(scratch.path());
        store
            .save_draft("", "old.md", "parked text", "base")
            .unwrap();
        // A body no registry record claims sits at the new
        // identity (a crash between body and registry writes).
        let planted = store.draft_body_path("", "new.md");
        fs::write(&planted, "unregistered text").unwrap();
        store.retag_draft("", "old.md", "", "new.md");
        assert_eq!(
            fs::read_to_string(&planted).unwrap(),
            "unregistered text",
            "the planted body survives the retag"
        );
        assert_eq!(
            fs::read_to_string(store.draft_body_path("", "old.md")).unwrap(),
            "parked text",
            "the retagged draft keeps its body under the old identity"
        );
        let metas = registries::read_drafts(&store.drafts_registry_path());
        assert!(
            metas.iter().any(|m| m.file_name == "old.md"),
            "registry still names the old identity: {metas:?}"
        );
    }

    #[test]
    fn remove_history_and_drafts_defers_for_an_unregistered_trashed_file() {
        let scratch = Scratch::new("draft-remove-unregistered-trash");
        let store = Store::for_test(scratch.path());
        store
            .save_draft("", "gone.md", "parked text", "base")
            .unwrap();
        assert!(
            store
                .snapshot_revision("gone.md", "old version", true)
                .is_none()
        );
        // In Trash on disk, but no trash.json record claims it.
        fs::create_dir_all(store.trash_dir()).unwrap();
        fs::write(store.trash_dir().join("gone.md"), "trashed text").unwrap();
        store.remove_history_and_drafts("gone.md");
        assert!(
            store.draft_body_path("", "gone.md").is_file(),
            "draft kept while the unregistered trashed note can return"
        );
        assert!(
            store.history_dir().join("gone.md").is_dir(),
            "history kept while the unregistered trashed note can return"
        );
        // Once the last claimant is gone the removal proceeds.
        fs::remove_file(store.trash_dir().join("gone.md")).unwrap();
        store.remove_history_and_drafts("gone.md");
        assert!(!store.draft_body_path("", "gone.md").exists());
        assert!(!store.history_dir().join("gone.md").exists());
    }

    #[test]
    fn remove_history_and_drafts_keeps_bodies_when_the_registry_write_fails() {
        let scratch = Scratch::new("draft-remove-write-fails");
        let store = Store::for_test(scratch.path());
        store
            .save_draft("", "gone.md", "parked text", "base")
            .unwrap();
        assert!(
            store
                .snapshot_revision("gone.md", "old version", true)
                .is_none()
        );
        // A read-only registry refuses the rewrite.
        let registry = store.drafts_registry_path();
        let mut permissions = fs::metadata(&registry).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&registry, permissions).unwrap();
        store.remove_history_and_drafts("gone.md");
        assert_eq!(
            fs::read_to_string(store.draft_body_path("", "gone.md")).unwrap(),
            "parked text",
            "body kept: the registry still offers this draft"
        );
        assert!(
            store.history_dir().join("gone.md").is_dir(),
            "history kept for a later retry"
        );
        #[allow(clippy::permissions_set_readonly_false)]
        fs::set_permissions(&registry, {
            let mut permissions = fs::metadata(&registry).unwrap().permissions();
            permissions.set_readonly(false);
            permissions
        })
        .unwrap();
    }
}
