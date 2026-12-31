//! Note and folder names: what is safe, and how new names are made.
//! The rules are 1.1.0's, with one rule for folder names everywhere:
//! `validate_folder_name` says in plain words what
//! `clean_folder_name` would refuse, and the store asks it before
//! creating or renaming a folder.

use crate::model::atomic;
use crate::model::time::{Civil, Moment};
use crate::unicode::props;

/// Cap on note content, in bytes: 32 MiB. A 10 MB note (a pasted
/// book, a log, a data dump) opens, edits, exports and backs up
/// whole; past 32 MiB a note is flagged read-only instead of
/// being read into memory on every scan, which is where the cost
/// lands (the whole library is scanned with bodies). 2.0.4 flags
/// a note over its old 4 MiB cap read-only but never destroys it,
/// so a big note degrades safely on a downgrade.
pub const MAX_CONTENT_BYTES: usize = 32 * 1024 * 1024;

/// Cap on a parked draft, in bytes: twice the note cap, so text
/// that grew past the note cap inside the editor can still be
/// parked for recovery instead of living only in memory.
pub const MAX_DRAFT_BYTES: usize = 64 * 1024 * 1024;

/// The archive folder inside Notes. A plain folder, so 2.0.4
/// lists and backs up archived notes as ordinary notes.
pub const ARCHIVE_FOLDER: &str = "Archive";

/// Invisible direction/zero-width characters that can spoof a
/// name in a list or a backup header. Never allowed in a name
/// Folio writes; a hand-placed name carrying one is repaired.
pub fn is_spoofing_char(c: char) -> bool {
    matches!(c,
        '\u{061c}'
        | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'
        | '\u{2066}'..='\u{2069}'
        | '\u{feff}')
}

/// The seventeen palette ids: 1.1.0's sixteen in order, then Emerald.
pub const PALETTE_IDS: [&str; 17] = [
    "forest",
    "ember",
    "sage",
    "lagoon",
    "ultraviolet",
    "indigo",
    "graphite",
    "violet",
    "bronze",
    "teal",
    "mist",
    "lavender",
    "royal",
    "tangerine",
    "amethyst",
    "rose",
    "emerald",
];

/// The identity key for a name: composed (NFC) and lowercased, so
/// the same name spelled with different normalisation or case is
/// the same note, the way the filesystem sees it.
pub fn name_identity(file_name: &str) -> String {
    // ASCII is already composed, lowercases bytewise, and holds
    // neither sigma nor long s: one allocation instead of four.
    // The scan keys every name in the library through here.
    if file_name.is_ascii() {
        return file_name.to_ascii_lowercase();
    }
    // NTFS upcases before comparing: final sigma and long s fold
    // onto sigma and s there, so they are the same name here too.
    props::to_lowercase(&props::compose_nfc(file_name))
        .replace('\u{03c2}', "\u{03c3}")
        .replace('\u{017f}', "s")
        // NTFS upcases dotless i to ASCII I.
        .replace('\u{0131}', "i")
}

/// Is this a reserved device name (CON, PRN, AUX, NUL, COM1-9,
/// LPT1-9), with or without an extension already stripped? The
/// superscript forms COM¹ and kin are reserved too.
pub fn is_reserved_device_name(base: &str) -> bool {
    // Windows ignores trailing spaces and dots, so `CON ` is `CON`.
    let base = base.trim_end_matches([' ', '.']);
    matches!(
        props::to_uppercase(base).as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "COM\u{00b9}"
            | "COM\u{00b2}"
            | "COM\u{00b3}"
            | "LPT\u{00b9}"
            | "LPT\u{00b2}"
            | "LPT\u{00b3}"
    )
}

/// Clean a folder name the way 1.1.0 did for names arriving from
/// disk or a backup file: strip the characters a path cannot hold,
/// trim, and refuse what is left when it is empty, `.` or `..`,
/// holds invisible characters, ends with a dot, is a reserved
/// device name, or runs over 100 characters.
pub fn clean_folder_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return None;
    }
    if cleaned
        .chars()
        .any(|c| c.is_control() || is_spoofing_char(c))
    {
        return None;
    }
    if cleaned.ends_with('.') {
        return None;
    }
    if is_reserved_device_name(cleaned.split('.').next().unwrap_or("")) {
        return None;
    }
    if cleaned.chars().count() > 100 || cleaned.len() > 255 {
        return None;
    }
    Some(cleaned)
}

