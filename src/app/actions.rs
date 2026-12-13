//! What the window does when a control is used: opening, saving, deleting,
//! moving, exporting. Every file change goes through the store; this file
//! keeps the window's state honest around it.

use std::sync::Arc;

use crate::app::state::*;
use crate::error::{Error, Kind};
use crate::model::display;
use crate::model::history::Kind as EditKind;
use crate::store::Store;
use crate::sys::shell;

pub struct Actions<'a> {
    pub state: &'a mut State,
    pub store: &'a Arc<Store>,
}

impl<'a> Actions<'a> {
    pub fn notice(&mut self, title: &str, error: &Error) {
        self.state.dialog = Some(Dialog::Notice {
            title: title.to_string(),
            message: plain_error(error),
        });
    }

    /// Reload notes, trash and folders from disk, keeping the selection
    /// where it still exists.
    pub fn refresh(&mut self) {
        match self.store.scan_notes() {
            Ok(notes) => {
                self.state.notes = notes;
                self.state.list_error = None;
            }
            Err(error) => {
                self.state.list_error = Some(plain_error(&error));
            }
        }
        if let Ok(trash) = self.store.scan_trash() {
            self.state.trash = trash;
        }
        if let Ok(folders) = self.store.folders() {
            self.state.folders = folders;
        }
        self.ensure_selection();
    }

    pub fn visible_notes(&self) -> Vec<usize> {
        visible_indices(self.state)
    }

    pub fn ensure_selection(&mut self) {
        let visible = self.visible_notes();
        let pool = if self.state.scope == Scope::Trash {
            &self.state.trash
        } else {
            &self.state.notes
        };
        let still = self.state.selected.as_ref().is_some_and(|(f, n)| {
            visible
                .iter()
                .any(|&i| &pool[i].folder == f && &pool[i].file_name == n)
        });
        if !still {
            self.state.selected = visible.first().map(|&i| pool[i].id());
            self.open_selected(false);
        }
    }

    /// Make sure the selected note has a session with its current text.
    pub fn open_selected(&mut self, focus_editor: bool) {
        let Some((folder, name)) = self.state.selected.clone() else {
            return;
        };
        let key = format!("{folder}\n{name}");
        if self.state.sessions.contains_key(&key) {
            // A clean session must not keep showing text the file
            // no longer holds after an external change.
            if self.state.scope != Scope::Trash {
                self.adopt_disk_text(&folder, &name);
            }
        } else {
            let pool = if self.state.scope == Scope::Trash {
                &self.state.trash
            } else {
                &self.state.notes
            };
            if let Some(note) = pool
                .iter()
                .find(|n| n.folder == folder && n.file_name == name)
            {
                let session = NoteSession::new(note);
                self.state.sessions.insert(key, session);
            }
        }
        if focus_editor {
            self.state.focus = Focus::Editor;
        }
    }

    pub fn select(&mut self, folder: String, name: String, focus_editor: bool) {
        self.flush_current();
        self.state.selected = Some((folder, name));
        self.open_selected(focus_editor);
    }

    pub fn set_scope(&mut self, scope: Scope) {
        self.flush_current();
        self.state.scope = scope;
        self.state.list_scroll = 0.0;
        self.ensure_selection();
    }

    /// Save the open note now if it has unsaved text. Draft first, then the
    /// file, as 1.1.0 does, so a crash mid-save still recovers.
    pub fn flush_current(&mut self) {
        let Some((folder, name)) = self.state.selected.clone() else {
            return;
        };
        if self.state.scope == Scope::Trash {
            return;
        }
        self.save_note(&folder, &name, false);
    }

