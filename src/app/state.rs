//! The living state of the window: which notes exist, which one is open,
//! what is being typed, and every dialog that can stand over it. Drawing and
//! message handling live beside this file; the actions that change files go
//! through the store.

use std::collections::HashMap;
use std::time::Instant;

use crate::model::history::History;
use crate::model::notes::{FolderInfo, Note};
use crate::model::settings::Settings;
use crate::textedit::buffer::Buffer;
use crate::ui::core::{CardCache, FieldEdit, QuickCache};

/// Which notes the list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    NoFolder,
    Folder(String),
    Trash,
    Archive,
}

impl Scope {
    pub fn folder(&self) -> Option<&str> {
        match self {
            Scope::Folder(name) => Some(name),
            Scope::NoFolder => Some(""),
            _ => None,
        }
    }
    /// Trash and Archive are read-only places: notes there are opened
    /// to look at, restored or unarchived, never edited in place.
    pub fn read_only(&self) -> bool {
        matches!(self, Scope::Trash | Scope::Archive)
    }
    pub fn label(&self) -> String {
        match self {
            Scope::All => "All notes".into(),
            Scope::NoFolder => "No folder".into(),
            Scope::Folder(name) => name.clone(),
            Scope::Trash => "Trash".into(),
            Scope::Archive => "Archive".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Created,
    Newest,
    Oldest,
    Az,
}

impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Sort::Created => "Created",
            Sort::Newest => "Newest",
            Sort::Oldest => "Oldest",
            Sort::Az => "A – Z",
        }
    }
}

/// Where keyboard focus is. One place at a time, as in 1.1.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    List,
    Search,
    Editor,
    Find,
    Replace,
    FolderName,
    Dialog,
    Menu,
}

/// What the save line in the editor footer says.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveState {
    Saved,
    Saving,
    Failed(String),
    Conflict,
    Orphan,
}

/// Everything remembered about one open note between visits.
pub struct NoteSession {
    pub buffer: Buffer,
    pub history: History,
    /// Hash of the text the buffer is based on (the conflict token).
    pub base_hash: String,
    /// The text as last written to disk.
    pub saved_text: String,
    pub save: SaveState,
    pub editor_scroll: f32,
    pub preview_scroll: f32,
    pub dirty_since: Option<Instant>,
    /// When this note was last opened or edited: the eviction
    /// order when clean sessions pass the cap.
    pub last_used: Instant,
    pub needs_transcode: bool,
    pub load_error: Option<String>,
}

impl NoteSession {
    pub fn new(note: &Note) -> NoteSession {
        NoteSession {
            buffer: Buffer::from_text(&note.content),
            history: History::new(&note.content, 0),
            base_hash: note.content_hash.clone(),
            saved_text: note.content.clone(),
            save: SaveState::Saved,
            editor_scroll: 0.0,
            preview_scroll: 0.0,
            dirty_since: None,
            last_used: Instant::now(),
            needs_transcode: note.needs_transcode,
            load_error: note.load_error.clone(),
        }
    }
    pub fn read_only(&self) -> bool {
        self.load_error.is_some()
    }
    pub fn dirty(&self) -> bool {
        self.buffer.text() != self.saved_text
    }
}

impl NoteSession {
    /// Stamp the note as just used (opened, selected or typed in).
    pub fn touch(&mut self) {
        self.last_used = Instant::now();
    }
}

/// A dialog standing over the window. One at a time; menus are separate.
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Preferences { page: usize },
    About,
    Shortcuts,
    QuickSwitcher { query: String, active: usize },
    Confirm(Confirm),
    Notice { title: String, message: String },
    Versions { folder: String, file_name: String },
    FolderForm { error: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub title: String,
    pub message: String,
    pub danger: bool,
    pub action: ConfirmAction,
    /// Text field for rename; None for a plain confirm.
    pub input: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConfirmAction {
    TrashNote {
        folder: String,
        file_name: String,
    },
    /// Pinned to the note the dialog named, by content hash: a
    /// different note taking the name before the confirm is
    /// never destroyed on this confirmation.
    DeleteForever {
        file_name: String,
        content_hash: String,
    },
    /// Pinned to the exact notes counted in the dialog: one
    /// arriving in Trash afterwards was never confirmed.
    EmptyTrash {
        pinned: Vec<(String, String)>,
    },
    /// Pinned to the folder's notes at the dialog: drift means
    /// ask again, nothing moves.
    DeleteFolder {
        name: String,
        note_names: Vec<String>,
    },
    RenameFolder {
        name: String,
    },
    /// The draft's identity rides in the action itself, never
    /// in side state another banner could overwrite.
    DraftConflict {
        folder: String,
        file_name: String,
    },
    RestoreBackup,
    ResetSettings,
    /// Closing would lose text that could be neither saved nor
    /// parked as a draft; only this explicit confirm closes.
    CloseUnsaved,
}

/// The exact words on a confirm dialog's confirm button: the act
/// itself, never a bare CONFIRM that could mean anything. Type-to-
/// confirm stays CONFIRM where the app asks for it; these buttons
/// name what they do.
pub fn confirm_button_label(action: &ConfirmAction) -> &'static str {
    match action {
        ConfirmAction::TrashNote { .. } => "Move to Trash",
        ConfirmAction::DeleteForever { .. } => "Delete Forever",
        ConfirmAction::EmptyTrash { .. } => "Empty Trash",
        ConfirmAction::DeleteFolder { .. } => "Delete Folder",
        ConfirmAction::RenameFolder { .. } => "Rename",
        ConfirmAction::DraftConflict { .. } => "Restore",
        ConfirmAction::RestoreBackup => "Restore",
        ConfirmAction::ResetSettings => "Reset Settings",
        ConfirmAction::CloseUnsaved => "Close Anyway",
    }
}

