//! Pure UI logic with no Windows types: single-line field editing, the
//! main-window Tab ring order, tooltip timing and placement, the footer
//! save label, small caches keyed by revision, overflow bookkeeping, tag
//! queries, sort/scope persistence words, the daily-note name, and the
//! command list behind the Ctrl+O palette. The app wires these to real
//! controls; every rule here is unit-tested on any host.

use std::collections::HashMap;

use crate::textedit::buffer::{next_grapheme, prev_grapheme, snap};
use crate::ui::geom::Rect;

// ---------------------------------------------------------------- fields

/// Caret and selection for one single-line field. The text itself lives
/// with the caller (search query, find query, folder name…); this is
/// only where the caret stands in it. Byte offsets, always on grapheme
/// boundaries after any operation here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldEdit {
    pub anchor: usize,
    pub caret: usize,
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Start of the word before `pos`: skip spaces, then word characters
/// (or one run of punctuation), the way Ctrl+Left moves in a field.
fn word_before(text: &str, pos: usize) -> usize {
    let mut at = snap(text, pos);
    while at > 0 {
        let prev = prev_grapheme(text, at);
        if text[prev..at].chars().all(|c| c.is_whitespace()) {
            at = prev;
        } else {
            break;
        }
    }
    if at == 0 {
        return 0;
    }
    let word = text[..at].chars().next_back().is_some_and(word_char);
    while at > 0 {
        let prev = prev_grapheme(text, at);
        let ch = text[prev..at].chars().next().unwrap_or(' ');
        if ch.is_whitespace() || word_char(ch) != word {
            break;
        }
        at = prev;
    }
    at
}

/// End of the word after `pos`, for Ctrl+Right and Ctrl+Delete.
fn word_after(text: &str, pos: usize) -> usize {
    let mut at = snap(text, pos);
    while at < text.len() {
        let next = next_grapheme(text, at);
        if text[at..next].chars().all(|c| c.is_whitespace()) {
            at = next;
        } else {
            break;
        }
    }
    if at >= text.len() {
        return text.len();
    }
    let word = text[at..].chars().next().is_some_and(word_char);
    while at < text.len() {
        let next = next_grapheme(text, at);
        let ch = text[at..next].chars().next().unwrap_or(' ');
        if ch.is_whitespace() || word_char(ch) != word {
            break;
        }
        at = next;
    }
    at
}

impl FieldEdit {
    /// Caret at the end, nothing selected: where a field starts when it
    /// is opened with text already in it.
    pub fn at_end(text: &str) -> FieldEdit {
        FieldEdit {
            anchor: text.len(),
            caret: text.len(),
        }
    }

    /// Everything selected, caret at the end: Ctrl+A, and how a rename
    /// field opens.
    pub fn all(text: &str) -> FieldEdit {
        FieldEdit {
            anchor: 0,
            caret: text.len(),
        }
    }

    /// Keep both ends inside `text` after it changed elsewhere.
    pub fn clamp_to(&mut self, text: &str) {
        self.anchor = snap(text, self.anchor);
        self.caret = snap(text, self.caret);
    }

