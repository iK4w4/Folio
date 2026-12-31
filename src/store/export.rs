//! Export and restore: copies into `Exports/` or Downloads under
//! a free name, never over a different note; the backup copy into
//! Documents; and restoring missing notes from the backup without
//! overwriting anything live, with 1.1.0's exact messages.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::backup::{self, Integrity};
use crate::model::names::{MAX_CONTENT_BYTES, is_safe_bare_md_name, name_identity};
use crate::model::notes::{has_md_extension, read_note_file};
use crate::store::Store;

/// An export file format for one note or all notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Markdown,
    Text,
    Html,
}

impl ExportFormat {
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Markdown => "md",
            ExportFormat::Text => "txt",
            ExportFormat::Html => "html",
        }
    }
}

/// One note an export-all run did not export, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSkip {
    pub folder: String,
    pub file_name: String,
    pub reason: String,
}

/// The outcome of an export-all run: every note is either in
/// `exported` or named in `skipped`, never silently dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReport {
    pub dir: PathBuf,
    pub exported: Vec<PathBuf>,
    pub skipped: Vec<ExportSkip>,
}

impl ExportReport {
    pub fn summary(&self) -> String {
        let mut message = format!(
            "{} note{} exported to {}",
            self.exported.len(),
            if self.exported.len() == 1 { "" } else { "s" },
            self.dir.display()
        );
        if !self.skipped.is_empty() {
            let names: Vec<String> = self
                .skipped
                .iter()
                .take(5)
                .map(|skip| skip.file_name.clone())
                .collect();
            message.push_str(&format!(
                " ({} skipped: {}{})",
                self.skipped.len(),
                names.join(", "),
                if self.skipped.len() > 5 { ", …" } else { "" }
            ));
        }
        message
    }
}

/// Which backup a manual copy came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupCopySource {
    /// Regenerated from the current library for this copy.
    Regenerated,
    /// The existing newest backup, verified.
    Current,
    /// The previous generation, because the newest was corrupt
    /// or regeneration was refused.
    Previous,
}

/// A manual backup copy and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupCopyReport {
    pub path: PathBuf,
    pub source: BackupCopySource,
    pub message: String,
}

/// Live note keys as (folder directory, name identity): the root
/// and one level of folders, exactly where notes live. A same-named
/// note in another folder is a different note and must not make a
/// restore skip this one as already present.
fn live_name_keys(notes_dir: &Path) -> HashSet<(PathBuf, String)> {
    let mut keys = HashSet::new();
    let scan = |dir: &Path, keys: &mut HashSet<(PathBuf, String)>| {
        if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(dir)) {
            for entry in entries.flatten() {
                if entry
                    .file_type()
                    .is_ok_and(|kind| kind.is_file() && !kind.is_symlink())
                    && has_md_extension(&entry.path())
                    && let Some(name) = entry.file_name().to_str()
                {
                    keys.insert((dir.to_path_buf(), name_identity(name)));
                }
            }
        }
    };
    scan(notes_dir, &mut keys);
    if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(notes_dir)) {
        for entry in entries.flatten() {
            if entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
            {
                scan(&entry.path(), &mut keys);
            }
        }
    }
    keys
}

impl Store {
    /// The export file name for a note in a format: sanitised
    /// stem plus the format extension.
    fn export_file_name(file_name: &str, format: ExportFormat) -> String {
        let stem = crate::model::names::md_stem(file_name);
        let safe = crate::model::names::sanitize_bare_md_name(&format!("{stem}.md"));
        format!(
            "{}.{}",
            crate::model::names::md_stem(&safe),
            format.extension()
        )
    }

    /// The bytes an export of this content holds.
    fn export_bytes(_file_name: &str, content: &str, format: ExportFormat) -> Vec<u8> {
        match format {
            ExportFormat::Markdown | ExportFormat::Text => content.as_bytes().to_vec(),
            ExportFormat::Html => crate::store::html::render_note_html(
                &crate::model::display::title(content),
                content,
            )
            .into_bytes(),
        }
    }

    /// A free export path in `dir` for this name and content: a
    /// file already holding exactly these bytes is reused, a
    /// different or read-only file is never overwritten.
    fn free_export_path(dir: &Path, file_name: &str, bytes: &[u8]) -> PathBuf {
        let reusable = |candidate: &Path| {
            candidate.is_file()
                && !crate::model::notes::is_symlink_path(candidate)
                && fs::metadata(candidate).is_ok_and(|meta| meta.len() == bytes.len() as u64)
                && fs::read(candidate).is_ok_and(|existing| existing == bytes)
        };
        let candidate = dir.join(file_name);
        if candidate.symlink_metadata().is_err() || reusable(&candidate) {
            return candidate;
        }
        let (stem, extension) = match file_name.rsplit_once('.') {
            Some((stem, extension)) => (stem, extension),
            None => (file_name, ""),
        };
        let mut n = 1u32;
        loop {
            let name = if extension.is_empty() {
                format!("{stem}_{n}")
            } else {
                format!("{stem}_{n}.{extension}")
            };
            let candidate = dir.join(name);
            if candidate.symlink_metadata().is_err() || reusable(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    fn write_export(dir: &Path, file_name: &str, bytes: &[u8]) -> Result<PathBuf> {
        // Name selection is only a hint: another export or program
        // can claim the chosen path before the write. Publishing
        // no-replace closes that gap; a lost race picks the next
        // free name instead of overwriting what arrived.
        for _ in 0..1000 {
            let dest = Self::free_export_path(dir, file_name, bytes);
            if dest.is_file()
                && !crate::model::notes::is_symlink_path(&dest)
                && fs::metadata(&dest).is_ok_and(|meta| meta.len() == bytes.len() as u64)
                && fs::read(&dest).is_ok_and(|existing| existing == bytes)
            {
                return Ok(dest);
            }
            match atomic::write_new_with_budget(&dest, bytes, atomic::RENAME_BUDGET_FULL_MS) {
                Ok(()) => return Ok(dest),
                Err(cause) if cause.kind == Kind::NameExists => continue,
                Err(cause) => return Err(cause),
            }
        }
        Err(Error::new(Kind::Io, "could not find a free export name").with_path(dir))
    }

    /// Stream a copy to a newly created destination without
    /// replacing an existing file: `create_new` is the atomic
    /// existence check, and `NameExists` asks the caller to pick
    /// the next name. A partial copy is left in place on error:
    /// removing by pathname could delete a replacement another
    /// process created after this call's handle closed.
    /// Stream-compare a file with expected bytes.
    fn file_has_bytes(path: &Path, expected: &[u8]) -> bool {
        use std::io::Read;
        let Ok(mut file) = fs::File::open(crate::model::paths::verbatim(path)) else {
            return false;
        };
        let mut offset = 0usize;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    let end = offset + read;
                    if end > expected.len() || expected[offset..end] != buffer[..read] {
                        return false;
                    }
                    offset = end;
                }
                Err(_) => return false,
            }
        }
        offset == expected.len()
    }

    /// Bounded backup snapshot: a malformed huge file is a
    /// recoverable error, never an unbounded allocation, and
    /// an unreadable one is an error, never an empty backup.
    fn read_backup_snapshot(path: &Path) -> Result<Vec<u8>> {
        Self::read_backup_bounded(path, "make a safety copy")
    }

