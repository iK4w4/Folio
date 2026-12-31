//! All Notes.txt: writing, reading and checking it, and the guard
//! that refuses a rewrite from a scan that cannot be trusted. The
//! format is 1.1.0's byte for byte: a four-line header, then per
//! note two 80-`=` dividers around a `FILE:` line and a `LINES:`
//! count, the body framed by blank lines, and an integrity trailer
//! hashing the entries section.

use std::time::Instant;

use crate::model::fnv::fnv1a_hex;
use crate::model::names::MAX_CONTENT_BYTES;
use crate::model::notes::Note;

/// One entry read back from a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    /// The `FILE:` header line, as written.
    pub header: String,
    pub file_name: String,
    /// The folder label, with `Root` (any case) read as no folder.
    pub folder: String,
    pub created_at: String,
    pub modified_at: String,
    /// The note body, with exactly the writer's framing removed.
    pub content: String,
}

/// Whether a backup's integrity trailer verifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Integrity {
    /// No trailer: an older backup, and its header count (when
    /// it declares one) agrees with the entries present.
    NoTrailer,
    /// The trailer hash and the entry count both check out.
    Valid,
    /// A trailer is present but does not verify, or the header
    /// count disagrees with the entries present: the file was
    /// truncated or tampered with either way.
    Invalid,
}

/// The notes a backup write includes: readable notes within the
/// size cap. A note that could not be read is never written as an
/// empty body.
pub fn writable(notes: &[Note]) -> Vec<&Note> {
    notes
        .iter()
        .filter(|note| note.load_error.is_none() && note.content.len() <= MAX_CONTENT_BYTES)
        .collect()
}

/// The notes a backup write leaves out (unreadable, duplicate,
/// invalid name, over the cap), so the caller can report them
/// instead of the backup silently omitting them.
pub fn skipped(notes: &[Note]) -> Vec<&Note> {
    notes
        .iter()
        .filter(|note| note.load_error.is_some() || note.content.len() > MAX_CONTENT_BYTES)
        .collect()
}

/// Render the whole backup file for these notes, exported at the
/// given stamp. Notes are written in the order given; load-error
/// and oversize notes are left out of the file and the count.
pub fn render(notes: &[Note], exported_at: &str) -> String {
    use std::fmt::Write as _;
    let writable = writable(notes);
    let divider = "=".repeat(80);
    // Reserve the whole file up front: growing by doubling copies
    // the accumulated backup again and again on a large library.
    // Header first, entries after, in the one buffer: the trailer
    // hashes the entries slice where it lies.
    let capacity: usize = writable
        .iter()
        .map(|note| note.content.len() + note.file_name.len() + 256)
        .sum::<usize>()
        + 320;
    let mut out = String::with_capacity(capacity);
    out.push_str("# FOLIO BACKUP - ATOMIC ALL NOTES\n");
    out.push_str(&format!("# Total Notes: {}\n", writable.len()));
    out.push_str(&format!("# Exported At: {exported_at}\n"));
    out.push_str("# Format: Plain Markdown with dividers\n\n");
    let entries_start = out.len();
    for note in &writable {
        let folder_label = if note.folder.is_empty() {
            "Root"
        } else {
            &note.folder
        };
        // The body section is framed with a LINES: count: the
        // parser reads exactly that many lines and never scans
        // inside, so a divider triplet in a note's own text cannot
        // split it into phantom entries.
        let body_lines = note.content.matches('\n').count() + 3;
        out.push_str(&divider);
        out.push('\n');
        // Written straight into the buffer: a format! temporary
        // per note is an allocation the scan-sized library pays
        // thousands of times.
        let _ = writeln!(
            out,
            "FILE: {} | FOLDER: {} | CREATED: {} | MODIFIED: {}",
            note.file_name, folder_label, note.created_at, note.modified_at
        );
        let _ = writeln!(out, "LINES: {body_lines}");
        out.push_str(&divider);
        out.push('\n');
        out.push('\n');
        out.push_str(&note.content);
        out.push_str("\n\n");
    }
    let trailer = format!(
        "# Entries-FNV1a: {}\n",
        fnv1a_hex(&out.as_bytes()[entries_start..])
    );
    out.push_str(&trailer);
    out
}

/// The `# Total Notes:` count a backup header declares, if present.
pub fn total_notes(text: &str) -> Option<usize> {
    for line in text.lines().take(6) {
        if let Some(rest) = line.strip_prefix("# Total Notes:") {
            return rest.trim().parse::<usize>().ok();
        }
    }
    None
}