    pub fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.caret
    }

    pub fn selected<'a>(&self, text: &'a str) -> &'a str {
        let (start, end) = self.selection();
        text.get(start..end).unwrap_or("")
    }

    pub fn select_all(&mut self, text: &str) {
        *self = FieldEdit::all(text);
    }

    pub fn set_caret(&mut self, text: &str, pos: usize) {
        let pos = snap(text, pos);
        self.anchor = pos;
        self.caret = pos;
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = pos;
        if !extend {
            self.anchor = pos;
        }
    }

    pub fn move_left(&mut self, text: &str, extend: bool) {
        self.clamp_to(text);
        if !extend && self.has_selection() {
            // Left with a selection lands on its start, it does not
            // also step one more character.
            let start = self.selection().0;
            self.move_to(start, false);
            return;
        }
        let at = prev_grapheme(text, self.caret);
        self.move_to(at, extend);
    }

    pub fn move_right(&mut self, text: &str, extend: bool) {
        self.clamp_to(text);
        if !extend && self.has_selection() {
            let end = self.selection().1;
            self.move_to(end, false);
            return;
        }
        let at = next_grapheme(text, self.caret);
        self.move_to(at, extend);
    }

    pub fn move_word_left(&mut self, text: &str, extend: bool) {
        self.clamp_to(text);
        let at = word_before(text, self.caret);
        self.move_to(at, extend);
    }

    pub fn move_word_right(&mut self, text: &str, extend: bool) {
        self.clamp_to(text);
        let at = word_after(text, self.caret);
        self.move_to(at, extend);
    }

    pub fn home(&mut self, text: &str, extend: bool) {
        self.clamp_to(text);
        self.move_to(0, extend);
    }

    pub fn end(&mut self, text: &str, extend: bool) {
        self.clamp_to(text);
        self.move_to(text.len(), extend);
    }

    /// The line the caret sits on, 0-based.
    pub fn line_of(&self, text: &str) -> usize {
        let caret = self.caret.min(text.len());
        text[..caret].matches('\n').count()
    }

    /// Move to the start of `line` (0-based, clamped to the last
    /// line), selecting with `extend`. One-line fields stay put.
    pub fn move_to_line(&mut self, text: &str, line: usize, extend: bool) {
        self.clamp_to(text);
        if !text.contains('\n') {
            return;
        }
        let total = text.matches('\n').count();
        let line = line.min(total);
        let mut start = 0usize;
        if line > 0 {
            // The start of line `line` is just past the `line`th
            // newline.
            start = text
                .match_indices('\n')
                .nth(line - 1)
                .map_or(text.len(), |(at, _)| at + 1);
        }
        self.move_to(start, extend);
    }

    fn delete_range(&mut self, text: &mut String, start: usize, end: usize) -> bool {
        if start >= end || end > text.len() {
            return false;
        }
        text.replace_range(start..end, "");
        self.anchor = start;
        self.caret = start;
        true
    }

    /// Type or paste `insert` over the selection. Line breaks become
    /// spaces: these are one-line fields. Returns whether text changed.
    pub fn insert(&mut self, text: &mut String, insert: &str) -> bool {
        self.clamp_to(text);
        let clean: String = insert
            .chars()
            .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        let (start, end) = self.selection();
        if clean.is_empty() && start == end {
            return false;
        }
        text.replace_range(start..end, &clean);
        let at = start + clean.len();
        self.anchor = at;
        self.caret = at;
        true
    }

    pub fn backspace(&mut self, text: &mut String) -> bool {
        self.clamp_to(text);
        let (start, end) = self.selection();
        if start != end {
            return self.delete_range(text, start, end);
        }
        let at = prev_grapheme(text, self.caret);
        self.delete_range(text, at, self.caret)
    }

    pub fn delete(&mut self, text: &mut String) -> bool {
        self.clamp_to(text);
        let (start, end) = self.selection();
        if start != end {
            return self.delete_range(text, start, end);
        }
        let at = next_grapheme(text, self.caret);
        self.delete_range(text, self.caret, at)
    }

    pub fn delete_word_back(&mut self, text: &mut String) -> bool {
        self.clamp_to(text);
        let (start, end) = self.selection();
        if start != end {
            return self.delete_range(text, start, end);
        }
        let at = word_before(text, self.caret);
        self.delete_range(text, at, self.caret)
    }

    pub fn delete_word_forward(&mut self, text: &mut String) -> bool {
        self.clamp_to(text);
        let (start, end) = self.selection();
        if start != end {
            return self.delete_range(text, start, end);
        }
        let at = word_after(text, self.caret);
        self.delete_range(text, self.caret, at)
    }
}

/// Where a click at horizontal offset `x` (points from the text origin)
/// puts the caret, given the measured width of every grapheme prefix.
/// `widths[i]` is the width of the text up to boundary `i`; the result
/// is the boundary whose midpoint the click passed, as text fields do.
pub fn caret_at_x(boundaries: &[usize], widths: &[f32], x: f32) -> usize {
    if boundaries.is_empty() {
        return 0;
    }
    for i in 1..boundaries.len() {
        let mid = (widths[i - 1] + widths[i]) / 2.0;
        if x < mid {
            return boundaries[i - 1];
        }
    }
    *boundaries.last().unwrap_or(&0)
}

/// Grapheme boundaries of `text`, start and end included.
pub fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let mut out = vec![0];
    let mut at = 0;
    while at < text.len() {
        at = next_grapheme(text, at);
        out.push(at);
    }
    out
}