    fn read_backup_bounded(path: &Path, action: &str) -> Result<Vec<u8>> {
        use std::io::Read;
        const MAX: u64 = 256 * 1024 * 1024;
        let too_large = || {
            Error::new(
                Kind::TooLarge,
                format!("This backup is too large to {action} (256 MiB limit)."),
            )
            .with_path(path)
        };
        let unreadable = |cause: std::io::Error| {
            Error::caused(Kind::Io, "cannot read the backup file", cause).with_path(path)
        };
        let file = fs::File::open(crate::model::paths::verbatim(path)).map_err(unreadable)?;
        if file.metadata().map_err(unreadable)?.len() > MAX {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        file.take(MAX + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        if bytes.len() as u64 > MAX {
            return Err(too_large());
        }
        Ok(bytes)
    }

    fn copy_export_new(source: &Path, dest: &Path) -> Result<()> {
        let mut input = fs::File::open(crate::model::paths::verbatim(source))?;
        let mut output = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(crate::model::paths::verbatim(dest))
        {
            Ok(file) => file,
            Err(cause) if cause.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(Error::new(
                    Kind::NameExists,
                    "A file already exists at the export path.",
                )
                .with_path(dest));
            }
            Err(cause) => {
                return Err(
                    Error::caused(Kind::Io, "cannot create the export file", cause).with_path(dest),
                );
            }
        };
        let result = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
        drop(output);
        drop(input);
        if let Err(cause) = result {
            return Err(
                Error::caused(Kind::Io, "cannot copy the export file", cause).with_path(dest),
            );
        }
        Ok(())
    }

    /// Export one note in a format into a directory. An
    /// over-cap note exports by streaming copy of its raw file
    /// (Markdown/Text), so size never makes a note unexportable;
    /// HTML needs the text, so an over-cap note refuses there.
    fn export_one_to(
        &self,
        folder: &str,
        file_name: &str,
        dir: &Path,
        format: ExportFormat,
    ) -> Result<PathBuf> {
        let path = self
            .note_disk_path(folder, file_name)
            .or_else(|| {
                self.locate_in_folder(folder, file_name)
                    .map(|(path, _)| path)
            })
            .ok_or_else(|| Error::new(Kind::NotFound, "Note not found."))?;
        let disk_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file_name)
            .to_string();
        let read = read_note_file(&path);
        if read.load_error.as_deref() == Some("too_large") {
            if format == ExportFormat::Html {
                return Err(Error::new(
                    Kind::TooLarge,
                    "This note is too large to export as HTML. Export it as Markdown instead.",
                ));
            }
            let export_name = Self::export_file_name(&disk_name, format);
            // Free name by existence: comparing bytes would mean
            // reading the whole oversize file.
            let mut dest = dir.join(&export_name);
            let mut n = 1u32;
            loop {
                match Self::copy_export_new(&path, &dest) {
                    Ok(()) => return Ok(dest),
                    Err(cause) if cause.kind == Kind::NameExists && n < 1000 => {
                        let stem = crate::model::names::md_stem(&export_name);
                        dest = dir.join(format!("{stem}_{n}.{}", format.extension()));
                        n += 1;
                    }
                    Err(cause) => return Err(cause),
                }
            }
        }
        if let Some(error) = &read.load_error {
            return Err(Error::new(
                Kind::Io,
                format!("Could not read the note ({error}); export cancelled."),
            ));
        }
        let bytes = Self::export_bytes(&disk_name, &read.content, format);
        Self::write_export(dir, &Self::export_file_name(&disk_name, format), &bytes)
    }

    /// Export one note into `Exports/` under a free name; a file
    /// already holding exactly this content is reused.
    pub fn export_note(&self, folder: &str, file_name: &str) -> Result<PathBuf> {
        self.export_note_as(folder, file_name, ExportFormat::Markdown)
    }

    /// Export one note in a format into `Exports/`.
    pub fn export_note_as(
        &self,
        folder: &str,
        file_name: &str,
        format: ExportFormat,
    ) -> Result<PathBuf> {
        self.check_top_dirs()?;
        let _guard = self.lock_registry();
        let dir = self.exports_dir();
        self.export_one_to(folder, file_name, &dir, format)
    }

    /// Write one note into the Downloads folder under a free
    /// name. Folio writes the file itself and says where.
    pub fn download_note(
        &self,
        folder: &str,
        file_name: &str,
        downloads: &Path,
    ) -> Result<PathBuf> {
        self.download_note_as(folder, file_name, downloads, ExportFormat::Markdown)
    }

    /// Write one note in a format into a folder under a free name.
    pub fn download_note_as(
        &self,
        folder: &str,
        file_name: &str,
        downloads: &Path,
        format: ExportFormat,
    ) -> Result<PathBuf> {
        if crate::model::notes::is_symlink_path(downloads) {
            return Err(Error::new(
                Kind::InvalidName,
                "The download folder is a link. Choose the real folder instead.",
            )
            .with_path(downloads));
        }
        let _guard = self.lock_registry();
        if !downloads.exists() {
            fs::create_dir_all(downloads).map_err(|cause| {
                Error::caused(Kind::Io, "cannot create the Downloads folder", cause)
                    .with_path(downloads)
            })?;
        }
        self.export_one_to(folder, file_name, downloads, format)
    }

    /// Export every note into `Exports/` in a format, with a
    /// full report. Duplicate-name and invalid-name notes
    /// export under disambiguated/sanitised names, over-cap
    /// notes by raw copy (Markdown/Text); only unreadable
    /// notes skip, and they are named in the report. The
    /// registry lock is not held for the run: the scan is the
    /// snapshot, and an export lock serialises export runs.
    pub fn export_all_as(&self, format: ExportFormat) -> Result<ExportReport> {
        self.check_top_dirs()?;
        let notes = self.scan_notes()?;
        let _export = self
            .export_lock
            .lock()
            .unwrap_or_else(|taken| taken.into_inner());
        let dir = self.exports_dir();
        let mut report = ExportReport {
            dir: dir.clone(),
            exported: Vec::new(),
            skipped: Vec::new(),
        };
        for note in &notes {
            if note.load_error.as_deref() == Some("unreadable") {
                report.skipped.push(ExportSkip {
                    folder: note.folder.clone(),
                    file_name: note.file_name.clone(),
                    reason: "could not be read".to_string(),
                });
                continue;
            }
            let result = if note.load_error.as_deref() == Some("too_large") {
                self.export_one_to(&note.folder, &note.file_name, &dir, format)
            } else {
                let bytes = Self::export_bytes(&note.file_name, &note.content, format);
                Self::write_export(
                    &dir,
                    &Self::export_file_name(&note.file_name, format),
                    &bytes,
                )
            };
            match result {
                Ok(dest) => report.exported.push(dest),
                Err(cause) => report.skipped.push(ExportSkip {
                    folder: note.folder.clone(),
                    file_name: note.file_name.clone(),
                    reason: cause.message,
                }),
            }
        }
        Ok(report)
    }

    /// Export every readable note into `Exports/`, with the
    /// summary message naming anything skipped.
    pub fn export_all(&self) -> Result<String> {
        Ok(self.export_all_as(ExportFormat::Markdown)?.summary())
    }

    /// Where a backup copy goes: `Documents/Folio/` when a
    /// Documents folder is given and usable (never through a
    /// link), else `Exports/`. The file name is freed against
    /// different existing content, so a user's own file there
    /// is never clobbered. A winget copy's data folder is
    /// Documents/Folio itself, so a copy "saved" there would be
    /// the primary backup under its own name, no copy at all:
    /// those go to `Exports/`, a distinct file.
    fn backup_copy_dir(&self, documents: Option<&Path>) -> PathBuf {
        if let Some(documents) = documents {
            let dir = documents.join("Folio");
            let usable = !crate::model::notes::is_symlink_path(&dir)
                && (dir.is_dir() || fs::create_dir_all(&dir).is_ok());
            if usable
                && !crate::model::notes::is_symlink_path(&dir)
                && !super::same_dir(&dir, &self.root)
            {
                return dir;
            }
        }
        self.exports_dir()
    }

