import { describe, it, expect } from 'vitest';
import { enterContinuation, backspaceMarkup } from './continueMarkup';

describe('enterContinuation', () => {
  it('continues a bullet list', () => {
    const r = enterContinuation('- buy milk', 10, 10);
    expect(r).toEqual({ content: '- buy milk\n- ', cursor: 13 });
  });

  it('splits an item at the caret', () => {
    const r = enterContinuation('- buy milk', 6, 6);
    expect(r).toEqual({ content: '- buy \n- milk', cursor: 9 });
  });

  it('increments an ordered list', () => {
    expect(enterContinuation('3. third', 8, 8)).toEqual({ content: '3. third\n4. ', cursor: 12 });
    expect(enterContinuation('3) third', 8, 8)).toEqual({ content: '3) third\n4) ', cursor: 12 });
  });

  it('restarts a task item unchecked', () => {
    const r = enterContinuation('- [x] done thing', 16, 16);
    expect(r).toEqual({ content: '- [x] done thing\n- [ ] ', cursor: 23 });
  });

  it('exits the list on an empty item', () => {
    const r = enterContinuation('- one\n- ', 8, 8);
    expect(r).toEqual({ content: '- one\n', cursor: 6 });
  });

  it('exits an empty task item', () => {
    const r = enterContinuation('- [ ] ', 6, 6);
    expect(r).toEqual({ content: '', cursor: 0 });
  });

  it('exits a bare task item with no trailing space', () => {
    // "- [ ]" at line end: the checkbox group must still match (the
    // trailing space is optional at line end), so Enter exits the
    // list instead of continuing with a fresh bullet.
    const r = enterContinuation('- [ ]', 5, 5);
    expect(r).toEqual({ content: '', cursor: 0 });
    const checked = enterContinuation('- [x]', 5, 5);
    expect(checked).toEqual({ content: '', cursor: 0 });
  });

  it('returns null when the caret is at or before the marker start', () => {
    // Enter there splits the prefix itself (standard semantics) —
    // the textarea default must run instead of a continuation.
    expect(enterContinuation('- item', 0, 0)).toBeNull();
    expect(enterContinuation('  - item', 2, 2)).toBeNull();
    expect(enterContinuation('  - item', 1, 1)).toBeNull();
    expect(enterContinuation('> quote', 0, 0)).toBeNull();
  });

  it('renumbers following ordered items after Enter', () => {
    const content = '1. a\n2. b\n3. c';
    const r = enterContinuation(content, 4, 4);
    expect(r).toEqual({ content: '1. a\n2. \n3. b\n4. c', cursor: 8 });
  });

  it('replaces an active selection instead of splitting at the caret', () => {
    // The selected text is removed, the continuation is inserted where
    // it was, and the text after the selection moves to the new line.
    const r = enterContinuation('- hello world', 2, 7);
    expect(r).toEqual({ content: '- \n-  world', cursor: 5 });
  });

  it('renumbers across a digit-width change (9 -> 10) mid-run', () => {
    const content = '9. a\n9. b\n9. c';
    const r = enterContinuation(content, 4, 4);
    expect(r).toEqual({ content: '9. a\n10. \n11. b\n12. c', cursor: 9 });
  });

  it('renumbering stops at an item with no trailing space', () => {
    // A bare "2." line is not a renumberable item (the scan requires
    // the marker's trailing space), so the run ends before it and the
    // line is left exactly as written.
    const content = '1. a\n2.';
    const r = enterContinuation(content, 4, 4);
    expect(r).toEqual({ content: '1. a\n2. \n2.', cursor: 8 });
  });

  it('renumbering stops at a different list or a blank-separated block', () => {
    const content = '1. a\n- bullet\n2. b';
    const r = enterContinuation(content, 4, 4);
    expect(r).toEqual({ content: '1. a\n2. \n- bullet\n2. b', cursor: 8 });
    const other = '1. a\n\n5. b';
    const r2 = enterContinuation(other, 4, 4);
    expect(r2).toEqual({ content: '1. a\n2. \n\n5. b', cursor: 8 });
  });

  it('keeps indentation', () => {
    const r = enterContinuation('  - nested', 10, 10);
    expect(r).toEqual({ content: '  - nested\n  - ', cursor: 15 });
  });

  it('continues a blockquote', () => {
    const r = enterContinuation('> quoted words', 14, 14);
    expect(r).toEqual({ content: '> quoted words\n> ', cursor: 17 });
  });

  it('continues a list inside a blockquote', () => {
    const r = enterContinuation('> - item', 8, 8);
    expect(r).toEqual({ content: '> - item\n> - ', cursor: 13 });
  });

  it('returns null on a plain line', () => {
    expect(enterContinuation('just text', 9, 9)).toBeNull();
    expect(enterContinuation('# heading', 9, 9)).toBeNull();
    expect(enterContinuation('', 0, 0)).toBeNull();
  });
});

describe('backspaceMarkup', () => {
  it('removes the checkbox level first', () => {
    const r = backspaceMarkup('- [ ] task', 6);
    expect(r).toEqual({ content: '- task', cursor: 2 });
  });

  it('removes the checkbox level on a bare task marker at line end', () => {
    const r = backspaceMarkup('- [ ]', 5);
    expect(r).toEqual({ content: '- ', cursor: 2 });
  });

  it('removes the list marker level', () => {
    const r = backspaceMarkup('- task', 2);
    expect(r).toEqual({ content: 'task', cursor: 0 });
  });

  it('removes one quote level', () => {
    const r = backspaceMarkup('> > deep', 4);
    expect(r).toEqual({ content: '> deep', cursor: 2 });
  });

  it('returns null when the caret is not after a marker', () => {
    expect(backspaceMarkup('- task', 4)).toBeNull();
    expect(backspaceMarkup('plain', 3)).toBeNull();
    expect(backspaceMarkup('- task', 0)).toBeNull();
  });
});