// -------------------------------------------------------------- tab ring

/// The next stop in a ring of `count` stops. From no stop, Tab lands on
/// the first and Shift+Tab on the last; both ends wrap.
pub fn ring_next(current: Option<usize>, count: usize, shift: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match current {
        Some(at) if at < count => {
            if shift {
                (at + count - 1) % count
            } else {
                (at + 1) % count
            }
        }
        _ if shift => count - 1,
        _ => 0,
    })
}

// --------------------------------------------------------------- tooltip

/// How long the pointer (or keyboard focus) rests on a control before
/// its tooltip shows: the standard half second.
pub const TOOLTIP_DELAY_MS: u64 = 500;

/// Tooltip timing for one candidate control at a time. The app reports
/// the control under the pointer (or with keyboard focus) each frame;
/// the tooltip is due once the same control has been the candidate for
/// the delay, and goes away the moment the candidate changes.
#[derive(Clone, Copy, Debug, Default)]
pub struct TooltipTimer {
    target: Option<u64>,
    since_ms: u64,
}

impl TooltipTimer {
    /// Report the current candidate at `now_ms`; true when its tooltip
    /// should be on screen.
    pub fn update(&mut self, target: Option<u64>, now_ms: u64) -> bool {
        if target != self.target {
            self.target = target;
            self.since_ms = now_ms;
            return false;
        }
        target.is_some() && now_ms.saturating_sub(self.since_ms) >= TOOLTIP_DELAY_MS
    }

    /// The candidate being timed, if any.
    pub fn target(&self) -> Option<u64> {
        self.target
    }

    pub fn clear(&mut self) {
        self.target = None;
    }
}

/// Place a tooltip of `tip_w`×`tip_h` near `anchor`: below it, flipped
/// above when below would leave the window, clamped inside the window
/// with `margin` to spare. Never negative, never outside.
pub fn tooltip_rect(anchor: Rect, tip_w: f32, tip_h: f32, window: Rect, margin: f32) -> Rect {
    // The caller passes a zoomed 6-point margin; the gap is the
    // matching zoomed 8 points, not a fixed 8 that shrinks
    // beside everything else at zoom 150.
    let gap = margin.max(0.0) * 8.0 / 6.0;
    let w = tip_w.min((window.width - margin * 2.0).max(0.0));
    let h = tip_h.min((window.height - margin * 2.0).max(0.0));
    let x = (anchor.left() + anchor.width / 2.0 - w / 2.0).clamp(
        window.left() + margin,
        (window.right() - margin - w).max(window.left() + margin),
    );
    let below = anchor.bottom() + gap;
    let y = if below + h <= window.bottom() - margin {
        below
    } else {
        (anchor.top() - gap - h).max(window.top() + margin)
    };
    Rect::new(x, y, w, h)
}

// ------------------------------------------------------------ save label

/// What the editor footer says about saving. Derived, never stored:
/// "Autosaved" only when the text on screen is the text on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveLabel {
    Autosaved,
    /// Dirty (autosave pending) or a save is running.
    Saving,
    Failed,
    Conflict,
    Orphan,
    /// Trash / archive / read-only: no save state to report.
    Hidden,
}

/// The save state the app holds, in core words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveKind {
    Saved,
    Saving,
    Failed,
    Conflict,
    Orphan,
}

pub fn save_label(kind: SaveKind, dirty: bool, read_only_scope: bool) -> SaveLabel {
    if read_only_scope {
        return SaveLabel::Hidden;
    }
    match kind {
        SaveKind::Failed => SaveLabel::Failed,
        SaveKind::Conflict => SaveLabel::Conflict,
        SaveKind::Orphan => SaveLabel::Orphan,
        SaveKind::Saving => SaveLabel::Saving,
        SaveKind::Saved if dirty => SaveLabel::Saving,
        SaveKind::Saved => SaveLabel::Autosaved,
    }
}

// ---------------------------------------------------------------- caches

/// Quick-switcher ranking cache: results for one (query, notes
/// revision). Recomputed only when either changes, never per frame.
#[derive(Default)]
pub struct QuickCache {
    key: Option<(String, u64)>,
    results: Vec<usize>,
}

