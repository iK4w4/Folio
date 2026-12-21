//! Archive: notes hidden from the main scope without deleting
//! them. Archived notes live in a real `Notes/Archive/` folder,
//! so 2.0.4 lists, backs up and restores them as ordinary notes
//! and nothing breaks on a downgrade. Unarchiving moves a note
//! back; name collisions suffix, never overwrite.

use crate::error::Result;
use crate::model::names::ARCHIVE_FOLDER;
use crate::model::notes::{FolderInfo, Note};
use crate::store::Store;

/// Which notes a listing or search covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteScope {
    /// Everything except the Archive.
    Main,
    /// Only the Archive.
    Archived,
    /// Main and Archive together.
    All,
    /// One folder by label (empty for the root).
    Folder(String),
}

impl NoteScope {
    pub fn includes(&self, note: &Note) -> bool {
        match self {
            NoteScope::Main => !note.is_archived(),
            NoteScope::Archived => note.is_archived(),
            NoteScope::All => true,
            NoteScope::Folder(folder) => &note.folder == folder,
        }
    }
}

impl Store {
    /// Is this folder label the Archive?
    pub fn is_archive_folder(folder: &str) -> bool {
        folder.eq_ignore_ascii_case(ARCHIVE_FOLDER)
    }

    /// Move notes into the Archive. Returns how many moved;
    /// notes already archived or missing are skipped, and a
    /// name collision in the Archive suffixes the incoming note.
    pub fn archive_notes(&self, notes: &[(String, String)]) -> Result<usize> {
        self.check_top_dirs()?;
        let movable: Vec<(String, String)> = notes
            .iter()
            .filter(|(folder, _)| !Self::is_archive_folder(folder))
            .cloned()
            .collect();
        if movable.is_empty() {
            return Ok(0);
        }
        // The Archive is a registered folder like any other, so
        // it survives empty and 2.0.4 shows it normally.
        match self.create_folder(ARCHIVE_FOLDER) {
            Ok(_) => {}
            Err(cause) if cause.kind == crate::error::Kind::NameExists => {}
            Err(cause) => return Err(cause),
        }
        let before = self.scan_archived_notes()?.len();
        self.move_notes(&movable, ARCHIVE_FOLDER)?;
        let after = self.scan_archived_notes()?.len();
        Ok(after.saturating_sub(before))
    }

    /// Move archived notes back to a folder (empty for the
    /// root). Returns how many moved.
    pub fn unarchive_notes(&self, file_names: &[String], dest_folder: &str) -> Result<usize> {
        self.check_top_dirs()?;
        if Self::is_archive_folder(dest_folder) {
            return Ok(0);
        }
        let notes: Vec<(String, String)> = file_names
            .iter()
            .map(|name| (ARCHIVE_FOLDER.to_string(), name.clone()))
            .collect();
        if notes.is_empty() {
            return Ok(0);
        }
        let before = self.scan_archived_notes()?.len();
        self.move_notes(&notes, dest_folder)?;
        let after = self.scan_archived_notes()?.len();
        Ok(before.saturating_sub(after))
    }

    /// Notes in one scope, newest created first (scan order).
    pub fn notes_for_scope(&self, scope: &NoteScope) -> Result<Vec<Note>> {
        Ok(self
            .scan_notes()?
            .into_iter()
            .filter(|note| scope.includes(note))
            .collect())
    }

    /// The main library: everything except the Archive.
    pub fn scan_notes_excluding_archive(&self) -> Result<Vec<Note>> {
        self.notes_for_scope(&NoteScope::Main)
    }

    /// Only the archived notes.
    pub fn scan_archived_notes(&self) -> Result<Vec<Note>> {
        self.notes_for_scope(&NoteScope::Archived)
    }

    /// Folders for the main scope: the Archive is not one of
    /// them (it has its own scope).
    pub fn folders_excluding_archive(&self) -> Result<Vec<FolderInfo>> {
        Ok(self
            .folders()?
            .into_iter()
            .filter(|folder| !Self::is_archive_folder(&folder.name))
            .collect())
    }

    /// Search one scope, ranked by the search model. Archived
    /// notes never leak into a main-scope search.
    pub fn search_notes(&self, query: &str, scope: &NoteScope) -> Result<Vec<Note>> {
        let notes = self.notes_for_scope(scope)?;
        if query.trim().is_empty() {
            return Ok(notes);
        }
        let docs: Vec<crate::model::search::Doc> = notes
            .iter()
            .map(|note| {
                crate::model::search::Doc::new(
                    crate::model::display::title(&note.content),
                    note.folder.clone(),
                    note.content.clone(),
                    note.modified,
                    note.file_name.clone(),
                )
            })
            .collect();
        let ranked = crate::model::search::search(&docs, query);
        Ok(ranked
            .into_iter()
            .filter_map(|(at, _)| notes.get(at).cloned())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;
    use std::fs;

    #[test]
    fn archive_hides_from_main_and_unarchive_restores() {
        let scratch = Scratch::new("archive-round-trip");
        let store = Store::for_test(scratch.path());
        let keep = store.create_note("", "keep visible").unwrap();
        let hide = store.create_note("", "hide me").unwrap();
        assert_eq!(
            store
                .archive_notes(&[(String::new(), hide.file_name.clone())])
                .unwrap(),
            1
        );
        // A real folder on disk: 2.0.4 sees an ordinary note.
        assert!(
            store
                .notes_dir()
                .join("Archive")
                .join(&hide.file_name)
                .is_file()
        );
        let main = store.scan_notes_excluding_archive().unwrap();
        assert_eq!(main.len(), 1);
        assert_eq!(main[0].file_name, keep.file_name);
        let archived = store.scan_archived_notes().unwrap();
        assert_eq!(archived.len(), 1);
        assert!(archived[0].is_archived());
        // Search scopes do not leak.
        assert!(
            store
                .search_notes("hide", &NoteScope::Main)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .search_notes("hide", &NoteScope::Archived)
                .unwrap()
                .len(),
            1
        );
        assert!(
            !store
                .folders_excluding_archive()
                .unwrap()
                .iter()
                .any(|f| f.name == "Archive")
        );
        // Backup still holds the archived note.
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let backup = fs::read_to_string(store.backup_path()).unwrap();
        assert!(backup.contains("hide me"), "{backup}");
        assert!(backup.contains("FOLDER: Archive"), "{backup}");
        // Unarchive back to the root.
        assert_eq!(
            store
                .unarchive_notes(std::slice::from_ref(&hide.file_name), "")
                .unwrap(),
            1
        );
        assert_eq!(store.scan_notes_excluding_archive().unwrap().len(), 2);
        assert!(store.scan_archived_notes().unwrap().is_empty());
    }
}
