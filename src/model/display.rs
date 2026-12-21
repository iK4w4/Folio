//! How a note shows in the list: title, preview, date.
//!
//! Ported from 1.1.0 `src/lib/utils.ts` (getNoteDisplay,
//! formatNoteDate): the title is the first non-empty line with
//! inline Markdown and line markers stripped, the preview is the
//! remaining stripped lines joined by spaces and cut to 120
//! characters.

use unicode_segmentation::UnicodeSegmentation;

use crate::model::markdown::strip_front_matter;
use crate::model::time::Moment;

/// Replace every non-overlapping match of a paired-marker pattern,
/// scanning the original text left to right like a regex replace.
fn replace_pairs(
    text: &str,
    mut find: impl FnMut(&str, usize) -> Option<(usize, usize, String)>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match find(text, i) {
            Some((start, end, replacement)) if start >= i => {
                out.push_str(&text[i..start]);
                out.push_str(&replacement);
                i = end;
            }
            _ => {
                out.push_str(&text[i..]);
                break;
            }
        }
    }
    out
}

/// `![alt](url)` -> alt, or `[text](url)` -> text.
fn replace_links(text: &str, image: bool) -> String {
    replace_pairs(text, |s, from| {
        let mut search = from;
        loop {
            let open = if image {
                s[search..].find("![")? + search
            } else {
                s[search..].find('[')? + search
            };
            let label_start = open + if image { 2 } else { 1 };
            let close_rel = s[label_start..].find(']')?;
            let close = label_start + close_rel;
            if s[close + 1..].starts_with('(')
                && let Some(paren_rel) = s[close + 2..].find(')')
            {
                let end = close + 2 + paren_rel + 1;
                return Some((open, end, s[label_start..close].to_string()));
            }
            search = open + 1;
            if search >= s.len() {
                return None;
            }
        }
    })
}

/// `marker + inner + marker` -> inner, inner non-empty, shortest
/// match (the lazy `.+?` of the original regexes).
fn replace_wrapped(text: &str, marker: &str) -> String {
    replace_pairs(text, |s, from| {
        let mut search = from;
        loop {
            let open = s[search..].find(marker)? + search;
            let inner_start = open + marker.len();
            // .+? needs at least one character before the closer.
            let mut probe = inner_start;
            let mut found = None;
            while probe < s.len() {
                let c = s[probe..].chars().next()?;
                probe += c.len_utf8();
                if s[probe..].starts_with(marker) {
                    found = Some(probe);
                    break;
                }
                if c == '\n' {
                    break;
                }
            }
            if let Some(inner_end) = found {
                return Some((
                    open,
                    inner_end + marker.len(),
                    s[inner_start..inner_end].to_string(),
                ));
            }
            search = open + marker.len();
            if search >= s.len() {
                return None;
            }
        }
    })
}

/// Code spans: 1–3 backticks, inner text, 1–3 backticks.
fn replace_code_spans(text: &str) -> String {
    replace_pairs(text, |s, from| {
        let mut search = from;
        loop {
            let open = s[search..].find('`')? + search;
            let open_run = s[open..].bytes().take_while(|&b| b == b'`').count();
            let open_len = open_run.min(3);
            let inner_start = open + open_len;
            if let Some(close_rel) = s[inner_start..].find('`') {
                let close = inner_start + close_rel;
                if close > inner_start {
                    let close_run = s[close..].bytes().take_while(|&b| b == b'`').count();
                    return Some((
                        open,
                        close + close_run.min(3),
                        s[inner_start..close].to_string(),
                    ));
                }
            }
            search = open + open_run;
            if search >= s.len() {
                return None;
            }
        }
    })
}

