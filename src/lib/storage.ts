import { Note, AppSettings, Folder, DraftEntry, RevisionEntry, DataHealth } from '../types/note';
import { generateNoteFileName, generateBackupText, parseBackupText, isValidBareMdName } from './utils';
import { PALETTES } from './themes';

// ---------------------------------------------------------------------------
// Typed Tauri bridge.
//
// Every invoke goes through `invokeTauri`. Args are sent camelCase only —
// Tauri maps them to the backend's snake_case parameters. The backend
// rejects with a typed `{ kind, message }` error; `invokeTauri`
// normalizes every rejection into a `FolioError` so callers can branch
// on `errorKind(err)` instead of matching message text.
// ---------------------------------------------------------------------------

export const isTauri = (): boolean => {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
};

/** The typed error shape the backend returns and this module throws. */
export interface FolioErrorShape {
  kind: string;
  message: string;
}

export class FolioError extends Error implements FolioErrorShape {
  kind: string;
  constructor(kind: string, message: string) {
    super(message);
    this.name = 'FolioError';
    this.kind = kind;
  }
}

/** Extract the typed kind from anything thrown by this module. */
export function errorKind(err: unknown): string {
  if (err && typeof err === 'object' && 'kind' in err) {
    const k = (err as { kind: unknown }).kind;
    if (typeof k === 'string' && k) return k;
  }
  return 'internal';
}

function toFolioError(err: unknown): FolioError {
  if (err instanceof FolioError) return err;
  if (err && typeof err === 'object') {
    const e = err as { kind?: unknown; message?: unknown };
    if (typeof e.kind === 'string' && typeof e.message === 'string') {
      return new FolioError(e.kind, e.message);
    }
  }
  return new FolioError('io', err instanceof Error ? err.message : String(err));
}

// The backend's size limit counts UTF-8 BYTES; a JS string's length counts
// UTF-16 units, which undercounts non-Latin text roughly 2-3x (a ~2.1M-char
// Persian note is ~4.2 MB on disk). Measure the same way the backend does.
const utf8Encoder = new TextEncoder();
const utf8ByteLength = (s: string): number => utf8Encoder.encode(s).length;

/**
 * Content hash for web-fallback mode (the backend computes the real one
 * in Tauri mode). FNV-1a over UTF-16 code units — only ever compared
 * against hashes this same function produced, so it just needs to be
 * stable and change when the content changes.
 */
function contentHashOf(content: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < content.length; i++) {
    hash ^= content.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, '0');
}

async function invokeTauri<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  if (!isTauri()) throw new FolioError('internal', 'Not running in Tauri');
  const { invoke } = await import('@tauri-apps/api/core');
  try {
    return await invoke<T>(command, args);
  } catch (err) {
    throw toFolioError(err);
  }
}

// ---------------------------------------------------------------------------
// Web fallback (plain browser preview): localStorage is the store.
// ---------------------------------------------------------------------------

const NOTES_KEY = 'folio_data';
const SETTINGS_KEY = 'folio_settings';
const BACKUP_KEY = 'folio_all_notes_txt';
const FOLDERS_KEY = 'folio_folders';
const TRASH_KEY = 'folio_trash';
const PINS_KEY = 'folio_pins';

function parseNotes(raw: string | null): Note[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    // Normalize every entry: a hand-edited or corrupt mirror entry missing
    // a field (no `content`, a non-string `folder`) must degrade to an
    // empty note, never throw inside the list filter that reads those
    // fields on every render.
    const out: Note[] = [];
    for (const entry of parsed) {
      const n = normalizeNote(entry);
      if (n) out.push(n);
    }
    return out;
  } catch {
    return [];
  }
}

/**
 * Coerce one stored note (mirror JSON or a backend payload) into a
 * well-formed Note. Returns null for entries without a usable file name.
 * Every field the UI reads — content, folder, timestamps, pinned — gets a
 * safe default so a malformed entry can never crash a render.
 */
function normalizeNote(raw: unknown): Note | null {
  if (!raw || typeof raw !== 'object') return null;
  const n = raw as Partial<Note>;
  if (typeof n.fileName !== 'string' || !n.fileName) return null;
  const content = typeof n.content === 'string' ? n.content : '';
  return {
    fileName: n.fileName,
    folder: typeof n.folder === 'string' ? n.folder : '',
    content,
    createdAt: typeof n.createdAt === 'string' ? n.createdAt : '',
    modifiedAt: typeof n.modifiedAt === 'string' ? n.modifiedAt : '',
    trashedAt: typeof n.trashedAt === 'string' ? n.trashedAt : undefined,
    pinned: n.pinned === true,
    sizeBytes: typeof n.sizeBytes === 'number' && Number.isFinite(n.sizeBytes) ? n.sizeBytes : utf8ByteLength(content),
    contentHash: typeof n.contentHash === 'string' ? n.contentHash : contentHashOf(content),
    loadError: typeof n.loadError === 'string' ? n.loadError : null,
    nameValid: typeof n.nameValid === 'boolean' ? n.nameValid : true,
    needsTranscode: n.needsTranscode === true,
  };
}

function getWebNotes(): Note[] {
  try {
    return parseNotes(localStorage.getItem(NOTES_KEY));
  } catch {
    return [];
  }
}

/**
 * Persist the web-fallback notes store. Returns false when the write
 * failed (quota, private mode) — callers that report a save to the
 * user (saveNote) must not claim success on a write that never landed.
 */