    pub fn save_note(&mut self, folder: &str, name: &str, force: bool) {
        let key = format!("{folder}\n{name}");
        let Some(session) = self.state.sessions.get(&key) else {
            return;
        };
        if session.read_only() || (!force && !session.dirty()) {
            return;
        }
        let text = session.buffer.text().to_string();
        let base = session.base_hash.clone();
        let _ = self.store.save_draft(folder, name, &text, &base);
        match self
            .store
            .save_note(folder, name, &text, Some(&base), force)
        {
            Ok(outcome) => {
                if let Some(session) = self.state.sessions.get_mut(&key) {
                    session.base_hash = outcome.content_hash.clone();
                    session.saved_text = text.clone();
                    session.save = SaveState::Saved;
                    session.dirty_since = None;
                    session.needs_transcode = false;
                }
                if let Some(note) = self
                    .state
                    .notes
                    .iter_mut()
                    .find(|n| n.folder == folder && n.file_name == name)
                {
                    note.content = text;
                    note.content_hash = outcome.content_hash;
                    note.modified_at = outcome.modified_at;
                    note.modified = outcome.modified;
                    note.size_bytes = outcome.size_bytes;
                    note.needs_transcode = false;
                }
                self.store.mark_changed();
            }
            Err(error) => {
                if let Some(session) = self.state.sessions.get_mut(&key) {
                    session.save = match error.kind {
                        Kind::Conflict => SaveState::Conflict,
                        Kind::NotFound => SaveState::Orphan,
                        _ => SaveState::Failed(plain_error(&error)),
                    };
                }
            }
        }
    }

    pub fn new_note(&mut self) {
        self.flush_current();
        let folder = match &self.state.scope {
            Scope::Folder(name) => name.clone(),
            _ => String::new(),
        };
        match self.store.create_note(&folder, "") {
            Ok(note) => {
                if self.state.scope == Scope::Trash {
                    self.state.scope = Scope::All;
                }
                let id = note.id();
                self.refresh();
                self.state.selected = Some(id);
                self.open_selected(true);
            }
            Err(error) => self.notice("New Note Failed", &error),
        }
    }

    pub fn duplicate(&mut self, folder: &str, name: &str) {
        self.flush_current();
        match self.store.duplicate_note(folder, name) {
            Ok(note) => {
                let id = note.id();
                self.refresh();
                self.state.selected = Some(id);
                self.open_selected(true);
            }
            Err(error) => self.notice("Duplicate Failed", &error),
        }
    }

    /// Conflict recovery: take the file on disk, dropping the
    /// edits here. The draft parked by the failed save is cleared.
    pub fn reload_note(&mut self, folder: &str, name: &str) {
        self.refresh();
        let Some(note) = self
            .state
            .notes
            .iter()
            .find(|n| n.folder == folder && n.file_name == name)
            .cloned()
        else {
            self.state.toast("The note is no longer on disk.");
            return;
        };
        let key = format!("{folder}\n{name}");
        if let Some(session) = self.state.sessions.get_mut(&key) {
            let caret = session.buffer.caret().min(note.content.len());
            session.buffer.set_text(&note.content);
            session.buffer.set_selection(caret, caret);
            session.history.reset(&note.content, caret);
            session.base_hash = note.content_hash.clone();
            session.saved_text = note.content.clone();
            session.save = SaveState::Saved;
            session.dirty_since = None;
        }
        let _ = self.store.clear_draft(folder, name, "");
        self.state.toast("Reloaded from disk");
    }

    /// Conflict recovery: write the edits here over the file.
    pub fn overwrite_note(&mut self, folder: &str, name: &str) {
        self.save_note(folder, name, true);
        let key = format!("{folder}\n{name}");
        if self
            .state
            .sessions
            .get(&key)
            .is_some_and(|s| s.save == SaveState::Saved)
        {
            self.state.toast("Saved over the file on disk");
        }
    }

