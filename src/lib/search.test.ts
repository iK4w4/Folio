import { describe, it, expect } from 'vitest';
import {
  tokenizeQuery,
  parseSearchQuery,
  normalizeForSearch,
  searchNotes,
  searchFoldCacheSize,
  hasHashlessFold,
  getFoldedDisplayTitle,
  findRanges,
  foldWithMap,
  FIND_RANGES_CAP,
  getMatchSnippet,
} from './search';
import { Note } from '../types/note';

function note(partial: Partial<Note>): Note {
  return {
    fileName: 'n.md',
    folder: '',
    content: '',
    createdAt: '2026-01-01T00:00:00Z',
    modifiedAt: '2026-01-01T00:00:00Z',
    pinned: false,
    sizeBytes: 0,
    contentHash: '',
    loadError: null,
    nameValid: true,
    needsTranscode: false,
    ...partial,
  };
}

describe('normalizeForSearch / tokenizeQuery', () => {
  it('folds diacritics and case', () => {
    expect(normalizeForSearch('Café Über')).toBe('cafe uber');
  });

  it('splits, folds and dedupes terms', () => {
    expect(tokenizeQuery('  Budget  MEETING budget ')).toEqual(['budget', 'meeting']);
    expect(tokenizeQuery('   ')).toEqual([]);
  });
});

describe('searchNotes', () => {
  it('matches terms in any order (AND semantics, not phrase)', () => {
    const notes = [note({ fileName: 'a.md', content: 'meeting notes about the budget' })];
    expect(searchNotes(notes, 'budget meeting')).toHaveLength(1);
    expect(searchNotes(notes, 'budget missing')).toHaveLength(0);
  });

  it('ranks a title hit above a body-only hit', () => {
    const titleHit = note({ fileName: 't.md', content: 'Budget plan\nbody', modifiedAt: '2026-01-01T00:00:00Z' });
    const bodyHit = note({ fileName: 'b.md', content: 'Some note\nbudget budget budget', modifiedAt: '2026-06-01T00:00:00Z' });
    const result = searchNotes([bodyHit, titleHit], 'budget');
    expect(result.map((n) => n.fileName)).toEqual(['t.md', 'b.md']);
  });

  it('finds accented text from an unaccented query', () => {
    const notes = [note({ fileName: 'c.md', content: 'Le café du matin' })];
    expect(searchNotes(notes, 'cafe')).toHaveLength(1);
  });
});

describe('findRanges', () => {
  it('returns ranges in original-text indices', () => {
    expect(findRanges('Hello world, hello', ['hello'])).toEqual({
      ranges: [
        [0, 5],
        [13, 18],
      ],
      truncated: false,
    });
  });

  it('matches through diacritics, covering the original characters', () => {
    const ranges = findRanges('Café au lait', ['cafe']).ranges;
    expect(ranges).toEqual([[0, 4]]);
    expect('Café au lait'.slice(ranges[0]![0], ranges[0]![1])).toBe('Café');
  });

  it('extends a match over trailing combining marks (decomposed café)', () => {
    // "café" written decomposed is cafe + U+0301: the mark belongs
    // to the matched "e". A range stopping at 4 would make Replace
    // orphan the mark onto the replacement ("tea\u0301" = "teá").
    const text = 'cafe\u0301x';
    const ranges = findRanges(text, ['cafe']).ranges;
    expect(ranges).toEqual([[0, 5]]);
    expect(text.slice(ranges[0]![0], ranges[0]![1])).toBe('cafe\u0301');
    // Multiple trailing marks are all absorbed; the next base
    // character never is.
    expect(findRanges('e\u0301\u0302y', ['e']).ranges).toEqual([[0, 3]]);
  });

  it('merges overlapping ranges from different terms', () => {
    expect(findRanges('notebook', ['note', 'notebook']).ranges).toEqual([[0, 8]]);
  });

  it('returns nothing for empty inputs', () => {
    expect(findRanges('', ['x'])).toEqual({ ranges: [], truncated: false });
    expect(findRanges('abc', [])).toEqual({ ranges: [], truncated: false });
    expect(findRanges('abc', ['z'])).toEqual({ ranges: [], truncated: false });
  });

  it('matches Greek final sigma the way searchNotes folds it', () => {
    // Whole-string lowercasing folds a word-final Σ to ς ("ΟΣ" → "ος");
    // folding per code point would give σ and the highlight would
    // vanish for a match searchNotes did find.
    const text = 'το ΟΣ και ο ΛΟΓΟΣ';
    expect(searchNotes([note({ content: text })], 'ος')).toHaveLength(1);
    const ranges = findRanges(text, ['ος']).ranges;
    expect(ranges.length).toBeGreaterThan(0);
    expect(text.slice(ranges[0]![0], ranges[0]![1])).toBe('ΟΣ');
    expect(findRanges('ΟΣ', ['ος']).ranges).toEqual([[0, 2]]);
  });

  it('caps collection at FIND_RANGES_CAP and reports truncation', () => {
    const text = 'a '.repeat(FIND_RANGES_CAP + 1000);
    const result = findRanges(text, ['a']);
    expect(result.truncated).toBe(true);
    expect(result.ranges).toHaveLength(FIND_RANGES_CAP);
    // Under the cap nothing is truncated.
    expect(findRanges('a a a', ['a'])).toEqual({
      ranges: [
        [0, 1],
        [2, 3],
        [4, 5],
      ],
      truncated: false,
    });
  });
});