function saveWebNotes(notes: Note[]): boolean {
  try {
    localStorage.setItem(NOTES_KEY, JSON.stringify(notes));
    // The backup text is a web-mode concern only. In Tauri mode the real
    // All Notes.txt lives on disk next to the exe.
    if (!isTauri()) localStorage.setItem(BACKUP_KEY, generateBackupText(notes));
    return true;
  } catch (err) {
    console.error('Failed to save notes to localStorage:', err);
    return false;
  }
}

function getWebTrash(): Note[] {
  try {
    return parseNotes(localStorage.getItem(TRASH_KEY));
  } catch {
    return [];
  }
}

function saveWebTrash(trash: Note[]): void {
  try {
    localStorage.setItem(TRASH_KEY, JSON.stringify(trash));
  } catch (err) {
    console.error('Failed to save trash to localStorage:', err);
  }
}

function readPins(): Record<string, boolean> {
  try {
    const raw = localStorage.getItem(PINS_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const out: Record<string, boolean> = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (v === true) out[k] = true;
    }
    return out;
  } catch {
    return {};
  }
}

// Pins are owned by Rust (pins.json) in Tauri. The web fallback keeps its
// own map in localStorage, but fetchNotes/fetchTrash only apply pins that
// came WITH the backend data — the local map must never override the
// backend's pinned flag.

function applyPins(notes: Note[]): Note[] {
  if (!notes || notes.length === 0) return notes || [];
  return notes.map((n) => ({ ...n, pinned: n.pinned ?? false }));
}

function applyWebPins(notes: Note[]): Note[] {
  const pins = readPins();
  if (!notes || notes.length === 0) return notes || [];
  return notes.map((n) => {
    // Composite key first (C4: "folder\nfileName"); a legacy bare-name
    // entry still pins every note with that name, matching the
    // backend's v1 pins reader.
    const pinned = pins[`${n.folder || ''}\n${n.fileName}`] ?? pins[n.fileName];
    if (typeof pinned === 'boolean') return { ...n, pinned };
    return { ...n, pinned: n.pinned ?? false };
  });
}

function moveWebNotesToTrash(fileNames: string[]): number {
  const nameSet = new Set(fileNames);
  const notes = getWebNotes();
  const toMove: Note[] = [];
  const remaining: Note[] = [];
  for (const n of notes) {
    if (nameSet.has(n.fileName)) toMove.push(n);
    else remaining.push(n);
  }
  if (toMove.length === 0) return 0;
  saveWebNotes(remaining);
  const trash = getWebTrash();
  const trashNames = new Set(trash.map((t) => t.fileName));
  for (const n of toMove) {
    let entry = n;
    if (trashNames.has(n.fileName)) {
      // Mirror the desktop trash_one: never overwrite (or silently
      // drop) a trashed note with the same name — the incoming copy
      // is suffixed with a time + random stamp instead. The old code
      // skipped the push on a collision, so the note left the notes
      // list and never landed in Trash at all.
      const stem = n.fileName.replace(/\.md$/i, '');
      const now = new Date();
      const pad = (v: number) => v.toString().padStart(2, '0');
      const stamp = `${pad(now.getHours())}-${pad(now.getMinutes())}-${pad(now.getSeconds())}`;
      let candidate = '';
      let attempt = 0;
      do {
        const hex = Math.floor(Math.random() * 0xffffffff)
          .toString(16)
          .padStart(8, '0');
        candidate =
          attempt === 0
            ? `${stem}_${stamp}_${hex}.md`
            : `${stem}_${stamp}_${hex}_${attempt}.md`;
        attempt++;
      } while (trashNames.has(candidate));
      entry = { ...n, fileName: candidate };
    }
    trash.push(entry);
    trashNames.add(entry.fileName);
  }
  saveWebTrash(trash);
  return toMove.length;
}

function restoreWebNote(fileName: string): boolean {
  const trash = getWebTrash();
  const lower = fileName.toLowerCase();
  const index = trash.findIndex((n) => n.fileName.toLowerCase() === lower);
  if (index === -1) return false;
  const restored = trash[index];
  if (!restored) return false;
  const notes = getWebNotes();
  // Never overwrite a live note with the same name. The trash copy stays put
  // so the user can rename/remove it.
  if (notes.some((n) => n.fileName.toLowerCase() === lower)) return false;
  saveWebTrash(trash.filter((_, i) => i !== index));
  notes.unshift({ ...restored, pinned: restored.pinned ?? false });
  saveWebNotes(notes);
  return true;
}

function deleteWebNotePermanent(fileName: string): boolean {
  let removed = false;
  const trash = getWebTrash();
  const newTrash = trash.filter((n) => n.fileName !== fileName);
  if (newTrash.length !== trash.length) {
    saveWebTrash(newTrash);
    removed = true;
  }
  const notes = getWebNotes();
  const newNotes = notes.filter((n) => n.fileName !== fileName);
  if (newNotes.length !== notes.length) {
    saveWebNotes(newNotes);
    removed = true;
  }
  return removed;
}

function storageError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

// ---------------------------------------------------------------------------
// Reads. In Tauri the backend is the source of truth; localStorage is the
// store only in the web fallback. Unsaved text is protected by backend
// drafts (see the drafts section), not by a notes mirror.
// ---------------------------------------------------------------------------