    /// Conflict/orphan recovery: keep the text here as a new note.
    pub fn save_copy(&mut self, folder: &str, name: &str) {
        let key = format!("{folder}\n{name}");
        let Some(text) = self
            .state
            .sessions
            .get(&key)
            .map(|s| s.buffer.text().to_string())
        else {
            return;
        };
        match self.store.create_note(folder, &text) {
            Ok(note) => {
                let id = note.id();
                self.refresh();
                self.state.selected = Some(id);
                self.open_selected(true);
                self.state.toast("Saved as a new note");
            }
            Err(error) => self.notice("Save a Copy Failed", &error),
        }
    }

    pub fn toggle_pin(&mut self, folder: &str, name: &str) {
        let pinned = self
            .state
            .notes
            .iter()
            .find(|n| n.folder == folder && n.file_name == name)
            .is_some_and(|n| n.pinned);
        match self.store.toggle_pin(folder, name, !pinned) {
            Ok(_) => self.refresh(),
            Err(error) => self.notice("Pin Failed", &error),
        }
    }

    pub fn move_note(&mut self, folder: &str, name: &str, dest: &str) {
        self.flush_current();
        match self
            .store
            .move_notes(&[(folder.to_string(), name.to_string())], dest)
        {
            Ok(_) => {
                let session = self.state.sessions.remove(&format!("{folder}\n{name}"));
                self.refresh();
                // Follow the note if it was open and still exists somewhere.
                if self
                    .state
                    .selected
                    .as_ref()
                    .is_some_and(|(f, n)| f == folder && n == name)
                {
                    if let Some(note) = self
                        .state
                        .notes
                        .iter()
                        .find(|n| n.file_name == name && n.folder == dest)
                        .or_else(|| self.state.notes.iter().find(|n| n.file_name == name))
                    {
                        self.state.selected = Some(note.id());
                    }
                    if let (Some(session), Some((f, n))) = (session, self.state.selected.clone()) {
                        self.state.sessions.insert(format!("{f}\n{n}"), session);
                    }
                    self.open_selected(false);
                }
            }
            Err(error) => self.notice("Move Failed", &error),
        }
    }

    pub fn trash_note(&mut self, folder: &str, name: &str) {
        self.flush_current();
        // Choose the neighbour before the list changes.
        let visible = self.visible_notes();
        let neighbour = neighbour_after(&self.state.notes, &visible, folder, name);
        match self.store.delete_note(folder, name) {
            Ok(_) => {
                self.state.sessions.remove(&format!("{folder}\n{name}"));
                self.refresh();
                if let Some(id) = neighbour {
                    if self.state.notes.iter().any(|n| n.id() == id) {
                        self.state.selected = Some(id);
                        self.open_selected(false);
                    }
                }
            }
            Err(error) => self.notice("Delete Failed", &error),
        }
    }

    pub fn restore_note(&mut self, name: &str) {
        match self.store.restore_note(name) {
            Ok(_) => {
                self.refresh();
                if let Some(note) = self.state.notes.iter().find(|n| n.file_name == name) {
                    let id = note.id();
                    self.state.scope = if id.0.is_empty() {
                        Scope::NoFolder
                    } else {
                        Scope::Folder(id.0.clone())
                    };
                    self.state.selected = Some(id);
                    self.open_selected(true);
                }
            }
            Err(error) => self.notice("Restore Failed", &error),
        }
    }

    pub fn delete_forever(&mut self, name: &str) {
        match self.store.delete_permanent(name) {
            Ok(_) => self.refresh(),
            Err(error) => self.notice("Delete Failed", &error),
        }
    }

    pub fn empty_trash(&mut self) {
        match self.store.empty_trash() {
            Ok(_) => self.refresh(),
            Err(error) => self.notice("Empty Trash Failed", &error),
        }
    }

    pub fn export_note(&mut self, folder: &str, name: &str) {
        if !self.flush_for_export(folder, name) {
            return;
        }
        match self.store.export_note(folder, name) {
            Ok(path) => {
                self.state.dialog = Some(Dialog::Notice {
                    title: "Note Exported".into(),
                    message: format!("Saved a copy to:\n{}", path.display()),
                });
            }
            Err(error) => self.notice("Export Failed", &error),
        }
    }

