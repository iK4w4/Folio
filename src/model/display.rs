//! How a note shows in the list: title, preview, date.
//!
//! Ported from 1.1.0 `src/lib/utils.ts` (getNoteDisplay,
//! formatNoteDate): the title is the first non-empty line with
//! inline Markdown and line markers stripped, the preview is the
//! remaining stripped lines joined by spaces and cut to 120
//! characters.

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
    // ^```.*$
    if s.starts_with("```") {
        return String::new();
    }
    s.to_string()
}

fn display_parts(content: &str) -> (String, String, bool) {
    if content.trim().is_empty() {
        return (
            "Empty note".to_string(),
            "No additional text".to_string(),
            true,
        );
    }
    let lines: Vec<&str> = content.split('\n').collect();
    let Some(first) = lines.iter().position(|l| !l.trim().is_empty()) else {
        return (
            "Empty note".to_string(),
            "No additional text".to_string(),
            true,
        );
    };
    let raw_title = lines[first].trim();
    let stripped = strip_inline_markdown(&strip_line_markers(raw_title));
    let title = {
        let t = stripped.trim();
        if t.is_empty() {
            raw_title.to_string()
        } else {
            t.to_string()
        }
    };
    let remaining: Vec<String> = lines[first + 1..]
        .iter()
        .map(|l| {
            strip_inline_markdown(&strip_line_markers(l.trim()))
                .trim()
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .collect();
    let preview = if remaining.is_empty() {
        "No additional text".to_string()
    } else {
        remaining.join(" ").chars().take(120).collect()
    };
    (title, preview, false)
}

/// The note's display title: first non-empty line, markers stripped;
/// "Empty note" for an empty note.
pub fn title(content: &str) -> String {
    display_parts(content).0
}

/// The preview under the title: remaining lines joined, cut to 120
/// characters; "No additional text" when there are none.
pub fn preview(content: &str) -> String {
    display_parts(content).1
}

/// Whether the note has no title of its own (it is empty).
pub fn is_untitled(content: &str) -> bool {
    display_parts(content).2
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "Just now", "{m}m ago", "{h}h ago", "Yesterday", "{d}d ago" (to
/// six days), else the short month and day ("Nov 14"), with the year
/// when it differs from the current one. Future dates (clock skew)
/// count as "Just now".
pub fn date_label(modified: Moment, now: Moment) -> String {
    let diff_units = now.0.saturating_sub(modified.0);
    let diff_mins = diff_units / (60 * 10_000_000);
    let diff_hours = diff_mins / 60;
    let diff_days = diff_hours / 24;
    if diff_mins < 1 {
        return "Just now".to_string();
    }
    if diff_mins < 60 {
        return format!("{diff_mins}m ago");
    }
    if diff_hours < 24 {
        return format!("{diff_hours}h ago");
    }
    if diff_days == 1 {
        return "Yesterday".to_string();
    }
    if diff_days < 7 {
        return format!("{diff_days}d ago");
    }
    let then = modified.local();
    let today = now.local();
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
