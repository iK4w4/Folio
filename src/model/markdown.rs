//! Markdown into a document tree that cannot hold script.
//!
//! 1.1.0 rendered Markdown to HTML (marked, GFM, `breaks: false`)
//! and sanitised it with DOMPurify. One deliberate change from
//! 1.1.0: a single newline in a note is a line break in the
//! preview (`breaks: true` in marked's terms), not a space. Folio
//! is a notes app, not a file renderer — the lines a person typed
//! are the lines the preview shows, and joining four typed lines
//! into one was reported as a bug. A blank line still starts a new
//! paragraph. 2.0.0 parses straight into this
//! tree with pulldown-cmark (tables, task lists, strikethrough) and
//! applies the same policy to raw HTML in a note: kept tags enter
//! the tree, unknown tags unwrap to their text, dangerous tags go
//! with their contents, links keep a strict scheme allowlist, and
//! images stay offline (raster `data:` and local files only; every
//! remote image is removed whole). The tree has no node that can
//! hold script, so script cannot run by construction.
//!
//! Every block knows the 1-based source line it starts on (for
//! split-view scroll sync), headings carry GitHub-style ids with
//! `-1`/`-2` on repeats, task items are numbered in document order,
//! and [`task_positions`] gives the exact byte offset of each
//! task's state character for flipping it in the source.

use std::collections::{HashMap, HashSet};

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Paragraph,
    Heading,
    BlockQuote,
    CodeBlock,
    List,
    Item,
    Table,
    TableHead,
    TableRow,
    TableCell,
    Rule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// A live task checkbox on a list item, numbered in document order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TaskState {
    pub checked: bool,
    pub index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub src: String,
    pub alt: String,
    pub title: String,
}

/// An image being collected with the styles around it.
type ImageCollect = (Image, Vec<(Option<String>, InlineStyle)>);

/// One run of inline text with its styles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub underline: bool,
    pub sub: bool,
    pub sup: bool,
    pub kbd: bool,
    pub mark: bool,
    /// A line break: a single newline in the source, a two-space
    /// or `\` ending, or a `<br>`. `text` is `"\n"`, so joining the
    /// span texts (what the preview lays out) breaks the line
    /// there; an empty text would join the words either side.
    pub hard_break: bool,
    /// The link destination, when the policy kept it.
    pub link: Option<String>,
    pub link_title: String,
    pub image: Option<Image>,
    /// A kept `hljs-*` class from raw HTML, for code colours.
    pub class_name: String,
}

impl Span {
    fn plain(text: String) -> Span {
        Span {
            text,
            ..Span::default()
        }
    }
    fn same_style(&self, other: &Span) -> bool {
        // Field by field: cloning both spans would copy the
        // accumulated text on every merge (quadratic on a long
        // run of same-styled text).
        self.bold == other.bold
            && self.italic == other.italic
            && self.strike == other.strike
            && self.code == other.code
            && self.underline == other.underline
            && self.sub == other.sub
            && self.sup == other.sup
            && self.kbd == other.kbd
            && self.mark == other.mark
            && self.hard_break == other.hard_break
            && self.link == other.link
            && self.link_title == other.link_title
            && self.image == other.image
            && self.class_name == other.class_name
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    pub spans: Vec<Span>,
    pub children: Vec<Block>,
    /// 1-based line in the original content where this block starts.
    pub source_line: usize,
    pub task: Option<TaskState>,
    /// Heading level 1–6; 0 for other blocks.
    pub level: u8,
    /// First number of an ordered list; `None` for bullets.
    pub ordered_start: Option<u64>,
    /// Fenced-code language label (first word), empty when none.
    pub code_lang: String,
    /// Code-block text.
    pub code: String,
    /// Table column alignments; a cell carries its own in `[0]`.
    pub align: Vec<Align>,
    /// Heading id (GitHub slug, de-duplicated); empty otherwise.
    pub heading_id: String,
}

impl Block {
    fn new(kind: BlockKind, source_line: usize) -> Block {
        Block {
            kind,
            spans: Vec::new(),
            children: Vec::new(),
            source_line,
            task: None,
            level: 0,
            ordered_start: None,
            code_lang: String::new(),
            code: String::new(),
            align: Vec::new(),
            heading_id: String::new(),
        }
    }

    /// All inline text of this block and its children, in order.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            if let Some(image) = &span.image {
                out.push_str(&image.alt);
            } else {
                out.push_str(&span.text);
            }
        }
        for child in &self.children {
            out.push_str(&child.text());
        }
        if self.kind == BlockKind::CodeBlock {
            out.push_str(&self.code);
        }
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
    /// Lines the stripped front matter occupied (0 when none).
    pub front_matter_lines: usize,
}

impl Document {
    /// Every task in document order.
    pub fn tasks(&self) -> Vec<TaskState> {
        fn walk(blocks: &[Block], out: &mut Vec<TaskState>) {
            for block in blocks {
                if let Some(task) = block.task {
                    out.push(task);
                }
                walk(&block.children, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.blocks, &mut out);
        out
    }
}

// ---------------------------------------------------------------------------
// Front matter
// ---------------------------------------------------------------------------

/// Strip a leading YAML front-matter block; returns the body and how
/// many lines it occupied. The block only counts when every
/// non-empty line inside is `key: value` shaped (or it is empty): a
/// `---` pair around ordinary prose stays body text.
pub fn strip_front_matter(content: &str) -> (&str, usize) {
    let Some(rest) = content
        .strip_prefix("---\r\n")
        .or_else(|| content.strip_prefix("---\n"))
    else {
        return (content, 0);
    };
    let body_start = content.len() - rest.len();
    // Find the first closing --- line (the lazy match of 1.1.0's
    // regex): preceded by a newline, followed by spaces/tabs and a
    // newline or the end.
    let mut search = 0;
    loop {
        let Some(found) = rest[search..].find("\n---") else {
            return (content, 0);
        };
        let close = search + found + 1; // at the closing ---
        let after = &rest[close + 3..];
        let after_ws = after.trim_start_matches([' ', '\t']);
        let matched_len = if after_ws.is_empty() {
            Some(rest.len())
        } else {
            after_ws
                .strip_prefix("\r\n")
                .or_else(|| after_ws.strip_prefix('\n'))
                .map(|tail| rest.len() - tail.len())
        };
        if let Some(end) = matched_len {
            let inner = &rest[..search + found];
            let key_shaped = inner
                .split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l))
                .filter(|l| !l.trim().is_empty())
                .all(|l| !l.chars().next().is_some_and(char::is_whitespace) && l.contains(':'));
            if !key_shaped {
                return (content, 0);
            }
            let whole = &content[..body_start + end];
            return (&content[body_start + end..], whole.matches('\n').count());
        }
        search = close + 3;
        if search >= rest.len() {
            return (content, 0);
        }
    }
}

// ---------------------------------------------------------------------------
// URL policy
// ---------------------------------------------------------------------------

/// The judged form of a URL: entities decoded (named ones too —
/// `&Tab;javascript:` and `javascript&colon;` are the classic
/// smuggles), repeatedly so a double-encoded scheme cannot hide,
/// control and zero-width characters stripped, lowercased.
fn decode_url(value: &str) -> String {
    let mut decoded = value.to_string();
    for _ in 0..3 {
        let next = decode_entities(&decoded, false);
        if next == decoded {
            break;
        }
        decoded = next;
    }
    decoded
        .trim()
        .chars()
        .filter(|c| {
            !matches!(c, '\u{0}'..='\u{20}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200d}' | '\u{feff}')
        })
        .collect::<String>()
        .to_lowercase()
}

/// The stored form of a kept URL: entities decoded once (the way
/// a browser reads the attribute), control and zero-width
/// characters stripped, case preserved. What is stored is what
/// was judged, never the raw smuggled spelling.
fn normalize_url(value: &str) -> String {
    decode_entities(value, false)
        .trim()
        .chars()
        .filter(|c| {
            !matches!(c, '\u{0}'..='\u{20}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200d}' | '\u{feff}')
        })
        .collect()
}

fn has_scheme(v: &str) -> bool {
    let mut chars = v.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return false;
        }
    }
    false
}

/// Links: an allowlist, nothing else — `https://`, `http://`,
/// `mailto:`, `#anchor`, or a relative address. Every other
/// scheme (javascript:, data:, vbscript:, tel:, file:, …) and
/// every protocol-relative spelling (`//host`, `/\host`,
/// `\/host`, `\\host`) is dropped. Returns the normalised href
/// to store when the link is kept.
pub fn safe_href(value: &str) -> Option<String> {
    // A stored href is cloned into every span of the link text,
    // so an unbounded one (a crafted 100 KB destination) makes
    // the preview parse quadratic. No real link is this long.
    if value.len() > 8192 {
        return None;
    }
    let v = decode_url(value);
    if v.is_empty() {
        return None;
    }
    let allowed = v.starts_with("https://")
        || v.starts_with("http://")
        || v.starts_with("mailto:")
        || v.starts_with('#')
        || (!has_scheme(&v)
            && !v.starts_with('\\')
            && !v.starts_with("//")
            && !v.starts_with("/\\"));
    allowed.then(|| normalize_url(value))
}

/// Whether [`safe_href`] would keep this href.
pub fn is_safe_href(value: &str) -> bool {
    safe_href(value).is_some()
}

/// Images: raster `data:` and local files only. Every remote image
/// is removed whole; nothing is ever fetched. The asset-protocol
/// URLs the app's own resolver produces count as local. A drive-
/// absolute path (`C:\…`, `C:/…`) counts as local here; the loader
/// still refuses any whose real target sits outside `Notes/`.
pub fn is_safe_img_src(value: &str) -> bool {
    // A plain raster data: image is judged by its head alone;
    // decoding the whole (possibly multi-megabyte) payload to
    // check the scheme copies it several times per check.
    let head = value.trim_start();
    if head.len() > 8192 {
        let lower_head: String = head.chars().take(32).collect::<String>().to_lowercase();
        if let Some(rest) = lower_head.strip_prefix("data:") {
            return [
                "image/png",
                "image/jpeg",
                "image/jpg",
                "image/gif",
                "image/webp",
            ]
            .iter()
            .any(|kind| {
                rest.strip_prefix(kind)
                    .is_some_and(|tail| tail.starts_with(';') || tail.starts_with(','))
            });
        }
        // Anything else this long is not a local path either:
        // a real file or asset-protocol address is far shorter.
        return false;
    }
    let v = decode_url(value);
    if v.is_empty() {
        return false;
    }
    if let Some(rest) = v.strip_prefix("data:") {
        return [
            "image/png",
            "image/jpeg",
            "image/jpg",
            "image/gif",
            "image/webp",
        ]
        .iter()
        .any(|kind| {
            rest.strip_prefix(kind)
                .is_some_and(|tail| tail.starts_with(';') || tail.starts_with(','))
        });
    }
    if v.starts_with("asset:") {
        return true;
    }
    if let Some(rest) = v
        .strip_prefix("http://asset.localhost")
        .or_else(|| v.strip_prefix("https://asset.localhost"))
    {
        // Exact host only: a prefix test would also accept
        // asset.localhost.evil.example and asset.localhost@evil.
        return rest.is_empty()
            || rest.starts_with('/')
            || rest.starts_with('?')
            || rest.starts_with('#');
    }
    if v.starts_with("http://") || v.starts_with("https://") || v.starts_with("//") {
        return false;
    }
    // A network path in backslashes (`\\server\share`, and the mixed
    // spellings Windows also accepts) is remote all the same: opening
    // it would make Windows reach out to that server.
    let bytes = v.as_bytes();
    if bytes.len() >= 2 && matches!(bytes[0], b'/' | b'\\') && matches!(bytes[1], b'/' | b'\\') {
        return false;
    }
    // `C:\…` / `C:/…` is a local file, not a scheme. Drive-relative
    // `C:…` stays refused: where it points depends on state the note
    // does not carry.
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
    {
        return true;
    }
    !has_scheme(&v)
}

