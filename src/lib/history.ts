/**
 * Delta-based undo/redo for the editor textarea.
 *
 * Each step stores only the changed region — `{start, removed, inserted}`
 * plus the caret before/after — never a full-document snapshot, so a
 * 300 KB note's history costs the size of its edits, not 150 copies of
 * the note. Total stored patch text is capped (~2 MB) and the step
 * count at 500 across the undo and redo stacks together; the oldest
 * steps drop off first.
 *
 * Coalescing (the burst rule): consecutive edits merge into one step
 * only when they share a kind ('type' | 'delete' | 'other'), land
 * adjacent to the previous step's region, and arrive within 700 ms.
 * Typing never merges with deletion, a newline or a >50-char edit
 * always starts a fresh step, and callers can force a fresh step
 * (Tab, cut/paste, formatting, Enter continuation).
 *
 * The Editor keeps one instance per note (a Map keyed by file name), so
 * undo history survives note switches.
 */
export type EditKind = 'type' | 'delete' | 'other';

export interface HistoryStep {
  /** Offset in the pre-edit document where the change begins. */
  start: number;
  /** Text the edit removed (the inverse patch). */
  removed: string;
  /** Text the edit inserted (the forward patch). */
  inserted: string;
  cursorBefore: number;
  cursorAfter: number;
}

export interface HistorySnapshot {
  content: string;
  cursor: number;
}

const BURST_THRESHOLD_MS = 700;
const MAX_STORED_CHARS = 2 * 1024 * 1024;
/**
 * Hard bound on the number of retained steps, counted across the undo
 * AND redo stacks together (Revamp3): the byte cap alone lets a long
 * session accumulate thousands of tiny steps whose per-step overhead
 * (objects, closures in the editor's per-note maps) adds up.
 */
const MAX_STEPS = 500;

/** Common prefix/suffix diff between two document states. */
function diffRegion(
  prev: string,
  next: string
): { start: number; removed: string; inserted: string } {
  let start = 0;
  const minLen = Math.min(prev.length, next.length);
  while (start < minLen && prev[start] === next[start]) start++;
  let prevEnd = prev.length;
  let nextEnd = next.length;
  while (prevEnd > start && nextEnd > start && prev[prevEnd - 1] === next[nextEnd - 1]) {
    prevEnd--;
    nextEnd--;
  }
  return {
    start,
    removed: prev.slice(start, prevEnd),
    inserted: next.slice(start, nextEnd),
  };
}

export class EditorHistory {
  private steps: HistoryStep[] = [];
  private redoSteps: HistoryStep[] = [];
  private present: string;
  private lastKind: EditKind | null = null;
  private lastRecordTime = 0;

  constructor(initialContent = '', _initialCursor = 0) {
    this.present = initialContent;
  }

  /** Reset history for a newly opened note. */
  reset(content: string, _cursor = 0): void {
    this.steps = [];
    this.redoSteps = [];
    this.present = content;
    this.lastKind = null;
    this.lastRecordTime = 0;
  }

  /** The content the history currently tracks (its "present"). */
  get presentContent(): string {
    return this.present;
  }

  get canUndo(): boolean {
    return this.steps.length > 0;
  }

  get canRedo(): boolean {
    return this.redoSteps.length > 0;
  }

