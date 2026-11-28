/**
 * Enter / Backspace markup continuation for the plain-textarea editor —
 * the standard list-continuation semantics, adapted to a textarea
 * value + caret model.
 *
 * Enter:
 * - On a list item, the new line continues the marker: bullets keep
 *   their character, ordered lists increment (1. -> 2., 3) -> 4)), task
 *   items restart unchecked (`- [ ]`), and any indent / blockquote
 *   prefix is carried over. Text after the caret moves to the new line.
 * - On an EMPTY list item, Enter exits the list instead: the marker is
 *   removed and no newline is inserted (the quote prefix, if any,
 *   stays — you exit the list, not the quote).
 * - On a blockquote line, the `>` prefix continues.
 * - Anywhere else, returns null and the textarea's default Enter runs.
 *
 * Backspace with the caret immediately after a marker deletes ONE
 * markup level: checkbox first, then the list marker, then one quote
 * level. Anywhere else it returns null.
 */

export interface ContinuationResult {
  content: string;
  cursor: number;
}

// indent + quote prefix + list marker + optional task checkbox.
// Groups: 1 indent, 2 quote prefix (with trailing space), 3 marker,
// 4 marker's trailing space, 5 checkbox (with trailing space). The
// checkbox's trailing space is optional AT LINE END: a bare "- [ ]"
// (nothing after the bracket) is still an (empty) task item — GFM
// wants a space before item text, but the item itself exists, and
// Enter on it must exit the list like any other empty item.
const LIST_RE = /^(\s*)((?:>\s?)*)((?:[-*+]|\d{1,9}[.)]))(\s+)(\[[ xX]\](?:\s+|$))?/;
const QUOTE_RE = /^(\s*)((?:>\s?)+)/;
const ORDERED_RE = /^(\d{1,9})([.)])$/;

function lineBounds(content: string, pos: number): { lineStart: number; lineEnd: number } {
  const lineStart = pos === 0 ? 0 : content.lastIndexOf('\n', pos - 1) + 1;
  const nl = content.indexOf('\n', pos);
  const lineEnd = nl === -1 ? content.length : nl;
  return { lineStart, lineEnd };
}

