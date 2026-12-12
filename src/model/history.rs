//! Undo and redo that survive autosave.
//!
//! Ported 1:1 from 1.1.0 `src/lib/history.ts`. Each step is a delta —
//! `start`, `removed`, `inserted`, caret before/after — never a full
//! snapshot. Consecutive edits coalesce into one step only when they
//! share a kind (typing never merges with deletion), land adjacent to
//! the previous step's region, and arrive within 700 ms; a newline or
//! a >50-character edit always starts a fresh step, and callers can
//! force one (Tab, cut/paste, formatting, Enter continuation).
//!
//! Units: 1.1.0 counted UTF-16 code units; 2.0.0 counts Unicode
//! scalar values for the caps and the 50-character rule, while caret positions handed in and back are byte offsets.
//! Caps, over both stacks together: 2 MiB of stored patch text
//! (counted in characters) and 500 steps; the oldest undo step goes
//! first and the newest always survives.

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
}

const BURST_THRESHOLD_MS: f64 = 700.0;
const MAX_STORED_CHARS: usize = 2 * 1024 * 1024;
const MAX_STEPS: usize = 500;

/// Common prefix/suffix diff between two document states, in
/// characters.
fn diff_region(prev: &str, next: &str) -> (usize, String, String) {
    let prev_chars: Vec<char> = prev.chars().collect();
    let next_chars: Vec<char> = next.chars().collect();
    let min_len = prev_chars.len().min(next_chars.len());
    let mut start = 0;
    while start < min_len && prev_chars[start] == next_chars[start] {
        start += 1;
    }
    let mut prev_end = prev_chars.len();
    let mut next_end = next_chars.len();
    while prev_end > start
        && next_end > start
        && prev_chars[prev_end - 1] == next_chars[next_end - 1]
    {
        prev_end -= 1;
        next_end -= 1;
    }
    (
        start,
        prev_chars[start..prev_end].iter().collect(),
        next_chars[start..next_end].iter().collect(),
    )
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
}

impl History {
    pub fn new(text: &str, _caret: usize) -> History {
        History {
            steps: Vec::new(),
            redo_steps: Vec::new(),
            present: text.to_string(),
            last_kind: None,
            last_record_ms: 0.0,
        }
    }

    /// Reset history for a newly opened note.
    pub fn reset(&mut self, text: &str, _caret: usize) {
        self.steps.clear();
        self.redo_steps.clear();
        self.present = text.to_string();
        self.last_kind = None;
        self.last_record_ms = 0.0;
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
    /// always starts a fresh step. Recording the unchanged text is a
    /// no-op.
    pub fn record(&mut self, text: &str, before: usize, after: usize, kind: Kind, force: bool) {
        self.record_at(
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
        if text == self.present {
            return;
        }
        let (start, removed, inserted) = diff_region(&self.present, text);
        let involves_newline = inserted.contains('\n') || removed.contains('\n');
        let paste_like = inserted.chars().count() > 50 || removed.chars().count() > 50;
        let adjacent = self.steps.last().is_some_and(|last| {
            start <= last.start + last.inserted.chars().count()
                && start + removed.chars().count() >= last.start
        });
        let can_coalesce = !force
            && !self.steps.is_empty()
            && self.redo_steps.is_empty()
            && self.last_kind == Some(kind)
            && kind != Kind::Other
            && now_ms - self.last_record_ms < BURST_THRESHOLD_MS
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
            let (start, removed, inserted) = diff_region(&before_last, text);
            *self.steps.last_mut().expect("checked above") = Step {
                start,
                removed,
                inserted,
                cursor_before,
                cursor_after: after,
            };
        } else {
            self.steps.push(Step {
                start,
                removed,
                inserted,
                cursor_before: before,
                cursor_after: after,
            });
        }
        // A fresh edit invalidates redo; clear before trimming so the
        // caps count only steps that actually survive.
        self.redo_steps.clear();
        self.trim_to_cap();
        self.present = text.to_string();
        self.last_kind = Some(kind);
        self.last_record_ms = now_ms;
    }

    /// Undo one step: the restored text and the caret before it.
    pub fn undo(&mut self) -> Option<(String, usize)> {
        let step = self.steps.pop()?;
        self.present = splice(
            &self.present,
            step.start,
            step.inserted.chars().count(),
            &step.removed,
        );
        let cursor = step.cursor_before;
        self.redo_steps.push(step);
        // The next record must never merge across an undo.
        self.last_kind = None;
        self.last_record_ms = 0.0;
        Some((self.present.clone(), cursor))
    }

    /// Redo one step: the re-applied text and the caret after it.
    pub fn redo(&mut self) -> Option<(String, usize)> {
        let step = self.redo_steps.pop()?;
        self.present = splice(
            &self.present,
            step.start,
            step.removed.chars().count(),
            &step.inserted,
        );
        let cursor = step.cursor_after;
        self.steps.push(step);
        self.last_kind = None;
        self.last_record_ms = 0.0;
        Some((self.present.clone(), cursor))
    }

    fn trim_to_cap(&mut self) {
        let stored = |steps: &[Step]| -> usize {
            steps
                .iter()
                .map(|s| s.removed.chars().count() + s.inserted.chars().count())
                .sum()
        };
        let mut total = stored(&self.steps) + stored(&self.redo_steps);
        while total > MAX_STORED_CHARS || self.steps.len() + self.redo_steps.len() > MAX_STEPS {
            if self.steps.len() > 1 {
                let dropped = self.steps.remove(0);
                total -= dropped.removed.chars().count() + dropped.inserted.chars().count();
            } else if !self.redo_steps.is_empty() {
                let dropped = self.redo_steps.remove(0);
                total -= dropped.removed.chars().count() + dropped.inserted.chars().count();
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
}