fn is_relative_src(src: &str) -> bool {
    let v = src.trim().to_lowercase();
    if v.is_empty() || v.starts_with("data:") || v.starts_with("//") || v.starts_with('#') {
        return false;
    }
    !has_scheme(&v)
}

// ---------------------------------------------------------------------------
// Entities
// ---------------------------------------------------------------------------

const NAMED_ENTITIES: &[(&str, &str)] = &[
    // The URL-smuggling set first: these are what decode_url
    // must see through.
    ("Tab", "\t"),
    ("NewLine", "\n"),
    ("colon", ":"),
    ("sol", "/"),
    ("bsol", "\\"),
    ("semi", ";"),
    ("equals", "="),
    ("quest", "?"),
    ("commat", "@"),
    ("period", "."),
    ("lpar", "("),
    ("rpar", ")"),
    ("plus", "+"),
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{a0}"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("hellip", "…"),
    ("mdash", "—"),
    ("ndash", "–"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("times", "×"),
    ("divide", "÷"),
    ("plusmn", "±"),
    ("deg", "°"),
    ("micro", "µ"),
    ("para", "¶"),
    ("middot", "·"),
    ("bull", "•"),
    ("dagger", "†"),
    ("Dagger", "‡"),
    ("permil", "‰"),
    ("prime", "′"),
    ("Prime", "″"),
    ("larr", "←"),
    ("uarr", "↑"),
    ("rarr", "→"),
    ("darr", "↓"),
    ("harr", "↔"),
    ("minus", "−"),
    ("lowast", "∗"),
    ("radic", "√"),
    ("infin", "∞"),
    ("cap", "∩"),
    ("cup", "∪"),
    ("ne", "≠"),
    ("equiv", "≡"),
    ("le", "≤"),
    ("ge", "≥"),
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("theta", "θ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("pi", "π"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("omega", "ω"),
    ("Alpha", "Α"),
    ("Beta", "Β"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Phi", "Φ"),
    ("Omega", "Ω"),
    ("eacute", "é"),
    ("Eacute", "É"),
    ("agrave", "à"),
    ("ccedil", "ç"),
    ("uuml", "ü"),
    ("ouml", "ö"),
    ("auml", "ä"),
    ("szlig", "ß"),
    ("ntilde", "ñ"),
    ("iexcl", "¡"),
    ("iquest", "¿"),
    ("cent", "¢"),
    ("pound", "£"),
    ("yen", "¥"),
    ("euro", "€"),
    ("sect", "§"),
    ("uml", "¨"),
    ("ordf", "ª"),
    ("ordm", "º"),
    ("sup1", "¹"),
    ("sup2", "²"),
    ("sup3", "³"),
    ("frac12", "½"),
    ("frac14", "¼"),
    ("frac34", "¾"),
    ("shy", "\u{ad}"),
    ("macr", "¯"),
    ("acute", "´"),
    ("cedil", "¸"),
    ("brvbar", "¦"),
    ("curren", "¤"),
    ("not", "¬"),
    ("AMP", "&"),
    ("LT", "<"),
    ("GT", ">"),
    ("QUOT", "\""),
    ("COPY", "©"),
    ("REG", "®"),
];

/// Decode HTML entities. Numeric ones (`&#115;`, `&#x73;`) always;
/// named ones from the table above when `numeric_only` is false.
fn decode_entities(text: &str, numeric_only: bool) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let mut consumed = None;
        if let Some(num) = tail.strip_prefix('#') {
            // `prefix` is the `x` of a hex entity: digits start after it.
            let (digits, radix, prefix) = match num.strip_prefix(['x', 'X']) {
                Some(hex) => (
                    hex.bytes().take_while(|b| b.is_ascii_hexdigit()).count(),
                    16,
                    1,
                ),
                None => (
                    num.bytes().take_while(|b| b.is_ascii_digit()).count(),
                    10,
                    0,
                ),
            };
            if digits > 0 {
                let digit_str = &num[prefix..prefix + digits];
                if let Ok(code) = u32::from_str_radix(digit_str, radix) {
                    let after = &num[prefix + digits..];
                    let semi = usize::from(after.starts_with(';'));
                    // 1.1.0's decodeUrl clamped into range and used
                    // fromCharCode; a surrogate or out-of-range code
                    // becomes the replacement character here.
                    let c = char::from_u32(code.min(0x10ffff)).unwrap_or('\u{fffd}');
                    out.push(c);
                    consumed = Some(1 + (tail.len() - after.len()) + semi);
                }
            }
        } else if !numeric_only
            && let Some(semi) = tail.as_bytes()[..tail.len().min(34)]
                .iter()
                .position(|&b| b == b';')
        {
            // The scan stays inside the 34-byte window, by bytes:
            // an unbounded find made a note of bare `&`s with no
            // `;` quadratic, and a string slice at byte 34 can
            // land inside a character. `;` is ASCII, so its byte
            // offset is always a boundary.
            let name = &tail[..semi];
            if let Some((_, value)) = NAMED_ENTITIES.iter().find(|(n, _)| *n == name) {
                out.push_str(value);
                consumed = Some(1 + semi + 1);
            }
        }
        match consumed {
            Some(n) => rest = &rest[at + n..],
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Raw HTML sanitiser
// ---------------------------------------------------------------------------

/// Tags kept in the tree.
const KEPT_TAGS: &[&str] = &[
    "p",
    "br",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "blockquote",
    "pre",
    "code",
    "em",
    "strong",
    "a",
    "img",
    "hr",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "span",
    "del",
    "s",
    "u",
    "sub",
    "sup",
    "kbd",
    "mark",
    "input",
];

/// Tags dropped with their contents.
const DROP_WITH_CONTENTS: &[&str] = &[
    "script", "style", "iframe", "object", "embed", "form", "applet", "frame", "frameset", "base",
    "link", "meta", "title", "noscript", "template", "slot", "portal", "svg", "math", "video",
    "audio", "button", "select", "textarea", "details", "dialog", "canvas", "map", "area", "aside",
    "fieldset", "legend", "summary", "source", "track", "bgsound",
];

const VOID_TAGS: &[&str] = &[
    "br", "hr", "img", "input", "meta", "link", "base", "area", "embed", "frame", "source",
    "track", "bgsound", "col", "wbr",
];

struct HtmlTag {
    name: String,
    closing: bool,
    self_closing: bool,
    attrs: Vec<(String, String)>,
    /// Byte length of the whole tag in the source.
    len: usize,
}

impl HtmlTag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(n, _)| n == name)
    }
}

/// The last `>`, `'` and `"` in a fragment. A tag that cannot
/// close (no `>` left) or whose quoted value cannot close (no
/// matching quote left) fails at once instead of scanning to
/// the end of the fragment — and failing again at the next
/// `<`, which made a note of unterminated tags quadratic.
#[derive(Clone, Copy)]
struct TagLimits {
    last_gt: Option<usize>,
    last_single: Option<usize>,
    last_double: Option<usize>,
}

impl TagLimits {
    fn of(html: &str) -> TagLimits {
        TagLimits {
            last_gt: html.rfind('>'),
            last_single: html.rfind('\''),
            last_double: html.rfind('"'),
        }
    }
}

/// Attributes the policy ever reads. The rest are parsed over
/// and dropped, so a crafted tag with a million attributes
/// stores nothing.
const KEPT_ATTRS: &[&str] = &[
    "align", "alt", "checked", "class", "disabled", "href", "id", "src", "start", "title", "type",
];

/// Parse one tag at the start of `s` (which starts with `<`).
/// `None` when it is not a tag — the `<` is literal text.
fn parse_html_tag(s: &str) -> Option<HtmlTag> {
    parse_html_tag_at(s, 0, &TagLimits::of(s))
}

/// [`parse_html_tag`] for `s` starting at byte `base` of the
/// fragment `limits` was measured on.
fn parse_html_tag_at(s: &str, base: usize, limits: &TagLimits) -> Option<HtmlTag> {
    if limits.last_gt.is_none_or(|at| at < base) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    while i < s.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    if i == name_start || !bytes[name_start].is_ascii_alphabetic() {
        return None;
    }
    let name = s[name_start..i].to_lowercase();
    let mut attrs = Vec::new();
    loop {
        while i < s.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        match bytes.get(i) {
            None => return None,
            Some(b'>') => {
                return Some(HtmlTag {
                    name,
                    closing,
                    self_closing: false,
                    attrs,
                    len: i + 1,
                });
            }
            Some(b'/') if bytes.get(i + 1) == Some(&b'>') => {
                return Some(HtmlTag {
                    name,
                    closing,
                    self_closing: true,
                    attrs,
                    len: i + 2,
                });
            }
            Some(_) => {
                if closing {
                    // Junk in a closing tag: skip to '>'.
                    let end = s[i..].find('>')?;
                    return Some(HtmlTag {
                        name,
                        closing,
                        self_closing: false,
                        attrs,
                        len: i + end + 1,
                    });
                }
                let attr_start = i;
                while i < s.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'=' | b'>' | b'/')
                {
                    i += 1;
                }
                if i == attr_start {
                    i += 1;
                    continue;
                }
                let attr_name = s[attr_start..i].to_lowercase();
                while i < s.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let value = if bytes.get(i) == Some(&b'=') {
                    i += 1;
                    while i < s.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    match bytes.get(i) {
                        Some(b'"') | Some(b'\'') => {
                            let quote = bytes[i];
                            let value_start = i + 1;
                            let last_quote = if quote == b'"' {
                                limits.last_double
                            } else {
                                limits.last_single
                            };
                            if last_quote.is_none_or(|at| at < base + value_start) {
                                return None;
                            }
                            let end = s[value_start..]
                                .find(quote as char)
                                .map_or(s.len(), |j| value_start + j);
                            let v = &s[value_start..end];
                            i = (end + 1).min(s.len());
                            v.to_string()
                        }
                        _ => {
                            let value_start = i;
                            while i < s.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>'
                            {
                                i += 1;
                            }
                            s[value_start..i].to_string()
                        }
                    }
                } else {
                    String::new()
                };
                // First occurrence wins, as `attr` reads it.
                if KEPT_ATTRS.contains(&attr_name.as_str())
                    && !attrs.iter().any(|(n, _)| *n == attr_name)
                {
                    attrs.push((attr_name, decode_entities(&value, false)));
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum InlineStyle {
    Bold,
    Italic,
    Strike,
    Code(String), // kept class
    Underline,
    Sub,
    Sup,
    Kbd,
    Mark,
    Link(Option<String>, String),
    SpanClass(String),
}

fn span_from_styles(text: String, styles: &[(Option<String>, InlineStyle)]) -> Span {
    let mut span = Span::plain(text);
    for (_, style) in styles {
        match style {
            InlineStyle::Bold => span.bold = true,
            InlineStyle::Italic => span.italic = true,
            InlineStyle::Strike => span.strike = true,
            InlineStyle::Code(class) => {
                span.code = true;
                if !class.is_empty() {
                    span.class_name = class.clone();
                }
            }
            InlineStyle::Underline => span.underline = true,
            InlineStyle::Sub => span.sub = true,
            InlineStyle::Sup => span.sup = true,
            InlineStyle::Kbd => span.kbd = true,
            InlineStyle::Mark => span.mark = true,
            InlineStyle::Link(href, title) => {
                span.link = href.clone();
                span.link_title = title.clone();
            }
            InlineStyle::SpanClass(class) => span.class_name = class.clone(),
        }
    }
    span
}

/// `text` cut to at most `max` characters, on a boundary.
/// Titles, alt text and ids are stored per span/block and
/// cloned while styling; unbounded ones from a crafted note
/// (a megabyte link title) are cut to a generous bound.
fn cap_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => text[..at].to_string(),
        None => text.to_string(),
    }
}

/// The class attribute policy: only on code/span, only `hljs`,
/// `hljs-*` and `language-*` tokens.
fn kept_class(tag: &HtmlTag) -> String {
    if tag.name != "code" && tag.name != "span" {
        return String::new();
    }
    let Some(class) = tag.attr("class") else {
        return String::new();
    };
    let tokens: Vec<&str> = class.split_whitespace().collect();
    let ok = !tokens.is_empty()
        && tokens.iter().all(|t| {
            *t == "hljs"
                || (t.starts_with("hljs-") || t.starts_with("language-"))
                    && t.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        });
    if ok { tokens.join(" ") } else { String::new() }
}

struct Frame {
    block: Block,
    /// The HTML tag that opened this frame, when from raw HTML.
    tag: Option<String>,
    raw_html: String,
}

impl Frame {
    fn new(block: Block) -> Frame {
        Frame {
            block,
            tag: None,
            raw_html: String::new(),
        }
    }
}

/// The tree builder shared by the Markdown walk and the raw-HTML
/// sanitiser.
struct Builder {
    roots: Vec<Block>,
    stack: Vec<Frame>,
    styles: Vec<(Option<String>, InlineStyle)>,
    /// Inline styles past the depth cap, by opening tag (`None`
    /// for Markdown emphasis): counted so their closers pop the
    /// right thing, never applied. Without the cap, `<strong>a `
    /// repeated makes every text node walk a stack as deep as the
    /// note is long — quadratic preview parses.
    suppressed_styles: Vec<Option<String>>,
    /// Inside a dropped-with-contents tag: (name, depth).
    skipping: Option<(String, usize)>,
    /// Raw author `<input>` becomes a task only through
    /// [`sanitize_html`]; in a Markdown note it is always dropped,
    /// so it can never shift the real tasks' indices.
    allow_task_inputs: bool,
    task_count: usize,
    /// Blocks past the nesting cap: counted, not pushed, so a note
    /// nested thousands deep cannot overflow the stack in parse,
    /// draw, or drop. Their text still lands in the deepest kept
    /// block.
    suppressed: usize,
}

impl Builder {
    fn new(allow_task_inputs: bool) -> Builder {
        Builder {
            roots: Vec::new(),
            stack: Vec::new(),
            styles: Vec::new(),
            suppressed_styles: Vec::new(),
            skipping: None,
            allow_task_inputs,
            task_count: 0,
            suppressed: 0,
        }
    }

    fn push_block(&mut self, block: Block, tag: Option<String>) {
        if self.stack.len() >= 100 {
            self.suppressed += 1;
            return;
        }
        self.stack.push(Frame {
            block,
            tag,
            raw_html: String::new(),
        });
    }

    /// Push an inline style, capped: past 64 deep the style is
    /// counted in `suppressed_styles` instead of applied (the
    /// text is already as bold/italic/linked as it can get).
    fn push_style(&mut self, tag: Option<String>, style: InlineStyle) {
        if self.styles.len() >= 64 {
            // Bounded: an unbounded list made every mismatched
            // closer scan all of it (quadratic on a crafted note).
            // Past the cap the exact nesting no longer matters —
            // the text is already fully styled.
            if self.suppressed_styles.len() < 4096 {
                self.suppressed_styles.push(tag);
            }
        } else {
            self.styles.push((tag, style));
        }
    }

    /// Pop one Markdown inline style (emphasis/strong/strike/link
    /// end), honouring the cap.
    fn pop_style(&mut self) {
        if self.suppressed_styles.last().is_some_and(|t| t.is_none()) {
            self.suppressed_styles.pop();
        } else {
            self.styles.pop();
        }
    }

    /// Close a raw-HTML inline tag: truncate the style stack to
    /// its opener, honouring the cap.
    fn close_html_style(&mut self, name: &str) {
        if let Some(at) = self
            .suppressed_styles
            .iter()
            .rposition(|t| t.as_deref() == Some(name))
        {
            self.suppressed_styles.truncate(at);
            return;
        }
        if let Some(at) = self
            .styles
            .iter()
            .rposition(|(t, _)| t.as_deref() == Some(name))
        {
            self.styles.truncate(at);
        }
    }

    fn append_block(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(frame) => frame.block.children.push(block),
            None => self.roots.push(block),
        }
    }

    fn pop_block(&mut self) {
        if self.suppressed > 0 {
            self.suppressed -= 1;
            return;
        }
        if let Some(frame) = self.stack.pop() {
            self.append_block(frame.block);
        }
    }

    /// Pop frames up to and including the nearest one matching
    /// `pred`; false when there is none.
    fn pop_until(&mut self, pred: impl Fn(&Frame) -> bool) -> bool {
        let Some(at) = self.stack.iter().rposition(pred) else {
            return false;
        };
        while self.stack.len() > at {
            self.pop_block();
        }
        true
    }

    fn add_span(&mut self, span: Span, source_line: usize) {
        if span.text.is_empty() && span.image.is_none() && !span.hard_break {
            return;
        }
        // Text with no open block gets a paragraph of its own;
        // whitespace between blocks does not.
        if self.stack.is_empty() {
            if span.text.trim().is_empty() && span.image.is_none() {
                return;
            }
            self.push_block(Block::new(BlockKind::Paragraph, source_line), None);
        }
        // Inside a code block, text is code, not spans.
        if let Some(frame) = self.stack.last_mut()
            && frame.block.kind == BlockKind::CodeBlock
        {
            frame.block.code.push_str(&span.text);
            return;
        }
        let frame = self.stack.last_mut().expect("a frame exists");
        if let Some(last) = frame.block.spans.last_mut()
            && last.same_style(&span)
            && span.image.is_none()
            && last.image.is_none()
            && !span.hard_break
            && !last.hard_break
        {
            last.text.push_str(&span.text);
            return;
        }
        frame.block.spans.push(span);
    }

    fn add_text(&mut self, text: &str, source_line: usize) {
        if self.skipping.is_some() || text.is_empty() {
            return;
        }
        let span = span_from_styles(text.to_string(), &self.styles);
        self.add_span(span, source_line);
    }

    /// A line break in the preview, however the source spelled it:
    /// a single newline, a two-space or `\` ending, or a `<br>`.
    fn add_break(&mut self, source_line: usize) {
        if self.skipping.is_some() {
            return;
        }
        let mut span = span_from_styles("\n".to_string(), &self.styles);
        span.hard_break = true;
        self.add_span(span, source_line);
    }

    /// Feed one raw-HTML tag through the sanitiser policy.
    fn html_tag(&mut self, tag: &HtmlTag, source_line: usize) {
        let name = tag.name.as_str();
        if let Some((skip_name, depth)) = &mut self.skipping {
            if name == skip_name {
                if tag.closing {
                    *depth -= 1;
                    if *depth == 0 {
                        self.skipping = None;
                    }
                } else if !tag.self_closing && !VOID_TAGS.contains(&name) {
                    *depth += 1;
                }
            }
            return;
        }
        if DROP_WITH_CONTENTS.contains(&name) {
            if !tag.closing && !tag.self_closing && !VOID_TAGS.contains(&name) {
                self.skipping = Some((name.to_string(), 1));
            }
            return;
        }
        if !KEPT_TAGS.contains(&name) {
            return; // unwrapped: the text stays
        }
        if tag.closing {
            match name {
                "strong" | "em" | "del" | "s" | "code" | "u" | "sub" | "sup" | "kbd" | "mark"
                | "a" | "span" => self.close_html_style(name),
                "br" | "hr" | "img" | "input" => {}
                _ => {
                    self.pop_until(|f| f.tag.as_deref() == Some(name));
                }
            }
            return;
        }
        match name {
            "br" => self.add_break(source_line),
            "hr" => {
                self.close_paragraph();
                self.append_block(Block::new(BlockKind::Rule, source_line));
            }
            "img" => {
                if let Some(src) = tag.attr("src")
                    && is_safe_img_src(src)
                {
                    let mut span = span_from_styles(String::new(), &self.styles);
                    span.image = Some(Image {
                        src: normalize_url(src),
                        alt: cap_chars(tag.attr("alt").unwrap_or(""), 4096),
                        title: cap_chars(tag.attr("title").unwrap_or(""), 1024),
                    });
                    self.add_span(span, source_line);
                }
                // A remote image is removed whole.
            }
            "input" => {
                // Only a marked task checkbox survives, and only in
                // the standalone sanitiser.
                let is_task = self.allow_task_inputs
                    && tag
                        .attr("type")
                        .is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
                    && tag.has_attr("disabled");
                if is_task {
                    let checked = tag.has_attr("checked");
                    let index = self.task_count;
                    self.task_count += 1;
                    let state = TaskState { checked, index };
                    match self
                        .stack
                        .iter_mut()
                        .rev()
                        .find(|f| f.block.kind == BlockKind::Item)
                    {
                        Some(frame) => frame.block.task = Some(state),
                        None => {
                            let mut item = Block::new(BlockKind::Item, source_line);
                            item.task = Some(state);
                            self.append_block(item);
                        }
                    }
                }
            }
            "strong" => self.push_style(Some(name.into()), InlineStyle::Bold),
            "em" => self.push_style(Some(name.into()), InlineStyle::Italic),
            "del" | "s" => self.push_style(Some(name.into()), InlineStyle::Strike),
            "code" => {
                // Inside <pre>, the code class names the language.
                let class = kept_class(tag);
                if let Some(frame) = self
                    .stack
                    .iter_mut()
                    .rev()
                    .find(|f| f.block.kind == BlockKind::CodeBlock)
                    && let Some(lang) = class
                        .split_whitespace()
                        .find_map(|t| t.strip_prefix("language-"))
                {
                    frame.block.code_lang = lang.to_string();
                }
                self.push_style(Some(name.into()), InlineStyle::Code(class));
            }
            "u" => self.push_style(Some(name.into()), InlineStyle::Underline),
            "sub" => self.push_style(Some(name.into()), InlineStyle::Sub),
            "sup" => self.push_style(Some(name.into()), InlineStyle::Sup),
            "kbd" => self.push_style(Some(name.into()), InlineStyle::Kbd),
            "mark" => self.push_style(Some(name.into()), InlineStyle::Mark),
            "span" => self.push_style(Some(name.into()), InlineStyle::SpanClass(kept_class(tag))),
            "a" => {
                let href = tag.attr("href").and_then(safe_href);
                self.push_style(
                    Some(name.into()),
                    InlineStyle::Link(href, cap_chars(tag.attr("title").unwrap_or(""), 1024)),
                );
            }
            // Table sections unwrap: rows sit directly under the
            // table, the shape the renderer and Markdown tables use.
            "thead" | "tbody" => {}
            // Block tags.
            _ => {
                self.close_paragraph();
                // A new item/cell/row closes the previous one.
                match name {
                    "li" => {
                        if self
                            .stack
                            .last()
                            .is_some_and(|f| f.block.kind == BlockKind::Item)
                        {
                            self.pop_block();
                        }
                    }
                    "td" | "th" => {
                        if self
                            .stack
                            .last()
                            .is_some_and(|f| f.block.kind == BlockKind::TableCell)
                        {
                            self.pop_block();
                        }
                    }
                    "tr" => {
                        while self.stack.last().is_some_and(|f| {
                            matches!(f.block.kind, BlockKind::TableCell | BlockKind::TableRow)
                        }) {
                            self.pop_block();
                        }
                    }
                    _ => {}
                }
                let kind = match name {
                    "p" => BlockKind::Paragraph,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => BlockKind::Heading,
                    "ul" | "ol" => BlockKind::List,
                    "li" => BlockKind::Item,
                    "blockquote" => BlockKind::BlockQuote,
                    "pre" => BlockKind::CodeBlock,
                    "table" => BlockKind::Table,
                    "thead" => BlockKind::TableHead,
                    "tbody" => BlockKind::TableHead,
                    "tr" => BlockKind::TableRow,
                    "th" | "td" => BlockKind::TableCell,
                    _ => BlockKind::Paragraph,
                };
                let mut block = Block::new(kind, source_line);
                if kind == BlockKind::Heading {
                    block.level = name[1..].parse().unwrap_or(1);
                    if let Some(id) = tag.attr("id") {
                        block.heading_id = cap_chars(id, 256);
                    }
                }
                if name == "ol" {
                    block.ordered_start = tag
                        .attr("start")
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .or(Some(1));
                }
                if kind == BlockKind::TableCell {
                    block.align = vec![match tag.attr("align") {
                        Some("left") => Align::Left,
                        Some("center") => Align::Center,
                        Some("right") => Align::Right,
                        _ => Align::None,
                    }];
                }
                self.push_block(block, Some(name.to_string()));
                if tag.self_closing {
                    self.pop_block();
                }
            }
        }
    }

    /// An unclosed dropped tag or inline HTML style must not leak
    /// past the block it started in: `<script>` with no close once
    /// swallowed the rest of the document, and an unclosed
    /// `<strong>` made every following paragraph bold.
    fn clear_html_state(&mut self) {
        self.skipping = None;
        self.styles.retain(|(tag, _)| tag.is_none());
        self.suppressed_styles.retain(|tag| tag.is_none());
    }

    fn close_paragraph(&mut self) {
        if self
            .stack
            .last()
            .is_some_and(|f| f.block.kind == BlockKind::Paragraph)
        {
            self.pop_block();
        }
    }

    fn finish(mut self) -> Vec<Block> {
        while !self.stack.is_empty() {
            self.pop_block();
        }
        self.roots
    }
}

/// Sanitise a raw HTML fragment into blocks under the 1.1.0 policy
/// (the DOMPurify pass, as a tree). `base_line` is the source line
/// the fragment starts on.
#[allow(clippy::manual_strip)] // rest[4..] after the "<!--" check is the point
fn sanitize_fragment(html: &str, base_line: usize, allow_task_inputs: bool, builder: &mut Builder) {
    let saved_allow = builder.allow_task_inputs;
    builder.allow_task_inputs = allow_task_inputs;
    let limits = TagLimits::of(html);
    let mut i = 0;
    let mut line = base_line;
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            let end = rest[4..].find("-->").map_or(html.len(), |j| i + 4 + j + 3);
            line += html[i..end].matches('\n').count();
            i = end;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            let end = rest.find('>').map_or(html.len(), |j| i + j + 1);
            line += html[i..end].matches('\n').count();
            i = end;
            continue;
        }
        if rest.starts_with('<')
            && let Some(tag) = parse_html_tag_at(rest, i, &limits)
        {
            builder.html_tag(&tag, line);
            line += html[i..i + tag.len].matches('\n').count();
            i += tag.len;
            continue;
        }
        // Text up to the next '<'.
        let first = rest.chars().next().map_or(1, char::len_utf8);
        let end = rest[first..]
            .find('<')
            .map_or(html.len(), |j| i + first + j);
        let text = decode_entities(&html[i..end], false);
        builder.add_text(&text, line);
        line += html[i..end].matches('\n').count();
        i = end;
    }
    builder.allow_task_inputs = saved_allow;
}

