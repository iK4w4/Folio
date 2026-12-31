//! What the window does when a control is used: opening, saving, deleting,
//! moving, exporting. Every file change goes through the store; this file
//! keeps the window's state honest around it.

use std::sync::Arc;
use std::time::Instant;

use crate::app::adapter;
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
        // Archived notes live in the Archive folder on disk; the
        // main pools never include them, and the Archive is not a
        // drawer folder (it has its own scope).
        match self.store.scan_notes() {
            Ok(notes) => {
                let (archived, main): (Vec<_>, Vec<_>) =
                    notes.into_iter().partition(|note| note.is_archived());
                self.state.archive = archived;
                self.state.notes = main;
                self.state.list_error = None;
            }
            Err(error) => {
                self.state.list_error = Some(plain_error(&error));
            }
        }
        if let Ok(trash) = self.store.scan_trash() {
            self.state.trash = trash;
        }
        if let Ok(folders) = self.store.folders_excluding_archive() {
            self.state.folders = folders;
        }
        self.state.notes_changed();
        self.ensure_selection();
    }

    /// Archive a note: pools move in place unless the Archive
    /// already holds that file name (the store suffixes the
    /// incoming note, and only a rescan knows the new name).
    pub fn archive_note(&mut self, folder: &str, name: &str) -> adapter::AdapterAnswer {
        let answer = adapter::archive_note(self.store, folder, name);
        if self.state.archive.iter().any(|note| note.file_name == name) {
            self.refresh();
            return answer;
        }
        if let Some(pos) = self
            .state
            .notes
            .iter()
            .position(|note| note.folder == folder && note.file_name == name)
        {
            let mut note = self.state.notes.remove(pos);
            note.folder = crate::model::names::ARCHIVE_FOLDER.to_string();
            self.state.archive.push(note);
            self.recount_folders();
            self.state.notes_changed();
            self.ensure_selection();
        } else {
            self.refresh();
        }
        answer
    }

    /// Unarchive a note back to no folder, same collision rule.
    pub fn unarchive_note(&mut self, name: &str) -> adapter::AdapterAnswer {
        let answer = adapter::unarchive_note(self.store, name);
        if self
            .state
            .notes
            .iter()
            .any(|note| note.folder.is_empty() && note.file_name == name)
        {
            self.refresh();
            return answer;
        }
        if let Some(pos) = self
            .state
            .archive
            .iter()
            .position(|note| note.file_name == name)
        {
            let mut note = self.state.archive.remove(pos);
            note.folder = String::new();
            self.state.notes.push(note);
            self.recount_folders();
            self.state.notes_changed();
            self.ensure_selection();
        } else {
            self.refresh();
        }
        answer
    }

    pub fn visible_notes(&self) -> Vec<usize> {
        visible_indices(self.state)
    }

    /// The store said Ok(false): the thing acted on was already
    /// gone, so nothing happened. Refresh to the truth and say
    /// so plainly, instead of the success toast and phantom
    /// in-memory change the caller was about to make.
    fn already_gone(&mut self) {
        self.refresh();
        self.state.toast("Already gone — refreshed");
    }

    pub fn ensure_selection(&mut self) {
        let visible = self.visible_notes();
        let pool = self.state.pool();
        let still = self.state.selected.as_ref().is_some_and(|(f, n)| {
            visible
                .iter()
                .any(|&i| &pool[i].folder == f && &pool[i].file_name == n)
        });
        if !still {
            self.park_vanished_selected();
            let visible = self.visible_notes();
            let pool = self.state.pool();
            self.state.selected = visible.first().map(|&i| pool[i].id());
        }
        // Still-visible selection also adopts refreshed disk text
        // (open_selected keeps the dirty/read-only guards).
        self.open_selected(false);
    }

    /// The selected note is gone from every pool — deleted or
    /// renamed outside Folio — and its session holds unsaved
    /// text. Switching selection silently would strand that text
    /// in a session nothing can reach, lost on close. Park it as
    /// a draft with the usual Restore banner and say so, once:
    /// the session is marked Orphan, so later selection passes
    /// do not nag again. A note merely filtered out of the
    /// current view is still in a pool and is left alone.
    fn park_vanished_selected(&mut self) {
        let Some((folder, name)) = self.state.selected.clone() else {
            return;
        };
        let exists = [&self.state.notes, &self.state.archive, &self.state.trash]
            .iter()
            .any(|pool| {
                pool.iter()
                    .any(|note| note.folder == folder && note.file_name == name)
            });
        if exists {
            return;
        }
        let key = format!("{folder}\n{name}");
        let Some(session) = self.state.sessions.get(&key) else {
            return;
        };
        if !session.dirty() || session.read_only() || session.save == SaveState::Orphan {
            return;
        }
        let text = session.buffer.text().to_string();
        let base = session.base_hash.clone();
        let title = display::title(&text);
        match self.store.save_draft(&folder, &name, &text, &base) {
            Ok(_) => {
                // Orphan only once the text is actually parked:
                // marking it before a failed park would bar every
                // later retry and strand the text for good.
                if let Some(session) = self.state.sessions.get_mut(&key) {
                    session.save = SaveState::Orphan;
                }
                let bannered = self.state.banners.iter().any(|banner| {
                    matches!(banner, Banner::Draft { folder: f, file_name: n, .. }
                        if f == &folder && n == &name)
                });
                if !bannered {
                    self.state.banners.push(Banner::Draft {
                        folder: folder.clone(),
                        file_name: name.clone(),
                        title: title.clone(),
                        changed_on_disk: false,
                        recovered_orphan: false,
                    });
                }
                self.state.toast(format!(
                    "“{title}” is gone from disk. Your unsaved text is kept — Restore in the banner above brings it back."
                ));
            }
            Err(_) => {
                self.state.toast(format!(
                    "“{title}” is gone from disk, and its unsaved text could not be parked. It stays in Folio until you close it."
                ));
            }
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
            if !self.state.scope.read_only() {
                self.adopt_disk_text(&folder, &name);
            }
        } else {
            let pool = self.state.pool();
            if let Some(note) = pool
                .iter()
                .find(|n| n.folder == folder && n.file_name == name)
            {
                let session = NoteSession::new(note);
                self.state.sessions.insert(key, session);
            }
        }
        // Sessions are kept for undo history, but not forever:
        // browsing hundreds of notes must not hold hundreds of
        // buffers. Clean sessions past the cap go; dirty ones and
        // the open note never do. Eviction is least-recently-used,
        // not HashMap order: the same browsing always drops the
        // same notes, and the note visited just before this one
        // survives.
        const SESSION_CAP: usize = 24;
        let keep = format!("{folder}\n{name}");
        if self.state.sessions.len() > SESSION_CAP {
            let mut order: Vec<(String, Instant)> = self
                .state
                .sessions
                .iter()
                .filter(|(key, session)| *key != &keep && !session.dirty())
                .map(|(key, session)| (key.clone(), session.last_used))
                .collect();
            order.sort_by_key(|(_, at)| *at);
            let mut excess = self.state.sessions.len() - SESSION_CAP;
            for (key, _) in order {
                if excess == 0 {
                    break;
                }
                self.state.sessions.remove(&key);
                excess -= 1;
            }
        }
        if focus_editor {
            self.state.focus = Focus::Editor;
        }
        if let Some(session) = self.state.sessions.get_mut(&keep) {
            session.touch();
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
        if self.state.scope.read_only() {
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
        if let Some(session) = self.state.sessions.get_mut(&key) {
            session.save = SaveState::Saving;
        }
        let draft_parked = self.store.save_draft(folder, name, &text, &base).is_ok();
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
                self.state.notes_changed();
                // The save landed but the previous version could
                // not be kept: say so, plainly, once per save.
                if let Some(warning) = outcome.revision_warning {
                    self.state.toast(warning);
                }
                // A landed save clears its failure banner.
                self.state.banners.retain(|b| {
                    !matches!(b, Banner::SaveFailed { folder: f, file_name: n, .. }
                        if f == folder && n == name)
                });
            }
            Err(error) => {
                let reason = plain_error(&error);
                if let Some(session) = self.state.sessions.get_mut(&key) {
                    session.save = match error.kind {
                        Kind::Conflict => SaveState::Conflict,
                        // Orphan only when the draft actually
                        // parked; otherwise parking must retry.
                        Kind::NotFound if draft_parked => SaveState::Orphan,
                        Kind::NotFound => SaveState::Failed(reason.clone()),
                        _ => SaveState::Failed(reason.clone()),
                    };
                }
                // Exact failure, with Retry: the footer alone used to
                // swallow the reason.
                if !matches!(error.kind, Kind::Conflict | Kind::NotFound) {
                    let title = display::title(&text);
                    self.state.banners.retain(|b| {
                        !matches!(b, Banner::SaveFailed { folder: f, file_name: n, .. }
                            if f == folder && n == name)
                    });
                    self.state.banners.push(Banner::SaveFailed {
                        folder: folder.to_string(),
                        file_name: name.to_string(),
                        title,
                        error: reason,
                    });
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
                if self.state.scope.read_only() {
                    self.state.scope = Scope::All;
                }
                let id = note.id();
                self.insert_note(note);
                self.state.selected = Some(id);
                self.open_selected(true);
            }
            Err(error) => self.notice("New Note Failed", &error),
        }
    }

    /// Put a freshly created note into the list without rescanning
    /// the whole collection, and keep folder counts honest.
    pub fn insert_note(&mut self, note: crate::model::notes::Note) {
        self.state.notes.retain(|n| n.id() != note.id());
        self.state.notes.push(note);
        self.recount_folders();
        self.state.notes_changed();
    }

    fn recount_folders(&mut self) {
        for info in &mut self.state.folders {
            info.count = self
                .state
                .notes
                .iter()
                .filter(|n| n.folder == info.name)
                .count();
        }
    }

    /// Today's daily note: open it if it exists, create it (named by
    /// its date, plain .md) if it does not.
    pub fn daily_note(&mut self) {
        self.flush_current();
        let civil = crate::model::time::Moment::now().local();
        let (year, month, day) = (civil.year, civil.month, civil.day);
        let existing = self
            .state
            .notes
            .iter()
            .find(|n| {
                crate::ui::core::is_daily_title(&display::title(&n.content), year, month, day)
            })
            .map(|n| n.id());
        if let Some(id) = existing {
            if self.state.scope.read_only() {
                self.state.scope = Scope::All;
            }
            self.state.selected = Some(id);
            self.open_selected(true);
            return;
        }
        let content = crate::ui::core::daily_content(year, month, day);
        match self.store.create_note("", &content) {
            Ok(note) => {
                if self.state.scope.read_only() {
                    self.state.scope = Scope::All;
                }
                let id = note.id();
                self.insert_note(note);
                self.state.selected = Some(id);
                self.open_selected(true);
                // Caret after the heading, ready to write.
                if let Some(session) = self.state.session() {
                    let at = session.buffer.text().len();
                    session.buffer.set_selection(at, at);
                }
            }
            Err(error) => self.notice("Daily Note Failed", &error),
        }
    }

    pub fn duplicate(&mut self, folder: &str, name: &str) {
        self.flush_current();
        match self.store.duplicate_note(folder, name) {
            Ok(note) => {
                let id = note.id();
                self.insert_note(note);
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
                self.insert_note(note);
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
            Ok(_) => {
                if let Some(note) = self
                    .state
                    .notes
                    .iter_mut()
                    .find(|n| n.folder == folder && n.file_name == name)
                {
                    note.pinned = !pinned;
                }
                self.state.notes_changed();
                self.ensure_selection();
            }
            Err(error) => self.notice("Pin Failed", &error),
        }
    }

    /// Save a dirty target session (selected or background)
    /// before an operation that would drop/rekey it. False when
    /// it is still dirty: the caller aborts, text stays put.
    fn save_target_or_abort(&mut self, folder: &str, name: &str, verb: &str) -> bool {
        let key = format!("{folder}\n{name}");
        if self.state.sessions.get(&key).is_some_and(|s| s.dirty()) {
            self.save_note(folder, name, false);
            if self.state.sessions.get(&key).is_some_and(|s| s.dirty()) {
                self.state.toast(format!(
                    "Unsaved text could not be saved — the note was not {verb}."
                ));
                return false;
            }
        }
        true
    }

    /// True only when the note actually moved (or was already in
    /// the destination): the caller gates its "Moved" toast on it.
    pub fn move_note(&mut self, folder: &str, name: &str, dest: &str) -> bool {
        self.flush_current();
        if !self.save_target_or_abort(folder, name, "moved") {
            return false;
        }
        // A same-name note already in the destination makes the
        // store rename the incoming file (`_moved`), and its answer
        // does not say the new name: only then is a rescan needed.
        // INTEGRATION: move_notes returning the new (folder, name)
        // would make every move incremental.
        let collision = self
            .state
            .notes
            .iter()
            .any(|n| n.folder == dest && n.file_name == name);
        match self
            .store
            .move_notes(&[(folder.to_string(), name.to_string())], dest)
        {
            Ok(true) => {
                let session = self.state.sessions.remove(&format!("{folder}\n{name}"));
                if collision {
                    self.refresh();
                } else {
                    if let Some(note) = self
                        .state
                        .notes
                        .iter_mut()
                        .find(|n| n.folder == folder && n.file_name == name)
                    {
                        note.folder = dest.to_string();
                    }
                    self.recount_folders();
                    self.state.notes_changed();
                }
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
                true
            }
            Ok(false) => {
                // Nothing matched: the note is already gone. Its
                // session stays where it is; no phantom move.
                self.already_gone();
                false
            }
            Err(error) => {
                self.notice("Move Failed", &error);
                false
            }
        }
    }

    /// Move a note to Trash at once (no confirm: it is reversible,
    /// and the toast offers Undo). Returns the name the note has in
    /// Trash, for that Undo.
    pub fn trash_note(&mut self, folder: &str, name: &str) -> Option<String> {
        self.flush_current();
        if !self.save_target_or_abort(folder, name, "moved to Trash") {
            return None;
        }
        // Choose the neighbour before the list changes.
        let visible = self.visible_notes();
        let neighbour = neighbour_after(&self.state.notes, &visible, folder, name);
        // A same-name note already in Trash makes the store rename
        // the incoming file, and its answer does not say the new
        // name: only then rescan Trash to learn it exactly (Undo
        // must restore this note, never the older one).
        // INTEGRATION: delete_note returning the trash file name
        // would make every trash incremental.
        let collision = self.state.trash.iter().any(|n| n.file_name == name);
        let trashed = self
            .state
            .notes
            .iter()
            .find(|n| n.folder == folder && n.file_name == name)
            .cloned();
        match self.store.delete_note(folder, name) {
            Ok(true) => {
                self.state.sessions.remove(&format!("{folder}\n{name}"));
                self.state
                    .notes
                    .retain(|n| !(n.folder == folder && n.file_name == name));
                let trash_name = if collision {
                    if let Ok(trash) = self.store.scan_trash() {
                        self.state.trash = trash;
                    }
                    // Most recently trashed first: the first entry
                    // with this note's content is the one just moved.
                    let hash = trashed.as_ref().map(|n| n.content_hash.clone());
                    self.state
                        .trash
                        .iter()
                        .find(|n| Some(&n.content_hash) == hash.as_ref())
                        .map(|n| n.file_name.clone())
                        .unwrap_or_else(|| name.to_string())
                } else {
                    if let Some(mut note) = trashed {
                        note.trashed_at = Some(crate::model::time::Moment::now().rfc3339());
                        self.state.trash.insert(0, note);
                    }
                    name.to_string()
                };
                self.recount_folders();
                self.state.notes_changed();
                if let Some(id) = neighbour {
                    if self.state.notes.iter().any(|n| n.id() == id) {
                        self.state.selected = Some(id);
                        self.open_selected(false);
                    } else {
                        self.ensure_selection();
                    }
                } else {
                    self.ensure_selection();
                }
                Some(trash_name)
            }
            Ok(false) => {
                // Already gone: no session dropped, no phantom
                // Trash entry, and no Undo for a move that never
                // happened (None is what keeps Undo away).
                self.already_gone();
                None
            }
            Err(error) => {
                self.notice("Delete Failed", &error);
                None
            }
        }
    }

    /// True only when the note actually came back: the caller
    /// gates its "Note restored" toast on it.
    pub fn restore_note(&mut self, name: &str) -> bool {
        if self.restore_note_quiet(name) {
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
            true
        } else {
            false
        }
    }

    /// Restore without moving the person: scope and selection stay
    /// where they are (the Undo toast, restoring several in a row).
    pub fn restore_note_quiet(&mut self, name: &str) -> bool {
        match self.store.restore_note(name) {
            Ok(true) => {
                if let Some(at) = self.state.trash.iter().position(|n| n.file_name == name) {
                    let mut note = self.state.trash.remove(at);
                    note.trashed_at = None;
                    self.state.notes.push(note);
                    self.recount_folders();
                    self.state.notes_changed();
                    self.ensure_selection();
                } else {
                    self.refresh();
                }
                true
            }
            Ok(false) => {
                self.already_gone();
                false
            }
            Err(error) => {
                self.notice("Restore Failed", &error);
                false
            }
        }
    }

    /// True only when the note was actually destroyed: the
    /// caller gates its "Deleted forever" toast on it.
    pub fn delete_forever(&mut self, name: &str, content_hash: &str) -> bool {
        match self.store.delete_permanent_pinned(name, Some(content_hash)) {
            Ok(true) => {
                self.state.trash.retain(|n| n.file_name != name);
                self.state.notes_changed();
                self.ensure_selection();
                true
            }
            Ok(false) => {
                self.already_gone();
                false
            }
            Err(error) if error.kind == Kind::Conflict => {
                // The note changed under the dialog: refresh to
                // the truth and say nothing was deleted.
                self.refresh();
                self.state
                    .toast("That note in Trash changed — nothing was deleted");
                false
            }
            Err(error) => {
                self.notice("Delete Failed", &error);
                false
            }
        }
    }

    /// Empty only the notes the confirmation named. True when
    /// Trash is now empty; a note that arrived after the dialog
    /// survives and the caller says so instead of "emptied".
    pub fn empty_trash(&mut self, pinned: &[(String, String)]) -> bool {
        match self.store.empty_trash_pinned(Some(pinned)) {
            Ok(_) => {
                self.refresh();
                self.state.trash.is_empty()
            }
            Err(error) => {
                self.notice("Empty Trash Failed", &error);
                false
            }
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
        // Background dirty sessions count too, not only selected.
        let key = format!("{folder}\n{name}");
        if self.state.selected.as_ref() == Some(&(folder.to_string(), name.to_string())) {
            self.flush_current();
        } else if self.state.sessions.get(&key).is_some_and(|s| s.dirty()) {
            self.save_note(folder, name, false);
        }
        if self.state.sessions.get(&key).is_some_and(|s| s.dirty()) {
            self.state.toast("Save the note first, then export it.");
            return false;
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
                // Refresh rather than swapping one entry: a
                // repaired duplicate shares its folder and name
                // with the canonical note, and removing by that
                // identity took both out of the list.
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
        if let Ok(folders) = self.store.folders() {
            self.state.folders = folders;
        }
        self.state.notes_changed();
        self.state.scope = Scope::Folder(clean);
        self.state.drawer_open = true;
        self.ensure_selection();
        Ok(())
    }

    /// True only when the folder was actually renamed.
    pub fn rename_folder(&mut self, old: &str, new: &str) -> bool {
        if let Some(message) = crate::model::names::validate_folder_name(new) {
            self.state.dialog = Some(Dialog::Notice {
                title: "Rename Failed".into(),
                message,
            });
            return false;
        }
        match self.store.rename_folder(old, new.trim()) {
            Ok(true) => {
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
                    self.state.selected = Some((new.clone(), n));
                }
                for note in &mut self.state.notes {
                    if note.folder == old {
                        note.folder = new.clone();
                    }
                }
                if let Ok(folders) = self.store.folders() {
                    self.state.folders = folders;
                }
                self.state.notes_changed();
                self.ensure_selection();
                true
            }
            Ok(false) => {
                // Nothing to rename: scope, sessions, selection
                // and notes keep the old folder name instead of
                // following a rename that never happened.
                self.already_gone();
                false
            }
            Err(error) => {
                self.notice("Rename Failed", &error);
                false
            }
        }
    }

    /// True only when the folder was actually deleted: the
    /// caller gates its "Folder deleted" toast on it.
    pub fn delete_folder(&mut self, name: &str, note_names: &[String]) -> bool {
        // Dirty sessions in the folder hold text only in the
        // editor; deleting would drop them. Save first, abort
        // if any remains dirty.
        let prefix = format!("{name}\n");
        let dirty: Vec<String> = self
            .state
            .sessions
            .iter()
            .filter(|(key, session)| key.starts_with(&prefix) && session.dirty())
            .filter_map(|(key, _)| key.strip_prefix(&prefix).map(str::to_string))
            .collect();
        for note_name in dirty {
            self.save_note(name, &note_name, false);
        }
        if self
            .state
            .sessions
            .iter()
            .any(|(key, session)| key.starts_with(&prefix) && session.dirty())
        {
            self.state.toast(
                "Unsaved text in this folder could not be saved — the folder was not deleted.",
            );
            return false;
        }
        match self.store.delete_folder_pinned(name, Some(note_names)) {
            Ok(true) => {
                if self.state.scope == Scope::Folder(name.to_string()) {
                    self.state.scope = Scope::All;
                }
                // Its notes moved to the root, possibly renamed:
                // drop their sessions rather than resurrect stale
                // text under a recycled name.
                self.state.sessions.retain(|k, _| !k.starts_with(&prefix));
                if let Some((f, _)) = self.state.selected.clone()
                    && f == name
                {
                    self.state.selected = None;
                }
                self.refresh();
                true
            }
            Ok(false) => {
                // Already gone: scope and sessions are not
                // dropped for a delete that never happened.
                self.already_gone();
                false
            }
            Err(error) if error.kind == Kind::Conflict => {
                self.refresh();
                self.state
                    .toast("That folder's notes changed — nothing was deleted");
                false
            }
            Err(error) => {
                self.notice("Delete Failed", &error);
                false
            }
        }
    }

    /// Park every dirty session's text as a draft, for the
    /// close path: returns the titles whose text could be
    /// neither saved (the caller flushed first) nor parked, so
    /// closing would lose them. A corrupt drafts registry still
    /// parks the body (adopted on next launch), so that error
    /// alone does not put text at risk.
    pub fn park_dirty_sessions(&mut self) -> Vec<String> {
        let dirty: Vec<(String, String, String, String)> = self
            .state
            .sessions
            .iter()
            .filter(|(_, session)| session.dirty())
            .filter_map(|(key, session)| {
                let (folder, name) = key.split_once('\n')?;
                Some((
                    folder.to_string(),
                    name.to_string(),
                    session.buffer.text().to_string(),
                    session.base_hash.clone(),
                ))
            })
            .collect();
        let mut at_risk = Vec::new();
        for (folder, name, text, base) in dirty {
            match self.store.save_draft(&folder, &name, &text, &base) {
                Ok(_) => {}
                Err(error) if error.kind == Kind::Corrupt => {}
                Err(_) => at_risk.push(display::title(&text)),
            }
        }
        at_risk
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

/// Cache key for one note's card text: identity plus content hash,
/// so an edit misses and a repaint hits.
pub fn card_key(note: &crate::model::notes::Note) -> u64 {
    let mut key = crate::model::fnv::fnv1a(note.folder.as_bytes());
    key = crate::model::fnv::fnv1a_mix(key, note.file_name.as_bytes());
    crate::model::fnv::fnv1a_mix(key, note.content_hash.as_bytes())
}

/// A note's title from the card cache, worked out once per revision.
pub fn cached_title(state: &State, note: &crate::model::notes::Note) -> String {
    let key = card_key(note);
    state
        .card_cache
        .borrow_mut()
        .get(key, || crate::ui::core::CardText {
            title: display::title(&note.content),
            preview: display::preview(&note.content),
            tags: crate::model::stats::tags(&note.content),
        })
        .title
        .clone()
}

/// Indices into the current pool, in list order (scope, search, sort).
pub fn visible_indices(state: &State) -> Vec<usize> {
    // Key over everything the order depends on. The notes revision
    // stands in for the whole collection: it bumps on every pool
    // change, so validating the cache is O(1), not a hash of every
    // note on every frame.
    let mut key = crate::model::fnv::fnv1a(
        format!(
            "{:?}|{:?}|{}",
            state.scope, state.sort, state.search_applied
        )
        .as_bytes(),
    );
    key = crate::model::fnv::fnv1a_mix(key, &state.notes_revision.to_le_bytes());
    key = crate::model::fnv::fnv1a_mix(key, &(state.pool().len() as u64).to_le_bytes());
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
    let pool = state.pool();
    let mut indices: Vec<usize> = pool
        .iter()
        .enumerate()
        .filter(|(_, note)| match &state.scope {
            Scope::All | Scope::Trash | Scope::Archive => true,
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
                    title: cached_title(state, note),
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
    // Titles once per note for A–Z, from the card cache; extracting
    // them inside the comparison made sorting scan bodies
    // O(n log n) times.
    let titles: Vec<String> = if state.sort == Sort::Az {
        indices
            .iter()
            .map(|&i| cached_title(state, &pool[i]).to_lowercase())
            .collect()
    } else {
        Vec::new()
    };
    let title_at = |pos: usize| titles.get(pos).map_or("", String::as_str);
    let mut order: Vec<usize> = (0..indices.len()).collect();
    order.sort_by(|&pa, &pb| {
        let (a, b) = (indices[pa], indices[pb]);
        let (x, y) = (&pool[a], &pool[b]);
        if !state.scope.read_only() {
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
            Sort::Az => title_at(pa)
                .cmp(title_at(pb))
                .then(y.created.cmp(&x.created)),
        };
        order.then(x.file_name.cmp(&y.file_name))
    });
    indices = order.into_iter().map(|pos| indices[pos]).collect();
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
        Kind::Io => {
            "The file could not be read or written. Check the data folder and try again.".into()
        }
        Kind::Partial => "Some notes could not be moved. The rest were moved.".into(),
        Kind::Internal => "Something went wrong inside Folio. Your notes are unchanged.".into(),
        _ => "Something went wrong. Your notes are unchanged.".into(),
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

    // Ok(false) from the store means nothing happened. Each test
    // below seeds the window with a note or folder the empty
    // store does not have, so the store answers Ok(false), and
    // checks the window refreshed to the truth with the plain
    // toast instead of a phantom success.
    fn rig(test: &str) -> (crate::model::scratch::Scratch, Arc<Store>, State) {
        let scratch = crate::model::scratch::Scratch::new(test);
        let store = Arc::new(Store::for_test(scratch.path()));
        (scratch, store, State::new(Settings::default()))
    }

    fn toast_text(state: &State) -> &str {
        state.toast.as_ref().map_or("", |(text, _)| text.as_str())
    }

    fn seed_ghost_note(state: &mut State) {
        let ghost = note("ghost.md", 100, 100);
        state
            .sessions
            .insert("\nghost.md".to_string(), NoteSession::new(&ghost));
        state.notes = vec![ghost];
        state.selected = Some((String::new(), "ghost.md".to_string()));
    }

    #[test]
    fn move_of_a_gone_note_is_not_a_success() {
        let (_scratch, store, mut state) = rig("move-gone");
        seed_ghost_note(&mut state);
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert!(!actions.move_note("", "ghost.md", "Elsewhere"));
        assert_eq!(toast_text(&state), "Already gone — refreshed");
        assert!(state.notes.is_empty());
        // The session was not rekeyed to the phantom destination.
        assert!(state.sessions.contains_key("\nghost.md"));
        assert!(!state.sessions.contains_key("Elsewhere\nghost.md"));
    }

    #[test]
    fn trash_of_a_gone_note_offers_no_undo() {
        let (_scratch, store, mut state) = rig("trash-gone");
        seed_ghost_note(&mut state);
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert_eq!(actions.trash_note("", "ghost.md"), None);
        assert_eq!(toast_text(&state), "Already gone — refreshed");
        assert!(state.trash.is_empty());
        assert!(state.sessions.contains_key("\nghost.md"));
    }

    #[test]
    fn restore_and_delete_forever_of_a_gone_note_are_not_successes() {
        let (_scratch, store, mut state) = rig("restore-gone");
        state.trash = vec![note("ghost.md", 100, 100)];
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert!(!actions.restore_note("ghost.md"));
        assert_eq!(toast_text(&state), "Already gone — refreshed");
        assert!(state.notes.is_empty());
        assert!(state.trash.is_empty());

        let (_scratch, store, mut state) = rig("delete-forever-gone");
        state.trash = vec![note("ghost.md", 100, 100)];
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert!(!actions.delete_forever("ghost.md", ""));
        assert_eq!(toast_text(&state), "Already gone — refreshed");
        assert!(state.trash.is_empty());
    }

    fn seed_ghost_folder(state: &mut State) {
        let mut ghost = note("ghost.md", 100, 100);
        ghost.folder = "Ghost".to_string();
        state
            .sessions
            .insert("Ghost\nghost.md".to_string(), NoteSession::new(&ghost));
        state.notes = vec![ghost];
        state.folders = vec![crate::model::notes::FolderInfo {
            name: "Ghost".to_string(),
            count: 1,
        }];
        state.scope = Scope::Folder("Ghost".to_string());
        state.selected = Some(("Ghost".to_string(), "ghost.md".to_string()));
    }

    #[test]
    fn rename_of_a_gone_folder_moves_nothing_in_memory() {
        let (_scratch, store, mut state) = rig("rename-folder-gone");
        seed_ghost_folder(&mut state);
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert!(!actions.rename_folder("Ghost", "New"));
        assert_eq!(toast_text(&state), "Already gone — refreshed");
        // Scope and session keep the old name; no phantom "New".
        assert_eq!(state.scope, Scope::Folder("Ghost".to_string()));
        assert!(state.sessions.contains_key("Ghost\nghost.md"));
        assert!(!state.sessions.contains_key("New\nghost.md"));
        assert!(state.folders.iter().all(|folder| folder.name != "New"));
    }

    #[test]
    fn delete_of_a_gone_folder_drops_nothing_in_memory() {
        let (_scratch, store, mut state) = rig("delete-folder-gone");
        seed_ghost_folder(&mut state);
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert!(!actions.delete_folder("Ghost", &[]));
        assert_eq!(toast_text(&state), "Already gone — refreshed");
        assert_eq!(state.scope, Scope::Folder("Ghost".to_string()));
        assert!(state.sessions.contains_key("Ghost\nghost.md"));
    }

    #[test]
    fn vanished_dirty_selected_note_is_parked_not_stranded() {
        let (_scratch, store, mut state) = rig("vanished-dirty");
        state.notes = vec![note("other.md", 100, 100)];
        let ghost = note("ghost.md", 100, 100);
        let mut session = NoteSession::new(&ghost);
        session.buffer.set_text("Unsaved title\nbody");
        state.sessions.insert("\nghost.md".to_string(), session);
        state.selected = Some((String::new(), "ghost.md".to_string()));
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
        // Selection moved on, but the text is parked as a draft
        // with a Restore banner, and the person was told.
        assert_eq!(
            state.selected,
            Some((String::new(), "other.md".to_string()))
        );
        assert!(
            toast_text(&state).contains("gone from disk"),
            "{}",
            toast_text(&state)
        );
        assert_eq!(
            state
                .banners
                .iter()
                .filter(|banner| matches!(banner, Banner::Draft { file_name, .. } if file_name == "ghost.md"))
                .count(),
            1
        );
        assert!(store.drafts().iter().any(|draft| {
            draft.file_name == "ghost.md" && draft.content == "Unsaved title\nbody"
        }));
        assert_eq!(state.sessions["\nghost.md"].save, SaveState::Orphan);
        // Reselecting the ghost does not park or banner twice.
        state.selected = Some((String::new(), "ghost.md".to_string()));
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
        assert_eq!(state.banners.len(), 1);
    }

    #[test]
    fn vanished_clean_selected_note_is_quiet() {
        let (_scratch, store, mut state) = rig("vanished-clean");
        state.notes = vec![note("other.md", 100, 100)];
        let ghost = note("ghost.md", 100, 100);
        state
            .sessions
            .insert("\nghost.md".to_string(), NoteSession::new(&ghost));
        state.selected = Some((String::new(), "ghost.md".to_string()));
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
        assert_eq!(
            state.selected,
            Some((String::new(), "other.md".to_string()))
        );
        assert!(state.toast.is_none());
        assert!(state.banners.is_empty());
        assert!(store.drafts().is_empty());
    }

    #[test]
    fn a_failed_park_does_not_bar_the_retry() {
        let (scratch, store, mut state) = rig("vanished-park-fails");
        // A file where the Drafts folder belongs: parking fails.
        let drafts = scratch.path().join("Drafts");
        let _ = std::fs::remove_dir_all(&drafts);
        std::fs::write(&drafts, "not a folder").unwrap();
        state.notes = vec![note("other.md", 100, 100)];
        let ghost = note("ghost.md", 100, 100);
        let mut session = NoteSession::new(&ghost);
        session.buffer.set_text("Unsaved title\nbody");
        state.sessions.insert("\nghost.md".to_string(), session);
        state.selected = Some((String::new(), "ghost.md".to_string()));
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
        // Not parked, no banner — and not marked Orphan, which
        // would bar every later attempt.
        assert!(state.banners.is_empty());
        assert_ne!(state.sessions["\nghost.md"].save, SaveState::Orphan);
        // The blocker clears; the next pass parks it for real.
        std::fs::remove_file(&drafts).unwrap();
        state.selected = Some((String::new(), "ghost.md".to_string()));
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
        assert_eq!(state.banners.len(), 1);
        assert_eq!(state.sessions["\nghost.md"].save, SaveState::Orphan);
        assert!(store.drafts().iter().any(|draft| {
            draft.file_name == "ghost.md" && draft.content == "Unsaved title\nbody"
        }));
    }

    #[test]
    fn trash_move_and_folder_delete_abort_on_unsavable_dirty_session() {
        let (_scratch, store, mut state) = rig("dirty-aborts");
        store.create_folder("Keep").unwrap();
        store.create_folder("Dest").unwrap();
        let saved = store.create_note("Keep", "Disk").unwrap();
        let name = saved.file_name.clone();
        let key = format!("Keep\n{name}");
        let mut session = NoteSession::new(&saved);
        session.buffer.set_text("Unsaved");
        session.load_error = Some("read failed".to_string());
        state.sessions.insert(key.clone(), session);
        state.notes = vec![saved];
        state.selected = None;
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert_eq!(actions.trash_note("Keep", &name), None);
        assert!(!actions.move_note("Keep", &name, "Dest"));
        assert!(!actions.delete_folder("Keep", std::slice::from_ref(&name)));
        assert_eq!(state.sessions.get(&key).unwrap().buffer.text(), "Unsaved");
        assert_eq!(state.notes.len(), 1);
        assert!(state.trash.is_empty());
    }

    #[test]
    fn export_flush_saves_dirty_background_session() {
        let (_scratch, store, mut state) = rig("export-background-dirty");
        let saved = store.create_note("", "Disk").unwrap();
        let name = saved.file_name.clone();
        let key = format!("\n{name}");
        let mut session = NoteSession::new(&saved);
        session.buffer.set_text("Unsaved title\nbody");
        state.sessions.insert(key.clone(), session);
        state.notes = vec![saved];
        state.selected = None;
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        assert!(actions.flush_for_export("", &name));
        assert!(!state.sessions.get(&key).unwrap().dirty());
        assert!(
            store
                .scan_notes()
                .unwrap()
                .iter()
                .any(|n| n.content == "Unsaved title\nbody")
        );
    }

    #[test]
    fn still_selected_clean_session_adopts_refreshed_text() {
        let (_scratch, store, mut state) = rig("refresh-adopts");
        let mut refreshed = note("note.md", 100, 100);
        refreshed.content = "From disk".to_string();
        refreshed.content_hash = "new".to_string();
        let mut opened = refreshed.clone();
        opened.content = "Old".to_string();
        opened.content_hash = "old".to_string();
        state
            .sessions
            .insert("\nnote.md".to_string(), NoteSession::new(&opened));
        state.notes = vec![refreshed];
        state.selected = Some((String::new(), "note.md".to_string()));
        let mut actions = Actions {
            state: &mut state,
            store: &store,
        };
        actions.ensure_selection();
        let session = &state.sessions["\nnote.md"];
        assert_eq!(session.buffer.text(), "From disk");
        assert!(!session.dirty());
    }
}