impl QuickCache {
    pub fn get(
        &mut self,
        query: &str,
        revision: u64,
        compute: impl FnOnce() -> Vec<usize>,
    ) -> &[usize] {
        let fresh = self
            .key
            .as_ref()
            .is_some_and(|(q, r)| q == query && *r == revision);
        if !fresh {
            self.results = compute();
            self.key = Some((query.to_string(), revision));
        }
        &self.results
    }

    pub fn clear(&mut self) {
        self.key = None;
        self.results.clear();
    }
}

/// What a note card shows, worked out once per note revision instead of
/// scanning the body every frame.
#[derive(Clone, Debug, Default)]
pub struct CardText {
    pub title: String,
    pub preview: String,
    pub tags: Vec<String>,
}

/// Card text cache keyed by a hash the caller builds from the note's
/// identity and content hash, so an edit (new hash) misses and a
/// repaint hits. Bounded: past the cap it clears whole, like the
/// layout caches.
#[derive(Default)]
pub struct CardCache {
    map: HashMap<u64, CardText>,
    snippets: HashMap<u64, (String, Vec<(usize, usize)>)>,
}

const CARD_CACHE_CAP: usize = 4096;

impl CardCache {
    pub fn get(&mut self, key: u64, compute: impl FnOnce() -> CardText) -> &CardText {
        if !self.map.contains_key(&key) {
            if self.map.len() >= CARD_CACHE_CAP {
                self.map.clear();
            }
            self.map.insert(key, compute());
        }
        self.map.get(&key).expect("filled just above")
    }

    /// A search snippet for (note revision, query), same bounding:
    /// the text and where the query matched inside it, so the card
    /// can highlight the match.
    pub fn snippet(
        &mut self,
        key: u64,
        compute: impl FnOnce() -> (String, Vec<(usize, usize)>),
    ) -> &(String, Vec<(usize, usize)>) {
        if !self.snippets.contains_key(&key) {
            if self.snippets.len() >= CARD_CACHE_CAP {
                self.snippets.clear();
            }
            self.snippets.insert(key, compute());
        }
        self.snippets.get(&key).expect("filled just above")
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.snippets.clear();
    }
}

/// Failed preview images: remember the failure so a broken link does
/// not touch the filesystem every frame. A retry is allowed after the
/// interval, so a file that appears later still shows.
#[derive(Default)]
pub struct NegativeCache {
    retry_at_ms: HashMap<String, u64>,
}

pub const IMAGE_RETRY_MS: u64 = 5_000;

impl NegativeCache {
    pub fn should_try(&self, key: &str, now_ms: u64) -> bool {
        self.retry_at_ms.get(key).is_none_or(|at| now_ms >= *at)
    }

    pub fn mark_failed(&mut self, key: &str, now_ms: u64) {
        if self.retry_at_ms.len() >= 512 && !self.retry_at_ms.contains_key(key) {
            // Drop entries whose retry time has passed first; if it is
            // still full, clear — failures are cheap to re-learn.
            self.retry_at_ms.retain(|_, at| now_ms < *at);
            if self.retry_at_ms.len() >= 512 {
                self.retry_at_ms.clear();
            }
        }
        self.retry_at_ms
            .insert(key.to_string(), now_ms + IMAGE_RETRY_MS);
    }

    pub fn mark_ok(&mut self, key: &str) {
        self.retry_at_ms.remove(key);
    }
}

/// Split-view preview refresh: while typing, the preview may lag the
/// editor briefly instead of re-parsing the whole note per keystroke.
/// Due when typing paused for the debounce, or the shown preview is
/// older than the hard cap however fast typing continues.
pub const PREVIEW_DEBOUNCE_MS: u64 = 120;
pub const PREVIEW_MAX_STALE_MS: u64 = 600;

pub fn preview_due(since_edit_ms: u64, since_shown_ms: u64) -> bool {
    since_edit_ms >= PREVIEW_DEBOUNCE_MS || since_shown_ms >= PREVIEW_MAX_STALE_MS
}

// -------------------------------------------------------------- overflow

/// Which fixed slots of a command-bar group are hidden at `group_w`:
/// a slot shows only while it fits whole inside the group. The caller
/// puts every hidden slot's action in the overflow menu, so nothing
/// silently drops at small widths or zoom 150.
pub fn hidden_slots(group_w: f32, slots: &[(f32, f32)]) -> Vec<bool> {
    slots
        .iter()
        .map(|(offset, width)| offset + width > group_w + 0.5)
        .collect()
}

