//! The formatting engine behind the toolbar and the formatting
//! shortcuts: one place that knows what Bold, Heading 1, List, Quote,
//! Link and the rest do to markdown source.
//!
//! Every command toggles, the way standard markdown editors behave:
//! pressing Heading 1 on a heading makes it plain text again, pressing
//! Bold on bold text removes the markers, a list button on a list of
//! another kind converts it, and so on. Nothing ever stacks
//! (`# # # text` cannot happen).
//!
//! The engine is pure: it takes the note text and the selection
//! (anchor and caret, byte offsets) and returns one [`FormatEdit`] —
//! replace `start..end` with `insert`, then select `anchor..caret` —
//! or `None` when the command does nothing there (inside a code block,
//! for example). The app applies the edit inside its one-undo-step
//! wrapper, so every formatting action is exactly one undo step.
//! A selection-only result (pressing Link inside a link selects its
//! address) has `start == end` and an empty `insert`; applying it
//! changes no text and records no undo step.
//!
//! Inline spans (bold, italic, strike, code, link, image) are found
//! with the same markdown parser the preview uses, run over the
//! paragraph around the selection, so `***text***` reads as bold and
//! italic together and `snake_case` never reads as italic.
//!
//! Line endings: a note may use CRLF. Existing breaks are kept byte
//! for byte; breaks the engine inserts use the note's dominant
//! ending. A `\r` before `\n` belongs to the break, never to content.

use pulldown_cmark::{Event, Options, Parser, Tag};

/// One formatting command, from the toolbar or a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Bold,
    Italic,
    Strike,
    Code,
    /// Heading level 1..=3 from the toolbar (4..=6 are recognised in
    /// text and replaced).
    Heading(u8),
    /// Back to a plain paragraph: strip any heading.
    Paragraph,
    Bullet,
    Ordered,
    Task,
    Quote,
    CodeBlock,
    Link,
    Image,
    Rule,
}

/// Replace `start..end` (byte offsets) with `insert`, then put the
/// selection at `anchor..caret` (byte offsets in the new text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatEdit {
    pub start: usize,
    pub end: usize,
    pub insert: String,
    pub anchor: usize,
    pub caret: usize,
}

impl FormatEdit {
    /// The whole new text. The app splices instead; this is for tests.
    pub fn apply(&self, text: &str) -> String {
        let mut out =
            String::with_capacity(text.len() - (self.end - self.start) + self.insert.len());
        out.push_str(&text[..self.start]);
        out.push_str(&self.insert);
        out.push_str(&text[self.end..]);
        out
    }
}

/// Toolbar index to command. The order matches `TOOLS` in the editor:
/// bold italic strike code | h1 h2 h3 | list ordered tasks quote
/// codeblock | link image rule. Separators (4, 8, 14) give `None`.
pub fn command_for_toolbar(index: usize) -> Option<Command> {
    Some(match index {
        0 => Command::Bold,
        1 => Command::Italic,
        2 => Command::Strike,
        3 => Command::Code,
        5 => Command::Heading(1),
        6 => Command::Heading(2),
        7 => Command::Heading(3),
        9 => Command::Bullet,
        10 => Command::Ordered,
        11 => Command::Task,
        12 => Command::Quote,
        13 => Command::CodeBlock,
        15 => Command::Link,
        16 => Command::Image,
        17 => Command::Rule,
        _ => return None,
    })
}

/// Run one command on `text` with the selection at `anchor..caret`.
pub fn apply_command(
    text: &str,
    anchor: usize,
    caret: usize,
    command: Command,
) -> Option<FormatEdit> {
    let anchor = snap(text, anchor);
    let caret = snap(text, caret);
    let (sel_start, sel_end) = (anchor.min(caret), anchor.max(caret));
    let ctx = Ctx::new(text, sel_start, sel_end);
    let edit = match command {
        Command::Bold => inline(&ctx, Inline::Bold),
        Command::Italic => inline(&ctx, Inline::Italic),
        Command::Strike => inline(&ctx, Inline::Strike),
        Command::Code => inline(&ctx, Inline::Code),
        Command::Heading(level) => heading(&ctx, Some(level.clamp(1, 6))),
        Command::Paragraph => heading(&ctx, None),
        Command::Bullet => list(&ctx, ListKind::Bullet),
        Command::Ordered => list(&ctx, ListKind::Ordered),
        Command::Task => list(&ctx, ListKind::Task),
        Command::Quote => quote(&ctx),
        Command::CodeBlock => code_block(&ctx),
        Command::Link => link(&ctx, false),
        Command::Image => link(&ctx, true),
        Command::Rule => rule(&ctx),
    }?;
    // Keep the selection's direction: a backwards selection stays
    // backwards after formatting.
    if anchor > caret {
        Some(FormatEdit {
            anchor: edit.caret,
            caret: edit.anchor,
            ..edit
        })
    } else {
        Some(edit)
    }
}

/// Which toolbar buttons are on for this selection, by toolbar index.
/// The toolbar reflects the caret: a button is on when the caret sits
/// in that formatting, or the whole selection already has it.
pub fn active_states(text: &str, anchor: usize, caret: usize) -> [bool; 18] {
    let anchor = snap(text, anchor);
    let caret = snap(text, caret);
    let (sel_start, sel_end) = (anchor.min(caret), anchor.max(caret));
    let ctx = Ctx::new(text, sel_start, sel_end);
    let mut on = [false; 18];
    if ctx.in_fence() {
        on[13] = true;
        return on;
    }
    // Inline states need the paragraph parse; skip it for a huge
    // selection so a frame never parses a whole big note. Line states
    // below still answer.
    if ctx.region_len() <= 64 * 1024 {
        let spans = ctx.spans();
        for (index, kind) in [
            (0, Inline::Bold),
            (1, Inline::Italic),
            (2, Inline::Strike),
            (3, Inline::Code),
        ] {
            on[index] = inline_active(&ctx, &spans, kind);
        }
        on[15] = spans
            .links
            .iter()
            .any(|l| !l.image && ctx.touches(l.start, l.end));
        on[16] = spans
            .links
            .iter()
            .any(|l| l.image && ctx.touches(l.start, l.end));
    }
    let lines = ctx.target_lines();
    let non_blank: Vec<&Parsed> = lines
        .iter()
        .map(|&i| &ctx.parsed[i])
        .filter(|p| !p.blank)
        .collect();
    if !non_blank.is_empty() {
        for level in 1..=3u8 {
            on[4 + level as usize] = non_blank
                .iter()
                .all(|p| matches!(p.leaf, Leaf::Heading { level: l, .. } if l == level));
        }
        on[9] = non_blank
            .iter()
            .all(|p| p.list_kind() == Some(ListKind::Bullet));
        on[10] = non_blank
            .iter()
            .all(|p| p.list_kind() == Some(ListKind::Ordered));
        on[11] = non_blank
            .iter()
            .all(|p| p.list_kind() == Some(ListKind::Task));
        on[12] = non_blank.iter().all(|p| p.quotes > 0);
    }
    // The rule button lights on a rule line itself.
    if lines.len() == 1 {
        let line = &ctx.lines[lines[0]];
        on[17] = is_rule_line(&text[line.start..line.content_end]);
    }
    on
}

/// Whether the text holds a fence marker anywhere, in one pass
/// instead of two full `contains` scans per caret move.
fn has_fence_marker(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.windows(3).any(|w| w == b"```" || w == b"~~~")
}

/// The same toolbar state without building the whole-note `Ctx`:
/// line splitting and the caret's own line are all it needs for
/// the common case. A caret move in a long note used to re-split
/// and re-parse every line of the note for the toolbar's lit
/// buttons. Anything the caret-line answer could get wrong — a
/// selection crossing lines, a fence anywhere, a heading, list or
/// quote line — falls back to the full path. Same answers, far
/// less work on the typing path.
pub fn active_states_at(text: &str, anchor: usize, caret: usize) -> [bool; 18] {
    let anchor = snap(text, anchor);
    let caret = snap(text, caret);
    let (sel_start, sel_end) = (anchor.min(caret), anchor.max(caret));
    if sel_end - sel_start > 64 * 1024 || has_fence_marker(text) {
        return active_states(text, anchor, caret);
    }
    let line_start = text[..sel_start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |i| line_start + i);
    let line_content = &text[line_start..line_end];
    let parsed = parse_line(line_content.trim_end_matches('\r'));
    // Only a plain, unquoted, non-blank line the caret sits on
    // can answer from this line alone. Everything else — any
    // selection at all — takes the full path, whose
    // paragraph-bounded inline parse and per-line logic this must
    // not second-guess.
    let content_start = line_start + parsed.content_start;
    let content_end = line_start + parsed.content_end;
    let single_plain_line = matches!(parsed.leaf, Leaf::Plain)
        && parsed.quotes == 0
        && !parsed.blank
        && sel_start >= content_start
        && sel_end <= content_end.max(content_start);
    if !single_plain_line || sel_start != sel_end {
        return active_states(text, anchor, caret);
    }
    let mut on = [false; 18];
    if is_rule_line(line_content) {
        on[17] = true;
    }
    // The caret-only answer needs the whole paragraph's spans, as
    // the full path parses them: a caret inside `**bold**` sits
    // between the markers, and parsing only the empty caret slice
    // would find no span and leave the button dark. The full path
    // skips the inline parse past 64 KB of paragraph, so this does
    // too: same answer, same bound.
    let (para_start, para_end) = paragraph_region(text, sel_start);
    if para_end - para_start <= 64 * 1024 {
        let spans = parse_spans(text, para_start, para_end);
        inline_states_at(
            &mut on,
            &spans,
            text,
            sel_start,
            sel_end,
            content_start,
            content_end,
        );
    }
    on
}

/// The paragraph around `pos`, byte range: expand out to the
/// blank lines on both sides, the same bound the full path's
/// region uses, so an inline parse of the caret slice sees the
/// same spans.
fn paragraph_region(text: &str, pos: usize) -> (usize, usize) {
    let pos = pos.min(text.len());
    // Walk line by line with a byte scan in each direction: each
    // step reads only the line it crosses, so the whole walk is
    // linear in the paragraph. (An `rfind` from the start of the
    // text per line would be quadratic in the paragraph's length.)
    let mut line_start = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    let mut start = line_start;
    while line_start > 0 {
        let above_end = line_start - 1;
        let above_start = line_start_before(text, above_end);
        if parse_line(text[above_start..above_end].trim_end_matches('\r')).blank {
            break;
        }
        start = above_start;
        line_start = above_start;
    }
    let mut line_end = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
    let mut end = line_end;
    while line_end < text.len() {
        let below_start = line_end + 1;
        let below_end = text[below_start..]
            .find('\n')
            .map_or(text.len(), |i| below_start + i);
        if parse_line(text[below_start..below_end].trim_end_matches('\r')).blank {
            break;
        }
        end = below_end;
        line_end = below_end;
    }
    (start, end)
}

/// The start of the line that ends at byte `end` (the byte index of
/// its `\n`, or the end of the text). Scans backwards only as far as
/// that line's own start.
fn line_start_before(text: &str, end: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = end;
    while i > 0 {
        i -= 1;
        if bytes[i] == b'\n' {
            return i + 1;
        }
    }
    0
}

/// The inline toolbar bits (bold, italic, strike, code, link,
/// image) from a span parse of the selection: the same rule the
/// full path applies — a caret inside a span of the kind lights
/// its button; a selection lights it when every unit of the
/// selection carries it.
fn inline_states_at(
    on: &mut [bool; 18],
    spans: &Spans,
    text: &str,
    sel_start: usize,
    sel_end: usize,
    content_start: usize,
    content_end: usize,
) {
    let touches = |start: usize, end: usize| -> bool {
        if sel_start == sel_end {
            sel_start > start && sel_start < end
        } else {
            sel_start < end && sel_end > start
        }
    };
    for (index, kind) in [
        (0, Inline::Bold),
        (1, Inline::Italic),
        (2, Inline::Strike),
        (3, Inline::Code),
    ] {
        on[index] = if sel_start == sel_end {
            spans
                .inline
                .iter()
                .any(|s| s.kind == kind && touches(s.start, s.end))
        } else {
            // The caller guarantees a single plain line, so the
            // selection is one unit. The full path clips the
            // selection to the line's own content span first, so
            // the span is clipped there, then spaces stay outside
            // the markers as `inline_units` does.
            let mut s = sel_start.max(content_start);
            let mut e = sel_end.min(content_end);
            while s < e && matches!(text.as_bytes()[s], b' ' | b'\t') {
                s += 1;
            }
            while e > s && matches!(text.as_bytes()[e - 1], b' ' | b'\t') {
                e -= 1;
            }
            s < e && unit_formatted(&spans.inline, kind, text, (s, e))
        };
    }
    on[15] = spans
        .links
        .iter()
        .any(|l| !l.image && touches(l.start, l.end));
    on[16] = spans
        .links
        .iter()
        .any(|l| l.image && touches(l.start, l.end));
}