/// Sanitise raw HTML into a block tree — the standalone form of the
/// policy, with marked task checkboxes kept live and indexed.
pub fn sanitize_html(html: &str) -> Vec<Block> {
    if html.is_empty() {
        return Vec::new();
    }
    let mut builder = Builder::new(true);
    sanitize_fragment(html, 1, true, &mut builder);
    let mut blocks = builder.finish();
    assign_task_indices(&mut blocks);
    blocks
}

fn assign_task_indices(blocks: &mut [Block]) {
    fn walk(blocks: &mut [Block], next: &mut usize) {
        for block in blocks {
            if let Some(task) = &mut block.task {
                task.index = *next;
                *next += 1;
            }
            walk(&mut block.children, next);
        }
    }
    walk(blocks, &mut 0);
}

// ---------------------------------------------------------------------------
// Heading ids
// ---------------------------------------------------------------------------

/// GitHub slug: lowercase, punctuation removed, spaces to hyphens.
fn slugify(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c == ' ' || c == '\n' {
            out.push('-');
        } else if c.is_alphanumeric() || c == '-' || c == '_' {
            out.extend(c.to_lowercase());
        }
    }
    out
}

fn assign_heading_ids(blocks: &mut [Block]) {
    fn walk(blocks: &mut [Block], counts: &mut HashMap<String, usize>, used: &mut HashSet<String>) {
        for block in blocks {
            if block.kind == BlockKind::Heading && !block.heading_id.is_empty() {
                used.insert(block.heading_id.clone());
            }
            if block.kind == BlockKind::Heading && block.heading_id.is_empty() {
                let base = slugify(&block.text());
                let mut n = *counts.get(&base).unwrap_or(&0);
                let mut candidate = if n == 0 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                };
                while used.contains(&candidate) {
                    n += 1;
                    candidate = format!("{base}-{n}");
                }
                counts.insert(base, n + 1);
                used.insert(candidate.clone());
                block.heading_id = candidate;
            }
            walk(&mut block.children, counts, used);
        }
    }
    walk(blocks, &mut HashMap::new(), &mut HashSet::new());
}

