import React, { useState, useEffect, useRef, useMemo, useCallback, useLayoutEffect } from 'react';
import { createPortal } from 'react-dom';
import { Search, Folder as FolderIcon, ArrowUpDown, Plus, X, ChevronDown, Check } from 'lucide-react';
import { Note, Folder, SortMode, AppSettings, ContextMenuState, DraftEntry, DataHealth, noteKey, parseNoteKey } from './types/note';
import { applyTheme } from './lib/themes';
import { getNoteDisplay, safeClipboardCopy } from './lib/utils';
import {
  fetchNotes,
  createNote,
  saveNote,
  deleteNote,
  moveNotes,
  togglePinNote,
  fetchFolders,
  createFolder,
  renameFolder,
  deleteFolder,
  fetchSettings,
  persistSettings,
  consumeSettingsRecovery,
  appendLog,
  takeLaunchArgs,
  setWindowZoom,
  fetchTrash,
  restoreNote,
  deleteNotePermanent,
  emptyTrash,
  exportNote,
  exportAllNotes,
  duplicateNote,
  isTauri,
  errorKind,
  listDrafts,
  clearDraftNote,
  checkDataHealth,
  flushBackup,
  repairNoteName,
} from './lib/storage';
import { searchNotes } from './lib/search';
import { useMenuKeys } from './hooks/useMenuKeys';
import { TitleBar } from './components/TitleBar';
import { FolderPanel } from './components/FolderPanel';
import { NotesList } from './components/NotesList';
import { Editor } from './components/Editor';
import { ErrorBoundary, SKIP_EDITOR_FLAG } from './components/ErrorBoundary';
import { ContextMenu } from './components/ContextMenu';
import { QuickSwitcher } from './components/QuickSwitcher';
import type { ConfirmDialogState } from './components/ConfirmModal';

// The modals are lazy and render only while open: their chunks stay out
// of the startup path entirely.
const SettingsModal = React.lazy(() =>
  import('./components/SettingsModal').then((m) => ({ default: m.SettingsModal })),
);
const AboutModal = React.lazy(() =>
  import('./components/AboutModal').then((m) => ({ default: m.AboutModal })),
);
const KeyboardShortcutsModal = React.lazy(() =>
  import('./components/KeyboardShortcutsModal').then((m) => ({ default: m.KeyboardShortcutsModal })),
);
const ConfirmModal = React.lazy(() =>
  import('./components/ConfirmModal').then((m) => ({ default: m.ConfirmModal })),
);

// Selected-folder sentinel for the Trash scope. Kept as a constant so it
// can never collide with a real folder name in filter logic.
const TRASH_SCOPE = '\u0000trash';
// Sentinels for the two "no folder selected" scopes. "All notes" is
// selectedFolder === null and "No folder" is selectedFolder === '' — both
// are falsy, so they need distinct, collision-proof scope keys. A NUL byte
// can never appear in a folder name (the backend rejects control
// characters), so these can never collide with a real folder.
const ALL_SCOPE = '\u0000all';
const ROOT_SCOPE = '\u0000root';

/** The notes of `pool` that belong to the given scope. */
function notesInScope(pool: Note[], scope: string): Note[] {
  if (scope === TRASH_SCOPE || scope === ALL_SCOPE) return pool;
  if (scope === ROOT_SCOPE) return pool.filter((n) => !n.folder || n.folder === '');
  return pool.filter((n) => n.folder === scope);
}