// ------------------------------------------------------------------ tags

/// The search query a tag click sets. The search lane owns `tag:`
/// filtering; the word is cleaned the way tags are written (no `#`,
/// no spaces) so the query stays one term.
pub fn tag_query(tag: &str) -> String {
    let clean: String = tag
        .trim()
        .trim_start_matches('#')
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    // Quoted when the body is not a bare filter word: a tag with
    // punctuation the bare filter would refuse still matches as
    // the quoted value, which search reads back whole.
    if !clean.is_empty()
        && clean
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '\u{200c}' | '\u{200d}'))
    {
        format!("tag:{clean}")
    } else {
        format!("tag:\"{clean}\"")
    }
}

/// Put `tag:` into a query, replacing any tag term already there and
/// keeping the rest of what the person typed.
pub fn with_tag_query(current: &str, tag: &str) -> String {
    let kept: Vec<&str> = current
        .split_whitespace()
        .filter(|term| !term.to_lowercase().starts_with("tag:"))
        .collect();
    if kept.is_empty() {
        tag_query(tag)
    } else {
        format!("{} {}", kept.join(" "), tag_query(tag))
    }
}

// ------------------------------------------------- sort/scope persistence

/// The word a sort order is saved as in settings.
pub fn sort_word(sort: &str) -> &'static str {
    match sort {
        "newest" => "newest",
        "oldest" => "oldest",
        "az" => "az",
        _ => "created",
    }
}

/// The word a scope is saved as: a fixed word, or `folder:<name>`.
pub fn scope_word(scope: &str, folder: Option<&str>) -> String {
    match scope {
        "no-folder" => "no-folder".to_string(),
        "trash" => "trash".to_string(),
        "archive" => "archive".to_string(),
        "folder" => format!("folder:{}", folder.unwrap_or("")),
        _ => "all".to_string(),
    }
}

/// Read a saved scope word back: (scope word, folder name). Unknown
/// words fall back to all notes, so a hand-edited settings file can
/// never strand the window in a scope that does not exist.
pub fn parse_scope_word(word: &str) -> (&'static str, Option<String>) {
    match word {
        "no-folder" => ("no-folder", None),
        "trash" => ("trash", None),
        "archive" => ("archive", None),
        _ => match word.strip_prefix("folder:") {
            Some(name) if !name.is_empty() => ("folder", Some(name.to_string())),
            _ => ("all", None),
        },
    }
}

// ----------------------------------------------------------------- daily

/// Today's daily-note title, named by its date: `2026-12-21`.
pub fn daily_title(year: i32, month: u8, day: u8) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// A new daily note's text: the date as its heading, then room to write.
pub fn daily_content(year: i32, month: u8, day: u8) -> String {
    format!("# {}\n\n", daily_title(year, month, day))
}

/// Is this note title a daily note for exactly this date?
pub fn is_daily_title(title: &str, year: i32, month: u8, day: u8) -> bool {
    title.trim() == daily_title(year, month, day)
}

// -------------------------------------------------------------- commands

/// One command in the Ctrl+O palette (type `>` there). `id` is what
/// the app runs; `hint` is the shortcut shown beside it, plain words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "new-note",
        label: "New note",
        hint: "Ctrl+N",
    },
    CommandSpec {
        id: "daily-note",
        label: "Daily note",
        hint: "Ctrl+Shift+D",
    },
    CommandSpec {
        id: "preferences",
        label: "Preferences",
        hint: "Ctrl+,",
    },
    CommandSpec {
        id: "shortcuts",
        label: "Keyboard shortcuts",
        hint: "Ctrl+/",
    },
    CommandSpec {
        id: "about",
        label: "About Folio",
        hint: "",
    },
    CommandSpec {
        id: "focus-mode",
        label: "Focus mode",
        hint: "Ctrl+Shift+F",
    },
    CommandSpec {
        id: "cycle-view",
        label: "Cycle Edit / Split / Preview",
        hint: "Ctrl+E",
    },
    CommandSpec {
        id: "pin",
        label: "Pin / unpin note",
        hint: "Ctrl+Shift+P",
    },
    CommandSpec {
        id: "archive",
        label: "Archive / unarchive note",
        hint: "",
    },
    CommandSpec {
        id: "trash",
        label: "Move note to Trash",
        hint: "Delete",
    },
    CommandSpec {
        id: "restore-last",
        label: "Restore last trashed note",
        hint: "Ctrl+Shift+T",
    },
    CommandSpec {
        id: "empty-trash",
        label: "Empty Trash",
        hint: "",
    },
    CommandSpec {
        id: "new-folder",
        label: "New folder",
        hint: "",
    },
    CommandSpec {
        id: "import-folder",
        label: "Import folder…",
        hint: "",
    },
    CommandSpec {
        id: "export-html",
        label: "Export note as HTML",
        hint: "",
    },
    CommandSpec {
        id: "find",
        label: "Find in note",
        hint: "Ctrl+F",
    },
];