/// The note count a backup on disk can be trusted to hold, for
/// seeding the guard's floor. The header count alone is never
/// trusted: a valid trailer authenticates the parsed entry
/// count, and without one the larger of header and parsed
/// counts wins, so editing the header to 0 cannot disable the
/// floor and a truncated entries section cannot lower it.
/// `None` when the text holds no count and no entries at all.
pub fn authenticated_count(text: &str) -> Option<usize> {
    let parsed = entry_count(text);
    match integrity(text) {
        Integrity::Valid => Some(parsed),
        Integrity::NoTrailer | Integrity::Invalid => {
            let count = total_notes(text).unwrap_or(0).max(parsed);
            // No header and no entries: nothing trustworthy.
            if count == 0 && total_notes(text).is_none() {
                None
            } else {
                Some(count)
            }
        }
    }
}

/// Byte offset where the entries section starts: right after the
/// `# Format:` header line and its blank line. The blank line may
/// be CRLF when an outside editor re-saved the file; it is skipped
/// as one blank line.
pub fn section_start(text: &str) -> Option<usize> {
    let format_at = text.find("# Format:")?;
    let line_end = text[format_at..].find('\n').map(|i| format_at + i + 1)?;
    let rest = &text[line_end..];
    if rest.starts_with("\r\n") {
        Some(line_end + 2)
    } else if rest.starts_with('\n') {
        Some(line_end + 1)
    } else {
        Some(line_end)
    }
}

fn trailer(text: &str) -> Option<(usize, String)> {
    let trimmed = text.trim_end_matches(['\n', '\r']);
    let line_start = trimmed.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &trimmed[line_start..];
    let hex = line.strip_prefix("# Entries-FNV1a:")?.trim();
    if hex.len() == 16 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some((line_start, hex.to_lowercase()))
    } else {
        None
    }
}

/// The entries hash a backup's trailer declares, when it has one.
pub fn trailer_hash(text: &str) -> Option<String> {
    trailer(text).map(|(_, hash)| hash)
}

/// Whether the trailer hash matches the entries section, without
/// parsing the entries: the cheap soundness check for deciding
/// whether this generation may rotate over the previous one, and
/// whether a fresh render already holds exactly these entries.
/// A legacy backup with no trailer does not verify here, however
/// readable it is — it simply never rotates, and the first
/// rewrite replaces it with a trailered main.
pub fn trailer_verifies(text: &str) -> bool {
    let Some((trailer_start, expected)) = trailer(text) else {
        return false;
    };
    let Some(start) = section_start(text) else {
        return false;
    };
    start <= trailer_start && fnv1a_hex(&text.as_bytes()[start..trailer_start]) == expected
}

/// Verify a backup's integrity trailer: the hash over the entries
/// section, plus the parsed entry count against the header count.
/// A backup without a trailer is a legit older backup only while
/// its header count agrees with the entries present: a truncated
/// newer backup loses its trailer first, and the count mismatch
/// is the signal that entries went with it. Without a header
/// count there is nothing to judge by, so it stays `NoTrailer`.
pub fn integrity(text: &str) -> Integrity {
    let Some((trailer_start, expected)) = trailer(text) else {
        // A framed body running past EOF is truncation even when
        // the header count matches the entries present.
        if raw_entries(text).1 {
            return Integrity::Invalid;
        }
        return match total_notes(text) {
            Some(total) if entry_count(text) != total => Integrity::Invalid,
            _ => Integrity::NoTrailer,
        };
    };
    let Some(start) = section_start(text) else {
        return Integrity::Invalid;
    };
    if start > trailer_start {
        return Integrity::Invalid;
    }
    let section = &text[start..trailer_start];
    if fnv1a_hex(section.as_bytes()) != expected {
        return Integrity::Invalid;
    }
    if raw_entries(section).1 {
        return Integrity::Invalid;
    }
    if let Some(total) = total_notes(text)
        && entry_count(section) != total
    {
        return Integrity::Invalid;
    }
    Integrity::Valid
}

/// Remove exactly the framing the writer puts around a body: one
/// leading newline and two trailing newlines, counted, not
/// trimmed, so blank lines belonging to the note survive.
pub fn strip_framing(section: &str) -> &str {
    let mut out = section;
    if let Some(rest) = out.strip_prefix("\r\n") {
        out = rest;
    } else if let Some(rest) = out.strip_prefix('\n') {
        out = rest;
    }
    // The trailing framing goes as one unit, never as two mixed
    // endings: a body that itself ends in a lone carriage return
    // sits before the writer's "\n\n" as "\r\n\n", and stripping
    // "\n" then "\r\n" would eat the body's own return.
    if let Some(rest) = out.strip_suffix("\r\n\r\n") {
        out = rest;
    } else if let Some(rest) = out.strip_suffix("\n\n") {
        out = rest;
    } else if let Some(rest) = out.strip_suffix("\r\n") {
        out = rest;
    } else if let Some(rest) = out.strip_suffix('\n') {
        out = rest;
    }
    out
}