fn is_rule_line(content: &str) -> bool {
    let mut chars = content.trim().chars().filter(|c| !c.is_whitespace());
    let Some(first) = chars.next() else {
        return false;
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    let mut count = 1;
    for c in chars {
        if c != first {
            return false;
        }
        count += 1;
    }
    count >= 3
}

fn snap(text: &str, mut pos: usize) -> usize {
    pos = pos.min(text.len());
    while !text.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

/// The note's dominant line ending, for breaks the engine inserts.
fn dominant_eol(text: &str) -> &'static str {
    let crlf = text.matches("\r\n").count();
    let lf = text.bytes().filter(|b| *b == b'\n').count();
    if crlf > 0 && crlf * 2 >= lf {
        "\r\n"
    } else {
        "\n"
    }
}

// ---------------------------------------------------------------- lines

/// One line: `start..content_end` is the content (no break, no `\r`),
/// `next_start` is where the following line begins.
#[derive(Clone, Copy, Debug)]
struct Line {
    start: usize,
    content_end: usize,
    next_start: usize,
}

fn split_lines(text: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            let mut content_end = i;
            if content_end > start && text.as_bytes()[content_end - 1] == b'\r' {
                content_end -= 1;
            }
            lines.push(Line {
                start,
                content_end,
                next_start: i + 1,
            });
            start = i + 1;
        }
    }
    lines.push(Line {
        start,
        content_end: text.len(),
        next_start: text.len(),
    });
    lines
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Ordered,
    Task,
}

#[derive(Clone, Copy, Debug)]
enum Leaf {
    Plain,
    Heading {
        level: u8,
        content_start: usize,
        content_end: usize,
    },
    List {
        kind: ListKind,
        checked: bool,
        number: u64,
        content_start: usize,
    },
}

/// A line's structure, offsets relative to the line start:
/// indent, then any quote levels, then the leaf (heading, list item
/// or plain text).
#[derive(Clone, Copy, Debug)]
struct Parsed {
    indent: usize,
    quote_end: usize,
    quotes: usize,
    /// End of the first quote level (`> `), for removing one level.
    first_quote_end: usize,
    leaf: Leaf,
    /// Where the leaf's own text starts.
    content_start: usize,
    /// Where the leaf's own text ends (closing heading hashes cut).
    content_end: usize,
    blank: bool,
}

impl Parsed {
    fn list_kind(&self) -> Option<ListKind> {
        match self.leaf {
            Leaf::List { kind, .. } => Some(kind),
            _ => None,
        }
    }
}

fn parse_line(content: &str) -> Parsed {
    let bytes = content.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let indent = i;
    // Quote levels: `>` plus one optional space, with up to three
    // spaces allowed before a following `>`.
    let mut quotes = 0;
    let mut first_quote_end = indent;
    loop {
        let mut j = i;
        let mut spaces = 0;
        while j < bytes.len() && bytes[j] == b' ' && spaces < 3 {
            j += 1;
            spaces += 1;
        }
        if j < bytes.len() && bytes[j] == b'>' && (quotes > 0 || spaces == 0) {
            j += 1;
            if j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            quotes += 1;
            i = j;
            if quotes == 1 {
                first_quote_end = i;
            }
        } else {
            break;
        }
    }
    let quote_end = i;
    let leaf_text = &content[quote_end..];
    let leaf = parse_leaf(leaf_text);
    let (content_start, content_end) = match leaf {
        Leaf::Plain => {
            let mut s = quote_end;
            while s < bytes.len() && matches!(bytes[s], b' ' | b'\t') {
                s += 1;
            }
            (s, content.len())
        }
        Leaf::Heading {
            content_start,
            content_end,
            ..
        } => (quote_end + content_start, quote_end + content_end),
        Leaf::List { content_start, .. } => (quote_end + content_start, content.len()),
    };
    let blank = matches!(leaf, Leaf::Plain) && content[content_start..].trim().is_empty();
    Parsed {
        indent,
        quote_end,
        quotes,
        first_quote_end,
        leaf,
        content_start,
        content_end,
        blank,
    }
}

/// Parse the leaf after indent and quotes. Offsets are relative to
/// the leaf start.
fn parse_leaf(s: &str) -> Leaf {
    let bytes = s.as_bytes();
    // ATX heading: 1-6 hashes, then a space or the end of the line.
    let hashes = bytes.iter().take_while(|b| **b == b'#').count();
    if (1..=6).contains(&hashes) && (hashes == bytes.len() || matches!(bytes[hashes], b' ' | b'\t'))
    {
        let mut start = hashes;
        while start < bytes.len() && matches!(bytes[start], b' ' | b'\t') {
            start += 1;
        }
        // Closing hashes: a trailing run of `#` after a space (or the
        // whole content) is decoration, not text.
        let mut end = s.trim_end().len();
        let run_start = s[..end].trim_end_matches('#').len();
        if end > start
            && run_start < end
            && (run_start == start
                || (run_start > 0 && matches!(bytes[run_start - 1], b' ' | b'\t')))
        {
            end = s[..run_start].trim_end().len();
        }
        return Leaf::Heading {
            level: hashes as u8,
            content_start: start,
            content_end: end.max(start),
        };
    }
    // List item: `-`, `*`, `+` or `1.` / `1)`, then a space or EOL,
    // then an optional task checkbox.
    let marker_end = if !bytes.is_empty() && matches!(bytes[0], b'-' | b'*' | b'+') {
        Some((1, ListKind::Bullet, 0u64))
    } else {
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if (1..=9).contains(&digits) && digits < bytes.len() && matches!(bytes[digits], b'.' | b')')
        {
            let number: u64 = s[..digits].parse().unwrap_or(1);
            Some((digits + 1, ListKind::Ordered, number))
        } else {
            None
        }
    };
    if let Some((marker, kind, number)) = marker_end {
        if marker == bytes.len() || matches!(bytes[marker], b' ' | b'\t') {
            let mut start = marker;
            while start < bytes.len() && matches!(bytes[start], b' ' | b'\t') {
                start += 1;
            }
            // A rule (`---`, `- - -`) is not a list item.
            let rest = &s[start..];
            if kind == ListKind::Bullet && is_rule_line(s) {
                return Leaf::Plain;
            }
            let mut kind = kind;
            let mut checked = false;
            let rb = rest.as_bytes();
            if rb.len() >= 3
                && rb[0] == b'['
                && matches!(rb[1], b' ' | b'x' | b'X')
                && rb[2] == b']'
                && (rb.len() == 3 || matches!(rb[3], b' ' | b'\t'))
            {
                checked = rb[1] != b' ';
                kind = ListKind::Task;
                start += 3;
                while start < bytes.len() && matches!(bytes[start], b' ' | b'\t') {
                    start += 1;
                }
            }
            return Leaf::List {
                kind,
                checked,
                number,
                content_start: start,
            };
        }
    }
    Leaf::Plain
}

// ------------------------------------------------------------- context

/// A fenced code block: fence lines `open..=close` (line indexes),
/// or to the end of the note when never closed.
#[derive(Clone, Copy, Debug)]
struct Fence {
    open: usize,
    close: Option<usize>,
}

/// Everything a command needs, worked out once: lines, their parsed
/// structure, fences, and which lines the selection touches.
struct Ctx<'a> {
    text: &'a str,
    sel_start: usize,
    sel_end: usize,
    lines: Vec<Line>,
    parsed: Vec<Parsed>,
    fences: Vec<Fence>,
    /// First and last touched line indexes (inclusive).
    first: usize,
    last: usize,
    eol: &'static str,
}

impl<'a> Ctx<'a> {
    fn new(text: &'a str, sel_start: usize, sel_end: usize) -> Ctx<'a> {
        let lines = split_lines(text);
        let parsed = lines
            .iter()
            .map(|l| parse_line(&text[l.start..l.content_end]))
            .collect();
        let fences = scan_fences(text, &lines);
        let first = line_index(&lines, sel_start);
        // A selection ending exactly at a line start does not touch
        // that line.
        let mut last = line_index(&lines, sel_end);
        if sel_end > sel_start && sel_end == lines[last].start && last > first {
            last -= 1;
        }
        Ctx {
            text,
            sel_start,
            sel_end,
            lines,
            parsed,
            fences,
            first,
            last,
            eol: dominant_eol(text),
        }
    }

    fn content(&self, line: usize) -> &'a str {
        let l = &self.lines[line];
        &self.text[l.start..l.content_end]
    }

    /// Is this line a fence line or inside a fenced block?
    fn fenced_line(&self, line: usize) -> bool {
        self.fences
            .iter()
            .any(|f| line >= f.open && line <= f.close.unwrap_or(usize::MAX))
    }

    /// Does the selection touch a fenced block at all?
    fn in_fence(&self) -> bool {
        (self.first..=self.last).any(|l| self.fenced_line(l))
    }

    /// The fence the selection touches, if any.
    fn touched_fence(&self) -> Option<Fence> {
        self.fences.iter().copied().find(|f| {
            let close = f.close.unwrap_or(self.lines.len() - 1);
            self.first <= close && self.last >= f.open
        })
    }

    /// Touched lines a line command may change: fence lines and code
    /// inside fences are never reformatted.
    fn target_lines(&self) -> Vec<usize> {
        (self.first..=self.last)
            .filter(|&l| !self.fenced_line(l))
            .collect()
    }

    /// The paragraph around the selection: expand to blank lines.
    /// Inline spans never cross a blank line, so this bounds the
    /// markdown parse.
    fn region(&self) -> (usize, usize) {
        let mut first = self.first;
        while first > 0 && !self.parsed[first - 1].blank {
            first -= 1;
        }
        let mut last = self.last;
        while last + 1 < self.lines.len() && !self.parsed[last + 1].blank {
            last += 1;
        }
        (self.lines[first].start, self.lines[last].content_end)
    }

    fn region_len(&self) -> usize {
        let (a, b) = self.region();
        b - a
    }

    /// Does the selection touch `start..end`? A caret counts when it
    /// sits inside or right at the inner edges; a selection counts
    /// when it overlaps or exactly covers.
    fn touches(&self, start: usize, end: usize) -> bool {
        if self.sel_start == self.sel_end {
            self.sel_start > start && self.sel_start < end
        } else {
            self.sel_start < end && self.sel_end > start
        }
    }

    fn spans(&self) -> Spans {
        let (start, end) = self.region();
        parse_spans(self.text, start, end)
    }
}

