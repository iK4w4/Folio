//! Import a folder of `.md` / `.txt` files as notes. The source
//! tree is treated as hostile: links are never followed, names
//! are sanitised, sizes and counts are capped, existing notes
//! are never overwritten, and exact duplicates (hash filter,
//! then byte compare) are skipped and reported. A Folio data
//! folder in the tree (this copy's root, or another copy's) is
//! recognised: its live `Notes/` import, but its `Trash/`,
//! `Drafts/` and `History/` and its `All Notes.txt` backup are
//! skipped and reported, never resurrected as live notes.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::{Error, Kind, Result};
use crate::model::atomic;
use crate::model::decode::decode_note_bytes;
use crate::model::fnv::fnv1a_hex;
use crate::model::names::{
    MAX_CONTENT_BYTES, clean_folder_name, is_safe_bare_md_name, md_stem, name_identity,
    sanitize_bare_md_name, stem_fitting,
};
use crate::model::notes::is_symlink_path;
use crate::store::Store;

/// How an import runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOptions {
    /// Folder every note lands in (empty for the root). When
    /// set, `preserve_folders` is ignored.
    pub dest_folder: String,
    /// Walk subfolders too.
    pub recursive: bool,
    /// Map a first-level subfolder to a Folio folder of the
    /// same (sanitised) name; deeper levels flatten into it.
    pub preserve_folders: bool,
    /// Most candidate files to import in one run.
    pub max_files: usize,
    /// Most total source bytes to read in one run.
    pub max_total_bytes: u64,
}

impl Default for ImportOptions {
    fn default() -> ImportOptions {
        ImportOptions {
            dest_folder: String::new(),
            recursive: true,
            preserve_folders: true,
            max_files: 5_000,
            max_total_bytes: 512 * 1024 * 1024,
        }
    }
}

/// One imported note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedNote {
    pub source: PathBuf,
    pub folder: String,
    pub file_name: String,
}

/// One file that did not import, and why in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportSkip {
    pub source: PathBuf,
    pub reason: String,
}

/// The outcome of an import run: nothing is silently dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: Vec<ImportedNote>,
    pub duplicates: Vec<PathBuf>,
    pub skipped: Vec<ImportSkip>,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        let mut message = format!(
            "{} imported, {} duplicate(s) skipped, {} skipped",
            self.imported.len(),
            self.duplicates.len(),
            self.skipped.len()
        );
        // A partial import says which files did not land and
        // why, not just a count: the count alone left the person
        // unable to tell a refused link from a lost note.
        if !self.skipped.is_empty() {
            let named: Vec<String> = self
                .skipped
                .iter()
                .take(3)
                .map(|skip| {
                    let name = skip
                        .source
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| skip.source.display().to_string());
                    format!("{name}: {}", skip.reason)
                })
                .collect();
            message.push_str(&format!(
                " ({}{})",
                named.join("; "),
                if self.skipped.len() > 3 { "; …" } else { "" }
            ));
        }
        message
    }
}

struct Candidate {
    source: PathBuf,
    folder: String,
    file_name: String,
    content: String,
}

const MAX_DEPTH: usize = 16;
const MAX_ENTRIES_VISITED: usize = 20_000;

/// Gather a bounded directory page without hiding per-entry
/// errors: `flatten()` would drop them and the import would
/// report nothing for notes it never saw. One directory-level
/// skip is enough; a skip per unreadable entry could grow the
/// report without bound.
fn collect_entries(
    dir: &Path,
    entries: impl IntoIterator<Item = std::io::Result<fs::DirEntry>>,
    limit: usize,
    report: &mut ImportReport,
) -> Vec<fs::DirEntry> {
    let mut gathered = Vec::new();
    let mut first_error = None;
    for entry in entries.into_iter().take(limit) {
        match entry {
            Ok(entry) => gathered.push(entry),
            Err(cause) => {
                if first_error.is_none() {
                    first_error = Some(cause);
                }
            }
        }
    }
    if let Some(cause) = first_error {
        report.skipped.push(ImportSkip {
            source: dir.to_path_buf(),
            reason: format!("some entries could not be read ({cause})"),
        });
    }
    gathered.sort_by_key(|entry| entry.file_name());
    gathered
}