export async function fetchNotes(): Promise<Note[]> {
  if (!isTauri()) {
    const all = getWebNotes();
    const trashNames = new Set(getWebTrash().map((n) => n.fileName));
    return applyWebPins(all.filter((n) => !trashNames.has(n.fileName)));
  }

  const backend = await invokeTauri<Note[]>('get_notes');
  if (!Array.isArray(backend)) {
    throw new FolioError('internal', 'The backend returned an unexpected notes payload.');
  }
  // Normalize at the boundary too: a malformed backend entry must degrade
  // to an empty note, never reach the list with an undefined `content`.
  const normalized: Note[] = [];
  for (const entry of backend) {
    const n = normalizeNote(entry);
    if (n) normalized.push(n);
  }
  return applyPins(normalized);
}

export async function fetchTrash(): Promise<Note[]> {
  if (!isTauri()) return applyWebPins(getWebTrash());

  const backend = await invokeTauri<Note[]>('get_trash');
  if (!Array.isArray(backend)) {
    throw new FolioError('internal', 'The backend returned an unexpected trash payload.');
  }
  const normalized: Note[] = [];
  for (const entry of backend) {
    const n = normalizeNote(entry);
    if (n) normalized.push(n);
  }
  return applyPins(normalized);
}

function readLocalFolderNames(): string[] {
  try {
    const raw = localStorage.getItem(FOLDERS_KEY) || '[]';
    const parsed: unknown = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      return parsed.filter((n): n is string => typeof n === 'string' && n.trim() !== '').map((n) => n.trim());
    }
  } catch {
    // ignore corrupt list
  }
  return [];
}

function writeLocalFolderNames(names: string[]): void {
  try {
    localStorage.setItem(FOLDERS_KEY, JSON.stringify(names));
  } catch (e) {
    console.warn('Failed to save folders list:', e);
  }
}