/// A popup menu: where it stands, what it holds, what is highlighted.
#[derive(Clone, Debug)]
pub struct Menu {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub items: Vec<MenuItem>,
    pub active: Option<usize>,
    pub submenu: Option<Box<Menu>>,
    pub kind: MenuKind,
    pub keyboard: bool,
    /// Menu scroll offset when the items are taller than the window.
    pub scroll: f32,
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub hint: Option<String>,
    pub icon: Option<crate::ui::icons::Icon>,
    pub danger: bool,
    pub disabled: bool,
    pub checked: bool,
    pub action: MenuAction,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuKind {
    Note {
        folder: String,
        file_name: String,
        trash: bool,
    },
    Folder {
        name: String,
    },
    Sort,
    MoveTo {
        folder: String,
        file_name: String,
    },
    EditorMore,
    EditorText,
    FolderPick,
    /// Formatting tools that did not fit the toolbar row.
    Toolbar,
    /// Right-click on the blank space of the note list.
    ListBlank,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    None,
    Submenu,
    Pin,
    Duplicate,
    CopyMarkdown,
    ExportNote,
    DownloadNote,
    MoveToFolder(String),
    TrashNote,
    RestoreNote,
    DeleteForever,
    RenameFolder,
    DeleteFolder,
    Sort(Sort),
    FocusMode,
    PreviousVersions,
    Cut,
    Copy,
    Paste,
    SelectAll,
    SpellFix(String),
    SpellAdd(String),
    SpellIgnore(String),
    ReloadNote,
    OverwriteNote,
    SaveCopy,
    ArchiveNote,
    UnarchiveNote,
    ExportHtml,
    ImportFolder,
    DailyNote,
    Undo,
    Redo,
    Find,
    ToolbarTool(usize),
    NewNote,
    NewFolder,
}

/// A banner above the editor.
#[derive(Clone, Debug)]
pub enum Banner {
    Health(Vec<String>),
    Draft {
        folder: String,
        file_name: String,
        title: String,
        changed_on_disk: bool,
        /// Recovered from an unregistered draft body: the note it
        /// belonged to is unknown, so Restore makes a new note.
        recovered_orphan: bool,
    },
    LoadFailed(String),
    SaveFailed {
        folder: String,
        file_name: String,
        title: String,
        error: String,
    },
    /// A newer Folio is on GitHub: View opens About (notes +
    /// Install), Later dismisses this version's banner.
    Update {
        version: String,
    },
}

/// An action a toast offers beside its words (Undo after trashing).
#[derive(Clone, Debug, PartialEq)]
pub enum ToastAction {
    UndoTrash { file_name: String },
}

/// The whole window's state.
pub struct State {
    pub settings: Settings,
    pub notes: Vec<Note>,
    pub trash: Vec<Note>,
    /// Archived notes (adapter-filled until the store archive API
    /// lands; see `app::adapter`).
    pub archive: Vec<Note>,
    /// Bumped whenever the note pools change, so per-frame work keys
    /// on one number instead of hashing every note.
    pub notes_revision: u64,
    /// Notes with no folder, counted on change, not per frame.
    pub root_count: usize,
    pub folders: Vec<FolderInfo>,
    pub scope: Scope,
    pub sort: Sort,
    pub search: String,
    pub search_applied: String,
    pub selected: Option<(String, String)>,
    pub sessions: HashMap<String, NoteSession>,
    pub focus: Focus,
    pub focus_mode: bool,
    pub drawer_open: bool,
    pub dialog: Option<Dialog>,
    pub menu: Option<Menu>,
    pub banners: Vec<Banner>,
    pub list_scroll: f32,
    pub drawer_scroll: f32,
    /// Scroll offset of the open dialog page, reset on open/page change.
    pub dialog_scroll: f32,
    pub find_open: bool,
    pub find_query: String,
    pub replace_text: String,
    pub find_current: usize,
    pub toast: Option<(String, Instant)>,
    pub toast_action: Option<ToastAction>,
    pub settings_dirty_since: Option<Instant>,
    pub list_error: Option<String>,
    pub versions_list: Vec<(String, String, String)>,
    pub folder_name: String,
    /// Settings file could not be read at start: defaults are in
    /// use and saves are held so the file is not overwritten.
    pub settings_corrupt: bool,
    pub update: crate::model::update::UpdateStatus,
    /// Cached visible-note order for its key: searching cloned
    /// every note body and re-ran the search on every frame.
    pub visible_cache: std::cell::RefCell<Option<(u64, Vec<usize>)>>,
    /// Card title/preview/tags/snippet per note revision.
    pub card_cache: std::cell::RefCell<CardCache>,
    /// Quick-switcher ranking per (query, notes revision).
    pub quick_cache: std::cell::RefCell<QuickCache>,
    /// Caret/selection of each one-line field.
    pub search_edit: FieldEdit,
    pub find_edit: FieldEdit,
    pub replace_edit: FieldEdit,
    pub folder_edit: FieldEdit,
    pub confirm_edit: FieldEdit,
    pub quick_edit: FieldEdit,
    /// Last selected-note index: (folder, name, index, in trash pool),
    /// validated before use so a stale index can never pick wrong.
    pub selected_index: std::cell::RefCell<Option<(String, String, usize, u8)>>,
}

impl State {
    pub fn new(settings: Settings) -> State {
        State {
            settings,
            notes: Vec::new(),
            trash: Vec::new(),
            archive: Vec::new(),
            notes_revision: 0,
            root_count: 0,
            folders: Vec::new(),
            scope: Scope::All,
            sort: Sort::Created,
            search: String::new(),
            search_applied: String::new(),
            selected: None,
            sessions: HashMap::new(),
            focus: Focus::List,
            focus_mode: false,
            drawer_open: false,
            dialog: None,
            menu: None,
            banners: Vec::new(),
            list_scroll: 0.0,
            drawer_scroll: 0.0,
            dialog_scroll: 0.0,
            find_open: false,
            find_query: String::new(),
            replace_text: String::new(),
            find_current: 0,
            toast: None,
            toast_action: None,
            settings_dirty_since: None,
            list_error: None,
            versions_list: Vec::new(),
            folder_name: String::new(),
            settings_corrupt: false,
            update: crate::model::update::UpdateStatus::Idle,
            visible_cache: std::cell::RefCell::new(None),
            card_cache: std::cell::RefCell::new(CardCache::default()),
            quick_cache: std::cell::RefCell::new(QuickCache::default()),
            search_edit: FieldEdit::default(),
            find_edit: FieldEdit::default(),
            replace_edit: FieldEdit::default(),
            folder_edit: FieldEdit::default(),
            confirm_edit: FieldEdit::default(),
            quick_edit: FieldEdit::default(),
            selected_index: std::cell::RefCell::new(None),
        }
    }