/// Commands matching a palette query: every word of the query appears
/// in the label, in any order. Empty query lists all.
pub fn filter_commands(query: &str) -> Vec<&'static CommandSpec> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    COMMANDS
        .iter()
        .filter(|command| {
            let label = command.label.to_lowercase();
            words.iter().all(|word| label.contains(word))
        })
        .collect()
}

// ------------------------------------------------------- paint fill math

/// Concentric fills in one aurora glow. Halved from 24: the alpha per
/// fill doubles with it (see `aurora_alpha`), so the composite glow is
/// the same and the fill count halves.
pub const AURORA_STEPS: usize = 12;

/// Alpha of aurora fill `i` of `steps`, as the painter applies it.
pub fn aurora_fill_alpha(i: usize, steps: usize) -> f32 {
    let frac = (i as f32 + 1.0) / steps as f32;
    let alpha = (1.0 - frac) * (1.0 - frac);
    alpha / steps as f32 * 2.2
}

/// Composite alpha at the glow centre (every fill covers it).
pub fn aurora_centre_alpha(steps: usize) -> f32 {
    let mut inside = 0.0f32;
    for i in (0..steps).rev() {
        let added = aurora_fill_alpha(i, steps).clamp(0.0, 1.0);
        inside += (1.0 - inside) * added;
    }
    inside
}