    /// Export reads the file on disk, so the open note's latest
    /// text must land first. False when it could not be saved:
    /// exporting then would silently ship stale text.
    fn flush_for_export(&mut self, folder: &str, name: &str) -> bool {
        if self.state.selected.as_ref() == Some(&(folder.to_string(), name.to_string())) {
            self.flush_current();
            let key = format!("{folder}\n{name}");
            if self.state.sessions.get(&key).is_some_and(|s| s.dirty()) {
                self.state.toast("Save the note first, then export it.");
                return false;
            }
        }
        true
    }

    pub fn download_note(&mut self, folder: &str, name: &str) {
        if !self.flush_for_export(folder, name) {
            return;
        }
        let Some(downloads) = shell::downloads_dir() else {
            self.state.toast("Could not find the Downloads folder.");
            return;
        };
        match self.store.download_note(folder, name, &downloads) {
            Ok(path) => self.state.toast(format!("Saved to {}", path.display())),
            Err(error) => self.notice("Export Failed", &error),
        }
    }

    pub fn copy_markdown(&mut self, folder: &str, name: &str) {
        let text = self
            .state
            .sessions
            .get(&format!("{folder}\n{name}"))
            .map(|s| s.buffer.text().to_string())
            .or_else(|| {
                self.state
                    .notes
                    .iter()
                    .find(|n| n.folder == folder && n.file_name == name)
                    .map(|n| n.content.clone())
            });
        let Some(text) = text else {
            self.state.toast("Note not found.");
            return;
        };
        if crate::sys::clipboard::set_text(&text) {
            self.state.toast("Copied!");
        } else {
            self.state.toast("Could not copy.");
        }
    }

    pub fn repair_name(&mut self, folder: &str, name: &str) {
        match self.store.repair_name(folder, name) {
            Ok(note) => {
                let id = note.id();
                self.refresh();
                self.state.selected = Some(id);
                self.open_selected(true);
            }
            Err(error) => self.notice("Repair Failed", &error),
        }
    }

    pub fn create_folder(&mut self, name: &str) -> Result<(), String> {
        if let Some(message) = crate::model::names::validate_folder_name(name) {
            return Err(message);
        }
        let clean = name.trim().to_string();
        if self
            .state
            .folders
            .iter()
            .any(|f| f.name.eq_ignore_ascii_case(&clean))
        {
            return Err("A folder with that name already exists.".into());
        }
        self.store
            .create_folder(&clean)
            .map_err(|e| plain_error(&e))?;
        self.refresh();
        self.state.scope = Scope::Folder(clean);
        self.state.drawer_open = true;
        self.ensure_selection();
        Ok(())
    }

    pub fn rename_folder(&mut self, old: &str, new: &str) {
        if let Some(message) = crate::model::names::validate_folder_name(new) {
            self.state.dialog = Some(Dialog::Notice {
                title: "Rename Failed".into(),
                message,
            });
            return;
        }
        match self.store.rename_folder(old, new.trim()) {
            Ok(_) => {
                let new = new.trim().to_string();
                if self.state.scope == Scope::Folder(old.to_string()) {
                    self.state.scope = Scope::Folder(new.clone());
                }
                // Sessions and selection follow the folder, or a
                // note later recreated at the old path would
                // resurrect stale text and history.
                let prefix = format!("{old}\n");
                let keys: Vec<String> = self
                    .state
                    .sessions
                    .keys()
                    .filter(|k| k.starts_with(&prefix))
                    .cloned()
                    .collect();
                for key in keys {
                    if let Some(session) = self.state.sessions.remove(&key) {
                        self.state
                            .sessions
                            .insert(format!("{new}\n{}", &key[prefix.len()..]), session);
                    }
                }
                if let Some((f, n)) = self.state.selected.clone()
                    && f == old
                {
                    self.state.selected = Some((new, n));
                }
                self.refresh();
            }
            Err(error) => self.notice("Rename Failed", &error),
        }
    }