export function enterContinuation(
  content: string,
  selStart: number,
  selEnd: number
): ContinuationResult | null {
  const caret = selEnd;
  const { lineStart, lineEnd } = lineBounds(content, caret);
  const line = content.slice(lineStart, lineEnd);

  const listMatch = line.match(LIST_RE);
  if (listMatch) {
    const indent = listMatch[1] ?? '';
    const quote = listMatch[2] ?? '';
    const marker = listMatch[3] ?? '';
    const checkbox = listMatch[5];
    const markerEnd = lineStart + listMatch[0].length;

    // Caret at or before the marker start: a plain newline, no
    // continuation (standard semantics — Enter there splits the
    // prefix itself, it does not start a new item).
    if (caret <= lineStart + indent.length + quote.length) {
      return null;
    }

    // Empty item: the line holds nothing past the marker (and the caret
    // is at or past it) — Enter exits the list instead of continuing it.
    const itemText = line.slice(listMatch[0].length).trim();
    if (itemText === '' && caret >= markerEnd) {
      const kept = indent + quote;
      const newContent = content.slice(0, lineStart) + kept + content.slice(lineEnd);
      return { content: newContent, cursor: lineStart + kept.length };
    }

    let nextMarker = marker;
    const ordered = marker.match(ORDERED_RE);
    if (ordered) {
      nextMarker = `${parseInt(ordered[1]!, 10) + 1}${ordered[2]!}`;
    }
    const continuation = `\n${indent}${quote}${nextMarker} ${checkbox ? '[ ] ' : ''}`;
    let newContent =
      content.slice(0, selStart) + continuation + content.slice(selEnd);
    const cursor = selStart + continuation.length;
    if (ordered) {
      // Renumber the ordered items that FOLLOW the new one in the
      // same list (standard semantics): they continue from the new
      // item's number, whatever they said before. The run ends at the
      // first line that is not an ordered item with the same indent,
      // quote prefix and delimiter.
      const delim = ordered[2]!;
      let expected = parseInt(nextMarker, 10) + 1;
      let scan = cursor;
      for (;;) {
        const nl = newContent.indexOf('\n', scan);
        if (nl === -1) break;
        const nextStart = nl + 1;
        const nextEndIdx = newContent.indexOf('\n', nextStart);
        const nextEnd = nextEndIdx === -1 ? newContent.length : nextEndIdx;
        const nextLine = newContent.slice(nextStart, nextEnd);
        const m = nextLine.match(/^(\s*)((?:>\s?)*)(\d{1,9})([.)])(\s+)/);
        if (!m || m[1] !== indent || m[2] !== quote || m[4] !== delim) break;
        const numStart = nextStart + m[1]!.length + m[2]!.length;
        const numText = String(expected);
        newContent =
          newContent.slice(0, numStart) + numText + newContent.slice(numStart + m[3]!.length);
        expected += 1;
        scan = nextStart + (nextEnd - nextStart) + (numText.length - m[3]!.length);
      }
    }
    return { content: newContent, cursor };
  }

  const quoteMatch = line.match(QUOTE_RE);
  if (quoteMatch) {
    const indent = quoteMatch[1] ?? '';
    // Caret at or before the quote marker start: plain newline.
    if (caret <= lineStart + indent.length) {
      return null;
    }
    // Normalize the carried prefix to "> " per level.
    const levels = (quoteMatch[2]!.match(/>/g) ?? []).length;
    const quote = '> '.repeat(levels);
    // A quote line with no content at all: Enter leaves the quote.
    const restText = line.slice(quoteMatch[0].length).trim();
    if (restText === '' && caret >= lineStart + quoteMatch[0].length) {
      const newContent = content.slice(0, lineStart) + indent + content.slice(lineEnd);
      return { content: newContent, cursor: lineStart + indent.length };
    }
    const continuation = `\n${indent}${quote}`;
    const newContent =
      content.slice(0, selStart) + continuation + content.slice(selEnd);
    return { content: newContent, cursor: selStart + continuation.length };
  }

  return null;
}

export function backspaceMarkup(
  content: string,
  selStart: number
): ContinuationResult | null {
  const { lineStart } = lineBounds(content, selStart);
  const prefix = content.slice(lineStart, selStart);
  if (!prefix) return null;

  // Level 1: caret right after a task checkbox — remove the checkbox,
  // keep the list marker. The trailing whitespace after ']' is optional:
  // on a bare '- [ ]' line the caret sits at line end with nothing after
  // the bracket, and the level must still delete.
  const checkboxMatch = prefix.match(/^(\s*(?:>\s?)*(?:[-*+]|\d{1,9}[.)])\s+\[[ xX]\]\s*)$/);
  if (checkboxMatch) {
    const removed = (prefix.match(/\[[ xX]\]\s*$/) ?? [''])[0];
    const newContent = content.slice(0, selStart - removed.length) + content.slice(selStart);
    return { content: newContent, cursor: selStart - removed.length };
  }

  // Level 2: caret right after a list marker — remove marker + its
  // trailing space, keep indent and quote prefix.
  const markerMatch = prefix.match(/^(\s*(?:>\s?)*)((?:[-*+]|\d{1,9}[.)])\s+)$/);
  if (markerMatch) {
    const kept = markerMatch[1] ?? '';
    const newContent = content.slice(0, lineStart) + kept + content.slice(selStart);
    return { content: newContent, cursor: lineStart + kept.length };
  }

  // Level 3: caret right after quote prefix(es) — remove one level.
  const quoteMatch = prefix.match(/^(\s*)((?:>\s?)+)$/);
  if (quoteMatch) {
    const levels = (quoteMatch[2]!.match(/>/g) ?? []).length;
    const kept = (quoteMatch[1] ?? '') + '> '.repeat(levels - 1);
    const newContent = content.slice(0, lineStart) + kept + content.slice(selStart);
    return { content: newContent, cursor: lineStart + kept.length };
  }

  return null;
}