/// The value of a `KEY: value` part of a `FILE:` header line,
/// matched without regard to case.
fn header_value(parts: &[&str], key: &str) -> String {
    parts
        .iter()
        .find(|part| {
            part.trim_start()
                .get(..key.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(key))
        })
        .map(|part| {
            part.split_once(':')
                .map(|(_, value)| value.trim().to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

/// Split a `FILE: … | FOLDER: … | CREATED: … | MODIFIED: …`
/// header. A note name may itself contain `|`, so the fixed
/// markers are located from the right; the name is whatever sits
/// between `FILE:` and the folder marker.
fn parse_header(header: &str) -> (String, String, String, String) {
    let markers = [" | FOLDER:", " | CREATED:", " | MODIFIED:"];
    let mut bounds: Vec<usize> = Vec::new();
    let mut limit = header.len();
    for marker in markers.iter().rev() {
        match header[..limit].rfind(marker) {
            Some(at) => {
                bounds.push(at);
                limit = at;
            }
            None => {
                let parts: Vec<&str> = header.split('|').collect();
                return (
                    header_value(&parts, "file:"),
                    header_value(&parts, "folder:"),
                    header_value(&parts, "created:"),
                    header_value(&parts, "modified:"),
                );
            }
        }
    }
    bounds.reverse();
    let value = |from: usize, to: usize| header[from..to].trim().to_string();
    let file = header[..bounds[0]]
        .trim_start()
        .strip_prefix("FILE:")
        .or_else(|| header[..bounds[0]].trim_start().get(5..))
        .unwrap_or("")
        .trim()
        .to_string();
    (
        file,
        value(bounds[0] + markers[0].len(), bounds[1]),
        value(bounds[1] + markers[1].len(), bounds[2]),
        value(bounds[2] + markers[2].len(), header.len()),
    )
}

/// How many entries a backup holds, without cloning every
/// body: the integrity and count checks run on files that may
/// hold the whole library, and only a restore needs the text.
pub fn entry_count(text: &str) -> usize {
    raw_entries(text).0.len()
}

/// Read a backup into entries. A framed entry is divider, `FILE:`,
/// `LINES: n`, divider, then exactly n body lines read by count. A
/// legacy entry has no count line and its body runs to the next
/// entry. A divider is a line of at least 40 `=` characters.
pub fn parse(text: &str) -> Vec<BackupEntry> {
    raw_entries(text)
        .0
        .into_iter()
        .map(|(header, body_start, body_end)| {
            let (file_name, folder, created_at, modified_at) = parse_header(header);
            BackupEntry {
                header: header.to_string(),
                file_name,
                folder: if folder.eq_ignore_ascii_case("root") {
                    String::new()
                } else {
                    folder
                },
                created_at,
                modified_at,
                content: strip_framing(&text[body_start..body_end]).to_string(),
            }
        })
        .collect()
}

/// The entry frames of a backup: (header line, body start, body
/// end) per entry, borrowing the text, plus whether a framed
/// body ran past EOF (truncation; the entry is still returned
/// for last-resort restore, but integrity reports it).
fn raw_entries(text: &str) -> (Vec<(&str, usize, usize)>, bool) {
    // (line text without terminator, byte start, byte end with \n)
    let mut lines: Vec<(&str, usize, usize)> = Vec::new();
    let mut cursor = 0usize;
    for line in text.split_inclusive('\n') {
        let start = cursor;
        let end = cursor + line.len();
        lines.push((line.trim_end_matches(['\r', '\n']), start, end));
        cursor = end;
    }
    let is_divider = |line: &str| line.len() >= 40 && line.bytes().all(|b| b == b'=');
    let is_header = |line: &str| {
        line.trim_start()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"))
    };
    let lines_count = |line: &str| -> Option<usize> {
        let rest = line.trim_start().strip_prefix("LINES:")?.trim();
        // Digits only: a leading '+' is outside the grammar.
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        rest.parse::<usize>().ok()
    };

    // (header, body start, body end); a legacy entry's end is
    // patched when the next entry starts.
    let mut raw: Vec<(&str, usize, usize)> = Vec::new();
    let mut framing_failed = false;
    let mut pending_legacy: Option<usize> = None;
    let mut i = 0usize;
    while i < lines.len() {
        let (line, start, _) = lines[i];
        let header = lines.get(i + 1).map(|&(t, _, _)| t);
        if is_divider(line) && header.is_some_and(is_header) {
            if let (Some(n), Some(true)) = (
                lines.get(i + 2).and_then(|&(t, _, _)| lines_count(t)),
                lines.get(i + 3).map(|&(t, _, _)| is_divider(t)),
            ) {
                if let Some(at) = pending_legacy.take() {
                    raw[at].2 = start;
                }
                let body_start = lines[i + 3].2;
                let body_end = if n == 0 {
                    body_start
                } else if let Some(last) = (i + 4).checked_add(n).filter(|&end| end <= lines.len())
                {
                    lines[last - 1].2
                } else {
                    framing_failed = true;
                    text.len()
                };
                raw.push((header.unwrap_or(""), body_start, body_end));
                i = (i + 4).saturating_add(n);
                continue;
            }
            if lines.get(i + 2).is_some_and(|&(t, _, _)| is_divider(t)) {
                if let Some(at) = pending_legacy.take() {
                    raw[at].2 = start;
                }
                let body_start = lines[i + 2].2;
                raw.push((header.unwrap_or(""), body_start, text.len()));
                pending_legacy = Some(raw.len() - 1);
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    (raw, framing_failed)
}

// ---------------------------------------------------------------------
// The guard. A rewrite is refused when the scan cannot be trusted:
// a note failed to read, or the scan holds fewer notes than the
// last backup minus the deletions the user made since. A stable
// smaller count across three refusals is accepted as the new
// baseline, so a lost tally cannot freeze the backup forever.
// ---------------------------------------------------------------------

/// A refused rewrite: the message to report and, when this refusal
/// starts a streak, the line to log. Repeats stay silent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub message: String,
    pub log: Option<String>,
}

/// The backup state the store drives: what changed, what was
/// deleted, and the guard's memory of the last good count.
#[derive(Debug, Default)]
pub struct Guard {
    generation: u64,
    flushed_generation: u64,
    last_change: Option<Instant>,
    last_written_count: Option<usize>,
    deletions_since_write: usize,
    refusal_streak_count: Option<usize>,
    refusal_streak: u32,
    load_error_refusal_logged: bool,
    /// The backup a restore tally was taken from, and how much of
    /// it is in the deletion tally, so restoring the same backup
    /// twice before a rewrite cannot tally the same entries twice.
    restore_tally: Option<(String, usize)>,
}

impl Guard {
    pub fn new() -> Guard {
        Guard::default()
    }

    /// Something changed; the backup is owed a rewrite.
    pub fn mark_changed(&mut self) {
        self.generation += 1;
        self.last_change = Some(Instant::now());
    }

    /// Notes legitimately left the library; the next scan may
    /// shrink by that many without being refused.
    pub fn mark_changed_with_deletions(&mut self, deleted: usize) {
        self.mark_changed();
        self.deletions_since_write = self.deletions_since_write.saturating_add(deleted);
    }

    /// Is a rewrite owed, and has it settled for two seconds?
    pub fn due(&self) -> bool {
        self.generation != self.flushed_generation
            && self
                .last_change
                .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(2))
    }

    pub fn is_dirty(&self) -> bool {
        self.generation != self.flushed_generation
    }

    /// The generation a flush is about to rewrite.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Mark that generation flushed; a newer change stays owed.
    pub fn mark_flushed(&mut self, generation: u64) {
        if self.flushed_generation < generation {
            self.flushed_generation = generation;
        }
    }

    /// The deletion tally as a flush's scan starts. The write
    /// subtracts only this snapshot, so a deletion landing
    /// mid-flush stays tallied for the next floor.
    pub fn tally_snapshot(&self) -> usize {
        self.deletions_since_write
    }

    pub fn deletions_since_write(&self) -> usize {
        self.deletions_since_write
    }

    /// Tally the entries of one backup that did not land on a
    /// restore, keyed by that backup's signature. Restoring the
    /// same backup again adjusts the tally to the new count
    /// instead of adding it a second time; a landed rewrite
    /// clears the key, because the backup it wrote no longer
    /// holds those entries.
    pub fn tally_restore(&mut self, signature: &str, not_landed: usize) {
        self.mark_changed();
        match &self.restore_tally {
            Some((seen, tallied)) if seen == signature => {
                if not_landed >= *tallied {
                    self.deletions_since_write = self
                        .deletions_since_write
                        .saturating_add(not_landed - tallied);
                } else {
                    self.deletions_since_write = self
                        .deletions_since_write
                        .saturating_sub(tallied - not_landed);
                }
            }
            _ => {
                self.deletions_since_write = self.deletions_since_write.saturating_add(not_landed);
            }
        }
        self.restore_tally = Some((signature.to_string(), not_landed));
    }

    /// The fewest notes the next scan may hold, when a baseline
    /// exists.
    pub fn count_floor(&self) -> Option<usize> {
        self.last_written_count
            .map(|count| count.saturating_sub(self.deletions_since_write))
    }

    /// Re-seed the baseline from the backup on disk: its header
    /// count, or `None` when there is no backup file to protect.
    pub fn set_baseline(&mut self, count: Option<usize>) {
        self.last_written_count = count;
    }

    pub fn baseline(&self) -> Option<usize> {
        self.last_written_count
    }

    /// Judge a scan before a rewrite. On success, the writable
    /// count, an optional log line, and whether the guard healed
    /// (accepted a stable smaller scan): a healed rewrite must
    /// keep an extra generation and must not refresh the
    /// Documents mirror. On refusal, the backup must be left
    /// exactly as it is. Healing never accepts an empty scan
    /// over a non-empty floor: a gutted library stays refused
    /// until a person restores or deletes through the app, so
    /// the last good backup is never replaced by nothing.
    pub fn check(&mut self, notes: &[Note]) -> Result<(usize, Option<String>, bool), Refusal> {
        // Only an unreadable note makes the scan untrustworthy.
        // A duplicate or oversize note is already left out of the
        // backup; refusing for it froze the backup forever.
        if notes
            .iter()
            .any(|note| note.load_error.as_deref() == Some("unreadable"))
        {
            // A load-error refusal breaks any count streak: healing
            // must never carry across a scan that could not be read.
            self.refusal_streak_count = None;
            self.refusal_streak = 0;
            let log = if self.load_error_refusal_logged {
                None
            } else {
                self.load_error_refusal_logged = true;
                Some(
                    "backup rewrite refused: the note scan is degraded (a note could not be read)"
                        .to_string(),
                )
            };
            return Err(Refusal {
                message:
                    "Backup rewrite refused: a note could not be read, so the scan is incomplete."
                        .to_string(),
                log,
            });
        }
        let count = writable(notes).len();
        if let Some(floor) = self.count_floor()
            && count < floor
        {
            if self.refusal_streak_count == Some(count) {
                self.refusal_streak = self.refusal_streak.saturating_add(1);
            } else {
                self.refusal_streak_count = Some(count);
                self.refusal_streak = 1;
            }
            if self.refusal_streak >= 3 && count > 0 {
                return Ok((
                    count,
                    Some(format!(
                        "backup rewrite: the scan has held at {count} notes across repeated attempts ({floor} expected after known deletions); accepting it as the new baseline"
                    )),
                    true,
                ));
            }
            let log = (self.refusal_streak == 1).then(|| {
                    format!(
                        "backup rewrite refused: scan found {count} notes, but {floor} were expected after known deletions"
                    )
                });
            return Err(Refusal {
                message: format!(
                    "Backup rewrite refused: the scan found {count} notes but {floor} were expected."
                ),
                log,
            });
        }
        // A scan that clears the floor breaks any refusal streak:
        // healing needs the smaller count to hold across refusals
        // with no healthy scan in between.
        self.refusal_streak_count = None;
        self.refusal_streak = 0;
        self.load_error_refusal_logged = false;
        Ok((count, None, false))
    }

    /// Record a landed rewrite of `count` notes: the new baseline,
    /// the tally dropped by the scan-start snapshot only, and any
    /// refusal streak ended.
    pub fn note_written(&mut self, count: usize, tally_at_scan: usize) {
        self.last_written_count = Some(count);
        self.deletions_since_write = self.deletions_since_write.saturating_sub(tally_at_scan);
        self.refusal_streak_count = None;
        self.refusal_streak = 0;
        self.load_error_refusal_logged = false;
        self.restore_tally = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::time::Moment;

    pub(crate) fn make_note(file_name: &str, folder: &str, content: &str) -> Note {
        Note {
            folder: folder.to_string(),
            file_name: file_name.to_string(),
            content: content.to_string(),
            created_at: "2026-11-16T09:30:00.000Z".to_string(),
            modified_at: "2026-11-16T10:12:00.000Z".to_string(),
            created: Moment(0),
            modified: Moment(0),
            pinned: false,
            size_bytes: content.len() as u64,
            content_hash: fnv1a_hex(content.as_bytes()),
            load_error: None,
            name_valid: true,
            needs_transcode: false,
            trashed_at: None,
        }
    }

    #[test]
    fn backup_framing_round_trips_exactly() {
        // The writer emits "\n{content}\n\n", so the reader must strip
        // exactly one leading and two trailing newlines — otherwise every
        // restore appends a stray "\n" to the note and the text grows on
        // every cycle.
        for content in [
            "hello",
            "hello\n",
            "hello\n\n",
            "\nleading",
            "trailing\n",
            "ends in a return\r",
            "ends in two returns\r\r",
            "crlf line\r\nsecond\r\n",
            "",
        ] {
            let section = format!("\n{content}\n\n");
            assert_eq!(
                strip_framing(&section),
                content,
                "content {content:?} must survive the round trip"
            );
        }
    }

    #[test]
    fn backup_bare_cr_body_round_trips_exactly() {
        // LINES: counts LF-delimited records and the parser
        // splits only on '\n' (split_inclusive), so bare carriage
        // returns inside a body neither truncate it nor split
        // it into phantom entries.
        let notes = vec![
            make_note("cr.md", "", "one\rtwo\rthree"),
            make_note("cr-end.md", "", "ends in a return\r"),
            make_note("mixed.md", "Work", "a\rb\nc\rd\r\ne"),
            make_note("after.md", "", "plain body"),
        ];
        let rendered = render(&notes, "2026-11-16T10:12:00.000Z");
        let entries = parse(&rendered);
        assert_eq!(entries.len(), notes.len(), "{entries:?}");
        for (entry, note) in entries.iter().zip(&notes) {
            assert_eq!(entry.file_name, note.file_name);
            assert_eq!(entry.content, note.content, "{}", note.file_name);
        }
    }

    #[test]
    fn backup_entries_ignore_divider_line_inside_body() {
        // A note body containing a FULL divider line (a Markdown setext
        // H1 underline is exactly that) must not split the backup — only a
        // divider followed by a FILE: header and another divider starts a
        // new entry.
        let divider = "=".repeat(80);
        let backup = format!(
            "# header\n{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nMy heading\n{divider}\nmore body\n\n{divider}\nFILE: b.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nsecond body\n\n"
        );
        let entries = parse(&backup);
        assert_eq!(entries.len(), 2, "only the two real entries: {entries:?}");
        assert!(entries[0].header.contains("FILE: a.md"));
        assert!(
            entries[0].content.contains("My heading"),
            "{:?}",
            entries[0].content
        );
        assert!(
            entries[0].content.contains(&divider),
            "{:?}",
            entries[0].content
        );
        assert!(
            entries[0].content.contains("more body"),
            "{:?}",
            entries[0].content
        );
        assert!(entries[1].header.contains("FILE: b.md"));
        assert_eq!(entries[1].content, "second body");
    }

    #[test]
    fn backup_section_start_skips_crlf_blank_line() {
        let lf =
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Format: Plain Markdown with dividers\n\nSECTION";
        assert_eq!(&lf[section_start(lf).unwrap()..], "SECTION");
        let crlf = "# FOLIO BACKUP - ATOMIC ALL NOTES\r\n# Format: Plain Markdown with dividers\r\n\r\nSECTION";
        assert_eq!(&crlf[section_start(crlf).unwrap()..], "SECTION");
        let bare = "# Format: x\nSECTION";
        assert_eq!(&bare[section_start(bare).unwrap()..], "SECTION");
    }

    #[test]
    fn backup_lines_count_rejects_a_leading_plus() {
        let divider = "=".repeat(80);
        let framed = format!(
            "{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 3\n{divider}\n\nbody\n\n"
        );
        let entries = parse(&framed);
        assert_eq!(entries.len(), 1, "a plain LINES: count frames the entry");
        assert_eq!(entries[0].content, "body");
        // "LINES: +3" is outside the digits-only grammar: the entry
        // must not frame (and the LINES line is not a divider, so it
        // cannot parse as a legacy entry either).
        let plus = framed.replace("LINES: 3", "LINES: +3");
        assert!(
            parse(&plus).is_empty(),
            "a leading '+' must not frame the entry"
        );
    }

    #[test]
    fn backup_huge_lines_count_neither_panics_nor_frames_past_the_file() {
        let divider = "=".repeat(80);
        let framed = format!(
            "{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 3\n{divider}\n\nbody\n\n"
        );
        // Past usize: outside the count grammar, so the entry does
        // not frame at all (and the parse must not overflow trying).
        let past_usize = framed.replace("LINES: 3", "LINES: 99999999999999999999999999999");
        assert!(parse(&past_usize).is_empty());
        // The largest count there is: the body runs to the end of
        // the file, counted with checked arithmetic, never wrapping
        // back into the middle of it.
        let huge = framed.replace("LINES: 3", &format!("LINES: {}", usize::MAX));
        let entries = parse(&huge);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "body");
    }

    // The eight frontend backup tests (lib/backup.test.ts), ported
    // by name: "backup framing (LINES:) <name>" became
    // backup_framing_lines_<name>.

    #[test]
    fn backup_framing_lines_round_trips_plain_notes_byte_for_byte() {
        let notes = [
            make_note("a.md", "", "# A\n\nhello"),
            make_note("b.md", "Work", "plain"),
        ];
        let parsed = parse(&render(&notes, "2026-11-16T10:12:00.000Z"));
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].file_name, "a.md");
        assert_eq!(parsed[0].folder, "");
        assert_eq!(parsed[0].content, "# A\n\nhello");
        assert_eq!(parsed[1].file_name, "b.md");
        assert_eq!(parsed[1].folder, "Work");
        assert_eq!(parsed[1].content, "plain");
    }

    #[test]
    fn backup_framing_lines_a_fake_divider_triplet_inside_a_body_stays_body_text() {
        let divider = "=".repeat(80);
        let body = format!(
            "before\n\n{divider}\nFILE: phantom.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nafter"
        );
        let parsed = parse(&render(
            &[make_note("real.md", "", &body)],
            "2026-11-16T10:12:00.000Z",
        ));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].file_name, "real.md");
        assert_eq!(parsed[0].content, body);
    }

    #[test]
    fn backup_framing_lines_preserves_leading_and_trailing_blank_lines_of_a_note() {
        let parsed = parse(&render(
            &[make_note("blank.md", "", "\n\ntext\n\n")],
            "2026-11-16T10:12:00.000Z",
        ));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].content, "\n\ntext\n\n");
    }

    #[test]
    fn backup_framing_lines_appends_the_fnv_1a_integrity_trailer_over_the_entries_section() {
        let notes = [
            make_note("a.md", "", "# A\n\nhello"),
            make_note("b.md", "Work", "plain"),
        ];
        let text = render(&notes, "2026-11-16T10:12:00.000Z");
        let trailer_line = text.lines().last().unwrap();
        let hex = trailer_line
            .strip_prefix("# Entries-FNV1a: ")
            .expect("the trailer ends the file");
        assert_eq!(hex.len(), 16);
        assert!(
            hex.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        // Independently recompute FNV-1a 64 over the entries section:
        // the bytes after the header's blank line, up to the trailer.
        let section_start = text.find("\n\n").unwrap() + 2;
        let section = &text[section_start..text.len() - trailer_line.len() - 1];
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in section.as_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        assert_eq!(hex, format!("{hash:016x}"));
        assert_eq!(integrity(&text), Integrity::Valid);
    }

    #[test]
    fn backup_framing_lines_excludes_load_error_notes_from_the_file_and_the_count() {
        let mut broken = make_note("broken.md", "", "");
        broken.load_error = Some("unreadable".to_string());
        let text = render(
            &[make_note("a.md", "", "hello"), broken],
            "2026-11-16T10:12:00.000Z",
        );
        assert!(text.contains("# Total Notes: 1"), "{text}");
        assert!(!text.contains("broken.md"));
        assert_eq!(parse(&text).len(), 1);
    }

    #[test]
    fn backup_framing_lines_treats_a_lowercase_root_folder_label_as_the_root_like_the_backend() {
        let divider = "=".repeat(80);
        let backup = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n{divider}\nFILE: old.md | FOLDER: root | CREATED: 2026-01-01T00:00:00.000Z | MODIFIED: 2026-01-01T00:00:00.000Z\nLINES: 3\n{divider}\n\nbody\n\n"
        );
        let parsed = parse(&backup);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].file_name, "old.md");
        assert_eq!(parsed[0].folder, "");
        assert_eq!(parsed[0].content, "body");
    }

    #[test]
    fn backup_framing_lines_still_parses_legacy_backups_without_lines() {
        let divider = "=".repeat(80);
        let legacy = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n{divider}\nFILE: old.md | FOLDER: Root | CREATED: 2026-01-01T00:00:00.000Z | MODIFIED: 2026-01-01T00:00:00.000Z\n{divider}\n\nlegacy body\n\n"
        );
        let parsed = parse(&legacy);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].file_name, "old.md");
        assert_eq!(parsed[0].content, "legacy body");
    }

    #[test]
    fn backup_framing_lines_strips_a_lone_trailing_newline_like_the_desktop_parser_does() {
        // The strip removes trailing newlines one at a time, up to
        // two; a legacy body ending in one lone newline loses it.
        let divider = "=".repeat(80);
        let legacy = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n{divider}\nFILE: old.md | FOLDER: Root | CREATED: 2026-01-01T00:00:00.000Z | MODIFIED: 2026-01-01T00:00:00.000Z\n{divider}\n\nlegacy body\n"
        );
        let parsed = parse(&legacy);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].file_name, "old.md");
        assert_eq!(parsed[0].content, "legacy body");
    }

    #[test]
    fn a_healthy_scan_breaks_the_refusal_streak() {
        let mut guard = Guard::new();
        guard.set_baseline(Some(2));
        let one = [make_note("a.md", "", "body")];
        let two = [make_note("a.md", "", "body"), make_note("b.md", "", "body")];
        assert!(guard.check(&one).is_err());
        assert!(guard.check(&one).is_err());
        // The full count is back: the streak must not carry over
        // it, or one more small scan would heal at once.
        assert!(guard.check(&two).is_ok());
        assert!(guard.check(&one).is_err());
        assert!(guard.check(&one).is_err());
        assert!(guard.check(&one).is_ok(), "the third in a row heals");
    }

    #[test]
    fn a_truncated_backup_without_a_trailer_is_invalid() {
        let notes = [
            make_note("a.md", "", "first body"),
            make_note("b.md", "", "second body"),
        ];
        let text = render(&notes, "2026-11-16T10:12:00.000Z");
        // Losing only the trailer leaves a complete older-style
        // backup: the header count still agrees.
        let trailer_at = text.rfind("# Entries-FNV1a:").unwrap();
        assert_eq!(integrity(&text[..trailer_at]), Integrity::NoTrailer);
        // Truncating into the entries loses the trailer and an
        // entry: the header still promises two notes, so this is
        // corruption, not a legacy backup.
        let second_at = text.find("FILE: b.md").unwrap();
        let truncated = &text[..second_at];
        assert_eq!(parse(truncated).len(), 1);
        assert_eq!(integrity(truncated), Integrity::Invalid);
        // A legacy backup whose header count agrees stays usable,
        // and one with no header count has nothing to judge by.
        let divider = "=".repeat(80);
        let legacy = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n{divider}\nFILE: old.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nlegacy body\n\n"
        );
        assert_eq!(integrity(&legacy), Integrity::NoTrailer);
        let headless = format!(
            "{divider}\nFILE: old.md | FOLDER: Root | CREATED: x | MODIFIED: y\n{divider}\n\nlegacy body\n\n"
        );
        assert_eq!(integrity(&headless), Integrity::NoTrailer);
        // More entries than the header promises is a mismatch too.
        let over = legacy.replacen("# Total Notes: 1", "# Total Notes: 0", 1);
        assert_eq!(integrity(&over), Integrity::Invalid);
    }

    #[test]
    fn restoring_the_same_backup_tallies_once() {
        let mut guard = Guard::new();
        guard.tally_restore("sig", 2);
        guard.tally_restore("sig", 2);
        assert_eq!(guard.deletions_since_write(), 2);
        // A retry that lands one adjusts down, not up.
        guard.tally_restore("sig", 1);
        assert_eq!(guard.deletions_since_write(), 1);
        // A different backup tallies on top.
        guard.tally_restore("other", 3);
        assert_eq!(guard.deletions_since_write(), 4);
        // A landed rewrite clears the key.
        guard.note_written(5, 4);
        guard.tally_restore("other", 3);
        assert_eq!(guard.deletions_since_write(), 3);
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn a_pipe_in_a_note_name_round_trips() {
        let divider = "=".repeat(80);
        let text = format!(
            "{divider}\nFILE: a|b.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 3\n{divider}\n\nbody\n\n"
        );
        let entries = parse(&text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name, "a|b.md");
        assert_eq!(entries[0].folder, "");
        assert_eq!(entries[0].created_at, "x");
    }
}

