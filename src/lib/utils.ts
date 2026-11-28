import { Note } from '../types/note';

/**
 * Generate a unique, safe file name for a note.
 * Supports Persian, Arabic, Cyrillic, CJK, and Latin text.
 * Adds a timestamp and a random hex suffix to guarantee uniqueness.
 *
 * The rules mirror the Rust generator (generate_safe_file_name):
 * forbidden Windows path characters and control characters become spaces,
 * dots become word separators, and the result is truncated to 36 characters.
 */
export function generateNoteFileName(content: string): string {
  const now = new Date();
  const pad = (n: number) => n.toString().padStart(2, '0');
  const datePrefix = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}_${pad(now.getHours())}-${pad(now.getMinutes())}-${pad(now.getSeconds())}`;

  // Extract first non-empty line
  const firstLine = content.split('\n').map((l) => l.trim()).find((l) => l.length > 0) || '';

  // Keep Unicode letters/numbers and spaces; forbidden Windows characters
  // and control characters become a SPACE so the words stay separate.
  // Code points are sliced, so no surrogate pair is split mid-way.
  const cleaned = firstLine
    .replace(/[<>:"/\\|?*\x00-\x1F\x7F-\x9F\uFEFF]/g, ' ')
    .replace(/\./g, ' ')
    .trim();
  const words = cleaned.split(/\s+/).filter((w) => w.length > 0);
  const clean = Array.from(words.join('-')).slice(0, 36).join('');

  // Random hex from 4 bytes (32 bits). `>>> 0` keeps the result unsigned —
  // a byte >= 128 would otherwise produce a negative hex string.
  const bytes = new Uint8Array(4);
  crypto.getRandomValues(bytes);
  const value =
    (((bytes[0] ?? 0) << 24) |
      ((bytes[1] ?? 0) << 16) |
      ((bytes[2] ?? 0) << 8) |
      (bytes[3] ?? 0)) >>>
    0;
  const hex = value.toString(16).padStart(8, '0');

  if (!clean || clean === '-') {
    return `${datePrefix}_note_${hex}.md`;
  }

  return `${datePrefix}_${clean}_${hex}.md`;
}

/**
 * Strip inline Markdown down to its visible text, for display contexts
 * (note-list title/preview, A-Z sort): emphasis, strikethrough, code
 * spans, links and images read as the words they render. Hashtags are NOT
 * touched — a `#tag` is content, not a marker, and extractNoteTags reads
 * it from the raw text.
 */
function stripInlineMarkdown(text: string): string {
  return text
    // Images first (they contain a link-shaped tail): ![alt](url) -> alt.
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    // Links: [text](url) -> text.
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    // Paired markers only, so a lone marker in ordinary text survives.
    .replace(/~~(.+?)~~/g, '$1')
    .replace(/(\*\*)(.+?)\1/g, '$2')
    .replace(/__(.+?)__/g, '$1')
    .replace(/`{1,3}([^`]+?)`{1,3}/g, '$1')
    // Single-star / single-underscore emphasis: the inner text must not
    // start or end with a space (a flanking space means it is not
    // emphasis — "2 * 3" stays), and underscores must not sit inside a
    // word, or snake_case identifiers get mangled.
    .replace(/\*(\S(?:[^*]*\S)?)\*/g, '$1')
    .replace(/(?<![\p{L}\p{N}_])_(\S(?:[^_]*\S)?)_(?![\p{L}\p{N}_])/gu, '$1');
}

/**
 * Strip line-leading markers that are structure, not content: heading
 * hashes, list bullets/numbers, quote markers, a lone code fence. The
 * heading rule requires the space after the hashes, so a `#tag` first
 * line keeps its hash.
 */