/// Nested fills for one fake-blur shadow of the given reach. The
/// painter solves each fill's alpha to hit the Gaussian target at its
/// distance, so fewer, wider bands keep the same alpha curve; 12 is
/// where banding stays invisible at shadow alphas.
pub fn shadow_steps(reach: f32) -> usize {
    (reach.ceil() as usize).clamp(1, 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_keys_move_ten_lines_and_select_with_shift() {
        let text = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven".to_string();
        let mut edit = FieldEdit::at_end(&text);
        // PageUp from the last line lands ten lines up, on line 0.
        edit.move_to_line(&text, edit.line_of(&text).saturating_sub(10), false);
        assert_eq!(edit.caret, 0);
        // Shift+PageDown extends the selection toward the end.
        let lines = text.matches('\n').count();
        edit.move_to_line(&text, (edit.line_of(&text) + 10).min(lines), true);
        assert!(edit.has_selection());
        assert!(edit.selected(&text).contains("two"));
        // One-line fields never move.
        let one = "only".to_string();
        let mut edit = FieldEdit::at_end(&one);
        edit.move_to_line(&one, 5, false);
        assert_eq!(edit.caret, one.len());
    }

    #[test]
    fn ctrl_a_selects_and_typing_replaces() {
        let mut text = "hello world".to_string();
        let mut edit = FieldEdit::at_end(&text);
        edit.select_all(&text);
        assert_eq!(edit.selected(&text), "hello world");
        assert!(edit.insert(&mut text, "bye"));
        assert_eq!(text, "bye");
        assert_eq!(edit.caret, 3);
    }

    #[test]
    fn caret_moves_by_grapheme_and_selection_collapses() {
        // Family emoji is one grapheme; backspace must not split it.
        let mut text = "a👨‍👩‍👧b".to_string();
        let mut edit = FieldEdit::at_end(&text);
        edit.move_left(&text, false);
        assert_eq!(&text[edit.caret..], "b");
        edit.move_left(&text, false);
        assert_eq!(&text[edit.caret..], "👨‍👩‍👧b");
        edit.move_right(&text, true);
        assert_eq!(edit.selected(&text), "👨‍👩‍👧");
        edit.move_left(&text, false);
        assert_eq!(
            &text[edit.caret..],
            "👨‍👩‍👧b",
            "collapse to start, no extra step"
        );
        let mut edit = FieldEdit::at_end(&text);
        assert!(edit.backspace(&mut text));
        assert_eq!(text, "a👨‍👩‍👧");
        assert!(edit.backspace(&mut text));
        assert_eq!(text, "a");
    }

    #[test]
    fn paste_flattens_lines_and_word_ops_work() {
        let mut text = String::new();
        let mut edit = FieldEdit::default();
        assert!(edit.insert(&mut text, "one\ntwo\r\nthree"));
        assert_eq!(text, "one two  three");
        edit.move_word_left(&text, false);
        assert_eq!(&text[edit.caret..], "three");
        assert!(edit.delete_word_back(&mut text));
        assert_eq!(text, "one three");
        edit.home(&text, true);
        assert_eq!(edit.selected(&text), "one ");
        assert!(edit.delete(&mut text));
        assert_eq!(text, "three");
    }

    #[test]
    fn ring_wraps_both_ways() {
        assert_eq!(ring_next(None, 4, false), Some(0));
        assert_eq!(ring_next(None, 4, true), Some(3));
        assert_eq!(ring_next(Some(3), 4, false), Some(0));
        assert_eq!(ring_next(Some(0), 4, true), Some(3));
        assert_eq!(ring_next(Some(9), 4, false), Some(0));
        assert_eq!(ring_next(None, 0, false), None);
    }

    #[test]
    fn tooltip_waits_and_resets_on_change() {
        let mut timer = TooltipTimer::default();
        assert!(!timer.update(Some(7), 1_000));
        assert!(!timer.update(Some(7), 1_499));
        assert!(timer.update(Some(7), 1_500));
        assert!(!timer.update(Some(8), 1_600), "new control, new wait");
        assert!(!timer.update(None, 3_000));
        assert!(!timer.update(Some(8), 3_100));
    }

    #[test]
    fn tooltip_rect_stays_in_window_and_flips() {
        let window = Rect::new(0.0, 0.0, 640.0, 440.0);
        let anchor = Rect::new(600.0, 400.0, 32.0, 32.0);
        let tip = tooltip_rect(anchor, 180.0, 28.0, window, 8.0);
        assert!(tip.right() <= window.right() - 8.0 + 0.01);
        assert!(
            tip.bottom() <= anchor.top(),
            "flipped above near the bottom"
        );
        let top = tooltip_rect(Rect::new(10.0, 10.0, 32.0, 32.0), 180.0, 28.0, window, 8.0);
        assert!(top.top() >= 42.0);
        assert!(top.left() >= 8.0);
        // The gap scales with the margin (zoom): a 6-point margin
        // at zoom 150 is 9, and the gap is the zoomed 8, so 12.
        let zoomed = tooltip_rect(Rect::new(10.0, 10.0, 48.0, 48.0), 180.0, 42.0, window, 9.0);
        assert_eq!(zoomed.top(), 58.0 + 12.0);
    }

    #[test]
    fn save_label_is_truthful() {
        assert_eq!(
            save_label(SaveKind::Saved, false, false),
            SaveLabel::Autosaved
        );
        assert_eq!(save_label(SaveKind::Saved, true, false), SaveLabel::Saving);
        assert_eq!(
            save_label(SaveKind::Saving, false, false),
            SaveLabel::Saving
        );
        assert_eq!(save_label(SaveKind::Failed, true, false), SaveLabel::Failed);
        assert_eq!(save_label(SaveKind::Saved, false, true), SaveLabel::Hidden);
        assert_eq!(
            save_label(SaveKind::Conflict, true, false),
            SaveLabel::Conflict
        );
    }

    #[test]
    fn caches_key_on_revision_and_query() {
        let mut quick = QuickCache::default();
        let mut runs = 0;
        for _ in 0..5 {
            quick.get("ab", 3, || {
                runs += 1;
                vec![1, 2]
            });
        }
        assert_eq!(runs, 1, "same query and revision: one ranking");
        quick.get("ab", 4, || {
            runs += 1;
            vec![2]
        });
        assert_eq!(runs, 2, "notes changed: rank again");
        quick.get("abc", 4, || {
            runs += 1;
            vec![]
        });
        assert_eq!(runs, 3, "query changed: rank again");

        let mut negative = NegativeCache::default();
        assert!(negative.should_try("img", 0));
        negative.mark_failed("img", 0);
        assert!(!negative.should_try("img", 1_000));
        assert!(negative.should_try("img", IMAGE_RETRY_MS));
        negative.mark_ok("img");
        assert!(negative.should_try("img", 1_000));
    }

    #[test]
    fn preview_debounce_and_stale_cap() {
        assert!(!preview_due(50, 50));
        assert!(preview_due(PREVIEW_DEBOUNCE_MS, 50));
        assert!(preview_due(10, PREVIEW_MAX_STALE_MS));
    }

    #[test]
    fn hidden_slots_are_the_ones_past_the_group() {
        // Undo, redo, find at 32 wide with 6 gaps in a 70-wide group.
        let slots = [(0.0, 32.0), (38.0, 32.0), (76.0, 32.0)];
        assert_eq!(hidden_slots(108.0, &slots), [false, false, false]);
        assert_eq!(hidden_slots(70.0, &slots), [false, false, true]);
        assert_eq!(hidden_slots(0.0, &slots), [true, true, true]);
    }

    #[test]
    fn tag_query_replaces_only_the_tag_term() {
        assert_eq!(tag_query("#work"), "tag:work");
        assert_eq!(with_tag_query("hello tag:old", "new"), "hello tag:new");
        assert_eq!(with_tag_query("", "new"), "tag:new");
        assert_eq!(with_tag_query("hello world", "x"), "hello world tag:x");
        // A tag the bare filter would refuse still matches, quoted.
        assert_eq!(tag_query("my.tag"), "tag:\"my.tag\"");
        assert_eq!(with_tag_query("", "my.tag"), "tag:\"my.tag\"");
    }

    #[test]
    fn scope_and_sort_words_round_trip() {
        assert_eq!(
            parse_scope_word(&scope_word("folder", Some("Work"))),
            ("folder", Some("Work".into()))
        );
        assert_eq!(parse_scope_word("archive"), ("archive", None));
        assert_eq!(parse_scope_word("nonsense"), ("all", None));
        assert_eq!(parse_scope_word("folder:"), ("all", None));
        assert_eq!(sort_word("newest"), "newest");
        assert_eq!(sort_word("bogus"), "created");
    }

    #[test]
    fn daily_note_is_named_by_date() {
        assert_eq!(daily_title(2026, 12, 21), "2026-12-21");
        assert_eq!(daily_content(2026, 1, 5), "# 2026-01-05\n\n");
        assert!(is_daily_title("2026-12-21", 2026, 12, 21));
        assert!(!is_daily_title("2026-12-20", 2026, 12, 21));
    }

    #[test]
    fn command_filter_matches_words() {
        assert_eq!(filter_commands("").len(), COMMANDS.len());
        let daily = filter_commands("daily");
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].id, "daily-note");
        assert!(
            filter_commands("note trash")
                .iter()
                .any(|c| c.id == "trash")
        );
        assert!(filter_commands("zzz").is_empty());
    }

    #[test]
    fn aurora_halved_steps_keep_the_glow() {
        let old = aurora_centre_alpha(24);
        let new = aurora_centre_alpha(AURORA_STEPS);
        assert!(
            (old - new).abs() < 0.02,
            "centre alpha {old} at 24 steps vs {new} at {AURORA_STEPS}"
        );
        assert_eq!(shadow_steps(60.0), 12);
        assert_eq!(shadow_steps(6.0), 6);
        assert_eq!(shadow_steps(0.2), 1);
    }

    #[test]
    fn caret_at_x_uses_midpoints() {
        let boundaries = grapheme_boundaries("abcd");
        let widths = [0.0, 10.0, 20.0, 30.0, 40.0];
        assert_eq!(caret_at_x(&boundaries, &widths, 2.0), 0);
        assert_eq!(caret_at_x(&boundaries, &widths, 8.0), 1);
        assert_eq!(caret_at_x(&boundaries, &widths, 100.0), 4);
    }
}