    /// Save a copy of the backup outside the data folder, with
    /// a report of where it came from. The backup is
    /// regenerated first so the copy is current; when
    /// regeneration is refused, the verified current backup is
    /// copied, or the previous generation when the newest is
    /// corrupt. A corrupt backup is never copied as success.
    pub fn save_backup_copy_report(&self, documents: Option<&Path>) -> Result<BackupCopyReport> {
        self.check_top_dirs()?;
        let _backup = self.lock_backup();
        let src = self.backup_path();
        let previous = self.previous_backup_path();
        let (tally_at_scan, notes) = {
            let _registry = self.lock_registry();
            (self.tally_snapshot(), self.scan_notes()?)
        };
        let (chosen, source) = match self.rewrite_backup_locked(&notes, tally_at_scan, documents) {
            Ok(_) => (src.clone(), BackupCopySource::Regenerated),
            Err(cause) => {
                let main_ok = src.is_file()
                    && Self::read_backup_snapshot(&src).is_ok_and(|bytes| {
                        backup::integrity(&String::from_utf8_lossy(&bytes)) != Integrity::Invalid
                    });
                if main_ok {
                    self.log_line(
                        "export_backup: regeneration was refused; copying the current verified backup",
                    );
                    (src.clone(), BackupCopySource::Current)
                } else if previous.is_file()
                    && Self::read_backup_snapshot(&previous).is_ok_and(|bytes| {
                        backup::integrity(&String::from_utf8_lossy(&bytes)) != Integrity::Invalid
                    })
                {
                    self.log_line(
                        "export_backup: the newest backup is unusable; copying the previous generation",
                    );
                    (previous.clone(), BackupCopySource::Previous)
                } else {
                    return Err(cause);
                }
            }
        };
        let dir = self.backup_copy_dir(documents);
        // Free name against different content; identical reused.
        let chosen_bytes = Self::read_backup_snapshot(&chosen)?;
        if backup::integrity(&String::from_utf8_lossy(&chosen_bytes)) == Integrity::Invalid {
            return Err(Error::new(
                Kind::Io,
                "The backup changed before it could be copied. No backup copy was saved.",
            )
            .with_path(&chosen));
        }
        let mut dest = None;
        for _ in 0..1000 {
            let candidate = Self::free_export_path(&dir, "All Notes.txt", &chosen_bytes);
            if candidate.is_file()
                && !crate::model::notes::is_symlink_path(&candidate)
                && Self::file_has_bytes(&candidate, &chosen_bytes)
            {
                dest = Some(candidate);
                break;
            }
            match Self::copy_export_new(&chosen, &candidate) {
                Ok(()) => {
                    dest = Some(candidate);
                    break;
                }
                Err(cause) if cause.kind == Kind::NameExists => continue,
                Err(cause) => return Err(cause),
            }
        }
        let Some(dest) = dest else {
            return Err(Error::new(Kind::Io, "could not find a free export name").with_path(&dir));
        };
        // The copy streamed a separate read of a mutable path:
        // success only when the destination holds the verified
        // snapshot bytes exactly.
        if !Self::file_has_bytes(&dest, &chosen_bytes) {
            return Err(Error::new(
                Kind::Io,
                "The backup changed while it was being copied, so the copy could not be verified. Try again.",
            )
            .with_path(&dest));
        }
        let message = match source {
            BackupCopySource::Regenerated => {
                format!("Backup saved to {}", dest.display())
            }
            BackupCopySource::Current => format!(
                "The backup could not be regenerated, so the current verified backup was copied to {}",
                dest.display()
            ),
            BackupCopySource::Previous => format!(
                "The newest backup was unusable, so the previous backup was copied to {}",
                dest.display()
            ),
        };
        Ok(BackupCopyReport {
            path: dest,
            source,
            message,
        })
    }

    /// Save a copy of the backup outside the data folder. See
    /// [`Store::save_backup_copy_report`].
    pub fn save_backup_copy(&self, documents: Option<&Path>) -> Result<PathBuf> {
        Ok(self.save_backup_copy_report(documents)?.path)
    }