describe('foldWithMap agrees with the whole-string fold', () => {
  // The single-pass fold must produce EXACTLY normalizeForSearch's
  // output, or highlights would disagree with search matches.
  const corpus = [
    'ΟΣ',
    'ΛΟΓΟΣ',
    'ΣΣ',
    'ΟΣΑ',
    'ΣΑΣ',
    'ΜΑΣ ΤΟ ΟΣ',
    'ΟΔΟΣ ΣΤΗΝ ΑΘΗΝΑ',
    'AbΣZΣ',
    'aΣ',
    'Σa',
    '1Σ1',
    'Σ Σ',
    "l'ΟΣ",
    'ΟΣ.',
    '(ΟΣ)',
    'Καφές και Σάββατο',
    'Café Über',
    'ﬁle',
    'élan',
    'İstanbul',
    'Straße',
    'ﬀect',
    'ＡＢＣ１２３',
    'ᏸᎠ',
    'ǈubljana',
    'plain ascii text',
    'ΕΛΛΗΝΙΚΆ',
    // Roman numerals are Cased (Nl) for the engine's Final_Sigma
    // context: ⅯΣ folds final, ⅯΣΑ folds medial.
    'ⅯΣ',
    'ⅯΣΑ',
    // Case-ignorable characters around Σ (E-3): format chars, the
    // MidLetter/MidNumLet punctuation the engine skips, and modifier
    // letters/symbols are transparent to the Final_Sigma context —
    // the fold must agree with the whole-string fold on every one.
    'Α\u200CΣ', // ZWNJ before Σ
    'ΟΣ\u200CΑ', // ZWNJ after Σ
    'Α\u200DΣ', // ZWJ before Σ
    'ΟΣ\u200DΑ', // ZWJ after Σ
    'Α·Σ', // ano teleia (U+0387) before Σ
    'ΟΣ·Α', // ano teleia after Σ
    'Α·Σ', // middle dot (U+00B7) before Σ
    'ΟΣ·Α', // middle dot after Σ
    'Α＇Σ', // fullwidth apostrophe (U+FF07) before Σ
    'ΟΣ＇Α', // fullwidth apostrophe after Σ
    'ΟΣ.Α', // full stop after Σ (the engine skips it: medial σ)
    'Α\u00ADΣ', // soft hyphen (Cf) before Σ
    'Α\u02B0Σ', // modifier letter (Lm) before Σ
    'Α\u02C2Σ', // modifier symbol (Sk) before Σ
    // NOT case-ignorable in the engine's Final_Sigma context,
    // despite their MidLetter word-break class — the fold must
    // agree on these too (medial before, final after).
    'Α׳Σ', // geresh (U+05F3)
    'ΟΣ׳Α',
    'Α⋅Σ', // dot operator (U+22C5)
    'ΟΣ⋅Α',
    'Α・Σ', // katakana middle dot (U+30FB)
    'ΟΣ・Α',
  ];
  it('matches normalizeForSearch on a tricky corpus', () => {
    for (const s of corpus) {
      expect(foldWithMap(s).folded, s).toBe(normalizeForSearch(s));
    }
  });

  it('matches normalizeForSearch on generated sigma-heavy strings', () => {
    const alphabet = ['Σ', 'Ο', 'Α', 'σ', 'ς', ' ', 'é', 'e', '́', 'ﬁ', 'ß', 'İ', 'ﬀ', '1', "'", 'Ά', '\u200C', '·', '.', '׳'];
    // Deterministic LCG so the corpus is stable between runs.
    let seed = 0x2f6e2b1;
    const next = () => {
      seed = (seed * 1103515245 + 12345) & 0x7fffffff;
      return seed;
    };
    for (let n = 0; n < 300; n++) {
      const len = 1 + (next() % 14);
      let s = '';
      for (let i = 0; i < len; i++) s += alphabet[next() % alphabet.length];
      expect(foldWithMap(s).folded, s).toBe(normalizeForSearch(s));
    }
  });
});

