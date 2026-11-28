/**
 * Caret line/column for the editor footer, computed incrementally.
 *
 * The naive count scans from the top of the buffer to the caret on
 * every selection event — O(caret position) per keystroke on a large
 * note. This keeps the last computed (text, pos, line) as a cache and
 * extends the count from it:
 *
 * - Same text: count only the newlines between the cached position
 *   and the new one (caret moves are usually a few characters).
 * - Changed text: the cache still holds when the prefix up to the
 *   cached position is unchanged — true for edits AT the caret
 *   (typing, Backspace), which is where selection events fire — and
 *   the count extends over the edited region in the new text.
 * - Otherwise (an edit landed before the caret: undo, replace-all,
 *   an external adopt) the prefix check fails and the count falls
 *   back to a full scan.
 *
 * The column always comes from a backward scan to the line start, so
 * both numbers are exact on every path — the cache only ever skips
 * work whose result it can prove.
 */

export interface CaretLineCache {
  text: string;
  pos: number;
  line: number;
}

function countNewlines(text: string, from: number, to: number): number {
  let n = 0;
  for (let i = from; i < to; i++) {
    if (text[i] === '\n') n++;
  }
  return n;
}

/**
 * Whether `a` and `b` agree on their first `n` UTF-16 units. A char
 * loop with early exit instead of two slice() copies: the prefix
 * proof runs on every selection event, and slicing allocated two
 * O(caret) strings per event — the same order as the scan this
 * module exists to avoid. Indexing past a string's end yields
 * undefined on both sides, which matches slice semantics exactly
 * (a shorter string diverges at its first missing unit).
 */
function sharesPrefix(a: string, b: string, n: number): boolean {
  for (let i = 0; i < n; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function computeCaretLineCol(
  text: string,
  pos: number,
  cache: CaretLineCache | null,
): { line: number; col: number; cache: CaretLineCache } {
  let line: number | null = null;
  if (cache) {
    if (cache.text === text) {
      line =
        pos >= cache.pos
          ? cache.line + countNewlines(text, cache.pos, pos)
          : cache.line - countNewlines(text, pos, cache.pos);
    } else if (
      pos >= cache.pos &&
      sharesPrefix(text, cache.text, cache.pos)
    ) {
      // Edit at or after the cached position: the line there is
      // unchanged, and the newlines between it and the caret are
      // counted in the NEW text.
      line = cache.line + countNewlines(text, cache.pos, pos);
    } else if (
      pos < cache.pos &&
      sharesPrefix(text, cache.text, pos)
    ) {
      // Edit at the caret moving it back (Backspace over text): the
      // shared prefix makes the old text authoritative for the
      // removed region between the new and cached positions.
      line = cache.line - countNewlines(cache.text, pos, cache.pos);
    }
  }
  if (line === null) {
    line = 1 + countNewlines(text, 0, pos);
  }
  let lineStart = pos;
  while (lineStart > 0 && text[lineStart - 1] !== '\n') lineStart--;
  return { line, col: pos - lineStart + 1, cache: { text, pos, line } };
}