function fetchWebFolders(): Folder[] {
  const explicitFolders = readLocalFolderNames();
  const notes = getWebNotes();
  const folderCounts = new Map<string, number>();
  explicitFolders.forEach((name) => folderCounts.set(name, 0));
  notes.forEach((note) => {
    if (note.folder && note.folder.trim()) {
      const folderName = note.folder.trim();
      folderCounts.set(folderName, (folderCounts.get(folderName) || 0) + 1);
      if (!explicitFolders.includes(folderName)) explicitFolders.push(folderName);
    }
  });
  writeLocalFolderNames(explicitFolders);
  return Array.from(folderCounts.entries())
    .map(([name, count]) => ({ name, count }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

export async function fetchFolders(): Promise<Folder[]> {
  if (!isTauri()) return fetchWebFolders();

  // The backend is the source of truth in Tauri mode. Unioning localStorage
  // folder names on top would keep a folder that was deleted externally (or
  // left over from a web preview) reappearing as a phantom 0-count folder.
  const backend = await invokeTauri<Folder[]>('get_folders');
  if (!Array.isArray(backend)) {
    throw new FolioError('internal', 'The backend returned an unexpected folders payload.');
  }
  return [...backend].sort((a, b) => a.name.localeCompare(b.name));
}

// ---------------------------------------------------------------------------
// Writes.
// ---------------------------------------------------------------------------

export async function createNote(content: string, folder = ''): Promise<Note> {
  if (utf8ByteLength(content) > 4 * 1024 * 1024) {
    throw new FolioError('too_large', 'Note is too large to save (4 MB limit).');
  }
  if (isTauri()) {
    // The backend generates the file name; the frontend never invents one
    // the backend did not confirm.
    const created = await invokeTauri<Note>('create_note', { content, folder: folder || '' });
    const normalized = normalizeNote(created);
    if (!normalized) throw new FolioError('internal', 'The backend returned an unexpected note payload.');
    return normalized;
  }
  const notes = getWebNotes();
  const trash = getWebTrash();
  // A generated name that collides with a TRASH entry must not
  // silently destroy the trashed note (the desktop backend never
  // does): regenerate until the name is free on both sides. The
  // random hex suffix makes a second collision vanishingly unlikely;
  // the loop is bounded regardless.
  let fileName = generateNoteFileName(content);
  for (
    let attempt = 0;
    attempt < 10 &&
    (notes.some((n) => n.fileName === fileName) || trash.some((n) => n.fileName === fileName));
    attempt++
  ) {
    fileName = generateNoteFileName(content);
  }
  const now = new Date().toISOString();
  const newNote: Note = {
    fileName,
    folder: folder || '',
    content,
    createdAt: now,
    modifiedAt: now,
    pinned: false,
    sizeBytes: utf8ByteLength(content),
    contentHash: contentHashOf(content),
    loadError: null,
    nameValid: true,
    needsTranscode: false,
  };
  saveWebNotes([newNote, ...notes]);
  return newNote;
}

/**
 * Save a note's content. When `expectedHash` is given, the backend
 * refuses with kind `conflict` if the file on disk no longer matches it
 * (the note changed outside Folio) and writes nothing. Resolves with the
 * NEW content hash on success; throws a FolioError otherwise. In Tauri
 * mode a failed save first parks the text as a backend draft so typed
 * text is never silently lost.
 */
export async function saveNote(
  fileName: string,
  content: string,
  expectedHash?: string | null,
  folder = '',
): Promise<string> {
  // The guard mirrors the backend's is_safe_bare_md_name exactly.
  if (!isValidBareMdName(fileName)) {
    console.error('Invalid note file name rejected:', fileName);
    throw new FolioError('invalid_name', 'Invalid note file name.');
  }
  if (utf8ByteLength(content) > 4 * 1024 * 1024) {
    throw new FolioError('too_large', 'Note is too large to save (4 MB limit).');
  }
  if (isTauri()) {
    try {
      const hash = await invokeTauri<string>('save_note', {
        fileName,
        content,
        expectedHash: expectedHash ?? null,
      });
      // The save landed: any parked draft for this note is stale now.
      // (The backend's save_note already clears it under the registry
      // lock — C3 — this call is the belt-and-braces path for a draft
      // parked between the invoke and now.) The clear is HASH-GUARDED:
      // it passes the hash of the content that just landed, and the
      // backend deletes the draft only when the stored draft's content
      // hash equals it — a draft parked for the NEXT autosave tick
      // holds different text, a different hash, and survives. Awaited
      // for the same reason: an un-awaited clear could land late.
      try {
        await clearDraftNote(fileName, folder, hash);
      } catch (clearErr) {
        console.error('clear_draft after save failed:', clearErr);
      }
      return hash;
    } catch (err) {
      const folioErr = toFolioError(err);
      console.error('save_note failed:', folioErr);
      // Park the text as a draft so it is never lost even though the
      // disk write failed; startup recovery offers it back.
      try {
        await saveDraftNote(fileName, folder, content, expectedHash ?? '');
      } catch (draftErr) {
        console.error('save_draft after failed save also failed:', draftErr);
      }
      throw folioErr;
    }
  }
  const notes = getWebNotes();
  const index = notes.findIndex((n) => n.fileName === fileName);
  const existing = index === -1 ? undefined : notes[index];
  if (!existing) {
    console.warn('Attempted to save non-existent note (preventing resurrection):', fileName);
    throw new FolioError('not_found', 'Note not found.');
  }
  existing.content = content;
  existing.modifiedAt = new Date().toISOString();
  existing.sizeBytes = utf8ByteLength(content);
  existing.contentHash = contentHashOf(content);
  if (!saveWebNotes(notes)) {
    throw new FolioError('io', 'The note could not be written to browser storage.');
  }
  return existing.contentHash;
}

export async function deleteNote(fileName: string): Promise<boolean> {
  if (isTauri()) {
    return await invokeTauri<boolean>('delete_note', { fileName });
  }
  // A delete of a note that is not there is a failure, not a success.
  return moveWebNotesToTrash([fileName]) > 0;
}

export async function restoreNote(fileName: string): Promise<boolean> {
  if (isTauri()) {
    const ok = await invokeTauri<boolean>('restore_note', { fileName });
    return ok;
  }
  return restoreWebNote(fileName);
}

export async function deleteNotePermanent(fileName: string): Promise<boolean> {
  if (isTauri()) {
    return await invokeTauri<boolean>('delete_note_permanent', { fileName });
  }
  return deleteWebNotePermanent(fileName);
}

export async function emptyTrash(): Promise<boolean> {
  if (isTauri()) {
    return await invokeTauri<boolean>('empty_trash');
  }
  saveWebTrash([]);
  return true;
}

export async function exportNote(fileName: string): Promise<string> {
  if (isTauri()) {
    return await invokeTauri<string>('export_note', { fileName });
  }
  throw new Error('Export needs the desktop app.');
}

export async function exportAllNotes(): Promise<string> {
  if (isTauri()) {
    return await invokeTauri<string>('export_all_notes');
  }
  throw new Error('Export needs the desktop app.');
}

export async function duplicateNote(source: Note): Promise<Note> {
  return await createNote(source.content, source.folder || '');
}

export async function moveNotes(fileNames: string[], targetFolder: string): Promise<boolean> {
  if (isTauri()) {
    return await invokeTauri<boolean>('move_notes', { fileNames, targetFolder });
  }
  const nameSet = new Set(fileNames);
  const notes = getWebNotes();
  let moved = false;
  const updated = notes.map((note) => {
    if (!nameSet.has(note.fileName)) return note;
    moved = true;
    return { ...note, folder: targetFolder, modifiedAt: new Date().toISOString() };
  });
  // A move that matched nothing is a failure, not a success — and it must
  // not rewrite the store (and regenerate the backup) for no reason.
  if (moved) saveWebNotes(updated);
  return moved;
}

export async function togglePinNote(fileName: string, pinned: boolean, folder = ''): Promise<boolean> {
  // Rust is the source of truth in Tauri (pins.json). Pins are composite
  // (C4): the same file name in two folders pins independently, so the
  // folder travels with the call. The localStorage pin map is the
  // web-preview mirror only, so it is never written in Tauri mode.
  if (isTauri()) {
    return await invokeTauri<boolean>('toggle_pin', { fileName, folder, pinned });
  }
  const notes = getWebNotes();
  const note = notes.find((n) => n.fileName === fileName && (n.folder || '') === folder);
  // Check first: writing the pin map for a note that does not exist would
  // leave an orphan entry that later applies to a different note reusing
  // the same file name.
  if (!note) return false;
  const pins = readPins();
  const key = `${folder}\n${fileName}`;
  if (pinned) pins[key] = true;
  else delete pins[key];
  try {
    localStorage.setItem(PINS_KEY, JSON.stringify(pins));
  } catch (e) {
    console.warn('Failed to save pin map:', e);
  }
  note.pinned = pinned;
  saveWebNotes(notes);
  return true;
}

// The superscript forms (COM¹…) are the same device names to
// Windows — the backend rejects them too, and isValidBareMdName has
// always carried them; this list now matches both.
const RESERVED_FOLDER_BASES = ['CON','PRN','AUX','NUL','COM1','COM2','COM3','COM4','COM5','COM6','COM7','COM8','COM9','LPT1','LPT2','LPT3','LPT4','LPT5','LPT6','LPT7','LPT8','LPT9','COM¹','COM²','COM³','LPT¹','LPT²','LPT³'];

/**
 * Validate a folder name the same way on both sides. Invalid names are
 * rejected with a clear reason instead of being silently rewritten, and the
 * caller uses the canonical (trimmed) name returned here.
 */
function validateFolderName(raw: string): { ok: true; name: string } | { ok: false; error: string } {
  const name = raw.trim();
  if (!name) return { ok: false, error: 'Enter a folder name.' };
  if (/[<>:"/\\|?*]/.test(name)) {
    return { ok: false, error: 'Folder names cannot contain < > : " / \\ | ? *' };
  }
  if (/[\x00-\x1F\x7F-\x9F]/.test(name)) {
    return { ok: false, error: 'Folder names cannot contain control characters.' };
  }
  if (name === '.' || name === '..') return { ok: false, error: 'That folder name is not allowed.' };
  if (name.endsWith('.')) return { ok: false, error: 'Folder names cannot end with a dot.' };
  // "Root" is the backup label for notes with no folder: a real folder
  // with that name would be written to the backup as FOLDER: Root and
  // restored into the root instead, so it can never be a folder name.
  if (name.toLowerCase() === 'root') {
    return { ok: false, error: '"Root" is reserved for notes with no folder.' };
  }
  // The backend caps a folder name at 100 characters; accepting a longer
  // name here would only fail later, at the backend call.
  if (Array.from(name).length > 100) {
    return { ok: false, error: 'Folder names cannot be longer than 100 characters.' };
  }
  const base = name.split('.')[0] ?? '';
  if (RESERVED_FOLDER_BASES.includes(base.toUpperCase())) {
    return { ok: false, error: `"${base}" is a reserved Windows name.` };
  }
  return { ok: true, name };
}

export async function createFolder(folderName: string): Promise<{ ok: boolean; error?: string; name?: string }> {
  const validated = validateFolderName(folderName);
  if (!validated.ok) return { ok: false, error: validated.error };
  const cleanName = validated.name;
  if (isTauri()) {
    // A backend failure is surfaced, never masked as success — a rejected
    // create_folder must not look like the folder was made.
    try {
      const ok = await invokeTauri<boolean>('create_folder', { folderName: cleanName });
      if (ok) return { ok: true, name: cleanName };
      return { ok: false, error: `Could not create folder "${cleanName}".` };
    } catch (err) {
      return { ok: false, error: storageError(err) || 'Could not create that folder.' };
    }
  }
  const local = readLocalFolderNames();
  // Case-insensitive like the rename path: "work" next to "Work" is the
  // same folder on Windows. An exact-case repeat stays idempotent (the
  // folder is just selected).
  if (
    local.some((f) => f.toLowerCase() === cleanName.toLowerCase() && f !== cleanName)
  ) {
    return { ok: false, error: 'A folder with that name already exists.' };
  }
  if (!local.includes(cleanName)) {
    local.push(cleanName);
    writeLocalFolderNames(local);
  }
  return { ok: true, name: cleanName };
}

export async function renameFolder(oldName: string, newName: string): Promise<boolean> {
  const validated = validateFolderName(newName);
  if (!validated.ok) throw new Error(validated.error);
  const cleanNew = validated.name;
  if (cleanNew === oldName) return false;
  if (isTauri()) {
    try {
      const ok = await invokeTauri<boolean>('rename_folder', { oldName, newName: cleanNew });
      if (ok) {
        writeLocalFolderNames(readLocalFolderNames().map((f) => (f === oldName ? cleanNew : f)));
      }
      return ok;
    } catch (err) {
      console.error('rename_folder failed:', err);
      // Surface the real reason instead of reporting a silent false, so the
      // caller can show it and the UI does not update as if it succeeded.
      throw new Error(storageError(err) || 'Could not rename that folder.');
    }
  }
  // The web path must refuse a collision too — renaming onto an existing
  // folder would merge two folders' notes under one name.
  if (
    readLocalFolderNames().some(
      (f) => f.toLowerCase() === cleanNew.toLowerCase() && f !== oldName
    )
  ) {
    throw new Error('A folder with that name already exists.');
  }
  const notes = getWebNotes().map((note) => (note.folder === oldName ? { ...note, folder: cleanNew } : note));
  saveWebNotes(notes);
  writeLocalFolderNames(readLocalFolderNames().map((f) => (f === oldName ? cleanNew : f)));
  return true;
}

export async function deleteFolder(folderName: string, deleteContainedNotes = false): Promise<boolean> {
  if (isTauri()) {
    try {
      const ok = await invokeTauri<boolean>('delete_folder', { folderName, deleteContainedNotes });
      if (ok) {
        writeLocalFolderNames(readLocalFolderNames().filter((f) => f !== folderName));
      }
      return ok;
    } catch (err) {
      console.error('delete_folder failed:', err);
      throw new Error(storageError(err) || 'Could not delete that folder.');
    }
  }
  const notes = getWebNotes();
  const updatedNotes = deleteContainedNotes
    ? notes.filter((n) => n.folder !== folderName)
    : notes.map((n) => (n.folder === folderName ? { ...n, folder: '' } : n));
  saveWebNotes(updatedNotes);
  writeLocalFolderNames(readLocalFolderNames().filter((f) => f !== folderName));
  return true;
}

// ---------------------------------------------------------------------------
// Settings.
// ---------------------------------------------------------------------------

const DEFAULT_SETTINGS: AppSettings = {
  theme: 'dark',
  palette: 'forest',
  zoom: 100,
  editorFontFamily: 'system',
  uiBold: false,
  spellCheck: true,
  lineNumbers: false,
  glassiness: 70,
  editorFontSize: 14,
  viewMode: 'edit',
  version: 1,
};

// The valid palette ids come from the palette list itself, so a new
// palette only has to be added in one place.
const PALETTE_IDS = new Set<string>(PALETTES.map((p) => p.id));

function clamp(value: unknown, min: number, max: number, fallback: number): number {
  const n = typeof value === 'number' && Number.isFinite(value) ? value : fallback;
  return Math.min(max, Math.max(min, Math.round(n)));
}

function sanitizeSettings(stored: unknown): AppSettings {
  const base: Partial<AppSettings> =
    stored && typeof stored === 'object' ? (stored as Partial<AppSettings>) : {};
  return {
    theme: base.theme === 'light' || base.theme === 'dark' ? base.theme : DEFAULT_SETTINGS.theme,
    palette:
      typeof base.palette === 'string' && PALETTE_IDS.has(base.palette)
        ? base.palette
        : DEFAULT_SETTINGS.palette,
    zoom: clamp(base.zoom, 90, 150, DEFAULT_SETTINGS.zoom),
    editorFontFamily:
      base.editorFontFamily === 'system' ||
      base.editorFontFamily === 'serif' ||
      base.editorFontFamily === 'mono'
        ? base.editorFontFamily
        : DEFAULT_SETTINGS.editorFontFamily,
    uiBold: typeof base.uiBold === 'boolean' ? base.uiBold : DEFAULT_SETTINGS.uiBold,
    spellCheck: typeof base.spellCheck === 'boolean' ? base.spellCheck : DEFAULT_SETTINGS.spellCheck,
    lineNumbers: typeof base.lineNumbers === 'boolean' ? base.lineNumbers : DEFAULT_SETTINGS.lineNumbers,
    glassiness: clamp(base.glassiness, 0, 100, DEFAULT_SETTINGS.glassiness),
    editorFontSize: clamp(base.editorFontSize, 12, 26, DEFAULT_SETTINGS.editorFontSize),
    viewMode:
      base.viewMode === 'edit' || base.viewMode === 'split' || base.viewMode === 'preview'
        ? base.viewMode
        : DEFAULT_SETTINGS.viewMode,
    version:
      typeof base.version === 'number' && Number.isFinite(base.version)
        ? base.version
        : DEFAULT_SETTINGS.version,
  };
}

/**
 * Set when fetchSettings had to fall back to the localStorage mirror
 * because the backend reported the on-disk settings as corrupt (C2:
 * both settings.json and settings.previous.json unparseable). App
 * consumes the flag once at startup and tells the user their settings
 * were recovered from the mirror — a silent fallback would hide real
 * data loss.
 */
let settingsRecoveredFromMirror = false;

/** Read-and-clear the settings-recovery flag (one-time notice). */
export function consumeSettingsRecovery(): boolean {
  const was = settingsRecoveredFromMirror;
  settingsRecoveredFromMirror = false;
  return was;
}

export async function fetchSettings(): Promise<AppSettings> {
  if (isTauri()) {
    try {
      const res = await invokeTauri<AppSettings>('get_settings');
      if (res) return sanitizeSettings(res);
    } catch (err) {
      // Kind "corrupt" means the backend exhausted its own recovery
      // (previous generation) too — fall back to the localStorage
      // mirror and flag it so App can surface the one-time notice.
      // Any other failure keeps the old silent fallthrough.
      if (errorKind(err) === 'corrupt') settingsRecoveredFromMirror = true;
    }
  }
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    if (raw) return sanitizeSettings(JSON.parse(raw));
  } catch {
    // fall through to defaults
  }
  return { ...DEFAULT_SETTINGS };
}

/**
 * Persist settings. Returns false when the durable write failed, so the
 * caller can say so instead of acting as if the settings were saved: the
 * desktop backend is the store in Tauri mode, localStorage in the browser
 * preview. A failed backend write leaves the in-memory settings applied
 * for this session only.
 *
 * Calls are SERIALIZED through a module-level promise queue (Revamp3):
 * slider drags and shortcut presses can fire persists back to back, and
 * the backend write rotates settings generations — two writes racing
 * could rotate a half-written file or land out of order, leaving the
 * OLDER settings on disk. Invoke N+1 now starts only after N settles.
 */
let settingsPersistQueue: Promise<unknown> = Promise.resolve();

export function persistSettings(settings: AppSettings): Promise<boolean> {
  const run = settingsPersistQueue.then(() => persistSettingsNow(settings));
  // The queue itself must never stay rejected, or every later persist
  // would inherit the failure.
  settingsPersistQueue = run.catch(() => {});
  return run;
}

async function persistSettingsNow(settings: AppSettings): Promise<boolean> {
  const sanitized = sanitizeSettings(settings);
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(sanitized));
  } catch (err) {
    console.error('Failed to save settings:', err);
    if (!isTauri()) return false;
  }
  if (isTauri()) {
    try {
      await invokeTauri('save_settings', { settings: sanitized });
      return true;
    } catch (err) {
      console.error('Failed to save settings:', err);
      return false;
    }
  }
  return true;
}

// ---------------------------------------------------------------------------
// Drafts (crash recovery), revisions (previous versions), name repair,
// data health, backup flush. In Tauri these are backend stores; the web
// fallback keeps drafts in localStorage and has no revisions or disk
// health to report.
// ---------------------------------------------------------------------------

const DRAFTS_KEY = 'folio_drafts';

function getWebDrafts(): DraftEntry[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(DRAFTS_KEY) || '[]');
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (d): d is DraftEntry =>
        !!d &&
        typeof d === 'object' &&
        typeof (d as DraftEntry).fileName === 'string' &&
        typeof (d as DraftEntry).content === 'string',
    );
  } catch {
    return [];
  }
}

