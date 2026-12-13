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

/// Which notes the list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    NoFolder,
    Folder(String),
    Trash,
}

impl Scope {
    pub fn folder(&self) -> Option<&str> {
        match self {
            Scope::Folder(name) => Some(name),
            Scope::NoFolder => Some(""),
            _ => None,
        }
    }
    pub fn label(&self) -> String {
        match self {
            Scope::All => "All notes".into(),
            Scope::NoFolder => "No folder".into(),
            Scope::Folder(name) => name.clone(),
            Scope::Trash => "Trash".into(),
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
    TrashNote { folder: String, file_name: String },
    DeleteForever { file_name: String },
    EmptyTrash,
    DeleteFolder { name: String },
    RenameFolder { name: String },
    DraftConflict,
    RestoreBackup,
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
    },
    LoadFailed(String),
    SaveFailed {
        folder: String,
        file_name: String,
        title: String,
        error: String,
    },
}

/// The whole window's state.
pub struct State {
    pub settings: Settings,
    pub notes: Vec<Note>,
    pub trash: Vec<Note>,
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
    pub settings_dirty_since: Option<Instant>,
    pub list_error: Option<String>,
    pub versions_list: Vec<(String, String, String)>,
    pub folder_name: String,
    pub pending_draft: Option<(String, String)>,
    /// Settings file could not be read at start: defaults are in
    /// use and saves are held so the file is not overwritten.
    pub settings_corrupt: bool,
    /// Cached visible-note order for its key: searching cloned
    /// every note body and re-ran the search on every frame.
    pub visible_cache: std::cell::RefCell<Option<(u64, Vec<usize>)>>,
}

impl State {
    pub fn new(settings: Settings) -> State {
        State {
            settings,
            notes: Vec::new(),
            trash: Vec::new(),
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
            settings_dirty_since: None,
            list_error: None,
            versions_list: Vec::new(),
            folder_name: String::new(),
            pending_draft: None,
            settings_corrupt: false,
            visible_cache: std::cell::RefCell::new(None),
        }
    }

    pub fn view_mode(&self) -> &str {
        &self.settings.view_mode
    }

    pub fn selected_note(&self) -> Option<&Note> {
        let (folder, name) = self.selected.as_ref()?;
        let pool = if self.scope == Scope::Trash {
            &self.trash
        } else {
            &self.notes
        };
        pool.iter()
            .find(|n| &n.folder == folder && &n.file_name == name)
            .or_else(|| {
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
        what: "Quick switcher — jump to a note",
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
        keys: "Ctrl + /",
        what: "Show keyboard shortcuts",
        group: "EVERYWHERE",
    },
    Binding {
        keys: "Delete",
        what: "Move the open note to Trash",
        group: "EVERYWHERE",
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
        keys: "Shift + F10",
        what: "Open the note's menu",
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
];