  /**
   * Record an edit that produced `newContent`. `cursorBefore` is the
   * caret before the edit, `cursorAfter` the caret after it. The diff
   * against the tracked present is computed here, so callers never have
   * to describe the change themselves.
   */
  record(
    newContent: string,
    cursorBefore: number,
    cursorAfter: number,
    kind: EditKind,
    forceNewStep = false
  ): void {
    if (newContent === this.present) return;
    const step = diffRegion(this.present, newContent);
    const now = Date.now();

    const last = this.steps[this.steps.length - 1];
    const involvesNewline = step.inserted.includes('\n') || step.removed.includes('\n');
    const isPasteLike = step.inserted.length > 50 || step.removed.length > 50;
    // Adjacency: the new edit's region must touch the region the last
    // step's inserted text now occupies ([last.start, last.start +
    // last.inserted.length) in current-document coordinates).
    const adjacent =
      last !== undefined &&
      step.start <= last.start + last.inserted.length &&
      step.start + step.removed.length >= last.start;
    const canCoalesce =
      !forceNewStep &&
      last !== undefined &&
      this.redoSteps.length === 0 &&
      this.lastKind === kind &&
      kind !== 'other' &&
      now - this.lastRecordTime < BURST_THRESHOLD_MS &&
      !involvesNewline &&
      !isPasteLike &&
      adjacent;

    if (canCoalesce && last) {
      // Merge by re-diffing the document from BEFORE the last step
      // against the newest content — always correct, no patch algebra.
      const beforeLast =
        this.present.slice(0, last.start) +
        last.removed +
        this.present.slice(last.start + last.inserted.length);
      const merged = diffRegion(beforeLast, newContent);
      this.steps[this.steps.length - 1] = {
        ...merged,
        cursorBefore: last.cursorBefore,
        cursorAfter,
      };
    } else {
      this.steps.push({ ...step, cursorBefore, cursorAfter });
    }
    // A fresh edit invalidates the redo stack. Clear it BEFORE the
    // trim so the caps below count only steps that actually survive —
    // trimming against about-to-be-discarded redo steps would drop
    // undo steps for nothing.
    this.redoSteps = [];
    // The cap applies to the coalesce path too: a long unbroken typing
    // burst keeps growing the merged step's patch text, and without a
    // trim here it sails past MAX_STORED_CHARS in a single step.
    this.trimToCap();
    this.present = newContent;
    this.lastKind = kind;
    this.lastRecordTime = now;
  }

  undo(): HistorySnapshot | null {
    const step = this.steps.pop();
    if (!step) return null;
    this.present =
      this.present.slice(0, step.start) +
      step.removed +
      this.present.slice(step.start + step.inserted.length);
    this.redoSteps.push(step);
    // The next record must start a fresh step, never merge across an undo.
    this.lastKind = null;
    this.lastRecordTime = 0;
    return { content: this.present, cursor: step.cursorBefore };
  }

  redo(): HistorySnapshot | null {
    const step = this.redoSteps.pop();
    if (!step) return null;
    this.present =
      this.present.slice(0, step.start) +
      step.inserted +
      this.present.slice(step.start + step.removed.length);
    this.steps.push(step);
    this.lastKind = null;
    this.lastRecordTime = 0;
    return { content: this.present, cursor: step.cursorAfter };
  }

  /**
   * Drop the oldest steps until BOTH caps fit: total stored patch text
   * (undo + redo stacks together) under MAX_STORED_CHARS, and total
   * step count (both stacks) under MAX_STEPS. Undo steps drop first —
   * they are the oldest history; redo steps (front of the stack = the
   * least recently undone) drop only when no undo step can go. The
   * newest undo step always survives (steps.length > 1 guard), so the
   * edit that triggered the trim stays undoable.
   */
  private trimToCap(): void {
    let total = 0;
    for (const s of this.steps) total += s.removed.length + s.inserted.length;
    for (const s of this.redoSteps) total += s.removed.length + s.inserted.length;
    const overChars = () => total > MAX_STORED_CHARS;
    const overCount = () => this.steps.length + this.redoSteps.length > MAX_STEPS;
    while (overChars() || overCount()) {
      if (this.steps.length > 1) {
        const dropped = this.steps.shift()!;
        total -= dropped.removed.length + dropped.inserted.length;
      } else if (this.redoSteps.length > 0) {
        const dropped = this.redoSteps.shift()!;
        total -= dropped.removed.length + dropped.inserted.length;
      } else {
        break;
      }
    }
  }
}

/**
 * Backwards-compatible alias: the pre-revamp name. The old class stored
 * full snapshots behind a different record() signature; nothing should
 * construct this anymore.
 */
export { EditorHistory as EditorHistoryManager };
