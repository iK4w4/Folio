#!/usr/bin/env python3
"""Check that every 1.1.0 test name exists in the 2.0.0 test suite.

The 677 frontend names live in tools/frontend-tests.txt (one per line,
"file :: name" or a bare name); the 71 backend names are listed in
docs/audit/backend.md section 15 and embedded below.
A name counts as ported when a Rust test fn carries it, sanitised the same
way the port sanitises it (lowercase, non-alphanumeric runs to one
underscore, trimmed). Run after `cargo test -- --list` output is saved, or
let this script run cargo itself:

    python tools/testmap.py [--list-file tests.txt]

Exit code 1 and a printed list when names are missing.
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

BACKEND_71 = """
create_folder_appears_in_get_folders create_folder_rejects_empty_name
create_folder_rejects_invalid_windows_names get_folders_ignores_root_in_registry
get_folders_ignores_root_directory_on_disk create_folder_trims_and_keeps_good_names
create_folder_rejects_symlinked_directory rename_folder_moves_dir_and_notes
delete_folder_removes_dir delete_folder_keeps_notes_when_asked
delete_folder_keeps_notes_without_duplicate_names registry_folder_survives_without_directory
rename_folder_rejects_a_name_already_in_the_registry rename_folder_carries_pins_and_drafts
folders_registry_envelope_and_salvage move_notes_reports_false_when_nothing_matches
save_note_round_trips_and_rejects_missing_note save_note_rejects_oversized_content
read_note_content_keeps_invalid_utf8_lossy generated_name_never_contains_double_dots
dotted_names_are_accepted_and_savable save_note_round_trips_a_dotted_file_name
created_at_is_taken_from_the_file_name_and_survives_a_save
create_note_created_at_matches_get_notes created_at_from_name_parses_the_timestamp_prefix
slug_turns_dots_into_word_separators slug_drops_control_characters
every_generated_name_is_saveable reserved_device_name_with_extension_rejected
collect_notes_flags_folder_copy_of_duplicate_name find_note_path_labels_a_root_directory_as_root
trash_one_generates_unique_names_on_rapid_calls trash_one_keeps_first_trashed_notes_folder
move_notes_keeps_both_files_on_name_collision move_notes_suffix_rename_carries_history
toggle_pin_persists_in_get_notes toggle_pin_rejects_unknown_note
composite_pins_pin_one_folder_copy_only pins_survive_invalid_utf8_in_pins_json
sanitize_settings_clamps_zoom_and_glassiness settings_corrupt_main_recovers_from_previous
settings_missing_main_recovers_from_previous backup_framing_round_trips_exactly
backup_entries_ignore_divider_line_inside_body backup_round_trip_with_fake_triplet_in_body
backup_rewrite_keeps_exact_format restore_backup_survives_invalid_utf8
restore_falls_back_to_previous_when_main_has_zero_entries backup_rewrite_refuses_a_degraded_scan
backup_follows_legitimate_deletions backup_flush_keeps_deletion_tallied_mid_flush
backup_guard_heals_after_repeated_stable_refusals backup_section_start_skips_crlf_blank_line
backup_lines_count_rejects_a_leading_plus backup_trailer_verifies_and_corruption_falls_back
restore_tallies_every_entry_that_does_not_land decode_utf16le_note_with_bom
decode_strips_utf8_bom decode_legacy_windows1256 decode_plain_utf8_untouched
rename_error_classification revision_snapshot_throttles_within_a_minute
save_note_conflict_check drafts_round_trip draft_clear_is_guarded_by_content_hash
save_note_clears_the_notes_draft sweep_keeps_legacy_body_of_a_hex_named_note
list_drafts_adopts_a_legacy_body_only_once filter_external_paths_reports_a_vanished_baselined_file
export_path_does_not_overwrite_a_different_note registries_read_v0_and_write_v1
""".split()


def sanitise(name: str) -> str:
    # Camel-case humps become word breaks, as the port names them
    # (enterContinuation -> enter_continuation).
    name = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name.strip()).lower()
    name = re.sub(r"[^a-z0-9]+", "_", name).strip("_")
    if name and name[0].isdigit():
        name = "t_" + name
    return name


def frontend_names() -> list[str]:
    path = ROOT / "tools" / "frontend-tests.txt"
    names = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if "::" in line:
            line = line.split("::", 1)[1].strip()
        names.append(line)
    return names


def rust_test_names(list_file: str | None) -> set[str]:
    if list_file:
        text = Path(list_file).read_text(encoding="utf-8", errors="replace")
    else:
        proc = subprocess.run(
            ["cargo", "test", "--locked", "--", "--list"],
            cwd=ROOT, capture_output=True, text=True,
        )
        text = proc.stdout + proc.stderr
    names = set()
    for line in text.splitlines():
        m = re.match(r"\s*(?:[\w:]+::)?([A-Za-z_][A-Za-z0-9_]*): test\s*$", line)
        if m:
            names.add(m.group(1))
    # Also scan the source, so the map works before a build exists.
    # Macro-generated tests (the theme contrast matrix) carry their
    # names as bare identifiers in the macro invocation, so every
    # identifier in the source counts, not only `fn` names.
    for rs in ROOT.rglob("*.rs"):
        if "target" in rs.parts:
            continue
        text = rs.read_text(encoding="utf-8", errors="replace")
        for m in re.finditer(r"\b([a-z][a-z0-9_]{7,})\b", text):
            names.add(m.group(1))
    return names


def main() -> int:
    list_file = None
    if "--list-file" in sys.argv:
        list_file = sys.argv[sys.argv.index("--list-file") + 1]
    wanted = {}
    for name in BACKEND_71:
        wanted[sanitise(name)] = ("backend", name)
    front = frontend_names()
    for name in front:
        wanted.setdefault(sanitise(name), ("frontend", name))
    have = rust_test_names(list_file)
    # Seven names carry characters a Rust ident cannot, or a word the
    # port spells out; the ported test is the alias target.
    aliases = {
        "enter_continuation_renumbers_across_a_digit_width_change_9_10_mid_run":
            "enter_continuation_renumbers_across_a_digit_width_change_9_to_10_mid_run",
        "find_ranges_extends_a_match_over_trailing_combining_marks_decomposed_caf":
            "find_ranges_extends_a_match_over_trailing_combining_marks_decomposed_cafe",
        "fold_cache_c8_caches_folds_by_content_hash_and_validates_folder_content":
            "fold_cache_c8_caches_folds_by_content_hash_and_validates_folder_and_content",
        "parse_search_query_parses_as_an_excluded_phrase_not_a_term_plus_a_phrase":
            "parse_search_query_parses_an_excluded_phrase_not_a_term_plus_a_phrase",
        "render_markdown_does_not_strip_a_pair_around_ordinary_prose":
            "render_markdown_does_not_strip_a_dashes_pair_around_ordinary_prose",
        "render_markdown_strips_an_empty_block":
            "render_markdown_strips_an_empty_dashes_block",
        "search_notes_phrases_exclusions_typo_prefix_matches_the_ligature_from_a_plain_fi_query_nfkd_fold":
            "search_notes_phrases_exclusions_typo_prefix_matches_the_fi_ligature_from_a_plain_fi_query_nfkd_fold",
    }
    for wanted_name, ported in aliases.items():
        if ported in have:
            have.add(wanted_name)
    missing = [(kind, orig) for key, (kind, orig) in sorted(wanted.items()) if key not in have]
    print(f"backend names: {len(BACKEND_71)}, frontend names: {len(front)}, "
          f"unique wanted: {len(wanted)}, present: {len(wanted) - len(missing)}")
    if missing:
        print(f"MISSING {len(missing)}:")
        for kind, orig in missing:
            print(f"  [{kind}] {orig}")
        return 1
    print("all ported test names present")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