    /// Restore missing notes from the backup, falling back to the
    /// previous generation when the newest fails its integrity
    /// check or holds no entries. A live note is never
    /// overwritten and a trashed note is never resurrected. The
    /// message is 1.1.0's, word for word.
    pub fn restore_backup(&self) -> Result<String> {
        self.check_top_dirs()?;
        // Lock order everywhere: backup, then registry.
        let _backup = self.lock_backup();
        let _registry = self.lock_registry();
        let main_path = self.backup_path();
        let prev_path = self.previous_backup_path();
        if !main_path.exists() && !prev_path.exists() {
            return Ok("No backup file 'All Notes.txt' found next to the executable.".to_string());
        }
        // Bounded like every other backup read, and a present
        // but unreadable (or over-cap) generation is an error:
        // reading it as empty would report "no backup" or fall
        // back past a backup that is really there.
        let read_generation = |path: &Path| -> Result<String> {
            if path.exists() {
                let bytes = Self::read_backup_bounded(path, "restore from")?;
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            } else {
                Ok(String::new())
            }
        };
        let main_content = read_generation(&main_path)?;
        let prev_content = read_generation(&prev_path)?;
        // Each integrity check hashes the whole file; judge
        // each generation once and reuse the verdict.
        let main_integrity = backup::integrity(&main_content);
        let prev_integrity = backup::integrity(&prev_content);
        let mut used_previous_for_corruption = false;
        let mut entries: Vec<backup::BackupEntry> = Vec::new();
        if main_path.exists() && main_integrity == Integrity::Invalid {
            self.log_line(
                "All Notes.txt failed its integrity check; falling back to All Notes.previous.txt",
            );
            if prev_integrity != Integrity::Invalid {
                let prev_entries = backup::parse(&prev_content);
                if !prev_entries.is_empty() {
                    entries = prev_entries;
                    used_previous_for_corruption = true;
                }
            }
        } else {
            entries = backup::parse(&main_content);
            // A present, valid backup with no entries is the truth
            // (every note was deleted); only a missing main falls
            // back to the previous generation, and only when that
            // generation itself verifies — a truncated previous
            // backup (header count promising entries that are not
            // there) must not restore as a partial success.
            if entries.is_empty()
                && (!main_path.exists() || main_integrity != Integrity::Valid)
                && prev_integrity != Integrity::Invalid
            {
                entries = backup::parse(&prev_content);
            }
        }
        if entries.is_empty() && main_content.trim().is_empty() && prev_content.trim().is_empty() {
            return Ok("The backup file 'All Notes.txt' is empty.".to_string());
        }
        let entries_empty = entries.is_empty();
        let notes_dir = self.notes_dir();
        let mut existing_names = live_name_keys(&notes_dir);
        // Resolving a folder that does not exist yet scans the
        // notes folder; a backup naming thousands of folders
        // must not pay that scan per entry.
        let mut folder_dirs: HashMap<String, PathBuf> = HashMap::new();
        let folder_dir = |folder: &str, folder_dirs: &mut HashMap<String, PathBuf>| {
            folder_dirs
                .entry(folder.to_string())
                .or_insert_with(|| {
                    self.resolve_folder_dir(folder)
                        .unwrap_or_else(|_| notes_dir.clone())
                })
                .clone()
        };
        // Trashed notes sit flat in Trash/; the folder each came
        // from is in the trash registry, not the path. Key the
        // suppression by that folder (and the original name, for
        // collision-renamed trash files), so a trashed Work note
        // neither resurrects into Work nor suppresses a missing
        // root note of the same name. A trash file with no record
        // has an unknown folder: it suppresses every folder, as
        // before, rather than risk resurrecting a deleted note.
        // An unreadable Trash stops the restore outright: guessing
        // empty could resurrect everything in it.
        let mut trashed_names: HashSet<(PathBuf, String)> = HashSet::new();
        let mut trashed_unknown: HashSet<String> = HashSet::new();
        let trash_dir = self.trash_dir();
        if trash_dir.symlink_metadata().is_ok() {
            let trash_entries = self.read_trash_entries();
            let listing = fs::read_dir(crate::model::paths::verbatim(&trash_dir)).map_err(
                |cause| {
                    Error::caused(
                        Kind::Io,
                        "Trash could not be read, so restore was cancelled rather than risk resurrecting deleted notes.",
                        cause,
                    )
                    .with_path(&trash_dir)
                },
            )?;
            for item in listing {
                let entry = item.map_err(|cause| {
                    Error::caused(
                        Kind::Io,
                        "Trash could not be read, so restore was cancelled rather than risk resurrecting deleted notes.",
                        cause,
                    )
                    .with_path(&trash_dir)
                })?;
                if !entry
                    .file_type()
                    .is_ok_and(|kind| kind.is_file() && !kind.is_symlink())
                    || !has_md_extension(&entry.path())
                {
                    continue;
                }
                let Some(disk_name) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                let mut recorded = false;
                for record in &trash_entries {
                    if name_identity(&record.file_name) == name_identity(&disk_name) {
                        recorded = true;
                        let original = if record.original_name.is_empty() {
                            &record.file_name
                        } else {
                            &record.original_name
                        };
                        let dir = folder_dir(&record.folder, &mut folder_dirs);
                        trashed_names.insert((dir, name_identity(original)));
                    }
                }
                if !recorded {
                    trashed_unknown.insert(name_identity(&disk_name));
                }
            }
        }
        let mut restored_count = 0usize;
        let mut failures = 0usize;
        let mut tallied_trashed: std::collections::HashSet<(PathBuf, String)> =
            std::collections::HashSet::new();
        let mut skipped_oversize = 0usize;
        for entry in entries {
            if !is_safe_bare_md_name(&entry.file_name) {
                failures += 1;
                continue;
            }
            // An invalid folder lands the note in the root rather
            // than skipping it.
            let target_dir = folder_dir(&entry.folder, &mut folder_dirs);
            let key = (target_dir.clone(), name_identity(&entry.file_name));
            if existing_names.contains(&key) {
                continue;
            }
            if trashed_names.contains(&key)
                || trashed_unknown.contains(&name_identity(&entry.file_name))
            {
                tallied_trashed.insert(key);
                continue;
            }
            if entry.content.len() > MAX_CONTENT_BYTES {
                skipped_oversize += 1;
                continue;
            }
            if !target_dir.exists() {
                let _ = fs::create_dir_all(&target_dir);
            }
            let file_path = target_dir.join(&entry.file_name);
            // No-replace: a note that appeared at this name
            // since the existing-names scan (another program, a
            // sync) is a live note now and wins; the restore
            // counts it as already present, never overwrites it
            // and never calls it a failure.
            match atomic::write_new_with_budget(
                &file_path,
                entry.content.as_bytes(),
                atomic::RENAME_BUDGET_LOCKED_MS,
            ) {
                Ok(()) => {
                    restored_count += 1;
                    self.note_written(&file_path, &entry.content);
                    existing_names.insert(key);
                }
                Err(cause) if cause.kind == Kind::NameExists => {
                    existing_names.insert(key);
                }
                Err(_) => {
                    failures += 1;
                }
            }
        }
        // Every entry that did not land is tallied as a known
        // departure, so the next backup rewrite passes its guard.
        // The tally is keyed by the backup it came from, so
        // restoring the same backup twice cannot tally twice.
        // Only Trash suppression is a confirmed intentional
        // departure. Oversize skips and transient failures still
        // need their backup copies; tallying them would let a
        // later rewrite discard those notes. Duplicates tally once.
        let not_landed = tallied_trashed.len();
        if restored_count > 0 || not_landed > 0 {
            // Same hash as fnv1a_hex over main + NUL + previous,
            // without copying both backups into one string.
            let hash = crate::model::fnv::fnv1a(main_content.as_bytes());
            let hash = crate::model::fnv::fnv1a_mix(hash, &[0]);
            let signature = format!(
                "{:016x}",
                crate::model::fnv::fnv1a_mix(hash, prev_content.as_bytes())
            );
            self.tally_restore(&signature, not_landed);
        }
        // Oversize skips and failures are missing notes that did
        // not land: no branch may call that "already present" or
        // "no missing notes".
        let issue_suffix = || {
            let mut suffix = String::new();
            if failures > 0 {
                suffix.push_str(&format!(
                    " ({failures} note(s) could not be restored — the destination may be locked or read-only)."
                ));
            }
            if skipped_oversize > 0 {
                suffix.push_str(&format!(
                    " ({skipped_oversize} note(s) were over the size limit and were not restored.)"
                ));
            }
            suffix
        };
        let message = if used_previous_for_corruption && restored_count > 0 {
            format!(
                "The newest backup failed its integrity check, so the previous backup was used. Successfully restored {restored_count} missing note(s) without overwriting existing files.{}",
                issue_suffix()
            )
        } else if used_previous_for_corruption && failures == 0 && skipped_oversize == 0 {
            "The newest backup failed its integrity check, and the previous backup had no missing notes to restore."
                .to_string()
        } else if main_path.exists() && main_integrity == Integrity::Invalid && entries_empty {
            "The backup file 'All Notes.txt' failed its integrity check, and no usable previous backup was found."
                .to_string()
        } else if prev_path.exists()
            && prev_integrity == Integrity::Invalid
            && entries_empty
            && !(main_path.exists() && main_integrity == Integrity::Valid)
        {
            // Also the empty-main case: nothing restored because
            // the only generation with entries failed its check,
            // never "already present". A valid empty main is the
            // truth (every note deleted) and does not land here.
            "The previous backup file 'All Notes.previous.txt' failed its integrity check, so nothing was restored."
                .to_string()
        } else if restored_count > 0 {
            format!(
                "Successfully restored {restored_count} missing note(s) from All Notes.txt without overwriting existing files.{}",
                issue_suffix()
            )
        } else if failures > 0 || skipped_oversize > 0 {
            let mut message = String::new();
            if used_previous_for_corruption {
                message.push_str(
                    "The newest backup failed its integrity check, so the previous backup was used. ",
                );
            }
            if failures > 0 {
                message.push_str(&format!(
                    "{failures} note(s) in the backup could not be restored (the destination may be locked or read-only)."
                ));
            }
            if skipped_oversize > 0 {
                if failures > 0 {
                    message.push(' ');
                }
                message.push_str(&format!(
                    "{skipped_oversize} note(s) in the backup were over the size limit and were not restored."
                ));
            }
            message.push_str(" No files were overwritten.");
            message
        } else {
            "All notes in backup are already present. No missing notes to restore.".to_string()
        };
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::notes::Note;
    use crate::model::scratch::Scratch;
    use crate::model::time::Moment;

    pub(super) fn make_note(file_name: &str, content: &str) -> Note {
        Note {
            folder: String::new(),
            file_name: file_name.to_string(),
            content: content.to_string(),
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            modified_at: "2026-01-01T00:00:00+00:00".to_string(),
            created: Moment(0),
            modified: Moment(0),
            pinned: false,
            size_bytes: content.len() as u64,
            content_hash: crate::model::fnv::fnv1a_hex(content.as_bytes()),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: None,
        }
    }

    #[test]
    fn export_path_does_not_overwrite_a_different_note() {
        let scratch = Scratch::new("export-collision");
        let store = Store::for_test(scratch.path());
        let dir = store.exports_dir();
        let name = "exportcollide.md";
        let first = Store::export_path_for(&dir, name, "first content");
        fs::write(&first, "first content").unwrap();
        assert_eq!(Store::export_path_for(&dir, name, "first content"), first);
        let second = Store::export_path_for(&dir, name, "second content");
        assert_ne!(second, first);
        assert!(!second.exists());
        assert_eq!(Store::export_path_for(&dir, name, "second content"), second);
    }

    #[test]
    fn backup_round_trip_with_fake_triplet_in_body() {
        let scratch = Scratch::new("backup-fake-triplet");
        let store = Store::for_test(scratch.path());
        let divider = "=".repeat(80);
        let body = format!(
            "before\n{divider}\nFILE: phantom.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\nafter"
        );
        let note = make_note("2026-01-01_00-00-00_round-trip_abc123.md", &body);
        store
            .rewrite_backup(&[note], store.tally_snapshot(), None)
            .unwrap();
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(text.contains("LINES: "), "writer emits the count line");
        let entries = backup::parse(&text);
        assert_eq!(entries.len(), 1, "one real entry, no phantom: {entries:?}");
        assert!(
            entries[0]
                .header
                .contains("FILE: 2026-01-01_00-00-00_round-trip_abc123.md")
        );
        assert_eq!(entries[0].content, body);
    }

    #[test]
    fn backup_rewrite_keeps_exact_format() {
        let scratch = Scratch::new("backup-format");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "format check").unwrap();
        let notes = store.scan_notes().unwrap();
        store
            .rewrite_backup(&notes, store.tally_snapshot(), None)
            .unwrap();
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(text.starts_with("# FOLIO BACKUP - ATOMIC ALL NOTES\n"));
        assert!(text.contains("# Total Notes: 1\n"));
        assert!(text.contains("# Format: Plain Markdown with dividers\n\n"));
        assert!(text.contains(&format!("FILE: {} | FOLDER: Root |", note.file_name)));
        assert!(text.contains(&"=".repeat(80)));
        assert!(text.contains("format check"));
        assert_eq!(backup::integrity(&text), Integrity::Valid);
    }

