//! Repo guards that used to be Python scripts under `tools/`.
//!
//! Three checks. The first two were ported from Python scripts so
//! the tree is Rust only; the third guards the note-switch frame:
//!
//! - `version_pins_agree` (was `tools/check_pins.py`): the Cargo.toml
//!   version is semver, every dependency is pinned with `=`, the
//!   toolchain channel is a pinned 1.100.x, CHANGELOG.md carries a
//!   heading for the current version, and README.md carries no stale
//!   version string.
//! - `ported_test_names_all_present` (was `tools/testmap.py` plus
//!   `tools/frontend-tests.txt`): every 1.1.0 test name still exists in
//!   the suite. The 677 frontend names are the vitest inventory of
//!   1.1.0 (lib/backup.test.ts 8, lib/caret.test.ts 6,
//!   lib/continueMarkup.test.ts 22, lib/history.test.ts 12,
//!   lib/markdown.test.ts 42, lib/search.test.ts 39,
//!   lib/themes.test.ts 548); the 71 backend names are the list from
//!   the 1.1.0 backend audit. 748 unique names in total.
//! - `note_switch_first_frame_is_complete`: switching notes never
//!   fades or settles in a second frame.
//!
//! A name counts as ported when a Rust identifier in the tree carries
//! it, sanitised the way the port sanitises it (camel-case humps
//! become word breaks, lowercase, non-alphanumeric runs to one
//! underscore, trimmed). Every identifier counts, not only `fn`
//! names, because macro-generated tests (the theme contrast matrix)
//! carry their names as bare identifiers in the macro invocation.
//! This file is excluded from the scan: it holds the wanted names as
//! string literals, so scanning it would make the check pass itself.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let path = root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

// ---------------------------------------------------------------------
// Version pins (was tools/check_pins.py)
// ---------------------------------------------------------------------

/// The first `version = "..."` at the start of a line in Cargo.toml.
fn cargo_version(cargo: &str) -> Option<String> {
    for line in cargo.lines() {
        let Some(rest) = line.strip_prefix("version") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('"') else {
            continue;
        };
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].to_owned());
        }
    }
    None
}

fn is_semver(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// True when `version = "=...` appears in an inline dependency table.
fn version_key_is_exact(block: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = block[from..].find("version") {
        let rest = block[from + pos + "version".len()..].trim_start();
        if let Some(rest) = rest.strip_prefix('=')
            && rest.trim_start().starts_with("\"=")
        {
            return true;
        }
        from += pos + "version".len();
    }
    false
}

/// True when the dependency is pinned with `=` in Cargo.toml, either
/// as `dep = "=x"` or as `dep = { version = "=x", ... }`.
fn dep_is_exact_pinned(cargo: &str, dep: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = cargo[from..].find(dep) {
        let after_name = from + pos + dep.len();
        let rest = cargo[after_name..].trim_start();
        if let Some(rest) = rest.strip_prefix('=') {
            let rest = rest.trim_start();
            if rest.starts_with("\"=") {
                return true;
            }
            if let Some(block) = rest.strip_prefix('{') {
                let block = block.split('}').next().unwrap_or(block);
                if version_key_is_exact(block) {
                    return true;
                }
            }
        }
        from = after_name;
    }
    false
}

/// The `channel = "..."` value in rust-toolchain.toml.
fn toolchain_channel(toolchain: &str) -> Option<String> {
    let mut from = 0;
    while let Some(pos) = toolchain[from..].find("channel") {
        let rest = toolchain[from + pos + "channel".len()..].trim_start();
        if let Some(rest) = rest.strip_prefix('=')
            && let Some(rest) = rest.trim_start().strip_prefix('"')
            && let Some(end) = rest.find('"')
        {
            return Some(rest[..end].to_owned());
        }
        from += pos + "channel".len();
    }
    None
}

/// Every `x.y.z` version string in the text.
fn version_strings(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts_number = bytes[i].is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.'));
        if starts_number {
            let mut j = i;
            let mut groups = 0;
            while j < bytes.len() {
                let group_start = j;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j == group_start {
                    break;
                }
                groups += 1;
                if groups < 3 && j < bytes.len() && bytes[j] == b'.' {
                    j += 1;
                } else {
                    break;
                }
            }
            if groups == 3 {
                found.push(text[i..j].to_owned());
                i = j;
                continue;
            }
        }
        i += 1;
    }
    found
}