fn line_index(lines: &[Line], pos: usize) -> usize {
    match lines.binary_search_by(|l| l.start.cmp(&pos)) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

fn scan_fences(text: &str, lines: &[Line]) -> Vec<Fence> {
    let mut fences = Vec::new();
    let mut open: Option<(usize, u8, usize)> = None;
    for (i, line) in lines.iter().enumerate() {
        let content = &text[line.start..line.content_end];
        let trimmed = content.trim_start_matches(' ');
        if content.len() - trimmed.len() > 3 {
            continue;
        }
        let bytes = trimmed.as_bytes();
        if bytes.len() < 3 || !matches!(bytes[0], b'`' | b'~') {
            continue;
        }
        let run = bytes.iter().take_while(|b| **b == bytes[0]).count();
        if run < 3 {
            continue;
        }
        match open {
            None => {
                // A backtick fence's info string may not hold
                // backticks; that line is a paragraph with code spans.
                if bytes[0] == b'`' && trimmed[run..].contains('`') {
                    continue;
                }
                open = Some((i, bytes[0], run));
            }
            Some((open_line, ch, len)) => {
                if bytes[0] == ch && run >= len && trimmed[run..].trim().is_empty() {
                    fences.push(Fence {
                        open: open_line,
                        close: Some(i),
                    });
                    open = None;
                }
            }
        }
    }
    if let Some((open_line, _, _)) = open {
        fences.push(Fence {
            open: open_line,
            close: None,
        });
    }
    fences
}

// ------------------------------------------------------- line commands

/// One line's new content plus how offsets map through it: offsets
/// up to `old_mark` (relative) shift by the mark's size change,
/// offsets in the body shift by the whole prefix change, offsets
/// past the old body clamp to the new body's end.
struct LineChange {
    line: usize,
    new_content: String,
    old_mark: usize,
    new_mark: usize,
    old_body_end: usize,
    new_body_end: usize,
}

/// Turn per-line changes into one edit over the touched lines,
/// keeping the original line breaks between them. Lines not in
/// `changes` keep their content. `None` when nothing would change.
fn line_edit(ctx: &Ctx, changes: Vec<LineChange>) -> Option<FormatEdit> {
    if changes.is_empty() {
        return None;
    }
    let first = changes.iter().map(|c| c.line).min().unwrap();
    let last = changes.iter().map(|c| c.line).max().unwrap();
    let mut insert = String::new();
    // (line, new start offset within insert)
    let mut new_starts: Vec<(usize, usize)> = Vec::new();
    let mut changed = false;
    for line in first..=last {
        if line > first {
            let prev = &ctx.lines[line - 1];
            insert.push_str(&ctx.text[prev.content_end..ctx.lines[line].start]);
        }
        new_starts.push((line, insert.len()));
        match changes.iter().find(|c| c.line == line) {
            Some(change) => {
                if change.new_content != ctx.content(line) {
                    changed = true;
                }
                insert.push_str(&change.new_content);
            }
            None => insert.push_str(ctx.content(line)),
        }
    }
    if !changed {
        return None;
    }
    let region_start = ctx.lines[first].start;
    let map = |pos: usize| -> usize {
        // Find the line the offset sits on (or the break after it).
        let line = line_index(&ctx.lines, pos);
        if line < first {
            return pos;
        }
        if line > last {
            let delta = insert.len() as i64 - (ctx.lines[last].content_end - region_start) as i64;
            return (pos as i64 + delta).max(0) as usize;
        }
        let l = &ctx.lines[line];
        let new_start = region_start
            + new_starts
                .iter()
                .find(|(n, _)| *n == line)
                .map(|(_, s)| *s)
                .unwrap_or(0);
        if pos > l.content_end {
            // In the break after the line: keep the same place in it.
            let new_content_len = changes
                .iter()
                .find(|c| c.line == line)
                .map(|c| c.new_content.len())
                .unwrap_or(l.content_end - l.start);
            return new_start + new_content_len + (pos - l.content_end);
        }
        let rel = pos - l.start;
        match changes.iter().find(|c| c.line == line) {
            None => new_start + rel,
            Some(change) => {
                let new_rel = if rel <= change.old_mark {
                    (rel as i64 + change.new_mark as i64 - change.old_mark as i64)
                        .clamp(0, change.new_mark as i64) as usize
                } else if rel <= change.old_body_end {
                    rel + change.new_mark - change.old_mark
                } else {
                    change.new_body_end
                        + (rel - change.old_body_end)
                            .min(change.new_content.len() - change.new_body_end)
                };
                new_start + new_rel.min(change.new_content.len())
            }
        }
    };
    Some(FormatEdit {
        start: region_start,
        end: ctx.lines[last].content_end,
        anchor: map(ctx.sel_start),
        caret: map(ctx.sel_end),
        insert,
    })
}

/// The head of a line (indent + quotes) and its body text.
fn head_body<'a>(ctx: &Ctx<'a>, line: usize) -> (&'a str, &'a str, Parsed) {
    let content = ctx.content(line);
    let parsed = ctx.parsed[line];
    (
        &content[..parsed.quote_end],
        &content[parsed.content_start..parsed.content_end],
        parsed,
    )
}

fn heading(ctx: &Ctx, level: Option<u8>) -> Option<FormatEdit> {
    let targets = ctx.target_lines();
    let non_blank: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|&l| !ctx.parsed[l].blank)
        .collect();
    // Blank lines join in only when there is nothing else: pressing
    // Heading on an empty line starts a heading there.
    let work: &[usize] = if non_blank.is_empty() {
        &targets
    } else {
        &non_blank
    };
    if work.is_empty() {
        return None;
    }
    let all_at_level = level.is_some()
        && work.iter().all(
            |&l| matches!(ctx.parsed[l].leaf, Leaf::Heading { level: h, .. } if Some(h) == level),
        );
    let mut changes = Vec::new();
    for &line in work {
        let (head, body, parsed) = head_body(ctx, line);
        let is_heading = matches!(parsed.leaf, Leaf::Heading { .. });
        let new_content = if all_at_level || (level.is_none() && is_heading) {
            format!("{head}{body}")
        } else if level.is_none() {
            continue; // Paragraph leaves non-headings alone.
        } else {
            let hashes = "#".repeat(level.unwrap() as usize);
            if body.is_empty() {
                format!("{head}{hashes} ")
            } else {
                format!("{head}{hashes} {body}")
            }
        };
        let new_mark = new_content.len() - body.len();
        changes.push(LineChange {
            line,
            old_mark: parsed.content_start,
            new_mark,
            old_body_end: parsed.content_end,
            new_body_end: new_content.len(),
            new_content,
        });
    }
    line_edit(ctx, changes)
}

fn list(ctx: &Ctx, kind: ListKind) -> Option<FormatEdit> {
    let targets = ctx.target_lines();
    let non_blank: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|&l| !ctx.parsed[l].blank)
        .collect();
    let work: Vec<usize> = if non_blank.is_empty() {
        targets.clone()
    } else {
        non_blank
    };
    if work.is_empty() {
        return None;
    }
    let all_target = work
        .iter()
        .all(|&l| ctx.parsed[l].list_kind() == Some(kind));
    // Ordered lists renumber as one group: same indent and quote
    // depth, contiguous. Converting extends into the ordered items
    // below; removing renumbers what follows.
    let mut extra: Vec<usize> = Vec::new();
    if kind == ListKind::Ordered {
        let last = *work.last().unwrap();
        let (indent, quotes) = (ctx.parsed[last].indent, ctx.parsed[last].quotes);
        let mut next = last + 1;
        while next < ctx.lines.len()
            && !ctx.fenced_line(next)
            && ctx.parsed[next].list_kind() == Some(ListKind::Ordered)
            && ctx.parsed[next].indent == indent
            && ctx.parsed[next].quotes == quotes
        {
            extra.push(next);
            next += 1;
        }
    }
    // The first number: continue the group above when there is one,
    // else keep an existing first number, else start at 1. When
    // removing, the items below continue from above (or restart).
    let first = work[0];
    let above_number = if first > 0 {
        let prev = first - 1;
        match ctx.parsed[prev].leaf {
            Leaf::List {
                kind: ListKind::Ordered,
                number,
                ..
            } if ctx.parsed[prev].indent == ctx.parsed[first].indent
                && ctx.parsed[prev].quotes == ctx.parsed[first].quotes
                && !ctx.fenced_line(prev) =>
            {
                Some(number)
            }
            _ => None,
        }
    } else {
        None
    };
    let mut number = match (above_number, ctx.parsed[first].leaf) {
        (Some(n), _) => n + 1,
        (
            None,
            Leaf::List {
                kind: ListKind::Ordered,
                number,
                ..
            },
        ) if !all_target => number,
        _ => 1,
    };
    let mut changes = Vec::new();
    // Next number per (indent, quote depth) group; returning to a
    // group continues its count.
    let mut group_numbers: Vec<((usize, usize), u64)> = Vec::new();
    for &line in work.iter().chain(extra.iter()) {
        let (head, body, parsed) = head_body(ctx, line);
        let is_extra = extra.contains(&line);
        let group = (parsed.indent, parsed.quotes);
        if kind == ListKind::Ordered {
            number = match group_numbers.iter().find(|(g, _)| *g == group) {
                Some((_, n)) => *n,
                None => {
                    let start = if group_numbers.is_empty() { number } else { 1 };
                    group_numbers.push((group, start));
                    start
                }
            };
        }
        let new_content = if all_target && !is_extra {
            format!("{head}{body}")
        } else {
            let marker = match kind {
                ListKind::Bullet => "- ".to_string(),
                ListKind::Task => {
                    let checked = matches!(
                        parsed.leaf,
                        Leaf::List {
                            kind: ListKind::Task,
                            checked: true,
                            ..
                        }
                    );
                    if checked {
                        "- [x] ".to_string()
                    } else {
                        "- [ ] ".to_string()
                    }
                }
                ListKind::Ordered => {
                    let marker = format!("{number}. ");
                    if let Some((_, n)) = group_numbers.iter_mut().find(|(g, _)| *g == group) {
                        *n = number + 1;
                    }
                    marker
                }
            };
            format!("{head}{marker}{body}")
        };
        let new_mark = new_content.len() - body.len();
        changes.push(LineChange {
            line,
            old_mark: parsed.content_start,
            new_mark,
            old_body_end: parsed.content_end,
            new_body_end: new_content.len(),
            new_content,
        });
    }
    line_edit(ctx, changes)
}

fn quote(ctx: &Ctx) -> Option<FormatEdit> {
    let targets = ctx.target_lines();
    if targets.is_empty() {
        return None;
    }
    let non_blank: Vec<usize> = targets
        .iter()
        .copied()
        .filter(|&l| !ctx.parsed[l].blank)
        .collect();
    let all_quoted = if non_blank.is_empty() {
        targets.iter().all(|&l| ctx.parsed[l].quotes > 0)
    } else {
        non_blank.iter().all(|&l| ctx.parsed[l].quotes > 0)
    };
    let mut changes = Vec::new();
    if all_quoted {
        for &line in &targets {
            let parsed = ctx.parsed[line];
            if parsed.quotes == 0 {
                continue;
            }
            let content = ctx.content(line);
            let new_content = format!(
                "{}{}",
                &content[..parsed.indent],
                &content[parsed.first_quote_end..]
            );
            changes.push(LineChange {
                line,
                old_mark: parsed.first_quote_end,
                new_mark: parsed.indent,
                old_body_end: content.len(),
                new_body_end: new_content.len(),
                new_content,
            });
        }
    } else {
        // Add one level to every non-blank line and to blank lines
        // between them, so the quote stays one block. A lone blank
        // line gets `> ` with the caret after it.
        let (lo, hi) = if non_blank.is_empty() {
            (targets[0], *targets.last().unwrap())
        } else {
            (non_blank[0], *non_blank.last().unwrap())
        };
        let lone = targets.len() == 1;
        for &line in &targets {
            if line < lo || line > hi {
                continue;
            }
            let parsed = ctx.parsed[line];
            let content = ctx.content(line);
            let new_content = if parsed.blank && !lone {
                format!("{}>", &content[..parsed.indent])
            } else if parsed.blank {
                format!("{}> ", &content[..parsed.indent])
            } else {
                format!(
                    "{}> {}",
                    &content[..parsed.indent],
                    &content[parsed.indent..]
                )
            };
            changes.push(LineChange {
                line,
                old_mark: parsed.indent,
                new_mark: parsed.indent + 2,
                old_body_end: content.len(),
                new_body_end: new_content.len(),
                new_content,
            });
        }
    }
    line_edit(ctx, changes)
}

// ------------------------------------------------------ inline commands

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inline {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Inline {
    fn marker(self) -> &'static str {
        match self {
            Inline::Bold => "**",
            Inline::Italic => "*",
            Inline::Strike => "~~",
            Inline::Code => "`",
        }
    }
}

/// One inline span from the markdown parse: full range including
/// markers, and the marker width on each side.
#[derive(Clone, Copy, Debug)]
struct Span {
    kind: Inline,
    start: usize,
    end: usize,
    width: usize,
}

impl Span {
    fn content_start(&self) -> usize {
        self.start + self.width
    }
    fn content_end(&self) -> usize {
        self.end - self.width
    }
}

#[derive(Clone, Copy, Debug)]
struct LinkSpan {
    image: bool,
    /// `[label](url)` form, where the address can be selected and
    /// unwrapped. Reference links (`[label][ref]`, `[label][]`)
    /// and autolinks (`<https://…>`) are links for active-state
    /// and no-nesting purposes, but pressing Link in one selects
    /// the reference/address instead of nesting a new link.
    inline_dest: bool,
    start: usize,
    end: usize,
    label_start: usize,
    label_end: usize,
    url_start: usize,
    url_end: usize,
}

#[derive(Default)]
struct Spans {
    inline: Vec<Span>,
    links: Vec<LinkSpan>,
}