// ---------------------------------------------------------------------------
// Markdown parse
// ---------------------------------------------------------------------------

fn options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options
}

fn shift_source_lines(block: &mut Block, by: usize) {
    block.source_line += by;
    for child in &mut block.children {
        shift_source_lines(child, by);
    }
}

/// Parse note Markdown into a document tree.
pub fn parse(content: &str) -> Document {
    parse_with_resolver(content, &|src| src.to_string())
}

/// [`parse`] with a resolver rewriting relative image sources (the
/// app resolves them against the note's folder; the sanitiser then
/// judges the result, as in 1.1.0).
pub fn parse_with_resolver(content: &str, resolve_image: &dyn Fn(&str) -> String) -> Document {
    // Iterative over segments: an unclosed dropped tag
    // (`<script>` with no close) makes the Markdown parser
    // swallow the rest of the note as one raw HTML block; the
    // part after the first blank line is Markdown again and is
    // queued as the next segment. This used to recurse once per
    // unclosed tag — 5,000 of them (85 KB) overflowed the stack
    // and aborted the process. Splits are also capped: past the
    // cap the remainder is sanitised as one HTML fragment (tags
    // dropped, text kept) instead of re-parsed, so a note built
    // from nothing but unclosed scripts stays linear-ish.
    const MAX_UNCLOSED_SPLITS: usize = 32;
    let mut splits = 0usize;
    let mut blocks: Vec<Block> = Vec::new();
    let mut front_matter_lines = 0usize;
    // (segment text, line shift for its blocks)
    // Borrowed for the common single segment: copying the whole
    // note before parsing it is pure waste on a large note.
    let mut work: std::collections::VecDeque<(std::borrow::Cow<'_, str>, usize)> =
        std::collections::VecDeque::from([(std::borrow::Cow::Borrowed(content), 0)]);
    let mut first = true;
    while let Some((segment, shift)) = work.pop_front() {
        let (mut seg_blocks, deferred, fm_lines) =
            parse_segment(&segment, resolve_image, &mut splits, MAX_UNCLOSED_SPLITS);
        if first {
            front_matter_lines = fm_lines;
            first = false;
        }
        if shift > 0 {
            for block in &mut seg_blocks {
                shift_source_lines(block, shift);
            }
        }
        blocks.append(&mut seg_blocks);
        if let Some((rest, rest_shift)) = deferred {
            work.push_front((std::borrow::Cow::Owned(rest), shift + rest_shift));
        }
    }
    assign_heading_ids(&mut blocks);
    assign_task_indices(&mut blocks);
    Document {
        blocks,
        front_matter_lines,
    }
}

/// Whether `raw` opens a dropped-with-contents tag more often
/// than it closes it. One pass, no lowercased copy of the block.
fn has_unclosed_drop(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let mut counts: Vec<(&str, i64)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let closing = bytes.get(j) == Some(&b'/');
        if closing {
            j += 1;
        }
        let name_start = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
            j += 1;
        }
        if j > name_start {
            let name = &raw[name_start..j];
            if let Some(tag) = DROP_WITH_CONTENTS
                .iter()
                .find(|t| t.eq_ignore_ascii_case(name))
            {
                let entry = match counts.iter_mut().find(|(t, _)| t == tag) {
                    Some(entry) => entry,
                    None => {
                        counts.push((tag, 0));
                        counts.last_mut().expect("just pushed")
                    }
                };
                entry.1 += if closing { -1 } else { 1 };
            }
        }
        i = j.max(i + 1);
    }
    counts.iter().any(|(_, n)| *n > 0)
}

