//! Undo and redo that survive autosave.
//!
//! Ported 1:1 from 1.1.0 `src/lib/history.ts`. Each step is a delta —
//! `start`, `removed`, `inserted`, caret before/after — never a full
//! snapshot. Consecutive edits coalesce into one step only when they
//! share a kind (typing never merges with deletion), land adjacent to
//! the previous step's region, and arrive within 700 ms; a newline or
//! a >50-character edit always starts a fresh step, and callers can
//! force one (Tab, cut/paste, formatting, Enter continuation). A
//! burst is also bounded as a whole — two seconds from its first
//! edit, or 100 characters merged — so steady typing without a
//! pause or a newline cannot become one giant undo step.
//!
//! Units: 1.1.0 counted UTF-16 code units; 2.0.0 counts Unicode
//! scalar values for the caps and the 50-character rule, while caret
//! positions handed in and back are byte offsets.
//! Caps, over both stacks together: 2M characters of stored patch
//! text and 500 steps; the oldest undo step goes first and the
//! newest always survives.

/// What kind of edit this was. Only `Type` and `Delete` coalesce,
/// and never with each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Type,
    Delete,
    Other,
}

#[derive(Clone, Debug)]
struct Step {
    /// Character offset in the pre-edit document.
    start: usize,
    removed: String,
    inserted: String,
    cursor_before: usize,
    cursor_after: usize,
    /// Selection anchors before/after, so undo restores the whole
    /// selection, not just the caret. Equal to the cursor when
    /// nothing was selected.
    anchor_before: usize,
    anchor_after: usize,
}

const BURST_THRESHOLD_MS: f64 = 700.0;
/// Longest a coalesced burst may run from its first edit.
const MAX_BURST_MS: f64 = 2_000.0;
/// Most characters one coalesced step may merge.
const MAX_BURST_CHARS: usize = 100;
const MAX_STORED_CHARS: usize = 2 * 1024 * 1024;
const MAX_STEPS: usize = 500;

/// Common prefix/suffix diff between two document states: where they
/// differ (as a character offset), what was removed and what inserted.
/// Compared byte by byte and snapped to character boundaries, which
/// gives the same answer as comparing characters without first copying
/// both documents into character arrays.
fn diff_region(prev: &str, next: &str) -> (usize, String, String) {
    let (a, b) = (prev.as_bytes(), next.as_bytes());
    let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !prev.is_char_boundary(start) {
        start -= 1;
    }
    let room = a.len().min(b.len()) - start;
    let mut common = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(room)
        .take_while(|(x, y)| x == y)
        .count();
    // A shared tail that starts inside a character starts at the next
    // whole one; continuation bytes are the same in both texts there.
    while common > 0 && !prev.is_char_boundary(a.len() - common) {
        common -= 1;
    }
    let (prev_end, next_end) = (a.len() - common, b.len() - common);
    (
        prev[..start].chars().count(),
        prev[start..prev_end].to_string(),
        next[start..next_end].to_string(),
    )
}

/// A byte offset moved down to the nearest character boundary.
fn snap_boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Characters a step stores, for the memory cap.
fn step_size(step: &Step) -> usize {
    step.removed.chars().count() + step.inserted.chars().count()
}

fn char_to_byte(text: &str, char_pos: usize) -> usize {
    text.char_indices()
        .nth(char_pos)
        .map_or(text.len(), |(i, _)| i)
}

/// Replace `removed_chars` characters at character offset `start`
/// with `inserted`.
fn splice(text: &str, start: usize, removed_chars: usize, inserted: &str) -> String {
    let from = char_to_byte(text, start);
    let to = char_to_byte(text, start + removed_chars);
    let mut out = String::with_capacity(text.len() - (to - from) + inserted.len());
    out.push_str(&text[..from]);
    out.push_str(inserted);
    out.push_str(&text[to..]);
    out
}

#[derive(Clone, Debug)]
pub struct History {
    steps: Vec<Step>,
    redo_steps: Vec<Step>,
    present: String,
    last_kind: Option<Kind>,
    last_record_ms: f64,
    /// When the current coalescing burst started, so its total
    /// duration can be bounded, not just the gap between edits.
    burst_start_ms: f64,
}

impl History {
    pub fn new(text: &str, _caret: usize) -> History {
        History {
            steps: Vec::new(),
            redo_steps: Vec::new(),
            present: text.to_string(),
            last_kind: None,
            last_record_ms: 0.0,
            burst_start_ms: 0.0,
        }
    }

