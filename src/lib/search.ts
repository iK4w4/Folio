import { Note } from '../types/note';
import { getNoteDisplay } from './utils';

/**
 * Tokenized, diacritics-insensitive note search (Revamp3: BM25-shaped
 * ranking, quoted phrases, -exclusions, last-term prefix matching, and
 * one-edit typo tolerance).
 *
 * Matching: the query parses into terms, "quoted phrases", -excluded
 * terms, and -"excluded phrases". A note matches when EVERY term and
 * phrase appears in its title, folder, or body (AND semantics) and no
 * excluded term or phrase appears anywhere. The LAST plain term is
 * also present when it is a prefix of one of the note's folded words
 * (type-ahead: the user is still typing it) — a real presence path,
 * checked against the word set and scored below a literal hit. Typo
 * tolerance is disciplined: at most ONE term per note may be
 * satisfied by the one-edit typo retry (terms of 5+ chars against the
 * note's word set at edit distance ≤1); every other term must match
 * literally.
 *
 * Ranking is BM25-shaped: per term, title hits score ×10 with (1+ln)
 * saturation, body hits score (1+ln(count)) normalized by
 * sqrt(document length) with the title line excluded from the body,
 * and word-start occurrences score above mid-word ones. Recency
 * breaks ties.
 *
 * Diacritics: text and terms are compared in a folded form (NFKD,
 * combining marks stripped, lowercased), so "cafe" finds "café",
 * "file" finds the "ﬁ" ligature, and Arabic-script vowel marks don't
 * break matching. Highlighting works on the ORIGINAL text: findRanges
 * searches a folded copy built with an index map back to the original.
 *
 * Fold cache (C8): folding a whole corpus per keystroke is the hot
 * path, so folded notes are cached in a module Map keyed by
 * contentHash. An entry is only trusted when its stored content and
 * folder still equal the note's (a stale or degenerate hash can never
 * serve another note's fold). The map clears itself when it grows
 * past ~2× the searched note count. Hashless notes fall back to a
 * WeakMap keyed by the note object, under the same validation.
 */

/** Fold a string for comparison: NFKD, strip combining marks, lowercase. */
export function normalizeForSearch(s: string): string {
  return s.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase();
}

export interface ParsedQuery {
  /** Plain terms (folded, de-duplicated, in query order). */
  terms: string[];
  /** "Quoted phrases" (folded): matched as substrings, high weight. */
  phrases: string[];
  /** -excluded terms (folded): any hit drops the note. */
  excluded: string[];
  /** -"excluded phrases" (folded): any substring hit drops the note. */
  excludedPhrases: string[];
}

/**
 * Parse a raw query into terms, quoted phrases, and exclusions.
 * `"budget plan"` is one phrase; `-draft` excludes a term;
 * `-"draft plan"` excludes a whole phrase; anything else is a plain
 * term. A token that is exactly `-` is dropped (it is the start of an
 * exclusion the user hasn't finished typing, not a search term). An
 * unterminated quote degrades to plain terms.
 */
export function parseSearchQuery(query: string): ParsedQuery {
  const terms: string[] = [];
  const phrases: string[] = [];
  const excluded: string[] = [];
  const excludedPhrases: string[] = [];
  const push = (list: string[], value: string) => {
    if (value && !list.includes(value)) list.push(value);
  };
  // A plain token that opens with a quote never closed it (the
  // quoted alternatives above need the closing quote), so the quote
  // is punctuation the user is still typing, not part of the word:
  // strip one leading `"`. A token made only of quote characters
  // (`""`, a lone `"`) carries no word at all and degrades to
  // nothing — push() drops the empty string.
  const stripUnterminatedQuote = (token: string): string => {
    const body = token.startsWith('"') ? token.slice(1) : token;
    return /^"+$/.test(body) ? '' : body;
  };
  // The -"..." alternative must come first: at a `-` the plain-token
  // branch would otherwise swallow the dash and the quote separately.
  const re = /-"([^"]+)"|"([^"]+)"|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(query)) !== null) {
    if (m[1] !== undefined) {
      push(excludedPhrases, normalizeForSearch(m[1].trim()));
    } else if (m[2] !== undefined) {
      push(phrases, normalizeForSearch(m[2].trim()));
    } else if (m[3] !== undefined) {
      const raw = m[3];
      if (raw === '-') {
        // Dropped: a lone dash is an unfinished exclusion.
      } else if (raw.length > 1 && raw.startsWith('-')) {
        push(excluded, normalizeForSearch(stripUnterminatedQuote(raw.slice(1))));
      } else {
        push(terms, normalizeForSearch(stripUnterminatedQuote(raw)));
      }
    }
  }
  return { terms, phrases, excluded, excludedPhrases };
}