describe('parseSearchQuery', () => {
  it('splits terms, quoted phrases and exclusions', () => {
    const parsed = parseSearchQuery('budget "Q4 plan" -draft Meeting');
    expect(parsed.terms).toEqual(['budget', 'meeting']);
    expect(parsed.phrases).toEqual(['q4 plan']);
    expect(parsed.excluded).toEqual(['draft']);
    expect(parsed.excludedPhrases).toEqual([]);
  });

  it('parses -"..." as an excluded phrase, not a term plus a phrase', () => {
    const parsed = parseSearchQuery('budget -"draft plan"');
    expect(parsed.terms).toEqual(['budget']);
    expect(parsed.phrases).toEqual([]);
    expect(parsed.excluded).toEqual([]);
    expect(parsed.excludedPhrases).toEqual(['draft plan']);
  });

  it('drops a token that is exactly a dash', () => {
    const parsed = parseSearchQuery('budget - meeting');
    expect(parsed.terms).toEqual(['budget', 'meeting']);
    expect(parsed.excluded).toEqual([]);
  });

  it('an unterminated quote degrades to plain terms', () => {
    // No closing quote: the `"` is punctuation still being typed,
    // not part of the word — the query means two plain terms.
    const parsed = parseSearchQuery('"budget plan');
    expect(parsed.terms).toEqual(['budget', 'plan']);
    expect(parsed.phrases).toEqual([]);
    // Same for an unterminated exclusion: -"draft excludes "draft".
    const excl = parseSearchQuery('-"draft plan');
    expect(excl.excluded).toEqual(['draft']);
    expect(excl.terms).toEqual(['plan']);
    // And the degraded terms actually match (AND semantics).
    const notes = [note({ fileName: 'a.md', content: 'Title\nthe budget plan for Q4' })];
    expect(searchNotes(notes, '"budget plan')).toHaveLength(1);
  });

  it('drops tokens made only of quote characters', () => {
    const parsed = parseSearchQuery('budget ""');
    expect(parsed.terms).toEqual(['budget']);
    expect(parsed.phrases).toEqual([]);
    expect(parseSearchQuery('"').terms).toEqual([]);
    expect(parseSearchQuery('""').terms).toEqual([]);
  });

  it('tokenizeQuery returns highlight terms (terms + phrases, no exclusions)', () => {
    expect(tokenizeQuery('budget "q4 plan" -draft')).toEqual(['budget', 'q4 plan']);
  });
});