impl Store {
    /// Import `.md` and `.txt` files from a folder. Originals
    /// are never changed; imported notes are plain `.md` files
    /// 2.0.4 opens. Legacy-encoded files import as their decoded
    /// text in the standard format.
    pub fn import_folder(&self, source: &Path, options: &ImportOptions) -> Result<ImportReport> {
        self.check_top_dirs()?;
        if is_symlink_path(source) {
            return Err(Error::new(
                Kind::InvalidName,
                "The import folder is a link. Choose the real folder instead.",
            )
            .with_path(source));
        }
        if !source.is_dir() {
            return Err(Error::new(Kind::NotFound, "Import folder not found.").with_path(source));
        }
        if !options.dest_folder.is_empty() {
            self.resolve_folder_dir(&options.dest_folder)?;
        }
        // Never import the data folder into itself.
        if let (Ok(source_canon), Ok(notes_canon)) =
            (source.canonicalize(), self.notes_dir().canonicalize())
            && (source_canon == notes_canon || source_canon.starts_with(&notes_canon))
        {
            return Err(Error::new(
                Kind::InvalidName,
                "That folder is inside Folio's own Notes folder.",
            )
            .with_path(source));
        }

        let mut report = ImportReport::default();
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut visited = 0usize;
        let mut total_bytes = 0u64;
        // (dir, depth, folder label, subfolder names become labels)
        // The label flag is set at the source root, and again inside
        // a Folio root's Notes/, so Notes/Work/x.md keeps Work.
        let mut stack: Vec<(PathBuf, usize, String, bool)> =
            vec![(source.to_path_buf(), 0, String::new(), true)];
        let mut stopped = false;
        while let Some((dir, depth, top_folder, label_level)) = stack.pop() {
            if stopped {
                break;
            }
            let folio_root = is_folio_root(&dir);
            let entries = match fs::read_dir(crate::model::paths::verbatim(&dir)) {
                Ok(entries) => entries,
                Err(cause) => {
                    report.skipped.push(ImportSkip {
                        source: dir.clone(),
                        reason: format!("could not be read ({cause})"),
                    });
                    continue;
                }
            };
            // Bounded collect: a hostile folder with a million
            // entries must not be gathered and sorted whole to
            // learn it is over the cap. Past the cap, which
            // entries were gathered is filesystem order.
            let remaining = MAX_ENTRIES_VISITED.saturating_sub(visited);
            let entries = collect_entries(&dir, entries, remaining + 1, &mut report);
            // Push subfolders in reverse so the walk is sorted.
            let mut subdirs: Vec<(PathBuf, usize, String, bool)> = Vec::new();
            for entry in entries {
                visited += 1;
                if visited > MAX_ENTRIES_VISITED {
                    // One report line, then the walk stops: a
                    // skip per remaining entry would grow the
                    // report without bound.
                    report.skipped.push(ImportSkip {
                        source: entry.path(),
                        reason: "import stopped: too many files in the folder".to_string(),
                    });
                    stopped = true;
                    break;
                }
                let path = entry.path();
                if is_symlink_path(&path) {
                    report.skipped.push(ImportSkip {
                        source: path,
                        reason: "links are not followed".to_string(),
                    });
                    continue;
                }
                if crate::model::paths::verbatim(&path).is_dir() {
                    let dir_name = entry.file_name().to_string_lossy().into_owned();
                    if folio_root
                        && ["Trash", "Drafts", "History"]
                            .iter()
                            .any(|name| dir_name.eq_ignore_ascii_case(name))
                    {
                        report.skipped.push(ImportSkip {
                            source: path,
                            reason: format!(
                                "Folio's own {dir_name} folder is not imported as live notes"
                            ),
                        });
                        continue;
                    }
                    if options.recursive && depth < MAX_DEPTH {
                        // A Folio root's Notes/ unwraps: its notes
                        // are the live library, at the root and in
                        // their own folders, not in a folder
                        // called Notes.
                        let unwrap_notes = folio_root && dir_name.eq_ignore_ascii_case("Notes");
                        let label = if unwrap_notes {
                            String::new()
                        } else if label_level && options.preserve_folders {
                            entry
                                .file_name()
                                .to_str()
                                .and_then(clean_folder_name)
                                .filter(|name| !name.eq_ignore_ascii_case("root"))
                                .map(|name| {
                                    // A source folder named Archive is
                                    // not Folio's archive: imported
                                    // notes must stay in the main list.
                                    if Self::is_archive_folder(&name) {
                                        "Archive (imported)".to_string()
                                    } else {
                                        name
                                    }
                                })
                                .unwrap_or_default()
                        } else {
                            top_folder.clone()
                        };
                        subdirs.push((path, depth + 1, label, unwrap_notes));
                    } else if options.recursive {
                        report.skipped.push(ImportSkip {
                            source: path,
                            reason: "folder nested too deeply".to_string(),
                        });
                    }
                    continue;
                }
                if !crate::model::paths::verbatim(path.as_path()).is_file() {
                    continue;
                }
                let Some(raw_name) = entry.file_name().to_str().map(str::to_string) else {
                    report.skipped.push(ImportSkip {
                        source: path,
                        reason: "file name is not readable text".to_string(),
                    });
                    continue;
                };
                let lower = raw_name.to_ascii_lowercase();
                if folio_root
                    && matches!(
                        lower.as_str(),
                        "all notes.txt" | "all notes.previous.txt" | "all notes.before-heal.txt"
                    )
                {
                    report.skipped.push(ImportSkip {
                        source: path,
                        reason: "Folio's own backup file is not imported as a note".to_string(),
                    });
                    continue;
                }
                if !(lower.ends_with(".md") || lower.ends_with(".txt")) {
                    continue;
                }
                if candidates.len() + report.duplicates.len() >= options.max_files {
                    report.skipped.push(ImportSkip {
                        source: path,
                        reason: "import file limit reached".to_string(),
                    });
                    continue;
                }
                // No metadata size pre-check: directory-entry
                // sizes can be stale, rejecting a now-valid note.
                // read_bounded + post-read accounting enforce caps.
                let bytes = match read_bounded(&path, MAX_CONTENT_BYTES) {
                    Some(bytes) => bytes,
                    None => {
                        report.skipped.push(ImportSkip {
                            source: path,
                            reason: "could not be read".to_string(),
                        });
                        continue;
                    }
                };
                let (content, _) = decode_note_bytes(&bytes);
                if content.len() > MAX_CONTENT_BYTES {
                    report.skipped.push(ImportSkip {
                        source: path,
                        reason: "too large to import as a note".to_string(),
                    });
                    continue;
                }
                // Only an accepted file spends the budget, by the
                // bytes actually read (metadata can be stale): a
                // rejected or unreadable file must not starve the
                // small files after it.
                let next_total = total_bytes.saturating_add(bytes.len() as u64);
                if next_total > options.max_total_bytes {
                    report.skipped.push(ImportSkip {
                        source: path,
                        reason: "import size limit reached".to_string(),
                    });
                    continue;
                }
                total_bytes = next_total;
                let stem = if lower.ends_with(".txt") {
                    &raw_name[..raw_name.len() - 4]
                } else {
                    md_stem(&raw_name)
                };
                let file_name = sanitize_bare_md_name(&format!("{stem}.md"));
                let folder = if !options.dest_folder.is_empty() {
                    options.dest_folder.clone()
                } else {
                    top_folder.clone()
                };
                candidates.push(Candidate {
                    source: path,
                    folder,
                    file_name,
                    content,
                });
            }
            for subdir in subdirs.into_iter().rev() {
                stack.push(subdir);
            }
        }

        self.write_candidates(candidates, &mut report)?;
        Ok(report)
    }