    #[test]
    fn restore_backup_survives_invalid_utf8() {
        let scratch = Scratch::new("restore-invalid-utf8");
        let store = Store::for_test(scratch.path());
        let divider = "=".repeat(80);
        let name = "lossyrestore.md";
        let mut bytes = format!(
            "{divider}\nFILE: {name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nhello "
        )
        .into_bytes();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(b" world\n");
        fs::write(store.backup_path(), &bytes).unwrap();
        let message = store.restore_backup().unwrap();
        assert!(
            message.contains("Successfully restored 1 missing note(s)"),
            "{message}"
        );
        assert!(store.notes_dir().join(name).is_file());
    }

    #[test]
    fn restore_falls_back_to_previous_when_main_has_zero_entries() {
        let scratch = Scratch::new("restore-previous-zero");
        let store = Store::for_test(scratch.path());
        let name = "prevfallback.md";
        let divider = "=".repeat(80);
        fs::write(store.backup_path(), "not a folio backup at all").unwrap();
        fs::write(
            store.previous_backup_path(),
            format!(
                "{divider}\nFILE: {name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nfrom the previous generation\n"
            ),
        )
        .unwrap();
        let message = store.restore_backup().unwrap();
        assert!(message.contains("restored 1 missing note(s)"), "{message}");
        assert!(store.notes_dir().join(name).is_file());
    }

    #[test]
    fn backup_rewrite_refuses_a_degraded_scan() {
        let scratch = Scratch::new("backup-refuses-degraded");
        let store = Store::for_test(scratch.path());
        let healthy = make_note("2026-01-01_00-00-00_healthy_abc123.md", "healthy body");
        store
            .rewrite_backup(std::slice::from_ref(&healthy), store.tally_snapshot(), None)
            .unwrap();
        let good_bytes = fs::read(store.backup_path()).unwrap();

        let mut degraded = healthy.clone();
        degraded.load_error = Some("unreadable".to_string());
        let err = store
            .rewrite_backup(&[degraded], store.tally_snapshot(), None)
            .unwrap_err();
        assert!(err.message.contains("refused"), "{}", err.message);
        assert_eq!(fs::read(store.backup_path()).unwrap(), good_bytes);

        // An unexplained shrink refuses too.
        let two = vec![
            healthy.clone(),
            make_note("2026-01-01_00-00-00_second_abc123.md", "healthy body"),
        ];
        store
            .rewrite_backup(&two, store.tally_snapshot(), None)
            .unwrap();
        let grown_bytes = fs::read(store.backup_path()).unwrap();
        let err = store
            .rewrite_backup(&[healthy], store.tally_snapshot(), None)
            .unwrap_err();
        assert!(err.message.contains("refused"), "{}", err.message);
        assert_eq!(fs::read(store.backup_path()).unwrap(), grown_bytes);
    }

    #[test]
    fn backup_follows_legitimate_deletions() {
        let scratch = Scratch::new("backup-follows-deletions");
        let store = Store::for_test(scratch.path());
        let _keep = store.create_note("", "keeper body").unwrap();
        let drop = store.create_note("", "droppable body").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let text = fs::read_to_string(store.backup_path()).unwrap();
        let baseline = backup::total_notes(&text).unwrap();
        assert_eq!(baseline, 2);
        assert!(text.contains("droppable body"));

        assert!(store.delete_note("", &drop.file_name).unwrap());
        // The flush follows the deletion instead of refusing.
        assert!(store.flush_backup(None).unwrap());
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert_eq!(backup::total_notes(&text), Some(baseline - 1));
        assert!(!text.contains("droppable body"));
        assert!(text.contains("keeper body"));

        // An unexplained shrink is still refused.
        let err = store
            .rewrite_backup(&[], store.tally_snapshot(), None)
            .unwrap_err();
        assert!(err.message.contains("refused"), "{}", err.message);
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert_eq!(backup::total_notes(&text), Some(baseline - 1));
    }

    #[test]
    fn backup_flush_keeps_deletion_tallied_mid_flush() {
        let scratch = Scratch::new("backup-mid-flush");
        let store = Store::for_test(scratch.path());
        let _keep = store.create_note("", "midflush keeper body").unwrap();
        let drop = store.create_note("", "midflush droppable body").unwrap();
        store.mark_changed();
        assert!(store.flush_backup(None).unwrap());
        let baseline =
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()).unwrap();
        assert_eq!(baseline, 2);