describe('searchNotes — phrases, exclusions, typo, prefix', () => {
  it('a quoted phrase must appear as one substring', () => {
    const adjacent = note({ fileName: 'a.md', content: 'Title\nthe budget plan for Q4' });
    const scattered = note({ fileName: 'b.md', content: 'Title\nbudget items and the plan' });
    const result = searchNotes([adjacent, scattered], '"budget plan"');
    expect(result.map((n) => n.fileName)).toEqual(['a.md']);
  });

  it('an excluded term drops the note even when the terms match', () => {
    const draft = note({ fileName: 'd.md', content: 'Budget draft numbers' });
    const final = note({ fileName: 'f.md', content: 'Budget final numbers' });
    const result = searchNotes([draft, final], 'budget -draft');
    expect(result.map((n) => n.fileName)).toEqual(['f.md']);
  });

  it('an excluded phrase drops notes containing the whole phrase only', () => {
    const together = note({ fileName: 't.md', content: 'Title\nthe draft plan for Q4' });
    const scattered = note({ fileName: 's.md', content: 'Title\ndraft items and the plan' });
    const result = searchNotes([together, scattered], 'q4 -"draft plan"');
    expect(result.map((n) => n.fileName)).toEqual([]);
    const result2 = searchNotes([together, scattered], 'draft -"draft plan"');
    expect(result2.map((n) => n.fileName)).toEqual(['s.md']);
  });

  it('typo tolerance covers at most ONE term per note', () => {
    const notes = [note({ fileName: 'a.md', content: 'Title\nthe budget meeting notes' })];
    // One typo'd term + one literal term: matches.
    expect(searchNotes(notes, 'budgey meeting')).toHaveLength(1);
    expect(searchNotes(notes, 'budget meetimg')).toHaveLength(1);
    // Two typo'd terms: the second has no literal hit and the one
    // typo allowance is already spent — no match.
    expect(searchNotes(notes, 'budgey meetimg')).toHaveLength(0);
  });

  it('the last term is present as a word prefix where no surface has it as a substring', () => {
    // The word "budget" lives only inside the title line's link URL:
    // the display title ("click here") and the body (title line
    // excluded) never contain it, but the note's word set does.
    const linked = note({
      fileName: 'l.md',
      content: '[click here](https://budget.example.com)\nsome body text',
    });
    expect(searchNotes([linked], 'budge')).toHaveLength(1);
    expect(searchNotes([linked], 'budget')).toHaveLength(1);
    // A prefix-only hit scores below a literal title hit.
    const literal = note({ fileName: 't.md', content: 'Budget title\nsome body text' });
    const result = searchNotes([linked, literal], 'budge');
    expect(result.map((n) => n.fileName)).toEqual(['t.md', 'l.md']);
  });

  it('an exclusion-only query filters without reordering', () => {
    const a = note({ fileName: 'a.md', content: 'alpha draft' });
    const b = note({ fileName: 'b.md', content: 'beta final' });
    const c = note({ fileName: 'c.md', content: 'gamma final' });
    const result = searchNotes([a, b, c], '-draft');
    expect(result.map((n) => n.fileName)).toEqual(['b.md', 'c.md']);
  });

  it('tolerates a one-edit typo in a longer term', () => {
    const notes = [note({ fileName: 'a.md', content: 'Title\nthe budget for Q4' })];
    expect(searchNotes(notes, 'budgey')).toHaveLength(1); // one substitution
    expect(searchNotes(notes, 'budet')).toHaveLength(1); // one deletion
    expect(searchNotes(notes, 'zudgte')).toHaveLength(0); // three edits away
    expect(searchNotes(notes, 'budge')).toHaveLength(1); // substring hit, not typo
    expect(searchNotes([note({ content: 'Title\nan apple a day' })], 'aqqle')).toHaveLength(0);
  });

  it('typo tolerance measures lengths in code points, not UTF-16 units', () => {
    // One inserted ASTRAL character is one edit but two UTF-16
    // units: a .length pre-filter would reject the pair (5 vs 7)
    // before the code-point distance check ever ran.
    const notes = [note({ fileName: 'a.md', content: 'Title\nthe abcde word' })];
    expect(searchNotes(notes, 'ab\u{10400}cde')).toHaveLength(1);
  });

  it('the last term scores word-start hits above mid-word hits', () => {
    const wordStart = note({ fileName: 'w.md', content: 'Notes\nbudget review' });
    const midWord = note({ fileName: 'm.md', content: 'Notes\nprebudgeted totals' });
    const result = searchNotes([midWord, wordStart], 'bud');
    expect(result.map((n) => n.fileName)).toEqual(['w.md', 'm.md']);
  });

  it('matches the ﬁ ligature from a plain "fi" query (NFKD fold)', () => {
    expect(normalizeForSearch('ﬁle')).toBe('file');
    const notes = [note({ fileName: 'l.md', content: 'Title\nthe ﬁle is here' })];
    expect(searchNotes(notes, 'file')).toHaveLength(1);
  });

  it('a title hit still beats body spam after the BM25 rescoring', () => {
    const titleHit = note({ fileName: 't.md', content: 'Budget plan\nbody', modifiedAt: '2026-01-01T00:00:00Z' });
    const bodyHit = note({ fileName: 'b.md', content: 'Some note\nbudget budget budget budget budget', modifiedAt: '2026-06-01T00:00:00Z' });
    const result = searchNotes([bodyHit, titleHit], 'budget');
    expect(result.map((n) => n.fileName)).toEqual(['t.md', 'b.md']);
  });

  it('the same body frequency ranks higher in a shorter note (length norm)', () => {
    const short = note({ fileName: 's.md', content: 'Title\nbudget' });
    const long = note({
      fileName: 'l.md',
      content: 'Title\nbudget ' + 'filler words to make this note much longer than the other one '.repeat(6),
    });
    const result = searchNotes([long, short], 'budget');
    expect(result.map((n) => n.fileName)).toEqual(['s.md', 'l.md']);
  });
});