#[test]
fn version_pins_agree() {
    let mut problems: Vec<String> = Vec::new();

    let cargo = read("Cargo.toml");
    let version = cargo_version(&cargo);
    match &version {
        Some(v) if is_semver(v) => {}
        other => problems.push(format!("Cargo.toml version is {other:?}, expected semver")),
    }
    for dep in [
        "windows",
        "windows-numerics",
        "encoding_rs",
        "unicode-segmentation",
        "pulldown-cmark",
    ] {
        if !dep_is_exact_pinned(&cargo, dep) {
            problems.push(format!("{dep} is not pinned with = in Cargo.toml"));
        }
    }

    let channel = toolchain_channel(&read("rust-toolchain.toml"));
    let channel_ok = channel.as_deref().is_some_and(|c| {
        c.strip_prefix("1.100.")
            .is_some_and(|patch| !patch.is_empty() && patch.bytes().all(|b| b.is_ascii_digit()))
    });
    if !channel_ok {
        problems.push("rust-toolchain.toml does not pin a 1.100.x channel".to_owned());
    }

    if let Some(version) = &version {
        let changelog = read("CHANGELOG.md");
        if !changelog.contains(&format!("## [{version}]")) {
            problems.push(format!("CHANGELOG.md has no ## [{version}] heading"));
        }
        // History mentions in CHANGELOG.md are fine; README.md must
        // not carry a version string that is neither the current
        // version nor the pinned toolchain.
        for found in version_strings(&read("README.md")) {
            if found != *version && Some(&found) != channel.as_ref() {
                problems.push(format!("README.md carries stale version string {found}"));
            }
        }
    }

    assert!(
        problems.is_empty(),
        "pin check failed:\n{}",
        problems.join("\n")
    );
}

// ---------------------------------------------------------------------
// Ported test names (was tools/testmap.py + tools/frontend-tests.txt)
// ---------------------------------------------------------------------