/// Why a folder name the user typed cannot be used, in plain words,
/// or `None` when it can. This is the one rule: a name
/// with a character a path cannot hold is refused with the reason,
/// not silently rewritten into a different folder.
pub fn validate_folder_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Some("Enter a folder name.".to_string());
    }
    if name
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
    {
        return Some("Folder names cannot contain < > : \" / \\ | ? *".to_string());
    }
    if name.chars().any(|c| c.is_control() || is_spoofing_char(c)) {
        return Some("Folder names cannot contain invisible characters.".to_string());
    }
    if name == "." || name == ".." {
        return Some("That folder name is not allowed.".to_string());
    }
    if name.ends_with('.') {
        return Some("Folder names cannot end with a dot.".to_string());
    }
    // "Root" is the backup label for notes with no folder, so it can
    // never be a real folder name.
    if name.eq_ignore_ascii_case("root") {
        return Some("\"Root\" is reserved for notes with no folder.".to_string());
    }
    if name.chars().count() > 100 {
        return Some("Folder names cannot be longer than 100 characters.".to_string());
    }
    // One path component holds at most 255 bytes, however few
    // characters that is in a wide script.
    if name.len() > 255 {
        return Some("That folder name is too long.".to_string());
    }
    let base = name.split('.').next().unwrap_or("");
    if is_reserved_device_name(base) {
        return Some(format!("\"{base}\" is a reserved Windows name."));
    }
    None
}

/// Is this a safe bare `.md` file name: one path component, at most
/// 200 bytes, none of the characters a path cannot hold, no
/// invisible characters, no dot or space at the ends of the stem,
/// and not a reserved device name. A `..` inside the name is fine;
/// it is one component, not a step up.
pub fn is_safe_bare_md_name(name: &str) -> bool {
    if name.is_empty() || !name.to_ascii_lowercase().ends_with(".md") {
        return false;
    }
    if name.len() > 200 {
        return false;
    }
    if name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(|c| {
            matches!(c, '<' | '>' | '"' | '|' | '?' | '*') || c.is_control() || is_spoofing_char(c)
        })
    {
        return false;
    }
    let stem = &name[..name.len() - 3];
    if stem.is_empty() || stem.starts_with('.') || stem.ends_with('.') || stem.ends_with(' ') {
        return false;
    }
    if stem == ".." {
        return false;
    }
    if is_reserved_device_name(stem.split('.').next().unwrap_or("")) {
        return false;
    }
    true
}

/// The file name without its `.md` ending, matched without regard
/// to case: `NOTE.MD` and `note.md` are the same file.
pub fn md_stem(file_name: &str) -> &str {
    let bytes = file_name.as_bytes();
    if bytes.len() >= 3
        && bytes[bytes.len() - 3] == b'.'
        && bytes[bytes.len() - 2].eq_ignore_ascii_case(&b'm')
        && bytes[bytes.len() - 1].eq_ignore_ascii_case(&b'd')
    {
        &file_name[..file_name.len() - 3]
    } else {
        file_name
    }
}

/// The longest start of `stem` that still fits with `suffix` inside
/// the 200-byte name cap, cut on a character boundary.
pub fn stem_fitting(stem: &str, suffix: &str) -> String {
    let mut out = String::new();
    for c in stem.chars() {
        if out.len() + c.len_utf8() + suffix.len() > 200 {
            break;
        }
        out.push(c);
    }
    out
}