describe('fold cache (C8)', () => {
  it('caches folds by contentHash and validates folder + content', () => {
    const inWork = note({ fileName: 'a.md', content: 'Shared body', folder: 'Work', contentHash: 'hash-a' });
    const inPlay = note({ fileName: 'b.md', content: 'Shared body', folder: 'Play', contentHash: 'hash-b' });
    expect(searchNotes([inWork, inPlay], 'work').map((n) => n.fileName)).toEqual(['a.md']);
    expect(searchNotes([inWork, inPlay], 'play').map((n) => n.fileName)).toEqual(['b.md']);
    // Same hash, changed content: the stale fold must not be served.
    const changed = note({ fileName: 'a.md', content: 'Entirely different', folder: 'Work', contentHash: 'hash-a' });
    expect(searchNotes([changed], 'shared')).toHaveLength(0);
    expect(searchNotes([changed], 'different')).toHaveLength(1);
  });

  it('clears itself when it outgrows ~2x the searched corpus', () => {
    const many = Array.from({ length: 6 }, (_, i) =>
      note({ fileName: `n${i}.md`, content: `unique body ${i}`, contentHash: `cache-${i}` }),
    );
    searchNotes(many, 'unique');
    expect(searchFoldCacheSize()).toBeGreaterThan(2);
    searchNotes([many[0]!], 'unique');
    expect(searchFoldCacheSize()).toBeLessThanOrEqual(1);
  });

  it('caches hashless notes in the WeakMap fallback, with validation', () => {
    const hashless = note({ fileName: 'h.md', content: 'hashless body', contentHash: '' });
    expect(hasHashlessFold(hashless)).toBe(false);
    expect(searchNotes([hashless], 'hashless')).toHaveLength(1);
    expect(hasHashlessFold(hashless)).toBe(true);
    // Same object, mutated content: the cached fold must NOT be
    // served — validation compares content + folder, like the
    // hash path.
    hashless.content = 'entirely changed';
    expect(searchNotes([hashless], 'hashless')).toHaveLength(0);
    expect(searchNotes([hashless], 'changed')).toHaveLength(1);
    // The quick switcher's title read goes through the same cache.
    expect(getFoldedDisplayTitle(hashless)).toBe('entirely changed');
  });
});

describe('getMatchSnippet', () => {
  it('returns the first matching line', () => {
    const content = 'title line\nsecond line with budget inside\nthird';
    expect(getMatchSnippet(content, ['budget'])).toBe('second line with budget inside');
  });

  it('prefers the line with the most distinct terms and skips the title line', () => {
    const content = 'budget title\nbudget only here\nbudget and meeting together\nlast';
    expect(getMatchSnippet(content, ['budget', 'meeting'])).toBe('budget and meeting together');
    // A term that lives only in the title yields no snippet.
    expect(getMatchSnippet('budget title\nnothing relevant', ['budget'])).toBe('');
  });

  it('windows long lines around the match', () => {
    const line = 'x'.repeat(120) + ' needle ' + 'y'.repeat(120);
    const snippet = getMatchSnippet(line, ['needle']);
    expect(snippet.length).toBeLessThanOrEqual(142);
    expect(snippet).toContain('needle');
    expect(snippet.startsWith('…')).toBe(true);
  });

  it('returns empty when nothing matches', () => {
    expect(getMatchSnippet('nothing here', ['absent'])).toBe('');
  });
});