/// The 71 backend test names of 1.1.0.
const BACKEND_NAMES: &[&str] = &[
    "create_folder_appears_in_get_folders",
    "create_folder_rejects_empty_name",
    "create_folder_rejects_invalid_windows_names",
    "get_folders_ignores_root_in_registry",
    "get_folders_ignores_root_directory_on_disk",
    "create_folder_trims_and_keeps_good_names",
    "create_folder_rejects_symlinked_directory",
    "rename_folder_moves_dir_and_notes",
    "delete_folder_removes_dir",
    "delete_folder_keeps_notes_when_asked",
    "delete_folder_keeps_notes_without_duplicate_names",
    "registry_folder_survives_without_directory",
    "rename_folder_rejects_a_name_already_in_the_registry",
    "rename_folder_carries_pins_and_drafts",
    "folders_registry_envelope_and_salvage",
    "move_notes_reports_false_when_nothing_matches",
    "save_note_round_trips_and_rejects_missing_note",
    "save_note_rejects_oversized_content",
    "read_note_content_keeps_invalid_utf8_lossy",
    "generated_name_never_contains_double_dots",
    "dotted_names_are_accepted_and_savable",
    "save_note_round_trips_a_dotted_file_name",
    "created_at_is_taken_from_the_file_name_and_survives_a_save",
    "create_note_created_at_matches_get_notes",
    "created_at_from_name_parses_the_timestamp_prefix",
    "slug_turns_dots_into_word_separators",
    "slug_drops_control_characters",
    "every_generated_name_is_saveable",
    "reserved_device_name_with_extension_rejected",
    "collect_notes_flags_folder_copy_of_duplicate_name",
    "find_note_path_labels_a_root_directory_as_root",
    "trash_one_generates_unique_names_on_rapid_calls",
    "trash_one_keeps_first_trashed_notes_folder",
    "move_notes_keeps_both_files_on_name_collision",
    "move_notes_suffix_rename_carries_history",
    "toggle_pin_persists_in_get_notes",
    "toggle_pin_rejects_unknown_note",
    "composite_pins_pin_one_folder_copy_only",
    "pins_survive_invalid_utf8_in_pins_json",
    "sanitize_settings_clamps_zoom_and_glassiness",
    "settings_corrupt_main_recovers_from_previous",
    "settings_missing_main_recovers_from_previous",
    "backup_framing_round_trips_exactly",
    "backup_entries_ignore_divider_line_inside_body",
    "backup_round_trip_with_fake_triplet_in_body",
    "backup_rewrite_keeps_exact_format",
    "restore_backup_survives_invalid_utf8",
    "restore_falls_back_to_previous_when_main_has_zero_entries",
    "backup_rewrite_refuses_a_degraded_scan",
    "backup_follows_legitimate_deletions",
    "backup_flush_keeps_deletion_tallied_mid_flush",
    "backup_guard_heals_after_repeated_stable_refusals",
    "backup_section_start_skips_crlf_blank_line",
    "backup_lines_count_rejects_a_leading_plus",
    "backup_trailer_verifies_and_corruption_falls_back",
    "restore_tallies_every_entry_that_does_not_land",
    "decode_utf16le_note_with_bom",
    "decode_strips_utf8_bom",
    "decode_legacy_windows1256",
    "decode_plain_utf8_untouched",
    "rename_error_classification",
    "revision_snapshot_throttles_within_a_minute",
    "save_note_conflict_check",
    "drafts_round_trip",
    "draft_clear_is_guarded_by_content_hash",
    "save_note_clears_the_notes_draft",
    "sweep_keeps_legacy_body_of_a_hex_named_note",
    "list_drafts_adopts_a_legacy_body_only_once",
    "filter_external_paths_reports_a_vanished_baselined_file",
    "export_path_does_not_overwrite_a_different_note",
    "registries_read_v0_and_write_v1",
];