function saveWebDrafts(drafts: DraftEntry[]): void {
  try {
    localStorage.setItem(DRAFTS_KEY, JSON.stringify(drafts));
  } catch (err) {
    console.error('Failed to save drafts to localStorage:', err);
  }
}

/** Park (or replace) the unsaved buffer of a note as a draft. */
export async function saveDraftNote(
  fileName: string,
  folder: string,
  content: string,
  baseHash: string,
): Promise<void> {
  if (isTauri()) {
    // The backend's save_draft takes exactly these four — it stamps
    // savedAt itself. (A savedAt field used to ride along here; Tauri
    // silently drops undeclared args, so it was dead weight.)
    await invokeTauri<void>('save_draft', {
      fileName,
      folder,
      content,
      baseHash,
    });
    return;
  }
  const drafts = getWebDrafts().filter((d) => !(d.fileName === fileName && d.folder === folder));
  drafts.push({ fileName, folder, content, savedAt: new Date().toISOString(), baseHash });
  saveWebDrafts(drafts);
}

/**
 * Drop a note's parked draft.
 *
 * With `contentHash` (C3): the backend deletes the draft ONLY when the
 * stored draft's content hash equals it — pass the hash of the content
 * that just landed (saveNote does). Without one, the clear is
 * unconditional: the dismiss / consume paths, where the user explicitly
 * discards or adopts the draft, pass the draft's own contentHash when
 * the backend provided one and omit it otherwise.
 */
