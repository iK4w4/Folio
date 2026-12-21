//! Heavy stress checks, ignored in CI so the normal suite stays
//! fast. Run them explicitly:
//!
//! ```text
//! cargo test --locked --test stress -- --ignored --nocapture
//! ```
//!
//! Each prints its timings; the assertions are correctness (counts,
//! bytes, recovery), never wall-clock, so a slow machine fails
//! nothing here — the numbers are for the audit record.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use folio::model::display;
use folio::model::log::Log;
use folio::model::search::{Doc, search};
use folio::store::{ExportFormat, Store};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("folio-stress")
        .join(format!("{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
#[ignore = "heavy: run with --ignored --nocapture"]
fn ten_thousand_notes_scan_and_search() {
    let root = scratch("10k");
    // 10k notes of ~1.9 KB, the audit corpus shape, written
    // directly so setup is not the thing being measured.
    let body = "budget meeting notes with searchable words and a #work tag. ".repeat(30);
    for n in 0..10_000 {
        let folder = if n % 10 == 0 { "Notes/Work" } else { "Notes" };
        write(
            &root.join(format!("{folder}/2026-01-01-000000-note-{n:05}.md")),
            format!("# Note {n}\n\n{body} unique{n}\n").as_bytes(),
        );
    }
    let store = Store::open(root.clone(), Arc::new(Log::open(&root))).unwrap();
    let started = Instant::now();
    let notes = store.scan_notes().unwrap();
    let scan = started.elapsed();
    assert_eq!(notes.len(), 10_000);
    let docs: Vec<Doc> = notes
        .iter()
        .map(|note| {
            Doc::new(
                display::title(&note.content),
                note.folder.clone(),
                note.content.clone(),
                note.modified,
                note.file_name.clone(),
            )
        })
        .collect();
    let started = Instant::now();
    let cold = search(&docs, "budget");
    let cold_time = started.elapsed();
    assert_eq!(cold.len(), 10_000);
    let started = Instant::now();
    let warm = search(&docs, "budget meeting");
    let warm_time = started.elapsed();
    assert_eq!(warm.len(), 10_000);
    let started = Instant::now();
    let filtered = search(&docs, "tag:work folder:Work");
    let filtered_time = started.elapsed();
    assert_eq!(filtered.len(), 1_000);
    eprintln!(
        "10k notes: scan {scan:?}, cold search {cold_time:?}, warm search {warm_time:?}, tag+folder search {filtered_time:?}"
    );
}

#[test]
#[ignore = "heavy: run with --ignored --nocapture"]
fn ten_megabyte_note_open_save_export_backup() {
    let root = scratch("10mb");
    let line = "A long line of note text that keeps going with words and numbers 12345.\n";
    let content = format!("# Big note\n\n{}", line.repeat(150_000));
    assert!(content.len() > 10 * 1024 * 1024, "{}", content.len());
    write(
        &root.join("Notes/2026-01-01-000000-big-abc123.md"),
        content.as_bytes(),
    );
    let store = Store::open(root.clone(), Arc::new(Log::open(&root))).unwrap();

    let started = Instant::now();
    let notes = store.scan_notes().unwrap();
    let open = started.elapsed();
    let big = &notes[0];
    assert!(big.load_error.is_none(), "{:?}", big.load_error);
    assert_eq!(big.content.len(), content.len());

    let edited = format!("{content}one more line\n");
    let started = Instant::now();
    let outcome = store
        .save_note("", &big.file_name, &edited, Some(&big.content_hash), false)
        .unwrap();
    let save = started.elapsed();
    assert_eq!(outcome.size_bytes, edited.len() as u64);
    assert_eq!(
        std::fs::read(root.join("Notes").join(&big.file_name)).unwrap(),
        edited.as_bytes()
    );

    let started = Instant::now();
    let export_path = store
        .export_note_as("", &big.file_name, ExportFormat::Html)
        .unwrap();
    let export = started.elapsed();
    assert!(std::fs::metadata(&export_path).unwrap().len() > edited.len() as u64);

    store.mark_changed();
    let started = Instant::now();
    assert!(store.flush_backup(None).unwrap());
    let backup = started.elapsed();
    let backup_text = std::fs::read_to_string(root.join("All Notes.txt")).unwrap();
    assert!(backup_text.contains("one more line"));
    eprintln!(
        "10 MB note ({} bytes): open/scan {open:?}, save {save:?}, HTML export {export:?}, backup {backup:?}",
        content.len()
    );
}

#[test]
#[ignore = "heavy: run with --ignored --nocapture"]
fn kill_mid_save_partial_temp_and_draft_recovery() {
    let root = scratch("kill-mid-save");
    write(
        &root.join("Notes/2026-01-01-000000-note-abc123.md"),
        b"# Note\n\nsaved text\n",
    );
    let store = Store::open(root.clone(), Arc::new(Log::open(&root))).unwrap();
    let notes = store.scan_notes().unwrap();
    let note = &notes[0];
    // The draft lands first (as autosave does), then the process
    // dies mid-save: a partial temp file beside the note, the
    // note itself still holding the old text.
    store
        .save_draft(
            "",
            &note.file_name,
            "# Note\n\nunsaved newer text\n",
            &note.content_hash,
        )
        .unwrap();
    let temp = root
        .join("Notes")
        .join(format!(".tmp-{}-abc123-def456", std::process::id()));
    write(&temp, b"# Note\n\nunsaved newer te");
    // A second crash shape: a draft body whose registry write
    // never landed (no record claims it).
    write(
        &root.join("Drafts/0123456789abcdef.draft"),
        b"# Orphan\n\nrecovered orphan text\n",
    );
    drop(store);

    // Next launch: the partial temp is swept, the note is intact,
    // and both drafts are offered back.
    let store = Store::open(root.clone(), Arc::new(Log::open(&root))).unwrap();
    assert!(!temp.exists(), "partial temp swept at open");
    assert_eq!(
        std::fs::read_to_string(root.join("Notes").join(&note.file_name)).unwrap(),
        "# Note\n\nsaved text\n",
        "the note on disk was never half-written"
    );
    let drafts = store.drafts();
    let parked = drafts
        .iter()
        .find(|draft| draft.file_name == note.file_name)
        .expect("registered draft offered");
    assert_eq!(parked.content, "# Note\n\nunsaved newer text\n");
    assert!(!parked.recovered_orphan);
    let orphan = drafts
        .iter()
        .find(|draft| draft.recovered_orphan)
        .expect("orphan draft body recovered, not deleted");
    assert_eq!(orphan.content, "# Orphan\n\nrecovered orphan text\n");
}

#[test]
fn trash_original_name_stays_2_0_4_readable() {
    // New-code data parsed by 2.0.4 expectations: a trash entry
    // that carries originalName (a name collision on trash) still
    // has the exact envelope and known keys 2.0.4 reads; the
    // extra key is one it ignores.
    let root = scratch("trash-original");
    write(&root.join("Notes/same.md"), b"# Root copy\n");
    write(&root.join("Notes/Work/same.md"), b"# Work copy\n");
    let store = Store::open(root.clone(), Arc::new(Log::open(&root))).unwrap();
    assert!(store.delete_note("", "same.md").unwrap());
    assert!(store.delete_note("Work", "same.md").unwrap());
    let trash = std::fs::read_to_string(root.join("trash.json")).unwrap();
    assert!(trash.contains("\"version\""), "{trash}");
    assert!(trash.contains("\"entries\""), "{trash}");
    assert!(trash.contains("\"fileName\""), "{trash}");
    assert!(trash.contains("\"folder\""), "{trash}");
    assert!(
        trash.contains("\"originalName\": \"same.md\""),
        "collision keeps the original name: {trash}"
    );
    // And the new code restores both, each to its own folder.
    let trashed = store.scan_trash().unwrap();
    assert_eq!(trashed.len(), 2);
    for note in &trashed {
        assert!(store.restore_note(&note.file_name).unwrap());
    }
    assert_eq!(
        std::fs::read_to_string(root.join("Notes/same.md")).unwrap(),
        "# Root copy\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("Notes/Work/same.md")).unwrap(),
        "# Work copy\n"
    );
}