/**
 * The terms a caller should highlight for `query`: plain terms plus
 * phrases (a phrase highlights as one substring), never exclusions.
 * Kept signature-compatible with the original tokenizeQuery.
 */
export function tokenizeQuery(query: string): string[] {
  const { terms, phrases } = parseSearchQuery(query);
  return [...terms, ...phrases];
}

// ---------------------------------------------------------------------------
// Fold cache (C8)
// ---------------------------------------------------------------------------

interface FoldedNote {
  /** The exact content this fold was built from (cache validation). */
  content: string;
  /** The exact folder this fold was built from (cache validation). */
  folder: string;
  foldedTitle: string;
  foldedFolder: string;
  foldedContent: string;
  displayTitle: string;
  /** Folded content split into lines (same line count as the original). */
  foldedLines: string[];
  /** Folded body: the content with the title line removed. */
  bodyFolded: string;
  /** Unique folded words of the whole note (typo / prefix retries). */
  foldedWords: Set<string>;
}

const foldCache = new Map<string, FoldedNote>();

// Notes with no contentHash (web-fallback entries — the desktop
// backend always supplies one) used to bypass the cache entirely:
// keyed by '' they were never stored, so every search re-folded the
// full content — the exact per-keystroke cost C8 exists to remove.
// They fall back to a WeakMap keyed by the note OBJECT, with the
// same content+folder validation as the hash path (a mutated object
// can never be served a stale fold). WeakMap entries die with the
// object, so no size bound is needed.
const hashlessFoldCache = new WeakMap<Note, FoldedNote>();

/** Test introspection: how many folds are currently cached. */
export function searchFoldCacheSize(): number {
  return foldCache.size;
}

/** Test introspection: whether a hashless note's fold is cached. */
export function hasHashlessFold(note: Note): boolean {
  return hashlessFoldCache.has(note);
}

function buildFoldedNote(note: Note): FoldedNote {
  const content = note.content || '';
  const folder = note.folder || '';
  const displayTitle = getNoteDisplay(content).title;
  const foldedContent = normalizeForSearch(content);
  const foldedLines = foldedContent.split('\n');
  // The title line is the first non-empty line — the same line
  // getNoteDisplay takes the title from. It is excluded from the body
  // so a title word doesn't also count as a body hit.
  const originalLines = content.split('\n');
  const titleIdx = originalLines.findIndex((l) => l.trim().length > 0);
  const bodyFolded =
    titleIdx === -1
      ? foldedContent
      : foldedLines.filter((_, i) => i !== titleIdx).join('\n');
  const foldedWords = new Set<string>(
    foldedContent.split(/[^\p{L}\p{N}]+/u).filter(Boolean),
  );
  return {
    content,
    folder,
    foldedTitle: normalizeForSearch(displayTitle),
    foldedFolder: normalizeForSearch(folder),
    foldedContent,
    displayTitle,
    foldedLines,
    bodyFolded,
    foldedWords,
  };
}