export default function App() {
  const [notes, setNotes] = useState<Note[]>([]);
  const [folders, setFolders] = useState<Folder[]>([]);
  const [trash, setTrash] = useState<Note[]>([]);
  // Selection is a COMPOSITE key (folder + fileName, Revamp3 F1-4):
  // the same file name can exist in two folders, and a bare name
  // cannot say which copy is open. Name-only consumers (the backend's
  // commands, the editor's API) derive the file name from the key.
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const activeFileName = activeKey ? parseNoteKey(activeKey).fileName : null;

  const [searchQuery, setSearchQuery] = useState('');
  // The query the list actually filters by — debounced ~120 ms behind
  // the input (F1-2) so a fast typist doesn't re-fold and re-rank the
  // whole corpus on every keystroke.
  const [debouncedQuery, setDebouncedQuery] = useState('');
  useEffect(() => {
    const t = setTimeout(() => setDebouncedQuery(searchQuery), 120);
    return () => clearTimeout(t);
  }, [searchQuery]);
  // Default sort is 'created' (by creation time, newest first). Creation
  // time never changes on edit, so the list order stays stable while
  // working on a note.
  const [sortMode, setSortMode] = useState<SortMode>('created');
  const [selectedFolder, setSelectedFolder] = useState<string | null>(null);
  const [isFolderPanelOpen, setIsFolderPanelOpen] = useState(false);
  const [folderCreateTrigger, setFolderCreateTrigger] = useState(0);
  const [isSortMenuOpen, setIsSortMenuOpen] = useState(false);

  const [isSettingsOpen, setIsSettingsOpen] = useState(false);
  const [isAboutOpen, setIsAboutOpen] = useState(false);
  const [isShortcutsOpen, setIsShortcutsOpen] = useState(false);
  const [confirmDialog, setConfirmDialog] = useState<ConfirmDialogState>({
    isOpen: false,
    type: 'delete-note',
    title: '',
    message: '',
    confirmLabel: 'Delete',
    isDestructive: true,
  });

  const [contextMenu, setContextMenu] = useState<ContextMenuState>({
    isOpen: false,
    x: 0,
    y: 0,
    type: 'note',
  });

  const [settings, setSettings] = useState<AppSettings>({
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
  });

  const [isQuickSwitcherOpen, setIsQuickSwitcherOpen] = useState(false);
  // Startup data-health failure (blocking banner until a re-check passes).
  const [healthProblem, setHealthProblem] = useState<DataHealth | null>(null);
  // Parked drafts from a previous session that differ from what's on disk.
  const [draftRecoveries, setDraftRecoveries] = useState<DraftEntry[]>([]);
  // A draft waiting to be adopted once its note is open in the editor.
  const pendingAdoptRef = useRef<{ folder: string; fileName: string; content: string } | null>(null);
  // The element that opened the context menu (focus returns to it).
  const contextMenuOpenerRef = useRef<HTMLElement | null>(null);
  // Whether the current context-menu open was keyboard-driven
  // (Shift+F10 / Menu key, marked on the synthetic event by the list
  // and panel): keyboard opens move focus into the menu, mouse opens
  // must not steal it. A ref, set in the same handler that opens the
  // menu, so the open render already reads the right value.
  const contextMenuKeyboardRef = useRef(false);

  const [isFocusMode, setIsFocusMode] = useState(false);
  // ErrorBoundary's "Open without the editor" recovery (F1-10): the
  // boundary sets this session flag and reloads; while it is set the
  // editor is never mounted, so a crash inside it can't loop.
  const [skipEditor] = useState<boolean>(() => {
    try {
      return sessionStorage.getItem(SKIP_EDITOR_FLAG) === '1';
    } catch {
      return false;
    }
  });
  const [dataError, setDataError] = useState<string>('');
  // A save that failed after the user moved on to another note: the editor
  // reports failures for the note on screen itself, so this banner is the
  // only place a switch-flush failure can surface. It always names the
  // note the save actually failed for, never the one now open.
  const [failedSave, setFailedSave] = useState<{ fileName: string; error: string; kind: string } | null>(null);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const sortMenuRef = useRef<HTMLDivElement>(null);
  // The sort dropdown renders in a portal: the panel's glass
  // backdrop-filter creates a stacking context and the FolderPanel / note
  // cards below would paint over an inline menu. A portal escapes the
  // sidebar entirely, so the menu always paints above everything, clamped
  // inside the viewport.
  const sortButtonRef = useRef<HTMLButtonElement>(null);
  const sortPortalRef = useRef<HTMLDivElement>(null);
  const [sortMenuPos, setSortMenuPos] = useState<{ x: number; y: number } | null>(null);
  const notesRef = useRef(notes);
  const trashRef = useRef(trash);
  const activeFileNameRef = useRef(activeFileName);
  const activeKeyRef = useRef(activeKey);
  const selectedFolderRef = useRef(selectedFolder);
  notesRef.current = notes;
  trashRef.current = trash;
  activeFileNameRef.current = activeFileName;
  activeKeyRef.current = activeKey;
  selectedFolderRef.current = selectedFolder;
  // The launch-path opener (defined with the backend-events effect)
  // is also called from the init effect's take_launch_args catch-up;
  // a ref keeps the init effect free of declaration-order coupling.
  const openLaunchPathRef = useRef<(mdArg: string) => Promise<void>>(async () => {});
  const foldersRef = useRef(folders);
  foldersRef.current = folders;
  // The zoom shortcuts read settingsRef.current, so the ref must be
  // updated synchronously — a repeat press before the re-render would
  // otherwise read a stale zoom.
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  const refreshReqRef = useRef(0);
  // Epoch (ms) of the newest optimistic note edit. A refresh that started
  // BEFORE that edit may return pre-edit list state — its notes are skipped
  // (folders/trash still apply).
  const lastEditRef = useRef(0);
  const refreshLists = useCallback(async () => {
    const reqId = ++refreshReqRef.current;
    const startedAt = Date.now();
    try {
      const [fetchedNotes, fetchedFolders, fetchedTrash] = await Promise.all([
        fetchNotes(),
        fetchFolders(),
        fetchTrash(),
      ]);
      // A newer refresh superseded this one — drop the stale response so a
      // slow fetch cannot resurrect old list state.
      if (refreshReqRef.current !== reqId) return null;
      // A local edit happened after this refresh started — the fetched
      // notes may pre-date it. Keep the optimistic state (it IS the newer
      // one); folders and trash still apply.
      if (lastEditRef.current <= startedAt) {
        setNotes(fetchedNotes);
      }
      setFolders(fetchedFolders);
      setTrash(fetchedTrash);
      setDataError('');
      return { fetchedNotes, fetchedFolders, fetchedTrash };
    } catch (err) {
      if (refreshReqRef.current !== reqId) return null;
      const msg = err instanceof Error ? err.message : String(err);
      setDataError(msg);
      console.error('refreshLists failed:', err);
      return null;
    }
  }, []);

  // Initial load — runs once. Settings and lists load in PARALLEL;
  // refreshes afterwards are explicit (creates, deletes, moves) rather
  // than effects keyed on the active note.
  useEffect(() => {
    const t0 = performance.now();
    try {
      performance.mark('folio:init-start');
    } catch {
      // Marks are diagnostics only.
    }
    (async () => {
      let result: Awaited<ReturnType<typeof refreshLists>> = null;
      let fetchedSettings: AppSettings | null = null;
      try {
        const [settingsResult, refreshResult] = await Promise.all([fetchSettings(), refreshLists()]);
        fetchedSettings = settingsResult;
        setSettings(fetchedSettings);
        result = refreshResult;
        if (result && result.fetchedNotes.length > 0) {
          const first = result.fetchedNotes[0];
          if (first) setActiveKey(noteKey(first));
        }
        // C2: the backend's settings generations were both unreadable
        // and fetchSettings fell back to the localStorage mirror —
        // say so once instead of silently continuing on old values.
        if (consumeSettingsRecovery()) {
          showInfoRef.current(
            'Settings Recovered',
            'Your saved settings file was damaged, so Folio restored your settings from its local backup copy. Your notes were not affected.',
          );
        }
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setDataError(msg);
        console.error('initial load failed:', err);
      }
      try {
        performance.mark('folio:data-ready');
      } catch {
        // Marks are diagnostics only.
      }
      const tData = performance.now();
      // Reveal (C5 — frontend-owned): the window starts hidden
      // (tauri.conf) and Rust no longer shows it. Show + focus only
      // once the data is in, the theme for the LOADED settings has
      // been applied, and the zoom invoke has settled — capped at 1 s
      // so a stuck effect can never keep the window hidden (the Rust
      // setup keeps a 5 s backstop besides).
      if (isTauri()) {
        // Same normalization as the theme effect's applied key
        // (`palette || 'forest'`): a raw empty palette here would
        // never match and would burn the full 1 s reveal wait.
        const wantedThemeKey = fetchedSettings
          ? `${fetchedSettings.palette || 'forest'}|${fetchedSettings.theme}|${fetchedSettings.glassiness}`
          : null;
        const deadline = Date.now() + 1000;
        // One frame for the settings commit + effects to flush.
        await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
        while (Date.now() < deadline) {
          const themeReady = wantedThemeKey === null || themeAppliedKeyRef.current === wantedThemeKey;
          if (themeReady && zoomSettledRef.current) break;
          await new Promise((r) => setTimeout(r, 25));
        }
        try {
          const { getCurrentWindow } = await import('@tauri-apps/api/window');
          const win = getCurrentWindow();
          await win.show();
          await win.setFocus();
        } catch {
          // The Rust 5 s backstop still shows the window.
        }
        try {
          performance.mark('folio:revealed');
        } catch {
          // Marks are diagnostics only.
        }
        void appendLog(
          `startup: data ready in ${Math.round(tData - t0)} ms, window revealed at ${Math.round(performance.now() - t0)} ms`,
        );
        // Launch-args catch-up (R10): a .md path from this launch's
        // argv (or stored by the single-instance callback before the
        // listener attached) opens through the same path logic.
        try {
          const args = await takeLaunchArgs();
          const mdArg = args.find((a) => a.toLowerCase().endsWith('.md'));
          if (mdArg) await openLaunchPathRef.current(mdArg);
        } catch {
          // A missed launch path is not worth blocking startup over.
        }
      }
      // Non-blocking follow-ups: the data-directory health probe and the
      // parked-draft recovery scan.
      if (isTauri()) {
        void checkDataHealth()
          .then((health) => {
            if (!health.ok) setHealthProblem(health);
          })
          .catch(() => {});
        try {
          const drafts = await listDrafts();
          const liveNotes = result?.fetchedNotes ?? [];
          const pending = drafts.filter((d) => {
            const note = liveNotes.find((n) => n.fileName === d.fileName);
            // Offer the draft whenever it holds text the note does not.
            // That IS the main crash case: the draft was parked, the app
            // died before the save landed, the disk file is untouched —
            // so contentHash still equals baseHash while the contents
            // differ. Filtering on the hash discarded exactly those
            // drafts. baseHash only says whether the disk ALSO moved
            // since (a conflict), never whether to offer recovery.
            if (!note) return true;
            return note.content !== d.content;
          });
          if (pending.length > 0) setDraftRecoveries(pending);
        } catch {
          // Drafts are a recovery nicety — a failed scan must not block startup.
        }
      }
    })();
  }, [refreshLists]);

  // The editor must always show a note that is INSIDE the current scope
  // (All notes / No folder / a folder / Trash). A scope switch opens the
  // first note of the new scope (or an explicitly requested one — a
  // restored note), and a note that disappears from the scope falls back to
  // the first note still in it.
  const scopeKey =
    selectedFolder === TRASH_SCOPE
      ? TRASH_SCOPE
      : selectedFolder === null
        ? ALL_SCOPE
        : selectedFolder === ''
          ? ROOT_SCOPE
          : selectedFolder;
  const scopeKeyRef = useRef(scopeKey);
  // Set when a specific note must be opened by the next scope switch
  // (restore / duplicate / new note in a folder). Holds a composite
  // note key, like the selection itself.
  const pendingActiveRef = useRef<string | null>(null);

  useEffect(() => {
    const pool = selectedFolder === TRASH_SCOPE ? trash : notes;
    const inScope = notesInScope(pool, scopeKey);
    const scopeChanged = scopeKeyRef.current !== scopeKey;
    scopeKeyRef.current = scopeKey;

    if (scopeChanged) {
      const preferred = pendingActiveRef.current;
      pendingActiveRef.current = null;
      const next =
        preferred && inScope.some((n) => noteKey(n) === preferred)
          ? preferred
          : inScope[0]
            ? noteKey(inScope[0])
            : null;
      if (next !== activeKey) setActiveKey(next);
      return;
    }

    if (!activeKey) {
      // A pending "open this exact note" request only matters for the scope
      // switch it was made for — drop it so it cannot pick a note later.
      pendingActiveRef.current = null;
      return;
    }
    if (!inScope.some((n) => noteKey(n) === activeKey)) {
      setActiveKey(inScope[0] ? noteKey(inScope[0]) : null);
    }
    pendingActiveRef.current = null;
  }, [notes, trash, activeKey, selectedFolder, scopeKey]);

  // The theme key the apply effect last put on screen — the startup
  // reveal (C5) waits until it equals the loaded settings' key.
  const themeAppliedKeyRef = useRef<string | null>(null);

  // Apply the color theme and zoom separately so toggling a palette does
  // not force a WebView zoom call, and dragging the zoom slider does not
  // repaint the entire theme token set.
  useEffect(() => {
    applyTheme(settings.palette || 'forest', settings.theme, settings.glassiness);
    themeAppliedKeyRef.current = `${settings.palette || 'forest'}|${settings.theme}|${settings.glassiness}`;
  }, [settings.palette, settings.theme, settings.glassiness]);

  // ui-bold lives on <html> so portals (modals, context menus) mounted on
  // document.body get bold UI text too.
  useEffect(() => {
    document.documentElement.classList.toggle('ui-bold', settings.uiBold === true);
  }, [settings.uiBold]);

  // The last zoom the native call actually applied. The queue below
  // skips values already on screen (theme changes re-render App with an
  // unchanged zoom) and, when a native call fails, reverts the setting
  // to this value so the label never claims a zoom the window is not
  // showing.
  const lastAppliedZoomRef = useRef<number | null>(null);
  // Zoom-settle tracking for the startup reveal (C5): false while an
  // invoke for the current setting is outstanding, true once the queue
  // has drained (applied, already-applied, or reverted after failure).
  const zoomSettledRef = useRef(false);
  // Coalescing (Revamp3, F1-6/T10): ONE set_window_zoom invoke in
  // flight at a time; values requested while one is running collapse
  // into `zoomWantedRef` — latest wins — so a slider drag can't pile
  // up a backlog of native relayouts behind the pointer.
  const zoomInFlightRef = useRef(false);
  const zoomWantedRef = useRef<number | null>(null);
  const drainZoomQueue = useCallback(async () => {
    if (zoomInFlightRef.current) return;
    zoomInFlightRef.current = true;
    try {
      while (
        zoomWantedRef.current !== null &&
        zoomWantedRef.current !== lastAppliedZoomRef.current
      ) {
        const requested = zoomWantedRef.current;
        const ok = await setWindowZoom(requested);
        if (ok) {
          lastAppliedZoomRef.current = requested;
          continue;
        }
        // Native failure: revert the setting to the applied value
        // (when it is still the value that failed) and stop — the
        // revert re-runs the effect, which marks the zoom settled.
        // When NOTHING has applied yet this session (the first-ever
        // apply failed), revert to 100 instead: otherwise the label
        // would keep claiming a zoom the window never took until the
        // value happened to change again.
        const applied = lastAppliedZoomRef.current;
        if (settingsRef.current.zoom === requested) {
          const reverted = { ...settingsRef.current, zoom: applied ?? 100 };
          settingsRef.current = reverted;
          setSettings(reverted);
          break;
        }
        // The setting has already moved PAST the failed value: a
        // newer zoom sits in zoomWantedRef. Breaking here would
        // strand it — the label claims the new zoom, the window sits
        // at the old one, and nothing retries until the value
        // changes again. Keep draining for the queued value instead;
        // the while condition still ends the drain when the wanted
        // value equals the applied one.
        continue;
      }
    } finally {
      zoomInFlightRef.current = false;
      zoomSettledRef.current = true;
    }
  }, []);
  useEffect(() => {
    if (settings.zoom < 90 || settings.zoom > 150) {
      zoomSettledRef.current = true;
      return;
    }
    zoomWantedRef.current = settings.zoom;
    if (lastAppliedZoomRef.current === settings.zoom) {
      zoomSettledRef.current = true;
      return;
    }
    zoomSettledRef.current = false;
    void drainZoomQueue();
  }, [settings.zoom, drainZoomQueue]);

  const handleUpdateSettings = useCallback(async (newSettings: AppSettings) => {
    // Sync the ref NOW — the zoom keys read settingsRef.current.
    settingsRef.current = newSettings;
    setSettings(newSettings);
    const ok = await persistSettings(newSettings);
    if (!ok) {
      showInfoRef.current(
        'Settings Not Saved',
        'The settings could not be written to disk. They apply for this session and are saved again the next time you change a setting.'
      );
    }
  }, []);

  // Live UI-only update for slider drags; the debounced persist runs after.
  const handlePreviewSettings = useCallback((newSettings: AppSettings) => {
    settingsRef.current = newSettings;
    setSettings(newSettings);
  }, []);

  const flushBeforeClose = useCallback(async () => {
    try {
      await editorControlsRef.current?.flush();
    } catch {
      // A failed flush must not block the window from closing.
    }
    try {
      settingsFlushRef.current?.();
    } catch {
      // Same: closing wins over a lost slider tick.
    }
    try {
      await flushBackup();
    } catch {
      // Same: a backup flush failure must not block the close.
    }
  }, []);

  const handleRequestClose = useCallback(async () => {
    await flushBeforeClose();
    if (isTauri()) {
      const { getCurrentWindow } = await import('@tauri-apps/api/window');
      await getCurrentWindow().close();
    }
  }, [flushBeforeClose]);

  // Alt+F4 / OS close button: Tauri routes the close through here first.
  // preventDefault + flush + destroy, so a save started <500ms before the
  // close is not cut off by the WebView teardown. (destroy needs
  // core:window:allow-destroy in capabilities/default.json.)
  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    let destroyed = false;
    void (async () => {
      try {
        const { getCurrentWindow } = await import('@tauri-apps/api/window');
        unlisten = await getCurrentWindow().onCloseRequested(async (event) => {
          if (destroyed) return;
          event.preventDefault();
          await flushBeforeClose();
          destroyed = true;
          await getCurrentWindow().destroy();
        });
      } catch {
        // Window API unavailable (browser preview) — nothing to hook.
      }
    })();
    return () => {
      unlisten?.();
    };
  }, [flushBeforeClose]);

  // Open a .md path handed to the app (single-instance event or the
  // take_launch_args startup catch-up): resolve it against the loaded
  // notes, refreshing once if it isn't there yet, and open the match —
  // switching scope when the note lives outside the current one.
  const openLaunchPath = useCallback(
    async (mdArg: string) => {
      const segments = mdArg.split(/[\\/]/).filter(Boolean);
      const base = segments[segments.length - 1] ?? '';
      // The folder the file actually lives in, when the path has
      // one — disambiguates duplicate bare names across folders.
      const parentName = segments.length >= 2 ? segments[segments.length - 2] : undefined;
      const wanted = base.normalize('NFC').toLowerCase();
      const pickMatch = (pool: Note[]): Note | undefined => {
        const matches = pool.filter(
          (n) => n.fileName.normalize('NFC').toLowerCase() === wanted,
        );
        if (matches.length <= 1) return matches[0];
        if (parentName !== undefined) {
          const wantedFolder = parentName.normalize('NFC').toLowerCase();
          const byFolder = matches.find((n) => {
            // Root notes sit directly in Notes/, so their parent
            // segment is the Notes folder itself, not a subfolder.
            const folder = (n.folder || '').normalize('NFC').toLowerCase();
            return folder === wantedFolder || (wantedFolder === 'notes' && folder === '');
          });
          if (byFolder) return byFolder;
        }
        return matches[0];
      };
      let match = pickMatch(notesRef.current);
      if (!match) {
        // The file may have appeared since the list was loaded —
        // or this launch raced the initial fetch. Refresh once
        // and retry before giving up.
        const result = await refreshLists();
        match = pickMatch(result?.fetchedNotes ?? notesRef.current);
      }
      if (!match) return;
      const scope = selectedFolderRef.current;
      const inScope =
        scope === null || (scope === '' ? !match.folder : match.folder === scope);
      if (scope === TRASH_SCOPE || !inScope) setSelectedFolder(null);
      pendingActiveRef.current = noteKey(match);
      setActiveKey(noteKey(match));
    },
    [refreshLists],
  );
  openLaunchPathRef.current = openLaunchPath;

  // Backend events: `notes-changed` (the data dir changed on disk —
  // debounced refresh; the editor's dirty guards protect unsaved text)
  // and `single-instance` (a second launch passed a .md path — open it).
  useEffect(() => {
    if (!isTauri()) return;
    let unlistenNotes: (() => void) | undefined;
    let unlistenSingle: (() => void) | undefined;
    let debounce: ReturnType<typeof setTimeout> | null = null;
    void (async () => {
      try {
        const { listen } = await import('@tauri-apps/api/event');
        unlistenNotes = await listen<{ paths?: string[] }>('notes-changed', (event) => {
          // An EMPTY paths array is the watcher's periodic
          // reconciliation tick (R11): treat it as a full refresh,
          // exactly like a change event — the debounced refreshLists
          // below is the full refresh either way.
          void event.payload?.paths;
          if (debounce) clearTimeout(debounce);
          debounce = setTimeout(() => {
            void refreshLists();
          }, 700);
        });
        unlistenSingle = await listen<{ args: string[]; cwd: string }>('single-instance', (event) => {
          const args = event.payload?.args ?? [];
          const mdArg = args.find((a) => typeof a === 'string' && a.toLowerCase().endsWith('.md'));
          if (mdArg) void openLaunchPath(mdArg);
        });
      } catch {
        // Event API unavailable — the app simply runs without live refresh.
      }
    })();
    return () => {
      unlistenNotes?.();
      unlistenSingle?.();
      if (debounce) clearTimeout(debounce);
    };
  }, [refreshLists, openLaunchPath]);

  // Global browser-menu suppression (app ships its own menus).
  useEffect(() => {
    const killBrowserMenu = (e: MouseEvent) => e.preventDefault();
    document.addEventListener('contextmenu', killBrowserMenu);
    return () => document.removeEventListener('contextmenu', killBrowserMenu);
  }, []);

  useEffect(() => {
    const handleOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      // The portal menu lives outside sortMenuRef, so check both.
      if (
        sortMenuRef.current && !sortMenuRef.current.contains(target) &&
        !(sortPortalRef.current && sortPortalRef.current.contains(target))
      ) {
        setIsSortMenuOpen(false);
      }
    };
    if (isSortMenuOpen) window.addEventListener('mousedown', handleOutside);
    return () => window.removeEventListener('mousedown', handleOutside);
  }, [isSortMenuOpen]);

  // Sort menu keyboard support runs on the shared useMenuKeys engine
  // (K1: focus-in, arrows + wrap, Home/End, typeahead, Escape layering
  // with focus return, Tab closes) — the same engine as the context
  // menus, so every menu in the app behaves identically.
  const { onKeyDown: handleSortMenuKeyDown } = useMenuKeys({
    menuRef: sortPortalRef,
    open: isSortMenuOpen,
    onClose: () => setIsSortMenuOpen(false),
    returnFocusRef: sortButtonRef,
  });

  // Measure the sort button and clamp the portal menu inside the viewport.
  // Re-measured on open (and on resize while open) so the menu never hangs
  // off the bottom edge and "Oldest" is never clipped.
  useLayoutEffect(() => {
    if (!isSortMenuOpen || !sortButtonRef.current) {
      setSortMenuPos(null);
      return;
    }
    const measure = () => {
      const btn = sortButtonRef.current;
      if (!btn) return;
      const rect = btn.getBoundingClientRect();
      const menuW = 144; // w-36
      // 4 sort options + padding, with headroom for long labels.
      const menuH = 168;
      const x = Math.max(8, Math.min(rect.right - menuW, window.innerWidth - menuW - 8));
      const y = Math.max(8, Math.min(rect.bottom + 8, window.innerHeight - menuH - 8));
      setSortMenuPos({ x, y });
    };
    measure();
    window.addEventListener('resize', measure);
    return () => window.removeEventListener('resize', measure);
  }, [isSortMenuOpen]);

  // The visible-list computation, parameterized by query so callers
  // that must not lag the debounce (arrow-key navigation, like
  // handleSearchEnter) can compute the list the CURRENT query
  // produces. The rendered list uses the debounced query.
  const computeFilteredNotes = useCallback(
    (query: string): Note[] => {
      const searching = query.trim().length > 0;
      // A malformed date makes Date.parse return NaN and breaks .sort().
      const timeOf = (d: string) => {
        const t = Date.parse(d);
        return Number.isFinite(t) ? t : 0;
      };
      // Decorate once: times and (for A–Z) titles are computed per note, not
      // per comparison — stripping Markdown inside the comparator is
      // O(n log n) stripping work on every keystroke and save.
      const decorate = (pool: Note[]) =>
        pool.map((n) => ({
          note: n,
          created: timeOf(n.createdAt),
          modified: timeOf(n.modifiedAt),
          title: sortMode === 'az' ? getNoteDisplay(n.content).title.toLowerCase() : '',
        }));

      if (selectedFolder === TRASH_SCOPE) {
        // While a query is active the list is relevance-ranked (search.ts).
        if (searching) return searchNotes([...trash], query);
        const decorated = decorate([...trash]);
        decorated.sort((a, b) => b.modified - a.modified || a.note.fileName.localeCompare(b.note.fileName));
        return decorated.map((d) => d.note);
      }

      let result = [...notes];
      if (selectedFolder === '') {
        result = result.filter((n) => !n.folder || n.folder === '');
      } else if (selectedFolder !== null) {
        result = result.filter((n) => n.folder === selectedFolder);
      }
      if (searching) return searchNotes(result, query);
      const decorated = decorate(result);
      decorated.sort((a, b) => {
        if (a.note.pinned && !b.note.pinned) return -1;
        if (!a.note.pinned && b.note.pinned) return 1;
        if (sortMode === 'created') return b.created - a.created || a.note.fileName.localeCompare(b.note.fileName);
        if (sortMode === 'newest') return b.modified - a.modified || a.note.fileName.localeCompare(b.note.fileName);
        if (sortMode === 'oldest') return a.modified - b.modified || a.note.fileName.localeCompare(b.note.fileName);
        return a.title.localeCompare(b.title) || b.note.createdAt.localeCompare(a.note.createdAt);
      });
      return decorated.map((d) => d.note);
    },
    [notes, trash, selectedFolder, sortMode]
  );

  const filteredNotes = useMemo(
    () => computeFilteredNotes(debouncedQuery),
    [computeFilteredNotes, debouncedQuery]
  );

  const activeNote = useMemo(() => {
    if (!activeKey) return null;
    if (selectedFolder === TRASH_SCOPE) {
      return trash.find((n) => noteKey(n) === activeKey) || null;
    }
    return notes.find((n) => noteKey(n) === activeKey) || null;
  }, [notes, trash, activeKey, selectedFolder]);

  const totalNotesCount = notes.length;
  const unfiledNotesCount = notes.filter((n) => !n.folder || n.folder === '').length;
  const isTrashScope = selectedFolder === TRASH_SCOPE;
  // The banner names the failed note by its title when it is still in the
  // list, and by file name when it is not.
  const failedSaveNote = failedSave ? notes.find((n) => n.fileName === failedSave.fileName) : undefined;
  const failedSaveLabel = failedSave
    ? failedSaveNote
      ? getNoteDisplay(failedSaveNote.content).title
      : failedSave.fileName
    : '';

  const handleNewNote = useCallback(async () => {
    try {
      const scope = selectedFolderRef.current;
      // Notes created while browsing "All notes" or Trash still go to the
      // root, but the view must NOT jump to "No folder" when the user is
      // just browsing everything.
      const targetFolder = scope === null || scope === TRASH_SCOPE ? '' : scope;
      const newNote = await createNote('', targetFolder);
      setNotes((prev) => [newNote, ...prev]);
      setActiveKey(noteKey(newNote));
      // When the scope changes to the target folder, the scope effect opens
      // the first note of that scope — make sure it is the note that was
      // just created.
      pendingActiveRef.current = noteKey(newNote);
      if (scope === TRASH_SCOPE) {
        setSelectedFolder(null);
      } else if (targetFolder) {
        setSelectedFolder(targetFolder);
      }
      void refreshLists();
    } catch (err) {
      showInfoRef.current('New Note Failed', err instanceof Error ? err.message : 'Could not create a new note.');
    }
  }, [refreshLists]);

  const handleDuplicateNote = useCallback(
    async (fileName: string) => {
      try {
        const target = notesRef.current.find((n) => n.fileName === fileName);
        if (!target) return;
        const duplicated = await duplicateNote(target);
        setNotes((prev) => [duplicated, ...prev]);
        setActiveKey(noteKey(duplicated));
        pendingActiveRef.current = noteKey(duplicated);
        // Follow the copy into its folder instead of snapping the view.
        const scopeNow = selectedFolderRef.current;
        if (duplicated.folder && scopeNow !== duplicated.folder) setSelectedFolder(duplicated.folder);
        void refreshLists();
      } catch (err) {
        showInfoRef.current('Duplicate Failed', err instanceof Error ? err.message : 'Could not duplicate that note.');
      }
    },
    [refreshLists]
  );

  const showInfo = useCallback((title: string, message: string) => {
    setConfirmDialog({
      isOpen: true,
      type: 'info',
      title,
      message,
      confirmLabel: 'OK',
      isDestructive: false,
    });
  }, []);

  const showInfoRef = useRef(showInfo);
  showInfoRef.current = showInfo;

  const handleExportNote = useCallback(
    async (fileName: string) => {
      try {
        const path = await exportNote(fileName);
        showInfo('Note Exported', `Saved a copy to:\n${path}`);
      } catch (err) {
        showInfo('Export Failed', err instanceof Error ? err.message : 'Could not export that note.');
      }
    },
    [showInfo]
  );

  const handleExportAll = useCallback(async () => {
    try {
      const msg = await exportAllNotes();
      showInfo('All Notes Exported', msg);
    } catch (err) {
      showInfo('Export Failed', err instanceof Error ? err.message : 'Could not export notes.');
    }
  }, [showInfo]);

  // Optimistic save — the UI never loses text, the disk write is reported
  // separately. Resolves with the typed outcome: the new content hash on
  // success, or the backend's error kind (conflict / not_found / …) so
  // the editor can show its conflict and orphan banners.
  const handleSaveContent = useCallback(
    async (
      fileName: string,
      content: string,
      expectedHash?: string | null,
    ): Promise<{ ok: boolean; error?: string; kind?: string; hash?: string }> => {
      // The editor's save API is name-based; resolve WHICH note (of a
      // possible same-named pair) it means: the keyed (open) note when
      // its name matches, else the first name match.
      const target =
        notesRef.current.find((n) => n.fileName === fileName && noteKey(n) === activeKeyRef.current) ??
        notesRef.current.find((n) => n.fileName === fileName);
      const folder = target?.folder ?? '';
      const targetKey = target ? noteKey(target) : null;
      const isTarget = (n: Note) =>
        targetKey !== null ? noteKey(n) === targetKey : n.fileName === fileName;
      // Whether the note is still on screen decides who reports a failure:
      // the editor shows its own status for the open note, so the app only
      // records failures for a save that finished after the user moved on
      // (a switch flush the editor has already forgotten). Captured now,
      // not when the write resolves — by then the user may have switched
      // back, and the failure would be misattributed to the open note.
      const wasActiveAtCall = fileName === activeFileNameRef.current;
      lastEditRef.current = Date.now();
      setNotes((prev) =>
        prev.map((n) => (isTarget(n) ? { ...n, content, modifiedAt: new Date().toISOString() } : n))
      );
      try {
        const hash = await saveNote(fileName, content, expectedHash ?? null, folder);
        // Apply the returned hash only when the note still holds the
        // exact content this save wrote. Saves for one note can resolve
        // out of order; stamping an older save's hash onto newer
        // content would make the next save present a stale
        // expectedHash and earn a spurious conflict.
        setNotes((prev) =>
          prev.map((n) =>
            isTarget(n) && n.content === content ? { ...n, contentHash: hash } : n,
          ),
        );
        setFailedSave((prev) => (prev && prev.fileName === fileName ? null : prev));
        return { ok: true, hash };
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        if (!wasActiveAtCall || fileName !== activeFileNameRef.current) {
          setFailedSave({ fileName, error: message || 'The disk write failed.', kind: errorKind(err) });
        }
        return { ok: false, error: message, kind: errorKind(err) };
      }
    },
    []
  );

  const handleRetryFailedSave = useCallback(async () => {
    if (!failedSave) return;
    const note = notesRef.current.find((n) => n.fileName === failedSave.fileName);
    // The note is gone (deleted since the failure) — nothing to retry.
    if (!note) {
      setFailedSave(null);
      return;
    }
    // Never retry blind: the write goes through the same hash check as
    // any save, presenting the hash the note's content is based on. A
    // failure that was a conflict (the file changed outside Folio)
    // fails the same way again — handleSaveContent's failure path
    // re-arms this banner with the fresh error and kind — instead of
    // silently overwriting the on-disk change; a transient failure
    // whose file is untouched simply succeeds.
    await handleSaveContent(note.fileName, note.content, note.contentHash);
  }, [failedSave, handleSaveContent]);

  // Repair a note whose file name is invalid or duplicated: the backend
  // renames it to a safe unique name; refresh and open it under the new
  // name.
  const handleRepairNote = useCallback(
    async (fileName: string, folder: string) => {
      try {
        const newName = await repairNoteName(fileName, folder);
        const result = await refreshLists();
        const pool = result?.fetchedNotes ?? notesRef.current;
        const repaired = pool.find((n) => n.fileName === newName && (n.folder || '') === folder);
        if (repaired) {
          pendingActiveRef.current = noteKey(repaired);
          setActiveKey(noteKey(repaired));
        }
      } catch (err) {
        showInfoRef.current(
          'Repair Failed',
          err instanceof Error ? err.message : 'Could not repair that note name.',
        );
      }
    },
    [refreshLists],
  );

  // The editor's Save-a-copy (conflict / orphan banners) created a note:
  // put it in the list and open it.
  const handleEditorNoteCreated = useCallback(
    (created: Note) => {
      setNotes((prev) => [created, ...prev.filter((n) => noteKey(n) !== noteKey(created))]);
      pendingActiveRef.current = noteKey(created);
      setActiveKey(noteKey(created));
      void refreshLists();
    },
    [refreshLists],
  );

  // Draft recovery: Restore opens the note and adopts the draft into the
  // editor (which marks it dirty and saves it); a draft whose note is
  // gone becomes a new note with the draft's text. Dismiss drops it.
  const doRestoreDraft = useCallback((draft: DraftEntry) => {
    setDraftRecoveries((prev) =>
      prev.filter((d) => !(d.fileName === draft.fileName && d.folder === draft.folder)),
    );
    const note = notesRef.current.find(
      (n) => n.fileName === draft.fileName && (n.folder || '') === (draft.folder || ''),
    );
    if (note) {
      // Same scope rule as the quick switcher: when the note lives
      // outside the current scope, switch to All notes — otherwise the
      // scope effect immediately yanks the editor back to the scope's
      // first note and the pending adopt stays armed to fire later,
      // uninvited, whenever the user opens that note by hand.
      const scope = selectedFolderRef.current;
      const inScope = scope === null || (scope === '' ? !note.folder : note.folder === scope);
      if (scope === TRASH_SCOPE || !inScope) setSelectedFolder(null);
      pendingActiveRef.current = noteKey(note);
      if (activeKeyRef.current === noteKey(note)) {
        editorControlsRef.current?.adoptDraft(note.folder || '', note.fileName, draft.content);
      } else {
        pendingAdoptRef.current = {
          folder: note.folder || '',
          fileName: note.fileName,
          content: draft.content,
        };
        setActiveKey(noteKey(note));
      }
      return;
    }
    void (async () => {
      try {
        const created = await createNote(draft.content, draft.folder ?? '');
        await clearDraftNote(draft.fileName, draft.folder ?? '', draft.contentHash ?? null);
        setNotes((prev) => [created, ...prev]);
        pendingActiveRef.current = noteKey(created);
        setActiveKey(noteKey(created));
      } catch (err) {
        showInfoRef.current(
          'Restore Failed',
          err instanceof Error ? err.message : 'Could not restore that draft.',
        );
      }
    })();
  }, []);

  // A draft restore waiting on the user's confirmation (F1-9): armed
  // when the note's file ALSO changed on disk after the draft was
  // parked (baseHash no longer matches), so adopting the draft would
  // silently overwrite the external change.
  const pendingDraftRestoreRef = useRef<DraftEntry | null>(null);
  const handleRestoreDraft = useCallback(
    (draft: DraftEntry) => {
      const note = notesRef.current.find(
        (n) => n.fileName === draft.fileName && (n.folder || '') === (draft.folder || ''),
      );
      if (note && draft.baseHash && note.contentHash !== draft.baseHash) {
        pendingDraftRestoreRef.current = draft;
        setConfirmDialog({
          isOpen: true,
          type: 'info',
          title: 'File Changed on Disk',
          message: `"${getNoteDisplay(note.content).title}" also changed on disk after this unsaved text was parked. Restoring replaces the file's current text with the recovered text.`,
          confirmLabel: 'Restore anyway',
          isDestructive: false,
        });
        return;
      }
      doRestoreDraft(draft);
    },
    [doRestoreDraft],
  );

  const handleDismissDraft = useCallback((draft: DraftEntry) => {
    setDraftRecoveries((prev) =>
      prev.filter((d) => !(d.fileName === draft.fileName && d.folder === draft.folder)),
    );
    // Guarded clear with the draft's own content hash when the backend
    // provided one (C3): the dismiss deletes exactly this draft.
    void clearDraftNote(draft.fileName, draft.folder ?? '', draft.contentHash ?? null).catch(() => {});
  }, []);

  // Once the recovery target note is the open one, hand its draft to the
  // editor. (The editor's own effects flush before this parent effect.)
  useEffect(() => {
    const pending = pendingAdoptRef.current;
    if (pending && activeFileName === pending.fileName) {
      pendingAdoptRef.current = null;
      editorControlsRef.current?.adoptDraft(pending.folder, pending.fileName, pending.content);
    }
  }, [activeFileName]);

  // Quick switcher pick: open the note, switching to All notes when it
  // lives outside the current scope.
  const handleQuickOpenNote = useCallback((note: Note) => {
    setIsQuickSwitcherOpen(false);
    const scope = selectedFolderRef.current;
    const inScope = scope === null || (scope === '' ? !note.folder : note.folder === scope);
    if (scope === TRASH_SCOPE || !inScope) setSelectedFolder(null);
    pendingActiveRef.current = noteKey(note);
    setActiveKey(noteKey(note));
  }, []);

  // The delete / restore / empty handlers REPORT whether they succeeded.
  // The confirm dialog needs to know: it must stay open when the action
  // failed, so the user can read why.
  // Resolve a note in a pool by its COMPOSITE key when the caller
  // threaded the folder through (the context menu does): same-named
  // notes in different folders are different notes, and a bare-name
  // lookup can act on the wrong copy. Without a folder, prefer the
  // copy the user is looking at (the active note — the editor's
  // callers target it), then fall back to the first bare-name match.
  const resolveNoteByName = useCallback(
    (pool: Note[], fileName: string, folder?: string): Note | undefined => {
      if (folder !== undefined) {
        const key = noteKey({ folder, fileName });
        return pool.find((n) => noteKey(n) === key);
      }
      return (
        pool.find((n) => n.fileName === fileName && noteKey(n) === activeKeyRef.current) ??
        pool.find((n) => n.fileName === fileName)
      );
    },
    []
  );

  const handleDeleteNote = useCallback(
    async (fileName: string, folder?: string): Promise<boolean> => {
      try {
        const ok = await deleteNote(fileName);
        if (!ok) {
          showInfoRef.current('Delete Failed', 'Could not move that note to Trash.');
          return false;
        }
        const current = notesRef.current;
        const scope = selectedFolderRef.current;
        // Stay inside the visible scope: the note next to the deleted one
        // in the FULL list may live in another folder, and the scope effect
        // would then yank the editor to the scope's first note instead of
        // the neighbour.
        const inScope = (n: Note) =>
          scope === null ||
          (scope === '' ? !n.folder || n.folder === '' : n.folder === scope);
        const scoped = current.filter(inScope);
        const deletedNote = resolveNoteByName(scoped, fileName, folder);
        const deletedIndex = deletedNote ? scoped.indexOf(deletedNote) : -1;
        // Remove only the deleted copy (composite key): a same-named
        // note in another folder stays in the list.
        const next = deletedNote
          ? current.filter((n) => noteKey(n) !== noteKey(deletedNote))
          : current.filter((n) => n.fileName !== fileName);
        setNotes(next);
        // The editor's per-note maps for the deleted note are dead
        // weight now (F1-7) — prune them if the editor exposes it.
        if (deletedNote) {
          editorControlsRef.current?.pruneNotes?.([noteKey(deletedNote)]);
        }
        setFailedSave((prev) => (prev && prev.fileName === fileName ? null : prev));
        if (deletedNote && activeKeyRef.current === noteKey(deletedNote)) {
          // Stay next to the deleted note instead of jumping to the top of
          // the list.
          const scopedNext = next.filter(inScope);
          const adjacent = scopedNext[deletedIndex] ?? scopedNext[deletedIndex - 1] ?? null;
          setActiveKey(adjacent ? noteKey(adjacent) : null);
        }
        void refreshLists();
        return true;
      } catch (err) {
        showInfoRef.current('Delete Failed', err instanceof Error ? err.message : 'Could not move that note to Trash.');
        return false;
      }
    },
    [refreshLists, resolveNoteByName]
  );

  const handleRestoreNote = useCallback(
    async (fileName: string, folder?: string): Promise<boolean> => {
      try {
        const ok = await restoreNote(fileName);
        if (!ok) {
          showInfoRef.current('Restore Failed', 'Could not restore that note.');
          return false;
        }
        const restored = resolveNoteByName(trashRef.current, fileName, folder);
        setTrash((prev) =>
          restored
            ? prev.filter((n) => noteKey(n) !== noteKey(restored))
            : prev.filter((n) => n.fileName !== fileName),
        );
        if (restored) {
          setNotes((prev) => [restored, ...prev]);
          setActiveKey(noteKey(restored));
          // The scope may change to the restored note's folder — make sure
          // the scope effect opens THAT note, not the first one in the
          // folder.
          pendingActiveRef.current = noteKey(restored);
          // Restored notes land in their original folder; a root note
          // belongs to the "No folder" scope (empty string), not "All notes".
          setSelectedFolder(restored.folder || '');
        }
        void refreshLists();
        return true;
      } catch (err) {
        showInfoRef.current('Restore Failed', err instanceof Error ? err.message : 'Could not restore that note (a note with the same name may already exist).');
        return false;
      }
    },
    [refreshLists, resolveNoteByName]
  );

  const handleDeleteForever = useCallback(async (fileName: string, folder?: string): Promise<boolean> => {
    try {
      const ok = await deleteNotePermanent(fileName);
      if (!ok) {
        showInfoRef.current('Delete Failed', 'Could not delete that note forever.');
        return false;
      }
      const foreverTarget = resolveNoteByName(trashRef.current, fileName, folder);
      setTrash((prev) =>
        foreverTarget
          ? prev.filter((n) => noteKey(n) !== noteKey(foreverTarget))
          : prev.filter((n) => n.fileName !== fileName),
      );
      editorControlsRef.current?.pruneNotes?.(
        foreverTarget
          ? [noteKey(foreverTarget)]
          : trashRef.current.filter((n) => n.fileName === fileName).map((n) => noteKey(n)),
      );
      if (foreverTarget && activeKeyRef.current === noteKey(foreverTarget)) {
        const pool = selectedFolderRef.current === TRASH_SCOPE ? trashRef.current : notesRef.current;
        const next = pool.find((n) => noteKey(n) !== noteKey(foreverTarget));
        setActiveKey(next ? noteKey(next) : null);
      } else if (!foreverTarget && activeFileNameRef.current === fileName) {
        const pool = selectedFolderRef.current === TRASH_SCOPE ? trashRef.current : notesRef.current;
        const next = pool.find((n) => n.fileName !== fileName);
        setActiveKey(next ? noteKey(next) : null);
      }
      return true;
    } catch (err) {
      showInfoRef.current('Delete Failed', err instanceof Error ? err.message : 'Could not delete that note forever.');
      return false;
    }
  }, [resolveNoteByName]);

  const handleEmptyTrash = useCallback(async (): Promise<boolean> => {
    try {
      const ok = await emptyTrash();
      if (!ok) {
        showInfoRef.current('Empty Trash Failed', 'Could not empty the Trash.');
        return false;
      }
      editorControlsRef.current?.pruneNotes?.(trashRef.current.map((n) => noteKey(n)));
      setTrash([]);
      if (activeKeyRef.current && trashRef.current.some((n) => noteKey(n) === activeKeyRef.current)) {
        const first = notesRef.current[0];
        setActiveKey(first ? noteKey(first) : null);
        setSelectedFolder(null);
      }
      return true;
    } catch (err) {
      showInfoRef.current('Empty Trash Failed', err instanceof Error ? err.message : 'Could not empty the Trash.');
      return false;
    }
  }, []);

  // "Delete forever" from the Trash context menu goes through the same
  // confirmation as the Trash banner — one click must not destroy a note
  // permanently with no way back.
  const handleRequestDeleteForever = useCallback((fileName: string, folder?: string) => {
    // The snippet quotes the note being confirmed — resolve it by the
    // composite key, or the dialog can describe a same-named copy in
    // another folder while this copy is the one destroyed.
    const target = resolveNoteByName(trashRef.current, fileName, folder);
    const firstLine = target ? (target.content.split('\n')[0] ?? '').trim() : '';
    const snippet = firstLine ? (firstLine.length > 32 ? firstLine.slice(0, 32) + '...' : firstLine) : 'this note';
    setConfirmDialog({
      isOpen: true,
      type: 'delete-forever',
      title: 'Delete Forever',
      message: `Permanently delete "${snippet}"? This cannot be undone.`,
      confirmLabel: 'Delete Forever',
      isDestructive: true,
      targetFileName: fileName,
      targetFolder: folder,
    });
  }, [resolveNoteByName]);

  const handleRequestDeleteNote = useCallback(
    (fileName: string, folder?: string) => {
      const target = resolveNoteByName(notesRef.current, fileName, folder);
      const firstLine = target ? (target.content.split('\n')[0] ?? '').trim() : '';
      const snippet = firstLine || 'this note';
      setConfirmDialog({
        isOpen: true,
        type: 'delete-note',
        title: 'Move to Trash',
        message: `Move "${snippet.length > 32 ? snippet.slice(0, 32) + '...' : snippet}" to Trash? You can restore it from Trash later.`,
        confirmLabel: 'Move to Trash',
        isDestructive: true,
        targetFileName: fileName,
        targetFolder: folder,
      });
    },
    [resolveNoteByName]
  );

  const handleMoveSingleNote = useCallback(
    async (fileName: string, targetFolder: string, sourceFolder?: string) => {
      try {
        const ok = await moveNotes([fileName], targetFolder);
        if (ok) {
          // Optimistic edit: bump the epoch so a refresh that started
          // before the move can't resurrect the old folder (F1-8).
          lastEditRef.current = Date.now();
          // Match the moved note by its COMPOSITE key (F1-10): the
          // context menu threads the note's current folder through,
          // and the editor's menu targets the open note — a bare-name
          // match would jump BOTH same-named copies in the list while
          // the backend moved only one file.
          let targetKey: string | null = null;
          if (sourceFolder !== undefined) {
            targetKey = noteKey({ folder: sourceFolder, fileName });
          } else {
            const activeMatch = notesRef.current.find(
              (n) => n.fileName === fileName && noteKey(n) === activeKeyRef.current,
            );
            if (activeMatch) targetKey = noteKey(activeMatch);
          }
          setNotes((prev) =>
            prev.map((n) =>
              (targetKey !== null ? noteKey(n) === targetKey : n.fileName === fileName)
                ? { ...n, folder: targetFolder, modifiedAt: new Date().toISOString() }
                : n,
            ),
          );
        }
      } catch (err) {
        showInfoRef.current('Move Failed', err instanceof Error ? err.message : 'Could not move that note.');
      }
      void refreshLists();
    },
    [refreshLists]
  );

  const handlePinToggle = useCallback(async (fileName: string) => {
    // Act on the KEYED note (F1-4): callers pass a bare file name, but
    // the pin belongs to one specific copy — the open note when its
    // name matches (the editor's pin button and the context menu both
    // target the note that is, or was just made, active).
    const current =
      notesRef.current.find((n) => n.fileName === fileName && noteKey(n) === activeKeyRef.current) ??
      notesRef.current.find((n) => n.fileName === fileName);
    if (!current) return;
    const next = !current.pinned;
    const key = noteKey(current);
    try {
      const ok = await togglePinNote(fileName, next, current.folder || '');
      if (ok) {
        // Optimistic edit: same refresh guard as the save path (F1-8).
        lastEditRef.current = Date.now();
        setNotes((prev) => prev.map((n) => (noteKey(n) === key ? { ...n, pinned: next } : n)));
      } else {
        showInfoRef.current('Pin Failed', 'Could not update that note.');
      }
    } catch (err) {
      showInfoRef.current('Pin Failed', err instanceof Error ? err.message : 'Could not pin that note.');
    }
  }, []);

  const handleCreateFolder = useCallback(
    async (folderName: string): Promise<{ ok: boolean; error?: string }> => {
      // Windows folders are case-insensitive: "work" next to "Work" is the
      // same directory, but the backend's registry check is case-sensitive,
      // so it would register both and the panel would show two rows for one
      // folder. An exact-case repeat stays idempotent (backend Ok(true) —
      // the folder is just selected).
      const clean = folderName.trim();
      if (
        clean &&
        foldersRef.current.some(
          (f) => f.name.toLowerCase() === clean.toLowerCase() && f.name !== clean
        )
      ) {
        return { ok: false, error: 'A folder with that name already exists.' };
      }
      try {
        const result = await createFolder(folderName);
        if (!result.ok) return result;
        setFolders(await fetchFolders());
        setSelectedFolder(result.name ?? folderName.trim());
        setIsFolderPanelOpen(true);
        return { ok: true };
      } catch (err) {
        // never let a thrown error escape as an unhandled rejection
        // — the panel shows the reason instead.
        return { ok: false, error: err instanceof Error ? err.message : 'Could not create that folder.' };
      }
    },
    []
  );

  const handleRenameFolder = useCallback((oldName: string) => {
    setConfirmDialog({
      isOpen: true,
      type: 'rename-folder',
      title: 'Rename Folder',
      message: `Enter a new name for "${oldName}":`,
      confirmLabel: 'Save Name',
      isDestructive: false,
      targetFolder: oldName,
      initialValue: oldName,
    });
  }, []);

  const handleDeleteFolder = useCallback((folderName: string) => {
    setConfirmDialog({
      isOpen: true,
      type: 'delete-folder',
      title: 'Delete Folder',
      message: `Delete folder "${folderName}"? Notes inside will be moved to No folder.`,
      confirmLabel: 'Delete Folder',
      isDestructive: true,
      targetFolder: folderName,
    });
  }, []);

  const handleConfirmAction = useCallback(
    async (inputValue?: string) => {
      if (confirmDialog.type === 'info') {
        // An armed draft-restore confirmation (F1-9) rides the info
        // dialog: confirming runs the restore, cancelling (the
        // dialog's onCancel) disarms it without touching the draft.
        const pendingDraft = pendingDraftRestoreRef.current;
        pendingDraftRestoreRef.current = null;
        setConfirmDialog((prev) => ({ ...prev, isOpen: false }));
        if (pendingDraft) doRestoreDraft(pendingDraft);
        return;
      }
      // `raised` tracks that a failure message is on screen. The dialog
      // only closes when the action succeeded — a failure must stay visible
      // so the user can read why. renameFolder / deleteFolder throw with
      // the real backend reason, so they are caught here.
      let raised = false;
      const fail = (title: string, message: string) => {
        raised = true;
        showInfoRef.current(title, message);
      };
      try {
        if (confirmDialog.type === 'delete-folder' && confirmDialog.targetFolder) {
          const folderName = confirmDialog.targetFolder;
          const ok = await deleteFolder(folderName, false);
          if (ok) {
            setNotes((prev) => prev.map((n) => (n.folder === folderName ? { ...n, folder: '' } : n)));
            setFolders(await fetchFolders());
            if (selectedFolderRef.current === folderName) setSelectedFolder(null);
            void refreshLists();
          } else {
            fail('Delete Folder Failed', 'Could not delete that folder.');
          }
        } else if (confirmDialog.type === 'rename-folder' && confirmDialog.targetFolder && inputValue) {
          const oldName = confirmDialog.targetFolder;
          const newName = inputValue.trim();
          if (newName && newName !== oldName) {
            const ok = await renameFolder(oldName, newName);
            if (ok) {
              setNotes((prev) => prev.map((n) => (n.folder === oldName ? { ...n, folder: newName } : n)));
              setFolders(await fetchFolders());
              if (selectedFolderRef.current === oldName) setSelectedFolder(newName);
              void refreshLists();
            } else {
              fail('Rename Failed', 'Could not rename that folder.');
            }
          }
        } else if (confirmDialog.type === 'delete-note' && confirmDialog.targetFileName) {
          const ok = await handleDeleteNote(confirmDialog.targetFileName, confirmDialog.targetFolder);
          if (!ok) raised = true;
        } else if (confirmDialog.type === 'delete-forever' && confirmDialog.targetFileName) {
          const ok = await handleDeleteForever(confirmDialog.targetFileName, confirmDialog.targetFolder);
          if (!ok) raised = true;
        } else if (confirmDialog.type === 'empty-trash') {
          const ok = await handleEmptyTrash();
          if (!ok) raised = true;
        }
      } catch (err) {
        fail(
          'Action Failed',
          err instanceof Error ? err.message : 'The action could not be completed.'
        );
      } finally {
        // Only close the dialog when it did not turn into an error message.
        if (!raised) setConfirmDialog((prev) => ({ ...prev, isOpen: false }));
      }
    },
    [confirmDialog, handleDeleteNote, handleDeleteForever, handleEmptyTrash, refreshLists, doRestoreDraft]
  );

  // Single selection only — clicking a note just opens it.
  const handleSelectNote = useCallback((note: Note) => {
    setActiveKey(noteKey(note));
  }, []);

  const handleDragStart = useCallback(
    (e: React.DragEvent, note: Note) => {
      e.dataTransfer.setData('application/json', JSON.stringify([note.fileName]));
      e.dataTransfer.effectAllowed = 'move';
    },
    []
  );

  const handleDropOnFolder = useCallback(
    async (targetFolder: string, droppedFileNames: string[]) => {
      const notesByName = new Map(notesRef.current.map((n) => [n.fileName, n]));
      const toMove = droppedFileNames.filter((f) => {
        const note = notesByName.get(f);
        return note && (note.folder || '') !== targetFolder;
      });
      if (toMove.length === 0) return;
      // The optimistic update moves exactly the notes the filter
      // resolved (composite keys) — not every same-named copy.
      const toMoveKeys = new Set(
        toMove
          .map((f) => notesByName.get(f))
          .filter((n): n is Note => !!n)
          .map((n) => noteKey(n)),
      );
      try {
        const ok = await moveNotes(toMove, targetFolder);
        if (ok) {
          lastEditRef.current = Date.now();
          setNotes((prev) =>
            prev.map((n) =>
              toMoveKeys.has(noteKey(n))
                ? { ...n, folder: targetFolder, modifiedAt: new Date().toISOString() }
                : n
            )
          );
        }
      } catch (err) {
        showInfoRef.current('Move Failed', err instanceof Error ? err.message : 'Could not move those notes.');
      }
      void refreshLists();
    },
    [refreshLists]
  );

  const handleNoteContextMenu = useCallback(
    (e: React.MouseEvent, note: Note) => {
      // In the Trash the note-scoped actions (pin / duplicate / move-to-
      // folder / delete) do not make sense — the real actions there are
      // restore / delete-forever, so the menu adapts to the scope.
      const inTrash = selectedFolderRef.current === TRASH_SCOPE;
      contextMenuOpenerRef.current = (e.currentTarget as HTMLElement | null) ?? null;
      contextMenuKeyboardRef.current =
        (e as unknown as { folioKeyboardOpen?: boolean }).folioKeyboardOpen === true;
      setActiveKey(noteKey(note));
      setContextMenu({
        isOpen: true,
        x: e.clientX,
        y: e.clientY,
        type: inTrash ? 'trash-note' : 'note',
        targetFileName: note.fileName,
        targetFolder: note.folder,
      });
    },
    []
  );

  const handleFolderContextMenu = useCallback((e: React.MouseEvent, folderName: string) => {
    contextMenuOpenerRef.current = (e.currentTarget as HTMLElement | null) ?? null;
    contextMenuKeyboardRef.current =
      (e as unknown as { folioKeyboardOpen?: boolean }).folioKeyboardOpen === true;
    setContextMenu({
      isOpen: true,
      x: e.clientX,
      y: e.clientY,
      type: 'folder',
      targetFolder: folderName,
      targetFileName: undefined,
    });
  }, []);

  const handleCloseContextMenu = useCallback(() => {
    setContextMenu((prev) => (prev.isOpen ? { ...prev, isOpen: false } : prev));
  }, []);

  const handleCopyContent = useCallback(
    async (fileName: string) => {
      const target = notesRef.current.find((n) => n.fileName === fileName);
      if (target) {
        await safeClipboardCopy(target.content);
      }
    },
    []
  );

  // Global shortcuts. Typing contexts (inputs, textarea, contenteditable,
  // open modals) are excluded so Ctrl-style keys never hijack the editor.
  // The context menu is an open overlay like a modal: its keys (Esc) are
  // owned by the menu itself, and app-level shortcuts must not fire behind it.
  const anyModalOpen =
    isSettingsOpen ||
    isAboutOpen ||
    isShortcutsOpen ||
    isQuickSwitcherOpen ||
    confirmDialog.isOpen ||
    contextMenu.isOpen ||
    // The sort menu is an open overlay too: its keys are owned by
    // useMenuKeys, and app shortcuts (Ctrl+N, Delete, F2) must not
    // fire behind it.
    isSortMenuOpen;
  const editorControlsRef = useRef<{
    flush: () => Promise<void>;
    togglePreview: () => void;
    adoptDraft: (folder: string, fileName: string, content: string) => void;
    focusEditor: () => void;
    /**
     * Drop the editor's per-note maps (history / positions / baseline)
     * for deleted notes (F1-7). Optional: the editor exposes it when
     * it implements the handle; App calls it on delete / empty-trash.
     */
    pruneNotes?: (keys: string[]) => void;
  } | null>(null);
  const settingsFlushRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    const isTyping = (el: Element | null) =>
      el instanceof HTMLInputElement ||
      el instanceof HTMLTextAreaElement ||
      el instanceof HTMLSelectElement ||
      (el instanceof HTMLElement && el.isContentEditable);

    const handleGlobalKeyDown = (e: KeyboardEvent) => {
      if (anyModalOpen) return;
      const isCtrlOrCmd = e.ctrlKey || e.metaKey;

      // List navigation shared by the search input and the card list:
      // move the selection within the visible (filtered) notes and put
      // DOM focus on the newly selected card, so keyboard users land
      // in the results instead of staying wherever they were.
      const focusCard = (key: string) => {
        requestAnimationFrame(() => {
          const cards = document.querySelectorAll<HTMLElement>('[data-note-key]');
          for (const card of cards) {
            if (card.dataset.noteKey === key) {
              card.focus();
              card.scrollIntoView({ block: 'nearest' });
              break;
            }
          }
        });
      };
      const moveSelection = (dir: 'up' | 'down' | 'home' | 'end'): boolean => {
        // Inside the 120 ms debounce window the rendered list still
        // reflects the PREVIOUS query: navigate the list the CURRENT
        // query produces (the same fresh computation
        // handleSearchEnter does) instead of moving the selection
        // through results the user has already typed past — the
        // debounce landing a moment later would re-render the list
        // around a selection from a query that no longer exists.
        const list =
          searchQuery !== debouncedQuery ? computeFilteredNotes(searchQuery) : filteredNotes;
        if (list.length === 0) return false;
        const currentIndex = list.findIndex((n) => noteKey(n) === activeKeyRef.current);
        let nextIndex: number;
        if (dir === 'home') nextIndex = 0;
        else if (dir === 'end') nextIndex = list.length - 1;
        // With NO selection (-1), Up goes to the FIRST result like
        // Down does — it used to teleport to the last one.
        else if (dir === 'up')
          nextIndex =
            currentIndex === -1 ? 0 : currentIndex <= 0 ? list.length - 1 : currentIndex - 1;
        else nextIndex = currentIndex === -1 || currentIndex >= list.length - 1 ? 0 : currentIndex + 1;
        const nextNote = list[nextIndex];
        if (!nextNote) return false;
        setActiveKey(noteKey(nextNote));
        focusCard(noteKey(nextNote));
        return true;
      };

      // These are WINDOW-level shortcuts and must work even while the
      // editor has the focus.
      if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'n') {
        e.preventDefault();
        void handleNewNote();
        return;
      }
      // Ctrl+O: quick switcher — works even while typing.
      if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'o') {
        e.preventDefault();
        setIsQuickSwitcherOpen(true);
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'f') {
        // The editor's own find bar owns Ctrl+F when the textarea has
        // focus — this global binding is for everywhere else.
        if ((e.target as HTMLElement | null)?.id === 'folio-editor-textarea') return;
        e.preventDefault();
        // In focus mode the sidebar is unmounted, so focus would have
        // nowhere to land — exit focus mode first, then focus after the
        // re-render remounts the search input.
        if (isFocusMode) setIsFocusMode(false);
        requestAnimationFrame(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        });
        return;
      }
      if (isCtrlOrCmd && e.shiftKey && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        setIsFocusMode((v) => !v);
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'e') {
        e.preventDefault();
        editorControlsRef.current?.togglePreview();
        return;
      }
      if (isCtrlOrCmd && e.shiftKey && e.key.toLowerCase() === 'p') {
        // Pin moved to Ctrl+Shift+P (Ctrl+P is the WebView's Print).
        // Pinning is a live-note action; Trash has its own restore/delete.
        e.preventDefault();
        if (selectedFolderRef.current === TRASH_SCOPE) return;
        const key = activeKeyRef.current;
        const active = key ? notesRef.current.find((n) => noteKey(n) === key) : undefined;
        if (active) {
          void handlePinToggle(active.fileName);
        }
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'p') {
        // Swallow Ctrl+P so the WebView's native Print dialog never opens.
        e.preventDefault();
        return;
      }
      if (isCtrlOrCmd && e.shiftKey && e.key.toLowerCase() === 't') {
        // Restore the most recently trashed note. "Recently" is when
        // it was TRASHED, not last edited — moving a note to Trash
        // doesn't touch modifiedAt. Entries without a usable
        // trashedAt (older trash, web fallback) fall back to it.
        e.preventDefault();
        const trashedTime = (n: Note) => {
          const t = n.trashedAt ? Date.parse(n.trashedAt) : NaN;
          return Number.isFinite(t) ? t : Date.parse(n.modifiedAt) || 0;
        };
        const latest = [...trashRef.current].sort((a, b) => trashedTime(b) - trashedTime(a))[0];
        if (latest) void handleRestoreNote(latest.fileName, latest.folder);
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && e.key === '/') {
        e.preventDefault();
        setIsShortcutsOpen(true);
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && (e.key === '=' || e.key === '+')) {
        e.preventDefault();
        void handleUpdateSettings({ ...settingsRef.current, zoom: Math.min(150, settingsRef.current.zoom + 10) });
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && e.key === '-') {
        e.preventDefault();
        void handleUpdateSettings({ ...settingsRef.current, zoom: Math.max(90, settingsRef.current.zoom - 10) });
        return;
      }
      if (isCtrlOrCmd && !e.shiftKey && e.key === '0') {
        e.preventDefault();
        void handleUpdateSettings({ ...settingsRef.current, zoom: 100 });
        return;
      }

      if (isTyping(document.activeElement)) {
        // ↑/↓ in the SEARCH INPUT navigate the results (↓ enters the
        // list); every other typing context keeps its arrow keys.
        if (document.activeElement === searchInputRef.current && !isCtrlOrCmd) {
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault();
            moveSelection(e.key === 'ArrowDown' ? 'down' : 'up');
            return;
          }
        }
        // Escape still leaves focus mode even from nested controls.
        if (e.key === 'Escape' && isFocusMode) setIsFocusMode(false);
        // Escape in the search input clears the query.
        if (e.key === 'Escape' && document.activeElement === searchInputRef.current && searchQuery) {
          setSearchQuery('');
        }
        return;
      }
      // Delete: trash the note the user is actually looking at (in
      // Trash scope: the delete-forever confirmation). Only outside
      // typing contexts — the block above already returned for those.
      // When focus is on a note CARD, that card's note is the target
      // (it may not be the active one); when focus is on an unrelated
      // control (a sidebar button, a menu), Delete passes — the
      // control keeps its keys and no confirm opens for a note the
      // user isn't looking at. Otherwise (focus on the body) the
      // active note is the target, as before.
      if (e.key === 'Delete' && !isCtrlOrCmd && !e.metaKey) {
        const targetEl = e.target as HTMLElement | null;
        const cardEl = targetEl?.closest?.('[data-note-key]') as HTMLElement | null;
        let key: string | null = null;
        if (cardEl?.dataset.noteKey) {
          key = cardEl.dataset.noteKey;
        } else if (
          targetEl &&
          targetEl !== document.body &&
          targetEl.closest?.(
            'button, a, input, select, textarea, [role="button"], [role="menu"], [role="menuitem"]',
          )
        ) {
          return;
        } else {
          key = activeKeyRef.current;
        }
        if (key) {
          const inTrash = selectedFolderRef.current === TRASH_SCOPE;
          const pool = inTrash ? trashRef.current : notesRef.current;
          const active = pool.find((n) => noteKey(n) === key);
          if (active) {
            e.preventDefault();
            if (inTrash) {
              handleRequestDeleteForever(active.fileName, active.folder);
            } else {
              handleRequestDeleteNote(active.fileName, active.folder);
            }
          }
        }
        return;
      }
      // F2: rename the selected folder (notes have no rename — their file
      // names derive from content). Real folder scopes only.
      if (e.key === 'F2') {
        const scope = selectedFolderRef.current;
        if (scope && scope !== TRASH_SCOPE) {
          e.preventDefault();
          handleRenameFolder(scope);
        }
        return;
      }
      if (
        !isCtrlOrCmd &&
        (e.key === 'ArrowUp' || e.key === 'ArrowDown' || e.key === 'Home' || e.key === 'End')
      ) {
        // Only the LIST owns these keys (F1-4): focus on a note card,
        // or nowhere in particular (the body). Focus sitting on an
        // unrelated button or control keeps its native keyboard
        // behavior — the old handler hijacked arrows from anywhere
        // outside a text field, including toolbar buttons.
        const el = document.activeElement as HTMLElement | null;
        const onCard = !!el?.closest?.('[data-note-key]');
        const onBody = !el || el === document.body;
        if (onCard || onBody) {
          const dir =
            e.key === 'ArrowUp' ? 'up' : e.key === 'ArrowDown' ? 'down' : e.key === 'Home' ? 'home' : 'end';
          if (moveSelection(dir)) e.preventDefault();
        }
        return;
      }
      if (e.key === 'Escape') {
        if (isFocusMode) {
          setIsFocusMode(false);
          return;
        }
        if (contextMenu.isOpen) {
          setContextMenu((prev) => ({ ...prev, isOpen: false }));
          return;
        }
        if (isSortMenuOpen) {
          setIsSortMenuOpen(false);
          return;
        }
        if (searchQuery) {
          setSearchQuery('');
        }
      }
    };

    window.addEventListener('keydown', handleGlobalKeyDown);
    return () => window.removeEventListener('keydown', handleGlobalKeyDown);
  }, [
    anyModalOpen,
    isFocusMode,
    filteredNotes,
    debouncedQuery,
    computeFilteredNotes,
    handleNewNote,
    handlePinToggle,
    handleUpdateSettings,
    handleRestoreNote,
    handleRequestDeleteNote,
    handleRequestDeleteForever,
    handleRenameFolder,
    contextMenu.isOpen,
    isSortMenuOpen,
    searchQuery,
  ]);

  const sortOptions: { id: SortMode; label: string }[] = [
    { id: 'created', label: 'Created' },
    { id: 'newest', label: 'Newest' },
    { id: 'oldest', label: 'Oldest' },
    { id: 'az', label: 'A – Z' },
  ];

  // Stabilized child props (F1-11): NotesList is memoized now, and the
  // editor receives the same treatment — inline arrows here would
  // hand both a new prop identity on every App render.
  const handleSearchAllNotes = useCallback(() => setSelectedFolder(null), []);
  const handleSelectFolder = useCallback((folder: string | null) => setSelectedFolder(folder), []);
  const handleSelectTrash = useCallback(() => setSelectedFolder(TRASH_SCOPE), []);
  const handleToggleFocus = useCallback(() => setIsFocusMode((v) => !v), []);
  const handleViewModeChange = useCallback(
    (mode: AppSettings['viewMode']) =>
      void handleUpdateSettings({ ...settingsRef.current, viewMode: mode }),
    [handleUpdateSettings],
  );
  const handleEmptyTrashRequest = useCallback(() => {
    setConfirmDialog({
      isOpen: true,
      type: 'empty-trash',
      title: 'Empty Trash',
      message: `Permanently delete all ${trashRef.current.length} note${trashRef.current.length === 1 ? '' : 's'} in Trash? This cannot be undone.`,
      confirmLabel: 'Empty Trash',
      isDestructive: true,
    });
  }, []);
  // Search Enter opens the TOP result (F1-2) — with no query (or no
  // results) it keeps the old behavior of jumping into the editor.
  // It computes from the CURRENT searchQuery, not the debounced one:
  // Enter pressed inside the 120 ms debounce window used to open the
  // top result of the PREVIOUS query.
  const handleSearchEnter = useCallback(() => {
    let top: Note | undefined;
    if (searchQuery.trim()) {
      let pool: Note[];
      if (selectedFolder === TRASH_SCOPE) {
        pool = [...trash];
      } else {
        pool = [...notes];
        if (selectedFolder === '') {
          pool = pool.filter((n) => !n.folder || n.folder === '');
        } else if (selectedFolder !== null) {
          pool = pool.filter((n) => n.folder === selectedFolder);
        }
      }
      top = searchNotes(pool, searchQuery)[0];
    }
    if (top) setActiveKey(noteKey(top));
    editorControlsRef.current?.focusEditor();
  }, [searchQuery, notes, trash, selectedFolder]);
  // The scope named in the search result count line (F1-2).
  const searchScopeLabel =
    selectedFolder === TRASH_SCOPE
      ? 'Trash'
      : selectedFolder === ''
        ? 'No folder'
        : selectedFolder;

  return (
    <ErrorBoundary onFlush={flushBeforeClose}>
      <div
        className={`w-screen h-screen flex flex-col overflow-hidden relative select-none font-sans theme-bg transition-colors duration-200 ${isFocusMode ? 'focus-mode' : ''} ${settings.uiBold ? 'ui-bold' : ''}`}
      >
        <div className="aurora" aria-hidden="true" />

        <TitleBar
          onNewNote={handleNewNote}
          onOpenSettings={() => setIsSettingsOpen(true)}
          onOpenAbout={() => setIsAboutOpen(true)}
          onOpenShortcuts={() => setIsShortcutsOpen(true)}
          onRequestClose={handleRequestClose}
        />

        <div className="flex-1 flex overflow-hidden relative z-10">
          {!isFocusMode && (
            <aside className="w-72 lg:w-80 h-full flex flex-col shrink-0">
              <div className="mx-2 mt-2 p-2.5 glass-panel !rounded-2xl shrink-0 space-y-2 relative z-20">
                <div className="relative flex items-center">
                  <Search className="w-3.5 h-3.5 absolute left-2.5 theme-faint pointer-events-none" />
                  <input
                    ref={searchInputRef}
                    type="text"
                    aria-label="Search notes"
                    value={searchQuery}
                    onChange={(e) => setSearchQuery(e.target.value)}
                    onKeyDown={(e) => {
                      // Enter opens the top search result (or, with no
                      // query, just jumps into the editor).
                      if (e.key === 'Enter') {
                        e.preventDefault();
                        handleSearchEnter();
                      }
                    }}
                    placeholder="Search notes... (Ctrl+F)"
                    className="w-full bg-[var(--bg)]/40 border control-border rounded-xl pl-8 pr-7 py-1.5 text-xs placeholder:text-[var(--faint)] outline-none focus:border-[var(--accent)] focus:ring-2 focus:ring-[var(--accent)]/20 transition-all selection:bg-[var(--accent)] selection:text-[var(--accent-text)]"
                  />
                  {searchQuery && (
                    <button
                      onClick={() => setSearchQuery('')}
                      className="absolute right-2 theme-faint hover:text-[var(--text)] transition-all hover:scale-110 active:scale-95 rounded-md"
                      aria-label="Clear search"
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  )}
                </div>

                {debouncedQuery.trim() && (
                  <p className="text-[10px] theme-faint px-1" aria-live="polite">
                    {filteredNotes.length} result{filteredNotes.length === 1 ? '' : 's'}
                    {searchScopeLabel ? ` in ${searchScopeLabel}` : ''}
                  </p>
                )}

                <div className="flex items-center justify-between gap-1 text-xs">
                  <div className="flex items-center gap-1">
                    <button
                      onClick={() => setIsFolderPanelOpen(!isFolderPanelOpen)}
                      className={`flex items-center gap-1.5 px-2.5 py-1.5 rounded-xl transition-all duration-150 border hover:scale-105 active:scale-95 ${
                        isFolderPanelOpen
                          ? 'border-[var(--accent)] theme-accent font-semibold bg-[var(--raised)] shadow-[0_0_0_1px_var(--accent)]'
                          : 'btn-ghost theme-muted hover:text-[var(--text)]'
                      }`}
                      title="Toggle Folders Drawer"
                    >
                      <FolderIcon className="w-3.5 h-3.5 theme-accent" />
                      <span>Folders</span>
                      <span className="text-[10px] opacity-70 font-mono">({folders.length})</span>
                    </button>
                    <button
                      onClick={() => {
                        setIsFolderPanelOpen(true);
                        setFolderCreateTrigger((t) => t + 1);
                      }}
                      className="p-1.5 rounded-xl btn-ghost theme-muted hover:text-[var(--text)] transition-all duration-150 hover:scale-110 active:scale-95 border"
                      title="Create new folder"
                    >
                      <Plus className="w-3.5 h-3.5" />
                    </button>
                  </div>

                  <div className="relative" ref={sortMenuRef}>
                    <button
                      ref={sortButtonRef}
                      onClick={() => setIsSortMenuOpen(!isSortMenuOpen)}
                      className="flex items-center gap-1 px-2.5 py-1.5 rounded-xl btn-ghost theme-muted hover:text-[var(--text)] transition-all duration-150 hover:scale-105 active:scale-95 text-xs border"
                      title="Sort notes list"
                    >
                      <ArrowUpDown className="w-3 h-3 theme-faint" />
                      <span className="capitalize">{sortMode === 'az' ? 'A – Z' : sortMode}</span>
                      <ChevronDown
                        className={`w-3 h-3 opacity-60 transition-transform duration-150 ${isSortMenuOpen ? 'rotate-180' : ''}`}
                      />
                    </button>
                  </div>
                  {isSortMenuOpen && createPortal(
                    <div
                      ref={sortPortalRef}
                      role="menu"
                      aria-label="Sort notes"
                      onKeyDown={handleSortMenuKeyDown}
                      style={{
                        position: 'fixed',
                        left: `${sortMenuPos?.x ?? 8}px`,
                        top: `${sortMenuPos?.y ?? 8}px`,
                        zIndex: 99999,
                      }}
                      className="w-36 glass-menu p-1 flex flex-col gap-0.5 animate-menu-in"
                    >
                      {sortOptions.map((opt) => (
                        <button
                          key={opt.id}
                          role="menuitemradio"
                          aria-checked={sortMode === opt.id}
                          data-sort-id={opt.id}
                          onClick={() => {
                            setSortMode(opt.id);
                            setIsSortMenuOpen(false);
                            sortButtonRef.current?.focus();
                          }}
                          className={`flex items-center justify-between px-2.5 py-1.5 rounded-xl text-xs transition-all duration-100 active:scale-[0.98] ${
                            sortMode === opt.id
                              ? 'theme-accent font-semibold bg-[var(--raised)]'
                              : 'hover:bg-[var(--raised)]'
                          }`}
                        >
                          <span>{opt.label}</span>
                          {sortMode === opt.id && <Check className="w-3 h-3 theme-accent" />}
                        </button>
                      ))}
                    </div>,
                    document.body
                  )}
                </div>
              </div>

              <FolderPanel
                isOpen={isFolderPanelOpen}
                folders={folders}
                selectedFolder={selectedFolder}
                totalCount={totalNotesCount}
                unfiledCount={unfiledNotesCount}
                trashCount={trash.length}
                isTrashScope={isTrashScope}
                onSelectFolder={handleSelectFolder}
                onSelectTrash={handleSelectTrash}
                onCreateFolder={handleCreateFolder}
                onFolderContextMenu={handleFolderContextMenu}
                onDropOnFolder={handleDropOnFolder}
                createTrigger={folderCreateTrigger}
              />

              <NotesList
                notes={filteredNotes}
                activeKey={activeKey}
                searchQuery={debouncedQuery}
                onSelectNote={handleSelectNote}
                onContextMenu={handleNoteContextMenu}
                onDragStart={handleDragStart}
                currentFolder={selectedFolder}
                onNewNoteInFolder={handleNewNote}
                isTrashScope={isTrashScope}
                onRepairNote={handleRepairNote}
                onSearchAllNotes={
                  selectedFolder !== null ? handleSearchAllNotes : undefined
                }
              />
            </aside>
          )}

          <div className="flex-1 flex flex-col overflow-hidden editor-wrap">
            {healthProblem && (
              <div className="mx-3 mt-2.5 px-4 py-2.5 rounded-2xl text-xs animate-slide-in shrink-0"
                style={{
                  background: 'var(--glass-strong)',
                  border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
                  color: 'var(--text)',
                }}>
                <span className="theme-danger font-semibold">Data folder problem</span>
                <ul className="list-disc ml-4 mt-1 space-y-0.5">
                  {healthProblem.problems.map((p, i) => (
                    <li key={i}>{p}</li>
                  ))}
                </ul>
                {healthProblem.appDir && (
                  <p className="mt-1 theme-muted">
                    Data folder: <span className="font-mono">{healthProblem.appDir}</span>
                  </p>
                )}
                <button
                  onClick={() => {
                    void checkDataHealth()
                      .then((h) => setHealthProblem(h.ok ? null : h))
                      .catch(() => {});
                  }}
                  className="underline underline-offset-2 mt-1"
                >
                  Retry
                </button>
              </div>
            )}
            {draftRecoveries.map((draft) => {
              const draftNote = notes.find(
                (n) => n.fileName === draft.fileName && (n.folder || '') === (draft.folder || ''),
              );
              const draftTitle = draftNote
                ? getNoteDisplay(draftNote.content).title
                : draft.fileName;
              // F1-9: the file ALSO moved on disk after the draft was
              // parked — restoring needs a confirmation, and the
              // banner says so up front.
              const diskAlsoChanged =
                !!draftNote && !!draft.baseHash && draftNote.contentHash !== draft.baseHash;
              return (
                <div
                  key={`${draft.folder}/${draft.fileName}`}
                  className="mx-3 mt-2.5 px-4 py-2 rounded-2xl text-xs animate-slide-in shrink-0 flex flex-wrap items-center gap-x-3 gap-y-1"
                  style={{
                    background: 'var(--glass-strong)',
                    border: '1px solid var(--glass-border)',
                    color: 'var(--text)',
                  }}
                >
                  <span>
                    Unsaved text from a previous session for &ldquo;{draftTitle}&rdquo; was
                    recovered.
                    {diskAlsoChanged && ' The file also changed on disk since then.'}
                  </span>
                  <button
                    onClick={() => handleRestoreDraft(draft)}
                    className="underline underline-offset-2 font-semibold"
                  >
                    Restore
                  </button>
                  <button
                    onClick={() => handleDismissDraft(draft)}
                    className="underline underline-offset-2"
                  >
                    Dismiss
                  </button>
                </div>
              );
            })}
            {dataError && (
              <div className="mx-3 mt-2.5 px-4 py-2 rounded-2xl text-xs animate-slide-in shrink-0"
                style={{
                  background: 'var(--glass-strong)',
                  border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
                  color: 'var(--text)',
                }}>
                <span className="theme-danger font-medium">Couldn't load notes — {dataError}</span>{' '}
                <button onClick={() => void refreshLists()} className="underline underline-offset-2">Retry</button>
              </div>
            )}
            {failedSave && (
              <div className="mx-3 mt-2.5 px-4 py-2 rounded-2xl text-xs animate-slide-in shrink-0"
                style={{
                  background: 'var(--glass-strong)',
                  border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
                  color: 'var(--text)',
                }}>
                <span className="theme-danger font-medium">Couldn't save &ldquo;{failedSaveLabel}&rdquo; — {failedSave.error}</span>{' '}
                <span>Your text is kept in the app.</span>{' '}
                <button onClick={() => void handleRetryFailedSave()} className="underline underline-offset-2">Retry</button>{' '}
                <button onClick={() => setFailedSave(null)} className="underline underline-offset-2">Dismiss</button>
              </div>
            )}
            {skipEditor ? (
              <div className="flex-1 flex flex-col items-center justify-center p-6 text-center select-none">
                <p className="text-sm font-semibold theme-text">The editor is off for this session</p>
                <p className="text-xs theme-muted mt-2 max-w-[300px] leading-relaxed">
                  Folio opened without the editor after a problem. Your notes are all still
                  here — reload to try the editor again.
                </p>
                <button
                  onClick={() => {
                    try {
                      sessionStorage.removeItem(SKIP_EDITOR_FLAG);
                    } catch {
                      // Reload regardless.
                    }
                    window.location.reload();
                  }}
                  className="mt-4 px-4 py-2 rounded-xl btn-accent text-xs font-semibold"
                >
                  Reload with the editor
                </button>
              </div>
            ) : (
              <Editor
                note={activeNote}
                folders={folders}
                settings={settings}
                isTrashView={isTrashScope}
                isFocusMode={isFocusMode}
                onToggleFocus={handleToggleFocus}
                onSaveContent={handleSaveContent}
                onPinToggle={handlePinToggle}
                onMoveToFolder={handleMoveSingleNote}
                onDeleteNote={handleRequestDeleteNote}
                onNewNote={handleNewNote}
                onDuplicateNote={handleDuplicateNote}
                onExportNote={handleExportNote}
                onRestoreNote={handleRestoreNote}
                onNoteCreated={handleEditorNoteCreated}
                viewMode={settings.viewMode}
                onViewModeChange={handleViewModeChange}
                controlsRef={editorControlsRef}
                onDeleteForever={handleRequestDeleteForever}
                onEmptyTrash={handleEmptyTrashRequest}
              />
            )}
          </div>
        </div>

        <ContextMenu
          isOpen={contextMenu.isOpen}
          x={contextMenu.x}
          y={contextMenu.y}
          type={contextMenu.type}
          targetFileName={contextMenu.targetFileName}
          targetFolder={contextMenu.targetFolder}
          isPinned={
            contextMenu.targetFileName
              ? notes.find(
                  (n) =>
                    n.fileName === contextMenu.targetFileName &&
                    (n.folder || '') === (contextMenu.targetFolder ?? ''),
                )?.pinned
              : false
          }
          folders={folders}
          onClose={handleCloseContextMenu}
          onPinToggle={handlePinToggle}
          onDuplicateNote={handleDuplicateNote}
          onExportNote={handleExportNote}
          onMoveToFolder={handleMoveSingleNote}
          onCopyContent={handleCopyContent}
          onDeleteNote={handleRequestDeleteNote}
          onRestoreNote={handleRestoreNote}
          onDeleteForever={handleRequestDeleteForever}
          onRenameFolder={handleRenameFolder}
          onDeleteFolder={handleDeleteFolder}
          returnFocusRef={contextMenuOpenerRef}
          openedByKeyboard={contextMenuKeyboardRef.current}
        />

        <QuickSwitcher
          isOpen={isQuickSwitcherOpen}
          notes={notes}
          onClose={() => setIsQuickSwitcherOpen(false)}
          onOpenNote={handleQuickOpenNote}
        />

        {isSettingsOpen && (
          <React.Suspense fallback={null}>
            <SettingsModal
              isOpen={isSettingsOpen}
              settings={settings}
              onUpdateSettings={handleUpdateSettings}
              onPreviewSettings={handlePreviewSettings}
              flushRef={settingsFlushRef}
              onClose={() => setIsSettingsOpen(false)}
              onRefreshNotes={() => void refreshLists()}
              onExportAll={handleExportAll}
            />
          </React.Suspense>
        )}

        {isAboutOpen && (
          <React.Suspense fallback={null}>
            <AboutModal isOpen={isAboutOpen} onClose={() => setIsAboutOpen(false)} />
          </React.Suspense>
        )}

        {isShortcutsOpen && (
          <React.Suspense fallback={null}>
            <KeyboardShortcutsModal isOpen={isShortcutsOpen} onClose={() => setIsShortcutsOpen(false)} />
          </React.Suspense>
        )}

        {confirmDialog.isOpen && (
          <React.Suspense fallback={null}>
            <ConfirmModal
              dialog={confirmDialog}
              onConfirm={handleConfirmAction}
              onCancel={() => {
                // Cancelling disarms a pending draft-restore
                // confirmation (F1-9) without touching the draft.
                pendingDraftRestoreRef.current = null;
                setConfirmDialog((prev) => ({ ...prev, isOpen: false }));
              }}
            />
          </React.Suspense>
        )}
      </div>
    </ErrorBoundary>
  );
}
