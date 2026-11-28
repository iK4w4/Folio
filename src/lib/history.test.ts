import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { EditorHistory } from './history';

// The history's first suite: it pins the coalescing rules, the
// merge-by-re-diff behavior, both caps, redo invalidation, and the
// single-oversized-step survival. Date.now is mocked so the 700 ms
// burst window is exercised deterministically.

let now = 1_000_000;

beforeEach(() => {
  now = 1_000_000;
  vi.spyOn(Date, 'now').mockImplementation(() => now);
});

afterEach(() => {
  vi.restoreAllMocks();
});

const advance = (ms: number) => {
  now += ms;
};

/** Undo until the stack is empty; returns how many steps there were. */
function drainUndo(h: EditorHistory): number {
  let n = 0;
  while (h.undo()) n++;
  return n;
}

describe('EditorHistory coalescing', () => {
  it('merges a typing burst into one step (merge by re-diff)', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'type');
    advance(100);
    h.record('ab', 1, 2, 'type');
    advance(100);
    h.record('abc', 2, 3, 'type');
    // One step: a single undo returns to the pre-burst document, and
    // the merged step keeps the burst's FIRST cursorBefore.
    const snap = h.undo();
    expect(snap).toEqual({ content: '', cursor: 0 });
    expect(h.canUndo).toBe(false);
    // Redo restores the whole burst at once.
    expect(h.redo()).toEqual({ content: 'abc', cursor: 3 });
  });

  it('never coalesces typing with deletion, in either order', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'type');
    advance(50);
    h.record('', 1, 0, 'delete');
    expect(drainUndo(h)).toBe(2);

    const h2 = new EditorHistory('x');
    h2.record('', 1, 0, 'delete');
    advance(50);
    h2.record('y', 0, 1, 'type');
    expect(drainUndo(h2)).toBe(2);
  });

  it('a newline always starts a fresh step', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'type');
    advance(50);
    h.record('a\n', 1, 2, 'type');
    expect(drainUndo(h)).toBe(2);
  });

  it('an edit over 50 chars always starts a fresh step', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'type');
    advance(50);
    h.record('a' + 'x'.repeat(60), 1, 61, 'type');
    expect(drainUndo(h)).toBe(2);
  });

  it('the 700 ms burst window bounds coalescing', () => {
    const inside = new EditorHistory('');
    inside.record('a', 0, 1, 'type');
    advance(699);
    inside.record('ab', 1, 2, 'type');
    expect(drainUndo(inside)).toBe(1);

    const outside = new EditorHistory('');
    outside.record('a', 0, 1, 'type');
    advance(701);
    outside.record('ab', 1, 2, 'type');
    expect(drainUndo(outside)).toBe(2);
  });

  it('forceNewStep always starts a fresh step', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'type');
    advance(50);
    h.record('ab', 1, 2, 'type', true);
    expect(drainUndo(h)).toBe(2);
  });

  it('recording the unchanged content is a no-op', () => {
    const h = new EditorHistory('same');
    h.record('same', 0, 0, 'other');
    expect(h.canUndo).toBe(false);
  });
});

describe('EditorHistory redo', () => {
  it('a fresh edit after undo invalidates the redo stack', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'other', true);
    h.record('ab', 1, 2, 'other', true);
    expect(h.undo()?.content).toBe('a');
    expect(h.canRedo).toBe(true);
    h.record('ax', 1, 2, 'other', true);
    expect(h.canRedo).toBe(false);
    expect(h.redo()).toBeNull();
  });

  it('an edit never coalesces across an undo', () => {
    const h = new EditorHistory('');
    h.record('a', 0, 1, 'type');
    h.undo();
    advance(50);
    h.record('a', 0, 1, 'type');
    // The re-typed text is its own step, not merged into the undone one.
    expect(h.canRedo).toBe(false);
    expect(drainUndo(h)).toBe(1);
  });
});

describe('EditorHistory caps', () => {
  it('the byte cap drops the oldest steps first', () => {
    const chunk = 'x'.repeat(600_000);
    const h = new EditorHistory('');
    let content = '';
    for (let i = 0; i < 4; i++) {
      content += chunk;
      advance(1000);
      h.record(content, 0, content.length, 'other', true);
    }
    // 4 x 600 KB = 2.4 MB of patch text over the 2 MB cap: the oldest
    // step drops, leaving 3 steps / 1.8 MB.
    expect(drainUndo(h)).toBe(3);
    expect(h.presentContent).toBe(chunk);
  });

  it('a single step larger than the byte cap survives', () => {
    const big = 'x'.repeat(2_100_000);
    const h = new EditorHistory('');
    h.record(big, 0, big.length, 'other', true);
    expect(h.canUndo).toBe(true);
    expect(h.undo()?.content).toBe('');
  });

  it('the step count is capped at 500', () => {
    const h = new EditorHistory('');
    let content = '';
    for (let i = 0; i < 600; i++) {
      content += 'a';
      advance(1000);
      h.record(content, i, i + 1, 'other', true);
    }
    expect(drainUndo(h)).toBe(500);
    // The 100 oldest edits are gone for good: undoing everything
    // lands on the content as of edit 100, not on the empty start.
    expect(h.presentContent).toBe('a'.repeat(100));
  });
});