export async function clearDraftNote(
  fileName: string,
  folder = '',
  contentHash?: string | null,
): Promise<void> {
  if (isTauri()) {
    await invokeTauri<void>('clear_draft', {
      fileName,
      folder,
      // The backend's parameter is a String, empty = unguarded: an
      // explicit null would fail deserialization and the clear would
      // never land (R20 contract).
      contentHash: contentHash ?? '',
    });
    return;
  }
  saveWebDrafts(getWebDrafts().filter((d) => !(d.fileName === fileName && d.folder === folder)));
}

/** All parked drafts, for the startup recovery flow. */
export async function listDrafts(): Promise<DraftEntry[]> {
  if (isTauri()) {
    const drafts = await invokeTauri<DraftEntry[]>('list_drafts');
    return Array.isArray(drafts) ? drafts : [];
  }
  return getWebDrafts();
}

/** Previous versions of a note, newest first. */
export async function getNoteRevisions(fileName: string, _folder = ''): Promise<RevisionEntry[]> {
  if (!isTauri()) return [];
  // The backend keys revisions by file name alone (its signature is
  // get_note_revisions(file_name)) — the folder argument callers pass
  // is accepted for symmetry with the other note calls but is not
  // sent over the bridge.
  const revisions = await invokeTauri<RevisionEntry[]>('get_note_revisions', { fileName });
  return Array.isArray(revisions) ? revisions : [];
}

