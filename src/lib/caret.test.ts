import { describe, it, expect } from 'vitest';
import { computeCaretLineCol, CaretLineCache } from './caret';

describe('computeCaretLineCol', () => {
  it('counts from scratch without a cache', () => {
    const r = computeCaretLineCol('a\nb\nc', 4, null);
    expect(r.line).toBe(3);
    expect(r.col).toBe(1);
    const mid = computeCaretLineCol('hello\nworld', 8, null);
    expect(mid.line).toBe(2);
    expect(mid.col).toBe(3);
  });

  it('extends the count forward and backward on unchanged text', () => {
    const first = computeCaretLineCol('a\nb\nc', 0, null);
    const fwd = computeCaretLineCol('a\nb\nc', 4, first.cache);
    expect(fwd.line).toBe(3);
    expect(fwd.col).toBe(1);
    const back = computeCaretLineCol('a\nb\nc', 2, fwd.cache);
    expect(back.line).toBe(2);
    expect(back.col).toBe(1);
  });

  it('stays exact when text is typed at the caret', () => {
    const before = computeCaretLineCol('a\nb', 3, null);
    expect(before.line).toBe(2);
    const typed = computeCaretLineCol('a\nbx', 4, before.cache);
    expect(typed.line).toBe(2);
    expect(typed.col).toBe(3);
    // Typing a newline at the caret moves to the next line, column 1.
    const nl = computeCaretLineCol('a\nbx\n', 5, typed.cache);
    expect(nl.line).toBe(3);
    expect(nl.col).toBe(1);
  });

  it('stays exact when Backspace removes text before the caret', () => {
    const before = computeCaretLineCol('a\nb\nc', 4, null);
    expect(before.line).toBe(3);
    // "b\n" deleted: the caret lands on 'c', now on line 2.
    const after = computeCaretLineCol('a\nc', 2, before.cache);
    expect(after.line).toBe(2);
    expect(after.col).toBe(1);
  });

  it('falls back to a full count when an edit lands before the caret', () => {
    const before = computeCaretLineCol('a\nb', 3, null);
    // A line inserted at the top: the shared-prefix check fails, so
    // the count is recomputed — and still exact.
    const after = computeCaretLineCol('x\na\nb', 3, before.cache);
    expect(after.line).toBe(2);
    expect(after.col).toBe(2);
  });

  it('the cache it returns chains: repeated moves stay incremental', () => {
    let cache: CaretLineCache | null = null;
    const text = 'one\ntwo\nthree\nfour';
    for (const pos of [0, 4, 8, 14, 19, 9, 3]) {
      const r = computeCaretLineCol(text, pos, cache);
      cache = r.cache;
      // Cross-check every step against a from-scratch count.
      const fresh = computeCaretLineCol(text, pos, null);
      expect(r.line).toBe(fresh.line);
      expect(r.col).toBe(fresh.col);
    }
  });
});