        // A flush starts, tally snapshot taken, then the deletion
        // lands. The in-flight scan still holds the dropped note.
        let snapshot = store.tally_snapshot();
        assert!(store.delete_note("", &drop.file_name).unwrap());
        let mut scan = store.scan_notes().unwrap();
        scan.push(drop.clone());
        store.rewrite_backup(&scan, snapshot, None).unwrap();
        assert_eq!(
            store.guard_count_floor(),
            Some(baseline - 1),
            "the mid-flush deletion stays tallied after the write"
        );
        assert!(store.flush_backup(None).unwrap());
        let text = fs::read_to_string(store.backup_path()).unwrap();
        assert_eq!(backup::total_notes(&text), Some(baseline - 1));
        assert!(!text.contains("midflush droppable body"));
    }

    #[test]
    fn backup_guard_heals_after_repeated_stable_refusals() {
        let scratch = Scratch::new("backup-guard-heals");
        let store = Store::for_test(scratch.path());
        let a = make_note("heala.md", "heal a body");
        let b = make_note("healb.md", "heal b body");
        store
            .rewrite_backup(&[a.clone(), b.clone()], store.tally_snapshot(), None)
            .unwrap();
        assert_eq!(
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()),
            Some(2)
        );
        assert!(
            store
                .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
                .is_err()
        );
        assert!(
            store
                .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
                .is_err()
        );
        store
            .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
            .unwrap();
        assert_eq!(
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()),
            Some(1),
            "the healed write makes the stable scan the new baseline"
        );

        // A load-error refusal resets the streak.
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err()
        );
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err()
        );
        let mut degraded = a.clone();
        degraded.load_error = Some("unreadable".to_string());
        assert!(
            store
                .rewrite_backup(&[degraded], store.tally_snapshot(), None)
                .is_err()
        );
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err(),
            "the load-error refusal must have reset the streak"
        );
        assert!(
            store
                .rewrite_backup(&[], store.tally_snapshot(), None)
                .is_err()
        );
        // Healing never accepts an empty scan over a non-empty
        // floor, however often it repeats: the last good backup
        // is never replaced by nothing.
        for _ in 0..3 {
            assert!(
                store
                    .rewrite_backup(&[], store.tally_snapshot(), None)
                    .is_err()
            );
        }
        assert_eq!(
            backup::total_notes(&fs::read_to_string(store.backup_path()).unwrap()),
            Some(1)
        );
        // The healed shrink kept an extra generation and warned.
        assert!(scratch.path().join("All Notes.before-heal.txt").is_file());
        assert!(store.backup_warning().is_some());
    }

    #[test]
    fn backup_trailer_verifies_and_corruption_falls_back() {
        let scratch = Scratch::new("backup-trailer");
        let store = Store::for_test(scratch.path());
        let prev_name = "trailerprev.md";
        store
            .rewrite_backup(
                &[make_note(prev_name, "previous generation body")],
                store.tally_snapshot(),
                None,
            )
            .unwrap();
        fs::rename(store.backup_path(), store.previous_backup_path()).unwrap();
        let prev_text = fs::read_to_string(store.previous_backup_path()).unwrap();
        assert_eq!(backup::integrity(&prev_text), Integrity::Valid);

        let main_name = "trailermain.md";
        store
            .rewrite_backup(
                &[make_note(main_name, "main generation body")],
                store.tally_snapshot(),
                None,
            )
            .unwrap();
        let main_text = fs::read_to_string(store.backup_path()).unwrap();
        assert!(main_text.contains("# Entries-FNV1a: "));
        assert_eq!(backup::integrity(&main_text), Integrity::Valid);

        let corrupted = main_text.replacen("main generation body", "mXin generation body", 1);
        assert_eq!(backup::integrity(&corrupted), Integrity::Invalid);
        fs::write(store.backup_path(), &corrupted).unwrap();

        let message = store.restore_backup().unwrap();
        assert!(message.contains("restored 1 missing note(s)"), "{message}");
        assert!(message.contains("integrity check"), "{message}");
        assert!(store.notes_dir().join(prev_name).is_file());
        assert!(!store.notes_dir().join(main_name).exists());
    }

    #[test]
    fn restore_tallies_every_entry_that_does_not_land() {
        let scratch = Scratch::new("restore-tallies");
        let store = Store::for_test(scratch.path());
        let trashed = store.create_note("", "restore tally trashed body").unwrap();
        assert!(store.delete_note("", &trashed.file_name).unwrap());
        let big_name = "oversize-entry.md";
        let big_body = "x".repeat(MAX_CONTENT_BYTES + 1);
        let divider = "=".repeat(80);
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 2\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{divider}\nFILE: {} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsmall body\n\n{divider}\nFILE: {big_name} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\n{big_body}\n",
            trashed.file_name
        );
        fs::write(store.backup_path(), &text).unwrap();
        let tally_before = store.guard_deletions();
        let message = store.restore_backup().unwrap();
        assert!(
            message.contains("over the size limit"),
            "the oversize omission must be reported: {message}"
        );
        assert!(!message.contains("already present"), "{message}");
        assert_eq!(
            store.guard_deletions(),
            tally_before + 1,
            "only the trashed departure is tallied"
        );
    }

    #[test]
    fn restore_scopes_live_and_trashed_names_to_their_folder() {
        let scratch = Scratch::new("restore-folder-keys");
        let store = Store::for_test(scratch.path());
        fs::write(store.notes_dir().join("same.md"), "live root").unwrap();
        // A trashed Work note: flat file in Trash, folder only in
        // the registry. It must suppress the Work entry, not root.
        fs::create_dir_all(store.trash_dir()).unwrap();
        fs::write(store.trash_dir().join("trashed.md"), "trashed work").unwrap();
        crate::model::registries::write_trash(
            &store.trash_registry_path(),
            &[crate::model::registries::TrashEntry {
                file_name: "trashed.md".to_string(),
                folder: "Work".to_string(),
                trashed_at: "2026-01-01T00:00:00+00:00".to_string(),
                original_name: String::new(),
            }],
        )
        .unwrap();

        let mut work = make_note("same.md", "work body");
        work.folder = "Work".to_string();
        let mut other = make_note("same.md", "other body");
        other.folder = "Other".to_string();
        let mut work_trashed = make_note("trashed.md", "must stay trashed");
        work_trashed.folder = "Work".to_string();
        let text = backup::render(
            &[
                make_note("same.md", "root backup"),
                work,
                other,
                make_note("trashed.md", "root trashed-name body"),
                work_trashed,
            ],
            "2026-01-01T00:00:00+00:00",
        );
        fs::write(store.backup_path(), text).unwrap();

        let message = store.restore_backup().unwrap();
        assert!(message.contains("restored 3 missing"), "{message}");
        assert_eq!(
            fs::read_to_string(store.notes_dir().join("same.md")).unwrap(),
            "live root"
        );
        assert_eq!(
            fs::read_to_string(store.notes_dir().join("Work").join("same.md")).unwrap(),
            "work body"
        );
        assert_eq!(
            fs::read_to_string(store.notes_dir().join("Other").join("same.md")).unwrap(),
            "other body"
        );
        assert_eq!(
            fs::read_to_string(store.notes_dir().join("trashed.md")).unwrap(),
            "root trashed-name body"
        );
        assert!(
            !store.notes_dir().join("Work").join("trashed.md").exists(),
            "the trashed Work note must not be resurrected"
        );
    }

    #[test]
    fn restore_unrecorded_trash_suppresses_every_folder() {
        let scratch = Scratch::new("restore-trash-unknown");
        let store = Store::for_test(scratch.path());
        fs::create_dir_all(store.trash_dir()).unwrap();
        fs::write(store.trash_dir().join("gone.md"), "deleted somewhere").unwrap();
        let mut work = make_note("gone.md", "work body");
        work.folder = "Work".to_string();
        let text = backup::render(
            &[make_note("gone.md", "root body"), work],
            "2026-01-01T00:00:00+00:00",
        );
        fs::write(store.backup_path(), text).unwrap();
        let message = store.restore_backup().unwrap();
        assert!(message.contains("already present"), "{message}");
        assert!(!store.notes_dir().join("gone.md").exists());
        assert!(!store.notes_dir().join("Work").join("gone.md").exists());
    }

    #[test]
    fn previous_restore_failures_are_not_reported_as_no_missing_notes() {
        let scratch = Scratch::new("restore-previous-failure");
        let store = Store::for_test(scratch.path());
        let main_text = backup::render(
            &[make_note("failedmain.md", "main generation body")],
            "2026-01-01T00:00:00+00:00",
        );
        fs::write(
            store.backup_path(),
            main_text.replacen("main generation body", "mXin generation body", 1),
        )
        .unwrap();
        let prev_text = backup::render(
            &[make_note("../not-restored.md", "previous body")],
            "2026-01-01T00:00:00+00:00",
        );
        fs::write(store.previous_backup_path(), prev_text).unwrap();
        let message = store.restore_backup().unwrap();
        assert!(message.contains("could not be restored"), "{message}");
        assert!(message.contains("previous backup was used"), "{message}");
        assert!(!message.contains("no missing notes"), "{message}");
    }

    #[test]
    fn no_replace_export_copy_preserves_an_existing_file() {
        let scratch = Scratch::new("export-copy-no-replace");
        let source = scratch.path().join("source.txt");
        let dest = scratch.path().join("destination.txt");
        fs::write(&source, "exported bytes").unwrap();
        fs::write(&dest, "external bytes").unwrap();
        let error = Store::copy_export_new(&source, &dest).unwrap_err();
        assert_eq!(error.kind, Kind::NameExists);
        assert_eq!(fs::read_to_string(&dest).unwrap(), "external bytes");
        let other = scratch.path().join("other.txt");
        Store::copy_export_new(&source, &other).unwrap();
        assert_eq!(fs::read_to_string(&other).unwrap(), "exported bytes");
    }

    #[test]
    fn export_download_and_backup_copy_land_under_free_names() {
        let scratch = Scratch::new("export-download");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "export me").unwrap();
        let exported = store.export_note("", &note.file_name).unwrap();
        assert_eq!(fs::read_to_string(&exported).unwrap(), "export me");
        // Exporting again reuses the same file.
        assert_eq!(store.export_note("", &note.file_name).unwrap(), exported);
        let downloads = scratch.path().join("Downloads");
        let downloaded = store
            .download_note("", &note.file_name, &downloads)
            .unwrap();
        assert_eq!(downloaded.parent(), Some(downloads.as_path()));
        assert_eq!(fs::read_to_string(&downloaded).unwrap(), "export me");
        let message = store.export_all().unwrap();
        assert!(message.starts_with("1 note exported to "), "{message}");
        // The backup copy regenerates a missing backup.
        let documents = scratch.path().join("Documents");
        let copy = store.save_backup_copy(Some(&documents)).unwrap();
        assert_eq!(copy, documents.join("Folio").join("All Notes.txt"));
        assert!(fs::read_to_string(&copy).unwrap().contains("export me"));
        assert!(store.backup_path().is_file());
    }

    #[test]
    fn a_winget_backup_copy_is_a_distinct_file_not_the_primary() {
        // Data folder is Documents/Folio (the winget layout): the
        // copy must not "save" onto the primary backup itself.
        let scratch = Scratch::new("backup-copy-winget");
        let documents = scratch.path().join("Documents");
        let root = documents.join("Folio");
        fs::create_dir_all(&root).unwrap();
        let store = Store::for_test(&root);
        store.create_note("", "winget body").unwrap();
        let report = store.save_backup_copy_report(Some(&documents)).unwrap();
        assert_eq!(
            report.path,
            root.join("Exports").join("All Notes.txt"),
            "{report:?}"
        );
        assert_ne!(report.path, store.backup_path());
        assert!(
            fs::read_to_string(&report.path)
                .unwrap()
                .contains("winget body")
        );
        assert!(report.message.contains("Exports"), "{}", report.message);
    }

    #[test]
    fn a_corrupt_backup_with_no_previous_says_so() {
        let scratch = Scratch::new("restore-corrupt-only");
        let store = Store::for_test(scratch.path());
        // No backup at all.
        assert_eq!(
            store.restore_backup().unwrap(),
            "No backup file 'All Notes.txt' found next to the executable."
        );
        // A corrupt backup and no usable previous generation.
        let note = make_note("only.md", "only body");
        store
            .rewrite_backup(&[note], store.tally_snapshot(), None)
            .unwrap();
        let text = fs::read_to_string(store.backup_path()).unwrap();
        fs::write(
            store.backup_path(),
            text.replacen("only body", "0nly body", 1),
        )
        .unwrap();
        let _ = fs::remove_file(store.previous_backup_path());
        assert_eq!(
            store.restore_backup().unwrap(),
            "The backup file 'All Notes.txt' failed its integrity check, and no usable previous backup was found."
        );
    }

    #[test]
    fn restore_falls_back_when_the_main_backup_is_truncated() {
        let scratch = Scratch::new("restore-truncated-main");
        let store = Store::for_test(scratch.path());
        // A truncated newer backup: no trailer, and the header
        // promises two notes while one entry survives. That is
        // corruption, not a legacy backup, so the partial entry
        // must not restore as success.
        let main_text = backup::render(
            &[
                make_note("truncmain.md", "main generation body"),
                make_note("trunclost.md", "lost generation body"),
            ],
            "2026-01-01T00:00:00+00:00",
        );
        let truncated = &main_text[..main_text.find("FILE: trunclost.md").unwrap()];
        assert_eq!(backup::integrity(truncated), Integrity::Invalid);
        fs::write(store.backup_path(), truncated).unwrap();
        let prev_text = backup::render(
            &[make_note("truncprev.md", "previous generation body")],
            "2026-01-01T00:00:00+00:00",
        );
        fs::write(store.previous_backup_path(), &prev_text).unwrap();

        let message = store.restore_backup().unwrap();
        assert!(message.contains("integrity check"), "{message}");
        assert!(message.contains("restored 1 missing note(s)"), "{message}");
        assert!(store.notes_dir().join("truncprev.md").is_file());
        assert!(
            !store.notes_dir().join("truncmain.md").exists(),
            "the truncated main backup must not restore partially"
        );
    }

    #[test]
    fn restore_refuses_a_truncated_previous_backup() {
        let scratch = Scratch::new("restore-truncated-prev");
        let store = Store::for_test(scratch.path());
        let prev_text = backup::render(
            &[
                make_note("prevonly.md", "previous body"),
                make_note("prevlost.md", "lost body"),
            ],
            "2026-01-01T00:00:00+00:00",
        );
        let truncated = &prev_text[..prev_text.find("FILE: prevlost.md").unwrap()];
        fs::write(store.previous_backup_path(), truncated).unwrap();
        let _ = fs::remove_file(store.backup_path());

        let message = store.restore_backup().unwrap();
        assert!(message.contains("integrity check"), "{message}");
        assert!(
            !store.notes_dir().join("prevonly.md").exists(),
            "a truncated previous backup must not restore partially"
        );

        // An empty main beside the truncated previous says the
        // same, never that everything is already present.
        fs::write(store.backup_path(), "").unwrap();
        let message = store.restore_backup().unwrap();
        assert!(message.contains("integrity check"), "{message}");
        assert!(
            !store.notes_dir().join("prevonly.md").exists(),
            "a truncated previous backup must not restore partially"
        );
    }

    #[test]
    fn backup_copy_skips_a_truncated_main_for_the_previous() {
        let scratch = Scratch::new("backup-copy-truncated");
        let store = Store::for_test(scratch.path());
        let _note = store.create_note("", "live body").unwrap();
        // The truncated main promises two notes, so the guard
        // refuses regeneration from the one-note library; the
        // copy must then come from the previous generation, not
        // from the truncated main dressed up as verified.
        let main_text = backup::render(
            &[
                make_note("copymain.md", "truncated main body"),
                make_note("copylost.md", "lost body"),
            ],
            "2026-01-01T00:00:00+00:00",
        );
        let truncated = &main_text[..main_text.find("FILE: copylost.md").unwrap()];
        fs::write(store.backup_path(), truncated).unwrap();
        let prev_text = backup::render(
            &[make_note("copyprev.md", "previous copy body")],
            "2026-01-01T00:00:00+00:00",
        );
        fs::write(store.previous_backup_path(), &prev_text).unwrap();

        let documents = scratch.path().join("Documents");
        let report = store.save_backup_copy_report(Some(&documents)).unwrap();
        assert_eq!(report.source, BackupCopySource::Previous, "{report:?}");
        let copied = fs::read_to_string(&report.path).unwrap();
        assert!(copied.contains("previous copy body"), "{copied}");
        assert!(!copied.contains("truncated main body"), "{copied}");
    }

    #[test]
    fn restoring_the_same_backup_twice_tallies_once() {
        let scratch = Scratch::new("restore-twice-tally");
        let store = Store::for_test(scratch.path());
        let trashed = store.create_note("", "tally trashed body").unwrap();
        assert!(store.delete_note("", &trashed.file_name).unwrap());
        let divider = "=".repeat(80);
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{divider}\nFILE: {} | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsmall body\n\n",
            trashed.file_name
        );
        fs::write(store.backup_path(), &text).unwrap();
        let before = store.guard_deletions();
        let _ = store.restore_backup().unwrap();
        let after_first = store.guard_deletions();
        let _ = store.restore_backup().unwrap();
        assert_eq!(after_first, before + 1);
        assert_eq!(
            store.guard_deletions(),
            after_first,
            "the same backup must not tally its skipped entry twice"
        );
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn tampered_header_count_cannot_disable_the_guard_floor() {
        let scratch = Scratch::new("backup-tamper-count");
        let store = Store::for_test(scratch.path());
        let a = super::tests::make_note("tampera.md", "a body");
        let b = super::tests::make_note("tamperb.md", "b body");
        store
            .rewrite_backup(&[a.clone(), b], store.tally_snapshot(), None)
            .unwrap();
        // Edit the header count to 0; entries and trailer intact.
        let text = fs::read_to_string(store.backup_path()).unwrap();
        let tampered = text.replacen("# Total Notes: 2", "# Total Notes: 0", 1);
        assert_eq!(backup::authenticated_count(&tampered), Some(2));
        fs::write(store.backup_path(), &tampered).unwrap();
        // A one-note scan is still refused against the real floor.
        assert!(
            store
                .rewrite_backup(std::slice::from_ref(&a), store.tally_snapshot(), None)
                .is_err()
        );
    }

    #[test]
    fn backup_copy_verifies_and_never_clobbers() {
        let scratch = Scratch::new("backup-copy-verify");
        let store = Store::for_test(scratch.path());
        let note = store.create_note("", "copy me").unwrap();
        let documents = scratch.path().join("Documents");
        let folio_dir = documents.join("Folio");
        fs::create_dir_all(&folio_dir).unwrap();
        // A user's own file at the destination name.
        fs::write(folio_dir.join("All Notes.txt"), "my own file").unwrap();
        let report = store.save_backup_copy_report(Some(&documents)).unwrap();
        assert_eq!(report.source, BackupCopySource::Regenerated);
        assert_ne!(report.path, folio_dir.join("All Notes.txt"));
        assert_eq!(
            fs::read_to_string(folio_dir.join("All Notes.txt")).unwrap(),
            "my own file",
            "destination never clobbered"
        );
        assert!(
            fs::read_to_string(&report.path)
                .unwrap()
                .contains("copy me")
        );
        let _ = note;
    }

    #[test]
    fn export_all_reports_duplicates_and_formats() {
        let scratch = Scratch::new("export-all-report");
        let store = Store::for_test(scratch.path());
        fs::create_dir_all(store.notes_dir().join("Work")).unwrap();
        fs::write(store.notes_dir().join("dup.md"), "root dup").unwrap();
        fs::write(store.notes_dir().join("Work").join("dup.md"), "folder dup").unwrap();
        Scratch::write_unsafe(&store.notes_dir().join("CON.md"), "reserved export");
        let report = store.export_all_as(ExportFormat::Markdown).unwrap();
        assert_eq!(report.exported.len(), 3, "{report:?}");
        assert!(report.skipped.is_empty(), "{report:?}");
        let bodies: Vec<String> = report
            .exported
            .iter()
            .map(|path| fs::read_to_string(path).unwrap())
            .collect();
        assert!(bodies.iter().any(|b| b == "root dup"));
        assert!(bodies.iter().any(|b| b == "folder dup"));
        assert!(bodies.iter().any(|b| b == "reserved export"));
        // HTML and text formats land with their extensions.
        let html = store.export_all_as(ExportFormat::Html).unwrap();
        assert_eq!(html.exported.len(), 3);
        assert!(
            html.exported
                .iter()
                .all(|path| path.extension().is_some_and(|e| e == "html"))
        );
        let one = store
            .export_note_as("Work", "dup.md", ExportFormat::Text)
            .unwrap();
        assert_eq!(one.extension().unwrap(), "txt");
        assert_eq!(fs::read_to_string(&one).unwrap(), "folder dup");
    }
}

