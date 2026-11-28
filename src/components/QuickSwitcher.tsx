import React, { useEffect, useMemo, useRef, useState } from 'react';
import { FileText, Search } from 'lucide-react';
import type { Note } from '../types/note';
import { normalizeForSearch, getFoldedDisplayTitle } from '../lib/search';
import { useModalFocus } from '../hooks/useModalFocus';

interface QuickSwitcherProps {
  isOpen: boolean;
  notes: Note[];
  onClose: () => void;
  onOpenNote: (note: Note) => void;
}

const MAX_RESULTS = 50;

/** The code point immediately before UTF-16 index `idx` ('' at 0).
 *  Mirrors search.ts's prevCodePoint. */
function prevCodePoint(haystack: string, idx: number): string {
  if (idx <= 0) return '';
  const lo = haystack.charCodeAt(idx - 1);
  // A low surrogate means the previous code point is astral: step
  // back over the whole surrogate pair, or the boundary test would
  // see a lone surrogate (never a word char) and report a mid-word
  // hit as a word-start hit.
  if (lo >= 0xdc00 && lo <= 0xdfff && idx >= 2) {
    const hi = haystack.charCodeAt(idx - 2);
    if (hi >= 0xd800 && hi <= 0xdbff) return haystack.slice(idx - 2, idx);
  }
  return haystack[idx - 1] ?? '';
}

/**
 * Subsequence fuzzy score: every query char must appear in order.
 * Earlier matches and consecutive runs score higher; a match that
 * lands on a word start or a camelCase boundary scores higher still.
 * Returns -1 when the query is not a subsequence of the title.
 */
function fuzzyScore(title: string, query: string): number {
  let score = 0;
  let ti = 0;
  let prevMatched = false;
  for (let qi = 0; qi < query.length; qi++) {
    const ch = query[qi]!;
    let found = -1;
    for (let i = ti; i < title.length; i++) {
      if (title[i] === ch) {
        found = i;
        break;
      }
    }
    if (found === -1) return -1;
    score += found === ti && prevMatched ? 5 : 1;
    score -= found - ti > 0 ? Math.min(found - ti, 8) * 0.25 : 0;
    // Word-start / camelCase bonus: a term that starts at a boundary
    // ("fb" hitting "FooBar", "mee" hitting "team meeting") is a much
    // stronger signal than the same letters buried mid-word. Both
    // neighbours are read as full code points: a single UTF-16 unit
    // would hand the tests a lone surrogate for an astral letter,
    // which is never a word char — so a match right after an astral
    // letter collected the word-start bonus mid-word.
    if (found === 0) {
      score += 3;
    } else {
      const prev = prevCodePoint(title, found);
      const cp = title.codePointAt(found);
      const cur = cp === undefined ? '' : String.fromCodePoint(cp);
      const boundary =
        !/[\p{L}\p{N}]/u.test(prev) || (/\p{Ll}/u.test(prev) && /\p{Lu}/u.test(cur));
      if (boundary) score += 3;
    }
    prevMatched = true;
    ti = found + 1;
  }
  // Shorter titles with the same match shape win.
  score -= title.length * 0.05;
  return score;
}

interface SwitcherEntry {
  note: Note;
  title: string;
}

/**
 * Ctrl+O quick switcher: jump to any note by title + folder. The
 * query splits into terms matched OUT OF ORDER (each term must fuzzy-
 * match the title or appear in the folder name). Empty query lists
 * notes most-recently-modified first.
 *
 * Combobox behavior (APG): focus STAYS in the input; the options are
 * non-focusable rows the input points at with aria-activedescendant.
 * Arrow keys move the active option, Enter opens it, Esc closes (via
 * useModalFocus), and a backdrop click dismisses like other modals.
 */