/// The 677 frontend test names of 1.1.0, "file :: name" per line as
/// exported from vitest.
const FRONTEND_NAMES: &[&str] = &[
    "lib/backup.test.ts :: backup framing (LINES:) a fake divider triplet inside a body stays body text",
    "lib/backup.test.ts :: backup framing (LINES:) appends the FNV-1a integrity trailer over the entries section",
    "lib/backup.test.ts :: backup framing (LINES:) excludes load-error notes from the file and the count",
    "lib/backup.test.ts :: backup framing (LINES:) preserves leading and trailing blank lines of a note",
    "lib/backup.test.ts :: backup framing (LINES:) round-trips plain notes byte for byte",
    "lib/backup.test.ts :: backup framing (LINES:) still parses legacy backups without LINES:",
    "lib/backup.test.ts :: backup framing (LINES:) strips a lone trailing newline like the desktop parser does",
    "lib/backup.test.ts :: backup framing (LINES:) treats a lowercase \"root\" folder label as the root, like the backend",
    "lib/caret.test.ts :: computeCaretLineCol counts from scratch without a cache",
    "lib/caret.test.ts :: computeCaretLineCol extends the count forward and backward on unchanged text",
    "lib/caret.test.ts :: computeCaretLineCol falls back to a full count when an edit lands before the caret",
    "lib/caret.test.ts :: computeCaretLineCol stays exact when Backspace removes text before the caret",
    "lib/caret.test.ts :: computeCaretLineCol stays exact when text is typed at the caret",
    "lib/caret.test.ts :: computeCaretLineCol the cache it returns chains: repeated moves stay incremental",
    "lib/continueMarkup.test.ts :: backspaceMarkup removes one quote level",
    "lib/continueMarkup.test.ts :: backspaceMarkup removes the checkbox level first",
    "lib/continueMarkup.test.ts :: backspaceMarkup removes the checkbox level on a bare task marker at line end",
    "lib/continueMarkup.test.ts :: backspaceMarkup removes the list marker level",
    "lib/continueMarkup.test.ts :: backspaceMarkup returns null when the caret is not after a marker",
    "lib/continueMarkup.test.ts :: enterContinuation continues a blockquote",
    "lib/continueMarkup.test.ts :: enterContinuation continues a bullet list",
    "lib/continueMarkup.test.ts :: enterContinuation continues a list inside a blockquote",
    "lib/continueMarkup.test.ts :: enterContinuation exits a bare task item with no trailing space",
    "lib/continueMarkup.test.ts :: enterContinuation exits an empty task item",
    "lib/continueMarkup.test.ts :: enterContinuation exits the list on an empty item",
    "lib/continueMarkup.test.ts :: enterContinuation increments an ordered list",
    "lib/continueMarkup.test.ts :: enterContinuation keeps indentation",
    "lib/continueMarkup.test.ts :: enterContinuation renumbering stops at a different list or a blank-separated block",
    "lib/continueMarkup.test.ts :: enterContinuation renumbering stops at an item with no trailing space",
    "lib/continueMarkup.test.ts :: enterContinuation renumbers across a digit-width change (9 -> 10) mid-run",
    "lib/continueMarkup.test.ts :: enterContinuation renumbers following ordered items after Enter",
    "lib/continueMarkup.test.ts :: enterContinuation replaces an active selection instead of splitting at the caret",
    "lib/continueMarkup.test.ts :: enterContinuation restarts a task item unchecked",
    "lib/continueMarkup.test.ts :: enterContinuation returns null on a plain line",
    "lib/continueMarkup.test.ts :: enterContinuation returns null when the caret is at or before the marker start",
    "lib/continueMarkup.test.ts :: enterContinuation splits an item at the caret",
    "lib/history.test.ts :: EditorHistory caps a single step larger than the byte cap survives",
    "lib/history.test.ts :: EditorHistory caps the byte cap drops the oldest steps first",
    "lib/history.test.ts :: EditorHistory caps the step count is capped at 500",
    "lib/history.test.ts :: EditorHistory coalescing a newline always starts a fresh step",
    "lib/history.test.ts :: EditorHistory coalescing an edit over 50 chars always starts a fresh step",
    "lib/history.test.ts :: EditorHistory coalescing forceNewStep always starts a fresh step",
    "lib/history.test.ts :: EditorHistory coalescing merges a typing burst into one step (merge by re-diff)",
    "lib/history.test.ts :: EditorHistory coalescing never coalesces typing with deletion, in either order",
    "lib/history.test.ts :: EditorHistory coalescing recording the unchanged content is a no-op",
    "lib/history.test.ts :: EditorHistory coalescing the 700 ms burst window bounds coalescing",
    "lib/history.test.ts :: EditorHistory redo a fresh edit after undo invalidates the redo stack",
    "lib/history.test.ts :: EditorHistory redo an edit never coalesces across an undo",
    "lib/markdown.test.ts :: findTaskCheckbox counts tasks inside blockquotes",
    "lib/markdown.test.ts :: findTaskCheckbox does not count task-looking lines inside fenced code",
    "lib/markdown.test.ts :: findTaskCheckbox flips the real task when a fenced copy of it comes first",
    "lib/markdown.test.ts :: findTaskCheckbox ignores task-looking lines inside front matter and offsets positions",
    "lib/markdown.test.ts :: findTaskCheckbox locates tasks in document order, including inside code-free lists",
    "lib/markdown.test.ts :: renderMarkdown does not let author-supplied data-line attributes survive",
    "lib/markdown.test.ts :: renderMarkdown does not strip a --- pair around ordinary prose",
    "lib/markdown.test.ts :: renderMarkdown drops remote images even after rendering",
    "lib/markdown.test.ts :: renderMarkdown highlights fenced code with hljs classes",
    "lib/markdown.test.ts :: renderMarkdown keeps data-line anchors aligned after an HTML comment block",
    "lib/markdown.test.ts :: renderMarkdown keeps data-line anchors aligned when block HTML splits a paragraph",
    "lib/markdown.test.ts :: renderMarkdown keeps the paragraph anchor when raw HTML sits between blocks",
    "lib/markdown.test.ts :: renderMarkdown never stamps a raw author HTML checkbox as a task",
    "lib/markdown.test.ts :: renderMarkdown renders GFM with heading ids and no <br> for soft newlines",
    "lib/markdown.test.ts :: renderMarkdown renders task lists with live indexed checkboxes",
    "lib/markdown.test.ts :: renderMarkdown replicates md.parse (fixture corpus) code",
    "lib/markdown.test.ts :: renderMarkdown replicates md.parse (fixture corpus) headings",
    "lib/markdown.test.ts :: renderMarkdown replicates md.parse (fixture corpus) links",
    "lib/markdown.test.ts :: renderMarkdown replicates md.parse (fixture corpus) raw html",
    "lib/markdown.test.ts :: renderMarkdown replicates md.parse (fixture corpus) table",
    "lib/markdown.test.ts :: renderMarkdown replicates md.parse (fixture corpus) tasks",
    "lib/markdown.test.ts :: renderMarkdown rewrites relative image srcs through the resolver and keeps them",
    "lib/markdown.test.ts :: renderMarkdown stamps data-line anchors on block elements",
    "lib/markdown.test.ts :: renderMarkdown strips YAML front matter before parsing",
    "lib/markdown.test.ts :: renderMarkdown strips an empty --- block",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) allows only the revamp attribute allowances",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) drops checkboxes that are not marked task items",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) drops comments",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) drops forms and form controls with their contents",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) drops remote images entirely (offline: no tracking pixels)",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) drops script, style and iframe with their contents",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) drops svg and math with their contents",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) escapes text nodes",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) keeps https, http, mailto, tel and anchor hrefs, adding rel",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) keeps raster data: images, drops svg and html data URIs",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) keeps safe markdown HTML untouched",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) removes javascript: hrefs, plain and entity-encoded",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) removes other dangerous schemes from hrefs",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) returns an empty string for empty input",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) strips event handlers, styles and other attributes",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) turns a marked task checkbox into a live indexed checkbox",
    "lib/markdown.test.ts :: sanitizeMarkdownHtml (DOMPurify policy) unwraps unknown tags but keeps their text",
    "lib/search.test.ts :: findRanges caps collection at FIND_RANGES_CAP and reports truncation",
    "lib/search.test.ts :: findRanges extends a match over trailing combining marks (decomposed café)",
    "lib/search.test.ts :: findRanges matches Greek final sigma the way searchNotes folds it",
    "lib/search.test.ts :: findRanges matches through diacritics, covering the original characters",
    "lib/search.test.ts :: findRanges merges overlapping ranges from different terms",
    "lib/search.test.ts :: findRanges returns nothing for empty inputs",
    "lib/search.test.ts :: findRanges returns ranges in original-text indices",
    "lib/search.test.ts :: fold cache (C8) caches folds by contentHash and validates folder + content",
    "lib/search.test.ts :: fold cache (C8) caches hashless notes in the WeakMap fallback, with validation",
    "lib/search.test.ts :: fold cache (C8) clears itself when it outgrows ~2x the searched corpus",
    "lib/search.test.ts :: foldWithMap agrees with the whole-string fold matches normalizeForSearch on a tricky corpus",
    "lib/search.test.ts :: foldWithMap agrees with the whole-string fold matches normalizeForSearch on generated sigma-heavy strings",
    "lib/search.test.ts :: getMatchSnippet prefers the line with the most distinct terms and skips the title line",
    "lib/search.test.ts :: getMatchSnippet returns empty when nothing matches",
    "lib/search.test.ts :: getMatchSnippet returns the first matching line",
    "lib/search.test.ts :: getMatchSnippet windows long lines around the match",
    "lib/search.test.ts :: normalizeForSearch / tokenizeQuery folds diacritics and case",
    "lib/search.test.ts :: normalizeForSearch / tokenizeQuery splits, folds and dedupes terms",
    "lib/search.test.ts :: parseSearchQuery an unterminated quote degrades to plain terms",
    "lib/search.test.ts :: parseSearchQuery drops a token that is exactly a dash",
    "lib/search.test.ts :: parseSearchQuery drops tokens made only of quote characters",
    "lib/search.test.ts :: parseSearchQuery parses -\"...\" as an excluded phrase, not a term plus a phrase",
    "lib/search.test.ts :: parseSearchQuery splits terms, quoted phrases and exclusions",
    "lib/search.test.ts :: parseSearchQuery tokenizeQuery returns highlight terms (terms + phrases, no exclusions)",
    "lib/search.test.ts :: searchNotes finds accented text from an unaccented query",
    "lib/search.test.ts :: searchNotes matches terms in any order (AND semantics, not phrase)",
    "lib/search.test.ts :: searchNotes ranks a title hit above a body-only hit",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix a quoted phrase must appear as one substring",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix a title hit still beats body spam after the BM25 rescoring",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix an excluded phrase drops notes containing the whole phrase only",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix an excluded term drops the note even when the terms match",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix an exclusion-only query filters without reordering",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix matches the ﬁ ligature from a plain \"fi\" query (NFKD fold)",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix the last term is present as a word prefix where no surface has it as a substring",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix the last term scores word-start hits above mid-word hits",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix the same body frequency ranks higher in a shorter note (length norm)",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix tolerates a one-edit typo in a longer term",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix typo tolerance covers at most ONE term per note",
    "lib/search.test.ts :: searchNotes — phrases, exclusions, typo, prefix typo tolerance measures lengths in code points, not UTF-16 units",
    "lib/themes.test.ts :: glassAlpha decreases monotonically with glassiness",
    "lib/themes.test.ts :: glassAlpha goes more translucent at glassiness 100 and clamps out-of-range input",
    "lib/themes.test.ts :: glassAlpha hits the classic Folio values at glassiness 70",
    "lib/themes.test.ts :: glassAlpha is exactly 1.0 at glassiness 0 (Solid means solid)",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amber Navy (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Amethyst (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Bronze (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Deep Teal (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Forest (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Graphite Pink (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Indigo Amber (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lagoon (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Lavender (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Mist Slate (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Rose (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Royal Blue (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Sage Gold (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Tangerine (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Ultraviolet (light) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (dark) text, muted and faint clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) accent button text clears 4.5:1 on BOTH gradient ends",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) accent-as-text clears 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) accent-as-text clears 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) all five code colors clear 4.5:1 on the pre background mix",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) code colors clear 4.5:1 on bg",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) code keyword and function colors keep a visible distance",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) danger button text clears 4.5:1 on danger",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) danger, ok and warn clear 4.5:1 on bg and differ from each other",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) danger, ok and warn clear 4.5:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) focus ring clears 3:1 on bg, raised and solid glass",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) focus ring clears 3:1 on the modal surfaces too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) muted and faint clear 4.5:1 on raised and solid glass too",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) muted, faint and accent-as-text clear 4.5:1 on the full-frost modal surface",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) muted, faint and accent-as-text clear 4.5:1 on the raised-underlay modal and the solid strong fill",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) selection pair clears 4.5:1",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) strong border clears ~3:1 on bg and raised",
    "lib/themes.test.ts :: theme derivation contrast guarantees Violet (light) text, muted and faint clear 4.5:1 on bg",
];

/// Seven names carry characters a Rust ident cannot, or a word the
/// port spells out; the ported test is the alias target.
const ALIASES: &[(&str, &str)] = &[
    (
        "enter_continuation_renumbers_across_a_digit_width_change_9_10_mid_run",
        "enter_continuation_renumbers_across_a_digit_width_change_9_to_10_mid_run",
    ),
    (
        "find_ranges_extends_a_match_over_trailing_combining_marks_decomposed_caf",
        "find_ranges_extends_a_match_over_trailing_combining_marks_decomposed_cafe",
    ),
    (
        "fold_cache_c8_caches_folds_by_content_hash_and_validates_folder_content",
        "fold_cache_c8_caches_folds_by_content_hash_and_validates_folder_and_content",
    ),
    (
        "parse_search_query_parses_as_an_excluded_phrase_not_a_term_plus_a_phrase",
        "parse_search_query_parses_an_excluded_phrase_not_a_term_plus_a_phrase",
    ),
    (
        "render_markdown_does_not_strip_a_pair_around_ordinary_prose",
        "render_markdown_does_not_strip_a_dashes_pair_around_ordinary_prose",
    ),
    (
        "render_markdown_strips_an_empty_block",
        "render_markdown_strips_an_empty_dashes_block",
    ),
    (
        "search_notes_phrases_exclusions_typo_prefix_matches_the_ligature_from_a_plain_fi_query_nfkd_fold",
        "search_notes_phrases_exclusions_typo_prefix_matches_the_fi_ligature_from_a_plain_fi_query_nfkd_fold",
    ),
];

fn sanitise(name: &str) -> String {
    // Camel-case humps become word breaks, as the port names them
    // (enterContinuation -> enter_continuation).
    let mut spaced = String::new();
    let mut prev: Option<char> = None;
    for c in name.trim().chars() {
        if c.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            spaced.push('_');
        }
        spaced.push(c);
        prev = Some(c);
    }
    let mut out = String::new();
    for c in spaced.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.starts_with(|c: char| c.is_ascii_digit()) {
        format!("t_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// Every identifier of test-name shape (`[a-z][a-z0-9_]{7,}`) in the
/// tree's Rust sources, so the map works before a build exists.
/// Macro-generated tests carry their names as bare identifiers in the
/// macro invocation, so every identifier counts, not only `fn` names.
fn collect_identifiers(dir: &Path, have: &mut HashSet<String>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            if name != "target" && name != ".git" {
                collect_identifiers(&path, have);
            }
        } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("tests/guards.rs")
        {
            let bytes = fs::read(&path).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                if word.len() >= 8
                    && word.starts_with(|c: char| c.is_ascii_lowercase())
                    && word
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                {
                    have.insert(word.to_owned());
                }
            }
        }
    }
}

#[test]
fn ported_test_names_all_present() {
    assert_eq!(BACKEND_NAMES.len(), 71, "backend names");
    assert_eq!(FRONTEND_NAMES.len(), 677, "frontend names");

    let mut wanted: BTreeMap<String, (&str, String)> = BTreeMap::new();
    for name in BACKEND_NAMES {
        wanted.insert(sanitise(name), ("backend", (*name).to_owned()));
    }
    for line in FRONTEND_NAMES {
        let name = match line.split_once("::") {
            Some((_, name)) => name.trim(),
            None => line.trim(),
        };
        wanted
            .entry(sanitise(name))
            .or_insert(("frontend", name.to_owned()));
    }
    assert_eq!(wanted.len(), 748, "unique wanted names");

    let mut have = HashSet::new();
    collect_identifiers(&root(), &mut have);
    for (wanted_name, ported) in ALIASES {
        if have.contains(*ported) {
            have.insert((*wanted_name).to_owned());
        }
    }

    let missing: Vec<String> = wanted
        .iter()
        .filter(|(key, _)| !have.contains(*key))
        .map(|(_, (kind, orig))| format!("[{kind}] {orig}"))
        .collect();
    assert!(
        missing.is_empty(),
        "{} of 748 ported test names missing:\n{}",
        missing.len(),
        missing.join("\n")
    );
}

#[test]
fn note_switch_first_frame_is_complete() {
    // No pane fade keyed by the note: switching notes must not paint
    // the new note at partial opacity (the screen-flash bug).
    let editor = read("src/app/editor.rs");
    assert!(
        !editor.contains("panes-token"),
        "editor panes must not fade in on note switch"
    );
    // Selection settles (spell ranges, card reveal) before the scene
    // is drawn, not after present in a second frame.
    let app = read("src/app/mod.rs");
    let settle = app
        .find("A note switch settles before the first frame")
        .expect("selection settle block");
    let scene = app.find("render::draw_scene").expect("scene draw");
    assert!(settle < scene, "selection must settle before drawing");
}
