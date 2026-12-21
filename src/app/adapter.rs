//! UI calls into the store features the other lanes added: archive,
//! folder import, HTML export, settings export/import/reset, and
//! sort/scope persistence through the settings file's preserved
//! unknown keys. The pickers are `sys::shell::pick_folder()` /
//! `pick_file()`; a folder import itself runs on the app's worker
//! pool (see `run_import_folder`), settings import is small enough
//! to finish here and answers `SettingsImported` so the app can
//! apply the theme and clear its caches.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::app::actions::plain_error;
use crate::app::state::{Scope, Sort, State};
use crate::store::{ExportFormat, ImportOptions, Store};
use crate::sys::shell;
use crate::ui::core;

/// What an adapter action answered: a toast sentence, or a notice
/// (title, message) when the person needs the whole story.
pub enum AdapterAnswer {
    Toast(String),
    Notice(String, String),
    /// Settings were imported and are already in the state; the
    /// app applies the theme and clears caches, then toasts this.
    SettingsImported(String),
}

/// Archive one note. The caller refreshes pools and selection.
pub fn archive_note(store: &Arc<Store>, folder: &str, name: &str) -> AdapterAnswer {
    match store.archive_notes(&[(folder.to_string(), name.to_string())]) {
        Ok(1) => AdapterAnswer::Toast("Note archived".to_string()),
        Ok(_) => AdapterAnswer::Toast("That note is already archived.".to_string()),
        Err(error) => AdapterAnswer::Toast(format!(
            "Could not archive the note. {}",
            plain_error(&error)
        )),
    }
}

/// Unarchive one note back to no folder.
pub fn unarchive_note(store: &Arc<Store>, name: &str) -> AdapterAnswer {
    match store.unarchive_notes(&[name.to_string()], "") {
        Ok(1) => AdapterAnswer::Toast("Note unarchived".to_string()),
        Ok(_) => AdapterAnswer::Toast("That note is not in the Archive.".to_string()),
        Err(error) => AdapterAnswer::Toast(format!(
            "Could not unarchive the note. {}",
            plain_error(&error)
        )),
    }
}

/// Ask for a folder to import. `None` is a cancel: say nothing.
pub fn pick_import_folder() -> Option<PathBuf> {
    shell::pick_folder()
}

/// Run a folder import (on the worker pool: it can walk and read
/// thousands of files). The answer is the toast sentence: the
/// report summary, or the plain reason it failed. The caller
/// refreshes the note list when this lands.
pub fn run_import_folder(store: &Store, path: &Path) -> Result<String, String> {
    match store.import_folder(path, &ImportOptions::default()) {
        Ok(report) => Ok(format!("Import finished: {}", report.summary())),
        Err(error) => Err(plain_error(&error)),
    }
}

/// Import dropped note files into `dest_folder` (the current
/// folder, empty for the root), duplicate-safe. Small (a drop,
/// not a tree), so it runs where it is called; the caller
/// refreshes and toasts the summary.
pub fn import_dropped_files(
    store: &Store,
    paths: &[PathBuf],
    dest_folder: &str,
) -> Result<String, String> {
    match store.import_files(paths, dest_folder) {
        Ok(report) => Ok(format!("Import finished: {}", report.summary())),
        Err(error) => Err(plain_error(&error)),
    }
}

/// Export one note as HTML into Exports/, like Export Note.
pub fn export_html(store: &Arc<Store>, folder: &str, name: &str) -> AdapterAnswer {
    match store.export_note_as(folder, name, ExportFormat::Html) {
        Ok(path) => AdapterAnswer::Notice(
            "Exported as HTML".to_string(),
            format!("Saved to {}", path.display()),
        ),
        Err(error) => AdapterAnswer::Toast(format!(
            "Could not export the note. {}",
            plain_error(&error)
        )),
    }
}

/// Export every note as HTML into Exports/.
pub fn export_all_html(store: &Arc<Store>) -> AdapterAnswer {
    match store.export_all_as(ExportFormat::Html) {
        Ok(report) => AdapterAnswer::Notice("Exported as HTML".to_string(), report.summary()),
        Err(error) => AdapterAnswer::Toast(format!(
            "Could not export the notes. {}",
            plain_error(&error)
        )),
    }
}

/// Export the settings file into Downloads.
pub fn export_settings(store: &Arc<Store>) -> AdapterAnswer {
    let downloads = crate::sys::shell::downloads_dir();
    match store.export_settings(downloads.as_deref()) {
        Ok(path) => AdapterAnswer::Notice(
            "Settings exported".to_string(),
            format!("Saved to {}", path.display()),
        ),
        Err(error) => AdapterAnswer::Toast(format!(
            "Could not export settings. {}",
            plain_error(&error)
        )),
    }
}