/// Single-star or single-underscore emphasis: the inner text must
/// not start or end with a space (a flanking space means it is not
/// emphasis — "2 * 3" stays), and underscores must not sit inside a
/// word, or snake_case identifiers get mangled.
fn replace_single_emphasis(text: &str, marker: char) -> String {
    replace_pairs(text, |s, from| {
        let mut search = from;
        loop {
            let open = s[search..].find(marker)? + search;
            let inner_start = open + marker.len_utf8();
            let close = s[inner_start..].find(marker).map(|i| inner_start + i);
            if let Some(close) = close {
                let inner = &s[inner_start..close];
                let flanking_ok = !inner.is_empty()
                    && !inner.chars().next().expect("non-empty").is_whitespace()
                    && !inner.chars().last().expect("non-empty").is_whitespace();
                let word_ok = marker != '_'
                    || (s[..open]
                        .chars()
                        .last()
                        .is_none_or(|c| !c.is_alphanumeric() && c != '_')
                        && s[close + 1..]
                            .chars()
                            .next()
                            .is_none_or(|c| !c.is_alphanumeric() && c != '_'));
                if flanking_ok && word_ok {
                    return Some((open, close + 1, inner.to_string()));
                }
            }
            search = open + 1;
            if search >= s.len() {
                return None;
            }
        }
    })
}

/// Strip inline Markdown down to its visible text. Hashtags are not
/// touched — a `#tag` is content, not a marker.
fn strip_inline_markdown(text: &str) -> String {
    let s = replace_links(text, true);
    let s = replace_links(&s, false);
    let s = replace_wrapped(&s, "~~");
    let s = replace_wrapped(&s, "**");
    let s = replace_wrapped(&s, "__");
    let s = replace_code_spans(&s);
    let s = replace_single_emphasis(&s, '*');
    replace_single_emphasis(&s, '_')
}

/// Strip line-leading markers that are structure, not content:
/// heading hashes (the space after them is required, so a `#tag`
/// first line keeps its hash), quote markers, list bullets/numbers,
/// a lone code fence.
fn strip_line_markers(line: &str) -> String {
    let mut s = line;
    // ^#{1,6}\s+
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &s[hashes..];
        if rest.chars().next().is_some_and(|c| c.is_whitespace()) {
            s = rest.trim_start();
        }
    }
    // ^(>\s*|[-*+]\s+|\d+[.)]\s+)
    if let Some(rest) = s.strip_prefix('>') {
        s = rest.trim_start();
    } else if s.len() > 1
        && matches!(s.as_bytes()[0], b'-' | b'*' | b'+')
        && s[1..].chars().next().is_some_and(|c| c.is_whitespace())
    {
        s = s[1..].trim_start();
    } else {
        let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0
            && matches!(s.as_bytes().get(digits), Some(b'.') | Some(b')'))
            && s[digits + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace())
        {
            s = s[digits + 1..].trim_start();
        }
    }
    // A task checkbox after the list marker (or standing alone)
    // is structure, not title text: `- [ ] buy milk` titles as
    // "buy milk", not "[ ] buy milk".
    {
        let bytes = s.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'['
            && matches!(bytes[1], b' ' | b'x' | b'X')
            && bytes[2] == b']'
            && (bytes.len() == 3 || s[3..].chars().next().is_some_and(|c| c.is_whitespace()))
        {
            s = s[3..].trim_start();
        }
    }
    // ^```.*$
    if s.starts_with("```") {
        return String::new();
    }
    s.to_string()
}

/// The first non-empty line of the body (front matter stripped,
/// as the preview strips it — a `title:` line is not the title
/// and `---` never is), with its index among body lines.
fn title_line(content: &str) -> Option<(usize, &str)> {
    let (body, _) = strip_front_matter(content);
    body.split('\n')
        .enumerate()
        .find(|(_, l)| !l.trim().is_empty())
}

fn display_title(content: &str) -> String {
    let Some((_, line)) = title_line(content) else {
        return "Empty note".to_string();
    };
    let raw_title = line.trim();
    let stripped = strip_inline_markdown(&strip_line_markers(raw_title));
    let t = stripped.trim();
    if t.is_empty() {
        raw_title.to_string()
    } else {
        t.to_string()
    }
}