/** Full content of one previous version. */
export async function getRevisionContent(fileName: string, _folder: string, id: string): Promise<string> {
  if (!isTauri()) throw new FolioError('internal', 'Revisions need the desktop app.');
  // Backend signature: get_revision_content(file_name, id) — no
  // folder, and the id travels under its own name only.
  return await invokeTauri<string>('get_revision_content', { fileName, id });
}

/**
 * Ask the backend to rename a note whose file name is unsafe or a
 * duplicate into a safe unique name. Resolves with the NEW file name.
 */
export async function repairNoteName(fileName: string, folder = ''): Promise<string> {
  if (!isTauri()) return fileName;
  return await invokeTauri<string>('repair_note_name', { fileName, folder });
}

/** Probe the data directory (writable, backup present, store sane). */
export async function checkDataHealth(): Promise<DataHealth> {
  if (!isTauri()) return { ok: true, appDir: '', problems: [] };
  return await invokeTauri<DataHealth>('check_data_health');
}

/** Force the backend's rolling backup (All Notes.txt) to disk now. */
export async function flushBackup(): Promise<void> {
  if (!isTauri()) return;
  await invokeTauri<void>('flush_backup');
}

// ---------------------------------------------------------------------------
// Backup restore + raw backup.
// ---------------------------------------------------------------------------