    /// Reset history for a newly opened note.
    pub fn reset(&mut self, text: &str, _caret: usize) {
        self.steps.clear();
        self.redo_steps.clear();
        self.present = text.to_string();
        self.last_kind = None;
        self.last_record_ms = 0.0;
        self.burst_start_ms = 0.0;
    }

    /// The content the history currently tracks.
    pub fn present(&self) -> &str {
        &self.present
    }

    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_steps.is_empty()
    }

    /// Record an edit that produced `text`. `before` and `after` are
    /// the caret (byte offset) before and after the edit; `force`
    /// always starts a fresh step, and the edit after a forced step
    /// never merges into it either (a cut is its own step, and the
    /// Backspace right after it is another). Recording the unchanged
    /// text is a no-op.
    pub fn record(&mut self, text: &str, before: usize, after: usize, kind: Kind, force: bool) {
        self.record_selection(text, (before, before), (after, after), kind, force);
    }

    /// [`History::record`] keeping the whole selection:
    /// `(anchor, caret)` before and after the edit.
    pub fn record_selection(
        &mut self,
        text: &str,
        before: (usize, usize),
        after: (usize, usize),
        kind: Kind,
        force: bool,
    ) {
        self.record_selection_at(
            text,
            before,
            after,
            kind,
            force,
            crate::model::time::monotonic() * 1000.0,
        );
    }

    /// [`History::record`] with the clock handed in, so the 700 ms
    /// burst window is testable without sleeping.
    pub fn record_at(
        &mut self,
        text: &str,
        before: usize,
        after: usize,
        kind: Kind,
        force: bool,
        now_ms: f64,
    ) {
        self.record_selection_at(text, (before, before), (after, after), kind, force, now_ms);
    }

    /// [`History::record_selection`] with the clock handed in.
    pub fn record_selection_at(
        &mut self,
        text: &str,
        before: (usize, usize),
        after: (usize, usize),
        kind: Kind,
        force: bool,
        now_ms: f64,
    ) {
        if text == self.present {
            return;
        }
        // Cursors are clamped to the documents they belong to, so
        // undo and redo can never hand back a caret past the end.
        let anchor_before = snap_boundary(&self.present, before.0.min(self.present.len()));
        let before = snap_boundary(&self.present, before.1.min(self.present.len()));
        let anchor_after = snap_boundary(text, after.0.min(text.len()));
        let after = snap_boundary(text, after.1.min(text.len()));
        let (start, removed, inserted) = diff_region(&self.present, text);
        let involves_newline = inserted.contains('\n') || removed.contains('\n');
        let paste_like = inserted.chars().count() > 50 || removed.chars().count() > 50;
        let adjacent = self.steps.last().is_some_and(|last| {
            start <= last.start + last.inserted.chars().count()
                && start + removed.chars().count() >= last.start
        });
        // The merged step's size if this edit joins the burst:
        // what the last step already holds plus this edit.
        let merged_chars = self.steps.last().map_or(0, |last| {
            last.inserted.chars().count()
                + last.removed.chars().count()
                + inserted.chars().count()
                + removed.chars().count()
        });
        let can_coalesce = !force
            && !self.steps.is_empty()
            && self.redo_steps.is_empty()
            && self.last_kind == Some(kind)
            && kind != Kind::Other
            && now_ms - self.last_record_ms < BURST_THRESHOLD_MS
            && now_ms - self.burst_start_ms < MAX_BURST_MS
            && merged_chars <= MAX_BURST_CHARS
            && !involves_newline
            && !paste_like
            && adjacent;

        if can_coalesce {
            // Merge by re-diffing the document from before the last
            // step against the newest text — always correct.
            let last = self.steps.last().expect("checked above");
            let before_last = splice(
                &self.present,
                last.start,
                last.inserted.chars().count(),
                &last.removed.clone(),
            );
            let cursor_before = last.cursor_before;
            let anchor_before = last.anchor_before;
            let (start, removed, inserted) = diff_region(&before_last, text);
            *self.steps.last_mut().expect("checked above") = Step {
                start,
                removed,
                inserted,
                cursor_before,
                cursor_after: after,
                anchor_before,
                anchor_after,
            };
        } else {
            self.steps.push(Step {
                start,
                removed,
                inserted,
                cursor_before: before,
                cursor_after: after,
                anchor_before,
                anchor_after,
            });
        }
        // A fresh edit invalidates redo; clear before trimming so the
        // caps count only steps that actually survive.
        self.redo_steps.clear();
        self.trim_to_cap();
        self.present = text.to_string();
        // A forced step is a boundary on both sides: it merged with
        // nothing before it, and nothing after it merges into it.
        self.last_kind = if force { None } else { Some(kind) };
        self.last_record_ms = now_ms;
        if !can_coalesce {
            self.burst_start_ms = now_ms;
        }
    }

    /// Undo one step: the restored text and the caret before it.
    pub fn undo(&mut self) -> Option<(String, usize)> {
        self.undo_selection().map(|(text, _, caret)| (text, caret))
    }

    /// Undo one step: the restored text and the whole selection
    /// `(anchor, caret)` from before it.
    pub fn undo_selection(&mut self) -> Option<(String, usize, usize)> {
        let step = self.steps.pop()?;
        self.present = splice(
            &self.present,
            step.start,
            step.inserted.chars().count(),
            &step.removed,
        );
        let cursor = step.cursor_before;
        let anchor = step.anchor_before;
        self.redo_steps.push(step);
        // The next record must never merge across an undo.
        self.last_kind = None;
        self.last_record_ms = 0.0;
        self.burst_start_ms = 0.0;
        Some((self.present.clone(), anchor, cursor))
    }

    /// Redo one step: the re-applied text and the caret after it.
    pub fn redo(&mut self) -> Option<(String, usize)> {
        self.redo_selection().map(|(text, _, caret)| (text, caret))
    }

    /// Redo one step: the re-applied text and the whole selection
    /// `(anchor, caret)` from after it.
    pub fn redo_selection(&mut self) -> Option<(String, usize, usize)> {
        let step = self.redo_steps.pop()?;
        self.present = splice(
            &self.present,
            step.start,
            step.removed.chars().count(),
            &step.inserted,
        );
        let cursor = step.cursor_after;
        let anchor = step.anchor_after;
        self.steps.push(step);
        self.last_kind = None;
        self.last_record_ms = 0.0;
        self.burst_start_ms = 0.0;
        Some((self.present.clone(), anchor, cursor))
    }

    fn trim_to_cap(&mut self) {
        let mut total: usize = self
            .steps
            .iter()
            .chain(self.redo_steps.iter())
            .map(step_size)
            .sum();
        while total > MAX_STORED_CHARS || self.steps.len() + self.redo_steps.len() > MAX_STEPS {
            if self.steps.len() > 1 {
                let dropped = self.steps.remove(0);
                total -= step_size(&dropped);
            } else if !self.redo_steps.is_empty() {
                let dropped = self.redo_steps.remove(0);
                total -= step_size(&dropped);
            } else {
                break;
            }
        }
    }
}