#[cfg(test)]
mod hostile_restore_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn traversal_entries_never_land_outside_notes() {
        let scratch = Scratch::new("restore-traversal");
        let store = Store::for_test(scratch.path());
        let divider = "=".repeat(80);
        let entry = |file: &str, folder: &str, body: &str| {
            format!(
                "{divider}\nFILE: {file} | FOLDER: {folder} | CREATED: x | MODIFIED: y\nLINES: 3\n{divider}\n\n{body}\n\n"
            )
        };
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 3\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{}{}{}",
            entry("../evil.md", "Root", "escape"),
            entry("good.md", "../../outside", "lands in root"),
            entry("CON.md", "Root", "reserved"),
        );
        fs::write(store.backup_path(), &text).unwrap();
        let message = store.restore_backup().unwrap();
        assert!(message.contains("restored 1 missing"), "{message}");
        assert!(store.notes_dir().join("good.md").is_file());
        assert!(!scratch.path().join("evil.md").exists());
        assert!(!scratch.path().join("outside").exists());
    }

    #[test]
    fn backup_copy_byte_verification_rejects_changes() {
        let scratch = Scratch::new("backup-copy-byte-check");
        let dest = scratch.path().join("copy.txt");
        fs::write(&dest, b"verified bytes").unwrap();
        assert!(Store::file_has_bytes(&dest, b"verified bytes"));
        fs::write(&dest, b"tampered bytes").unwrap();
        assert!(!Store::file_has_bytes(&dest, b"verified bytes"));
        fs::write(&dest, b"verified").unwrap();
        assert!(!Store::file_has_bytes(&dest, b"verified bytes"));
    }

    #[test]
    fn restore_backup_unreadable_or_over_cap_is_an_error_not_empty() {
        // Present but unreadable: a folder at the backup name.
        let scratch = Scratch::new("restore-unreadable");
        let store = Store::for_test(scratch.path());
        fs::create_dir_all(store.backup_path()).unwrap();
        let err = store.restore_backup().unwrap_err();
        assert_eq!(err.kind, Kind::Io, "{}", err.message);
        // Over the 256 MiB cap: refused before any allocation
        // of that size, never read as an empty backup.
        let scratch = Scratch::new("restore-over-cap");
        let store = Store::for_test(scratch.path());
        let file = fs::File::create(store.backup_path()).unwrap();
        file.set_len(256 * 1024 * 1024 + 1).unwrap();
        drop(file);
        let err = store.restore_backup().unwrap_err();
        assert_eq!(err.kind, Kind::TooLarge, "{}", err.message);
        assert!(store.scan_notes().unwrap().is_empty());
    }
}