function stripLineMarkers(line: string): string {
  return line
    .replace(/^#{1,6}\s+/, '')
    .replace(/^(>\s*|[-*+]\s+|\d+[.)]\s+)/, '')
    .replace(/^```.*$/, '');
}

/**
 * Extract a note's display title and preview text.
 */
export function getNoteDisplay(content: string): { title: string; preview: string; isUntitled: boolean } {
  if (!content || !content.trim()) {
    return { title: 'Empty note', preview: 'No additional text', isUntitled: true };
  }

  const lines = content.split('\n');
  const firstNonEmptyIndex = lines.findIndex((l) => l.trim().length > 0);

  if (firstNonEmptyIndex === -1) {
    return { title: 'Empty note', preview: 'No additional text', isUntitled: true };
  }

  const rawTitle = (lines[firstNonEmptyIndex] ?? '').trim();
  // Show the visible text, not the raw Markdown: "**There**" reads as
  // "There" in the list. Falls back to the raw line when stripping would
  // leave nothing (a line that was only markers).
  const title = stripInlineMarkdown(stripLineMarkers(rawTitle)).trim() || rawTitle;

  const remaining = lines
    .slice(firstNonEmptyIndex + 1)
    .map((l) => stripInlineMarkdown(stripLineMarkers(l.trim())).trim())
    .filter(Boolean);
  // Slice by code point so an emoji on the boundary is never split into
  // a lone surrogate.
  const preview =
    remaining.length > 0
      ? Array.from(remaining.join(' ')).slice(0, 120).join('')
      : 'No additional text';

  return { title, preview, isUntitled: false };
}

/**
 * Extract hashtags (#tag) from content. Supports Unicode, Persian, and
 * Arabic letters.
 */
export function extractNoteTags(content: string): string[] {
  if (!content) return [];
  // Use the capture group, not the whole match: the match includes the
  // separator before the '#', so the group is what holds the bare tag
  // ('("#hello")' gives 'hello', not '("#hello').
  const matches = content.matchAll(/(?:^|[\s\u200B\u200D"'(>\[]+)#([\p{L}\p{N}_-]+)/gu);
  const unique = new Set<string>();
  for (const m of matches) {
    const cleanTag = m[1] ?? '';
    // Require at least one letter so "#123" doesn't count as a tag.
    if (cleanTag.length > 0 && cleanTag.length < 30 && /\p{L}/u.test(cleanTag)) {
      unique.add(cleanTag);
    }
  }
  return Array.from(unique).slice(0, 5);
}

/**
 * Live stats for the editor: words, characters, reading time.
 */
export function calculateTextStats(text: string) {
  if (!text || !text.trim()) {
    return { words: 0, characters: 0, readingTimeMinutes: 0 };
  }

  // Count words across languages including CJK and Persian/Arabic.
  const words = (text.trim().match(/[\p{L}\p{N}]+/gu) || []).length;
  const characters = Array.from(text).length;
  const readingTimeMinutes = words === 0 ? 0 : Math.ceil(words / 200);

  return { words, characters, readingTimeMinutes };
}

/**
 * Format a date for display in note cards and headers.
 */
export function formatNoteDate(isoString: string): string {
  try {
    const d = new Date(isoString);
    if (isNaN(d.getTime())) return 'Recently';

    const now = new Date();
    const diffMs = now.getTime() - d.getTime();
    // Future dates (clock skew) count as "Just now".
    const diffMins = Math.floor(Math.max(0, diffMs) / 60000);
    const diffHours = Math.floor(diffMins / 60);
    const diffDays = Math.floor(diffHours / 24);

    if (diffMins < 1) return 'Just now';
    if (diffMins < 60) return `${diffMins}m ago`;
    if (diffHours < 24) return `${diffHours}h ago`;
    if (diffDays === 1) return 'Yesterday';
    if (diffDays < 7) return `${diffDays}d ago`;

    return d.toLocaleDateString(undefined, {
      month: 'short',
      day: 'numeric',
      year: d.getFullYear() !== now.getFullYear() ? 'numeric' : undefined
    });
  } catch {
    return 'Recently';
  }
}

/**
 * FNV-1a (64-bit) over the UTF-8 bytes of `text`, as 16 lowercase hex
 * chars — the exact mirror of the Rust writer's fnv1a_hex (same offset
 * basis, same prime), so a hash computed here verifies there.
 */
function fnv1aHex(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let hash = 0xcbf29ce484222325n;
  for (const b of bytes) {
    hash ^= BigInt(b);
    hash = (hash * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return hash.toString(16).padStart(16, '0');
}

/**
 * Build the 'All Notes.txt' atomic backup content.
 *
 * Framing matches the Rust writer:
 * "divider\n<header>\nLINES: n\ndivider\n\n{content}\n\n" with no separator
 * between entries, so a backup written by one side and restored by the
 * other keeps its exact byte count. The LINES count frames the body
 * section (the blank line after the divider, the content, the trailing
 * blank line): the parser reads exactly that many lines and never scans
 * inside the body, so a divider + FILE: + divider triplet in a note's own
 * text cannot split it into phantom entries on restore.
 *
 * The integrity trailer is included, exactly as the Rust writer appends
 * it: a final `# Entries-FNV1a: <hex>` line holding FNV-1a 64 over the
 * exact bytes of the entries section, so a backup written here passes
 * the restore-side integrity check there. Notes that failed to load
 * (loadError) are excluded from the file and from the `# Total Notes`
 * count, like the Rust writer's writable set. (The `# Exported At`
 * timestamp's format differs cosmetically from the Rust writer's;
 * nothing parses it.)
 */
export function generateBackupText(notes: Note[]): string {
  const writable = notes.filter((note) => !note.loadError);
  const divider = '='.repeat(80);
  const header = `# FOLIO BACKUP - ATOMIC ALL NOTES\n# Total Notes: ${writable.length}\n# Exported At: ${new Date().toISOString()}\n# Format: Plain Markdown with dividers\n\n`;

  const entries = writable
    .map((note) => {
      const section = `\n${note.content}\n\n`;
      const bodyLines = (section.match(/\n/g) ?? []).length;
      return `${divider}\nFILE: ${note.fileName} | FOLDER: ${note.folder || 'Root'} | CREATED: ${note.createdAt} | MODIFIED: ${note.modifiedAt}\nLINES: ${bodyLines}\n${divider}\n${section}`;
    })
    .join('');

  return `${header}${entries}# Entries-FNV1a: ${fnv1aHex(entries)}\n`;
}

/**
 * Parse 'All Notes.txt' for the restore functionality.
 *
 * Mirrors the Rust parser. Current backups frame each entry as
 * `divider + FILE: header + LINES: n + divider` and the body is the n
 * lines that follow — read by count, never scanned, so a triplet inside
 * a note's own text stays body text. Backups written before the LINES
 * framing fall back to the triplet scan: only a complete
 * `divider + FILE: header + divider` triplet starts a new entry.
 */
export function parseBackupText(backupText: string): Partial<Note>[] {
  if (!backupText || !backupText.trim()) return [];

  // Split into lines with byte offsets, mirroring the Rust single pass.
  const rawLines: { text: string; start: number; end: number }[] = [];
  let pos = 0;
  while (pos < backupText.length) {
    const nl = backupText.indexOf('\n', pos);
    const end = nl === -1 ? backupText.length : nl + 1;
    rawLines.push({ text: backupText.slice(pos, end).replace(/\r?\n$/, ''), start: pos, end });
    pos = end;
  }
  const isDivider = (t: string) => t.length >= 40 && /^=+$/.test(t);
  const isHeader = (t: string) => t.trimStart().slice(0, 5).toLowerCase() === 'file:';
  const linesCount = (t: string): number | null => {
    const m = t.trimStart().match(/^LINES:\s*(\d+)\s*$/);
    return m ? Number(m[1]) : null;
  };

  const entries: { headerLine: string; bodyStart: number; bodyEnd: number }[] = [];
  let pendingLegacy = -1;
  let i = 0;
  while (i < rawLines.length) {
    const line = rawLines[i]!;
    const header = rawLines[i + 1];
    if (isDivider(line.text) && header && isHeader(header.text)) {
      const count = rawLines[i + 2] ? linesCount(rawLines[i + 2]!.text) : null;
      const closing = rawLines[i + 3];
      if (count !== null && closing && isDivider(closing.text)) {
        if (pendingLegacy >= 0) {
          entries[pendingLegacy]!.bodyEnd = line.start;
          pendingLegacy = -1;
        }
        const bodyStart = closing.end;
        let bodyEnd: number;
        if (count === 0) bodyEnd = bodyStart;
        else if (i + 4 + count <= rawLines.length) bodyEnd = rawLines[i + 4 + count - 1]!.end;
        else bodyEnd = backupText.length; // truncated backup: take the rest
        entries.push({ headerLine: header.text.trim(), bodyStart, bodyEnd });
        i = i + 4 + count;
        continue;
      }
      const legacyClosing = rawLines[i + 2];
      if (legacyClosing && isDivider(legacyClosing.text)) {
        if (pendingLegacy >= 0) {
          entries[pendingLegacy]!.bodyEnd = line.start;
          pendingLegacy = -1;
        }
        entries.push({ headerLine: header.text.trim(), bodyStart: legacyClosing.end, bodyEnd: backupText.length });
        pendingLegacy = entries.length - 1;
        i += 3;
        continue;
      }
    }
    i += 1;
  }

  const parsedNotes: Partial<Note>[] = [];
  const seen = new Set<string>();

  for (const entry of entries) {
    const { headerLine, bodyStart, bodyEnd } = entry;

    // Header line: FILE: ... | FOLDER: ... | CREATED: ... | MODIFIED: ...
    // Each value runs up to the next '|' (folders may contain spaces).
    const fields = new Map<string, string>();
    for (const part of headerLine.split('|')) {
      const m = part.match(/^\s*(FILE|FOLDER|CREATED|MODIFIED)\s*:\s*(.*)$/i);
      if (m) fields.set(String(m[1]).toUpperCase(), String(m[2]).trim());
    }
    const fileMatch = fields.get('FILE');
    const folderRaw = fields.get('FOLDER') ?? 'Root';
    const createdRaw = fields.get('CREATED');
    const modifiedRaw = fields.get('MODIFIED');
    if (!fileMatch) continue;

    const fileName = fileMatch.trim();
    // The Rust restore compares the Root label case-insensitively
    // (eq_ignore_ascii_case), so a hand-written "FOLDER: root" lands
    // in the root here too, not in a folder literally named "root".
    const folder = folderRaw.toLowerCase() === 'root' ? '' : folderRaw;
    const createdAt = createdRaw && createdRaw.trim() ? createdRaw.trim() : new Date().toISOString();
    const modifiedAt = modifiedRaw && modifiedRaw.trim() ? modifiedRaw.trim() : new Date().toISOString();

    // Strip EXACTLY the writer's framing, mirroring the Rust
    // strip_backup_framing: ONE leading newline, then the trailing
    // newlines removed ONE AT A TIME (up to two). The note's own
    // leading/trailing blank lines survive, because the framing is
    // removed by count and not by trimming. The old single regex
    // needed the full trailing pair, so a body ending in one lone
    // newline kept it here while the desktop restore stripped it —
    // the two restores disagreed on such a body.
    let content = backupText.slice(bodyStart, bodyEnd);
    if (content.startsWith('\r\n')) content = content.slice(2);
    else if (content.startsWith('\n')) content = content.slice(1);
    for (let k = 0; k < 2; k++) {
      if (content.endsWith('\r\n')) content = content.slice(0, -2);
      else if (content.endsWith('\n')) content = content.slice(0, -1);
      else break;
    }

    // Case-insensitive: the filesystem is case-insensitive on Windows, so
    // "NOTE.MD" and "note.md" are the same note.
    const key = fileName.toLowerCase();
    if (isValidBareMdName(fileName) && !seen.has(key)) {
      seen.add(key);
      parsedNotes.push({
        fileName,
        folder,
        content,
        createdAt,
        modifiedAt
      });
    }
  }

  return parsedNotes;
}

/**
 * Validate a bare "*.md" file name.
 *
 * Mirrors the backend's is_safe_bare_md_name: one path component, no
 * separators, no NTFS ADS colon, no control characters, no trailing dot or
 * space, no reserved Windows device name, and at most 200 UTF-8 bytes.
 *
 * A ".." *inside* the name is allowed — the name is used as a single path
 * component (Notes/<name>), so it cannot traverse anywhere.
 */
export function isValidBareMdName(name: string): boolean {
  if (!name || !name.toLowerCase().endsWith('.md')) return false;
  // The backend measures the name in UTF-8 BYTES (Rust's str::len), so the
  // two sides must measure it the same way.
  if (new TextEncoder().encode(name).length > 200) return false;
  if (name.includes('/') || name.includes('\\') || name.includes(':')) {
    return false;
  }
  // The C0 AND C1 control ranges, exactly like the backend's is_control().
  if (/[<>"|?*]/.test(name) || /[\x00-\x1F\x7F-\x9F]/.test(name)) return false;
  const stem = name.slice(0, -3);
  if (!stem || stem.startsWith('.') || stem.endsWith('.') || stem.endsWith(' ')) return false;
  if (stem === '..') return false;
  const reserved = ['CON','PRN','AUX','NUL','COM1','COM2','COM3','COM4','COM5','COM6','COM7','COM8','COM9','LPT1','LPT2','LPT3','LPT4','LPT5','LPT6','LPT7','LPT8','LPT9','COM¹','COM²','COM³','LPT¹','LPT²','LPT³'];
  // Windows reserves these with or without an extension — "CON.foo.md"
  // is reserved just like "CON.md".
  if (reserved.includes(stem.split('.')[0]?.toUpperCase() ?? '')) return false;
  return true;
}

// --- Clipboard helper ------------------------------------------------------

/**
 * Copy text to the clipboard. Prefers the async Clipboard API; on any
 * failure (permissions, insecure context, Tauri webview quirks) falls back
 * to the classic hidden-textarea + execCommand('copy') path.
 * Returns true on success, false when both paths fail.
 */
export async function safeClipboardCopy(text: string): Promise<boolean> {
  if (typeof text !== 'string') return false;
  try {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
    throw new Error('clipboard unavailable');
  } catch {
    // Fall through to the legacy path below.
  }

  try {
    if (typeof document === 'undefined') return false;
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.top = '0';
    ta.style.left = '0';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    ta.setSelectionRange(0, text.length);
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    return ok;
  } catch {
    return false;
  }
}