function getFoldedNote(note: Note): FoldedNote {
  const key = note.contentHash || '';
  const cached = key ? foldCache.get(key) : hashlessFoldCache.get(note);
  if (cached && cached.content === (note.content || '') && cached.folder === (note.folder || '')) {
    return cached;
  }
  const built = buildFoldedNote(note);
  if (key) foldCache.set(key, built);
  else hashlessFoldCache.set(note, built);
  return built;
}

/**
 * The note's display title, read from the C8 fold cache instead of
 * re-deriving it from the full content on every call (the quick
 * switcher lists every note per keystroke). Same validation as the
 * search path: the cached fold is only served when its content and
 * folder still equal the note's.
 */
export function getFoldedDisplayTitle(note: Note): string {
  return getFoldedNote(note).displayTitle;
}

// ---------------------------------------------------------------------------
// Scoring helpers
// ---------------------------------------------------------------------------

function countOccurrences(haystack: string, needle: string, cap: number): number {
  if (!needle) return 0;
  let count = 0;
  let idx = haystack.indexOf(needle);
  while (idx !== -1 && count < cap) {
    count++;
    // Advance by ONE so overlapping matches count — the same step
    // countWordStartOccurrences takes, so the two counters agree on
    // needles that overlap themselves ("aa" in "aaa" is 2, not 1).
    idx = haystack.indexOf(needle, idx + 1);
  }
  return count;
}

const WORD_CHAR = /[\p{L}\p{N}]/u;

/** The code point immediately before UTF-16 index `idx` ('' at 0). */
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

/** Occurrences of `needle` that start at a word boundary. */
function countWordStartOccurrences(haystack: string, needle: string, cap: number): number {
  if (!needle) return 0;
  let count = 0;
  let idx = haystack.indexOf(needle);
  while (idx !== -1 && count < cap) {
    if (idx === 0 || !WORD_CHAR.test(prevCodePoint(haystack, idx))) count++;
    idx = haystack.indexOf(needle, idx + 1);
  }
  return count;
}

/** True when `a` and `b` are within one insertion/deletion/substitution. */
function editDistanceAtMostOne(a: string, b: string): boolean {
  if (a === b) return true;
  // Compare code POINTS, not UTF-16 units: one astral character that
  // differs in both surrogate halves is ONE substitution, not two.
  const ac = Array.from(a);
  const bc = Array.from(b);
  const la = ac.length;
  const lb = bc.length;
  if (Math.abs(la - lb) > 1) return false;
  if (la === lb) {
    let diffs = 0;
    for (let i = 0; i < la; i++) {
      if (ac[i] !== bc[i] && ++diffs > 1) return false;
    }
    return true;
  }
  // One insertion/deletion: walk the shorter against the longer with
  // at most one skipped character in the longer.
  const short = la < lb ? ac : bc;
  const long = la < lb ? bc : ac;
  let i = 0;
  let j = 0;
  let skipped = false;
  while (i < short.length && j < long.length) {
    if (short[i] === long[j]) {
      i++;
      j++;
    } else {
      if (skipped) return false;
      skipped = true;
      j++;
    }
  }
  return true;
}

/**
 * Rank `notes` against `query`. Notes missing any term/phrase, or
 * containing any excluded term, are dropped. With only exclusions in
 * the query, the surviving notes keep their input order.
 */