export const QuickSwitcher: React.FC<QuickSwitcherProps> = ({ isOpen, notes, onClose, onOpenNote }) => {
  const dialogRef = useModalFocus(isOpen, onClose);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);

  // Fresh state on every open; the search input takes focus (the modal
  // focus hook focuses the first focusable, which is this input — the
  // option rows are deliberately non-focusable).
  useEffect(() => {
    if (isOpen) {
      setQuery('');
      setActiveIndex(0);
    }
  }, [isOpen]);

  const { results, total } = useMemo((): { results: SwitcherEntry[]; total: number } => {
    if (!isOpen) return { results: [], total: 0 };
    const terms = normalizeForSearch(query.trim()).split(/\s+/).filter(Boolean);
    // Titles come from the search fold cache (keyed by contentHash,
    // validated against content + folder): re-deriving every title
    // from the full content on every keystroke was the per-keystroke
    // full-corpus cost the cache exists to kill.
    const withTitles: SwitcherEntry[] = notes.map((note) => ({
      note,
      title: getFoldedDisplayTitle(note),
    }));
    if (terms.length === 0) {
      const sorted = [...withTitles].sort(
        (a, b) => (Date.parse(b.note.modifiedAt) || 0) - (Date.parse(a.note.modifiedAt) || 0),
      );
      return { results: sorted.slice(0, MAX_RESULTS), total: sorted.length };
    }
    const scored: { entry: SwitcherEntry; score: number }[] = [];
    for (const entry of withTitles) {
      const foldedTitle = normalizeForSearch(entry.title);
      const foldedFolder = normalizeForSearch(entry.note.folder || '');
      let score = 0;
      let matched = true;
      for (const term of terms) {
        const titleScore = fuzzyScore(foldedTitle, term);
        if (titleScore >= 0) {
          score += titleScore;
        } else if (foldedFolder.includes(term)) {
          // Folder-only term: matches, with a flat modest score.
          score += 2;
        } else {
          matched = false;
          break;
        }
      }
      if (matched) scored.push({ entry, score });
    }
    scored.sort(
      (a, b) =>
        b.score - a.score ||
        (Date.parse(b.entry.note.modifiedAt) || 0) - (Date.parse(a.entry.note.modifiedAt) || 0),
    );
    return {
      results: scored.slice(0, MAX_RESULTS).map((s) => s.entry),
      total: scored.length,
    };
  }, [isOpen, notes, query]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  // A watcher refresh can shrink the result list under an open
  // switcher: clamp the active index so Enter and
  // aria-activedescendant never point past the end.
  useEffect(() => {
    setActiveIndex((i) => Math.min(i, Math.max(0, results.length - 1)));
  }, [results.length]);

  useEffect(() => {
    const el = listRef.current?.querySelector<HTMLElement>(`[data-qs-index="${activeIndex}"]`);
    el?.scrollIntoView({ block: 'nearest' });
  }, [activeIndex]);

  if (!isOpen) return null;

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActiveIndex((i) => (results.length === 0 ? 0 : (i + 1) % results.length));
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActiveIndex((i) => (results.length === 0 ? 0 : (i - 1 + results.length) % results.length));
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const entry = results[activeIndex];
      if (entry) onOpenNote(entry.note);
    }
  };

  const activeEntry = results[activeIndex];

  return (
    <div
      className="fixed inset-0 z-[99999] flex items-start justify-center p-4 pt-[12vh] bg-black/50 animate-fade-in select-none"
      onClick={(e) => {
        // Backdrop click dismisses, like the other modals.
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label="Quick switcher"
        className="glass-strong w-full max-w-lg rounded-2xl animate-modal-in flex flex-col overflow-hidden"
        onKeyDown={handleKeyDown}
      >
        <div className="flex items-center gap-3 px-4 py-3 border-b border-white/10">
          <Search className="w-5 h-5 theme-accent shrink-0" />
          <input
            ref={inputRef}
            type="text"
            role="combobox"
            aria-expanded={true}
            aria-controls="quick-switcher-listbox"
            aria-activedescendant={activeEntry ? `qs-option-${activeIndex}` : undefined}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Jump to a note…"
            aria-label="Search note titles"
            className="flex-1 bg-transparent outline-none text-base placeholder:text-[var(--text-muted)]"
          />
        </div>
        <div
          ref={listRef}
          id="quick-switcher-listbox"
          role="listbox"
          aria-label="Notes"
          className="max-h-[50vh] overflow-y-auto p-2"
        >
          {results.length === 0 ? (
            <p className="px-3 py-6 text-center text-sm text-[var(--text-muted)]">No notes match.</p>
          ) : (
            results.map((entry, i) => (
              <div
                key={`${entry.note.folder}/${entry.note.fileName}`}
                id={`qs-option-${i}`}
                role="option"
                aria-selected={i === activeIndex}
                data-qs-index={i}
                tabIndex={-1}
                onMouseEnter={() => setActiveIndex(i)}
                onClick={() => onOpenNote(entry.note)}
                className={`w-full flex items-center gap-3 px-3 py-2 rounded-xl text-left transition-colors cursor-pointer ${
                  i === activeIndex ? 'bg-[var(--accent)]/20' : ''
                }`}
              >
                <FileText className="w-4 h-4 shrink-0 text-[var(--text-muted)]" />
                <span className="flex-1 truncate">{entry.title}</span>
                {entry.note.folder && (
                  <span className="shrink-0 text-xs text-[var(--text-muted)]">{entry.note.folder}</span>
                )}
              </div>
            ))
          )}
          {total > results.length && (
            <p className="px-3 py-2 text-center text-xs text-[var(--text-muted)]">
              …and {total - results.length} more
            </p>
          )}
        </div>
      </div>
    </div>
  );
};
