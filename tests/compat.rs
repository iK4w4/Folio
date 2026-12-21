//! Compatibility: a data folder in 1.1.0's exact formats opens in
//! the current version, is used, and every file it writes back is still in 1.1.0's
//! format, so the folder works in both versions. Runs on any machine:
//! the store carries no Windows types.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use folio::model::log::Log;
use folio::store::Store;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("folio-compat")
        .join(format!("{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A folder as 1.1.0 leaves it: settings, registries, notes in two
/// folders, one trashed note, one draft, one history snapshot.
fn fixture_1_1_0(root: &Path) {
    write(
        &root.join("settings.json"),
        br#"{"theme":"light","palette":"lagoon","zoom":110,"editorFontFamily":"serif","uiBold":true,"spellCheck":false,"lineNumbers":true,"glassiness":40,"editorFontSize":16,"viewMode":"split","version":1}"#,
    );
    write(
        &root.join("pins.json"),
        "{\"version\": 2,\"pins\":[\"\\n2026-01-02-030405-hello-abc123.md\"]}".as_bytes(),
    );
    write(
        &root.join("folders.json"),
        br#"{"version":1,"folders":["Ideas"]}"#,
    );
    write(&root.join("trash.json"), br#"{"version":1,"entries":[]}"#);
    write(&root.join("drafts.json"), br#"{"version":1,"entries":[]}"#);
    write(
        &root.join("Notes/2026-01-02-030405-hello-abc123.md"),
        "# Hello\n\nFirst note, with **bold** and a #tag.\n".as_bytes(),
    );
    write(
        &root.join("Notes/Ideas/2026-01-03-040506-persian-def456.md"),
        "یادداشت فارسی\n\nمتن راست‌به‌چپ با عدد 123 و English در میان.\n".as_bytes(),
    );
    write(
        &root.join("Notes/2026-01-04-050607-legacy-ghi789.md"),
        &[
            0xD3, 0xE1, 0xC7, 0xE3, b'\n', b'\n', 0xE3, 0xD1, 0xCD, 0xC8, 0xC7, b'\n',
        ],
    );
}

#[test]
fn a_1_1_0_folder_opens_and_stays_in_1_1_0_formats() {
    let root = scratch("roundtrip");
    fixture_1_1_0(&root);
    let log = Arc::new(Log::open(&root));
    let store = Store::open(root.clone(), log).unwrap();

    // Settings load exactly as written.
    let (settings, recovered) = store.load_settings().unwrap();
    assert!(!recovered);
    assert_eq!(settings.theme, "light");
    assert_eq!(settings.palette, "lagoon");
    assert_eq!(settings.zoom, 110);
    assert_eq!(settings.glassiness, 40);
    assert_eq!(settings.view_mode, "split");

    // Notes scan: three notes, pin honoured, Persian intact, the legacy
    // file decoded but its bytes untouched by the scan.
    let legacy_before =
        std::fs::read(root.join("Notes/2026-01-04-050607-legacy-ghi789.md")).unwrap();
    let notes = store.scan_notes().unwrap();
    assert_eq!(notes.len(), 3);
    let hello = notes
        .iter()
        .find(|n| n.file_name.contains("hello"))
        .unwrap();
    assert!(hello.pinned);
    let persian = notes
        .iter()
        .find(|n| n.file_name.contains("persian"))
        .unwrap();
    assert_eq!(persian.folder, "Ideas");
    assert!(persian.content.starts_with("یادداشت فارسی"));
    assert_eq!(
        std::fs::read(root.join("Notes/2026-01-04-050607-legacy-ghi789.md")).unwrap(),
        legacy_before,
        "scanning must never rewrite a note"
    );

    // Save an edit; the file stays plain Markdown and the registry files
    // stay in their 1.1.0 envelopes.
    let outcome = store
        .save_note(
            "",
            &hello.file_name,
            "# Hello\n\nEdited in 2.0.0.\n",
            Some(&hello.content_hash),
            false,
        )
        .unwrap();
    assert!(!outcome.content_hash.is_empty());
    assert_eq!(
        std::fs::read_to_string(root.join("Notes").join(&hello.file_name)).unwrap(),
        "# Hello\n\nEdited in 2.0.0.\n"
    );
    let pins = std::fs::read_to_string(root.join("pins.json")).unwrap();
    assert!(
        pins.contains("\"version\"") && pins.contains("\"pins\""),
        "pins envelope kept: {pins}"
    );
    let folders = std::fs::read_to_string(root.join("folders.json")).unwrap();
    assert!(
        folders.contains("\"version\"") && folders.contains("Ideas"),
        "folders envelope kept: {folders}"
    );

    // Settings save keeps the same keys 1.1.0 reads.
    store.save_settings(&settings).unwrap();
    let saved = std::fs::read_to_string(root.join("settings.json")).unwrap();
    for key in [
        "\"theme\"",
        "\"palette\"",
        "\"zoom\"",
        "\"editorFontFamily\"",
        "\"glassiness\"",
        "\"viewMode\"",
    ] {
        assert!(saved.contains(key), "settings key {key} kept: {saved}");
    }
    assert!(
        root.join("settings.previous.json").exists(),
        "previous generation kept"
    );

    // Backup writes All Notes.txt and it restores without overwriting.
    store.mark_changed();
    assert!(store.flush_backup(None).unwrap());
    let backup = std::fs::read_to_string(root.join("All Notes.txt")).unwrap();
    assert!(backup.contains("Edited in 2.0.0."));
    assert!(backup.contains("یادداشت فارسی"));
    let report = store.restore_backup().unwrap();
    assert!(!report.is_empty());

    // Trash and restore round-trip through trash.json's envelope.
    assert!(store.delete_note("", &hello.file_name).unwrap());
    let trash = std::fs::read_to_string(root.join("trash.json")).unwrap();
    assert!(
        trash.contains("\"version\"") && trash.contains("\"entries\""),
        "trash envelope kept: {trash}"
    );
    assert_eq!(store.scan_trash().unwrap().len(), 1);
    assert!(store.restore_note(&hello.file_name).unwrap());
    assert!(root.join("Notes").join(&hello.file_name).exists());
}

#[test]
fn damaged_files_are_survived_not_reset() {
    let root = scratch("damage");
    fixture_1_1_0(&root);
    // Corrupt settings with a good previous copy.
    write(&root.join("settings.previous.json"), br#"{"theme":"dark","palette":"forest","zoom":100,"editorFontFamily":"system","uiBold":false,"spellCheck":true,"lineNumbers":false,"glassiness":70,"editorFontSize":14,"viewMode":"edit","version":1}"#);
    write(&root.join("settings.json"), b"{not json");
    // Corrupt registries and a corrupt backup.
    write(&root.join("pins.json"), b"\xff\xfe garbage");
    write(&root.join("All Notes.txt"), b"garbage without framing");
    let log = Arc::new(Log::open(&root));
    let store = Store::open(root.clone(), log).unwrap();
    let (settings, recovered) = store.load_settings().unwrap();
    assert!(recovered, "previous settings recovered");
    assert_eq!(settings.palette, "forest");
    // Notes still scan; a corrupt backup restore reports, never panics.
    assert_eq!(store.scan_notes().unwrap().len(), 3);
    let _ = store.restore_backup();
    // A note past the old 4 MiB cap now opens whole (32 MiB cap);
    // past the new cap it is read-only flagged, not truncated.
    let ten_mb = vec![b'b'; 10 * 1024 * 1024];
    write(&root.join("Notes/2026-01-05-060708-ten-jkl012.md"), &ten_mb);
    let notes = store.scan_notes().unwrap();
    let ten = notes.iter().find(|n| n.file_name.contains("ten")).unwrap();
    assert!(ten.load_error.is_none(), "{:?}", ten.load_error);
    assert_eq!(ten.content.len(), ten_mb.len());
    let big = vec![b'a'; 32 * 1024 * 1024 + 1];
    write(&root.join("Notes/2026-01-05-060708-big-jkl012.md"), &big);
    let notes = store.scan_notes().unwrap();
    let big_note = notes.iter().find(|n| n.file_name.contains("big")).unwrap();
    assert_eq!(big_note.load_error.as_deref(), Some("too_large"));
    assert_eq!(
        std::fs::metadata(root.join("Notes/2026-01-05-060708-big-jkl012.md"))
            .unwrap()
            .len(),
        big.len() as u64,
        "oversized note bytes untouched"
    );
}

#[test]
fn rtl_and_mixed_text_round_trips_byte_exact() {
    let root = scratch("rtl");
    fixture_1_1_0(&root);
    let log = Arc::new(Log::open(&root));
    let store = Store::open(root.clone(), log).unwrap();
    let corpus = "عنوان\n\nفارسی و English و עברית و 中文 و emoji 🎉 و عدد ۱۲۳.\n\n- [ ] کار\n- [x] انجام شد\n";
    let note = store.create_note("", corpus).unwrap();
    let path = root.join("Notes").join(&note.file_name);
    assert_eq!(std::fs::read(&path).unwrap(), corpus.as_bytes());
    let notes = store.scan_notes().unwrap();
    let found = notes
        .iter()
        .find(|n| n.file_name == note.file_name)
        .unwrap();
    assert_eq!(found.content, corpus);
}

/// A folder as 2.0.4 leaves it (same envelopes as 1.1.0, pins
/// v2), used with the new features, then re-read with
/// 2.0.4-format expectations: every file the new code writes is
/// a plain file 2.0.4 already understands.
#[test]
fn new_features_write_only_2_0_4_plain_files() {
    let root = scratch("new-features");
    fixture_1_1_0(&root);
    let log = Arc::new(Log::open(&root));
    let store = Store::open(root.clone(), log).unwrap();

    // Archive is a plain folder of plain notes.
    let notes = store.scan_notes().unwrap();
    let hello = notes
        .iter()
        .find(|n| n.file_name.contains("hello"))
        .unwrap();
    assert_eq!(
        store
            .archive_notes(&[(hello.folder.clone(), hello.file_name.clone())])
            .unwrap(),
        1
    );
    assert!(
        root.join("Notes/Archive").join(&hello.file_name).is_file(),
        "archived note is a plain file in Notes/Archive"
    );
    // 2.0.4's scan (root + one folder level) still sees it.
    assert_eq!(store.scan_notes().unwrap().len(), 3);
    assert_eq!(store.scan_notes_excluding_archive().unwrap().len(), 2);

    // Import writes plain .md notes.
    let incoming = root.join("incoming");
    write(&incoming.join("imported.txt"), b"imported plain text");
    let report = store
        .import_folder(&incoming, &folio::store::ImportOptions::default())
        .unwrap();
    assert_eq!(report.imported.len(), 1);
    assert_eq!(
        std::fs::read_to_string(root.join("Notes/imported.md")).unwrap(),
        "imported plain text"
    );

    // Settings with unknown keys: known keys stay 2.0.4-shaped,
    // unknown keys ride along for the newer version.
    let incoming_settings = root.join("incoming-settings.json");
    write(
        &incoming_settings,
        br#"{"theme":"light","version":1,"futureKey":true}"#,
    );
    store.import_settings(&incoming_settings).unwrap();
    let saved = std::fs::read_to_string(root.join("settings.json")).unwrap();
    for key in ["\"theme\"", "\"palette\"", "\"zoom\"", "\"version\""] {
        assert!(saved.contains(key), "settings key {key} kept: {saved}");
    }
    assert!(saved.contains("\"futureKey\": true"), "{saved}");

    // Backup still the exact 1.1.0/2.0.4 framing, archived and
    // imported notes included, and restores without overwriting.
    store.mark_changed();
    assert!(store.flush_backup(None).unwrap());
    let backup = std::fs::read_to_string(root.join("All Notes.txt")).unwrap();
    assert!(backup.starts_with("# FOLIO BACKUP - ATOMIC ALL NOTES\n"));
    assert!(backup.contains("FOLDER: Archive"), "{backup}");
    assert!(backup.contains("imported plain text"), "{backup}");
    let report = store.restore_backup().unwrap();
    assert!(!report.is_empty());

    // Registries keep their envelopes after all of the above.
    for (file, key) in [
        ("pins.json", "\"pins\""),
        ("folders.json", "\"folders\""),
        ("trash.json", "\"entries\""),
        ("drafts.json", "\"entries\""),
    ] {
        let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
        if !text.is_empty() {
            assert!(text.contains(key), "{file} envelope kept: {text}");
        }
    }
    let folders = std::fs::read_to_string(root.join("folders.json")).unwrap();
    assert!(folders.contains("Archive"), "{folders}");
}