/// The file-name slug for a note: its first non-empty line, with
/// the characters a path cannot hold, dots and invisible
/// characters turned into word separators, words joined by `-`,
/// cut to 36 characters. Dots become separators so a generated
/// name never contains `..`.
pub fn slug(content: &str) -> String {
    // Streamed and stopped at 36 characters: the first line of
    // a crafted note can be megabytes, and cleaning and joining
    // all of it to keep 36 characters was pure waste on save.
    let Some(first_line) = content
        .lines()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
    else {
        return String::new();
    };
    let mut out = String::new();
    let mut out_chars = 0usize;
    let mut pending_dash = false;
    for c in first_line.chars() {
        if out_chars >= 36 {
            break;
        }
        let c = if c == '.'
            || c == '\u{feff}'
            || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || c.is_control()
            || is_spoofing_char(c)
        {
            ' '
        } else {
            c
        };
        if c.is_whitespace() {
            pending_dash = !out.is_empty();
            continue;
        }
        if pending_dash {
            out.push('-');
            out_chars += 1;
            pending_dash = false;
            if out_chars >= 36 {
                break;
            }
        }
        out.push(c);
        out_chars += 1;
    }
    out
}

/// A fresh note file name for this content at this moment:
/// `YYYY-MM-DD_HH-MM-SS_<slug>_<8 hex>.md`, or `_note_` when the
/// content gives no slug. The name is checked against the same
/// rule saving uses, so a generated name is always saveable.
pub fn generated_name(content: &str, moment: Moment) -> String {
    let civil = moment.local();
    let date_prefix = format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        civil.year, civil.month, civil.day, civil.hour, civil.minute, civil.second
    );
    let slug = slug(content);
    let hex = atomic::random_u32();
    let candidate = if slug.is_empty() {
        format!("{date_prefix}_note_{hex:08x}.md")
    } else {
        format!("{date_prefix}_{slug}_{hex:08x}.md")
    };
    if is_safe_bare_md_name(&candidate) {
        candidate
    } else {
        format!("{date_prefix}_note_{hex:08x}.md")
    }
}

/// The date and time in a generated name's prefix,
/// `YYYY-MM-DD_HH-MM-SS`, as (year, month, day, hour, minute,
/// second). Ranges are checked the way 1.1.0 checked them; whether
/// the date exists is for the caller.
pub fn parse_name_timestamp(file_name: &str) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let prefix = file_name.get(..19)?;
    let (date_part, time_part) = prefix.split_once('_')?;
    let mut date = date_part.split('-');
    let year: i32 = date.next()?.parse().ok()?;
    let month: u32 = date.next()?.parse().ok()?;
    let day: u32 = date.next()?.parse().ok()?;
    if date.next().is_some() {
        return None;
    }
    let mut time = time_part.split('-');
    let hour: u32 = time.next()?.parse().ok()?;
    let minute: u32 = time.next()?.parse().ok()?;
    let second: u32 = time.next()?.parse().ok()?;
    if time.next().is_some() {
        return None;
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some((year, month, day, hour, minute, second))
}

/// The moment a generated name's prefix names, read as local time.
/// A name prefix is a note's stable creation time: saving replaces
/// the file, but the name keeps the date.
pub fn created_moment_from_name(file_name: &str) -> Option<Moment> {
    let (year, month, day, hour, minute, second) = parse_name_timestamp(file_name)?;
    Moment::from_local(Civil {
        year,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second.min(59) as u8,
        tick: 0,
        offset: 0,
    })
}

