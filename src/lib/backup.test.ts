import { describe, expect, it } from 'vitest';
import { generateBackupText, parseBackupText } from './utils';
import type { Note } from '../types/note';

function note(fileName: string, content: string, folder = ''): Note {
  return {
    fileName,
    folder,
    content,
    createdAt: '2026-11-16T09:30:00.000Z',
    modifiedAt: '2026-11-16T10:12:00.000Z',
    pinned: false,
    sizeBytes: content.length,
    contentHash: 'x',
    loadError: null,
    nameValid: true,
    needsTranscode: false,
  };
}

describe('backup framing (LINES:)', () => {
  it('round-trips plain notes byte for byte', () => {
    const notes = [note('a.md', '# A\n\nhello'), note('b.md', 'plain', 'Work')];
    const parsed = parseBackupText(generateBackupText(notes));
    expect(parsed).toHaveLength(2);
    expect(parsed[0]).toMatchObject({ fileName: 'a.md', folder: '', content: '# A\n\nhello' });
    expect(parsed[1]).toMatchObject({ fileName: 'b.md', folder: 'Work', content: 'plain' });
  });

  it('a fake divider triplet inside a body stays body text', () => {
    const divider = '='.repeat(80);
    const body = `before\n\n${divider}\nFILE: phantom.md | FOLDER: Root | CREATED: x | MODIFIED: y\n${divider}\n\nafter`;
    const parsed = parseBackupText(generateBackupText([note('real.md', body)]));
    expect(parsed).toHaveLength(1);
    expect(parsed[0]!.fileName).toBe('real.md');
    expect(parsed[0]!.content).toBe(body);
  });

  it('preserves leading and trailing blank lines of a note', () => {
    const parsed = parseBackupText(generateBackupText([note('blank.md', '\n\ntext\n\n')]));
    expect(parsed).toHaveLength(1);
    expect(parsed[0]!.content).toBe('\n\ntext\n\n');
  });

  it('appends the FNV-1a integrity trailer over the entries section', () => {
    const notes = [note('a.md', '# A\n\nhello'), note('b.md', 'plain', 'Work')];
    const text = generateBackupText(notes);
    const m = text.match(/# Entries-FNV1a: ([0-9a-f]{16})\n$/);
    expect(m).not.toBeNull();
    // Independently recompute FNV-1a 64 over the entries section (the
    // bytes after the header's blank line, up to the trailer line) —
    // the same span the Rust restore verifies.
    const sectionStart = text.indexOf('\n\n') + 2;
    const section = text.slice(sectionStart, text.length - m![0].length);
    const bytes = new TextEncoder().encode(section);
    let hash = 0xcbf29ce484222325n;
    for (const b of bytes) {
      hash ^= BigInt(b);
      hash = (hash * 0x100000001b3n) & 0xffffffffffffffffn;
    }
    expect(m![1]).toBe(hash.toString(16).padStart(16, '0'));
  });

  it('excludes load-error notes from the file and the count', () => {
    const broken: Note = { ...note('broken.md', ''), loadError: 'unreadable' };
    const text = generateBackupText([note('a.md', 'hello'), broken]);
    expect(text).toContain('# Total Notes: 1');
    expect(text).not.toContain('broken.md');
    expect(parseBackupText(text)).toHaveLength(1);
  });

  it('treats a lowercase "root" folder label as the root, like the backend', () => {
    const divider = '='.repeat(80);
    const backup =
      `# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n` +
      `${divider}\nFILE: old.md | FOLDER: root | CREATED: 2026-01-01T00:00:00.000Z | MODIFIED: 2026-01-01T00:00:00.000Z\nLINES: 3\n${divider}\n\nbody\n\n`;
    const parsed = parseBackupText(backup);
    expect(parsed).toHaveLength(1);
    expect(parsed[0]).toMatchObject({ fileName: 'old.md', folder: '', content: 'body' });
  });

  it('still parses legacy backups without LINES:', () => {
    const divider = '='.repeat(80);
    const legacy =
      `# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n` +
      `${divider}\nFILE: old.md | FOLDER: Root | CREATED: 2026-01-01T00:00:00.000Z | MODIFIED: 2026-01-01T00:00:00.000Z\n${divider}\n\nlegacy body\n\n`;
    const parsed = parseBackupText(legacy);
    expect(parsed).toHaveLength(1);
    expect(parsed[0]).toMatchObject({ fileName: 'old.md', content: 'legacy body' });
  });

  it('strips a lone trailing newline like the desktop parser does', () => {
    // The Rust strip removes trailing newlines one at a time (up to
    // two); a single-regex strip needs the full pair, so a legacy
    // body ending in one lone newline kept it in a web restore while
    // the desktop restore stripped it. The strip is a loop now.
    const divider = '='.repeat(80);
    const legacy =
      `# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: 1\n\n` +
      `${divider}\nFILE: old.md | FOLDER: Root | CREATED: 2026-01-01T00:00:00.000Z | MODIFIED: 2026-01-01T00:00:00.000Z\n${divider}\n\nlegacy body\n`;
    const parsed = parseBackupText(legacy);
    expect(parsed).toHaveLength(1);
    expect(parsed[0]).toMatchObject({ fileName: 'old.md', content: 'legacy body' });
  });
});