/// Cut to at most 120 grapheme clusters, never splitting a ZWJ
/// emoji or a combining sequence.
fn truncate_preview(text: &str) -> String {
    let mut out = String::new();
    for grapheme in text.graphemes(true).take(120) {
        out.push_str(grapheme);
    }
    out
}

fn display_preview(content: &str) -> String {
    let Some((first, _)) = title_line(content) else {
        return "No additional text".to_string();
    };
    let (body, _) = strip_front_matter(content);
    // Stop as soon as the preview is full instead of stripping
    // every line of a large note for 120 characters. Each line's
    // stripped form is bounded too: only its first stretch can
    // reach the preview.
    let mut preview = String::new();
    for line in body.split('\n').skip(first + 1) {
        if preview.graphemes(true).count() >= 120 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let bounded: String = trimmed.chars().take(1024).collect();
        let stripped = strip_inline_markdown(&strip_line_markers(&bounded));
        let stripped = stripped.trim();
        if stripped.is_empty() {
            continue;
        }
        if !preview.is_empty() {
            preview.push(' ');
        }
        preview.push_str(stripped);
    }
    if preview.is_empty() {
        "No additional text".to_string()
    } else {
        truncate_preview(&preview)
    }
}

/// The note's display title: first non-empty line (after any
/// front matter), markers stripped; "Empty note" for an empty
/// note.
pub fn title(content: &str) -> String {
    display_title(content)
}

/// The preview under the title: remaining lines joined, cut to
/// 120 grapheme clusters; "No additional text" when there are
/// none.
pub fn preview(content: &str) -> String {
    display_preview(content)
}