    pub fn delete_folder(&mut self, name: &str) {
        match self.store.delete_folder(name) {
            Ok(_) => {
                if self.state.scope == Scope::Folder(name.to_string()) {
                    self.state.scope = Scope::All;
                }
                // Its notes moved to the root, possibly renamed:
                // drop their sessions rather than resurrect stale
                // text under a recycled name.
                let prefix = format!("{name}\n");
                self.state.sessions.retain(|k, _| !k.starts_with(&prefix));
                if let Some((f, _)) = self.state.selected.clone()
                    && f == name
                {
                    self.state.selected = None;
                }
                self.refresh();
            }
            Err(error) => self.notice("Delete Failed", &error),
        }
    }

    /// Adopt text that arrived from disk (watcher, reload, restore) into the
    /// open session as its own undo step, when there is no unsaved text.
    pub fn adopt_disk_text(&mut self, folder: &str, name: &str) {
        let key = format!("{folder}\n{name}");
        let Some(note) = self
            .state
            .notes
            .iter()
            .find(|n| n.folder == folder && n.file_name == name)
            .cloned()
        else {
            return;
        };
        if let Some(session) = self.state.sessions.get_mut(&key) {
            if !session.dirty() && session.buffer.text() != note.content {
                let caret = session.buffer.caret().min(note.content.len());
                session.buffer.set_text_at(&note.content, caret);
                session
                    .history
                    .record(&note.content, caret, caret, EditKind::Other, true);
                session.base_hash = note.content_hash.clone();
                session.saved_text = note.content.clone();
                session.save = SaveState::Saved;
            }
        }
    }
}

/// Indices into the current pool, in list order (scope, search, sort).
pub fn visible_indices(state: &State) -> Vec<usize> {
    let pool = if state.scope == Scope::Trash {
        &state.trash
    } else {
        &state.notes
    };
    // Key over everything the order depends on; note bodies enter
    // through their content hashes, so an edit invalidates.
    let mut key = crate::model::fnv::fnv1a(
        format!(
            "{:?}|{:?}|{}",
            state.scope, state.sort, state.search_applied
        )
        .as_bytes(),
    );
    for note in pool {
        key = crate::model::fnv::fnv1a_mix(key, note.folder.as_bytes());
        key = crate::model::fnv::fnv1a_mix(key, note.file_name.as_bytes());
        key = crate::model::fnv::fnv1a_mix(key, note.content_hash.as_bytes());
        key = crate::model::fnv::fnv1a_mix(key, &[note.pinned as u8]);
        key = crate::model::fnv::fnv1a_mix(key, &note.modified.0.to_le_bytes());
        key = crate::model::fnv::fnv1a_mix(key, &note.created.0.to_le_bytes());
    }
    if let Some((cached_key, indices)) = state.visible_cache.borrow().as_ref()
        && *cached_key == key
    {
        return indices.clone();
    }
    let indices = visible_indices_uncached(state);
    *state.visible_cache.borrow_mut() = Some((key, indices.clone()));
    indices
}