    /// Import individual dropped `.md` / `.markdown` / `.txt`
    /// files into `dest_folder` (empty for the root). Same rules
    /// as a folder import: links are not followed, names are
    /// sanitised, exact duplicates are skipped, and an existing
    /// note is never overwritten.
    pub fn import_files(&self, paths: &[PathBuf], dest_folder: &str) -> Result<ImportReport> {
        self.check_top_dirs()?;
        if !dest_folder.is_empty() {
            self.resolve_folder_dir(dest_folder)?;
        }
        let mut report = ImportReport::default();
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut total_bytes: u64 = 0;
        for path in paths {
            if candidates.len() >= ImportOptions::default().max_files {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "import stopped: too many files".to_string(),
                });
                break;
            }
            if is_symlink_path(path) || !crate::model::paths::verbatim(path.as_path()).is_file() {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "links are not followed".to_string(),
                });
                continue;
            }
            let Some(raw_name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
            else {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "file name is not readable text".to_string(),
                });
                continue;
            };
            let lower = raw_name.to_ascii_lowercase();
            if !(lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".txt"))
            {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "not a note file".to_string(),
                });
                continue;
            }
            let Some(bytes) = read_bounded(path, MAX_CONTENT_BYTES) else {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "could not be read, or too large to import as a note".to_string(),
                });
                continue;
            };
            let (content, _) = decode_note_bytes(&bytes);
            if content.len() > MAX_CONTENT_BYTES {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "too large to import as a note".to_string(),
                });
                continue;
            }
            let next_total = total_bytes.saturating_add(content.len() as u64);
            if next_total > 512 * 1024 * 1024 {
                report.skipped.push(ImportSkip {
                    source: path.clone(),
                    reason: "import size limit reached".to_string(),
                });
                continue;
            }
            let stem = if lower.ends_with(".txt") {
                &raw_name[..raw_name.len() - 4]
            } else if lower.ends_with(".markdown") {
                &raw_name[..raw_name.len() - 9]
            } else {
                md_stem(&raw_name)
            };
            total_bytes = next_total;
            candidates.push(Candidate {
                source: path.clone(),
                folder: dest_folder.to_string(),
                file_name: sanitize_bare_md_name(&format!("{stem}.md")),
                content,
            });
        }
        self.write_candidates(candidates, &mut report)?;
        Ok(report)
    }

    /// Write import candidates into the library, duplicate-safe:
    /// exact duplicates (hash filter, then byte compare) are
    /// skipped and reported, names are made unique across the
    /// whole library, and nothing existing is overwritten.
    fn write_candidates(
        &self,
        candidates: Vec<Candidate>,
        report: &mut ImportReport,
    ) -> Result<()> {
        // Duplicate detection against the live library and the
        // import set itself: hash first, byte compare on a hit,
        // so a hash collision never drops a different note.
        let existing = self.scan_notes()?;
        // Contents are referenced, not cloned: cloning every
        // live note's body to check duplicates doubled the
        // library in memory for the whole import.
        enum ContentRef {
            Existing(usize),
            Imported(usize),
        }
        let mut imported_contents: Vec<String> = Vec::new();
        let mut by_hash: HashMap<String, Vec<ContentRef>> = HashMap::new();
        for (at, note) in existing.iter().enumerate() {
            if note.load_error.is_none() {
                by_hash
                    .entry(fnv1a_hex(note.content.as_bytes()))
                    .or_default()
                    .push(ContentRef::Existing(at));
            }
        }

        let _guard = self.lock_registry();
        let mut taken_names: HashSet<String> = existing
            .iter()
            .map(|note| name_identity(&note.file_name))
            .collect();
        // Names already in each destination folder (notes and
        // anything else), read once per folder: checking each
        // candidate against a fresh directory scan made a big
        // import into a big library quadratic. A file planted
        // after the snapshot is still caught by the no-replace
        // publish and retried under the next free name.
        let mut dir_names: HashMap<PathBuf, HashSet<String>> = HashMap::new();
        // Next free suffix per stem, so thousands of candidates
        // sharing one name do not each recount from _2.
        let mut next_suffix: HashMap<String, u32> = HashMap::new();
        for candidate in candidates {
            let hash = fnv1a_hex(candidate.content.as_bytes());
            let duplicate = by_hash.get(&hash).is_some_and(|contents| {
                contents.iter().any(|c| match c {
                    ContentRef::Existing(at) => existing[*at].content == candidate.content,
                    ContentRef::Imported(at) => imported_contents[*at] == candidate.content,
                })
            });
            if duplicate {
                report.duplicates.push(candidate.source);
                continue;
            }
            // A destination that no longer resolves (the folder
            // became a link, say) skips the file with the reason
            // said: landing it in the root instead would import
            // it somewhere the report never named.
            let dest_dir = match self.resolve_folder_dir(&candidate.folder) {
                Ok(dir) => dir,
                Err(_) => {
                    report.skipped.push(ImportSkip {
                        source: candidate.source,
                        reason: "the destination folder could not be used".to_string(),
                    });
                    continue;
                }
            };
            if !dest_dir.exists()
                && let Err(cause) = fs::create_dir_all(&dest_dir)
            {
                report.skipped.push(ImportSkip {
                    source: candidate.source,
                    reason: format!("folder could not be created ({cause})"),
                });
                continue;
            }
            let in_dir = dir_names.entry(dest_dir.clone()).or_insert_with(|| {
                let mut names = HashSet::new();
                if let Ok(entries) = fs::read_dir(crate::model::paths::verbatim(&dest_dir)) {
                    for entry in entries.flatten() {
                        if let Some(name) = entry.file_name().to_str() {
                            names.insert(name_identity(name));
                        }
                    }
                }
                names
            });
            // Unique across the whole library, never overwriting:
            // the publish itself is no-replace, and a name taken
            // in the gap between the check and the write (a sync
            // client landing a file there) retries under the next
            // free name instead of replacing what arrived.
            let mut attempts = 0;
            loop {
                let mut file_name = candidate.file_name.clone();
                if taken_names.contains(&name_identity(&file_name))
                    || in_dir.contains(&name_identity(&file_name))
                {
                    let stem = md_stem(&candidate.file_name);
                    let stem_key = name_identity(stem);
                    let mut n = next_suffix.get(&stem_key).copied().unwrap_or(2);
                    loop {
                        let suffix = format!("_{n}.md");
                        file_name = format!("{}{suffix}", stem_fitting(stem, &suffix));
                        if !taken_names.contains(&name_identity(&file_name))
                            && !in_dir.contains(&name_identity(&file_name))
                        {
                            break;
                        }
                        n += 1;
                    }
                    next_suffix.insert(stem_key, n + 1);
                }
                debug_assert!(is_safe_bare_md_name(&file_name));
                let dest = dest_dir.join(&file_name);
                match atomic::write_new_with_budget(
                    &dest,
                    candidate.content.as_bytes(),
                    atomic::RENAME_BUDGET_LOCKED_MS,
                ) {
                    Ok(()) => {
                        self.note_written(&dest, &candidate.content);
                        taken_names.insert(name_identity(&file_name));
                        in_dir.insert(name_identity(&file_name));
                        by_hash
                            .entry(hash)
                            .or_default()
                            .push(ContentRef::Imported(imported_contents.len()));
                        imported_contents.push(candidate.content);
                        report.imported.push(ImportedNote {
                            source: candidate.source,
                            folder: candidate.folder,
                            file_name,
                        });
                        break;
                    }
                    Err(cause) if cause.kind == Kind::NameExists && attempts < 100 => {
                        attempts += 1;
                        taken_names.insert(name_identity(&file_name));
                        in_dir.insert(name_identity(&file_name));
                    }
                    Err(cause) => {
                        report.skipped.push(ImportSkip {
                            source: candidate.source,
                            reason: cause.message,
                        });
                        break;
                    }
                }
            }
        }
        if !report.imported.is_empty() {
            // Register preserved folders so they survive empty.
            let mut folders: Vec<String> = report
                .imported
                .iter()
                .map(|note| note.folder.clone())
                .filter(|folder| !folder.is_empty())
                .collect();
            folders.sort();
            folders.dedup();
            if !folders.is_empty() {
                let mut names = crate::model::registries::read_folders(&self.folders_path());
                let mut changed = false;
                for folder in folders {
                    if !names
                        .iter()
                        .any(|name| name_identity(name) == name_identity(&folder))
                    {
                        names.push(folder);
                        changed = true;
                    }
                }
                if changed
                    && let Err(cause) =
                        crate::model::registries::write_folders(&self.folders_path(), &names)
                {
                    // The notes landed and the folder shows from
                    // disk; only its empty-folder persistence is
                    // at stake, and that failure is logged, never
                    // silently swallowed.
                    self.log_line(&format!(
                        "import: could not register imported folders: {}",
                        cause.message
                    ));
                }
            }
            self.mark_changed();
        }
        Ok(())
    }
}