/// Whether the note has no title of its own (it is empty, or
/// only front matter).
pub fn is_untitled(content: &str) -> bool {
    title_line(content).is_none()
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "Just now", "{m}m ago", "{h}h ago", "Yesterday", "{d}d ago" (to
/// six days), else the short month and day ("Nov 14"), with the year
/// when it differs from the current one. Future dates (clock skew)
/// count as "Just now".
/// Days since the civil epoch for a calendar date (Howard
/// Hinnant's algorithm), for calendar-day differences.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = i64::from((month + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe
}

pub fn date_label(modified: Moment, now: Moment) -> String {
    let diff_units = now.0.saturating_sub(modified.0);
    let diff_mins = diff_units / (60 * 10_000_000);
    let diff_hours = diff_mins / 60;
    if diff_mins < 1 {
        return "Just now".to_string();
    }
    if diff_mins < 60 {
        return format!("{diff_mins}m ago");
    }
    if diff_hours < 24 {
        return format!("{diff_hours}h ago");
    }
    // Calendar days in local time: "Yesterday" means the previous
    // calendar day, not merely 24-47 hours ago.
    let then = modified.local();
    let today = now.local();
    let day_diff = days_from_civil(today.year, today.month, today.day)
        - days_from_civil(then.year, then.month, then.day);
    if day_diff == 1 {
        return "Yesterday".to_string();
    }
    if (2..7).contains(&day_diff) {
        return format!("{day_diff}d ago");
    }
    let month = MONTHS[(then.month.clamp(1, 12) - 1) as usize];
    if then.year != today.year {
        format!("{month} {}, {}", then.day, then.year)
    } else {
        format!("{month} {}", then.day)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // These pin the display rules.

    #[test]
    fn extra_title_and_preview_strip_markers() {
        assert_eq!(title(""), "Empty note");
        assert_eq!(preview(""), "No additional text");
        assert!(is_untitled("  \n "));
        assert_eq!(title("# Hello **world**\nbody"), "Hello world");
        assert_eq!(title("**There**"), "There");
        assert_eq!(title("- buy milk"), "buy milk");
        assert_eq!(title("3. third"), "third");
        assert_eq!(title("> quoted"), "quoted");
        assert_eq!(title("#tag first"), "#tag first");
        assert_eq!(title("[click here](https://x.example)"), "click here");
        assert_eq!(title("![alt text](pic.png)"), "alt text");
        assert_eq!(
            title("a `code` and ~~gone~~ and *em*"),
            "a code and gone and em"
        );
        assert_eq!(title("snake_case_name stays"), "snake_case_name stays");
        assert_eq!(title("2 * 3"), "2 * 3");
        // A line of only markers falls back to the raw line.
        assert_eq!(title("```"), "```");
        assert_eq!(
            preview("Title\n\n- first\nsecond **bold** line"),
            "first second bold line"
        );
        assert_eq!(preview("Only title"), "No additional text");
        assert_eq!(
            preview(&format!("T\n{}", "x".repeat(200))).chars().count(),
            120
        );
    }

    #[test]
    fn extra_date_labels() {
        let now = Moment::from_unix(1_780_000_000, 0);
        let mins = |m: u64| Moment(now.0 - m * 60 * 10_000_000);
        assert_eq!(date_label(now, now), "Just now");
        assert_eq!(date_label(Moment(now.0 + 10_000_000), now), "Just now");
        assert_eq!(date_label(mins(5), now), "5m ago");
        assert_eq!(date_label(mins(59), now), "59m ago");
        assert_eq!(date_label(mins(60), now), "1h ago");
        assert_eq!(date_label(mins(23 * 60), now), "23h ago");
        assert_eq!(date_label(mins(24 * 60), now), "Yesterday");
        assert_eq!(date_label(mins(3 * 24 * 60), now), "3d ago");
        assert_eq!(date_label(mins(6 * 24 * 60), now), "6d ago");
        // Older: a month/day label, with the year when it differs.
        let old = date_label(mins(400 * 24 * 60), now);
        assert!(old.contains(", 20"), "{old}");
        let recent = date_label(mins(30 * 24 * 60), now);
        assert!(!recent.contains(','), "{recent}");
    }
}

#[cfg(test)]
mod lane_b_tests {
    use super::*;

    #[test]
    fn front_matter_and_tasks_do_not_leak_into_titles() {
        let note = "---\ntitle: Hello\nauthor: x\n---\nReal title\nBody text";
        assert_eq!(title(note), "Real title");
        assert_eq!(preview(note), "Body text");
        assert!(!is_untitled(note));
        let only_fm = "---\ntitle: Hello\n---\n";
        assert_eq!(title(only_fm), "Empty note");
        assert!(is_untitled(only_fm));
        assert_eq!(title("- [ ] buy milk"), "buy milk");
        assert_eq!(title("- [x] done thing"), "done thing");
        assert_eq!(title("1. [ ] numbered task"), "numbered task");
        assert_eq!(preview("Title\n- [ ] first task"), "first task");
        // A bracketed word that is not a checkbox stays.
        assert_eq!(title("[Draft] plan"), "[Draft] plan");
    }

    #[test]
    fn preview_truncation_never_splits_a_grapheme() {
        let family = "👨‍👩‍👧‍👦";
        let note = format!("Title\n{}", family.repeat(200));
        let p = preview(&note);
        assert_eq!(p.graphemes(true).count(), 120);
        assert!(p.ends_with(family));
        // Combining sequence at the cut.
        let note = format!("Title\n{}", "e\u{301}".repeat(200));
        let p = preview(&note);
        assert_eq!(p.graphemes(true).count(), 120);
        assert!(p.ends_with("e\u{301}"));
    }

    #[test]
    fn yesterday_means_the_previous_calendar_day() {
        // Built from local civil times so the test holds in any
        // timezone the suite runs in.
        use crate::model::time::Civil;
        let local = |day: u8, hour: u8| {
            Moment::from_local(Civil {
                year: 2026,
                month: 1,
                day,
                hour,
                minute: 0,
                second: 0,
                tick: 0,
                offset: 0,
            })
            .expect("valid civil time")
        };
        let now = local(7, 3);
        // Previous day, 25h ago.
        assert_eq!(date_label(local(6, 2), now), "Yesterday");
        // 30h ago but two calendar days back.
        assert_eq!(date_label(local(5, 21), now), "2d ago");
        // Exactly 24h ago is yesterday.
        assert_eq!(date_label(local(6, 3), now), "Yesterday");
    }
}