export function searchNotes(notes: Note[], query: string): Note[] {
  const { terms, phrases, excluded, excludedPhrases } = parseSearchQuery(query);
  if (terms.length === 0 && phrases.length === 0 && excluded.length === 0 && excludedPhrases.length === 0) return notes;

  const hasExcluded = (f: FoldedNote): boolean =>
    excluded.some(
      (t) =>
        f.foldedTitle.includes(t) || f.foldedFolder.includes(t) || f.foldedContent.includes(t),
    ) ||
    excludedPhrases.some(
      (p) =>
        f.foldedTitle.includes(p) || f.foldedFolder.includes(p) || f.foldedContent.includes(p),
    );

  // C8 bound: never let the fold cache grow past ~2× the corpus. It
  // must run on EVERY return path — the exclusion-only path below
  // folds the whole corpus too, and used to skip the check.
  const boundFoldCache = () => {
    if (foldCache.size > 2 * notes.length) foldCache.clear();
  };

  if (terms.length === 0 && phrases.length === 0) {
    const out = notes.filter((note) => !hasExcluded(getFoldedNote(note)));
    boundFoldCache();
    return out;
  }

  const scored: { note: Note; score: number; modified: number }[] = [];
  for (const note of notes) {
    const f = getFoldedNote(note);
    if (hasExcluded(f)) continue;
    let score = 0;
    let matches = true;

    for (const phrase of phrases) {
      if (f.foldedTitle.includes(phrase)) score += 30;
      else if (f.foldedContent.includes(phrase)) score += 15;
      else if (f.foldedFolder.includes(phrase)) score += 12;
      else {
        matches = false;
        break;
      }
    }
    if (!matches) continue;

    // Typo discipline (F1-4): at most ONE term of the query may be
    // satisfied by the typo retry for this note; the flag is spent by
    // the first term that needs it.
    let typoSpent = false;
    for (let ti = 0; ti < terms.length; ti++) {
      const term = terms[ti]!;
      const isLast = ti === terms.length - 1;
      const inTitle = countOccurrences(f.foldedTitle, term, 20);
      const inFolder = countOccurrences(f.foldedFolder, term, 5);
      const inBody = countOccurrences(f.bodyFolded, term, 20);
      let present = inTitle + inFolder + inBody > 0;
      // The last term is still being typed, so it has a second
      // presence path: it is present when it is a prefix of one of
      // the note's folded words, even where no counted surface
      // contains it as a substring (the word may live only in the raw
      // title line — inside a link URL, say — which the display title
      // and the body both leave out). Scored below a literal hit.
      let prefixOnly = false;
      if (!present && isLast) {
        for (const w of f.foldedWords) {
          if (w.startsWith(term)) {
            present = true;
            prefixOnly = true;
            break;
          }
        }
      }
      // Typo tolerance: a longer term with no hit retries against the
      // note's word set at edit distance ≤1 ("budgte" → "budget") —
      // but only while this note's one typo allowance is unspent.
      // Lengths are compared in code POINTS, like editDistanceAtMostOne
      // itself: a one-edit difference involving an astral character is
      // two UTF-16 units, and a .length pre-filter would reject it
      // before the distance check ever ran.
      let typo = false;
      if (!present && !typoSpent && Array.from(term).length >= 5) {
        const termCpLen = Array.from(term).length;
        for (const w of f.foldedWords) {
          if (Math.abs(Array.from(w).length - termCpLen) <= 1 && editDistanceAtMostOne(w, term)) {
            typo = true;
            present = true;
            typoSpent = true;
            break;
          }
        }
      }
      if (!present) {
        matches = false;
        break;
      }
      if (typo) {
        score += 2;
        continue;
      }
      if (prefixOnly) {
        score += 1;
        continue;
      }
      if (inTitle > 0) {
        score += 10 * (1 + Math.log(inTitle));
        if (f.foldedTitle.startsWith(term)) score += 15;
        score += Math.min(countWordStartOccurrences(f.foldedTitle, term, 3), 3);
      }
      if (inFolder > 0) score += 3 * (1 + Math.log(inFolder));
      if (inBody > 0) {
        // BM25-shaped: saturated frequency over sqrt(document length).
        score += (8 * (1 + Math.log(inBody))) / Math.sqrt(Math.max(1, f.foldedContent.length));
        // Word-start occurrences read as stronger evidence than the
        // same string buried mid-word.
        score += Math.min(countWordStartOccurrences(f.bodyFolded, term, 5), 5) * 0.5;
      }
    }
    if (!matches) continue;
    const t = Date.parse(note.modifiedAt);
    scored.push({ note, score, modified: Number.isFinite(t) ? t : 0 });
  }

  boundFoldCache();

  scored.sort(
    (a, b) =>
      b.score - a.score ||
      b.modified - a.modified ||
      a.note.fileName.localeCompare(b.note.fileName)
  );
  return scored.map((s) => s.note);
}