/// Pick a settings file and import it. The imported settings go
/// into the state here (sort/scope words included); the answer
/// tells the app to apply the theme and clear its caches. A
/// cancel says nothing at all (`None`).
pub fn import_settings(store: &Arc<Store>, state: &mut State) -> Option<AdapterAnswer> {
    let path = shell::pick_file()?;
    Some(match store.import_settings(&path) {
        Ok(report) => {
            state.settings = report.settings;
            state.settings_corrupt = false;
            load_view_prefs(state);
            AdapterAnswer::SettingsImported(if report.from_newer_version {
                "Settings imported. They came from a newer Folio; unknown settings were kept."
                    .to_string()
            } else {
                "Settings imported".to_string()
            })
        }
        Err(error) => AdapterAnswer::Toast(format!(
            "Could not import settings. {}",
            plain_error(&error)
        )),
    })
}

/// Reset every setting to its default through the store rotation,
/// so the previous settings stay recoverable. Also resets the
/// saved sort/scope.
pub fn reset_settings(store: &Arc<Store>, state: &mut State) -> AdapterAnswer {
    match store.reset_settings() {
        Ok(settings) => {
            state.settings = settings;
            state.sort = Sort::Created;
            state.scope = Scope::All;
            AdapterAnswer::Toast("Settings reset".to_string())
        }
        Err(error) => {
            AdapterAnswer::Toast(format!("Could not reset settings. {}", plain_error(&error)))
        }
    }
}

/// The saved sort/scope words for the current state.
pub fn view_pref_words(state: &State) -> (String, String) {
    let sort = core::sort_word(match state.sort {
        Sort::Created => "created",
        Sort::Newest => "newest",
        Sort::Oldest => "oldest",
        Sort::Az => "az",
    })
    .to_string();
    let scope = match &state.scope {
        Scope::All => core::scope_word("all", None),
        Scope::NoFolder => core::scope_word("no-folder", None),
        Scope::Folder(name) => core::scope_word("folder", Some(name)),
        Scope::Trash => core::scope_word("trash", None),
        Scope::Archive => core::scope_word("archive", None),
    };
    (sort, scope)
}

/// Apply saved sort/scope words to the state. Unknown words fall
/// back safely; a saved folder that no longer exists falls back to
/// all notes (run after the first refresh, when folders are known).
pub fn apply_view_pref_words(state: &mut State, sort_word: &str, scope_word: &str) {
    state.sort = match core::sort_word(sort_word) {
        "newest" => Sort::Newest,
        "oldest" => Sort::Oldest,
        "az" => Sort::Az,
        _ => Sort::Created,
    };
    let (scope, folder) = core::parse_scope_word(scope_word);
    state.scope = match scope {
        "no-folder" => Scope::NoFolder,
        "trash" => Scope::Trash,
        "archive" => Scope::Archive,
        "folder" => {
            let name = folder.unwrap_or_default();
            if state.folders.iter().any(|f| f.name == name) {
                Scope::Folder(name)
            } else {
                Scope::All
            }
        }
        _ => Scope::All,
    };
}

/// One preserved settings key as a plain word, when it holds a JSON
/// string.
fn extra_word(state: &State, key: &str) -> Option<String> {
    state
        .settings
        .extra_keys
        .iter()
        .find(|(name, _)| name == key)
        .and_then(|(_, value)| {
            let value = value.trim();
            let inner = value.strip_prefix('"')?.strip_suffix('"')?;
            Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
        })
}

/// Load the saved sort/scope from the settings' preserved keys.
/// Call after settings load and the first refresh.
pub fn load_view_prefs(state: &mut State) {
    let sort = extra_word(state, "sort").unwrap_or_default();
    let scope = extra_word(state, "scope").unwrap_or_default();
    if !sort.is_empty() || !scope.is_empty() {
        apply_view_pref_words(state, &sort, &scope);
    }
}

/// Write the current sort/scope into the settings' preserved keys.
/// The caller marks settings dirty; the normal debounced save (and
/// the close flush) writes them, unknown-key safe.
pub fn save_view_prefs(state: &mut State) {
    let (sort, scope) = view_pref_words(state);
    for (key, word) in [("sort", sort), ("scope", scope)] {
        let value = format!("\"{}\"", word.replace('\\', "\\\\").replace('"', "\\\""));
        match state
            .settings
            .extra_keys
            .iter_mut()
            .find(|(name, _)| name == key)
        {
            Some((_, existing)) => *existing = value,
            None => state.settings.extra_keys.push((key.to_string(), value)),
        }
    }
}
