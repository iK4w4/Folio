export interface Note {
  /** Bare file name, e.g. "2026-11-10_15-30-00_meeting-notes_a1b2.md". */
  fileName: string;
  /** Empty string for the Notes/ root, otherwise the subfolder name. */
  folder: string;
  content: string;
  /** ISO string. */
  createdAt: string;
  /** ISO string. */
  modifiedAt: string;
  /**
   * ISO string, set by the backend for trash entries (get_trash) — when
   * the note was moved to Trash. May be empty or absent for live notes
   * and for trash entries that pre-date the field.
   */
  trashedAt?: string;
  /** Owned by the Rust backend (pins.json); the web preview mirrors it. */
  pinned: boolean;
  /** Size of the file on disk, in bytes. */
  sizeBytes: number;
  /**
   * Hex hash of the on-disk content (computed by the backend; the web
   * fallback computes its own). Used as the save conflict token: a save
   * passes the hash it based its edits on, and the backend refuses with
   * kind "conflict" when the file changed underneath.
   */
  contentHash: string;
  /**
   * null when the note read fine; otherwise a short machine string
   * ("unreadable", "too_large", "duplicate_name", or an OS message).
   * A note with a loadError renders read-only — its on-disk bytes were
   * never fabricated into an "empty" note.
   */
  loadError: string | null;
  /** false when the file name fails the backend's safe-name rules or is a duplicate bare name. */
  nameValid: boolean;
  /** true when the file was not clean UTF-8 (UTF-16 / legacy encoding); saving rewrites it as UTF-8. */
  needsTranscode: boolean;
}

/** One parked draft from the backend's Drafts/ store (crash recovery). */
export interface DraftEntry {
  fileName: string;
  folder: string;
  content: string;
  /** ISO string. */
  savedAt: string;
  /** contentHash the draft's edits were based on. */
  baseHash: string;
  /**
   * Hash of the draft's OWN content, computed by the backend when the
   * draft was parked (Revamp3 C3). The guarded clear_draft compares it
   * against the hash of the content that just landed; absent on drafts
   * parked before the field existed and in the web fallback.
   */
  contentHash?: string;
}

/**
 * Composite identity of a note: folder + file name. Bare file names are
 * NOT unique — the same name can exist in two folders — so selection,
 * list keys, and per-note editor state are all keyed by this.
 */
export function noteKey(note: { folder: string; fileName: string }): string {
  return `${note.folder ?? ''}\n${note.fileName}`;
}

/** Split a composite note key back into its folder and file name. */
export function parseNoteKey(key: string): { folder: string; fileName: string } {
  const idx = key.indexOf('\n');
  if (idx === -1) return { folder: '', fileName: key };
  return { folder: key.slice(0, idx), fileName: key.slice(idx + 1) };
}

/** One previous-version snapshot of a note (History/ store). */
export interface RevisionEntry {
  id: string;
  /** ISO string. */
  createdAt: string;
  sizeBytes: number;
}

/** Result of the backend's data-directory health probe. */
export interface DataHealth {
  ok: boolean;
  appDir: string;
  problems: string[];
}

export interface Folder {
  name: string;
  count: number;
}

export type SortMode = 'newest' | 'oldest' | 'az' | 'created';

/** Folio palette ids — mirrors PALETTES in src/lib/themes.ts. */
export type PaletteId =
  | 'forest' | 'ember' | 'sage' | 'lagoon' | 'ultraviolet' | 'indigo'
  | 'graphite' | 'violet' | 'bronze' | 'teal' | 'mist' | 'lavender'
  | 'royal' | 'tangerine' | 'amethyst' | 'rose';

/** Editor font family (Settings ▸ Editor font).
 *  'system' = the app font (Segoe UI stack), 'serif' = Georgia,
 *  'mono' = Cascadia Mono. The app ships no web fonts. */
export type EditorFontFamily = 'system' | 'serif' | 'mono';

export interface AppSettings {
  theme: 'dark' | 'light';
  /** Folio palette id (see src/lib/themes.ts). */
  palette: PaletteId;
  /** 90 to 150. */
  zoom: number;
  editorFontFamily: EditorFontFamily;
  /** Bolds the app's own labels, buttons, lists and menus — never the note text. */
  uiBold: boolean;
  spellCheck: boolean;
  lineNumbers: boolean;
  /** Glass intensity, 0–100 (Settings ▸ Glassiness). */
  glassiness: number;
  /** Editor text size in px (12–26, Settings ▸ Editor font size). */
  editorFontSize: number;
  /** Editor view mode; Ctrl+E cycles it and the segmented control sets it. */
  viewMode: 'edit' | 'split' | 'preview';
  /** Settings schema version (migration chain lives in the backend). */
  version: number;
}

export interface ContextMenuState {
  isOpen: boolean;
  x: number;
  y: number;
  type: 'note' | 'folder' | 'trash-note';
  targetFileName?: string;
  targetFolder?: string;
}