    pub fn view_mode(&self) -> &str {
        &self.settings.view_mode
    }

    /// The pool the current scope lists.
    pub fn pool(&self) -> &[Note] {
        match self.scope {
            Scope::Trash => &self.trash,
            Scope::Archive => &self.archive,
            _ => &self.notes,
        }
    }

    /// The pools changed: bump the revision every cache keys on, and
    /// recount what the drawer shows.
    pub fn notes_changed(&mut self) {
        self.notes_revision = self.notes_revision.wrapping_add(1);
        self.root_count = self.notes.iter().filter(|n| n.folder.is_empty()).count();
        *self.selected_index.borrow_mut() = None;
    }

    pub fn selected_note(&self) -> Option<&Note> {
        let (folder, name) = self.selected.as_ref()?;
        let pool = self.pool();
        let pool_id = match self.scope {
            Scope::Trash => 1u8,
            Scope::Archive => 2u8,
            _ => 0u8,
        };
        // The cached index is checked against the note itself before
        // it is trusted; a miss falls back to the scan and re-caches.
        if let Some((f, n, index, id)) = self.selected_index.borrow().as_ref()
            && f == folder
            && n == name
            && *id == pool_id
            && let Some(note) = pool.get(*index)
            && &note.folder == folder
            && &note.file_name == name
        {
            return Some(note);
        }
        let found = pool
            .iter()
            .position(|n| &n.folder == folder && &n.file_name == name)
            .map(|index| {
                *self.selected_index.borrow_mut() =
                    Some((folder.clone(), name.clone(), index, pool_id));
                &pool[index]
            });
        found.or_else(|| {
            self.notes
                .iter()
                .find(|n| &n.folder == folder && &n.file_name == name)
        })
    }

