//! pins.json, folders.json, trash.json, drafts.json: the small
//! registry files beside the program. Readers accept every shape
//! 1.1.0 accepted (the current envelope, the older bare forms) and
//! salvage entry by entry, so one bad entry never wipes the rest
//! when the next write lands. A byte-order mark is skipped,
//! one invalid byte never discards a whole file, and writes
//! happen only when the content changes.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::model::atomic;
use crate::model::json::{self, Value};
use crate::model::names::{clean_folder_name, is_safe_bare_md_name};
use crate::model::time::Moment;

/// Largest registry/settings file read whole. Past this the file
/// is treated as corrupt (and preserved aside before any rewrite)
/// rather than read into memory on every scan.
pub const MAX_REGISTRY_BYTES: u64 = 16 * 1024 * 1024;

/// Read a file lossily: one invalid byte must not discard the
/// whole file, or the next write would erase every entry.
pub fn read_text_lossy(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// [`read_text_lossy`] with a size cap: `None` when the file is
/// missing, unreadable, or larger than `max_bytes`.
pub fn read_text_lossy_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > max_bytes {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The aside path a damaged registry is preserved at:
/// `<name>.corrupt-<stamp>`, suffixed until free.
fn corrupt_aside_path(path: &Path) -> PathBuf {
    let stamp = Moment::now().local().history_name();
    let base = format!(
        "{}.corrupt-{stamp}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let mut candidate = path.with_file_name(&base);
    let mut n = 2u32;
    while candidate.symlink_metadata().is_ok() {
        candidate = path.with_file_name(format!("{base}-{n}"));
        n += 1;
    }
    candidate
}

/// Preserve a damaged registry file beside itself before a
/// rewrite replaces it, so salvageable entries are never
/// destroyed by the next write. Returns where it went. A huge
/// file is renamed aside (the caller rewrites the original
/// straight after); a normal one is copied, leaving the
/// original in place until the rewrite lands.
pub fn preserve_corrupt_registry(path: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let aside = corrupt_aside_path(path);
    if meta.len() > MAX_REGISTRY_BYTES {
        fs::rename(path, &aside).ok()?;
    } else {
        fs::copy(path, &aside).ok()?;
    }
    Some(aside)
}

/// Is the file at `path` a damaged registry of this shape:
/// present with content, but unparseable, the wrong shape, or
/// holding entries the salvage reader would drop? `entry_ok`
/// judges one raw entry. A missing or empty file is not damaged.
fn registry_is_damaged(path: &Path, key: &str, entry_ok: &dyn Fn(&Value) -> bool) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if meta.len() > MAX_REGISTRY_BYTES {
        return true;
    }
    let Some(data) = read_text_lossy_bounded(path, MAX_REGISTRY_BYTES) else {
        return true;
    };
    if data.trim().is_empty() {
        return false;
    }
    let Some(value) = json::parse(&data) else {
        return true;
    };
    match entries_of(&value, key) {
        Some(entries) => entries.iter().any(|entry| !entry_ok(entry)),
        None => true,
    }
}

/// Write a registry envelope, preserving unknown envelope keys
/// from the file already there (a newer version's keys survive
/// this version rewriting the file) and preserving the whole
/// file aside first when it is damaged.
fn write_json_preserving(path: &Path, value: &Value, entries_key: &str) -> Result<bool> {
    let mut value = value.clone();
    if let Value::Object(pairs) = &mut value
        && let Some(data) = read_text_lossy_bounded(path, MAX_REGISTRY_BYTES)
        && let Some(Value::Object(existing)) = json::parse(&data)
    {
        for (key, item) in existing {
            if key != "version"
                && key != entries_key
                && !pairs.iter().any(|(known, _)| *known == key)
            {
                pairs.push((key, item));
            }
        }
    }
    atomic::write_if_changed_with_budget(
        path,
        value.to_string_pretty().as_bytes(),
        atomic::RENAME_BUDGET_LOCKED_MS,
    )
}

/// Checked-reader core: `None` when the file exists with content
/// that is not this registry's shape at all; salvaged entries
/// otherwise (a missing or empty file is an empty registry).
fn read_entries_checked(path: &Path, key: &str) -> Option<Vec<Value>> {
    let meta = fs::metadata(path).ok();
    match meta {
        None => return Some(Vec::new()),
        Some(meta) if !meta.is_file() => return None,
        Some(meta) if meta.len() > MAX_REGISTRY_BYTES => return None,
        _ => {}
    }
    let data = read_text_lossy_bounded(path, MAX_REGISTRY_BYTES)?;
    if data.trim().is_empty() {
        return Some(Vec::new());
    }
    let value = json::parse(&data)?;
    entries_of(&value, key).map(|entries| entries.to_vec())
}

/// The entries array of a registry file: the named key of an
/// envelope object, or the bare array itself. `None` when the file
/// holds neither shape.
fn entries_of<'a>(value: &'a Value, key: &str) -> Option<&'a [Value]> {
    match value {
        Value::Array(items) => Some(items),
        Value::Object(_) => value.get(key).and_then(Value::as_array),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// Pins. On disk: {"version":2,"pins":["<folder>\n<name>", ...]}.
// Version 1 and the bare array hold bare names, which pin every
// copy of the name; the next write upgrades the file to version 2.
// ---------------------------------------------------------------------

/// The composite pin key for one note: folder, newline, file name.
/// The folder is empty for a root note, so its key starts with the
/// newline.
pub fn pin_key(folder: &str, file_name: &str) -> String {
    format!("{folder}\n{file_name}")
}

/// Is this stored pin entry usable: a bare name, or a composite
/// whose name is a safe bare name and whose folder is empty or a
/// clean folder name?
pub fn is_valid_pin_entry(entry: &str) -> bool {
    match entry.split_once('\n') {
        Some((folder, file_name)) => {
            is_safe_bare_md_name(file_name)
                && (folder.is_empty()
                    || (!folder.eq_ignore_ascii_case("root")
                        && clean_folder_name(folder).as_deref() == Some(folder)))
        }
        None => is_safe_bare_md_name(entry),
    }
}

/// Does the pin set pin this note? A composite key pins exactly one
/// folder and name; a legacy bare name pins every copy.
pub fn pin_matches(pins: &HashSet<String>, folder: &str, file_name: &str) -> bool {
    pins.contains(&pin_key(folder, file_name)) || pins.contains(file_name)
}

pub fn read_pins(path: &Path) -> HashSet<String> {
    read_pins_checked(path).unwrap_or_default()
}

/// Like [`read_pins`], but `None` when the file exists with
/// content that is not a pins registry, so callers can surface
/// the damage instead of treating it as no pins.
pub fn read_pins_checked(path: &Path) -> Option<HashSet<String>> {
    Some(
        read_entries_checked(path, "pins")?
            .iter()
            .filter_map(Value::as_str)
            .filter(|entry| is_valid_pin_entry(entry))
            .map(str::to_string)
            .collect(),
    )
}

/// Write the pins as the version 2 envelope, sorted. Returns
/// whether the file changed.
pub fn write_pins(path: &Path, pins: &HashSet<String>) -> Result<bool> {
    if registry_is_damaged(path, "pins", &|entry| {
        entry.as_str().is_some_and(is_valid_pin_entry)
    }) {
        preserve_corrupt_registry(path);
    }
    let mut names: Vec<String> = pins.iter().cloned().collect();
    names.sort();
    write_json_preserving(
        path,
        &Value::Object(vec![
            ("version".into(), Value::Number(2.0)),
            (
                "pins".into(),
                Value::Array(names.into_iter().map(Value::String).collect()),
            ),
        ]),
        "pins",
    )
}

// ---------------------------------------------------------------------
// Folders. On disk: {"version":1,"folders":["Name", ...]}; the bare
// array is the older form.
// ---------------------------------------------------------------------

pub fn read_folders(path: &Path) -> Vec<String> {
    read_folders_checked(path).unwrap_or_default()
}

/// Like [`read_folders`], but `None` on a damaged file.
pub fn read_folders_checked(path: &Path) -> Option<Vec<String>> {
    Some(
        read_entries_checked(path, "folders")?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

pub fn write_folders(path: &Path, names: &[String]) -> Result<bool> {
    if registry_is_damaged(path, "folders", &|entry| entry.as_str().is_some()) {
        preserve_corrupt_registry(path);
    }
    write_json_preserving(
        path,
        &Value::Object(vec![
            ("version".into(), Value::Number(1.0)),
            (
                "folders".into(),
                Value::Array(names.iter().cloned().map(Value::String).collect()),
            ),
        ]),
        "folders",
    )
}

// ---------------------------------------------------------------------
// Trash. On disk: {"version":1,"entries":[{"fileName","folder",
// "trashedAt"}]}; the older form is a bare array of triples.
// ---------------------------------------------------------------------

/// Where one trashed note came from, and when it was trashed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntry {
    pub file_name: String,
    pub folder: String,
    pub trashed_at: String,
    /// The name the note had before a Trash collision suffix;
    /// empty when it kept its name. An extra key 2.0.4 ignores
    /// (and drops on its own rewrite, losing only this hint).
    pub original_name: String,
}

fn trash_entry_of(value: &Value) -> Option<TrashEntry> {
    if value.as_object().is_some() {
        // Only the name is required: a record missing its folder
        // or time still restores (to the root) instead of being
        // dropped, which would lose the record for good.
        return Some(TrashEntry {
            file_name: value.get("fileName")?.as_str()?.to_string(),
            folder: value
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            trashed_at: value
                .get("trashedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            original_name: value
                .get("originalName")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        });
    }
    let items = value.as_array()?;
    if items.len() != 3 {
        return None;
    }
    Some(TrashEntry {
        file_name: items[0].as_str()?.to_string(),
        folder: items[1].as_str()?.to_string(),
        trashed_at: items[2].as_str()?.to_string(),
        original_name: String::new(),
    })
}

pub fn read_trash(path: &Path) -> Vec<TrashEntry> {
    read_trash_checked(path).unwrap_or_default()
}

/// Like [`read_trash`], but `None` on a damaged file.
pub fn read_trash_checked(path: &Path) -> Option<Vec<TrashEntry>> {
    Some(
        read_entries_checked(path, "entries")?
            .iter()
            .filter_map(trash_entry_of)
            .collect(),
    )
}

pub fn write_trash(path: &Path, entries: &[TrashEntry]) -> Result<bool> {
    if registry_is_damaged(path, "entries", &|entry| trash_entry_of(entry).is_some()) {
        preserve_corrupt_registry(path);
    }
    write_json_preserving(
        path,
        &Value::Object(vec![
            ("version".into(), Value::Number(1.0)),
            (
                "entries".into(),
                Value::Array(
                    entries
                        .iter()
                        .map(|entry| {
                            let mut pairs = vec![
                                ("fileName".into(), Value::String(entry.file_name.clone())),
                                ("folder".into(), Value::String(entry.folder.clone())),
                                ("trashedAt".into(), Value::String(entry.trashed_at.clone())),
                            ];
                            if !entry.original_name.is_empty()
                                && entry.original_name != entry.file_name
                            {
                                pairs.push((
                                    "originalName".into(),
                                    Value::String(entry.original_name.clone()),
                                ));
                            }
                            Value::Object(pairs)
                        })
                        .collect(),
                ),
            ),
        ]),
        "entries",
    )
}

// ---------------------------------------------------------------------
// Drafts. On disk: {"version":1,"entries":[{"fileName","folder",
// "savedAt","baseHash","contentHash"}]}. The draft bodies live in
// Drafts/; this registry says which drafts exist.
// ---------------------------------------------------------------------

/// One parked draft's record, without its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftEntry {
    pub file_name: String,
    pub folder: String,
    pub saved_at: String,
    pub base_hash: String,
    pub content_hash: String,
}

fn draft_entry_of(value: &Value) -> Option<DraftEntry> {
    value.as_object()?;
    Some(DraftEntry {
        file_name: value.get("fileName")?.as_str()?.to_string(),
        folder: value
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        saved_at: value
            .get("savedAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        base_hash: value
            .get("baseHash")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        content_hash: value
            .get("contentHash")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

pub fn read_drafts(path: &Path) -> Vec<DraftEntry> {
    read_drafts_checked(path).unwrap_or_default()
}

/// Like [`read_drafts`], but `None` when the file exists with
/// content that does not parse as a drafts registry. Callers that
/// would delete or rewrite based on the list must not treat a
/// corrupt registry as an empty one.
pub fn read_drafts_checked(path: &Path) -> Option<Vec<DraftEntry>> {
    let meta = fs::metadata(path).ok();
    match meta {
        None => {
            return if path.exists() {
                None
            } else {
                Some(Vec::new())
            };
        }
        Some(meta) if !meta.is_file() || meta.len() > MAX_REGISTRY_BYTES => return None,
        _ => {}
    }
    let data = read_text_lossy_bounded(path, MAX_REGISTRY_BYTES)?;
    if data.trim().is_empty() {
        return Some(Vec::new());
    }
    let value = json::parse(&data)?;
    // Only the envelope ever existed for drafts; a bare array is
    // not a drafts registry.
    let entries = value.get("entries").and_then(Value::as_array)?;
    Some(entries.iter().filter_map(draft_entry_of).collect())
}

pub fn write_drafts(path: &Path, entries: &[DraftEntry]) -> Result<bool> {
    if registry_is_damaged(path, "entries", &|entry| draft_entry_of(entry).is_some()) {
        preserve_corrupt_registry(path);
    }
    write_json_preserving(
        path,
        &Value::Object(vec![
            ("version".into(), Value::Number(1.0)),
            (
                "entries".into(),
                Value::Array(
                    entries
                        .iter()
                        .map(|entry| {
                            Value::Object(vec![
                                ("fileName".into(), Value::String(entry.file_name.clone())),
                                ("folder".into(), Value::String(entry.folder.clone())),
                                ("savedAt".into(), Value::String(entry.saved_at.clone())),
                                ("baseHash".into(), Value::String(entry.base_hash.clone())),
                                (
                                    "contentHash".into(),
                                    Value::String(entry.content_hash.clone()),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]),
        "entries",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::scratch::Scratch;

    #[test]
    fn pins_survive_invalid_utf8_in_pins_json() {
        // pins.json is read lossily: an invalid byte inside one entry
        // must not wipe every pin (the next pin write would then
        // overwrite the file and lose them all).
        let scratch = Scratch::new("pins-invalid-utf8");
        let path = scratch.path().join("pins.json");
        let mut bytes = b"[\"keepme.md\", \"ba".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(b"d.md\"]");
        fs::write(&path, &bytes).unwrap();
        let pins = read_pins(&path);
        assert!(
            pins.contains("keepme.md"),
            "the valid pin must survive invalid UTF-8 elsewhere in pins.json; got {pins:?}"
        );
    }

    #[test]
    fn registries_read_v0_and_write_v1() {
        let scratch = Scratch::new("registries-v0");
        // Seed v0 files: pins = bare array, trash = bare tuple array.
        let pins_file = scratch.path().join("pins.json");
        fs::write(&pins_file, "[\"some-note.md\"]").unwrap();
        let pins = read_pins(&pins_file);
        assert!(pins.contains("some-note.md"), "v0 pins must still parse");
        write_pins(&pins_file, &pins).unwrap();
        let written = fs::read_to_string(&pins_file).unwrap();
        assert!(
            written.contains("\"version\": 2"),
            "pins must upgrade to the v2 envelope: {written}"
        );
        assert!(
            read_pins(&pins_file).contains("some-note.md"),
            "v2 pins must parse"
        );

        let trash_file = scratch.path().join("trash.json");
        fs::write(
            &trash_file,
            "[[\"gone.md\",\"Work\",\"2026-01-01T00:00:00+03:30\"]]",
        )
        .unwrap();
        let reg = read_trash(&trash_file);
        assert_eq!(reg.len(), 1, "v0 trash tuples must still parse");
        assert_eq!(reg[0].file_name, "gone.md");
        write_trash(&trash_file, &reg).unwrap();
        let written = fs::read_to_string(&trash_file).unwrap();
        assert!(
            written.contains("\"version\": 1"),
            "trash must upgrade to the v1 envelope: {written}"
        );
        let reg2 = read_trash(&trash_file);
        assert_eq!(reg2.len(), 1, "v1 trash entries must parse");
        assert_eq!(reg2[0].folder, "Work");
    }

    #[test]
    fn folders_registry_envelope_and_salvage() {
        let scratch = Scratch::new("folders-envelope");
        let path = scratch.path().join("folders.json");
        // v1 envelope parses.
        fs::write(&path, "{\"version\":1,\"folders\":[\"Alpha\",\"Beta\"]}").unwrap();
        assert_eq!(
            read_folders(&path),
            vec!["Alpha".to_string(), "Beta".to_string()]
        );
        // Legacy bare array still parses.
        fs::write(&path, "[\"Gamma\"]").unwrap();
        assert_eq!(read_folders(&path), vec!["Gamma".to_string()]);
        // A damaged envelope salvages its string entries.
        fs::write(&path, "{\"version\":1,\"folders\":[\"Delta\",42,null]}").unwrap();
        assert_eq!(read_folders(&path), vec!["Delta".to_string()]);
        // Writes use the envelope.
        write_folders(&path, &["Epsilon".to_string()]).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("\"version\": 1"),
            "folders must write the v1 envelope: {written}"
        );
        assert!(written.contains("\"folders\""), "{written}");
        assert_eq!(read_folders(&path), vec!["Epsilon".to_string()]);
    }

    #[test]
    fn a_bom_registry_reads_and_an_unchanged_write_is_skipped() {
        let scratch = Scratch::new("registries-bom");
        let path = scratch.path().join("pins.json");
        fs::write(&path, "\u{feff}{\"version\":2,\"pins\":[\"\\nnote.md\"]}").unwrap();
        let pins = read_pins(&path);
        assert!(pins.contains("\nnote.md"), "the mark is skipped: {pins:?}");
        assert!(
            write_pins(&path, &pins).unwrap(),
            "the file is rewritten once"
        );
        assert!(
            !write_pins(&path, &pins).unwrap(),
            "writing the same pins again changes nothing"
        );
        // Corrupt beyond salvage reads as empty, never as an error.
        fs::write(&path, "{ not json at all").unwrap();
        assert!(read_pins(&path).is_empty());
        let drafts = scratch.path().join("drafts.json");
        fs::write(
            &drafts,
            "{\"version\":1,\"entries\":[{\"fileName\":\"a.md\",\"savedAt\":\"x\"},42,{\"fileName\":\"b.md\"}]}",
        )
        .unwrap();
        let entries = read_drafts(&drafts);
        assert_eq!(
            entries.len(),
            2,
            "salvage keeps entries missing optional fields: {entries:?}"
        );
        assert_eq!(entries[0].file_name, "a.md");
        assert_eq!(entries[1].file_name, "b.md");
    }
}

#[cfg(test)]
mod lane_a_tests {
    use super::*;
    use crate::model::scratch::Scratch;

    fn aside_files(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".corrupt-"))
            .collect()
    }

    #[test]
    fn corrupt_registries_are_preserved_before_rewrite() {
        let scratch = Scratch::new("registry-corrupt-preserve");
        // Pins: one salvageable entry, one broken, damaged envelope.
        let pins = scratch.path().join("pins.json");
        fs::write(
            &pins,
            "{\"version\":2,\"pins\":[\"\\nkeep.md\",42],\"future\":[1]}",
        )
        .unwrap();
        assert!(read_pins(&pins).contains("\nkeep.md"));
        write_pins(&pins, &read_pins(&pins)).unwrap();
        assert_eq!(aside_files(scratch.path()).len(), 1);
        let written = fs::read_to_string(&pins).unwrap();
        assert!(written.contains("keep.md"), "{written}");
        assert!(
            written.contains("\"future\""),
            "unknown key kept: {written}"
        );
        // Fully corrupt trash: checked reader says so, write preserves.
        let trash = scratch.path().join("trash.json");
        fs::write(&trash, "{ not json").unwrap();
        assert!(read_trash_checked(&trash).is_none());
        write_trash(&trash, &[]).unwrap();
        assert_eq!(aside_files(scratch.path()).len(), 2);
        // Folders + drafts checked readers.
        let folders = scratch.path().join("folders.json");
        fs::write(&folders, "[42]").unwrap();
        assert_eq!(read_folders_checked(&folders), Some(Vec::new()));
        fs::write(&folders, "garbage").unwrap();
        assert!(read_folders_checked(&folders).is_none());
        write_folders(&folders, &["Work".to_string()]).unwrap();
        assert_eq!(aside_files(scratch.path()).len(), 3);
        // Trash entry missing folder/time salvages.
        fs::write(
            &trash,
            "{\"version\":1,\"entries\":[{\"fileName\":\"gone.md\"}]}",
        )
        .unwrap();
        let entries = read_trash(&trash);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name, "gone.md");
    }
}
