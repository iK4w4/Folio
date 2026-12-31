//! Folders: the registry is the source of truth, so a folder
//! exists even when its directory could not be made, and a real
//! directory on disk is listed even when unregistered. Deleting a
//! folder moves its notes to the root; that is the one outcome.

use std::collections::HashSet;
use std::fs;

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::names::{
    clean_folder_name, md_stem, name_identity, stem_fitting, validate_folder_name,
};
use crate::model::notes::{
    FolderInfo, has_md_extension, is_symlink_path, note_names_except, read_note_file,
};
use crate::model::registries;
use crate::store::Store;

impl Store {
    /// Every folder: registered names that are usable, plus real
    /// directories, deduplicated without regard to case, sorted by
    /// lowercase name. `Root` is never a folder.
    pub fn folders(&self) -> Result<Vec<FolderInfo>> {
        let notes_dir = self.notes_dir();
        let mut names: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for name in registries::read_folders(&self.folders_path()) {
            if name.eq_ignore_ascii_case("root") {
                continue;
            }
            if clean_folder_name(&name).as_deref() == Some(name.as_str())
                && seen.insert(name_identity(&name))
            {
                names.push(name);
            }
        }
        if let Ok(entries) = fs::read_dir(&notes_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !is_symlink_path(&path) {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.eq_ignore_ascii_case("root") {
                        continue;
                    }
                    if seen.insert(name_identity(&name)) {
                        names.push(name);
                    }
                }
            }
        }
        let mut folders = Vec::new();
        for name in names {
            let mut count = 0;
            let dir = self
                .resolve_folder_dir(&name)
                .unwrap_or_else(|_| notes_dir.join(&name));
            if dir.is_dir()
                && !is_symlink_path(&dir)
                && let Ok(subs) = fs::read_dir(&dir)
            {
                for sub in subs.flatten() {
                    let path = sub.path();
                    if path.is_file() && !is_symlink_path(&path) && has_md_extension(&path) {
                        count += 1;
                    }
                }
            }
            folders.push(FolderInfo { name, count });
        }
        folders.sort_by_key(|folder| folder.name.to_lowercase());
        Ok(folders)
    }

    /// Create a folder: registered first, directory made when
    /// possible, so the folder exists either way.
    pub fn create_folder(&self, name: &str) -> Result<bool> {
        self.check_top_dirs()?;
        if let Some(message) = validate_folder_name(name) {
            return Err(Error::new(Kind::InvalidName, message));
        }
        let clean_name = name.trim().to_string();
        let path = self.notes_dir().join(&clean_name);
        if path.symlink_metadata().is_ok() && (is_symlink_path(&path) || !path.is_dir()) {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        let _guard = self.lock_registry();
        let mut names = registries::read_folders(&self.folders_path());
        if names
            .iter()
            .any(|n| name_identity(n) == name_identity(&clean_name))
            || crate::model::notes::sorted_subfolders(&self.notes_dir())
                .iter()
                .any(|(disk, _)| {
                    name_identity(disk) == name_identity(&clean_name) && disk != &clean_name
                })
        {
            return Err(Error::new(
                Kind::NameExists,
                "A folder with that name already exists.",
            ));
        }
        let mut registry_ok = true;
        let mut registry_err = String::new();
        if !names.contains(&clean_name) {
            names.push(clean_name.clone());
            if let Err(cause) = registries::write_folders(&self.folders_path(), &names) {
                registry_ok = false;
                registry_err = cause.message;
            }
        }
        let mut dir_ok = path.exists();
        if !dir_ok {
            dir_ok = fs::create_dir_all(&path).is_ok();
        }
        if registry_ok && dir_ok {
            return Ok(true);
        }
        if registry_ok || dir_ok {
            // The folder exists one way; say so in the log
            // instead of silently diverging registry and disk.
            self.log_line(&format!(
                "create_folder {clean_name}: registry_ok={registry_ok} dir_ok={dir_ok} ({registry_err})"
            ));
            return Ok(true);
        }
        Err(Error::new(
            Kind::Io,
            format!(
                "Could not create folder '{clean_name}' (registry: {registry_err}; path: {})",
                path.display()
            ),
        ))
    }

    /// Rename a folder. Trash records, pins and drafts follow; a
    /// registry failure rolls the directory back.
    pub fn rename_folder(&self, old_name: &str, new_name: &str) -> Result<bool> {
        self.check_top_dirs()?;
        if let Some(message) = validate_folder_name(new_name) {
            // The one plain-words rule, with the old wording kept
            // for the plain refusal the app already showed.
            let message = if message.starts_with("Enter a folder") {
                "Invalid new folder name".to_string()
            } else {
                message
            };
            return Err(Error::new(Kind::InvalidName, message));
        }
        let clean_new = new_name.trim().to_string();
        let clean_old = clean_folder_name(old_name.trim())
            .filter(|clean| clean == old_name.trim())
            .filter(|clean| !clean.eq_ignore_ascii_case("root"))
            .ok_or_else(|| Error::new(Kind::InvalidName, "Invalid folder name"))?;
        if clean_old == clean_new {
            return Ok(true);
        }
        if name_identity(&clean_old) == name_identity(&clean_new) {
            return Err(Error::new(
                Kind::InvalidName,
                "Case-only folder renames are not supported.",
            ));
        }
        let notes_dir = self.notes_dir();
        // The directory as it is spelled on disk, which may differ
        // from the registry spelling in case or normalisation.
        let old_path = self
            .resolve_folder_dir(&clean_old)
            .unwrap_or_else(|_| notes_dir.join(&clean_old));
        let new_path = notes_dir.join(&clean_new);
        let _guard = self.lock_registry();
        let mut names = registries::read_folders(&self.folders_path());
        let registered = names
            .iter()
            .any(|n| name_identity(n) == name_identity(&clean_old));
        let old_on_disk = old_path.is_dir() && !is_symlink_path(&old_path);
        if is_symlink_path(&old_path) {
            return Err(Error::new(Kind::InvalidName, "Invalid folder name"));
        }
        // Nothing to rename: a new name that already sits on disk
        // is not adopted, and no records are retagged to it.
        if !registered && !old_on_disk {
            return Ok(false);
        }
        if names
            .iter()
            .any(|n| name_identity(n) == name_identity(&clean_new))
        {
            return Err(Error::new(
                Kind::NameExists,
                "A folder with that name already exists.",
            ));
        }
        if new_path.symlink_metadata().is_ok() {
            return Err(Error::new(
                Kind::NameExists,
                "A folder with that name already exists.",
            ));
        }
        let mut dir_renamed = false;
        if old_on_disk {
            atomic::rename_new_with_retry_locked(&old_path, &new_path).map_err(|cause| {
                if atomic::is_already_exists(&cause) {
                    Error::new(Kind::NameExists, "A folder with that name already exists.")
                        .with_path(&new_path)
                } else {
                    Error::caused(Kind::Io, "Could not rename folder directory", cause)
                        .with_path(&old_path)
                }
            })?;
            dir_renamed = true;
        }
        if registered {
            for name in names.iter_mut() {
                if name_identity(name) == name_identity(&clean_old) {
                    *name = clean_new.clone();
                }
            }
        } else {
            // A disk-only folder: register the new name.
            names.push(clean_new.clone());
        }
        if let Err(cause) = registries::write_folders(&self.folders_path(), &names) {
            if dir_renamed
                && let Err(rollback) = atomic::rename_new_with_retry_locked(&new_path, &old_path)
            {
                self.log_line(&format!(
                    "rename_folder {clean_old} -> {clean_new}: registry write failed and rollback failed ({rollback}); folder is on disk as {clean_new}"
                ));
            }
            return Err(cause);
        }
        // Records follow only once the registry has landed, so a
        // rolled-back rename leaves them naming the old folder.
        let old_label = if dir_renamed {
            self.folder_label_of_dir(&old_path)
        } else {
            clean_old.clone()
        };
        for from in [&clean_old, &old_label] {
            self.rename_trash_folder(from, &clean_new);
            self.rename_pins_folder(from, &clean_new);
            self.retag_folder_drafts(from, &clean_new);
        }
        if dir_renamed {
            self.retag_folder_writes(&old_path, &new_path);
        }
        self.mark_changed();
        Ok(true)
    }

    fn retag_folder_writes(&self, old_dir: &std::path::Path, new_dir: &std::path::Path) {
        if let Ok(entries) = fs::read_dir(new_dir) {
            for entry in entries.flatten() {
                let new_path = entry.path();
                if new_path.is_file()
                    && !is_symlink_path(&new_path)
                    && has_md_extension(&new_path)
                    && let Some(name) = new_path.file_name()
                {
                    self.note_removed(&old_dir.join(name));
                    self.note_written(&new_path, &read_note_file(&new_path).content);
                }
            }
        }
    }

    /// Repair an unsafe folder name (trailing dot, reserved,
    /// overlong, spoofing characters): rename the directory to
    /// a safe derived name, register it, and retag pins, trash
    /// records and drafts. Returns the new folder name.
    pub fn repair_folder(&self, folder: &str) -> Result<String> {
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        let notes_dir = self.notes_dir();
        let old_path = crate::model::notes::sorted_subfolders(&notes_dir)
            .into_iter()
            .find(|(name, _)| name == folder || name_identity(name) == name_identity(folder))
            .map(|(_, path)| path)
            .ok_or_else(|| Error::new(Kind::NotFound, "Folder not found."))?;
        if validate_folder_name(folder).is_none()
            && !folder.eq_ignore_ascii_case("root")
            && clean_folder_name(folder).as_deref() == Some(folder.trim())
        {
            return Ok(folder.trim().to_string());
        }
        // Derived safe name: cleaned, or "Folder" when nothing
        // usable remains; suffixed until free.
        let base = clean_folder_name(folder)
            .filter(|name| !name.eq_ignore_ascii_case("root"))
            .unwrap_or_else(|| {
                let cleaned: String = folder
                    .chars()
                    .map(|c| {
                        if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                            || c.is_control()
                            || crate::model::names::is_spoofing_char(c)
                        {
                            '-'
                        } else {
                            c
                        }
                    })
                    .collect();
                let cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
                let cleaned: String = cleaned.chars().take(80).collect();
                if cleaned.is_empty()
                    || cleaned.eq_ignore_ascii_case("root")
                    || crate::model::names::is_reserved_device_name(
                        cleaned.split('.').next().unwrap_or(""),
                    )
                {
                    format!("Folder-{cleaned}")
                        .trim_end_matches('-')
                        .to_string()
                } else {
                    cleaned
                }
            });
        let mut candidate = base.clone();
        let mut n = 2u32;
        while notes_dir.join(&candidate).symlink_metadata().is_ok() {
            candidate = format!("{base} {n}");
            n += 1;
        }
        let new_path = notes_dir.join(&candidate);
        atomic::rename_new_with_retry_locked(&old_path, &new_path).map_err(|cause| {
            if atomic::is_already_exists(&cause) {
                Error::new(Kind::NameExists, "A folder with that name already exists.")
                    .with_path(&new_path)
            } else {
                Error::caused(Kind::Io, "cannot rename the folder", cause).with_path(&old_path)
            }
        })?;
        let mut names = registries::read_folders(&self.folders_path());
        names.retain(|name| name_identity(name) != name_identity(folder));
        if !names
            .iter()
            .any(|name| name_identity(name) == name_identity(&candidate))
        {
            names.push(candidate.clone());
        }
        if let Err(cause) = registries::write_folders(&self.folders_path(), &names) {
            self.log_line(&format!(
                "repair_folder {folder} -> {candidate}: registry write failed: {}",
                cause.message
            ));
        }
        self.rename_trash_folder(folder, &candidate);
        self.rename_pins_folder(folder, &candidate);
        self.retag_folder_drafts(folder, &candidate);
        self.mark_changed();
        Ok(candidate)
    }

    /// Delete a folder, moving its notes to the root under free
    /// names. Non-note leftovers keep the folder and are reported,
    /// never deleted.
    pub fn delete_folder(&self, name: &str) -> Result<bool> {
        self.delete_folder_pinned(name, None)
    }

    /// Delete a folder only while it still holds exactly the
    /// notes the confirmation named: a note that arrived (or
    /// left) after the dialog opened means the folder being
    /// confirmed is no longer the folder on disk, so nothing
    /// moves and the caller asks again with the true contents.
    pub fn delete_folder_pinned(
        &self,
        name: &str,
        expected_notes: Option<&[String]>,
    ) -> Result<bool> {
        self.check_top_dirs()?;
        let clean = clean_folder_name(name.trim())
            .filter(|clean| clean == name.trim())
            .filter(|clean| !clean.eq_ignore_ascii_case("root"))
            .ok_or_else(|| Error::new(Kind::InvalidName, "Invalid folder name"))?;
        let _guard = self.lock_registry();
        let notes_dir = self.notes_dir();
        let folder_path = self.resolve_folder_dir(&clean)?;
        let existed_on_disk =
            folder_path.exists() && folder_path.is_dir() && !is_symlink_path(&folder_path);
        if let Some(expected) = expected_notes {
            let mut current: Vec<String> = Vec::new();
            if existed_on_disk && let Ok(entries) = fs::read_dir(&folder_path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !is_symlink_path(&path)
                        && path.is_file()
                        && has_md_extension(&path)
                        && let Some(file_name) = path.file_name().and_then(|f| f.to_str())
                    {
                        current.push(file_name.to_string());
                    }
                }
            }
            let mut expected: Vec<String> = expected.to_vec();
            current.sort();
            expected.sort();
            if current != expected {
                return Err(Error::new(
                    Kind::Conflict,
                    "That folder's notes changed since you were asked. Nothing was deleted.",
                ));
            }
        }
        if existed_on_disk {
            // Names taken anywhere outside this folder: a name free
            // in the root can still be taken in another folder.
            let mut taken = note_names_except(&notes_dir, &folder_path);
            let mut move_failures = 0usize;
            if let Ok(entries) = fs::read_dir(&folder_path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if is_symlink_path(&path) {
                        continue;
                    }
                    if path.is_file()
                        && has_md_extension(&path)
                        && let Some(file_name) = path.file_name().and_then(|f| f.to_str())
                    {
                        let stem = md_stem(file_name);
                        let mut candidate = file_name.to_string();
                        let mut n = 1u32;
                        while taken.contains(&name_identity(&candidate))
                            || notes_dir.join(&candidate).exists()
                        {
                            let suffix = format!("_{n}.md");
                            candidate = format!("{}{suffix}", stem_fitting(stem, &suffix));
                            if n == u32::MAX {
                                let suffix = format!("_{n}_{}.md", atomic::random_u64());
                                candidate = format!("{}{suffix}", stem_fitting(stem, &suffix));
                                break;
                            }
                            n += 1;
                        }
                        taken.insert(name_identity(&candidate));
                        let new_dest = notes_dir.join(&candidate);
                        if atomic::rename_new_with_retry_locked(&path, &new_dest).is_err() {
                            move_failures += 1;
                        } else {
                            self.note_removed(&path);
                            self.note_written(&new_dest, &read_note_file(&new_dest).content);
                            self.transfer_pin(&clean, file_name, "", &candidate);
                            self.retag_draft(&clean, file_name, "", &candidate);
                            if candidate != file_name {
                                // A suffix means another note may
                                // still use the shared old history
                                // key: copy, never take it away.
                                // (An unchanged name keeps the
                                // same key, so nothing moves.)
                                self.copy_shared_history_dir(file_name, &candidate);
                            }
                        }
                    }
                }
            }
            if move_failures > 0 {
                self.mark_changed();
                return Err(Error::new(
                    Kind::Partial,
                    format!(
                        "{move_failures} note(s) could not be moved to the root folder (the destination may be locked or read-only)."
                    ),
                ));
            }
            match fs::remove_dir(&folder_path) {
                Ok(()) => {}
                Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {}
                Err(cause) => {
                    self.mark_changed();
                    return Err(Error::new(
                        Kind::Io,
                        format!(
                            "Folder still contains items that are not notes ({cause}). Move or delete them first."
                        ),
                    ));
                }
            }
        }
        let mut names = registries::read_folders(&self.folders_path());
        let before = names.len();
        names.retain(|n| name_identity(n) != name_identity(&clean));
        if names.len() != before {
            registries::write_folders(&self.folders_path(), &names)?;
            self.mark_changed();
            return Ok(true);
        }
        if existed_on_disk {
            self.mark_changed();
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn create_folder_appears_in_get_folders() {
        let scratch = Scratch::new("create-folder");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("testfolder").unwrap());
        assert!(store.notes_dir().join("testfolder").is_dir());
        let folders = store.folders().unwrap();
        assert!(
            folders.iter().any(|f| f.name == "testfolder"),
            "{folders:?}"
        );
    }

    #[test]
    fn create_folder_rejects_empty_name() {
        let scratch = Scratch::new("create-folder-empty");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder(" ").is_err());
        assert!(store.create_folder("").is_err());
    }

    #[test]
    fn create_folder_rejects_invalid_windows_names() {
        let scratch = Scratch::new("create-folder-invalid");
        let store = Store::for_test(scratch.path());
        for bad in [
            "CON",
            "con",
            "PRN",
            "AUX",
            "NUL",
            "COM1",
            "LPT9",
            "COM1.txt",
            "My Folder.",
        ] {
            assert!(
                store.create_folder(bad).is_err(),
                "name {bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn get_folders_ignores_root_in_registry() {
        let scratch = Scratch::new("folders-root-registry");
        let store = Store::for_test(scratch.path());
        registries::write_folders(&store.folders_path(), &["Root".to_string()]).unwrap();
        let folders = store.folders().unwrap();
        assert!(
            !folders.iter().any(|f| f.name.eq_ignore_ascii_case("root")),
            "{folders:?}"
        );
    }

    #[test]
    fn get_folders_ignores_root_directory_on_disk() {
        let scratch = Scratch::new("folders-root-disk");
        let store = Store::for_test(scratch.path());
        fs::create_dir_all(store.notes_dir().join("Root")).unwrap();
        let folders = store.folders().unwrap();
        assert!(
            !folders.iter().any(|f| f.name.eq_ignore_ascii_case("root")),
            "{folders:?}"
        );
    }

    #[test]
    fn create_folder_trims_and_keeps_good_names() {
        let scratch = Scratch::new("create-folder-trims");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder(" trimmed ").unwrap());
        assert!(store.notes_dir().join("trimmed").is_dir());
    }

    #[test]
    fn create_folder_rejects_symlinked_directory() {
        let scratch = Scratch::new("create-folder-symlink");
        let store = Store::for_test(scratch.path());
        let target = store.notes_dir().join("symlinktarget");
        fs::create_dir_all(&target).unwrap();
        let linked = {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&target, store.notes_dir().join("symlinkfolder")).is_ok()
            }
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_dir(&target, store.notes_dir().join("symlinkfolder"))
                    .is_ok()
            }
            #[cfg(not(any(unix, windows)))]
            {
                false
            }
        };
        if !linked {
            return;
        }
        assert!(store.create_folder("symlinkfolder").is_err());
        assert!(
            !registries::read_folders(&store.folders_path())
                .iter()
                .any(|n| n == "symlinkfolder"),
            "the symlinked name must not be registered"
        );
    }

    #[test]
    fn rename_folder_moves_dir_and_notes() {
        let scratch = Scratch::new("rename-folder");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("oldfolder").unwrap());
        let note = store.create_note("oldfolder", "rename test note").unwrap();
        assert!(store.rename_folder("oldfolder", "newfolder").unwrap());
        assert!(!store.notes_dir().join("oldfolder").exists());
        assert!(store.notes_dir().join("newfolder").is_dir());
        assert!(
            store
                .notes_dir()
                .join("newfolder")
                .join(&note.file_name)
                .exists()
        );
    }

    #[test]
    fn delete_folder_pinned_refuses_when_contents_drifted() {
        let scratch = Scratch::new("folder-pinned");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("Work").unwrap());
        let note = store.create_note("Work", "confirmed note").unwrap();
        // A note arriving after the dialog opened: refuse whole.
        fs::write(store.notes_dir().join("Work").join("late.md"), "late").unwrap();
        let err = store
            .delete_folder_pinned("Work", Some(std::slice::from_ref(&note.file_name)))
            .unwrap_err();
        assert_eq!(err.kind, Kind::Conflict);
        assert!(
            store
                .notes_dir()
                .join("Work")
                .join(&note.file_name)
                .exists()
        );
        assert!(store.notes_dir().join("Work").join("late.md").exists());
        // The exact confirmed set deletes.
        let mut names = vec![note.file_name.clone(), "late.md".to_string()];
        names.sort();
        assert!(store.delete_folder_pinned("Work", Some(&names)).unwrap());
        assert!(!store.notes_dir().join("Work").exists());
    }

    #[test]
    fn delete_folder_removes_dir() {
        let scratch = Scratch::new("delete-folder");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("delfolder").unwrap());
        assert!(store.delete_folder("delfolder").unwrap());
        assert!(!store.notes_dir().join("delfolder").exists());
    }

    #[test]
    fn delete_folder_keeps_notes_when_asked() {
        let scratch = Scratch::new("delete-folder-keeps");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("keepfolder").unwrap());
        let note = store.create_note("keepfolder", "keep me").unwrap();
        assert!(store.delete_folder("keepfolder").unwrap());
        assert!(!store.notes_dir().join("keepfolder").exists());
        assert!(
            store.notes_dir().join(&note.file_name).exists(),
            "note should have moved to root"
        );
    }

    #[test]
    fn delete_folder_keeps_notes_without_duplicate_names() {
        let scratch = Scratch::new("delete-folder-duplicates");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("dupA").unwrap());
        assert!(store.create_folder("dupB").unwrap());
        let name = "dupname.md";
        fs::write(store.notes_dir().join("dupA").join(name), "FROM A").unwrap();
        fs::write(store.notes_dir().join("dupB").join(name), "FROM B").unwrap();
        assert!(store.delete_folder("dupA").unwrap());
        assert!(store.notes_dir().join("dupB").join(name).exists());
        let notes = store.scan_notes().unwrap();
        let from_a: Vec<_> = notes.iter().filter(|n| n.content == "FROM A").collect();
        assert_eq!(from_a.len(), 1);
        assert_ne!(from_a[0].file_name, name, "A's moved note must be suffixed");
        assert_eq!(from_a[0].folder, "");
    }

    #[test]
    fn registry_folder_survives_without_directory() {
        let scratch = Scratch::new("registry-folder");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("regfolder").unwrap());
        let _ = fs::remove_dir_all(store.notes_dir().join("regfolder"));
        let folders = store.folders().unwrap();
        assert!(
            folders.iter().any(|f| f.name == "regfolder"),
            "registry folder must appear even without a directory"
        );
        assert!(store.delete_folder("regfolder").unwrap());
        let folders = store.folders().unwrap();
        assert!(!folders.iter().any(|f| f.name == "regfolder"));
    }

    #[test]
    fn rename_folder_rejects_a_name_already_in_the_registry() {
        let scratch = Scratch::new("rename-folder-registry");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("renamesrc").unwrap());
        assert!(store.create_folder("renamedst").unwrap());
        let _ = fs::remove_dir_all(store.notes_dir().join("renamesrc"));
        assert!(store.rename_folder("renamesrc", "renamedst").is_err());
        let names = registries::read_folders(&store.folders_path());
        assert_eq!(
            names.iter().filter(|n| *n == "renamedst").count(),
            1,
            "{names:?}"
        );
    }

    #[test]
    fn rename_folder_carries_pins_and_drafts() {
        let scratch = Scratch::new("rename-folder-pins");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("renpinsrc").unwrap());
        let note = store.create_note("renpinsrc", "rename pins").unwrap();
        assert!(
            store
                .toggle_pin("renpinsrc", &note.file_name, true)
                .unwrap()
        );
        store
            .save_draft("renpinsrc", &note.file_name, "parked in old folder", "base")
            .unwrap();
        assert!(store.rename_folder("renpinsrc", "renpindst").unwrap());
        let notes = store.scan_notes().unwrap();
        let back = notes
            .iter()
            .find(|n| n.file_name == note.file_name)
            .unwrap();
        assert_eq!(back.folder, "renpindst");
        assert!(back.pinned, "the pin must follow the folder rename");
        let drafts = store.drafts();
        let draft = drafts
            .iter()
            .find(|d| d.file_name == note.file_name)
            .unwrap();
        assert_eq!(draft.folder, "renpindst");
        assert_eq!(draft.content, "parked in old folder");
    }

    #[test]
    fn move_notes_reports_false_when_nothing_matches() {
        let scratch = Scratch::new("move-nothing");
        let store = Store::for_test(scratch.path());
        let moved = store
            .move_notes(&[(String::new(), "moveghost.md".to_string())], "")
            .unwrap();
        assert!(!moved, "an all-miss batch reports moved=false");
        let moved = store
            .move_notes(&[(String::new(), "not a note.txt".to_string())], "")
            .unwrap();
        assert!(!moved, "an invalid name reports moved=false");
    }

    #[test]
    fn rename_folder_never_adopts_an_existing_folder() {
        let scratch = Scratch::new("rename-ghost");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("realfolder").unwrap());
        // The old name never existed: the real folder must not be
        // registered or retagged as the rename's result.
        assert!(!store.rename_folder("ghostfolder", "realfolder").unwrap());
        assert!(!store.rename_folder("ghostfolder", "newfolder").unwrap());
        assert!(store.rename_folder("realfolder", "realfolder").unwrap());
    }

    #[test]
    fn a_folder_label_with_a_slash_resolves_nowhere() {
        let scratch = Scratch::new("folder-slash");
        let store = Store::for_test(scratch.path());
        assert!(store.create_folder("ab").unwrap());
        assert!(store.resolve_folder_dir("a/b").is_err());
        assert!(store.create_note("a/b", "wrong folder").is_err());
        assert!(store.scan_notes().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_is_not_a_folder() {
        let scratch = Scratch::new("folder-broken-link");
        let store = Store::for_test(scratch.path());
        let outside = scratch.path().join("outside-target");
        std::os::unix::fs::symlink(&outside, store.notes_dir().join("linked")).unwrap();
        assert!(store.resolve_folder_dir("linked").is_err());
        assert!(store.create_folder("linked").is_err());
        assert!(store.create_note("linked", "escape").is_err());
        assert!(!outside.exists(), "nothing may be created through the link");
        // A plain file at the folder path is not a folder either.
        fs::write(store.notes_dir().join("afile"), "x").unwrap();
        assert!(store.create_folder("afile").is_err());
    }
}