/// Parse one segment. Returns its blocks, an optional deferred
/// remainder (text after an unclosed dropped tag's first blank
/// line, with the line shift for its blocks), and the segment's
/// front-matter line count.
fn parse_segment(
    content: &str,
    resolve_image: &dyn Fn(&str) -> String,
    splits: &mut usize,
    max_splits: usize,
) -> (Vec<Block>, Option<(String, usize)>, usize) {
    let (body, fm_lines) = strip_front_matter(content);
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(body.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of =
        |byte: usize| -> usize { fm_lines + line_starts.partition_point(|&start| start <= byte) };

    let mut builder = Builder::new(false);
    let mut deferred: Option<(String, usize)> = None;
    let mut image_collect: Option<ImageCollect> = None;
    let parser = Parser::new_ext(body, options()).into_offset_iter();
    for (event, range) in parser {
        let source_line = line_of(range.start);
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    builder.push_block(Block::new(BlockKind::Paragraph, source_line), None)
                }
                Tag::Heading { level, .. } => {
                    let mut block = Block::new(BlockKind::Heading, source_line);
                    block.level = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    builder.push_block(block, None);
                }
                Tag::BlockQuote(_) => {
                    builder.push_block(Block::new(BlockKind::BlockQuote, source_line), None)
                }
                Tag::CodeBlock(kind) => {
                    let mut block = Block::new(BlockKind::CodeBlock, source_line);
                    if let CodeBlockKind::Fenced(info) = kind {
                        block.code_lang =
                            cap_chars(info.split_whitespace().next().unwrap_or(""), 64);
                    }
                    builder.push_block(block, None);
                }
                Tag::HtmlBlock => {
                    // Raw HTML accumulates, then sanitises into
                    // blocks spliced in place of this frame.
                    let mut frame = Frame::new(Block::new(BlockKind::Paragraph, source_line));
                    frame.tag = Some("\0html-block".to_string());
                    builder.stack.push(frame);
                }
                Tag::List(start) => {
                    let mut block = Block::new(BlockKind::List, source_line);
                    block.ordered_start = start;
                    builder.push_block(block, None);
                }
                Tag::Item => builder.push_block(Block::new(BlockKind::Item, source_line), None),
                Tag::Table(alignments) => {
                    let mut block = Block::new(BlockKind::Table, source_line);
                    block.align = alignments
                        .iter()
                        .map(|a| match a {
                            pulldown_cmark::Alignment::None => Align::None,
                            pulldown_cmark::Alignment::Left => Align::Left,
                            pulldown_cmark::Alignment::Center => Align::Center,
                            pulldown_cmark::Alignment::Right => Align::Right,
                        })
                        .collect();
                    builder.push_block(block, None);
                }
                Tag::TableHead => {
                    builder.push_block(Block::new(BlockKind::TableHead, source_line), None)
                }
                Tag::TableRow => {
                    builder.push_block(Block::new(BlockKind::TableRow, source_line), None)
                }
                Tag::TableCell => {
                    builder.push_block(Block::new(BlockKind::TableCell, source_line), None)
                }
                Tag::Emphasis => builder.push_style(None, InlineStyle::Italic),
                Tag::Strong => builder.push_style(None, InlineStyle::Bold),
                Tag::Strikethrough => builder.push_style(None, InlineStyle::Strike),
                Tag::Link {
                    dest_url, title, ..
                } => {
                    let href = safe_href(&dest_url);
                    builder.push_style(None, InlineStyle::Link(href, cap_chars(&title, 1024)));
                }
                Tag::Image {
                    dest_url, title, ..
                } => {
                    let src = if is_relative_src(&dest_url) {
                        resolve_image(&dest_url)
                    } else {
                        dest_url.to_string()
                    };
                    image_collect = Some((
                        Image {
                            src,
                            alt: String::new(),
                            title: cap_chars(&title, 1024),
                        },
                        builder.styles.clone(),
                    ));
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    // The paragraph may already have been split by
                    // inline block HTML; pop up to it if it is open.
                    if builder
                        .stack
                        .iter()
                        .any(|f| f.block.kind == BlockKind::Paragraph && f.tag.is_none())
                    {
                        builder
                            .pop_until(|f| f.block.kind == BlockKind::Paragraph && f.tag.is_none());
                    } else {
                        builder.close_paragraph();
                    }
                    builder.clear_html_state();
                }
                TagEnd::Heading(_)
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::Table
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::TableCell => {
                    builder.pop_block();
                    builder.clear_html_state();
                }
                TagEnd::HtmlBlock => {
                    if let Some(frame) = builder.stack.pop() {
                        let base_line = frame.block.source_line;
                        // An unclosed dropped tag (script, style…)
                        // makes the Markdown parser swallow the
                        // rest of the note as raw HTML. The tag's
                        // block ends at the first blank line; what
                        // follows is Markdown again, queued as the
                        // next segment by the caller.
                        let raw = frame.raw_html;
                        let split = if has_unclosed_drop(&raw) {
                            raw.find("\n\n").map(|at| at + 2)
                        } else {
                            None
                        };
                        match split {
                            Some(at) if at < raw.len() && deferred.is_none() => {
                                sanitize_fragment(&raw[..at], base_line, false, &mut builder);
                                builder.clear_html_state();
                                let rest_line = base_line + raw[..at].matches('\n').count();
                                if *splits < max_splits {
                                    *splits += 1;
                                    deferred = Some((raw[at..].to_string(), rest_line));
                                } else {
                                    // Split cap reached: keep the
                                    // text, drop the tags, no
                                    // further Markdown re-parse.
                                    sanitize_fragment(&raw[at..], rest_line, false, &mut builder);
                                }
                            }
                            _ => {
                                sanitize_fragment(&raw, base_line, false, &mut builder);
                            }
                        }
                    }
                    builder.clear_html_state();
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => {
                    builder.pop_style();
                }
                TagEnd::Image => {
                    if let Some((mut image, styles)) = image_collect.take()
                        && is_safe_img_src(&image.src)
                    {
                        image.alt = cap_chars(&image.alt, 4096);
                        image.src = normalize_url(&image.src);
                        let mut span = span_from_styles(String::new(), &styles);
                        span.image = Some(image);
                        builder.add_span(span, source_line);
                    }
                    // A remote image is removed whole.
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((image, _)) = &mut image_collect {
                    image.alt.push_str(&text);
                } else {
                    builder.add_text(&text, source_line);
                }
            }
            Event::Code(text) => {
                if let Some((image, _)) = &mut image_collect {
                    image.alt.push_str(&text);
                } else if builder.skipping.is_none() {
                    let mut styles = builder.styles.clone();
                    styles.push((None, InlineStyle::Code(String::new())));
                    let span = span_from_styles(text.to_string(), &styles);
                    builder.add_span(span, source_line);
                }
            }
            Event::Html(html) => {
                if let Some(frame) = builder.stack.last_mut()
                    && frame.tag.as_deref() == Some("\0html-block")
                {
                    frame.raw_html.push_str(&html);
                }
            }
            Event::InlineHtml(html) => {
                let trimmed = html.trim();
                if trimmed.starts_with("<!--") || trimmed.starts_with("<!") {
                    // Comments and declarations drop.
                } else if let Some(tag) = parse_html_tag(trimmed) {
                    builder.html_tag(&tag, source_line);
                }
            }
            // A single newline is a line break, not a space (see
            // the module note): the preview shows the lines that
            // were typed. A blank line is still a new paragraph —
            // the parser never reports that as a soft break.
            Event::SoftBreak | Event::HardBreak => {
                if image_collect.is_none() {
                    builder.add_break(source_line);
                }
            }
            Event::Rule => {
                builder.append_block(Block::new(BlockKind::Rule, source_line));
            }
            Event::FootnoteReference(label) => {
                if image_collect.is_none() {
                    builder.add_text(&format!("[^{label}]"), source_line);
                }
            }
            Event::TaskListMarker(checked) => {
                let index = builder.task_count;
                builder.task_count += 1;
                if let Some(frame) = builder
                    .stack
                    .iter_mut()
                    .rev()
                    .find(|f| f.block.kind == BlockKind::Item)
                {
                    frame.block.task = Some(TaskState { checked, index });
                }
            }
            _ => {}
        }
    }
    (builder.finish(), deferred, fm_lines)
}

/// The byte offset of each task's state character (`[ ]` / `[x]`),
/// in document order — found through the same parse, so tasks
/// inside blockquotes count and look-alikes inside code fences and
/// front matter do not.
pub fn task_positions(content: &str) -> Vec<usize> {
    let (body, _) = strip_front_matter(content);
    let offset = content.len() - body.len();
    let mut out = Vec::new();
    for (event, range) in Parser::new_ext(body, options()).into_offset_iter() {
        if let Event::TaskListMarker(_) = event {
            // The marker range covers the checkbox; the state
            // character sits one byte after the '['.
            let slice = &body[range.clone()];
            let at = slice
                .find('[')
                .map(|j| range.start + j + 1)
                .or_else(|| body[range.start..].find('[').map(|j| range.start + j + 1));
            if let Some(at) = at {
                out.push(offset + at);
            }
        }
    }
    out
}