#[cfg(test)]
mod hostile_backup_tests {
    use super::*;

    #[test]
    fn count_lies_and_fake_headers_do_not_verify() {
        let divider = "=".repeat(80);
        // Header promises two, one entry present, no trailer.
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 2\n# Exported At: x\n# Format: Plain Markdown with dividers\n\n{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 3\n{divider}\n\nbody\n\n"
        );
        assert_eq!(integrity(&text), Integrity::Invalid);
        assert_eq!(entry_count(&text), 1);
        assert_eq!(authenticated_count(&text), Some(2));
        // A LINES count past the end of the file reads to the
        // end, never past it; an overflowing count is not a
        // framed entry at all.
        let text = format!(
            "{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 999999\n{divider}\n\nbody\n"
        );
        let entries = parse(&text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].content, "body");
        let text = format!(
            "{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 99999999999999999999999\n{divider}\n\nbody\n"
        );
        assert!(parse(&text).is_empty());
        // Truncated mid-entry: no panic, no phantom entry.
        assert!(parse(&format!("{divider}\nFILE: a.md")).is_empty());
        assert_eq!(integrity(""), Integrity::NoTrailer);
        assert_eq!(authenticated_count(""), None);
    }

    #[test]
    fn short_framed_body_is_invalid_even_when_header_count_matches() {
        let divider = "=".repeat(80);
        let text = format!(
            "# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n{divider}\nFILE: a.md | FOLDER: Root | CREATED: x | MODIFIED: y\nLINES: 20\n{divider}\n\nbody\n"
        );
        assert_eq!(integrity(&text), Integrity::Invalid);
        assert_eq!(parse(&text).len(), 1, "kept for last-resort restore");
        assert_eq!(authenticated_count(&text), Some(1));
    }
}