/// Whether `dir` is a Folio data folder: a `Notes/` folder plus
/// at least one other thing only Folio makes there. A plain folder
/// that happens to hold a `Trash/` of wanted notes is not one, and
/// imports whole.
fn is_folio_root(dir: &Path) -> bool {
    let has = |name: &str| {
        let path = dir.join(name);
        !is_symlink_path(&path) && crate::model::paths::verbatim(&path).exists()
    };
    dir.join("Notes").is_dir()
        && !is_symlink_path(&dir.join("Notes"))
        && (has("settings.json")
            || has("pins.json")
            || has("All Notes.txt")
            || has("Trash")
            || has("Drafts")
            || has("History"))
}

fn read_bounded(path: &Path, max: usize) -> Option<Vec<u8>> {
    let mut file = fs::File::open(crate::model::paths::verbatim(path)).ok()?;
    if file.metadata().ok()?.len() > max as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > max {
        return None;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn the_summary_names_what_did_not_land_and_why() {
        let report = ImportReport {
            imported: vec![ImportedNote {
                source: PathBuf::from("in/ok.md"),
                folder: String::new(),
                file_name: "ok.md".to_string(),
            }],
            duplicates: vec![PathBuf::from("in/copy.md")],
            skipped: vec![
                ImportSkip {
                    source: PathBuf::from("in/linked.md"),
                    reason: "links are not followed".to_string(),
                },
                ImportSkip {
                    source: PathBuf::from("in/huge.md"),
                    reason: "too large to import as a note".to_string(),
                },
            ],
        };
        let summary = report.summary();
        assert!(
            summary.starts_with("1 imported, 1 duplicate(s) skipped, 2 skipped"),
            "{summary}"
        );
        assert!(
            summary.contains("linked.md: links are not followed"),
            "{summary}"
        );
        assert!(summary.contains("huge.md: too large"), "{summary}");
    }

    #[test]
    fn directory_entry_errors_are_reported_once_without_losing_good_entries() {
        let scratch = Scratch::new("import-entry-errors");
        let source = scratch.path().join("incoming");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("one.md"), "one").unwrap();
        fs::write(source.join("two.md"), "two").unwrap();
        let mut results: Vec<std::io::Result<fs::DirEntry>> =
            fs::read_dir(&source).unwrap().collect();
        results.push(Err(std::io::Error::other("first injected entry error")));
        results.push(Err(std::io::Error::other("second injected entry error")));
        let mut report = ImportReport::default();
        let entries = collect_entries(&source, results, 10, &mut report);
        assert_eq!(entries.len(), 2);
        assert_eq!(report.skipped.len(), 1, "{report:?}");
        assert_eq!(report.skipped[0].source, source);
        assert!(
            report.skipped[0]
                .reason
                .contains("some entries could not be read"),
            "{report:?}"
        );
    }

    #[test]
    fn a_file_over_the_byte_budget_does_not_consume_it() {
        let scratch = Scratch::new("import-byte-budget");
        let store = Store::for_test(scratch.path());
        let source = scratch.path().join("incoming");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("a-too-big.md"), "12345").unwrap();
        fs::write(source.join("b-fits.md"), "ok").unwrap();
        let report = store
            .import_folder(
                &source,
                &ImportOptions {
                    max_total_bytes: 4,
                    ..ImportOptions::default()
                },
            )
            .unwrap();
        assert_eq!(report.imported.len(), 1, "{report:?}");
        assert_eq!(report.imported[0].file_name, "b-fits.md");
        assert!(
            report
                .skipped
                .iter()
                .any(|skip| skip.source.ends_with("a-too-big.md")
                    && skip.reason == "import size limit reached"),
            "{report:?}"
        );
    }

    #[test]
    fn import_is_recursive_sanitised_and_never_overwrites() {
        let scratch = Scratch::new("import-basic");
        let store = Store::for_test(scratch.path());
        let source = scratch.path().join("incoming");
        fs::create_dir_all(source.join("Work")).unwrap();
        fs::create_dir_all(source.join("Work").join("Deep")).unwrap();
        fs::write(source.join("hello.md"), "hello import").unwrap();
        fs::write(source.join("notes.txt"), "plain text note").unwrap();
        fs::write(source.join("Work").join("plan.md"), "work plan").unwrap();
        fs::write(
            source.join("Work").join("Deep").join("deep.md"),
            "deep note",
        )
        .unwrap();
        Scratch::write_unsafe(&source.join("CON.md"), "reserved name");
        fs::write(source.join("photo.png"), "not a note").unwrap();
        // Existing note with the same name and different content.
        fs::write(store.notes_dir().join("hello.md"), "original hello").unwrap();
        // Exact duplicate of an existing note.
        fs::write(store.notes_dir().join("same.md"), "same content").unwrap();
        fs::write(source.join("copy.md"), "same content").unwrap();
        // Duplicate inside the import set.
        fs::write(source.join("twice.md"), "twice content").unwrap();
        fs::write(source.join("twice-again.md"), "twice content").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(source.join("hello.md"), source.join("linked.md")).unwrap();

        let report = store
            .import_folder(&source, &ImportOptions::default())
            .unwrap();
        let names: Vec<&str> = report
            .imported
            .iter()
            .map(|note| note.file_name.as_str())
            .collect();
        assert!(names.contains(&"hello_2.md"), "{names:?}");
        assert!(names.contains(&"notes.md"), "{names:?}");
        assert!(names.contains(&"plan.md"), "{names:?}");
        assert!(names.contains(&"deep.md"), "{names:?}");
        assert!(names.contains(&"note-CON.md"), "{names:?}");
        assert_eq!(
            fs::read_to_string(store.notes_dir().join("hello.md")).unwrap(),
            "original hello",
            "existing note never overwritten"
        );
        let plan = report
            .imported
            .iter()
            .find(|note| note.file_name == "plan.md")
            .unwrap();
        assert_eq!(plan.folder, "Work");
        assert_eq!(report.duplicates.len(), 2, "{report:?}");
        #[cfg(unix)]
        assert!(
            report
                .skipped
                .iter()
                .any(|skip| skip.reason.contains("links")),
            "{report:?}"
        );
        // Everything imported scans clean.
        let notes = store.scan_notes().unwrap();
        assert!(
            notes.iter().all(|note| note.load_error.is_none()),
            "{notes:?}"
        );
    }
    #[test]
    fn importing_a_folio_root_skips_trash_drafts_history_and_the_backup() {
        let scratch = Scratch::new("import-folio-root");
        let store = Store::for_test(scratch.path().join("mine").as_path());
        // Another copy's data folder, whole.
        let other = scratch.path().join("other");
        for dir in ["Notes/Work", "Trash", "Drafts", "History", "Exports"] {
            fs::create_dir_all(other.join(dir)).unwrap();
        }
        fs::write(other.join("Notes").join("live.md"), "live note").unwrap();
        fs::write(
            other.join("Notes").join("Work").join("plan.md"),
            "work note",
        )
        .unwrap();
        fs::write(other.join("Trash").join("gone.md"), "trashed note").unwrap();
        fs::write(other.join("Drafts").join("parked.md"), "draft text").unwrap();
        fs::write(other.join("History").join("old.md"), "old version").unwrap();
        fs::write(other.join("All Notes.txt"), "the whole backup").unwrap();
        fs::write(other.join("settings.json"), "{}").unwrap();

        let report = store
            .import_folder(&other, &ImportOptions::default())
            .unwrap();
        let imported: Vec<(&str, &str)> = report
            .imported
            .iter()
            .map(|note| (note.folder.as_str(), note.file_name.as_str()))
            .collect();
        assert!(imported.contains(&("", "live.md")), "{imported:?}");
        assert!(
            imported.contains(&("Work", "plan.md")),
            "Notes unwraps, folders keep: {imported:?}"
        );
        assert_eq!(report.imported.len(), 2, "{report:?}");
        for name in ["Trash", "Drafts", "History", "All Notes.txt"] {
            assert!(
                report
                    .skipped
                    .iter()
                    .any(|skip| skip.source.ends_with(name)),
                "{name} reported skipped: {report:?}"
            );
        }
        let contents: Vec<String> = store
            .scan_notes()
            .unwrap()
            .into_iter()
            .map(|note| note.content)
            .collect();
        assert!(
            !contents.iter().any(|c| c.contains("trashed")),
            "{contents:?}"
        );
        assert!(
            !contents.iter().any(|c| c.contains("backup")),
            "{contents:?}"
        );

        // A plain folder with a Trash subfolder is not a Folio
        // root and imports whole.
        let plain = scratch.path().join("plain");
        fs::create_dir_all(plain.join("Trash")).unwrap();
        fs::write(plain.join("Trash").join("kept.md"), "wanted note").unwrap();
        let report = store
            .import_folder(&plain, &ImportOptions::default())
            .unwrap();
        assert_eq!(report.imported.len(), 1, "{report:?}");
        assert_eq!(report.imported[0].folder, "Trash");
    }
}