fn visible_indices_uncached(state: &State) -> Vec<usize> {
    let pool = if state.scope == Scope::Trash {
        &state.trash
    } else {
        &state.notes
    };
    let mut indices: Vec<usize> = pool
        .iter()
        .enumerate()
        .filter(|(_, note)| match &state.scope {
            Scope::All | Scope::Trash => true,
            Scope::NoFolder => note.folder.is_empty(),
            Scope::Folder(name) => &note.folder == name,
        })
        .map(|(i, _)| i)
        .collect();
    let query = state.search_applied.trim();
    if !query.is_empty() {
        let docs: Vec<crate::model::search::Doc> = indices
            .iter()
            .map(|&i| {
                let note = &pool[i];
                crate::model::search::Doc {
                    title: display::title(&note.content),
                    folder: note.folder.clone(),
                    body: note.content.clone(),
                    modified: note.modified,
                    file_name: note.file_name.clone(),
                }
            })
            .collect();
        let ranked = crate::model::search::search(&docs, query);
        return ranked.into_iter().map(|(pos, _)| indices[pos]).collect();
    }
    indices.sort_by(|&a, &b| {
        let (x, y) = (&pool[a], &pool[b]);
        if state.scope != Scope::Trash {
            match (x.pinned, y.pinned) {
                (true, false) => return std::cmp::Ordering::Less,
                (false, true) => return std::cmp::Ordering::Greater,
                _ => {}
            }
        }
        let order = match state.sort {
            Sort::Created => y.created.cmp(&x.created),
            Sort::Newest => y.modified.cmp(&x.modified),
            Sort::Oldest => x.modified.cmp(&y.modified),
            Sort::Az => display::title(&x.content)
                .to_lowercase()
                .cmp(&display::title(&y.content).to_lowercase())
                .then(y.created.cmp(&x.created)),
        };
        order.then(x.file_name.cmp(&y.file_name))
    });
    indices
}

fn neighbour_after(
    notes: &[crate::model::notes::Note],
    visible: &[usize],
    folder: &str,
    name: &str,
) -> Option<(String, String)> {
    let pos = visible
        .iter()
        .position(|&i| notes[i].folder == folder && notes[i].file_name == name)?;
    visible
        .get(pos + 1)
        .or_else(|| pos.checked_sub(1).and_then(|p| visible.get(p)))
        .map(|&i| notes[i].id())
}

/// An error in plain words for a person, never a raw code or path dump.
pub fn plain_error(error: &Error) -> String {
    match error.kind {
        Kind::TooLarge => "That note is too large to save (4 MB limit).".into(),
        Kind::Conflict => "The file changed outside Folio, so nothing was overwritten.".into(),
        Kind::NotFound => "That note is no longer there.".into(),
        Kind::NameExists => "A note with that name already exists.".into(),
        Kind::InvalidName => error.message.clone(),
        _ => error.message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::notes::Note;
    use crate::model::settings::Settings;
    use crate::model::time::Moment;

    fn note(name: &str, created: u64, modified: u64) -> Note {
        Note {
            folder: String::new(),
            file_name: name.to_string(),
            content: String::new(),
            created_at: String::new(),
            modified_at: String::new(),
            created: Moment(created),
            modified: Moment(modified),
            pinned: false,
            size_bytes: 0,
            content_hash: String::new(),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: None,
        }
    }

    fn order(sort: Sort, notes: Vec<Note>) -> Vec<String> {
        let mut state = State::new(Settings::default());
        state.sort = sort;
        state.notes = notes;
        visible_indices(&state)
            .into_iter()
            .map(|i| state.notes[i].file_name.clone())
            .collect()
    }

    // Created is creation order, newest first, and editing a note
    // does not move it: the card's date label is the modified
    // time, so a just-edited older note sits below a newer empty
    // one whose label reads older. That is 1.1.0's behaviour too,
    // so the list stays
    // still while a note is being worked on.
    #[test]
    fn created_sort_ignores_edits() {
        let notes = vec![note("edited.md", 100, 900), note("empty.md", 200, 200)];
        assert_eq!(
            order(Sort::Created, notes.clone()),
            ["empty.md", "edited.md"]
        );
        assert_eq!(order(Sort::Newest, notes), ["edited.md", "empty.md"]);
    }

    #[test]
    fn created_sort_ties_break_by_file_name() {
        // Creation times come from the file name's second, so
        // notes made in the same second tie; the name decides,
        // never the modified time (which would move notes while
        // they are edited).
        let notes = vec![note("b.md", 100, 900), note("a.md", 100, 100)];
        assert_eq!(order(Sort::Created, notes), ["a.md", "b.md"]);
    }
}