impl Default for History {
    fn default() -> History {
        History::new("", 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from history.test.ts (12 tests). Name mapping: the
    // "EditorHistory <group>" describe prefix and spaces become
    // underscores, parentheses are dropped. The mocked Date.now
    // becomes record_at's handed-in clock.

    struct Clock(f64);
    impl Clock {
        fn advance(&mut self, ms: f64) {
            self.0 += ms;
        }
        fn record(&self, h: &mut History, text: &str, before: usize, after: usize, kind: Kind) {
            h.record_at(text, before, after, kind, false, self.0);
        }
        fn record_forced(
            &self,
            h: &mut History,
            text: &str,
            before: usize,
            after: usize,
            kind: Kind,
        ) {
            h.record_at(text, before, after, kind, true, self.0);
        }
    }

    fn drain_undo(h: &mut History) -> usize {
        let mut n = 0;
        while h.undo().is_some() {
            n += 1;
        }
        n
    }

    // "merges a typing burst into one step (merge by re-diff)"
    #[test]
    fn editor_history_coalescing_merges_a_typing_burst_into_one_step_merge_by_re_diff() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        clock.advance(100.0);
        clock.record(&mut h, "ab", 1, 2, Kind::Type);
        clock.advance(100.0);
        clock.record(&mut h, "abc", 2, 3, Kind::Type);
        assert_eq!(h.undo(), Some((String::new(), 0)));
        assert!(!h.can_undo());
        assert_eq!(h.redo(), Some(("abc".to_string(), 3)));
    }

    #[test]
    fn editor_history_coalescing_never_coalesces_typing_with_deletion_in_either_order() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        clock.advance(50.0);
        clock.record(&mut h, "", 1, 0, Kind::Delete);
        assert_eq!(drain_undo(&mut h), 2);

        let mut h2 = History::new("x", 0);
        clock.record(&mut h2, "", 1, 0, Kind::Delete);
        clock.advance(50.0);
        clock.record(&mut h2, "y", 0, 1, Kind::Type);
        assert_eq!(drain_undo(&mut h2), 2);
    }