#[cfg(test)]
mod hostile_import_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn reserved_and_foreign_files_are_handled() {
        let scratch = Scratch::new("import-hostile");
        let store = Store::for_test(scratch.path());
        let source = scratch.path().join("incoming");
        fs::create_dir_all(&source).unwrap();
        Scratch::write_unsafe(&source.join("CON.txt"), "reserved");
        Scratch::write_unsafe(&source.join("aux.markdown"), "also reserved");
        fs::write(source.join("page.html"), "<script>alert(1)</script>").unwrap();
        fs::write(source.join("data.json"), "{\"a\":1}").unwrap();
        fs::write(source.join("archive.zip"), "PK\x03\x04").unwrap();
        fs::write(source.join("bad-utf8.md"), [0xFF, 0xFE, b'a', 0]).unwrap();
        let paths: Vec<PathBuf> = [
            "CON.txt",
            "aux.markdown",
            "page.html",
            "data.json",
            "archive.zip",
            "bad-utf8.md",
        ]
        .iter()
        .map(|name| source.join(name))
        .collect();
        let report = store.import_files(&paths, "").unwrap();
        let names: Vec<&str> = report
            .imported
            .iter()
            .map(|note| note.file_name.as_str())
            .collect();
        assert!(names.contains(&"note-CON.md"), "{names:?}");
        assert!(names.contains(&"note-aux.md"), "{names:?}");
        assert!(names.contains(&"bad-utf8.md"), "{names:?}");
        assert_eq!(report.skipped.len(), 3, "{report:?}");
        assert!(
            report
                .skipped
                .iter()
                .all(|skip| skip.reason == "not a note file"),
            "{report:?}"
        );
    }

    #[test]
    fn source_archive_folder_imports_into_main_scope() {
        let scratch = Scratch::new("import-archive-label");
        let store = Store::for_test(scratch.path());
        let source = scratch.path().join("incoming");
        fs::create_dir_all(source.join("Archive")).unwrap();
        fs::write(source.join("Archive").join("kept.md"), "still visible").unwrap();
        let report = store
            .import_folder(&source, &ImportOptions::default())
            .unwrap();
        assert_eq!(report.imported.len(), 1, "{report:?}");
        assert_eq!(report.imported[0].folder, "Archive (imported)");
        assert_eq!(store.scan_notes_excluding_archive().unwrap().len(), 1);
        assert!(store.scan_archived_notes().unwrap().is_empty());
    }
}