export async function restoreFromBackup(): Promise<{ restoredCount: number; message: string }> {
  if (isTauri()) {
    return await invokeTauri<{ restoredCount: number; message: string }>('restore_backup');
  }
  const backupText = localStorage.getItem(BACKUP_KEY);
  if (!backupText) {
    return { restoredCount: 0, message: 'No backup found in All Notes.txt' };
  }
  const existingNotes = getWebNotes();
  // Case-insensitive: the filesystem is case-insensitive on Windows, so
  // "NOTE.MD" and "note.md" are the same note.
  const existingNames = new Set(existingNotes.map((n) => n.fileName.toLowerCase()));
  const trashNames = new Set(getWebTrash().map((n) => n.fileName.toLowerCase()));
  const parsed = parseBackupText(backupText);
  let restoredCount = 0;
  const newNotes = [...existingNotes];
  for (const item of parsed) {
    if (
      item.fileName &&
      !existingNames.has(item.fileName.toLowerCase()) &&
      !trashNames.has(item.fileName.toLowerCase()) &&
      isValidBareMdName(item.fileName)
    ) {
      const restored = normalizeNote({
        fileName: item.fileName,
        folder: item.folder || '',
        content: item.content || '',
        createdAt: item.createdAt || new Date().toISOString(),
        modifiedAt: item.modifiedAt || new Date().toISOString(),
        pinned: false,
      });
      if (restored) newNotes.push(restored);
      restoredCount++;
    }
  }
  if (restoredCount > 0) saveWebNotes(newNotes);
  return {
    restoredCount,
    message:
      restoredCount > 0
        ? `Successfully restored ${restoredCount} note(s) from All Notes.txt without overwriting existing files.`
        : 'All notes from backup already exist. No missing notes to restore.',
  };
}

/** Copy the live All Notes.txt backup into Documents/Folio (desktop only). */
export async function exportBackupCopy(): Promise<string> {
  if (isTauri()) {
    return await invokeTauri<string>('export_backup');
  }
  // Browser preview: hand the generated backup text back to the caller.
  return generateBackupText(getWebNotes());
}

/** Absolute path of the data folder (next to the executable). */
export async function getDataDirPath(): Promise<string> {
  if (isTauri()) {
    return await invokeTauri<string>('get_app_dir_path');
  }
  return 'Browser preview — files live in localStorage.';
}

/**
 * Open the data folder. The Rust `open_data_dir` command opens exactly the
 * computed data directory; the opener plugin's `open_path` has no path scope
 * and is rejected by Tauri v2.
 */
export async function openDataDir(): Promise<void> {
  if (!isTauri()) throw new Error('Not available in the browser preview.');
  await invokeTauri<void>('open_data_dir');
}

// ---------------------------------------------------------------------------
// Native WebView zoom. Tauri -> Rust set_window_zoom (WebView2 zoom factor);
// browser preview -> CSS zoom fallback only (never used by the real app).
// ---------------------------------------------------------------------------

/**
 * Apply the WebView zoom. Resolves true when the zoom was actually
 * applied, false when the native call failed — the caller (App's zoom
 * effect) reverts the setting to the last applied value on false, so
 * the zoom label can never claim a scale the window is not showing.
 */
export async function setWindowZoom(zoom: number): Promise<boolean> {
  const clamped = Math.min(150, Math.max(90, Math.round(zoom)));
  if (isTauri()) {
    try {
      await invokeTauri<boolean>('set_window_zoom', { zoom: clamped });
      return true;
    } catch (err) {
      // Do NOT fall back to CSS zoom inside the desktop app. CSS zoom is
      // non-standard and overflows the overflow-hidden window at high values,
      // so the zoom control itself can end up off-screen with no way back.
      // A failed native zoom keeps the current scale; the error is logged.
      console.warn('set_window_zoom failed, keeping the current zoom:', err);
      return false;
    }
  }
  // Browser preview only: CSS zoom is the only thing available there.
  document.documentElement.style.zoom = (clamped / 100).toString();
  return true;
}

// ---------------------------------------------------------------------------
// Diagnostics log (C6) + launch args (C5/R10).
// ---------------------------------------------------------------------------

/**
 * Append one line to folio.log beside the exe (backend timestamps it).
 * Best-effort by design: logging must never throw into the code it
 * observes, so every failure is swallowed. In the browser preview the
 * line goes to the console instead.
 */
export async function appendLog(message: string): Promise<void> {
  if (!isTauri()) {
    console.info('[folio]', message);
    return;
  }
  try {
    await invokeTauri<void>('append_log', { message });
  } catch {
    // A failed log write is not worth surfacing anywhere.
  }
}

/**
 * Take the launch arguments the backend captured (first launch argv +
 * anything the single-instance callback stored since). Returns them
 * once and clears the store; the single-instance EVENT remains the
 * live path — this is the startup catch-up for an event that fired
 * before the frontend was listening.
 */
export async function takeLaunchArgs(): Promise<string[]> {
  if (!isTauri()) return [];
  try {
    const args = await invokeTauri<string[]>('take_launch_args');
    return Array.isArray(args) ? args.filter((a) => typeof a === 'string') : [];
  } catch {
    return [];
  }
}