/// The Nth task's (position, checked), 1.1.0's findTaskCheckbox.
pub fn find_task_checkbox(content: &str, index: usize) -> Option<(usize, bool)> {
    let positions = task_positions(content);
    let pos = *positions.get(index)?;
    let checked = matches!(content.as_bytes().get(pos), Some(b'x') | Some(b'X'));
    Some((pos, checked))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from markdown.test.ts (42 tests). Name mapping: the
    // describe prefix and spaces become underscores, "(fixture corpus)" is dropped, "<br>" becomes
    // "br", "---" becomes "dashes". 1.1.0 asserted on sanitised
    // HTML; here the same property is asserted on the tree.
    // data-line anchors are the blocks' source_line.

    #[test]
    fn entity_window_never_slices_inside_a_character() {
        // Byte 34 falls inside the twelfth euro sign; the old
        // fixed-width slice panicked on this href-shaped text.
        let text = "&\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}\u{20ac}";
        assert_eq!(decode_entities(text, false), text);
        assert_eq!(decode_entities("&amp;", false), "&");
    }

    #[test]
    fn crafted_unclosed_tags_do_not_hang_the_parse() {
        // Past the style cap, mismatched closers used to scan an
        // unbounded suppressed list: quadratic on a crafted note.
        let mut text = "<strong>".repeat(50_000);
        text.push_str(&"</em>".repeat(50_000));
        let document = parse(&text);
        assert!(!document.blocks.is_empty());
    }

    fn all_text(blocks: &[Block]) -> String {
        blocks.iter().map(Block::text).collect()
    }
    fn find_tasks(blocks: &[Block]) -> Vec<TaskState> {
        fn walk(blocks: &[Block], out: &mut Vec<TaskState>) {
            for b in blocks {
                if let Some(t) = b.task {
                    out.push(t);
                }
                walk(&b.children, out);
            }
        }
        let mut out = Vec::new();
        walk(blocks, &mut out);
        out
    }
    fn spans_of(blocks: &[Block]) -> Vec<&Span> {
        fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Span>) {
            for b in blocks {
                out.extend(b.spans.iter());
                walk(&b.children, out);
            }
        }
        let mut out = Vec::new();
        walk(blocks, &mut out);
        out
    }
    fn images_of(blocks: &[Block]) -> Vec<&Image> {
        spans_of(blocks)
            .iter()
            .filter_map(|s| s.image.as_ref())
            .collect()
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_keeps_safe_markdown_html_untouched() {
        let blocks = sanitize_html("<p>Hello <strong>world</strong></p>");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(all_text(&blocks), "Hello world");
        assert!(
            spans_of(&blocks)
                .iter()
                .any(|s| s.bold && s.text == "world")
        );
        let blocks = sanitize_html("<h2>Title</h2><ul><li>one</li></ul>");
        assert_eq!(blocks[0].kind, BlockKind::Heading);
        assert_eq!(blocks[0].level, 2);
        assert_eq!(blocks[1].kind, BlockKind::List);
        assert_eq!(all_text(&blocks), "Titleone");
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_drops_script_style_and_iframe_with_their_contents() {
        assert_eq!(
            all_text(&sanitize_html("<p>a</p><script>alert(1)</script>")),
            "a"
        );
        assert_eq!(
            all_text(&sanitize_html("<style>body{display:none}</style><p>x</p>")),
            "x"
        );
        assert!(sanitize_html("<iframe src=\"https://evil.example\"></iframe>").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_drops_svg_and_math_with_their_contents() {
        assert!(sanitize_html("<svg><a href=\"https://x\"><text>hi</text></a></svg>").is_empty());
        assert!(sanitize_html("<math><mi>x</mi></math>").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_drops_forms_and_form_controls_with_their_contents() {
        assert!(
            sanitize_html("<form action=\"https://evil.example\"><p>fake</p></form>").is_empty()
        );
        assert!(sanitize_html("<input type=\"text\" value=\"x\">").is_empty());
        assert!(sanitize_html("<button>Click</button>").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_unwraps_unknown_tags_but_keeps_their_text() {
        let blocks = sanitize_html("<div>keep <section>this</section></div>");
        assert_eq!(all_text(&blocks), "keep this");
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_strips_event_handlers_styles_and_other_attributes() {
        let blocks = sanitize_html("<p onclick=\"evil()\" style=\"color:red\">x</p>");
        assert_eq!(all_text(&blocks), "x");
        assert_eq!(blocks[0].kind, BlockKind::Paragraph);
        let blocks = sanitize_html("<strong onmouseover=\"evil()\">y</strong>");
        assert!(spans_of(&blocks).iter().any(|s| s.bold && s.text == "y"));
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_removes_javascript_hrefs_plain_and_entity_encoded() {
        for html in [
            "<a href=\"javascript:alert(1)\">x</a>",
            "<a href=\"java&#115;cript:alert(1)\">x</a>",
            "<a href=\"JaVaScRiPt:alert(1)\">x</a>",
        ] {
            let blocks = sanitize_html(html);
            assert_eq!(all_text(&blocks), "x");
            assert!(spans_of(&blocks).iter().all(|s| s.link.is_none()), "{html}");
        }
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_removes_other_dangerous_schemes_from_hrefs() {
        for html in [
            "<a href=\"data:text/html;base64,PHNjcmlwdD4=\">x</a>",
            "<a href=\"vbscript:msgbox(1)\">x</a>",
        ] {
            let blocks = sanitize_html(html);
            assert!(spans_of(&blocks).iter().all(|s| s.link.is_none()), "{html}");
        }
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_keeps_https_http_mailto_tel_and_anchor_hrefs_adding_rel()
     {
        // No rel in a tree — links open externally by construction.
        // tel: is the one 1.1.0 scheme no longer kept: a note link
        // must never hand the shell a scheme that launches programs,
        // so a tel: href is dropped and only its text remains.
        assert!(
            spans_of(&sanitize_html("<a href=\"tel:+123\">call</a>"))
                .iter()
                .all(|s| s.link.is_none())
        );
        for (html, href) in [
            (
                "<a href=\"https://example.com\">x</a>",
                "https://example.com",
            ),
            ("<a href=\"mailto:a@b.c\">m</a>", "mailto:a@b.c"),
            ("<a href=\"#part\">a</a>", "#part"),
            ("<a href=\"notes/other.md\">r</a>", "notes/other.md"),
        ] {
            let blocks = sanitize_html(html);
            assert!(
                spans_of(&blocks)
                    .iter()
                    .any(|s| s.link.as_deref() == Some(href)),
                "{html}"
            );
        }
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_drops_remote_images_entirely_offline_no_tracking_pixels()
     {
        let blocks = sanitize_html("<p>a</p><img src=\"https://evil.example/x.png\" alt=\"x\">");
        assert_eq!(all_text(&blocks), "a");
        assert!(images_of(&blocks).is_empty());
        assert!(sanitize_html("<img src=\"//evil.example/x.png\">").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_keeps_raster_data_images_drops_svg_and_html_data_uris()
     {
        let blocks = sanitize_html("<img src=\"data:image/png;base64,iVBOR\" alt=\"dot\">");
        assert_eq!(images_of(&blocks).len(), 1);
        assert_eq!(images_of(&blocks)[0].src, "data:image/png;base64,iVBOR");
        assert!(sanitize_html("<img src=\"data:image/svg+xml;base64,PHN2Zz4=\">").is_empty());
        assert!(sanitize_html("<img src=\"data:text/html;base64,PHNjcmlwdD4=\">").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_turns_a_marked_task_checkbox_into_a_live_indexed_checkbox()
     {
        let blocks = sanitize_html("<ul><li><input type=\"checkbox\" disabled> todo</li></ul>");
        let tasks = find_tasks(&blocks);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].index, 0);
        assert!(!tasks[0].checked);
        assert!(all_text(&blocks).contains("todo"));
        let blocks = sanitize_html("<input type=\"checkbox\" disabled checked>");
        let tasks = find_tasks(&blocks);
        assert_eq!(tasks.len(), 1);
        assert!(tasks[0].checked);
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_drops_checkboxes_that_are_not_marked_task_items() {
        assert!(sanitize_html("<input type=\"checkbox\">").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_escapes_text_nodes() {
        // In a tree the text is just text; nothing to escape.
        let blocks = sanitize_html("<p>1 < 2 & 3</p>");
        assert_eq!(all_text(&blocks), "1 < 2 & 3");
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_drops_comments() {
        assert_eq!(all_text(&sanitize_html("<p>a</p><!-- secret -->")), "a");
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_returns_an_empty_string_for_empty_input() {
        assert!(sanitize_html("").is_empty());
    }

    #[test]
    fn sanitize_markdown_html_dompurify_policy_allows_only_the_revamp_attribute_allowances() {
        let blocks = sanitize_html("<code class=\"hljs language-js\">x</code>");
        assert!(
            spans_of(&blocks)
                .iter()
                .any(|s| s.class_name == "hljs language-js")
        );
        let blocks = sanitize_html("<span class=\"hljs-keyword\">k</span>");
        assert!(
            spans_of(&blocks)
                .iter()
                .any(|s| s.class_name == "hljs-keyword")
        );
        let blocks = sanitize_html("<code class=\"evil\">x</code>");
        assert!(spans_of(&blocks).iter().all(|s| s.class_name.is_empty()));
        let blocks = sanitize_html("<p class=\"hljs\">x</p>");
        assert!(spans_of(&blocks).iter().all(|s| s.class_name.is_empty()));
        let blocks = sanitize_html("<h2 id=\"part\">t</h2>");
        assert_eq!(blocks[0].heading_id, "part");
        let blocks = sanitize_html("<p id=\"x\">t</p>");
        assert!(blocks[0].heading_id.is_empty());
        let blocks = sanitize_html("<ol start=\"3\"><li>x</li></ol>");
        assert_eq!(blocks[0].ordered_start, Some(3));
        let blocks = sanitize_html("<table><tr><td align=\"center\">x</td></tr></table>");
        assert_eq!(blocks[0].children[0].children[0].align, vec![Align::Center]);
        let blocks = sanitize_html("<table><tr><td align=\"evil\">x</td></tr></table>");
        assert_eq!(blocks[0].children[0].children[0].align, vec![Align::None]);
        let blocks =
            sanitize_html("<p><u>u</u> <sub>s</sub> <sup>p</sup> <kbd>k</kbd> <mark>m</mark></p>");
        let spans = spans_of(&blocks);
        assert!(spans.iter().any(|s| s.underline && s.text == "u"));
        assert!(spans.iter().any(|s| s.sub && s.text == "s"));
        assert!(spans.iter().any(|s| s.sup && s.text == "p"));
        assert!(spans.iter().any(|s| s.kbd && s.text == "k"));
        assert!(spans.iter().any(|s| s.mark && s.text == "m"));
    }

    // The name is 1.1.0's, kept for the test-name map
    // (tests/guards.rs); the soft-newline half of it is the one
    // deliberate change from 1.1.0 (see the module note): a typed
    // newline is a line break in the preview now, where marked
    // with `breaks: false` joined the lines with a space.
    #[test]
    fn render_markdown_renders_gfm_with_heading_ids_and_no_br_for_soft_newlines() {
        let doc = parse("# Hello World\n\nline one\nline two");
        assert_eq!(doc.blocks[0].heading_id, "hello-world");
        let para = &doc.blocks[1];
        assert_eq!(para.text(), "line one\nline two");
        assert_eq!(
            para.spans.iter().filter(|s| s.hard_break).count(),
            1,
            "one break span, carrying the newline the preview lays out"
        );
    }

    #[test]
    fn render_markdown_highlights_fenced_code_with_hljs_classes() {
        // The tree carries the language; colours come from highlight.
        let doc = parse("```js\nconst x = 1;\n```");
        assert_eq!(doc.blocks[0].kind, BlockKind::CodeBlock);
        assert_eq!(doc.blocks[0].code_lang, "js");
        assert!(doc.blocks[0].code.contains("const x = 1;"));
        assert!(!crate::model::highlight::highlight(&doc.blocks[0].code, "js").is_empty());
    }

    #[test]
    fn render_markdown_stamps_data_line_anchors_on_block_elements() {
        let doc = parse("first para\n\nsecond para");
        assert_eq!(doc.blocks[0].source_line, 1);
        assert_eq!(doc.blocks[1].source_line, 3);
    }

    #[test]
    fn render_markdown_strips_yaml_front_matter_before_parsing() {
        let doc = parse("---\ntitle: Test\n---\n\n# Real heading");
        assert!(all_text(&doc.blocks).contains("Real heading"));
        assert!(!all_text(&doc.blocks).contains("title: Test"));
        assert_eq!(doc.front_matter_lines, 3);
        assert_eq!(doc.blocks[0].source_line, 5);
    }

    // Original: does not strip a --- pair around ordinary prose.
    #[test]
    fn render_markdown_does_not_strip_a_dashes_pair_around_ordinary_prose() {
        let doc = parse("---\njust some prose\n---\n\nafter");
        assert!(all_text(&doc.blocks).contains("just some prose"));
        assert!(all_text(&doc.blocks).contains("after"));
    }

    // Original: strips an empty --- block.
    #[test]
    fn render_markdown_strips_an_empty_dashes_block() {
        let doc = parse("---\n\n---\n\nbody text");
        assert!(all_text(&doc.blocks).contains("body text"));
        assert_eq!(doc.front_matter_lines, 3);
    }

    #[test]
    fn render_markdown_keeps_the_paragraph_anchor_when_raw_html_sits_between_blocks() {
        let doc = parse("# Title\n\n<p>raw para</p>\n\nreal para");
        assert_eq!(doc.blocks[0].kind, BlockKind::Heading);
        assert_eq!(doc.blocks[0].source_line, 1);
        assert!(doc.blocks.iter().any(|b| b.text() == "raw para"));
        let real = doc
            .blocks
            .iter()
            .find(|b| b.text() == "real para")
            .expect("real para block");
        assert_eq!(real.source_line, 5);
    }

    #[test]
    fn render_markdown_rewrites_relative_image_srcs_through_the_resolver_and_keeps_them() {
        let doc = parse_with_resolver("![alt](pic.png)", &|src| {
            format!("asset://localhost/Notes/{src}")
        });
        let images = images_of(&doc.blocks);
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].src, "asset://localhost/Notes/pic.png");
    }

    #[test]
    fn render_markdown_drops_remote_images_even_after_rendering() {
        let doc = parse("![x](https://evil.example/x.png)");
        assert!(images_of(&doc.blocks).is_empty());
        assert!(!all_text(&doc.blocks).contains("evil.example"));
    }

    #[test]
    fn render_markdown_renders_task_lists_with_live_indexed_checkboxes() {
        let doc = parse("- [ ] one\n- [x] two");
        let tasks = doc.tasks();
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].index, 0);
        assert!(!tasks[0].checked);
        assert_eq!(tasks[1].index, 1);
        assert!(tasks[1].checked);
    }

    #[test]
    fn render_markdown_never_stamps_a_raw_author_html_checkbox_as_a_task() {
        let doc = parse("- [ ] real\n\n<input type=\"checkbox\" disabled> fake");
        let tasks = doc.tasks();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].index, 0);
    }

    #[test]
    fn render_markdown_keeps_data_line_anchors_aligned_when_block_html_splits_a_paragraph() {
        let doc = parse("intro text <div><ul><li>one</li></ul></div> tail\n\nafter para");
        assert_eq!(doc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(doc.blocks[0].source_line, 1);
        assert!(doc.blocks[0].text().contains("intro text"));
        let after = doc
            .blocks
            .iter()
            .find(|b| b.text() == "after para")
            .expect("after para block");
        assert_eq!(after.source_line, 3);
        assert!(all_text(&doc.blocks).contains("one"));
    }

    #[test]
    fn render_markdown_keeps_data_line_anchors_aligned_after_an_html_comment_block() {
        let doc = parse("<!-- a comment -->\n\nfirst para");
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].source_line, 3);
    }

    #[test]
    fn render_markdown_does_not_let_author_supplied_data_line_attributes_survive() {
        // There is no data-line in the tree; source_line is ours.
        let blocks = sanitize_html("<p data-line=\"99\">x</p>");
        assert_eq!(blocks[0].source_line, 1);
        assert_eq!(all_text(&blocks), "x");
    }

    // The fixture corpus: 1.1.0 pinned byte-identical HTML against a
    // reference marked instance. The tree port pins the same
    // content, structure and anchors per fixture.
    #[test]
    fn render_markdown_replicates_md_parse_fixture_corpus_headings() {
        let doc = parse("# Title\n\n## Section One\n\nbody text");
        assert_eq!(doc.blocks.len(), 3);
        assert_eq!(doc.blocks[0].heading_id, "title");
        assert_eq!(doc.blocks[1].heading_id, "section-one");
        assert_eq!(doc.blocks[1].level, 2);
        assert_eq!(doc.blocks[2].text(), "body text");
    }

    #[test]
    fn render_markdown_replicates_md_parse_fixture_corpus_tasks() {
        let doc = parse("- [ ] one\n- [x] two\n\n1. first\n2. second");
        assert_eq!(doc.tasks().len(), 2);
        assert_eq!(doc.blocks[1].kind, BlockKind::List);
        assert_eq!(doc.blocks[1].ordered_start, Some(1));
        assert_eq!(doc.blocks[1].children.len(), 2);
    }

    #[test]
    fn render_markdown_replicates_md_parse_fixture_corpus_code() {
        let doc = parse("```js\nconst x = 1;\n```\n\ninline `code` here");
        assert_eq!(doc.blocks[0].code_lang, "js");
        assert!(
            spans_of(&doc.blocks[1..])
                .iter()
                .any(|s| s.code && s.text == "code")
        );
    }

    #[test]
    fn render_markdown_replicates_md_parse_fixture_corpus_table() {
        let doc = parse("| A | B |\n| --- | --- |\n| 1 | 2 |");
        assert_eq!(doc.blocks[0].kind, BlockKind::Table);
        assert_eq!(all_text(&doc.blocks), "AB12");
    }

    #[test]
    fn render_markdown_replicates_md_parse_fixture_corpus_raw_html() {
        let doc = parse("before\n\n<p>raw para</p>\n\nafter");
        let texts: Vec<String> = doc.blocks.iter().map(Block::text).collect();
        assert_eq!(texts, ["before", "raw para", "after"]);
        assert_eq!(doc.blocks[2].source_line, 5);
    }

    #[test]
    fn render_markdown_replicates_md_parse_fixture_corpus_links() {
        let doc = parse("a [link](https://example.com) and an [anchor](#section-one)");
        let links: Vec<&str> = spans_of(&doc.blocks)
            .iter()
            .filter_map(|s| s.link.as_deref())
            .collect();
        assert_eq!(links, ["https://example.com", "#section-one"]);
    }

    #[test]
    fn find_task_checkbox_locates_tasks_in_document_order_including_inside_code_free_lists() {
        let content = "- [ ] one\n- [x] two\n\ntext\n\n- [ ] three";
        let (pos, checked) = find_task_checkbox(content, 0).expect("first");
        assert_eq!(&content[pos..pos + 1], " ");
        assert!(!checked);
        let (pos, checked) = find_task_checkbox(content, 1).expect("second");
        assert_eq!(&content[pos..pos + 1], "x");
        assert!(checked);
        let (pos, _) = find_task_checkbox(content, 2).expect("third");
        assert_eq!(&content[pos - 1..pos + 2], "[ ]");
    }

    #[test]
    fn find_task_checkbox_does_not_count_task_looking_lines_inside_fenced_code() {
        let content = "```\n- [ ] not a task\n```\n\n- [ ] real";
        let (pos, _) = find_task_checkbox(content, 0).expect("real task");
        assert!(pos > content.find("real").unwrap() - 10);
        assert_eq!(find_task_checkbox(content, 1), None);
    }

    #[test]
    fn find_task_checkbox_flips_the_real_task_when_a_fenced_copy_of_it_comes_first() {
        let content = "```\n- [ ] task\n```\n\n- [ ] task";
        let (pos, checked) = find_task_checkbox(content, 0).expect("real task");
        assert!(pos > content.rfind("```").unwrap());
        assert_eq!(&content[pos - 1..pos + 2], "[ ]");
        assert!(!checked);
    }

    #[test]
    fn find_task_checkbox_counts_tasks_inside_blockquotes() {
        let content = "> - [ ] quoted task";
        let (pos, _) = find_task_checkbox(content, 0).expect("quoted task");
        assert_eq!(&content[pos..pos + 1], " ");
    }

    #[test]
    fn find_task_checkbox_ignores_task_looking_lines_inside_front_matter_and_offsets_positions() {
        let content = "---\ntitle: Test\n---\n\n- [ ] real task";
        let (pos, _) = find_task_checkbox(content, 0).expect("real task");
        assert_eq!(&content[pos..pos + 1], " ");
        assert_eq!(pos, content.find("[ ]").unwrap() + 1);
        assert_eq!(find_task_checkbox(content, 1), None);
    }

    /// Extra: heading id repeats and table aligns.
    #[test]
    fn extra_heading_ids_dedupe_and_table_alignments() {
        let doc = parse("# Part\n\n# Part\n\n# Part");
        let ids: Vec<&str> = doc.blocks.iter().map(|b| b.heading_id.as_str()).collect();
        assert_eq!(ids, ["part", "part-1", "part-2"]);
        let doc = parse("| A | B | C |\n| :--- | :---: | ---: |\n| 1 | 2 | 3 |");
        assert_eq!(
            doc.blocks[0].align,
            vec![Align::Left, Align::Center, Align::Right]
        );
    }

    #[test]
    fn numeric_entities_at_the_end_or_before_letters_decode() {
        assert_eq!(decode_entities("&#65", false), "A");
        assert_eq!(decode_entities("&#65é", false), "Aé");
        assert_eq!(decode_entities("&#x41;b", false), "Ab");
        assert_eq!(decode_entities("java&#115;cript", false), "javascript");
    }

    #[test]
    fn html_with_non_ascii_text_after_a_tag_parses() {
        let _ = parse("<p>سلام</p>\n\n<div>é</div>\n");
    }

    #[test]
    fn image_sources_refuse_network_paths_and_keep_local_ones() {
        assert!(!is_safe_img_src(r"\\server\share\pic.png"));
        assert!(!is_safe_img_src(r"\/server/share/pic.png"));
        assert!(!is_safe_img_src(r"/\server/share/pic.png"));
        assert!(!is_safe_img_src("//server/share/pic.png"));
        assert!(is_safe_img_src(r"C:\Notes\pic.png"));
        assert!(is_safe_img_src("C:/Notes/pic.png"));
        assert!(!is_safe_img_src(r"C:pic.png"), "drive-relative");
        assert!(is_safe_img_src("pic.png"));
        assert!(is_safe_img_src("../pic.png"));
    }

    // Line breaks: a typed newline is a line in the preview. The
    // preview lays out the joined span texts, so these assert on
    // that join as much as on the tree.

    fn joined(block: &Block) -> String {
        block.spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn typed_lines_stay_lines_in_a_paragraph() {
        let doc = parse("one\ntwo\nthree\nfour\n");
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(joined(&doc.blocks[0]), "one\ntwo\nthree\nfour");
        assert_eq!(
            doc.blocks[0].spans.iter().filter(|s| s.hard_break).count(),
            3
        );
        // Spaces around the newline do not survive as stray text.
        let doc = parse("one \n  two");
        assert_eq!(joined(&doc.blocks[0]), "one\ntwo");
    }

    #[test]
    fn blank_lines_still_separate_paragraphs() {
        let doc = parse("one\n\ntwo\n\n\nthree");
        assert_eq!(doc.blocks.len(), 3);
        assert_eq!(
            doc.blocks.iter().map(Block::text).collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        assert_eq!(
            doc.blocks.iter().map(|b| b.source_line).collect::<Vec<_>>(),
            [1, 3, 6],
            "split-scroll anchors unchanged"
        );
    }

    #[test]
    fn every_spelling_of_a_break_breaks_the_same_way() {
        for src in ["one\ntwo", "one  \ntwo", "one\\\ntwo", "one<br>two"] {
            let doc = parse(src);
            assert_eq!(joined(&doc.blocks[0]), "one\ntwo", "{src:?}");
        }
        // Inside emphasis and a link the break keeps the style, so
        // the run offsets the preview styles by stay exact.
        let doc = parse("**one\ntwo**");
        assert_eq!(joined(&doc.blocks[0]), "one\ntwo");
        assert!(doc.blocks[0].spans.iter().all(|s| s.bold));
    }

    #[test]
    fn breaks_inside_lists_quotes_and_tasks() {
        let doc = parse("- one\n  two\n- three");
        let items = &doc.blocks[0].children;
        assert_eq!(joined(&items[0]), "one\ntwo");
        assert_eq!(joined(&items[1]), "three");
        let doc = parse("- [ ] task\n  more");
        assert_eq!(joined(&doc.blocks[0].children[0]), "task\nmore");
        assert_eq!(doc.tasks().len(), 1);
        let doc = parse("> one\n> two");
        assert_eq!(doc.blocks[0].kind, BlockKind::BlockQuote);
        assert_eq!(joined(&doc.blocks[0].children[0]), "one\ntwo");
        // A blank quoted line is still two paragraphs.
        let doc = parse("> one\n>\n> two");
        assert_eq!(doc.blocks[0].children.len(), 2);
    }

    #[test]
    fn code_is_untouched_by_breaks() {
        let doc = parse("```\none\ntwo\n```");
        assert_eq!(doc.blocks[0].code, "one\ntwo\n");
        assert!(doc.blocks[0].spans.is_empty());
        // A newline inside a code span is a space, as CommonMark
        // has it; it is not a typed line break.
        let doc = parse("inline `one\ntwo` code");
        assert_eq!(joined(&doc.blocks[0]), "inline one two code");
    }

    #[test]
    fn table_cells_and_headings() {
        // A table row is one source line, so a cell only breaks
        // where a <br> says so.
        let doc = parse("| A | B |\n| --- | --- |\n| one<br>two | 2 |");
        let cell = &doc.blocks[0].children[1].children[0];
        assert_eq!(joined(cell), "one\ntwo");
        // An ATX heading is one line; the next line is a paragraph.
        let doc = parse("# Hello\nworld");
        assert_eq!(joined(&doc.blocks[0]), "Hello");
        assert_eq!(joined(&doc.blocks[1]), "world");
        // A setext heading can span lines; its id joins with a
        // hyphen, not by running the words together.
        let doc = parse("Hello\nworld\n===");
        assert_eq!(doc.blocks[0].kind, BlockKind::Heading);
        assert_eq!(joined(&doc.blocks[0]), "Hello\nworld");
        assert_eq!(doc.blocks[0].heading_id, "hello-world");
    }

    #[test]
    fn crlf_and_trailing_newlines_add_no_empty_line() {
        let doc = parse("one\r\ntwo\r\n");
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(joined(&doc.blocks[0]), "one\ntwo");
        for src in ["one\n", "one  \n", "one\n\n"] {
            let doc = parse(src);
            assert_eq!(joined(&doc.blocks[0]), "one", "{src:?}");
            assert!(doc.blocks[0].spans.iter().all(|s| !s.hard_break));
        }
    }
}

#[cfg(test)]
mod robustness_tests {
    use super::*;

    fn all_text(blocks: &[Block]) -> String {
        blocks
            .iter()
            .map(|b| b.text())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn deeply_nested_quotes_do_not_overflow() {
        let doc = parse(&format!("{}x\n", "> ".repeat(20000)));
        assert!(all_text(&doc.blocks).contains('x'));
        let doc = parse(&format!("{}x\n", "<blockquote>".repeat(20000)));
        assert!(all_text(&doc.blocks).contains('x'));
    }

    #[test]
    fn unclosed_dropped_tag_does_not_swallow_the_document() {
        let doc = parse("<script>\nfoo\n\n# Heading\n\ntext\n");
        let text = all_text(&doc.blocks);
        assert!(text.contains("Heading"), "{text}");
        assert!(text.contains("text"), "{text}");
        let doc = parse("a <script> b\n\nimportant text\n");
        assert!(all_text(&doc.blocks).contains("important text"));
    }

    #[test]
    fn unclosed_inline_style_does_not_leak_to_next_paragraph() {
        let doc = parse("a <strong>b\n\nc plain\n");
        let plain = doc
            .blocks
            .iter()
            .find(|b| b.text().contains("c plain"))
            .expect("second paragraph");
        assert!(plain.spans.iter().all(|s| !s.bold));
    }

    #[test]
    fn html_table_sections_unwrap_to_rows() {
        let doc = parse(
            "<table><thead><tr><th>H</th></tr></thead><tbody><tr><td>cell</td></tr></tbody></table>\n",
        );
        let text = all_text(&doc.blocks);
        assert!(text.contains('H') && text.contains("cell"), "{text}");
        let table = &doc.blocks[0];
        assert!(table.children.iter().all(|row| !row.children.is_empty()));
    }

    #[test]
    fn footnote_is_not_a_link_to_its_definition() {
        let doc = parse("text[^1]\n\n[^1]: the note\n");
        let text = all_text(&doc.blocks);
        assert!(text.contains("[^1]"), "{text}");
        assert!(text.contains("the note"), "{text}");
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    fn links(blocks: &[Block]) -> Vec<String> {
        let mut out = Vec::new();
        for block in blocks {
            for span in &block.spans {
                if let Some(link) = &span.link {
                    out.push(link.clone());
                }
            }
            out.extend(links(&block.children));
        }
        out
    }

    #[test]
    fn href_allowlist_rejects_entity_and_backslash_smuggles() {
        for href in [
            "&Tab;javascript:alert(1)",
            "javascript&colon;alert(1)",
            "java&NewLine;script:alert(1)",
            "&#106;avascript:alert(1)",
            "&amp;#106;avascript:alert(1)",
            "java\tscript:alert(1)",
            " javascript:alert(1)",
            "/\\evil.example/x",
            "\\/evil.example/x",
            "\\\\evil.example\\x",
            "//evil.example/x",
            "tel:+123",
            "file:///etc/passwd",
            "data:text/html,x",
            "vbscript:x",
        ] {
            assert!(!is_safe_href(href), "{href:?}");
            assert_eq!(safe_href(href), None, "{href:?}");
        }
        for href in [
            "https://example.com/Path",
            "http://example.com",
            "mailto:a@b.c",
            "#anchor",
            "notes/other.md",
            "../up.md",
            "/absolute/path.md",
        ] {
            assert!(is_safe_href(href), "{href:?}");
        }
        // The stored form is the judged form, case preserved.
        assert_eq!(
            safe_href("  https://Example.com/A?x=1&amp;y=2 "),
            Some("https://Example.com/A?x=1&y=2".to_string())
        );
        // End to end through raw HTML and Markdown links.
        let blocks = sanitize_html("<a href=\"&Tab;javascript:alert(1)\">x</a>");
        assert!(links(&blocks).is_empty());
        let doc = parse("[x](/\\evil.example) [y](https://example.com)");
        assert_eq!(links(&doc.blocks), ["https://example.com"]);
    }

    #[test]
    fn many_unclosed_script_blocks_do_not_crash() {
        let note = "<script>\n\nhello\n\n".repeat(20_000);
        let doc = parse(&note);
        let text: String = doc.blocks.iter().map(|b| b.text()).collect();
        assert!(text.contains("hello"), "text kept past the cap");
        assert!(!doc.blocks.is_empty());
    }

    #[test]
    fn unterminated_tags_stay_text_and_do_not_rescan() {
        // No '>' and no closing quote anywhere: each '<' is
        // literal text, kept whole, and the parse stays linear
        // (this shape was quadratic before the tag limits).
        let html = "<a href='".repeat(2_000);
        let blocks = sanitize_html(&html);
        let text: String = blocks.iter().map(|b| b.text()).collect();
        assert_eq!(text, html);
        let html = "<a href=\"x\" ".repeat(2_000);
        let blocks = sanitize_html(&html);
        let text: String = blocks.iter().map(|b| b.text()).collect();
        assert_eq!(text, html);
    }

    #[test]
    fn first_attribute_wins_and_junk_attributes_drop() {
        let blocks = sanitize_html(
            "<a href=\"https://example.com\" href=\"javascript:alert(1)\" onclick=\"x\">y</a>",
        );
        assert_eq!(links(&blocks), ["https://example.com"]);
    }

    #[test]
    fn an_overlong_href_is_not_a_link() {
        let href = format!("https://example.com/{}", "x".repeat(9_000));
        assert_eq!(safe_href(&href), None);
        let doc = parse(&format!("[text]({href})"));
        assert!(links(&doc.blocks).is_empty());
        // A long raster data: image still judges safe by its
        // head; a long non-image destination does not.
        let img = format!("data:image/png;base64,{}", "A".repeat(20_000));
        assert!(is_safe_img_src(&img));
        let bad = format!("data:text/html;base64,{}", "A".repeat(20_000));
        assert!(!is_safe_img_src(&bad));
    }

    #[test]
    fn deep_inline_html_is_bounded_and_still_bold() {
        let note = "<strong>a ".repeat(20_000);
        let doc = parse(&note);
        let text: String = doc.blocks.iter().map(|b| b.text()).collect();
        assert_eq!(text.matches('a').count(), 20_000);
        // Closing more tags than opened past the cap pops nothing
        // it should not.
        let note = format!("{}x{}", "<strong>".repeat(200), "</strong>".repeat(200));
        let doc = parse(&note);
        let text: String = doc.blocks.iter().map(|b| b.text()).collect();
        assert!(text.contains('x'));
    }

    #[test]
    fn asset_image_exception_requires_the_exact_host() {
        assert!(is_safe_img_src("http://asset.localhost/note.png"));
        assert!(is_safe_img_src("https://asset.localhost/note.png"));
        assert!(!is_safe_img_src(
            "https://asset.localhost.evil.example/x.png"
        ));
        assert!(!is_safe_img_src(
            "http://asset.localhost@evil.example/x.png"
        ));
        assert!(!is_safe_img_src("http://asset.localhost:8080/x.png"));
    }

    #[test]
    fn consecutive_identical_images_remain_separate_spans() {
        let mut builder = Builder::new(false);
        sanitize_fragment(
            "<img src=\"note.png\"><img src=\"note.png\">",
            1,
            false,
            &mut builder,
        );
        let blocks = builder.finish();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].spans.len(), 2);
        assert!(blocks[0].spans.iter().all(|s| s.image.is_some()));
    }
}