/// A safe bare `.md` name built from an unsafe one, for repairing
/// a name placed by hand: characters a path cannot hold become
/// `-`, dots and spaces at the ends are trimmed, a reserved device
/// name is prefixed, and the result fits the cap.
pub fn sanitize_bare_md_name(name: &str) -> String {
    let stem = md_stem(name);
    // Only the first stretch can survive the 200-byte cap, so a
    // crafted megabyte stem (a backup header name) is not
    // cleaned whole. Leading dots/spaces are skipped as the
    // trim would, and the collected stretch is trimmed again
    // below, so trailing dots past the cap cannot change it.
    let mut cleaned = String::new();
    for c in stem.chars() {
        let c = if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || c.is_control()
            || is_spoofing_char(c)
        {
            '-'
        } else {
            c
        };
        if cleaned.is_empty() && (c == '.' || c == ' ') {
            continue;
        }
        cleaned.push(c);
        if cleaned.len() >= 320 {
            break;
        }
    }
    let mut cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    if cleaned.is_empty() {
        cleaned = "note".to_string();
    }
    if is_reserved_device_name(cleaned.split('.').next().unwrap_or("")) {
        cleaned = format!("note-{cleaned}");
    }
    let candidate = format!("{}.md", stem_fitting(&cleaned, ".md"));
    if is_safe_bare_md_name(&candidate) {
        candidate
    } else {
        "note.md".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_name_never_contains_double_dots() {
        // "Wait... what" would otherwise produce a file name containing
        // "..", which the name validator rejects — the note would be
        // listed but every save refused.
        let name = generated_name("Wait... what?!", Moment::now());
        assert!(!name.contains(".."), "name must not contain '..': {name}");
        assert!(
            is_safe_bare_md_name(&name),
            "generated name must be valid: {name}"
        );
    }

    #[test]
    fn dotted_names_are_accepted_and_savable() {
        // A ".." INSIDE a name is a single path component, not a
        // traversal — it must be accepted so notes that already carry one
        // stay editable.
        assert!(is_safe_bare_md_name("2026-01-01_00-00-00_a..b_abcd1234.md"));
        assert!(!is_safe_bare_md_name("../evil.md"));
        assert!(!is_safe_bare_md_name("..md"));
        assert!(!is_safe_bare_md_name("a/b.md"));
        assert!(!is_safe_bare_md_name("a\\b.md"));
    }

    #[test]
    fn created_at_from_name_parses_the_timestamp_prefix() {
        assert_eq!(
            parse_name_timestamp("2026-11-12_09-05-03_hello_ab12cd34.md"),
            Some((2026, 11, 12, 9, 5, 3))
        );
        assert_eq!(parse_name_timestamp("no-timestamp-here.md"), None);
        assert_eq!(
            parse_name_timestamp("2026-13-45_99-99-99_bad_ab12cd34.md"),
            None
        );
        assert_eq!(
            parse_name_timestamp("2026-11-12_09-05-03.md"),
            Some((2026, 11, 12, 9, 5, 3))
        );
    }

    #[test]
    fn slug_turns_dots_into_word_separators() {
        assert_eq!(slug("Wait... what"), "Wait-what");
        assert_eq!(slug(" release"), "release");
        assert_eq!(slug(" \n spaced out "), "spaced-out");
        assert_eq!(slug(""), "");
        // The forbidden path characters are REPLACED by a space (not
        // removed), so the words stay separate.
        assert_eq!(slug("a/b:c*d?e"), "a-b-c-d-e");
        assert!(!slug("Wait... what").contains('.'));
    }

    #[test]
    fn slug_drops_control_characters() {
        // A control character is not whitespace, so it must be replaced
        // explicitly — is_safe_bare_md_name() rejects control characters,
        // and a name carrying one could never be saved.
        assert_eq!(slug("hello\u{7}world"), "hello-world");
        assert_eq!(slug("a\u{0}b"), "a-b");
        let name = generated_name("hello\u{7}world", Moment::now());
        assert!(
            is_safe_bare_md_name(&name),
            "generated name must be valid: {name:?}"
        );
        assert!(!name.chars().any(|c| c.is_control()));
    }

    #[test]
    fn every_generated_name_is_saveable() {
        let hostile = [
            "Wait... what",
            "\u{7}\u{1}\u{1f}",
            "a/b\\c:d*e?f\"g<h>i|j",
            " ",
            "",
            "\u{2028}line separator",
            "CON",
            "NUL.md",
        ];
        for content in hostile {
            let name = generated_name(content, Moment::now());
            assert!(
                is_safe_bare_md_name(&name),
                "content {content:?} produced an unsaveable name {name:?}"
            );
        }
    }

    #[test]
    fn reserved_device_name_with_extension_rejected() {
        // Windows reserves CON, PRN, AUX, NUL, COM1-9, LPT1-9 with
        // or without an extension — "CON.foo.md" is reserved like "CON.md".
        assert!(!is_safe_bare_md_name("CON.foo.md"));
        assert!(!is_safe_bare_md_name("con.md"));
        assert!(!is_safe_bare_md_name("NUL.txt.md"));
        assert!(is_safe_bare_md_name("concert.md"));
        // A space before the dot does not save it: Windows trims
        // trailing spaces off each component, so `CON .foo.md` is
        // still the console device.
        assert!(!is_safe_bare_md_name("CON .foo.md"));
        assert!(!is_safe_bare_md_name("con .md"));
        assert!(validate_folder_name("CON .foo").is_some());
        assert_eq!(clean_folder_name("CON .foo"), None);
    }

    #[test]
    fn folder_validation_says_why_in_plain_words() {
        assert_eq!(validate_folder_name("Work"), None);
        assert_eq!(validate_folder_name(" Work "), None);
        assert_eq!(
            validate_folder_name("").as_deref(),
            Some("Enter a folder name.")
        );
        assert_eq!(
            validate_folder_name("a\u{7}b").as_deref(),
            Some("Folder names cannot contain invisible characters.")
        );
        assert!(validate_folder_name("a/b").is_some());
        assert!(validate_folder_name("Root").is_some());
        assert!(validate_folder_name("CON").is_some());
        // The cleaning rule for names from disk agrees on what a
        // usable folder name looks like once cleaned.
        assert_eq!(clean_folder_name(" Work ").as_deref(), Some("Work"));
        assert_eq!(clean_folder_name("CON"), None);
    }

    #[test]
    fn console_device_names_and_wide_folder_names_are_refused() {
        assert!(!is_safe_bare_md_name("CONIN$.md"));
        assert!(!is_safe_bare_md_name("conout$.md"));
        assert!(validate_folder_name("CONIN$").is_some());
        // 86 three-byte characters pass the character cap and
        // still cannot be one path component.
        let wide = "あ".repeat(86);
        assert!(validate_folder_name(&wide).is_some());
        assert_eq!(clean_folder_name(&wide), None);
        assert!(validate_folder_name(&"あ".repeat(85)).is_none());
    }

    #[test]
    fn identity_ignores_case_and_normalisation() {
        assert_eq!(name_identity("Café.md"), name_identity("cafe\u{301}.MD"));
        assert_eq!(name_identity("NOTE.md"), "note.md");
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn ntfs_folded_names_share_an_identity() {
        assert_eq!(name_identity("ΟΣ.md"), name_identity("οσ.md"));
        assert_eq!(name_identity("ΟΣ.md"), name_identity("ος.md"));
        assert_eq!(name_identity("ſ.md"), name_identity("s.md"));
    }
}

#[cfg(test)]
mod hostile_name_tests {
    use super::*;

    #[test]
    fn traversal_and_reserved_names_never_survive_sanitising() {
        for raw in [
            "../../evil.md",
            "..\\..\\evil.md",
            "CON.md",
            "aux.txt.md",
            "nul .md",
            "com1.md",
            "...md",
            "a/b/c.md",
            "\u{202e}evil.md",
        ] {
            let name = sanitize_bare_md_name(raw);
            assert!(is_safe_bare_md_name(&name), "{raw:?} -> {name:?}");
            assert!(!name.contains('/') && !name.contains('\\'));
        }
        assert!(!clean_folder_name("../../etc").unwrap().contains('/'));
        assert_eq!(clean_folder_name(".."), None);
        assert_eq!(clean_folder_name("CON"), None);
    }

    #[test]
    fn slug_and_sanitise_stop_at_the_cap() {
        let made = slug(&"word ".repeat(100_000));
        assert_eq!(made.chars().count(), 36);
        assert_eq!(slug("..."), "");
        let name = sanitize_bare_md_name(&format!("{}.md", "a".repeat(100_000)));
        assert!(is_safe_bare_md_name(&name));
        let name = sanitize_bare_md_name(&format!("{}.md", ".".repeat(100_000)));
        assert_eq!(name, "note.md");
    }

    #[test]
    fn dotless_i_and_invisible_controls_are_handled() {
        assert_eq!(name_identity("I.md"), name_identity("\u{0131}.md"));
        for c in ['\u{061c}', '\u{2060}'] {
            assert!(!is_safe_bare_md_name(&format!("a{c}b.md")));
            assert!(validate_folder_name(&format!("a{c}b")).is_some());
            assert_eq!(clean_folder_name(&format!("a{c}b")), None);
        }
    }
}