    /// The open note's editing session, read only.
    pub fn selected_session(&self) -> Option<&NoteSession> {
        let (folder, name) = self.selected.as_ref()?;
        self.sessions.get(&format!("{folder}\n{name}"))
    }

    pub fn session(&mut self) -> Option<&mut NoteSession> {
        let (folder, name) = self.selected.clone()?;
        self.sessions.get_mut(&format!("{folder}\n{name}"))
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
        self.toast_action = None;
    }

    /// A toast with an Undo button beside its words. It stays longer
    /// than a plain toast so there is time to reach it.
    pub fn toast_undo_trash(&mut self, text: impl Into<String>, file_name: String) {
        self.toast = Some((text.into(), Instant::now()));
        self.toast_action = Some(ToastAction::UndoTrash { file_name });
    }
}

/// The keyboard help, generated from the real bindings. One table:
/// the handler matches these, the dialog prints these.
pub struct Binding {
    pub keys: &'static str,
    pub what: &'static str,
    pub group: &'static str,
}

pub const BINDINGS: &[Binding] = &[
    Binding {
        keys: "Ctrl + N",
        what: "Create new note",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + O",
        what: "Quick switcher — jump to a note (type > for commands)",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + F",
        what: "Search notes, or find in the note while editing",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + Shift + F",
        what: "Focus mode (hide sidebar, center editor)",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + E",
        what: "Cycle Edit / Split / Preview",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + Shift + P",
        what: "Pin / unpin the open note",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + Shift + T",
        what: "Restore the most recently trashed note",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + ,",
        what: "Preferences",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + Shift + D",
        what: "Daily note — today's note, named by its date",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + Tab / Ctrl + Shift + Tab",
        what: "Move through search, folders, scopes, list and command bar, from anywhere",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Tab / Shift + Tab",
        what: "Same ring, outside the editor (Tab indents there; in a dialog it moves between controls)",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + /",
        what: "Show keyboard shortcuts",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Delete",
        what: "Move the open note to Trash, from the list (in Trash: delete forever, asks first)",
        group: "NOTES LIST",
    },
    Binding {
        keys: "F2",
        what: "Rename the selected folder",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + =",
        what: "Zoom in",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + -",
        what: "Zoom out",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Ctrl + 0",
        what: "Reset zoom to 100%",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Esc",
        what: "Close menu or dialog, leave focus mode, clear search",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "↑ / ↓",
        what: "Move through the notes list",
        group: "NOTES LIST",
    },
    Binding {
        keys: "Home / End",
        what: "First / last note in the list",
        group: "NOTES LIST",
    },
    Binding {
        keys: "Enter",
        what: "In search: open the top result",
        group: "NOTES LIST",
    },
    Binding {
        keys: "Shift + F10 / Menu",
        what: "Open the note's or folder's menu (on its Tab stop)",
        group: "NOTES LIST",
    },
    Binding {
        keys: "Ctrl + Z",
        what: "Undo",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + Y",
        what: "Redo",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + B",
        what: "Bold",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + I",
        what: "Italic",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + K",
        what: "Link",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + Shift + X",
        what: "Strikethrough",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + 1 / 2 / 3",
        what: "Heading 1 / 2 / 3 (again to clear)",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + S",
        what: "Save now",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + D",
        what: "Duplicate line or selection",
        group: "EDITOR",
    },
    Binding {
        keys: "Alt + ↑ / ↓",
        what: "Move line up / down",
        group: "EDITOR",
    },
    Binding {
        keys: "F3",
        what: "Next match in find",
        group: "EDITOR",
    },
    Binding {
        keys: "Enter",
        what: "Continue a list, task or quote",
        group: "EDITOR",
    },
    Binding {
        keys: "Tab / Shift + Tab",
        what: "Indent / outdent",
        group: "EDITOR",
    },
    Binding {
        keys: "Ctrl + Enter",
        what: "Replace all (in the replace field)",
        group: "EDITOR",
    },
    Binding {
        keys: "↑ / ↓ / PgUp / PgDn / Space",
        what: "Scroll the preview while reading it",
        group: "EDITOR",
    },
];