/// Parse `text[start..end]` (a paragraph) and collect inline spans
/// with absolute offsets.
fn parse_spans(text: &str, start: usize, end: usize) -> Spans {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    let mut spans = Spans::default();
    for (event, range) in Parser::new_ext(&text[start..end], options).into_offset_iter() {
        let (s, e) = (start + range.start, start + range.end);
        match event {
            Event::Start(Tag::Strong) => spans.inline.push(Span {
                kind: Inline::Bold,
                start: s,
                end: e,
                width: 2,
            }),
            Event::Start(Tag::Emphasis) => spans.inline.push(Span {
                kind: Inline::Italic,
                start: s,
                end: e,
                width: 1,
            }),
            Event::Start(Tag::Strikethrough) => {
                // pulldown-cmark accepts single-tilde `~x~` too;
                // assuming width 2 there deletes the content on
                // toggle. Measure the marker run like code spans.
                let width = text[s..e]
                    .bytes()
                    .take_while(|b| *b == b'~')
                    .count()
                    .clamp(1, 2);
                spans.inline.push(Span {
                    kind: Inline::Strike,
                    start: s,
                    end: e,
                    width,
                });
            }
            Event::Code(_) => {
                let width = text[s..e].bytes().take_while(|b| *b == b'`').count();
                spans.inline.push(Span {
                    kind: Inline::Code,
                    start: s,
                    end: e,
                    width,
                });
            }
            Event::Start(Tag::Link { .. }) => {
                if let Some(link) = parse_link_span(text, s, e, false) {
                    spans.links.push(link);
                }
            }
            Event::Start(Tag::Image { .. }) => {
                if let Some(link) = parse_link_span(text, s, e, true) {
                    spans.links.push(link);
                }
            }
            _ => {}
        }
    }
    scan_reference_links(text, start, end, &mut spans);
    spans
}