    #[test]
    fn editor_history_coalescing_a_newline_always_starts_a_fresh_step() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        clock.advance(50.0);
        clock.record(&mut h, "a\n", 1, 2, Kind::Type);
        assert_eq!(drain_undo(&mut h), 2);
    }

    #[test]
    fn editor_history_coalescing_an_edit_over_50_chars_always_starts_a_fresh_step() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        clock.advance(50.0);
        let big = format!("a{}", "x".repeat(60));
        clock.record(&mut h, &big, 1, 61, Kind::Type);
        assert_eq!(drain_undo(&mut h), 2);
    }

    #[test]
    fn editor_history_coalescing_the_700_ms_burst_window_bounds_coalescing() {
        let mut clock = Clock(1_000_000.0);
        let mut inside = History::new("", 0);
        clock.record(&mut inside, "a", 0, 1, Kind::Type);
        clock.advance(699.0);
        clock.record(&mut inside, "ab", 1, 2, Kind::Type);
        assert_eq!(drain_undo(&mut inside), 1);

        let mut outside = History::new("", 0);
        clock.record(&mut outside, "a", 0, 1, Kind::Type);
        clock.advance(701.0);
        clock.record(&mut outside, "ab", 1, 2, Kind::Type);
        assert_eq!(drain_undo(&mut outside), 2);
    }

    #[test]
    fn editor_history_coalescing_force_new_step_always_starts_a_fresh_step() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        clock.advance(50.0);
        clock.record_forced(&mut h, "ab", 1, 2, Kind::Type);
        assert_eq!(drain_undo(&mut h), 2);
    }

    #[test]
    fn a_backspace_after_a_cut_does_not_merge_into_the_cut() {
        // Cut records as a forced Delete; the Backspace right after
        // it is the same kind, adjacent and inside the burst window,
        // and still gets its own step.
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("abcd", 4);
        clock.record_forced(&mut h, "ab", 4, 2, Kind::Delete);
        clock.advance(50.0);
        clock.record(&mut h, "a", 2, 1, Kind::Delete);
        assert_eq!(h.undo(), Some(("ab".to_string(), 2)));
        assert_eq!(h.undo(), Some(("abcd".to_string(), 4)));
        assert!(!h.can_undo());
    }

    #[test]
    fn editor_history_coalescing_recording_the_unchanged_content_is_a_no_op() {
        let clock = Clock(1_000_000.0);
        let mut h = History::new("same", 0);
        clock.record(&mut h, "same", 0, 0, Kind::Other);
        assert!(!h.can_undo());
    }

    #[test]
    fn editor_history_redo_a_fresh_edit_after_undo_invalidates_the_redo_stack() {
        let clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record_forced(&mut h, "a", 0, 1, Kind::Other);
        clock.record_forced(&mut h, "ab", 1, 2, Kind::Other);
        assert_eq!(h.undo().map(|(t, _)| t), Some("a".to_string()));
        assert!(h.can_redo());
        clock.record_forced(&mut h, "ax", 1, 2, Kind::Other);
        assert!(!h.can_redo());
        assert_eq!(h.redo(), None);
    }

    #[test]
    fn editor_history_redo_an_edit_never_coalesces_across_an_undo() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        h.undo();
        clock.advance(50.0);
        clock.record(&mut h, "a", 0, 1, Kind::Type);
        assert!(!h.can_redo());
        assert_eq!(drain_undo(&mut h), 1);
    }

    #[test]
    fn editor_history_caps_the_byte_cap_drops_the_oldest_steps_first() {
        let mut clock = Clock(1_000_000.0);
        let chunk = "x".repeat(600_000);
        let mut h = History::new("", 0);
        let mut content = String::new();
        for _ in 0..4 {
            content.push_str(&chunk);
            clock.advance(1000.0);
            clock.record_forced(&mut h, &content.clone(), 0, content.len(), Kind::Other);
        }
        assert_eq!(drain_undo(&mut h), 3);
        assert_eq!(h.present(), chunk);
    }

    #[test]
    fn editor_history_caps_a_single_step_larger_than_the_byte_cap_survives() {
        let clock = Clock(1_000_000.0);
        let big = "x".repeat(2_100_000);
        let mut h = History::new("", 0);
        clock.record_forced(&mut h, &big, 0, big.len(), Kind::Other);
        assert!(h.can_undo());
        assert_eq!(h.undo().map(|(t, _)| t), Some(String::new()));
    }

    #[test]
    fn editor_history_caps_the_step_count_is_capped_at_500() {
        let mut clock = Clock(1_000_000.0);
        let mut h = History::new("", 0);
        let mut content = String::new();
        for i in 0..600 {
            content.push('a');
            clock.advance(1000.0);
            clock.record_forced(&mut h, &content.clone(), i, i + 1, Kind::Other);
        }
        assert_eq!(drain_undo(&mut h), 500);
        assert_eq!(h.present(), "a".repeat(100));
    }

    #[test]
    fn cursors_are_clamped_to_their_documents() {
        let mut history = History::new("abc", 0);
        history.record("abcd", 999, 999, Kind::Type, true);
        let (text, cursor) = history.undo().unwrap();
        assert_eq!(text, "abc");
        assert_eq!(cursor, 3);
        let (text, cursor) = history.redo().unwrap();
        assert_eq!(text, "abcd");
        assert_eq!(cursor, 4);
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn undo_and_redo_restore_the_whole_selection() {
        let mut h = History::new("hello world", 0);
        // Bold applied to a selection: one forced step.
        h.record_selection_at("**hello** world", (0, 5), (2, 7), Kind::Other, true, 0.0);
        assert_eq!(h.undo_selection(), Some(("hello world".to_string(), 0, 5)));
        assert_eq!(
            h.redo_selection(),
            Some(("**hello** world".to_string(), 2, 7))
        );
        // A backwards selection keeps its direction.
        h.record_selection_at("**hello** world!", (7, 2), (15, 15), Kind::Other, true, 1.0);
        assert_eq!(h.undo_selection().map(|(_, a, c)| (a, c)), Some((7, 2)));
    }

    #[test]
    fn coalesced_steps_keep_the_first_anchor() {
        let mut h = History::new("", 0);
        h.record_selection_at("a", (0, 0), (1, 1), Kind::Type, false, 0.0);
        h.record_selection_at("ab", (1, 1), (2, 2), Kind::Type, false, 50.0);
        assert_eq!(h.undo_selection(), Some((String::new(), 0, 0)));
    }
}