// ---------------------------------------------------------------------------
// Highlighting (operates on original text)
// ---------------------------------------------------------------------------

// Unicode's Cased property is the letters plus the letter numbers
// (Roman numerals like Ⅿ): the engine counts those as cased for the
// Final_Sigma context too, so the check must include them.
const CASED_LETTER = /[\p{L}\p{Nl}]/u;
// The Case_Ignorable set as the JS engine actually applies it in the
// Final_Sigma context, measured against the engine's own whole-string
// fold: all marks (\p{M} — stripped before lowercasing anyway, so
// ignorable by construction), format characters (\p{Cf}: ZWNJ, ZWJ,
// soft hyphen…), modifier letters (\p{Lm}) and modifier symbols
// (\p{Sk}), the apostrophes (' ' ' ʼ), and the MidLetter /
// MidNumLet punctuation the engine skips (. · · ․ ＇ ．).
// Deliberately NOT here: U+05F3, U+22C5 and U+30FB are MidLetter in
// the Unicode word-break tables, but the engine does NOT skip them
// for Final_Sigma (measured: "Α׳Σ" folds medial, "ΟΣ׳Α" folds
// final) — listing them would make this fold DISAGREE with the
// whole-string fold it exists to mirror. The fold-agreement corpus
// in the tests pins every one of these characters.
const CASE_IGNORABLE = /[\p{M}\p{Cf}\p{Lm}\p{Sk}'‘’ʼ.··․＇．]/u;

/**
 * Whether the capital sigma at `cps[i]` lowercases to the FINAL form
 * "ς" under the whole-string fold: the Unicode Final_Sigma rule — a
 * cased letter before it and no cased letter after it, skipping
 * case-ignorable characters (see CASE_IGNORABLE) on both sides.
 * This is the ONE place JS lowercasing is context-sensitive:
 * every other character folds the same alone as in a string (NFKD
 * decomposition is per code point, and the mark reordering it can do
 * across neighbours is invisible here because marks are stripped).
 */
function isFinalSigma(cps: string[], i: number): boolean {
  let before = false;
  for (let j = i - 1; j >= 0; j--) {
    const c = cps[j]!;
    if (CASE_IGNORABLE.test(c)) continue;
    before = CASED_LETTER.test(c);
    break;
  }
  if (!before) return false;
  for (let j = i + 1; j < cps.length; j++) {
    const c = cps[j]!;
    if (CASE_IGNORABLE.test(c)) continue;
    return !CASED_LETTER.test(c);
  }
  return true;
}

/**
 * Build the folded form of `text` plus a map from every folded-string
 * index to the UTF-16 index of the original code point it came from.
 *
 * The folded string is the WHOLE-string fold — the exact output
 * `searchNotes` matches against — built in ONE pass: each code point
 * is folded on its own (NFKD, marks stripped, lowercased) and the
 * pieces are concatenated, with a correction for the single
 * context-sensitive case in JS lowercasing, Greek sigma (see
 * isFinalSigma): a word-final "Σ" folds to "ς", not "σ", so "ΟΣ"
 * folds to "ος" here exactly as the whole-string fold does. The map
 * stays in original UTF-16 indices (a precomposed "é" folds to "e",
 * a decomposed "e + ́" folds to "e" too — the mark contributes
 * length 0). Exported for the fold-agreement tests.
 */
export function foldWithMap(text: string): { folded: string; map: number[]; origLens: number[] } {
  const cps: string[] = [];
  const starts: number[] = [];
  let origIndex = 0;
  for (const ch of text) {
    cps.push(ch);
    starts.push(origIndex);
    origIndex += ch.length;
  }
  const parts: string[] = [];
  const map: number[] = [];
  const origLens: number[] = [];
  for (let i = 0; i < cps.length; i++) {
    const ch = cps[i]!;
    // normalizeForSearch('Σ') is 'σ'; the whole-string fold makes it
    // 'ς' in final position — substitute before measuring the piece.
    const piece = ch === 'Σ' && isFinalSigma(cps, i) ? 'ς' : normalizeForSearch(ch);
    parts.push(piece);
    for (let k = 0; k < piece.length; k++) {
      map.push(starts[i]!);
      origLens.push(ch.length);
    }
  }
  return { folded: parts.join(''), map, origLens };
}

// The highlight path re-folds the same strings repeatedly (every card
// folds its title + preview on each render), so folds are memoized by
// text. The memo is bounded by TOTAL CHARACTERS (~2M across entries),
// not by entry count — 32 entries of a huge note each would otherwise
// pin tens of MB — and a single text over 200k chars is never
// memoized at all. Content-keyed: a changed text simply misses. This
// is the highlight ranges' share of the C8 cache.
const foldMapMemo = new Map<string, ReturnType<typeof foldWithMap>>();
const FOLD_MAP_MEMO_MAX_CHARS = 2_000_000;
const FOLD_MAP_MEMO_SKIP_CHARS = 200_000;
let foldMapMemoChars = 0;

function foldWithMapMemoized(text: string): ReturnType<typeof foldWithMap> {
  const hit = foldMapMemo.get(text);
  if (hit) return hit;
  const built = foldWithMap(text);
  if (text.length <= FOLD_MAP_MEMO_SKIP_CHARS) {
    if (foldMapMemoChars + text.length > FOLD_MAP_MEMO_MAX_CHARS) {
      foldMapMemo.clear();
      foldMapMemoChars = 0;
    }
    foldMapMemo.set(text, built);
    foldMapMemoChars += text.length;
  }
  return built;
}

/** The most matches findRanges collects before reporting truncation. */
export const FIND_RANGES_CAP = 5000;

export interface FindRangesResult {
  /** [start, end) ranges into the ORIGINAL text, sorted and merged. */
  ranges: [number, number][];
  /** True when collection stopped at FIND_RANGES_CAP with more to find. */
  truncated: boolean;
}

/**
 * Extend a match end (a UTF-16 index into `text`) past the code
 * points that follow it and fold to nothing — combining marks, above
 * all. A decomposed "café" is "cafe" + U+0301: the mark belongs to
 * the matched "e", so a range that stops before it makes Replace
 * orphan the mark onto the replacement text ("tea\u0301" renders as
 * "teá"). Only zero-fold code points are absorbed; the next base
 * character always stops the extension.
 */
function extendPastZeroFold(text: string, end: number): number {
  let i = end;
  while (i < text.length) {
    const cp = text.codePointAt(i)!;
    const ch = String.fromCodePoint(cp);
    if (normalizeForSearch(ch) !== '') break;
    i += ch.length;
  }
  return i;
}

/**
 * Find the [start, end) ranges (UTF-16 indices into the ORIGINAL text)
 * where any of `terms` matches, case- and diacritic-insensitively.
 * A range extends past any combining marks that follow its last
 * character (they are part of that character — see extendPastZeroFold).
 * Ranges are sorted and overlapping/adjacent ranges are merged.
 * Collection stops at FIND_RANGES_CAP matches (the Editor's find bar
 * shows a "5000+" counter from `truncated` instead of building an
 * unbounded range list on a huge note). `terms` may be raw query
 * words — they are folded here.
 */
export function findRanges(text: string, terms: string[]): FindRangesResult {
  const foldedTerms = Array.from(
    new Set(terms.map((t) => normalizeForSearch(t)).filter(Boolean))
  );
  if (!text || foldedTerms.length === 0) return { ranges: [], truncated: false };
  const { folded, map, origLens } = foldWithMapMemoized(text);
  const raw: [number, number][] = [];
  let truncated = false;
  // Collect one past the cap: reaching it proves more matches exist.
  outer: for (const term of foldedTerms) {
    let idx = folded.indexOf(term);
    while (idx !== -1) {
      const endFolded = idx + term.length;
      const start = map[idx];
      const lastOrig = map[endFolded - 1];
      if (start !== undefined && lastOrig !== undefined) {
        raw.push([
          start,
          extendPastZeroFold(text, lastOrig + (origLens[endFolded - 1] ?? 1)),
        ]);
        if (raw.length > FIND_RANGES_CAP) {
          truncated = true;
          raw.length = FIND_RANGES_CAP;
          break outer;
        }
      }
      idx = folded.indexOf(term, idx + 1);
    }
  }
  raw.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: [number, number][] = [];
  for (const r of raw) {
    const last = merged[merged.length - 1];
    if (last && r[0] <= last[1]) {
      if (r[1] > last[1]) last[1] = r[1];
    } else {
      merged.push([r[0], r[1]]);
    }
  }
  return { ranges: merged, truncated };
}

/**
 * The best matching line of `content` for `terms`: the line with the
 * most DISTINCT terms, ties broken by total hits — the title line is
 * skipped (the card already shows it as the title). The line is
 * windowed to ~140 characters around the first match (with … markers
 * when cut). Returns '' when no body line matches (the terms may live
 * only in the title or folder) so the caller falls back to the plain
 * preview. Pass the note's contentHash as `cacheKey` to reuse the C8
 * fold cache instead of re-folding.
 */
export function getMatchSnippet(content: string, terms: string[], cacheKey?: string): string {
  if (!content || terms.length === 0) return '';
  const foldedTerms = Array.from(
    new Set(terms.map((t) => normalizeForSearch(t)).filter(Boolean)),
  );
  if (foldedTerms.length === 0) return '';

  const lines = content.split('\n');
  const titleIdx = lines.findIndex((l) => l.trim().length > 0);
  const cached = cacheKey ? foldCache.get(cacheKey) : undefined;
  const foldedLines =
    cached && cached.content === content ? cached.foldedLines : null;

  let bestIdx = -1;
  let bestDistinct = 0;
  let bestHits = 0;
  // The title line is only the fallback: a body match makes a better
  // snippet (the card already shows the title), but a single-line
  // note's only match lives on its title line.
  let titleDistinct = 0;
  for (let i = 0; i < lines.length; i++) {
    const foldedLine = foldedLines ? (foldedLines[i] ?? '') : normalizeForSearch(lines[i]!);
    let distinct = 0;
    let hits = 0;
    for (const term of foldedTerms) {
      const c = countOccurrences(foldedLine, term, 20);
      if (c > 0) {
        distinct++;
        hits += c;
      }
    }
    if (i === titleIdx) {
      titleDistinct = distinct;
      continue;
    }
    if (distinct > bestDistinct || (distinct === bestDistinct && hits > bestHits)) {
      bestIdx = i;
      bestDistinct = distinct;
      bestHits = hits;
    }
  }
  if (bestIdx === -1 || bestDistinct === 0) {
    // Fall back to the title line only when it is the note's ONLY
    // non-empty line — a one-line note has no body to quote. When a
    // body exists but doesn't match, repeating the title under the
    // card's own title adds nothing, so the snippet stays empty.
    const onlyLine = lines.every((l, i) => i === titleIdx || l.trim().length === 0);
    if (titleIdx >= 0 && titleDistinct > 0 && onlyLine) {
      bestIdx = titleIdx;
    } else {
      return '';
    }
  }

  const line = lines[bestIdx]!;
  if (line.length <= 140) return line;
  const ranges = findRanges(line, terms).ranges;
  const first = ranges[0];
  if (!first) return line.slice(0, 140);
  let start = Math.max(0, first[0] - 60);
  let end = Math.min(line.length, start + 140);
  if (end - start < 140) start = Math.max(0, end - 140);
  const slice = line.slice(start, end);
  return `${start > 0 ? '…' : ''}${slice}${end < line.length ? '…' : ''}`;
}