/// The matching `]` for a label starting at `from` (labels may
/// hold nested brackets), before `end`.
fn label_close(text: &str, from: usize, end: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut i = from;
    while i < end {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => depth += 1,
            b']' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Split a link into its parts: `[label](url)`, `![label](url)`,
/// reference forms `[label][ref]` / `[label][]` / shortcut
/// `[label]`, and autolinks `<https://…>` / `<a@b.c>`. The parser
/// already proved the shape for the ones it reports; the
/// reference/autolink fallback scan below proves its own.
fn parse_link_span(text: &str, start: usize, end: usize, image: bool) -> Option<LinkSpan> {
    let inner = &text[start..end];
    // Autolink: the whole span is the address.
    if !image && inner.starts_with('<') && inner.ends_with('>') && inner.len() > 2 {
        let addr = &inner[1..inner.len() - 1];
        if !addr.chars().any(|c| c.is_whitespace()) && (addr.contains(':') || addr.contains('@')) {
            return Some(LinkSpan {
                image,
                inline_dest: false,
                start,
                end,
                label_start: start + 1,
                label_end: end - 1,
                url_start: start + 1,
                url_end: end - 1,
            });
        }
        return None;
    }
    let label_start = start + if image { 2 } else { 1 };
    if label_start > end {
        return None;
    }
    let label_end = label_close(text, label_start, end)?;
    // Reference form: `[label][ref]` or collapsed `[label][]`.
    if text[label_end..end].starts_with("][") {
        let ref_start = label_end + 2;
        let ref_end = label_close(text, ref_start, end)?;
        return Some(LinkSpan {
            image,
            inline_dest: false,
            start,
            end,
            label_start,
            label_end,
            url_start: ref_start,
            url_end: ref_end,
        });
    }
    // Shortcut reference: `[label]` alone, parser-proved.
    if label_end + 1 == end {
        return Some(LinkSpan {
            image,
            inline_dest: false,
            start,
            end,
            label_start,
            label_end,
            url_start: label_start,
            url_end: label_end,
        });
    }
    // `](` then the address, maybe in <...>, maybe with a title.
    let mut url_start = label_end + 2;
    if url_start > end || !text[label_end..].starts_with("](") {
        return None;
    }
    while url_start < end && matches!(text.as_bytes()[url_start], b' ' | b'\t' | b'\n') {
        url_start += 1;
    }
    let url_end = if url_start < end && text.as_bytes()[url_start] == b'<' {
        url_start += 1;
        text[url_start..end].find('>')? + url_start
    } else {
        let mut j = url_start;
        let mut parens = 0i32;
        while j < end {
            match text.as_bytes()[j] {
                b'\\' => j += 1,
                b'(' => parens += 1,
                b')' => {
                    if parens == 0 {
                        break;
                    }
                    parens -= 1;
                }
                b' ' | b'\t' | b'\n' => break,
                _ => {}
            }
            j += 1;
        }
        j
    };
    Some(LinkSpan {
        image,
        inline_dest: true,
        start,
        end,
        label_start,
        label_end,
        url_start,
        url_end,
    })
}

/// Reference links and autolinks the paragraph parse cannot see:
/// a reference definition may live in another paragraph, so
/// `[label][ref]` here is plain text to pulldown-cmark, and
/// pressing Link inside it used to nest a second link in the
/// label. Scan for the shapes directly, skipping code spans,
/// escapes, and spans the parser already reported.
fn scan_reference_links(text: &str, start: usize, end: usize, spans: &mut Spans) {
    let bytes = text.as_bytes();
    let taken = |spans: &Spans, a: usize, b: usize| {
        spans.links.iter().any(|l| a < l.end && b > l.start)
            || spans
                .inline
                .iter()
                .any(|s| s.kind == Inline::Code && a < s.end && b > s.start)
    };
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'\\' => i += 2,
            b'<' => {
                // Autolink candidate: <scheme:…> or <a@b.c>.
                if let Some(close) = text[i..end].find('>').map(|j| i + j)
                    && let Some(link) = parse_link_span(text, i, close + 1, false)
                    && !taken(spans, i, close + 1)
                {
                    spans.links.push(link);
                    i = close + 1;
                } else {
                    i += 1;
                }
            }
            b'[' | b'!' => {
                let image = bytes[i] == b'!';
                let open = if image { i + 1 } else { i };
                if open < end && bytes[open] == b'[' {
                    let label_start = open + 1;
                    if let Some(label_end) = label_close(text, label_start, end)
                        && text[label_end..end].starts_with("][")
                        && let Some(ref_end) = label_close(text, label_end + 2, end)
                    {
                        let span_end = ref_end + 1;
                        if !taken(spans, i, span_end)
                            && let Some(link) = parse_link_span(text, i, span_end, image)
                        {
                            spans.links.push(link);
                        }
                        i = span_end;
                        continue;
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// A set of small replacements (delete `len` bytes at `pos`, insert
/// text there) built into one edit. Offsets map through them.
#[derive(Default)]
struct Ops {
    ops: Vec<(usize, usize, String)>,
}

impl Ops {
    fn insert(&mut self, pos: usize, text: &str) {
        self.ops.push((pos, 0, text.to_string()));
    }
    fn delete(&mut self, pos: usize, len: usize) {
        self.ops.push((pos, len, String::new()));
    }

    /// Build the edit over the smallest region the ops touch.
    /// `anchor`/`caret` are old offsets; `anchor_is_start` says which
    /// end of the selection each is, for insertion-at-the-edge bias:
    /// a marker inserted at the selection start lands outside the
    /// selection, one at the end lands outside too.
    fn build(mut self, text: &str, anchor: usize, caret: usize) -> Option<FormatEdit> {
        if self.ops.is_empty() {
            return None;
        }
        self.ops.sort_by_key(|(pos, _, _)| *pos);
        self.ops.dedup();
        // An insertion and a deletion at the same place (wrapping a
        // piece whose own markers come off) merge into one replace.
        let mut merged: Vec<(usize, usize, String)> = Vec::new();
        for (pos, len, text_insert) in self.ops.drain(..) {
            if let Some(last) = merged.last_mut()
                && last.0 == pos
            {
                last.1 = last.1.max(len);
                last.2.push_str(&text_insert);
            } else {
                merged.push((pos, len, text_insert));
            }
        }
        self.ops = merged;
        // Apply the first-wins overlap rule once, before both edit
        // construction and offset mapping, so a skipped op cannot
        // skew the anchor/caret delta.
        let mut applied = Vec::new();
        let mut applied_end = self.ops.first().unwrap().0;
        for op in self.ops.drain(..) {
            if op.0 < applied_end {
                continue;
            }
            applied_end = op.0 + op.1;
            applied.push(op);
        }
        self.ops = applied;
        let start = self.ops.first().unwrap().0;
        let end = self
            .ops
            .iter()
            .map(|(pos, len, _)| pos + len)
            .max()
            .unwrap();
        let mut insert = String::new();
        let mut at = start;
        for (pos, len, text_insert) in &self.ops {
            if *pos < at {
                continue; // overlapping op: the first one wins
            }
            insert.push_str(&text[at..*pos]);
            insert.push_str(text_insert);
            at = pos + len;
        }
        insert.push_str(&text[at..end]);
        let map = |pos: usize, is_start: bool| -> usize {
            let mut delta: i64 = 0;
            for (op_pos, len, text_insert) in &self.ops {
                if *op_pos < pos && pos < *op_pos + *len {
                    // Inside a deleted stretch: clamp to its start.
                    return (*op_pos as i64 + delta).max(0) as usize;
                }
                if *op_pos < pos {
                    delta += text_insert.len() as i64 - *len as i64;
                } else if *op_pos == pos && is_start {
                    // A marker inserted at the selection start lands
                    // outside the selection.
                    delta += text_insert.len() as i64;
                }
            }
            (pos as i64 + delta).max(0) as usize
        };
        Some(FormatEdit {
            start,
            end,
            insert,
            anchor: map(anchor, anchor <= caret),
            caret: map(caret, caret < anchor),
        })
    }
}

/// The pieces of the selection an inline command wraps: per line,
/// trimmed of surrounding spaces, with consecutive plain lines merged
/// into one piece (a paragraph wraps as one; list, heading and quote
/// lines wrap their own text so their markers stay outside).
fn inline_units(ctx: &Ctx) -> Vec<(usize, usize)> {
    let mut units: Vec<(usize, usize, bool)> = Vec::new(); // (start, end, plain)
    for line in ctx.first..=ctx.last {
        if ctx.fenced_line(line) {
            continue;
        }
        let l = &ctx.lines[line];
        let parsed = ctx.parsed[line];
        let mut s = ctx
            .sel_start
            .max(l.start + parsed.content_start.min(l.content_end - l.start));
        let mut e = ctx.sel_end.min(l.content_end);
        if s > e {
            continue;
        }
        // Spaces stay outside the markers.
        while s < e && matches!(ctx.text.as_bytes()[s], b' ' | b'\t') {
            s += 1;
        }
        while e > s && matches!(ctx.text.as_bytes()[e - 1], b' ' | b'\t') {
            e -= 1;
        }
        if s >= e {
            continue;
        }
        let plain = matches!(parsed.leaf, Leaf::Plain) && parsed.quotes == 0;
        // Merge with the previous piece when both are plain lines and
        // the selection covers everything between them.
        if plain
            && let Some(prev) = units.last_mut()
            && prev.2
            && ctx.sel_start <= prev.0
            && ctx.text[prev.1..s].matches('\n').count() == 1
            && ctx.text[prev.1..s].trim().is_empty()
        {
            prev.1 = e;
            continue;
        }
        units.push((s, e, plain));
    }
    units.into_iter().map(|(s, e, _)| (s, e)).collect()
}

/// Is every non-space character of `unit` inside a span of this kind?
fn unit_formatted(spans: &[Span], kind: Inline, text: &str, unit: (usize, usize)) -> bool {
    let mut any = false;
    for (offset, ch) in text[unit.0..unit.1].char_indices() {
        if ch.is_whitespace() {
            continue;
        }
        let pos = unit.0 + offset;
        if spans
            .iter()
            .any(|s| s.kind == kind && pos >= s.start && pos < s.end)
        {
            any = true;
        } else {
            return false;
        }
    }
    any
}

fn inline_active(ctx: &Ctx, spans: &Spans, kind: Inline) -> bool {
    if ctx.in_fence() {
        return false;
    }
    if ctx.sel_start == ctx.sel_end {
        return spans
            .inline
            .iter()
            .any(|s| s.kind == kind && ctx.sel_start > s.start && ctx.sel_start < s.end);
    }
    let units = inline_units(ctx);
    !units.is_empty()
        && units
            .iter()
            .all(|&u| unit_formatted(&spans.inline, kind, ctx.text, u))
}

fn inline(ctx: &Ctx, kind: Inline) -> Option<FormatEdit> {
    if ctx.in_fence() {
        return None;
    }
    let spans = ctx.spans();
    // Inside a link address or image path, markers would break it.
    if spans
        .links
        .iter()
        .any(|l| ctx.sel_start >= l.url_start && ctx.sel_end <= l.url_end && ctx.sel_start < l.end)
    {
        return None;
    }
    // Inside a code span, other inline commands do nothing; the
    // markers would be literal text there.
    if kind != Inline::Code {
        let in_code = spans.inline.iter().any(|s| {
            s.kind == Inline::Code
                && ctx.sel_start >= s.content_start()
                && ctx.sel_end <= s.content_end()
                && ctx.sel_start < s.end
                && ctx.sel_end > s.start
        });
        if in_code {
            return None;
        }
    }
    if ctx.sel_start == ctx.sel_end {
        let caret = ctx.sel_start;
        // Caret inside a span of this kind: take the markers off.
        if let Some(span) = spans
            .inline
            .iter()
            .filter(|s| s.kind == kind && caret > s.start && caret < s.end)
            .min_by_key(|s| s.end - s.start)
        {
            let mut ops = Ops::default();
            ops.delete(span.start, span.width);
            ops.delete(span.content_end(), span.width);
            let new_caret = caret
                .saturating_sub(span.width)
                .clamp(span.start, span.content_end() - span.width);
            let mut edit = ops.build(ctx.text, caret, caret)?;
            edit.anchor = new_caret;
            edit.caret = new_caret;
            return Some(edit);
        }
        // Caret in a word: wrap the word, caret keeps its place in it.
        let (word_start, word_end) = crate::textedit::buffer::word_range(ctx.text, caret);
        let word = &ctx.text[word_start..word_end];
        if !word.is_empty()
            && word.chars().all(|c| c.is_alphanumeric() || c == '_')
            && caret >= word_start
            && caret <= word_end
        {
            let (open, close) = inline_markers(kind, word);
            let mut ops = Ops::default();
            ops.insert(word_start, &open);
            ops.insert(word_end, &close);
            let mut edit = ops.build(ctx.text, caret, caret)?;
            edit.anchor = caret + open.len();
            edit.caret = edit.anchor;
            return Some(edit);
        }
        // Nowhere to wrap: an empty pair, caret inside, ready to type.
        let (open, close) = inline_markers(kind, "");
        let mut ops = Ops::default();
        ops.insert(caret, &format!("{open}{close}"));
        let mut edit = ops.build(ctx.text, caret, caret)?;
        edit.anchor = caret + open.len();
        edit.caret = edit.anchor;
        return Some(edit);
    }
    let units = inline_units(ctx);
    if units.is_empty() {
        return None;
    }
    let all_formatted = units
        .iter()
        .all(|&u| unit_formatted(&spans.inline, kind, ctx.text, u));
    let mut ops = Ops::default();
    if all_formatted {
        // Take this kind off: whole spans lose their markers; a span
        // the selection only partly covers splits around it.
        for span in spans.inline.iter().filter(|s| s.kind == kind) {
            let touched: Vec<(usize, usize)> = units
                .iter()
                .copied()
                .filter(|u| u.0 < span.end && u.1 > span.start)
                .collect();
            if touched.is_empty() {
                continue;
            }
            let mut cover_start = touched.iter().map(|u| u.0).min().unwrap();
            let mut cover_end = touched.iter().map(|u| u.1).max().unwrap();
            // A nested span around the selection (the strong inside
            // ***text***) counts as covered whole, so toggling the
            // outer kind removes only the outer markers.
            loop {
                let mut grew = false;
                for other in &spans.inline {
                    if other.start >= span.content_start()
                        && other.end <= span.content_end()
                        && other.start < cover_start
                        && other.end > cover_end
                    {
                        cover_start = other.start;
                        cover_end = other.end;
                        grew = true;
                    }
                }
                if !grew {
                    break;
                }
            }
            if cover_start <= span.content_start() && cover_end >= span.content_end() {
                ops.delete(span.start, span.width);
                ops.delete(span.content_end(), span.width);
            } else {
                let marker_text = &ctx.text[span.start..span.content_start()];
                if cover_start > span.content_start() {
                    // Close before any spaces, so the marker hugs text.
                    let mut at = cover_start;
                    while at > span.content_start()
                        && matches!(ctx.text.as_bytes()[at - 1], b' ' | b'\t')
                    {
                        at -= 1;
                    }
                    ops.insert(at, marker_text);
                } else {
                    ops.delete(span.start, span.width);
                }
                if cover_end < span.content_end() {
                    let mut at = cover_end;
                    while at < span.content_end() && matches!(ctx.text.as_bytes()[at], b' ' | b'\t')
                    {
                        at += 1;
                    }
                    ops.insert(at, marker_text);
                } else {
                    ops.delete(span.content_end(), span.width);
                }
            }
        }
    } else {
        for &unit in &units {
            // Normalise: markers of this kind already inside come
            // off, then the whole piece wraps once. Code keeps its
            // inner backticks; a longer fence wraps them.
            if kind != Inline::Code {
                for span in spans
                    .inline
                    .iter()
                    .filter(|s| s.kind == kind && s.start >= unit.0 && s.end <= unit.1)
                {
                    ops.delete(span.start, span.width);
                    ops.delete(span.content_end(), span.width);
                }
            }
            let (open, close) = inline_markers(kind, &ctx.text[unit.0..unit.1]);
            ops.insert(unit.0, &open);
            ops.insert(unit.1, &close);
        }
    }
    // The selection lands on the inner text of the first..last piece.
    let first = units.first().unwrap().0;
    let last = units.last().unwrap().1;
    ops.build(ctx.text, first, last)
}

/// Opening and closing markers for wrapping `content`. Code uses a
/// fence longer than any backtick run inside, padded with spaces
/// when the content itself starts or ends with a backtick.
fn inline_markers(kind: Inline, content: &str) -> (String, String) {
    if kind != Inline::Code {
        let m = kind.marker().to_string();
        return (m.clone(), m);
    }
    let longest = content
        .split(|c| c != '`')
        .map(|run| run.len())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    if content.starts_with('`') || content.ends_with('`') {
        (format!("{fence} "), format!(" {fence}"))
    } else {
        (fence.clone(), fence)
    }
}

// ------------------------------------------------------------ link/image

fn looks_like_url(s: &str) -> bool {
    if s.is_empty() || s.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    if s.contains("://") || s.starts_with("mailto:") {
        return true;
    }
    let host = s.split('/').next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    match host.rsplit_once('.') {
        Some((_, tld)) => {
            tld.len() >= 2
                && tld.chars().all(|c| c.is_ascii_alphabetic())
                // Every label nonempty, alphanumeric at both ends,
                // hyphens only inside: no "example..com", no
                // ".example.com", no "-example.com".
                && host.split('.').all(|label| {
                    let bytes = label.as_bytes();
                    !bytes.is_empty()
                        && bytes[0].is_ascii_alphanumeric()
                        && bytes[bytes.len() - 1].is_ascii_alphanumeric()
                        && bytes
                            .iter()
                            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
                })
        }
        None => false,
    }
}

fn link(ctx: &Ctx, image: bool) -> Option<FormatEdit> {
    if ctx.in_fence() {
        return None;
    }
    let spans = ctx.spans();
    // Inside a code span a link would be literal text.
    if spans.inline.iter().any(|s| {
        s.kind == Inline::Code
            && ctx.sel_start >= s.content_start()
            && ctx.sel_end <= s.content_end()
            && ctx.sel_start < s.end
            && ctx.sel_end > s.start
    }) {
        return None;
    }
    // Already in a link or image: never nest. Same kind selects the
    // address for editing (pressing again with the address selected
    // unwraps to the label); the other kind flips the `!`.
    if let Some(found) = spans
        .links
        .iter()
        .find(|l| ctx.sel_start >= l.start && ctx.sel_end <= l.end && ctx.touches(l.start, l.end))
    {
        if found.image != image {
            // An autolink has no label to flip into an image.
            if !found.inline_dest && ctx.text[found.start..].starts_with('<') {
                return None;
            }
            let mut ops = Ops::default();
            if image {
                ops.insert(found.start, "!");
            } else {
                ops.delete(found.start, 1);
            }
            let shift = if image { 1 } else { 0 };
            let mut edit = ops.build(ctx.text, ctx.sel_start, ctx.sel_end)?;
            edit.anchor = found.url_start + shift - if image { 0 } else { 1 };
            edit.caret = found.url_end + shift - if image { 0 } else { 1 };
            return Some(edit);
        }
        if ctx.sel_start == found.url_start && ctx.sel_end == found.url_end {
            // Unwrap to the label text.
            let label = ctx.text[found.label_start..found.label_end].to_string();
            return Some(FormatEdit {
                start: found.start,
                end: found.end,
                anchor: found.start,
                caret: found.start + label.len(),
                insert: label,
            });
        }
        // Select the address; no text changes.
        return Some(FormatEdit {
            start: ctx.sel_start,
            end: ctx.sel_start,
            insert: String::new(),
            anchor: found.url_start,
            caret: found.url_end,
        });
    }
    if ctx.sel_start == ctx.sel_end {
        // Placeholder, with the part to type over selected: the
        // address for a link, the path for an image.
        let (insert, select) = if image {
            ("![alt text](image.png)", (12, 21))
        } else {
            ("[link text](https://)", (12, 20))
        };
        return Some(FormatEdit {
            start: ctx.sel_start,
            end: ctx.sel_start,
            anchor: ctx.sel_start + select.0,
            caret: ctx.sel_start + select.1,
            insert: insert.to_string(),
        });
    }
    let selected = &ctx.text[ctx.sel_start..ctx.sel_end];
    let label = selected.replace('[', "\\[").replace(']', "\\]");
    if image {
        let insert = format!("![{label}](image.png)");
        let path_start = ctx.sel_start + label.len() + 4;
        return Some(FormatEdit {
            start: ctx.sel_start,
            end: ctx.sel_end,
            anchor: path_start,
            caret: path_start + "image.png".len(),
            insert,
        });
    }
    if looks_like_url(selected.trim()) && selected.trim() == selected {
        let url = if selected.starts_with("www.") {
            format!("https://{selected}")
        } else if selected.contains("://") || selected.starts_with("mailto:") {
            selected.to_string()
        } else {
            format!("https://{selected}")
        };
        let insert = format!("[{label}]({url})");
        let url_start = ctx.sel_start + label.len() + 3;
        return Some(FormatEdit {
            start: ctx.sel_start,
            end: ctx.sel_end,
            anchor: url_start,
            caret: url_start + url.len(),
            insert,
        });
    }
    let insert = format!("[{label}](https://)");
    let url_start = ctx.sel_start + label.len() + 3;
    Some(FormatEdit {
        start: ctx.sel_start,
        end: ctx.sel_end,
        anchor: url_start,
        caret: url_start + "https://".len(),
        insert,
    })
}

// ------------------------------------------------------------- code block

fn code_block(ctx: &Ctx) -> Option<FormatEdit> {
    // Inside a fenced block: take the fences off, keep the code.
    if let Some(fence) = ctx.touched_fence() {
        let open = &ctx.lines[fence.open];
        let inner_start = open.next_start.min(ctx.text.len());
        let (inner_end, region_end) = match fence.close {
            Some(close) => (ctx.lines[close].start, ctx.lines[close].content_end),
            None => (ctx.text.len(), ctx.text.len()),
        };
        let mut inner = &ctx.text[inner_start..inner_end];
        // A closed fence owns the inner text's final break (the
        // closing fence line follows it). Without a closing fence,
        // that break is the note's own final break and must stay.
        if fence.close.is_some()
            && let Some(stripped) = inner.strip_suffix('\n')
        {
            inner = stripped.strip_suffix('\r').unwrap_or(stripped);
        }
        let caret_in_inner = ctx.sel_start.clamp(inner_start, inner_start + inner.len());
        let (anchor, caret) = if ctx.sel_start == ctx.sel_end {
            let at = open.start + (caret_in_inner - inner_start);
            (at, at)
        } else {
            (open.start, open.start + inner.len())
        };
        return Some(FormatEdit {
            start: open.start,
            end: region_end,
            insert: inner.to_string(),
            anchor,
            caret,
        });
    }
    // Wrap the selection (or the current line, or nothing) in fences
    // on their own lines, with a blank line around the block.
    let (inner, replace_start, replace_end) = if ctx.sel_start != ctx.sel_end {
        let mut inner = &ctx.text[ctx.sel_start..ctx.sel_end];
        if let Some(stripped) = inner.strip_suffix('\n') {
            inner = stripped.strip_suffix('\r').unwrap_or(stripped);
        }
        (inner.to_string(), ctx.sel_start, ctx.sel_end)
    } else {
        let line = ctx.first;
        let parsed = ctx.parsed[line];
        if parsed.blank {
            (
                String::new(),
                ctx.lines[line].start,
                ctx.lines[line].content_end,
            )
        } else {
            // The whole line becomes the code.
            (
                ctx.content(line).to_string(),
                ctx.lines[line].start,
                ctx.lines[line].content_end,
            )
        }
    };
    let eol = ctx.eol;
    let before = &ctx.text[..replace_start];
    let after = &ctx.text[replace_end..];
    let lead: String =
        if before.is_empty() || before.ends_with("\n\n") || before.ends_with("\r\n\r\n") {
            String::new()
        } else if before.ends_with('\n') {
            // At a line start: one blank line before the fence, unless
            // the line above is already blank (handled above) — but a
            // single break after a blank-ish line still needs none.
            let prev_line_blank = {
                let upto = before.trim_end_matches(['\n', '\r']);
                upto.rsplit('\n')
                    .next()
                    .is_some_and(|l| l.trim().is_empty())
            };
            if prev_line_blank {
                String::new()
            } else {
                eol.to_string()
            }
        } else {
            // Mid-line: the fence starts on its own line, blank above.
            if before.trim_end().is_empty() {
                eol.to_string()
            } else {
                format!("{eol}{eol}")
            }
        };
    let trail: String =
        if after.is_empty() || after.starts_with("\n\n") || after.starts_with("\r\n\r\n") {
            String::new()
        } else if after.starts_with('\n') || after.starts_with("\r\n") {
            let rest = after.trim_start_matches(['\n', '\r']);
            let next_line_blank = rest.split('\n').next().is_some_and(|l| l.trim().is_empty());
            if next_line_blank {
                String::new()
            } else {
                eol.to_string()
            }
        } else if after.trim().is_empty() {
            String::new()
        } else {
            // Mid-line text follows: blank line, then it continues.
            format!("{eol}{eol}")
        };
    // A fence longer than any backtick run starting a line inside.
    let longest = inner
        .lines()
        .map(|l| l.trim_start().bytes().take_while(|b| *b == b'`').count())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let insert = format!("{lead}{fence}{eol}{inner}{eol}{fence}{trail}");
    let inner_at = replace_start + lead.len() + fence.len() + eol.len();
    Some(FormatEdit {
        start: replace_start,
        end: replace_end,
        anchor: inner_at,
        caret: inner_at + inner.len(),
        insert,
    })
}

// ------------------------------------------------------------------ rule

fn rule(ctx: &Ctx) -> Option<FormatEdit> {
    if ctx.in_fence() {
        return None;
    }
    let eol = ctx.eol;
    // A lone blank line becomes the rule itself.
    if ctx.first == ctx.last && ctx.parsed[ctx.first].blank {
        let line = &ctx.lines[ctx.first];
        let head = &ctx.text[line.start..line.start + ctx.parsed[ctx.first].quote_end];
        // The break already after this line makes the blank line
        // below the rule; at the end of the note both breaks are
        // inserted. Either way the caret sits on the empty line
        // after the rule.
        let insert = if line.content_end < ctx.text.len() {
            format!("{head}---{eol}")
        } else {
            format!("{head}---{eol}{eol}")
        };
        let caret = line.start + insert.len();
        return Some(FormatEdit {
            start: line.start,
            end: line.content_end,
            anchor: caret,
            caret,
            insert,
        });
    }
    // Otherwise the rule goes below the last touched line, blank
    // lines around it (a `---` right under text would read as a
    // heading underline), caret on the empty line after it. The
    // selection's text is never deleted.
    let last = &ctx.lines[ctx.last];
    let has_next = ctx.last + 1 < ctx.lines.len();
    let next_blank = has_next && ctx.parsed[ctx.last + 1].blank;
    // The break already after this line ends the rule line; what is
    // inserted supplies the blank line above it and, when text
    // follows directly, the blank line below it too.
    let (insert, caret) = if !has_next {
        let insert = format!("{eol}{eol}---{eol}{eol}");
        let caret = last.content_end + insert.len();
        (insert, caret)
    } else if next_blank {
        let insert = format!("{eol}{eol}---");
        let break_len = ctx.lines[ctx.last + 1].start - last.content_end;
        let caret = last.content_end + insert.len() + break_len;
        (insert, caret)
    } else {
        let insert = format!("{eol}{eol}---{eol}");
        let caret = last.content_end + insert.len();
        (insert, caret)
    };
    Some(FormatEdit {
        start: last.content_end,
        end: last.content_end,
        anchor: caret,
        caret,
        insert,
    })
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a command; returns (new text, anchor, caret).
    fn run(text: &str, anchor: usize, caret: usize, cmd: Command) -> (String, usize, usize) {
        let edit = apply_command(text, anchor, caret, cmd)
            .unwrap_or_else(|| panic!("{cmd:?} on {text:?} did nothing"));
        (edit.apply(text), edit.anchor, edit.caret)
    }

    fn run_none(text: &str, anchor: usize, caret: usize, cmd: Command) {
        assert_eq!(
            apply_command(text, anchor, caret, cmd),
            None,
            "{cmd:?} on {text:?} should do nothing"
        );
    }

    /// Selected text after the command.
    fn selected(text: &str, anchor: usize, caret: usize) -> &str {
        &text[anchor.min(caret)..anchor.max(caret)]
    }

    // The reported bug: H1 pressed again and again stacked markers.
    #[test]
    fn heading_pressed_five_times_never_stacks() {
        let mut text = "hello".to_string();
        let (mut anchor, mut caret) = (2, 2);
        let mut seen = Vec::new();
        for _ in 0..5 {
            let (t, a, c) = run(&text, anchor, caret, Command::Heading(1));
            text = t;
            anchor = a;
            caret = c;
            seen.push(text.clone());
        }
        assert_eq!(seen, ["# hello", "hello", "# hello", "hello", "# hello"]);
    }

    #[test]
    fn already_stacked_markers_peel_off_one_layer_at_a_time() {
        // Text the old toolbar produced: each press removes one
        // layer, nothing ever adds another.
        let mut text = "# # # # # hello".to_string();
        for expected in [
            "# # # # hello",
            "# # # hello",
            "# # hello",
            "# hello",
            "hello",
        ] {
            text = run(&text, text.len(), text.len(), Command::Heading(1)).0;
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn heading_toggle_switch_and_levels() {
        assert_eq!(run("text", 0, 0, Command::Heading(2)).0, "## text");
        assert_eq!(run("## text", 3, 3, Command::Heading(2)).0, "text");
        assert_eq!(run("## text", 3, 3, Command::Heading(1)).0, "# text");
        assert_eq!(run("#### text", 5, 5, Command::Heading(3)).0, "### text");
        assert_eq!(run("###### text", 7, 7, Command::Paragraph).0, "text");
        // Closing hashes are decoration and go with the heading.
        assert_eq!(run("## text ##", 3, 3, Command::Heading(2)).0, "text");
        assert_eq!(run("## text ##", 3, 3, Command::Heading(1)).0, "# text");
        // Indent is kept.
        assert_eq!(run("  text", 2, 2, Command::Heading(1)).0, "  # text");
        assert_eq!(run("  # text", 4, 4, Command::Heading(1)).0, "  text");
        // No space after hashes is not a heading; it becomes one.
        assert_eq!(run("#text", 1, 1, Command::Heading(1)).0, "# #text");
        // A list item becomes a heading, marker replaced.
        assert_eq!(run("- item", 2, 2, Command::Heading(1)).0, "# item");
        assert_eq!(run("- [x] done", 6, 6, Command::Heading(2)).0, "## done");
        // Inside a quote the heading toggles inside the quote.
        assert_eq!(run("> text", 2, 2, Command::Heading(1)).0, "> # text");
        assert_eq!(run("> # text", 4, 4, Command::Heading(1)).0, "> text");
        assert_eq!(run("> > text", 4, 4, Command::Heading(3)).0, "> > ### text");
    }

    #[test]
    fn heading_empty_line_and_caret_mapping() {
        let (t, a, c) = run("", 0, 0, Command::Heading(1));
        assert_eq!((t.as_str(), a, c), ("# ", 2, 2));
        let (t, a, c) = run(&t, a, c, Command::Heading(1));
        assert_eq!((t.as_str(), a, c), ("", 0, 0));
        // Caret in the text keeps its place in the text.
        let (t, _, c) = run("hello", 2, 2, Command::Heading(1));
        assert_eq!((t.as_str(), c), ("# hello", 4));
        // Caret inside the removed prefix clamps to the text start.
        let (t, _, c) = run("# hello", 1, 1, Command::Heading(1));
        assert_eq!((t.as_str(), c), ("hello", 0));
    }

    #[test]
    fn heading_multi_line() {
        let text = "one\n\ntwo\nthree";
        // Blank lines stay untouched; mixed lines all become H2.
        let (t, a, c) = run(text, 0, text.len(), Command::Heading(2));
        assert_eq!(t, "## one\n\n## two\n## three");
        assert_eq!(selected(&t, a, c), "one\n\n## two\n## three");
        // All already H2: all come off.
        let (t, _, _) = run(&t, 0, t.len(), Command::Heading(2));
        assert_eq!(t, text);
        // Selection ending at a line start excludes that line.
        let (t, _, _) = run("one\ntwo", 0, 4, Command::Heading(1));
        assert_eq!(t, "# one\ntwo");
        // Mixed levels: set all to the pressed level.
        let (t, _, _) = run("# one\n## two", 0, 11, Command::Heading(1));
        assert_eq!(t, "# one\n# two");
    }

    #[test]
    fn bold_italic_strike_toggle() {
        // Selection wraps, inner text stays selected; again unwraps.
        let (t, a, c) = run("hello world", 0, 5, Command::Bold);
        assert_eq!(t, "**hello** world");
        assert_eq!(selected(&t, a, c), "hello");
        let (t, a, c) = run(&t, a, c, Command::Bold);
        assert_eq!(t, "hello world");
        assert_eq!(selected(&t, a, c), "hello");
        // Selection including the markers unwraps too.
        assert_eq!(run("**hello**", 0, 9, Command::Bold).0, "hello");
        assert_eq!(run("__hello__", 2, 7, Command::Bold).0, "hello");
        assert_eq!(run("_hello_", 1, 6, Command::Italic).0, "hello");
        assert_eq!(run("~~hello~~", 2, 7, Command::Strike).0, "hello");
        // Caret inside a span unwraps, caret keeps its place.
        let (t, _, c) = run("a **bold** b", 5, 5, Command::Bold);
        assert_eq!((t.as_str(), c), ("a bold b", 3));
        // Caret in a plain word wraps the word.
        let (t, _, c) = run("hello world", 2, 2, Command::Italic);
        assert_eq!((t.as_str(), c), ("*hello* world", 3));
        // Caret on whitespace inserts an empty pair.
        let (t, _, c) = run("a  b", 2, 2, Command::Bold);
        assert_eq!((t.as_str(), c), ("a **** b", 4));
        let (t, _, c) = run("", 0, 0, Command::Strike);
        assert_eq!((t.as_str(), c), ("~~~~", 2));
        // Surrounding spaces stay outside the markers.
        let (t, a, c) = run("a hello b", 1, 8, Command::Bold);
        assert_eq!(t, "a **hello** b");
        assert_eq!(selected(&t, a, c), "hello");
    }

    #[test]
    fn bold_italic_combined_spans() {
        // *** is both: toggling one leaves the other.
        assert_eq!(run("***x***", 3, 4, Command::Bold).0, "*x*");
        assert_eq!(run("***x***", 3, 4, Command::Italic).0, "**x**");
        // Bold on italic (and the reverse) combines.
        assert_eq!(run("*x*", 1, 2, Command::Bold).0, "***x***");
        assert_eq!(run("**x**", 2, 3, Command::Italic).0, "***x***");
        assert_eq!(run("*x*", 0, 3, Command::Bold).0, "***x***");
        // Nested: italic inside bold toggles alone.
        assert_eq!(run("**a *b* c**", 5, 6, Command::Italic).0, "**a b c**");
        // Toggling part of a run splits it around the selection.
        assert_eq!(run("**a *b* c**", 2, 3, Command::Bold).0, "a ***b* c**");
    }

    #[test]
    fn inline_partial_selection() {
        // Part of a bold run toggles off by splitting the run.
        assert_eq!(run("**abcdef**", 4, 6, Command::Bold).0, "**ab**cd**ef**");
        assert_eq!(run("**abcdef**", 2, 4, Command::Bold).0, "ab**cdef**");
        // Mixed selection: apply everywhere, inner markers normalised.
        assert_eq!(run("a **b** c", 0, 9, Command::Bold).0, "**a b c**");
        // Two bold pieces with a plain gap: not all formatted.
        assert_eq!(
            run("**a** and **b**", 0, 15, Command::Bold).0,
            "**a and b**"
        );
        // Everything formatted (markers inside the selection): off.
        assert_eq!(run("**a** **b**", 0, 11, Command::Bold).0, "a b");
    }

    #[test]
    fn inline_multi_line_and_blank_lines() {
        // A plain paragraph wraps as one span.
        assert_eq!(run("one\ntwo", 0, 7, Command::Bold).0, "**one\ntwo**");
        // Never across a blank line: each paragraph wraps alone.
        assert_eq!(
            run("one\n\ntwo", 0, 8, Command::Bold).0,
            "**one**\n\n**two**"
        );
        // List and heading lines wrap their text, markers outside.
        assert_eq!(
            run("- one\n- two", 0, 11, Command::Bold).0,
            "- **one**\n- **two**"
        );
        assert_eq!(run("# title", 0, 7, Command::Bold).0, "# **title**");
        assert_eq!(run("> quote", 0, 7, Command::Italic).0, "> *quote*");
        // And back off again.
        assert_eq!(
            run("- **one**\n- **two**", 0, 19, Command::Bold).0,
            "- one\n- two"
        );
    }

    #[test]
    fn code_span_toggle() {
        let (t, a, c) = run("run it", 0, 3, Command::Code);
        assert_eq!(t, "`run` it");
        assert_eq!(selected(&t, a, c), "run");
        assert_eq!(run(&t, a, c, Command::Code).0, "run it");
        // Content with backticks gets a longer fence.
        assert_eq!(run("a `b` c", 0, 7, Command::Code).0, "``a `b` c``");
        assert_eq!(run("`x`", 0, 3, Command::Code).0, "x");
        assert_eq!(run("``a`b``", 2, 5, Command::Code).0, "a`b");
        // Other commands inside a code span do nothing.
        run_none("`code`", 3, 3, Command::Bold);
        run_none("`code`", 1, 5, Command::Italic);
        run_none("`code`", 3, 3, Command::Link);
        // Inside a link address, inline markers would break it.
        run_none("[x](https://example.com)", 15, 15, Command::Bold);
        // But wrapping around a code span is fine.
        assert_eq!(run("a `x` b", 0, 7, Command::Bold).0, "**a `x` b**");
    }

    #[test]
    fn snake_case_is_not_italic() {
        let text = "call snake_case_name now";
        let on = active_states(text, 10, 10);
        assert!(!on[1], "italic must not light inside snake_case");
        // Italic on the word wraps it whole, and toggles back off.
        let (t, _, c) = run(text, 10, 10, Command::Italic);
        assert_eq!(t, "call *snake_case_name* now");
        let (t, _, _) = run(&t, c, c, Command::Italic);
        assert_eq!(t, text);
    }

    #[test]
    fn lists_toggle_and_convert() {
        assert_eq!(run("item", 0, 0, Command::Bullet).0, "- item");
        assert_eq!(run("- item", 2, 2, Command::Bullet).0, "item");
        assert_eq!(run("* item", 2, 2, Command::Bullet).0, "item");
        assert_eq!(run("+ item", 2, 2, Command::Ordered).0, "1. item");
        assert_eq!(run("1) item", 3, 3, Command::Ordered).0, "item");
        assert_eq!(run("- item", 2, 2, Command::Task).0, "- [ ] item");
        assert_eq!(run("- [ ] item", 6, 6, Command::Task).0, "item");
        assert_eq!(run("- [x] item", 6, 6, Command::Bullet).0, "- item");
        assert_eq!(run("- [X] item", 6, 6, Command::Task).0, "item");
        // A checked task keeps its check when other lines convert.
        assert_eq!(
            run("- [x] done\nplain", 0, 16, Command::Task).0,
            "- [x] done\n- [ ] plain"
        );
        // Heading becomes a list item; indent and quote are kept.
        assert_eq!(run("# title", 2, 2, Command::Bullet).0, "- title");
        assert_eq!(run("  item", 2, 2, Command::Bullet).0, "  - item");
        assert_eq!(run("> item", 2, 2, Command::Bullet).0, "> - item");
        assert_eq!(run("> - item", 4, 4, Command::Bullet).0, "> item");
        // Empty line starts an item; again clears it.
        let (t, _, c) = run("", 0, 0, Command::Bullet);
        assert_eq!((t.as_str(), c), ("- ", 2));
        assert_eq!(run(&t, c, c, Command::Bullet).0, "");
    }

    #[test]
    fn lists_multi_line_and_renumber() {
        let text = "one\ntwo\nthree";
        let (t, _, _) = run(text, 0, text.len(), Command::Ordered);
        assert_eq!(t, "1. one\n2. two\n3. three");
        let (t, _, _) = run(&t, 0, t.len(), Command::Ordered);
        assert_eq!(t, text);
        // Converting a mixed block renumbers sequentially.
        assert_eq!(
            run("one\n5. two\nthree", 0, 15, Command::Ordered).0,
            "1. one\n2. two\n3. three"
        );
        // Items below the selection renumber with the group.
        assert_eq!(
            run("new\n1. one\n2. two", 0, 3, Command::Ordered).0,
            "1. new\n2. one\n3. two"
        );
        // Removing items renumbers what follows.
        assert_eq!(
            run("1. one\n2. two\n3. three", 0, 6, Command::Ordered).0,
            "one\n1. two\n2. three"
        );
        // A different indent is a different group.
        assert_eq!(
            run("one\n  two\nthree", 0, 15, Command::Ordered).0,
            "1. one\n  1. two\n2. three"
        );
        // Blank lines stay untouched.
        assert_eq!(run("one\n\ntwo", 0, 8, Command::Bullet).0, "- one\n\n- two");
    }

    #[test]
    fn quote_toggle() {
        assert_eq!(run("text", 0, 0, Command::Quote).0, "> text");
        assert_eq!(run("> text", 2, 2, Command::Quote).0, "text");
        assert_eq!(run(">text", 1, 1, Command::Quote).0, "text");
        assert_eq!(run(">> text", 3, 3, Command::Quote).0, "> text");
        assert_eq!(run("> > text", 4, 4, Command::Quote).0, "> text");
        // The leaf survives inside the quote.
        assert_eq!(run("# title", 2, 2, Command::Quote).0, "> # title");
        assert_eq!(run("- item", 2, 2, Command::Quote).0, "> - item");
        // Multi-line: internal blank lines join the quote, and leave.
        let text = "one\n\ntwo";
        let (t, _, _) = run(text, 0, text.len(), Command::Quote);
        assert_eq!(t, "> one\n>\n> two");
        let (t, _, _) = run(&t, 0, t.len(), Command::Quote);
        assert_eq!(t, text);
        // Mixed: add a level everywhere.
        assert_eq!(run("> one\ntwo", 0, 9, Command::Quote).0, "> > one\n> two");
        // Empty line.
        let (t, _, c) = run("", 0, 0, Command::Quote);
        assert_eq!((t.as_str(), c), ("> ", 2));
        assert_eq!(run(&t, c, c, Command::Quote).0, "");
    }

    #[test]
    fn link_commands() {
        // Selection becomes the label; the address is selected.
        let (t, a, c) = run("see docs here", 4, 8, Command::Link);
        assert_eq!(t, "see [docs](https://) here");
        assert_eq!(selected(&t, a, c), "https://");
        // A selected address becomes its own label.
        let (t, a, c) = run("go https://example.com now", 3, 22, Command::Link);
        assert_eq!(t, "go [https://example.com](https://example.com) now");
        assert_eq!(selected(&t, a, c), "https://example.com");
        let (t, _, _) = run("www.example.com", 0, 15, Command::Link);
        assert_eq!(t, "[www.example.com](https://www.example.com)");
        // No selection: placeholder with the address selected.
        let (t, a, c) = run("x ", 2, 2, Command::Link);
        assert_eq!(t, "x [link text](https://)");
        assert_eq!(selected(&t, a, c), "https://");
        // Inside a link: select the address, never nest.
        let text = "see [docs](https://example.com) here";
        let (t, a, c) = run(text, 6, 6, Command::Link);
        assert_eq!(t, text);
        assert_eq!(selected(&t, a, c), "https://example.com");
        // Again with the address selected: unwrap to the label.
        let (t, a, c) = run(&t, a, c, Command::Link);
        assert_eq!(t, "see docs here");
        assert_eq!(selected(&t, a, c), "docs");
    }

    #[test]
    fn malformed_domains_do_not_autolink() {
        for host in [
            "example..com",
            ".example.com",
            "-example.com",
            "example-.com",
            "example.-com",
            "example.com-",
            "www..example.com",
        ] {
            assert!(!looks_like_url(host), "{host}");
        }
        assert!(looks_like_url("a-b.example.com"));
        assert!(looks_like_url("www.example.com"));
        // End to end: treated as plain label text, not an address.
        assert_eq!(
            run("example..com", 0, 12, Command::Link).0,
            "[example..com](https://)"
        );
    }

    #[test]
    fn image_commands() {
        let (t, a, c) = run("a cat", 2, 5, Command::Image);
        assert_eq!(t, "a ![cat](image.png)");
        assert_eq!(selected(&t, a, c), "image.png");
        let (t, a, c) = run("", 0, 0, Command::Image);
        assert_eq!(t, "![alt text](image.png)");
        assert_eq!(selected(&t, a, c), "image.png");
        // Inside an image: select the path; again unwraps.
        let (t, a, c) = run(&t, 3, 3, Command::Image);
        assert_eq!(selected(&t, a, c), "image.png");
        let (t, _, _) = run(&t, a, c, Command::Image);
        assert_eq!(t, "alt text");
        // Link on an image (and back) flips only the bang.
        let (t, a, c) = run("![cat](cat.png)", 3, 3, Command::Link);
        assert_eq!(t, "[cat](cat.png)");
        assert_eq!(selected(&t, a, c), "cat.png");
        let (t, a, c) = run("[cat](cat.png)", 2, 2, Command::Image);
        assert_eq!(t, "![cat](cat.png)");
        assert_eq!(selected(&t, a, c), "cat.png");
    }

    #[test]
    fn code_block_toggle() {
        // Selection becomes the code, blank lines around the block.
        let text = "before\n\nsome code\n\nafter";
        let (t, a, c) = run(text, 8, 17, Command::CodeBlock);
        assert_eq!(t, "before\n\n```\nsome code\n```\n\nafter");
        assert_eq!(selected(&t, a, c), "some code");
        // Again inside: fences come off.
        let (t, _, _) = run(&t, a, c, Command::CodeBlock);
        assert_eq!(t, text);
        // Caret on a line converts the line.
        let (t, a, c) = run("x = 1", 2, 2, Command::CodeBlock);
        assert_eq!(t, "```\nx = 1\n```");
        assert_eq!(selected(&t, a, c), "x = 1");
        // Empty line: empty block, caret inside.
        let (t, a, c) = run("", 0, 0, Command::CodeBlock);
        assert_eq!((t.as_str(), a, c), ("```\n\n```", 4, 4));
        // Tilde fences unwrap too; info strings go with the fence.
        assert_eq!(run("~~~rust\nx\n~~~", 8, 8, Command::CodeBlock).0, "x");
        assert_eq!(run("```rust\nx\n```", 8, 8, Command::CodeBlock).0, "x");
        // No blank line is added where one already is.
        let (t, _, _) = run("a\n\nb", 3, 4, Command::CodeBlock);
        assert_eq!(t, "a\n\n```\nb\n```");
        // Padding is added against neighbouring text.
        let (t, _, _) = run("a\nb\nc", 2, 3, Command::CodeBlock);
        assert_eq!(t, "a\n\n```\nb\n```\n\nc");
        // An unclosed fence must not consume the note's final
        // break; a closed one still unwraps without it.
        assert_eq!(run("```\ncode\n", 5, 5, Command::CodeBlock).0, "code\n");
        assert_eq!(
            run("```\r\ncode\r\n", 6, 6, Command::CodeBlock).0,
            "code\r\n"
        );
        assert_eq!(
            run("```\ncode\n```\n", 5, 5, Command::CodeBlock).0,
            "code\n"
        );
        assert_eq!(run("```\ncode", 5, 5, Command::CodeBlock).0, "code");
    }

    #[test]
    fn rule_insert_never_deletes() {
        // Empty line becomes the rule, caret on the empty line after.
        let (t, _, c) = run("a\n\nb", 2, 2, Command::Rule);
        assert_eq!(t, "a\n---\n\nb");
        assert_eq!(c, 6);
        let (t, _, c) = run("", 0, 0, Command::Rule);
        assert_eq!((t.as_str(), c), ("---\n\n", 5));
        // Text line: rule below with blank lines around (no setext).
        let (t, _, c) = run("title", 2, 2, Command::Rule);
        assert_eq!(t, "title\n\n---\n\n");
        assert_eq!(c, t.len());
        let (t, _, c) = run("title\nnext", 2, 2, Command::Rule);
        assert_eq!(t, "title\n\n---\n\nnext");
        assert_eq!(&t[c..], "\nnext");
        // A selection is kept whole; the rule goes after its last line.
        let (t, _, _) = run("one\ntwo\nthree", 0, 7, Command::Rule);
        assert_eq!(t, "one\ntwo\n\n---\n\nthree");
    }

    #[test]
    fn nothing_formats_inside_a_code_block() {
        let text = "```\ncode line\n```";
        run_none(text, 5, 5, Command::Bold);
        run_none(text, 5, 5, Command::Heading(1));
        run_none(text, 5, 5, Command::Bullet);
        run_none(text, 5, 5, Command::Quote);
        run_none(text, 5, 5, Command::Link);
        run_none(text, 5, 5, Command::Rule);
        // The code block button is the way out, and it lights up.
        assert!(active_states(text, 5, 5)[13]);
        assert!(!active_states(text, 5, 5)[0]);
    }

    #[test]
    fn active_states_reflect_the_caret() {
        let on = active_states("# title", 3, 3);
        assert!(on[5] && !on[6] && !on[7]);
        let on = active_states("## title", 3, 3);
        assert!(on[6] && !on[5]);
        let on = active_states("a ***both*** b", 6, 6);
        assert!(on[0] && on[1] && !on[2]);
        let on = active_states("- [ ] task", 7, 7);
        assert!(on[11] && !on[9]);
        let on = active_states("1. item", 3, 3);
        assert!(on[10]);
        let on = active_states("> quoted", 3, 3);
        assert!(on[12]);
        let on = active_states("[x](https://e.com)", 2, 2);
        assert!(on[15] && !on[16]);
        let on = active_states("![x](i.png)", 3, 3);
        assert!(on[16] && !on[15]);
        let on = active_states("---", 1, 1);
        assert!(on[17]);
        // Selection fully bold lights Bold; partly bold does not.
        assert!(active_states("**a** **b**", 0, 11)[0]);
        assert!(!active_states("**a** b", 0, 7)[0]);
        // Plain text: nothing on.
        assert!(active_states("plain", 2, 2).iter().all(|b| !b));
    }

    /// The caret-line fast path must answer exactly like the full
    /// path, on every shape the toolbar can be asked about.
    #[test]
    fn active_states_at_matches_active_states_everywhere() {
        let notes = [
            "",
            "plain line",
            "# heading",
            "## h2 ### h3",
            "- bullet",
            "* bullet",
            "+ bullet",
            "1. ordered",
            "9) ordered",
            "- [ ] task",
            "- [x] done task",
            "> quoted",
            ">> double quote",
            "---",
            "***",
            "___",
            "a **bold** word",
            "a *italic* word",
            "a ~~strike~~ word",
            "a `code` word",
            "[link](https://e.com)",
            "![image](i.png)",
            "first line\nsecond line",
            "# title\n\nbody text\n\n- item\n",
            "```\nfenced\n```",
            "~~~\nfenced tilde\n~~~",
            "para one\n\npara two **bold**",
            "  indented code",
            "mixed # hash\nplain",
            "trailing spaces   ",
            "crlf line\r\nnext",
            "سلام **دنیا**",
            "text with a\u{200c}joiner **bold**",
        ];
        for text in notes {
            let len = text.len();
            let mut positions = vec![0, len];
            // Every character boundary as a caret position, plus a
            // few selections across the note.
            for (i, _) in text.char_indices() {
                positions.push(i);
            }
            if len > 4 {
                positions.push(len / 2);
                positions.push(1);
            }
            for anchor in &positions {
                for caret in &positions {
                    assert_eq!(
                        active_states_at(text, *anchor, *caret),
                        active_states(text, *anchor, *caret),
                        "mismatch in {text:?} at {anchor}..{caret}"
                    );
                }
            }
        }
    }

    #[test]
    fn fast_path_stops_at_quote_only_blank_lines() {
        // A quote-only line is blank to the full path, so the
        // paragraph ends there; the fast path must not expand
        // past it into the huge line beyond (which would push
        // the paragraph over the inline-parse bound and darken
        // the bold button). Both directions.
        let text = format!("**bold**\n>\n{}", "x".repeat(64 * 1024));
        let fast = active_states_at(&text, 3, 3);
        assert_eq!(fast, active_states(&text, 3, 3));
        assert!(fast[0], "bold lit below a quote-only blank");
        let text = format!("{}\n>\n**bold**", "x".repeat(64 * 1024));
        let caret = text.len() - 5;
        let fast = active_states_at(&text, caret, caret);
        assert_eq!(fast, active_states(&text, caret, caret));
        assert!(fast[0], "bold lit above a quote-only blank");
    }

    #[test]
    fn persian_text_formats_in_logical_order() {
        let text = "سلام دنیا";
        let (t, a, c) = run(text, 0, text.len(), Command::Heading(1));
        assert_eq!(t, "# سلام دنیا");
        assert_eq!(selected(&t, a, c), text);
        let (t, _, _) = run(&t, a, c, Command::Heading(1));
        assert_eq!(t, text);
        let (t, a, c) = run(text, 0, 8, Command::Bold);
        assert_eq!(t, "**سلام** دنیا");
        assert_eq!(selected(&t, a, c), "سلام");
        // Caret inside the Persian word wraps the word.
        let (t, _, _) = run(text, 4, 4, Command::Italic);
        assert_eq!(t, "*سلام* دنیا");
    }

    #[test]
    fn crlf_notes_keep_their_endings() {
        let text = "one\r\ntwo\r\n";
        let (t, _, _) = run(text, 0, 3, Command::Heading(1));
        assert_eq!(t, "# one\r\ntwo\r\n");
        // Inserted breaks use CRLF.
        let (t, _, _) = run("title\r\nnext", 2, 2, Command::Rule);
        assert_eq!(t, "title\r\n\r\n---\r\n\r\nnext");
        let (t, a, c) = run("code\r\nhere", 0, 4, Command::CodeBlock);
        assert_eq!(t, "```\r\ncode\r\n```\r\n\r\nhere");
        assert_eq!(selected(&t, a, c), "code");
        let (t, a, c) = run("see docs\r\n", 4, 8, Command::Link);
        assert_eq!(t, "see [docs](https://)\r\n");
        assert_eq!(selected(&t, a, c), "https://");
        // Multi-line heading over CRLF keeps every break.
        let (t, _, _) = run(text, 0, text.len(), Command::Heading(2));
        assert_eq!(t, "## one\r\n## two\r\n");
    }

    #[test]
    fn backwards_selection_stays_backwards() {
        let (t, a, c) = run("hello world", 5, 0, Command::Bold);
        assert_eq!(t, "**hello** world");
        assert!(a > c);
        assert_eq!(selected(&t, a, c), "hello");
    }

    #[test]
    fn toolbar_mapping_matches_the_button_order() {
        assert_eq!(command_for_toolbar(0), Some(Command::Bold));
        assert_eq!(command_for_toolbar(4), None);
        assert_eq!(command_for_toolbar(5), Some(Command::Heading(1)));
        assert_eq!(command_for_toolbar(8), None);
        assert_eq!(command_for_toolbar(13), Some(Command::CodeBlock));
        assert_eq!(command_for_toolbar(14), None);
        assert_eq!(command_for_toolbar(17), Some(Command::Rule));
        assert_eq!(command_for_toolbar(1000), None);
    }

    #[test]
    fn every_command_is_one_edit() {
        // Shape check: each command returns a single splice whose
        // selection lands inside the new text on char boundaries.
        let text = "first line\nsecond **bold** line\n\n- item";
        for index in 0..18 {
            let Some(cmd) = command_for_toolbar(index) else {
                continue;
            };
            if let Some(edit) = apply_command(text, 12, 30, cmd) {
                let new = edit.apply(text);
                assert!(edit.anchor <= new.len() && new.is_char_boundary(edit.anchor));
                assert!(edit.caret <= new.len() && new.is_char_boundary(edit.caret));
            }
        }
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    fn run(text: &str, anchor: usize, caret: usize, cmd: Command) -> (String, usize, usize) {
        let edit = apply_command(text, anchor, caret, cmd).expect("an edit");
        (edit.apply(text), edit.anchor, edit.caret)
    }

    #[test]
    fn skipped_overlapping_ops_do_not_skew_offset_mapping() {
        // The second deletion overlaps the first and is skipped
        // when building the text; it must not count in the
        // anchor/caret delta either.
        let mut ops = Ops::default();
        ops.delete(0, 2);
        ops.delete(1, 1);
        let edit = ops.build("abcd", 4, 4).expect("an edit");
        assert_eq!(edit.apply("abcd"), "cd");
        assert_eq!((edit.anchor, edit.caret), (2, 2));
        // A skipped op reaching past the applied region does not
        // extend the edit or drag the caret with it.
        let mut ops = Ops::default();
        ops.delete(0, 2);
        ops.delete(1, 5);
        let edit = ops.build("abcdef", 6, 6).expect("an edit");
        assert_eq!(edit.apply("abcdef"), "cdef");
        assert_eq!((edit.anchor, edit.caret), (4, 4));
    }

    #[test]
    fn single_tilde_strike_toggles_without_deleting_text() {
        // Selection on the content.
        assert_eq!(run("~x~ rest", 1, 2, Command::Strike).0, "x rest");
        // Caret inside.
        assert_eq!(run("~hello~ rest", 3, 3, Command::Strike).0, "hello rest");
        // Double tilde still toggles, and wrapping still uses ~~.
        assert_eq!(run("~~hello~~", 2, 7, Command::Strike).0, "hello");
        assert_eq!(run("hello", 0, 5, Command::Strike).0, "~~hello~~");
        // Active state sees single-tilde strike.
        assert!(active_states("~x~ rest", 1, 2)[2]);
    }

    #[test]
    fn link_inside_reference_link_does_not_nest() {
        // No definition in the paragraph: the fallback scan sees it.
        let text = "see [label][ref] here";
        let (t, a, c) = run(text, 6, 6, Command::Link);
        assert_eq!(t, text, "no nesting, text unchanged");
        assert_eq!(&t[a..c], "ref", "the reference is selected");
        // Pressing again with the reference selected unwraps.
        let (t, _, _) = run(&t, a, c, Command::Link);
        assert_eq!(t, "see label here");
        // Active state reports a link.
        assert!(active_states(text, 6, 6)[15]);
        // Collapsed and image reference forms.
        let (t, a, c) = run("[label][] x", 2, 2, Command::Link);
        assert_eq!(t, "[label][] x");
        assert_eq!(a, c);
        assert!(active_states("![cat][c] x", 3, 3)[16]);
        // With the definition in the same paragraph too.
        let text = "[label][ref]\n\n[ref]: https://example.com";
        assert!(active_states(text, 2, 2)[15]);
    }

    #[test]
    fn link_inside_autolink_does_not_nest() {
        let text = "go <https://example.com> now";
        let (t, a, c) = run(text, 10, 10, Command::Link);
        assert_eq!(t, text);
        assert_eq!(&t[a..c], "https://example.com");
        assert!(active_states(text, 10, 10)[15]);
        // Inline formatting inside an autolink does nothing.
        assert!(apply_command(text, 10, 10, Command::Bold).is_none());
        // A plain bracketed word is not a link.
        assert!(!active_states("see [label] here", 6, 6)[15]);
        // Reference shape inside a code span is not a link.
        assert!(!active_states("`[label][ref]`", 3, 3)[15]);
    }
}