#[cfg(test)]
mod caret_unit_tests {
    use super::*;

    #[test]
    fn undo_caret_is_a_byte_offset_in_multibyte_text() {
        let mut h = History::new("سلامسلام", 16);
        h.record_at("سلامسلامx", 16, 17, Kind::Type, true, 0.0);
        let (_, caret) = h.undo().unwrap();
        assert_eq!(caret, 16);
        let (_, caret) = h.redo().unwrap();
        assert_eq!(caret, 17);
    }
}

#[cfg(test)]
mod lane_b_tests {
    use super::*;

    #[test]
    fn steady_typing_is_bounded_by_burst_duration() {
        // 200 chars at 600 ms gaps, no newline: used to be one
        // step, one Ctrl+Z back to empty.
        let mut h = History::new("", 0);
        let mut text = String::new();
        for i in 0..200 {
            text.push('a');
            h.record_at(&text, i, i + 1, Kind::Type, false, i as f64 * 600.0);
        }
        let mut steps = 0;
        while h.undo().is_some() {
            steps += 1;
        }
        assert!(steps > 10, "steps: {steps}");
    }

    #[test]
    fn fast_typing_is_bounded_by_merged_size() {
        // 300 chars inside the burst window: the 100-char cap
        // splits it even though no pause ever happens.
        let mut h = History::new("", 0);
        let mut text = String::new();
        for i in 0..300 {
            text.push('a');
            h.record_at(&text, i, i + 1, Kind::Type, false, i as f64 * 5.0);
        }
        let (after_one_undo, _) = h.undo().expect("undo");
        assert!(
            after_one_undo.chars().count() >= 200,
            "one undo ate {} chars",
            300 - after_one_undo.chars().count()
        );
    }

    #[test]
    fn a_short_burst_still_coalesces() {
        let mut h = History::new("", 0);
        h.record_at("hello", 0, 5, Kind::Type, false, 0.0);
        h.record_at("hello world", 5, 11, Kind::Type, false, 100.0);
        assert_eq!(h.undo(), Some((String::new(), 0)));
        assert!(!h.can_undo());
    }
}
