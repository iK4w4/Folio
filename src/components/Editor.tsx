import React, { useState, useEffect, useRef, useCallback, useMemo, useLayoutEffect } from 'react';
import { createPortal } from 'react-dom';
import {
  Undo2,
  Redo2,
  Eye,
  Edit3,
  Columns,
  Pin,
  PinOff,
  FolderInput,
  Trash2,
  Check,
  Loader2,
  Copy,
  Download,
  Sparkles,
  Scissors,
  ClipboardPaste,
  Maximize,
  Minimize,
  Files,
  Upload,
  AlertTriangle,
  RotateCcw,
  MoreHorizontal,
  Bold,
  Italic,
  Strikethrough,
  Heading1,
  Heading2,
  Heading3,
  List,
  ListOrdered,
  ListChecks,
  Quote,
  Code,
  SquareCode,
  Link2,
  Image,
  Minus,
  History,
  Search,
  X,
  ChevronUp,
  ChevronDown,
  Replace,
} from 'lucide-react';
import { convertFileSrc } from '@tauri-apps/api/core';
import { Note, Folder, AppSettings, RevisionEntry } from '../types/note';
import {
  calculateTextStats,
  extractNoteTags,
  safeClipboardCopy,
} from '../lib/utils';
import { EditorHistoryManager, EditKind } from '../lib/history';
import {
  isTauri,
  createNote,
  fetchNotes,
  saveDraftNote,
  getNoteRevisions,
  getRevisionContent,
  getDataDirPath,
} from '../lib/storage';
// The Markdown pipeline (marked + highlight.js + DOMPurify) is the
// heaviest code in the app and is only needed when a preview is on
// screen, so it loads as its own chunk on first use instead of riding
// in the startup bundle.
type MarkdownModule = typeof import('../lib/markdown');
let markdownModulePromise: Promise<MarkdownModule> | null = null;
const loadMarkdown = (): Promise<MarkdownModule> => {
  const pending = (markdownModulePromise ??= import('../lib/markdown'));
  // A failed chunk load must not poison every later attempt: drop the
  // memoized promise when it rejects, so the next call retries the
  // import instead of re-serving the same rejection forever.
  pending.catch(() => {
    if (markdownModulePromise === pending) markdownModulePromise = null;
  });
  return pending;
};
import { enterContinuation, backspaceMarkup } from '../lib/continueMarkup';
import { computeCaretLineCol, CaretLineCache } from '../lib/caret';
import { useModalFocus } from '../hooks/useModalFocus';
import { useMenuKeys } from '../hooks/useMenuKeys';
import { findRanges } from '../lib/search';

interface EditorProps {
  note: Note | null;
  folders: Folder[];
  settings: AppSettings;
  isTrashView?: boolean;
  isFocusMode?: boolean;
  onToggleFocus?: () => void;
  onSaveContent: (
    fileName: string,
    content: string,
    expectedHash?: string | null,
  ) => Promise<{ ok: boolean; error?: string; kind?: string; hash?: string }>;
  onPinToggle: (fileName: string) => void;
  onMoveToFolder: (fileName: string, targetFolder: string) => void;
  onDeleteNote: (fileName: string) => void;
  onNewNote: () => void;
  onDuplicateNote?: (fileName: string) => void;
  onExportNote?: (fileName: string) => void;
  onRestoreNote?: (fileName: string) => void;
  onDeleteForever?: (fileName: string) => void;
  onEmptyTrash?: () => void;
  /** Called after Save-a-copy creates a note, so App can open it. */
  onNoteCreated?: (note: Note) => void;
  /** View mode lives in settings (persisted); Ctrl+E cycles it. */
  viewMode: AppSettings['viewMode'];
  onViewModeChange: (mode: AppSettings['viewMode']) => void;
  // App holds this ref: the window-level Ctrl+E toggle and the
  // close-time flush live in App, but the textarea + save timer live here.
  controlsRef?: {
    current: {
      flush: () => Promise<void>;
      togglePreview: () => void;
      adoptDraft: (folder: string, fileName: string, content: string) => void;
      focusEditor: () => void;
      pruneNotes?: (keys: string[]) => void;
    } | null;
  };
}

type ViewMode = AppSettings['viewMode'];

const AUTOSAVE_DEBOUNCE_MS = 500;

// Line bounds for the selection.
//
// start === 0 must not be treated as "lastIndexOf('\n', -1)", which clamps
// to 0 and would duplicate the leading newline. A selection ending exactly
// on a newline (Shift+Down) must not include the next line.
function getSelectedLineBounds(text: string, start: number, end: number) {
  const effectiveEnd = end > start && text[end - 1] === '\n' ? end - 1 : end;
  const lineStart = start === 0 ? 0 : text.lastIndexOf('\n', start - 1) + 1;
  const lineEndIdx = text.indexOf('\n', effectiveEnd);
  const lineEnd = lineEndIdx === -1 ? text.length : lineEndIdx;
  return { lineStart, lineEnd };
}

// Per-note state (history, caret/scroll, save baseline) is keyed by
// folder + file name: two notes can share a bare file name in
// different folders, and a fileName-only key would hand one note the
// other's undo stack, caret, and conflict token.
function noteKeyOf(folder: string, fileName: string): string {
  return `${folder}\n${fileName}`;
}

// True when the caret sits inside a fenced code block: Enter/Backspace
// markup continuation must not fire there (a "- " line inside a fence
// is code, not a list). Fence state is counted from the top of the
// note up to — but not including — the caret's own line.
//
// Both fence characters count (``` and ~~~), and a fence only closes
// on the SAME character with a run at least as long as the opener's
// (CommonMark): a ``` line inside a ```` block is content, and a ```
// fence is not closed by ~~~. Single pass over the text up to the
// caret's line start — line starts are found by scanning, no split()
// copy of the prefix.
function isCaretInFence(text: string, pos: number): boolean {
  let openChar = '';
  let openLen = 0;
  let lineStart = 0;
  // The caret's own line never toggles the state, so only complete
  // lines before it are scanned: stop at the last newline <= pos.
  const limit = text.lastIndexOf('\n', Math.max(0, pos - 1)) + 1;
  while (lineStart < limit) {
    let i = lineStart;
    while (i < limit && (text[i] === ' ' || text[i] === '\t')) i++;
    const ch = text[i];
    if (ch === '`' || ch === '~') {
      let run = 0;
      while (text[i + run] === ch) run++;
      if (run >= 3) {
        if (openChar === '') {
          openChar = ch;
          openLen = run;
        } else if (ch === openChar && run >= openLen) {
          openChar = '';
          openLen = 0;
        }
      }
    }
    const nl = text.indexOf('\n', lineStart);
    if (nl === -1 || nl + 1 > limit) break;
    lineStart = nl + 1;
  }
  return openChar !== '';
}

// The line-number rows for the gutter's visible window. Kept in a
// memoized component so typing does not reconcile them on every
// keystroke: the window only changes when the textarea scrolls, and
// it renders ~150 rows no matter how long the note is (the gutter
// pads the off-window space with spacers — see the render below).
const GutterNumbers = React.memo(function GutterNumbers({
  start,
  end,
}: {
  start: number;
  end: number;
}) {
  return (
    <>
      {Array.from({ length: Math.max(0, end - start + 1) }, (_, i) => (
        <div key={start + i}>{start + i}</div>
      ))}
    </>
  );
});

const EditorComponent: React.FC<EditorProps> = ({
  note,
  folders,
  settings,
  isTrashView,
  isFocusMode,
  onToggleFocus,
  onSaveContent,
  onPinToggle,
  onMoveToFolder,
  onDeleteNote,
  onNewNote,
  onDuplicateNote,
  onExportNote,
  onRestoreNote,
  onDeleteForever,
  onEmptyTrash,
  onNoteCreated,
  viewMode,
  onViewModeChange,
  controlsRef,
}) => {
  const [content, setContent] = useState('');
  const [saveStatus, setSaveStatus] = useState<'saved' | 'saving' | 'failed'>('saved');
  const [saveError, setSaveError] = useState<string>('');
  const [showFolderDropdown, setShowFolderDropdown] = useState(false);
  const [copyFeedback, setCopyFeedback] = useState(false);
  const [editorMenu, setEditorMenu] = useState<{ isOpen: boolean; x: number; y: number }>({
    isOpen: false,
    x: 0,
    y: 0,
  });

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const gutterRef = useRef<HTMLDivElement>(null);
  const previewRef = useRef<HTMLDivElement>(null);
  const historyRef = useRef<EditorHistoryManager>(new EditorHistoryManager('', 0));
  // One history per note, kept across switches: undo in a note you left
  // and came back to still works. historyRef points at the open note's
  // entry; the map owns them all.
  const historyMapRef = useRef<Map<string, EditorHistoryManager>>(new Map());
  // Caret + scroll per note, restored on switch-in. previewScrollTop
  // is the PREVIEW pane's position for the same note — switching away
  // and back restores where the user was reading, not just writing.
  const positionsRef = useRef<
    Map<
      string,
      {
        selectionStart: number;
        selectionEnd: number;
        scrollTop: number;
        previewScrollTop: number;
      }
    >
  >(new Map());
  // The contentHash each open note's edits are based on — the conflict
  // token passed with every save, refreshed from each save's result.
  const baselineHashRef = useRef<Map<string, string>>(new Map());
  const currentFolderRef = useRef<string>('');
  // Split-view scroll sync: which pane drove last, and when — the
  // driven pane's own scroll event lands within a few ms of the
  // programmatic scroll, so a ~100 ms window after a drive marks the
  // echo to ignore (a next-frame clear raced on slow frames and let
  // the echo drive back).
  const syncMarkRef = useRef<{ source: 'editor' | 'preview'; at: number } | null>(null);
  // Cached data-line anchors for the preview: rebuilt only when the
  // rendered HTML changes or the pane's width does (wrapping moves
  // every anchor top). A ResizeObserver invalidates the cache.
  const anchorsCacheRef = useRef<{
    html: string;
    width: number;
    anchors: { line: number; top: number }[];
  } | null>(null);
  const renderedHtmlRef = useRef('');
  // rAF coalescing for the scroll handlers: scroll events fire faster
  // than frames, and each sync is a layout read + a scroll write.
  const editorSyncRafRef = useRef<number | null>(null);
  const previewSyncRafRef = useRef<number | null>(null);
  // Find-in-note bar.
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState('');
  const [findIndex, setFindIndex] = useState(0);
  const findInputRef = useRef<HTMLInputElement>(null);
  const replaceInputRef = useRef<HTMLInputElement>(null);
  const [replaceQuery, setReplaceQuery] = useState('');
  // Set by the textarea's beforeinput listener when the pending edit
  // is a paste (or a drag-drop): the next handleTextChange records it
  // as its own undo step, so one Ctrl+Z removes exactly the paste —
  // typing coalescing must never merge it into the surrounding text.
  const pastePendingRef = useRef(false);
  // Caret line/column for the footer, tracked on selection changes
  // (click / keyup / select events), never per render.
  const [caretPos, setCaretPos] = useState<{ line: number; col: number }>({ line: 1, col: 1 });
  const editorMenuRef = useRef<HTMLDivElement>(null);
  // Save conflict: the open note changed on disk underneath the buffer.
  // Keyed COMPOSITE (folder + file name), like the orphan below: with
  // same-named notes in two folders, a bare-name match would show one
  // note's conflict on the other — and its Overwrite button would run
  // a conflict-check-skipping save of the wrong note.
  const [saveConflict, setSaveConflict] = useState<{ fileName: string; folder: string } | null>(null);
  // Orphan: the note vanished from disk while it held unsaved text.
  const [orphan, setOrphan] = useState<{ fileName: string; folder: string; content: string } | null>(null);
  // Previous versions dialog.
  const [showRevisions, setShowRevisions] = useState(false);
  const [revisions, setRevisions] = useState<RevisionEntry[]>([]);
  const [revisionsLoading, setRevisionsLoading] = useState(false);
  const revisionsDialogRef = useModalFocus(showRevisions, () => setShowRevisions(false));
  // Data dir (for preview image resolution), loaded once in Tauri mode.
  const [dataDir, setDataDir] = useState<string | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    void getDataDirPath()
      .then((p) => {
        if (!cancelled) setDataDir(p);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);
  const saveTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const currentFileNameRef = useRef<string | null>(null);
  // The open note's composite identity (folder + file name). Save
  // completions compare against THIS, not the bare file name, so a
  // slow save for folder A's "x.md" can never apply its result to
  // folder B's "x.md".
  const currentKeyRef = useRef<string | null>(null);
  // The last content written to disk successfully. A blur with nothing
  // changed must not rewrite the file AND the whole All Notes.txt backup.
  const lastSavedRef = useRef<{ fileName: string; content: string } | null>(null);
  // The note (COMPOSITE key — folder + file name, like every other
  // per-note map here) that currently holds text that is NOT on disk
  // yet. An external content change (a refresh, a restore, the backup
  // merge) must never overwrite it — see the layout effect below. A
  // bare file name here would let one folder's unsaved "x.md" block
  // the adopt of another folder's "x.md".
  const dirtyFileRef = useRef<string | null>(null);
  // The text of the last FAILED save per note (composite key). A
  // failed autosave leaves no debounce timer pending, so the
  // switch-away flush — which keys off that timer — would never
  // retry it, and switching back would adopt the stale disk copy
  // and reset the note's history over the unsaved edits. This map
  // is the explicit record both switch paths check: away retries
  // the save, back restores the failed text as the buffer.
  const failedSaveRef = useRef<Map<string, string>>(new Map());
  // The switch-flush must know whether the PREVIOUS view was Trash, not the
  // incoming one — otherwise the flush is skipped when the user typed in a
  // live note and entered Trash within the 500ms autosave window.
  const wasTrashViewRef = useRef(isTrashView);
  // Monotonic version bumped on every autosave schedule; the async save
  // only reports status if it is still the latest save for its note.
  const saveVersionRef = useRef(0);
  const folderDropdownRef = useRef<HTMLDivElement>(null);
  // Portal menu: the folder dropdown renders in a portal because the
  // header's glass backdrop-filter creates a stacking context and the
  // editor text below would paint over an inline menu.
  const folderButtonRef = useRef<HTMLButtonElement>(null);
  const folderPortalRef = useRef<HTMLDivElement>(null);
  const [folderMenuPos, setFolderMenuPos] = useState<{ x: number; y: number } | null>(null);
  // "More" overflow menu: the header keeps only folder, pin, view mode and
  // undo/redo; every other action lives in this portal menu, and stats +
  // save status live in the footer.
  const [showMoreMenu, setShowMoreMenu] = useState(false);
  const moreButtonRef = useRef<HTMLButtonElement>(null);
  const morePortalRef = useRef<HTMLDivElement>(null);
  const [moreMenuPos, setMoreMenuPos] = useState<{ x: number; y: number } | null>(null);
  // Whether the open note failed to load from disk (loadError). Such a
  // note is read-only — the banner promises the file stays untouched —
  // and every save path checks this ref before writing.
  const noteLoadErrorRef = useRef(false);
  const contentRef = useRef(content);
  // The refs mirror the latest committed state for the save machinery,
  // synced in a layout effect — never during render: a discarded
  // concurrent render must not leave refs describing state that was
  // never committed. This effect is declared BEFORE the note-adoption
  // layout effect below, so on a switch commit the adoption effect
  // still reads the OUTGOING note's content as the previous text.
  useLayoutEffect(() => {
    contentRef.current = content;
    noteLoadErrorRef.current = !!note?.loadError;
  });
  // The mount-only unmount cleanup must call the CURRENT onSaveContent
  // without re-running the effect when the callback identity changes.
  const onSaveContentRef = useRef(onSaveContent);
  onSaveContentRef.current = onSaveContent;

  // Saves for one note are serialized on a per-note promise chain.
  // Two overlapping saves race the backend's conflict check: the
  // second reads the baseline hash before the first has landed, the
  // first then changes the file, and the second fails with a false
  // "changed outside Folio" conflict. Chaining makes each save read
  // the baseline only after the previous save for that note settles.
  const saveChainRef = useRef<Map<string, Promise<unknown>>>(new Map());
  const enqueueSave = useCallback(<T,>(key: string, task: () => Promise<T>): Promise<T> => {
    const prev = saveChainRef.current.get(key) ?? Promise.resolve();
    const next: Promise<T> = prev.catch(() => {}).then(task);
    saveChainRef.current.set(key, next);
    void next.then(
      () => {
        if (saveChainRef.current.get(key) === next) saveChainRef.current.delete(key);
      },
      () => {},
    );
    return next;
  }, []);

  const closeEditorMenu = useCallback(() => {
    setEditorMenu((prev) => ({ ...prev, isOpen: false }));
  }, []);

  // All three Editor menus share the app-wide keyboard engine
  // (src/hooks/useMenuKeys.ts): focus-in on open, arrows with wrap,
  // Home/End, typeahead, Escape layering, Tab-closes, focus return.
  const editorMenuKeys = useMenuKeys({
    menuRef: editorMenuRef,
    open: editorMenu.isOpen,
    onClose: closeEditorMenu,
    returnFocusRef: textareaRef as React.RefObject<HTMLElement | null>,
  });
  const moreMenuKeys = useMenuKeys({
    menuRef: morePortalRef,
    open: showMoreMenu,
    onClose: () => setShowMoreMenu(false),
    returnFocusRef: moreButtonRef as React.RefObject<HTMLElement | null>,
  });
  const folderMenuKeys = useMenuKeys({
    menuRef: folderPortalRef,
    open: showFolderDropdown,
    onClose: () => setShowFolderDropdown(false),
    returnFocusRef: folderButtonRef as React.RefObject<HTMLElement | null>,
  });

  // the note is adopted in a LAYOUT effect, not a passive effect.
  //
  // A passive effect runs after the browser painted, so switching notes
  // would show the previous note's text for one frame. A layout effect runs
  // before the paint (and before any input can be processed), so the new
  // note's text is what the user sees, and a keystroke can never land in
  // the gap between the two notes.
  useLayoutEffect(() => {
    // The flush below must consult the PREVIOUS view (trash or not), so the
    // ref is captured before it is updated.
    const previousWasTrash = wasTrashViewRef.current;
    wasTrashViewRef.current = isTrashView;

    // A switch-away flush that reports not_found means the note vanished
    // from disk while it held unsaved text — keep the text as an orphan
    // the user can save as a copy or discard, never drop it silently.
    // The flush rides the note's save chain and reads the baseline hash
    // only when it actually runs, after any in-flight save settles.
    const flushPrevious = (fileName: string, text: string, folder: string) => {
      const key = noteKeyOf(folder, fileName);
      void enqueueSave(key, async () => {
        const result = await onSaveContent(
          fileName,
          text,
          baselineHashRef.current.get(key) ?? null,
        );
        if (result.ok) {
          failedSaveRef.current.delete(key);
          if (result.hash) baselineHashRef.current.set(key, result.hash);
        } else {
          // Any failure keeps the text on the failed-save record:
          // the next switch (away or back) retries it instead of
          // dropping it.
          failedSaveRef.current.set(key, text);
          if (result.kind === 'not_found') {
            setOrphan({ fileName, folder, content: text });
          } else if (result.kind === 'conflict') {
            setSaveConflict({ fileName, folder });
          }
        }
      });
    };

    if (note) {
      const noteKey = noteKeyOf(note.folder ?? '', note.fileName);
      if (currentKeyRef.current !== noteKey) {
        const previousFileName = currentFileNameRef.current;
        const previousKey = currentKeyRef.current;
        const previousContent = contentRef.current;
        const previousFolder = currentFolderRef.current;
        // A FAILED save counts as pending: its timer already fired,
        // but the text is not on disk — the flush retries it.
        const hadPendingSave =
          saveTimeoutRef.current !== null ||
          (previousKey !== null && failedSaveRef.current.has(previousKey));
        // Remember where the user left the previous note — caret and
        // editor scroll, plus the preview pane's scroll.
        if (previousKey && textareaRef.current) {
          const ta = textareaRef.current;
          positionsRef.current.set(previousKey, {
            selectionStart: ta.selectionStart ?? 0,
            selectionEnd: ta.selectionEnd ?? 0,
            scrollTop: ta.scrollTop,
            previewScrollTop: previewRef.current?.scrollTop ?? 0,
          });
        }
        // Cancel the previous note's debounce, then flush it immediately.
        // Its closure holds the previous note's text, so clearing it
        // alone drops the last <500ms of typing when the user clicks
        // another note.
        if (saveTimeoutRef.current) {
          clearTimeout(saveTimeoutRef.current);
          saveTimeoutRef.current = null;
        }
        saveVersionRef.current += 1;
        if (hadPendingSave && previousFileName && !previousWasTrash) {
          if (dirtyFileRef.current === previousKey) dirtyFileRef.current = null;
          flushPrevious(previousFileName, previousContent, previousFolder);
        }
        currentFileNameRef.current = note.fileName;
        currentKeyRef.current = noteKey;
        currentFolderRef.current = note.folder ?? '';
        // A note whose last save FAILED comes back with its unsaved
        // text, not the stale disk copy: the failed text is the
        // user's latest work, and adopting the disk text would drop
        // it — history reset included. The disk copy stays the save
        // baseline below, so the retry still conflict-checks
        // against what is actually on disk.
        const failedText = failedSaveRef.current.get(noteKey);
        const adoptText = failedText !== undefined ? failedText : note.content;
        setContent(adoptText);
        setDebouncedContent(adoptText);
        // The preview state is set HERE, in the layout effect, where
        // the new text is known synchronously — the passive effect
        // that used to do it read the outgoing note's content from
        // the ref and left the previous note's HTML up for ~200 ms.
        setPreviewContent(adoptText);
        // The note on disk is the baseline — a blur without an edit must
        // not rewrite the file (and the whole backup).
        lastSavedRef.current = { fileName: note.fileName, content: note.content };
        baselineHashRef.current.set(noteKey, note.contentHash);
        // Per-note history: reuse the note's own undo stack when it has
        // one and it still tracks this content; an external change while
        // the note was closed restarts it. Against adoptText, so a
        // history that tracks the failed text is never reset over it.
        let history = historyMapRef.current.get(noteKey);
        if (!history) {
          history = new EditorHistoryManager(adoptText, 0);
          historyMapRef.current.set(noteKey, history);
        } else if (history.presentContent !== adoptText) {
          history.reset(adoptText, 0);
        }
        historyRef.current = history;
        if (failedText !== undefined && failedText !== note.content) {
          // The restored text is not on disk: mark the note dirty
          // (the external-adopt guard must not overwrite it) and
          // show the failed state — the next edit, blur or switch
          // retries the save.
          dirtyFileRef.current = noteKey;
          setSaveStatus('failed');
          setSaveError(
            'The last save of this note failed. Your edits are still here and will be saved on the next edit, blur, or switch.',
          );
        } else {
          setSaveStatus('saved');
          setSaveError('');
        }
        setSaveConflict((prev) =>
          prev &&
          (prev.fileName !== note.fileName || prev.folder !== (note.folder ?? ''))
            ? null
            : prev,
        );
        // The orphan banner belongs to ITS note: an orphan raised for
        // a different note (folder + name) is cleared on switch — it
        // resurfaces only where it belongs, never over this note.
        setOrphan((prev) =>
          prev && noteKeyOf(prev.folder, prev.fileName) !== noteKey ? null : prev,
        );
        requestAnimationFrame(() => {
          const ta = textareaRef.current;
          if (!ta) return;
          ta.focus();
          const pos = positionsRef.current.get(noteKey);
          if (pos) {
            ta.selectionStart = pos.selectionStart;
            ta.selectionEnd = pos.selectionEnd;
            ta.scrollTop = pos.scrollTop;
            if (gutterRef.current) gutterRef.current.scrollTop = pos.scrollTop;
            // The preview restores a frame later: its HTML renders
            // from the debounced preview state, so the scroll lands
            // once the pane has its content height.
            requestAnimationFrame(() => {
              if (previewRef.current) previewRef.current.scrollTop = pos.previewScrollTop;
            });
          }
          updateGutterWindow();
        });
      } else if (note.content !== contentRef.current && dirtyFileRef.current !== noteKey) {
        // External content change (refresh, restore, backup merge) for the
        // SAME note: adopt it so the editor never shows a stale copy — but
        // never over text that is not on disk yet, which would revert the
        // last keystrokes (and then save the reverted text).
        // The user's caret (clamped) and history are preserved.
        const caret = Math.min(
          textareaRef.current?.selectionStart ?? contentRef.current.length,
          note.content.length,
        );
        setContent(note.content);
        setDebouncedContent(note.content);
        // Same layout-effect preview update as the switch branch:
        // the adopted text is known synchronously here.
        setPreviewContent(note.content);
        // The adopted text IS the saved text — otherwise the next blur
        // rewrites the note (and the whole backup) for no reason.
        lastSavedRef.current = { fileName: note.fileName, content: note.content };
        baselineHashRef.current.set(noteKey, note.contentHash);
        historyRef.current.record(note.content, caret, caret, 'other', true);
      }
    } else {
      // The note went away (deleted, or the scope became empty): flush the
      // pending text before clearing it.
      const previousFileName = currentFileNameRef.current;
      const previousContent = contentRef.current;
      const previousFolder = currentFolderRef.current;
      const previousKey = previousFileName
        ? noteKeyOf(previousFolder, previousFileName)
        : null;
      // A FAILED save counts as pending, as in the switch branch.
      const hadPendingSave =
        saveTimeoutRef.current !== null ||
        (previousKey !== null && failedSaveRef.current.has(previousKey));
      if (saveTimeoutRef.current) {
        clearTimeout(saveTimeoutRef.current);
        saveTimeoutRef.current = null;
      }
      saveVersionRef.current += 1;
      if (hadPendingSave && previousFileName && !previousWasTrash) {
        if (dirtyFileRef.current === noteKeyOf(previousFolder, previousFileName)) {
          dirtyFileRef.current = null;
        }
        flushPrevious(previousFileName, previousContent, previousFolder);
      }
      currentFileNameRef.current = null;
      currentKeyRef.current = null;
      currentFolderRef.current = '';
      lastSavedRef.current = null;
      setContent('');
      setDebouncedContent('');
      historyRef.current = new EditorHistoryManager('', 0);
      setSaveStatus('saved');
    }
    // note.content is in the deps on purpose: an external write to the same
    // note (refresh / restore / backup merge) must reach the textarea. The
    // equality guard above makes our own optimistic autosave a no-op.
    // note.folder is there because the note's identity is folder + name:
    // moving the open note to another folder must re-key its state.
  }, [note?.fileName, note?.folder, note?.content, isTrashView, onSaveContent, enqueueSave]);

  const flushSave = useCallback(async (force = false, hashOverride?: string | null) => {
    // A note that failed to load is read-only: never write it back.
    if (noteLoadErrorRef.current) return;
    if (saveTimeoutRef.current) {
      clearTimeout(saveTimeoutRef.current);
      saveTimeoutRef.current = null;
    }
    if (currentFileNameRef.current && !isTrashView) {
      const fileName = currentFileNameRef.current;
      const key = currentKeyRef.current ?? noteKeyOf(currentFolderRef.current, fileName);
      const text = contentRef.current;
      // nothing changed since the last successful write → no disk
      // write (and no full All Notes.txt rewrite). Ctrl+S forces it.
      const last = lastSavedRef.current;
      if (!force && last && last.fileName === fileName && last.content === text) {
        setSaveStatus('saved');
        setSaveError('');
        return;
      }
      const version = ++saveVersionRef.current;
      setSaveStatus('saving');
      // Serialized per note (see enqueueSave): the baseline hash is
      // read inside the chained task, after any in-flight save for
      // this note has settled and refreshed it — reading it here,
      // before queueing, is what produced false conflict banners.
      const result = await enqueueSave(key, () =>
        onSaveContent(
          fileName,
          text,
          hashOverride !== undefined
            ? hashOverride
            : (baselineHashRef.current.get(key) ?? null),
        ),
      );
      // Failed-save record: a failure here leaves no timer pending,
      // so without this the switch paths would never retry it.
      if (result.ok) failedSaveRef.current.delete(key);
      else failedSaveRef.current.set(key, text);
      // Only report if this is still the latest save for this note —
      // a slow save must not clobber the status of a newer one.
      if (saveVersionRef.current === version) {
        setSaveStatus(result.ok ? 'saved' : 'failed');
        setSaveError(result.ok ? '' : result.error || 'Disk write failed.');
      }
      if (!result.ok && result.kind === 'conflict' && currentKeyRef.current === key) {
        setSaveConflict({ fileName, folder: currentFolderRef.current });
      }
      if (!result.ok && result.kind === 'not_found' && currentKeyRef.current === key) {
        setOrphan({ fileName, folder: currentFolderRef.current, content: text });
      }
      // The saved baseline belongs to the note that is open NOW. A slow
      // save for the previous note finishing after a switch must not
      // overwrite the new note's baseline — that would make the next
      // blur rewrite the new note (and its whole backup) for no reason.
      if (result.ok && currentKeyRef.current === key) {
        if (result.hash) baselineHashRef.current.set(key, result.hash);
        setSaveConflict((prev) =>
          prev && prev.fileName === fileName && prev.folder === currentFolderRef.current
            ? null
            : prev,
        );
        lastSavedRef.current = { fileName, content: text };
        if (contentRef.current === text && dirtyFileRef.current === key) {
          dirtyFileRef.current = null;
        }
      }
    }
  }, [onSaveContent, isTrashView, enqueueSave]);

  // App-level controls: the window close handler awaits flush(), the
  // window-level Ctrl+E calls togglePreview(), App's draft recovery calls
  // adoptDraft(), and the search box's Enter calls focusEditor(). All
  // live here because the save timer and the textarea do.
  useEffect(() => {
    if (!controlsRef) return;
    controlsRef.current = {
      flush: () => flushSave(),
      togglePreview: () =>
        onViewModeChange(viewMode === 'edit' ? 'split' : viewMode === 'split' ? 'preview' : 'edit'),
      adoptDraft: (folder: string, fileName: string, draftContent: string) => {
        // Composite identity: a draft parked for folder A's "x.md"
        // must never be adopted into folder B's open "x.md".
        if (noteKeyOf(folder, fileName) !== currentKeyRef.current || isTrashView) return;
        const caret = textareaRef.current?.selectionStart ?? 0;
        setContent(draftContent);
        historyRef.current.record(draftContent, caret, caret, 'other', true);
        dirtyFileRef.current = noteKeyOf(folder, fileName);
        scheduleSave(draftContent);
        requestAnimationFrame(() => textareaRef.current?.focus());
      },
      focusEditor: () => {
        textareaRef.current?.focus();
      },
      pruneNotes: (keys: string[]) => {
        for (const key of keys) {
          historyMapRef.current.delete(key);
          positionsRef.current.delete(key);
          baselineHashRef.current.delete(key);
          failedSaveRef.current.delete(key);
        }
      },
    };
    return () => {
      controlsRef.current = null;
    };
    // scheduleSave is declared below; it is only read inside the
    // adoptDraft closure (never during render), and it changes identity
    // exactly when flushSave does, so flushSave in the deps keeps the
    // closure fresh.
  }, [controlsRef, flushSave, viewMode, onViewModeChange]);

  // Unmount (window closing): never drop a pending autosave. The
  // close-requested handler in App awaits flush() first, so this is the
  // backstop for any other unmount path.
  useEffect(() => {
    return () => {
      if (saveTimeoutRef.current) {
        clearTimeout(saveTimeoutRef.current);
        saveTimeoutRef.current = null;
      }
      const saved = lastSavedRef.current;
      if (
        currentFileNameRef.current &&
        !wasTrashViewRef.current &&
        // A note that failed to load is read-only — the backstop must
        // not write its (possibly degraded) buffer over the file.
        !noteLoadErrorRef.current &&
        !(saved && saved.fileName === currentFileNameRef.current && saved.content === contentRef.current)
      ) {
        // Pass the note's baseline hash like every other save: a blind
        // save here would silently overwrite an outside change that
        // the conflict check exists to catch.
        const key = currentKeyRef.current;
        void onSaveContentRef.current(
          currentFileNameRef.current,
          contentRef.current,
          key ? (baselineHashRef.current.get(key) ?? null) : null,
        );
      }
    };
  }, []);

  // Menus belong to the note that opened them — a keyboard switch or a
  // deletion underneath must not leave them pointing at the old note.
  useEffect(() => {
    setShowFolderDropdown(false);
    setShowMoreMenu(false);
    closeEditorMenu();
  }, [note?.fileName, closeEditorMenu]);

  // Returning to edit/split (toolbar button or Ctrl+E) puts the caret back
  // in the textarea so typing continues without a click.
  useEffect(() => {
    if (viewMode !== 'preview') {
      requestAnimationFrame(() => textareaRef.current?.focus());
    }
  }, [viewMode]);

  const scheduleSave = useCallback(
    (newContent: string) => {
      if (isTrashView) return;
      // A note that failed to load is read-only: never write it back.
      if (noteLoadErrorRef.current) return;
      if (saveTimeoutRef.current) clearTimeout(saveTimeoutRef.current);
      const fileName = currentFileNameRef.current;
      if (!fileName) return;
      const key = currentKeyRef.current ?? noteKeyOf(currentFolderRef.current, fileName);
      const folder = currentFolderRef.current;
      // this note now holds text that is not on disk yet.
      dirtyFileRef.current = key;
      setSaveStatus('saving');
      const version = ++saveVersionRef.current;
      saveTimeoutRef.current = setTimeout(() => {
        // The timer has fired — clear the ref now. A stale non-null ref
        // would make every later note switch treat the note as unsaved and
        // rewrite it (file + All Notes.txt) with a bumped modifiedAt.
        saveTimeoutRef.current = null;
        if (currentKeyRef.current !== key) return;
        // Park the buffer as a draft on every autosave tick: if the app
        // dies before the save lands, startup recovery offers it back.
        // A successful save clears the draft again.
        const baseHash = baselineHashRef.current.get(key) ?? '';
        void saveDraftNote(fileName, folder, newContent, baseHash).catch(() => {});
        // Serialized per note (see enqueueSave): the save — and its
        // baseline-hash read — runs only after any in-flight save for
        // this note settles, so overlapping saves can't manufacture a
        // false conflict.
        void enqueueSave(key, async () => {
          const result = await onSaveContent(
            fileName,
            newContent,
            baselineHashRef.current.get(key) ?? null,
          );
          // Failed-save record, as in flushSave: the switch-away
          // flush retries a note listed here even though its
          // debounce timer already fired.
          if (result.ok) failedSaveRef.current.delete(key);
          else failedSaveRef.current.set(key, newContent);
          if (saveVersionRef.current === version) {
            setSaveStatus(result.ok ? 'saved' : 'failed');
            setSaveError(result.ok ? '' : result.error || 'Disk write failed.');
          }
          if (!result.ok && result.kind === 'conflict' && currentKeyRef.current === key) {
            setSaveConflict({ fileName, folder });
          }
          if (!result.ok && result.kind === 'not_found' && currentKeyRef.current === key) {
            setOrphan({ fileName, folder, content: newContent });
          }
          // Same rule as in flushSave: a save that finishes after the user
          // switched notes must not overwrite the new note's baseline.
          // (No frontend draft clear here: the backend's save_note
          // clears the note's own draft under its registry lock. A
          // frontend clear raced it — it could delete a NEWER draft
          // parked by the next autosave tick while this save was
          // still in flight.)
          if (result.ok && currentKeyRef.current === key) {
            if (result.hash) baselineHashRef.current.set(key, result.hash);
            setSaveConflict((prev) =>
              prev && prev.fileName === fileName && prev.folder === folder ? null : prev,
            );
            lastSavedRef.current = { fileName, content: newContent };
            if (contentRef.current === newContent && dirtyFileRef.current === key) {
              dirtyFileRef.current = null;
            }
          }
        });
      }, AUTOSAVE_DEBOUNCE_MS);
    },
    [onSaveContent, isTrashView, enqueueSave]
  );

  const handleDelete = async () => {
    if (!note) return;
    // Save the final keystrokes before asking for confirmation. Nothing is
    // marked until the user actually confirms, so cancelling the dialog
    // leaves autosave enabled.
    await flushSave();
    onDeleteNote(note.fileName);
  };

  // Conflict banner: the open note changed on disk underneath the buffer.
  const handleConflictReload = useCallback(async () => {
    const fileName = currentFileNameRef.current;
    if (!fileName) return;
    try {
      const notes = await fetchNotes();
      // Match the folder too: a same-named note in another folder is a
      // different file, and reloading ITS content into this buffer
      // would overwrite this note with the wrong text on the next save.
      const fresh = notes.find(
        (n) => n.fileName === fileName && (n.folder ?? '') === currentFolderRef.current,
      );
      if (!fresh) {
        setOrphan({ fileName, folder: currentFolderRef.current, content: contentRef.current });
        setSaveConflict(null);
        return;
      }
      const caret = Math.min(textareaRef.current?.selectionStart ?? 0, fresh.content.length);
      setContent(fresh.content);
      setDebouncedContent(fresh.content);
      lastSavedRef.current = { fileName, content: fresh.content };
      baselineHashRef.current.set(
        noteKeyOf(currentFolderRef.current, fileName),
        fresh.contentHash,
      );
      historyRef.current.record(fresh.content, caret, caret, 'other', true);
      if (dirtyFileRef.current === noteKeyOf(currentFolderRef.current, fileName)) {
        dirtyFileRef.current = null;
      }
      setSaveConflict(null);
      setSaveStatus('saved');
      setSaveError('');
    } catch {
      // Keep the banner up; the user can retry or pick another action.
    }
  }, []);

  const handleConflictOverwrite = useCallback(() => {
    // expectedHash = null tells the backend to skip the conflict check.
    void flushSave(true, null);
  }, [flushSave]);

  const handleConflictSaveCopy = useCallback(async () => {
    try {
      const created = await createNote(contentRef.current, currentFolderRef.current);
      setSaveConflict(null);
      onNoteCreated?.(created);
    } catch {
      // Keep the banner up; the copy was not created.
    }
  }, [onNoteCreated]);

  // Orphan banner: the note vanished from disk with unsaved text.
  const handleOrphanSaveCopy = useCallback(async () => {
    if (!orphan) return;
    try {
      const created = await createNote(orphan.content, orphan.folder);
      setOrphan(null);
      onNoteCreated?.(created);
    } catch {
      // Keep the banner up; the copy was not created.
    }
  }, [orphan, onNoteCreated]);

  // Previous versions dialog.
  const openRevisions = useCallback(async () => {
    if (!note) return;
    setShowRevisions(true);
    setRevisionsLoading(true);
    try {
      setRevisions(await getNoteRevisions(note.fileName, note.folder ?? ''));
    } catch {
      setRevisions([]);
    } finally {
      setRevisionsLoading(false);
    }
  }, [note]);

  const restoreRevision = useCallback(
    async (id: string) => {
      if (!note) return;
      // A failed-load note is read-only: restoring a version into
      // its buffer would diverge the screen from disk with no way
      // back (autosave and undo are both gated off for it) — the
      // same gate every sibling edit path checks.
      if (noteLoadErrorRef.current) return;
      try {
        const text = await getRevisionContent(note.fileName, note.folder ?? '', id);
        const caret = textareaRef.current?.selectionStart ?? 0;
        setContent(text);
        historyRef.current.record(text, caret, Math.min(caret, text.length), 'other', true);
        scheduleSave(text);
        setShowRevisions(false);
      } catch {
        // Leave the dialog open so the user can pick another version.
      }
    },
    [note, scheduleSave],
  );

  // The selection captured by the beforeinput handler, before the
  // pending edit lands. handleTextChange uses its start as the
  // history step's caret-before.
  const preEditSelectionRef = useRef<{ start: number; end: number } | null>(null);

  const handleTextChange = (e: React.ChangeEvent<HTMLTextAreaElement>) => {
    const val = e.target.value;
    const cursorAfter = e.target.selectionStart ?? val.length;
    const prev = contentRef.current;
    const delta = val.length - prev.length;
    // The caret before the edit, captured by the beforeinput handler.
    // Deriving it from the length delta instead would put it at the
    // old selection's END for a select-and-type edit (select 10 chars,
    // type 1: the delta math lands 9 chars past the selection start),
    // and undo would restore the caret to that wrong spot. The delta
    // derivation remains as the fallback for a change that arrives
    // without a beforeinput.
    const preEdit = preEditSelectionRef.current;
    preEditSelectionRef.current = null;
    const cursorBefore =
      preEdit?.start ?? Math.max(0, Math.min(prev.length, cursorAfter - delta));
    // An edit that REPLACED a selection is its own undo step, never
    // part of a typing/deletion burst: the length delta alone would
    // classify "select 10 chars, type 1" as a deletion and let one
    // Ctrl+Z swallow the replacement together with surrounding text.
    // The beforeinput capture knows the selection was non-collapsed.
    const replacedSelection = preEdit !== null && preEdit.end > preEdit.start;
    const kind: EditKind = replacedSelection
      ? 'other'
      : delta > 0
        ? 'type'
        : delta < 0
          ? 'delete'
          : 'other';
    // A paste/drop (flagged by the beforeinput listener) is recorded
    // as a forced step: one Ctrl+Z removes exactly the pasted text
    // instead of the paste plus whatever typing coalesced into it.
    const forceStep = pastePendingRef.current || replacedSelection;
    pastePendingRef.current = false;
    setContent(val);
    historyRef.current.record(val, cursorBefore, cursorAfter, kind, forceStep);
    scheduleSave(val);
  };

  // beforeinput fires before the change lands, with the inputType
  // that classifies it — the only reliable paste signal (a giant
  // 'type' delta is not: a fast typist with an IME can produce one).
  // It also captures the pre-edit selection for handleTextChange.
  const handleBeforeInput = (e: React.FormEvent<HTMLTextAreaElement>) => {
    preEditSelectionRef.current = {
      start: e.currentTarget.selectionStart ?? 0,
      end: e.currentTarget.selectionEnd ?? 0,
    };
    const inputType = (e.nativeEvent as InputEvent).inputType;
    if (inputType === 'insertFromPaste' || inputType === 'insertFromDrop') {
      pastePendingRef.current = true;
    }
  };

  // Footer caret position: the textarea's onSelect fires for every
  // caret move (click, arrows, typing, selection), so the line/column
  // stays current without a per-render scan of the buffer. The count
  // itself is incremental (lib/caret): it extends from the last
  // computed position instead of scanning from the top of the buffer
  // on every event.
  const caretCacheRef = useRef<CaretLineCache | null>(null);
  const trackCaret = (e: React.SyntheticEvent<HTMLTextAreaElement>) => {
    const pos = e.currentTarget.selectionStart ?? 0;
    const { line, col, cache } = computeCaretLineCol(
      contentRef.current,
      pos,
      caretCacheRef.current,
    );
    caretCacheRef.current = cache;
    setCaretPos((prev) => (prev.line === line && prev.col === col ? prev : { line, col }));
  };

  const applyEdit = useCallback(
    (newValue: string, newCursor: number) => {
      // Read-only (failed-load) notes take no edits through here
      // either — this is the context menu's Cut/Paste path.
      if (noteLoadErrorRef.current) return;
      const cursorBefore = textareaRef.current?.selectionStart ?? newCursor;
      setContent(newValue);
      historyRef.current.record(newValue, cursorBefore, newCursor, 'other', true);
      scheduleSave(newValue);
      requestAnimationFrame(() => {
        if (textareaRef.current) {
          textareaRef.current.selectionStart = newCursor;
          textareaRef.current.selectionEnd = newCursor;
          // Cut/Paste came from the context menu — focus was on the
          // menu button, which unmounts when the menu closes. Without
          // this, typing after a Cut/Paste goes nowhere.
          textareaRef.current.focus();
        }
      });
    },
    [scheduleSave]
  );

  /** Undo/redo: apply the snapshot and restore the caret. */
  const undo = useCallback(() => {
    if (isTrashView) return;
    // A failed-load note is read-only: undoing into its history would
    // put text on screen that autosave (correctly) refuses to write.
    if (noteLoadErrorRef.current) return;
    const prev = historyRef.current.undo();
    if (!prev) return;
    setContent(prev.content);
    scheduleSave(prev.content);
    requestAnimationFrame(() => {
      if (textareaRef.current) {
        textareaRef.current.selectionStart = prev.cursor;
        textareaRef.current.selectionEnd = prev.cursor;
      }
    });
  }, [isTrashView, scheduleSave]);

  const redo = useCallback(() => {
    if (isTrashView) return;
    if (noteLoadErrorRef.current) return;
    const next = historyRef.current.redo();
    if (!next) return;
    setContent(next.content);
    scheduleSave(next.content);
    requestAnimationFrame(() => {
      if (textareaRef.current) {
        textareaRef.current.selectionStart = next.cursor;
        textareaRef.current.selectionEnd = next.cursor;
      }
    });
  }, [isTrashView, scheduleSave]);

  useEffect(() => {
    if (!editorMenu.isOpen) return;
    const handleClickOutside = (e: MouseEvent) => {
      const el = document.getElementById('editor-context-menu');
      if (el && !el.contains(e.target as Node)) closeEditorMenu();
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeEditorMenu();
    };
    window.addEventListener('mousedown', handleClickOutside);
    window.addEventListener('keydown', handleKeyDown);
    return () => {
      window.removeEventListener('mousedown', handleClickOutside);
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [editorMenu.isOpen, closeEditorMenu]);

  const handleEditorContextMenu = (e: React.MouseEvent<HTMLTextAreaElement>) => {
    e.preventDefault();
    setEditorMenu({ isOpen: true, x: e.clientX, y: e.clientY });
  };

  const getSelection = () => {
    const ta = textareaRef.current;
    if (!ta) return { start: 0, end: 0, selected: '' };
    const start = ta.selectionStart ?? 0;
    const end = ta.selectionEnd ?? 0;
    return { start, end, selected: contentRef.current.slice(start, end) };
  };

  const handleMenuCopy = async () => {
    const { selected } = getSelection();
    const text = selected || contentRef.current;
    if (!text) return;
    await safeClipboardCopy(text);
    closeEditorMenu();
  };

  const handleMenuCut = async () => {
    if (isTrashView) return;
    const { start, end, selected } = getSelection();
    if (!selected) return;
    await safeClipboardCopy(selected);
    applyEdit(contentRef.current.slice(0, start) + contentRef.current.slice(end), start);
    closeEditorMenu();
  };

  const handleMenuPaste = async () => {
    if (isTrashView) return;
    let text = '';
    try {
      text = await navigator.clipboard.readText();
    } catch {
      closeEditorMenu();
      return;
    }
    if (!text) {
      closeEditorMenu();
      return;
    }
    const ta = textareaRef.current;
    const start = ta?.selectionStart ?? contentRef.current.length;
    const end = ta?.selectionEnd ?? contentRef.current.length;
    applyEdit(contentRef.current.slice(0, start) + text + contentRef.current.slice(end), start + text.length);
    closeEditorMenu();
  };

  const handleMenuSelectAll = () => {
    textareaRef.current?.select();
    closeEditorMenu();
  };

  // formatting toolbar (standard Markdown toolbar behavior: bold,
  // italic, strikethrough, headings, lists, quote, code, link, image,
  // divider).
  // Same edit pipeline as applyEdit (set content + record history +
  // autosave), but restores a selection RANGE so the user can type over a
  // placeholder (e.g. the "bold text" inside **…**).
  const applyEditRange = useCallback(
    (newValue: string, selStart: number, selEnd: number) => {
      const cursorBefore = textareaRef.current?.selectionStart ?? selStart;
      setContent(newValue);
      historyRef.current.record(newValue, cursorBefore, selStart, 'other', true);
      scheduleSave(newValue);
      requestAnimationFrame(() => {
        if (textareaRef.current) {
          textareaRef.current.selectionStart = selStart;
          textareaRef.current.selectionEnd = selEnd;
          textareaRef.current.focus();
        }
      });
    },
    [scheduleSave]
  );

  type FormatKind =
    | 'bold' | 'italic' | 'strike' | 'code'
    | 'link' | 'image'
    | 'h1' | 'h2' | 'h3'
    | 'bullet' | 'numbered' | 'task' | 'quote'
    | 'codeblock' | 'hr';

  const applyFormat = useCallback(
    (kind: FormatKind) => {
      if (isTrashView) return;
      // Read-only (failed-load) notes take no formatting edits either.
      if (noteLoadErrorRef.current) return;
      const ta = textareaRef.current;
      const content = contentRef.current;
      const start = ta?.selectionStart ?? content.length;
      let end = ta?.selectionEnd ?? content.length;
      // A selection ending exactly on a newline (double-clicking the last
      // word of a line, Shift+Down) does not include the next line — the
      // same rule getSelectedLineBounds already applies to line formats.
      // Trim it here so an inline format never drags the next row in.
      // Trailing spaces/tabs go first: double-clicking a mid-line word
      // grabs the following space, and `**There **` never renders as
      // bold — a closing delimiter preceded by whitespace is not a
      // delimiter at all. The trimmed characters stay in `after`, so
      // nothing is lost; only the marker placement changes.
      while (end > start && (content[end - 1] === ' ' || content[end - 1] === '\t')) end -= 1;
      if (end > start && content[end - 1] === '\n') end -= 1;
      const selected = content.slice(start, end);
      const before = content.slice(0, start);
      const after = content.slice(end);

      // Inline wrap (bold/italic/strike/code): toggle — unwrap when the
      // selection is already wrapped, otherwise wrap it. Empty selection
      // inserts a placeholder with the inner text selected.
      const wrapInline = (marker: string, placeholder: string) => {
        // The selection is already wrapped only when the marker run before
        // it OPENS a span and the run after it CLOSES one. An opener must
        // not be the closer of a previous span, so the character before it
        // must not be a word character (`**old**Hello**` must not unwrap
        // to `**oldHello`). A closer may sit on the next line — markers
        // typed on their own row, `**text\n**` — but only when nothing
        // word-like follows it, or it opens a new span on that row
        // (`**Hello\n**World**` must not eat World's opener). A single `*`
        // must not match the `**` of a bold wrap, on either side.
        const isWordChar = (ch: string | undefined) =>
          ch !== undefined && /[\p{L}\p{N}]/u.test(ch);
        // How many `*` touch the selection on each side. A single `*`
        // must not eat a bold `**` — but a run of 3 (`***`, bold+italic)
        // DOES carry an italic marker on its outer edge, so only a run of
        // exactly 2 blocks the italic unwrap. Counting the run (instead of
        // just testing "ends with **") is what makes bold+italic toggle off
        // cleanly instead of growing a star on every press. The closer may
        // sit on the next line or after spaces, so count it where the
        // closer actually starts.
        const starRunAtEnd = (s: string) => {
          let n = 0;
          for (let i = s.length - 1; i >= 0 && s[i] === '*'; i--) n++;
          return n;
        };
        const starRunAtStart = (s: string) => {
          let n = 0;
          for (let i = 0; i < s.length && s[i] === '*'; i++) n++;
          return n;
        };
        const tickRunAtEnd = (s: string) => {
          let n = 0;
          for (let i = s.length - 1; i >= 0 && s[i] === '`'; i--) n++;
          return n;
        };
        const tickRunAtStart = (s: string) => {
          let n = 0;
          for (let i = 0; i < s.length && s[i] === '`'; i++) n++;
          return n;
        };
        const openRun = marker === '*' ? starRunAtEnd(before) : 0;
        let closeRun = 0;
        if (marker === '*') {
          if (after.startsWith('*')) closeRun = starRunAtStart(after);
          else if (after.startsWith('\n')) closeRun = starRunAtStart(after.slice(1));
          else {
            const sp = after.match(/^[ \t]+/);
            if (sp) closeRun = starRunAtStart(after.slice(sp[0].length));
          }
        }
        // The selection itself may already carry the markers — the user
        // dragged across `**There**`, markers included. Unwrap the
        // selection itself instead of wrapping it a second time:
        // `**There**` + Bold must become `There`, never `****There****`.
        // Same rule as the outer check: a `*` run of exactly 2 is a
        // bold wrap, not italic (`**There**` + Italic adds italic to
        // make `***There***`); a run of 3 is bold+italic, so its outer
        // `*` IS the italic marker and unwraps to `**There**`.
        if (selected.length > 0) {
          let selfInner: string | null = null;
          if (marker === '**' || marker === '~~') {
            if (
              selected.length > marker.length * 2 &&
              selected.startsWith(marker) &&
              selected.endsWith(marker)
            ) {
              selfInner = selected.slice(marker.length, -marker.length);
            }
          } else if (marker === '*') {
            const run = starRunAtStart(selected);
            if (
              selected.length > 2 &&
              selected.startsWith('*') &&
              selected.endsWith('*') &&
              run !== 2
            ) {
              selfInner = selected.slice(1, -1);
            }
          } else if (marker === '`') {
            // Run-aware: a `` ``code`` `` selection unwraps BOTH
            // backticks per side, not one.
            const run = tickRunAtStart(selected);
            if (
              run > 0 &&
              selected.length > run * 2 &&
              selected.endsWith('`'.repeat(run)) &&
              selected[selected.length - run - 1] !== '`'
            ) {
              selfInner = selected.slice(run, -run);
            }
          }
          if (selfInner !== null) {
            const newValue = before + selfInner + after;
            applyEditRange(newValue, start, start + selfInner.length);
            return;
          }
        }
        // For inline code the effective marker is the backtick RUN
        // touching the selection: unwrapping a `` ``code`` `` span
        // removes both backticks per side, not one.
        let effMarker = marker;
        if (marker === '`') {
          const run = tickRunAtEnd(before);
          if (run > 0 && after.startsWith('`'.repeat(run))) {
            effMarker = '`'.repeat(run);
          }
        }
        const beforeRun = before.slice(0, before.length - effMarker.length);
        const openerOk =
          before.endsWith(effMarker) &&
          !isWordChar(beforeRun[beforeRun.length - 1]) &&
          !(marker === '*' && (openRun === 2 || closeRun === 2));
        let closerLen = 0;
        // Chars of the closer to KEEP in the unwrapped text: the spaces
        // between the selection and the closing marker are word separators
        // ("**There **" unwraps to "There ", not "There"), and a newline
        // before a closing marker on its own row is a line break, not
        // part of the marker ("**Hello\n** World" unwraps to
        // "Hello\n World" — without the kept newline the two lines
        // would merge into one).
        let closerKeep = '';
        if (after.startsWith(effMarker)) {
          closerLen = effMarker.length;
        } else if (after.startsWith('\n' + effMarker)) {
          const rest = after.slice(effMarker.length + 1);
          if (rest === '' || !isWordChar(rest[0])) {
            closerLen = effMarker.length + 1;
            closerKeep = '\n';
          }
        } else {
          // Spaces/tabs between the selection and the closing marker, e.g.
          // "**There **" with just "There" selected: the closer is " **".
          // A single `*` must not eat a bold `**` run — but a run of 3
          // (`***`) carries an italic marker on its outer edge, so only a
          // run of exactly 2 blocks the italic unwrap (same rule as above).
          const spaces = after.match(/^[ \t]+/);
          if (spaces) {
            const rest = after.slice(spaces[0].length);
            if (rest.startsWith(effMarker) && !(marker === '*' && starRunAtStart(rest) === 2)) {
              closerLen = spaces[0].length + effMarker.length;
              closerKeep = spaces[0];
            }
          }
        }
        const wrapped = openerOk && closerLen > 0;
        if (wrapped) {
          const newValue = beforeRun + selected + closerKeep + after.slice(closerLen);
          applyEditRange(newValue, start - effMarker.length, end - effMarker.length);
          return;
        }
        // Not wrapped: trailing whitespace stays OUTSIDE the markers. The
        // trim above removes spaces/tabs first and then one newline, so a
        // selection ending "space then newline" ("There \n") still carries
        // the space — and a closing delimiter preceded by whitespace is
        // not a delimiter at all, so "**There **" never renders as bold.
        // Move every trailing space/tab/newline past the closing marker.
        // This runs only after the wrap check above, so a wrapped span
        // whose closer sits on the next row still unwraps instead.
        let sel = selected;
        let aft = after;
        while (
          sel.length > 0 &&
          (sel.endsWith(' ') || sel.endsWith('\t') || sel.endsWith('\n'))
        ) {
          aft = sel.slice(-1) + aft;
          sel = sel.slice(0, -1);
        }
        // Inline code wraps with a fence one longer than the longest
        // backtick run INSIDE the text, so code that itself contains
        // ` or `` survives the wrap (CommonMark's own rule).
        let wrapMarker = marker;
        if (marker === '`') {
          let longest = 0;
          let run = 0;
          for (const ch of sel) {
            run = ch === '`' ? run + 1 : 0;
            if (run > longest) longest = run;
          }
          wrapMarker = '`'.repeat(longest + 1);
        }
        if (sel) {
          const newValue = before + wrapMarker + sel + wrapMarker + aft;
          applyEditRange(newValue, start + wrapMarker.length, start + wrapMarker.length + sel.length);
        } else {
          const newValue = before + wrapMarker + placeholder + wrapMarker + aft;
          applyEditRange(
            newValue,
            start + wrapMarker.length,
            start + wrapMarker.length + placeholder.length
          );
        }
      };

      // Where a collapsed caret lands after a line-prefix edit: its
      // original offset shifted by the length delta of its own line.
      // (For a collapsed caret the touched block IS the caret's line.)
      // The old code sent the caret to the end of the whole block, so
      // the next keystroke landed lines away from where the user was.
      const collapsedCaretFor = (lineStartPos: number, oldBlock: string, newBlockText: string) => {
        const delta = newBlockText.length - oldBlock.length;
        return Math.min(
          lineStartPos + newBlockText.length,
          Math.max(lineStartPos, start + delta),
        );
      };

      // Line prefix (headings/lists/quote): apply to every line the
      // selection touches (or the caret line). Toggle — remove when every
      // line already has the prefix.
      const prefixLines = (prefix: string | ((i: number) => string), strip: RegExp) => {
        const { lineStart, lineEnd } = getSelectedLineBounds(content, start, end);
        const block = content.slice(lineStart, lineEnd);
        const lines = block.split('\n');
        // Blank lines inside the selection are skipped entirely: they
        // take no prefix, and they don't count toward the toggle check
        // (a blank line can never carry the prefix, so counting it
        // would make a fully-prefixed block un-strippable).
        const nonBlank = lines.filter((l) => l.trim() !== '');
        const allHave = nonBlank.length > 0 && nonBlank.every((l) => strip.test(l));
        const nextLines = allHave
          ? lines.map((l) => l.replace(strip, ''))
          : lines.map((l, i) => {
              if (l.trim() === '') return l;
              // A line that already carries the marker keeps it — a
              // numbered line is re-numbered so the sequence stays 1, 2,
              // 3… Prefixing blindly would turn a partial block ("- a", "b")
              // into "- - a".
              if (typeof prefix === 'function') return prefix(i) + l.replace(strip, '');
              return strip.test(l) ? l : prefix + l;
            });
        const newBlock = nextLines.join('\n');
        const newValue = content.slice(0, lineStart) + newBlock + content.slice(lineEnd);
        // With a collapsed cursor the caret stays on its own line,
        // shifted by that line's length delta — selecting the whole
        // block would let the next keystroke delete the prefix. A real
        // multi-line selection stays selected.
        if (start === end) {
          const caret = collapsedCaretFor(lineStart, block, newBlock);
          applyEditRange(newValue, caret, caret);
        } else {
          applyEditRange(newValue, lineStart, lineStart + newBlock.length);
        }
      };

      switch (kind) {
        case 'bold':
          wrapInline('**', 'bold text');
          return;
        case 'italic':
          wrapInline('*', 'italic text');
          return;
        case 'strike':
          wrapInline('~~', 'strikethrough');
          return;
        case 'code':
          wrapInline('`', 'code');
          return;
        case 'link': {
          if (selected) {
            const newValue = before + '[' + selected + '](url)' + after;
            applyEditRange(newValue, start + selected.length + 3, start + selected.length + 6);
          } else {
            const newValue = before + '[text](url)' + after;
            applyEditRange(newValue, start + 1, start + 5);
          }
          return;
        }
        case 'image': {
          if (selected) {
            const newValue = before + '![' + selected + '](url)' + after;
            applyEditRange(newValue, start + selected.length + 4, start + selected.length + 7);
          } else {
            const newValue = before + '![alt](url)' + after;
            applyEditRange(newValue, start + 2, start + 5);
          }
          return;
        }
        case 'h1':
        case 'h2':
        case 'h3': {
          const level = kind === 'h1' ? 1 : kind === 'h2' ? 2 : 3;
          const target = '#'.repeat(level) + ' ';
          const { lineStart, lineEnd } = getSelectedLineBounds(content, start, end);
          const block = content.slice(lineStart, lineEnd);
          const lines = block.split('\n');
          const headingRe = /^#{1,6}\s+/;
          const nextLines = lines.map((l) => {
            // Blank lines take no heading prefix (the same rule
            // prefixLines and the task format apply): prefixing one
            // would turn an empty line into a stray "# ".
            if (l.trim() === '') return l;
            if (l.startsWith(target)) return l.slice(target.length);
            if (headingRe.test(l)) return l.replace(headingRe, target);
            return target + l;
          });
          const newBlock = nextLines.join('\n');
          const newValue = content.slice(0, lineStart) + newBlock + content.slice(lineEnd);
          if (start === end) {
            const caret = collapsedCaretFor(lineStart, block, newBlock);
            applyEditRange(newValue, caret, caret);
          } else {
            applyEditRange(newValue, lineStart, lineStart + newBlock.length);
          }
          return;
        }
        case 'bullet':
          prefixLines('- ', /^- /);
          return;
        case 'numbered': {
          // Continue an existing list: when the nearest non-blank line
          // above the selection is a numbered item, numbering starts
          // after it instead of restarting at 1 (blank lines between
          // don't break the run — loose lists are one list).
          const { lineStart: numLineStart } = getSelectedLineBounds(content, start, end);
          let next = 1;
          const aboveLines = content.slice(0, numLineStart).split('\n');
          for (let i = aboveLines.length - 1; i >= 0; i--) {
            const l = aboveLines[i]!;
            if (l.trim() === '') continue;
            const m = l.match(/^\s*(\d+)[.)]\s/);
            if (m) next = parseInt(m[1]!, 10) + 1;
            break;
          }
          let n = next - 1;
          prefixLines(() => `${++n}. `, /^\d+[.)] /);
          return;
        }
        case 'task': {
          // One button runs the whole task lifecycle, per line:
          // plain -> unchecked task -> checked task -> plain. A
          // bullet or numbered line becomes an unchecked task (its
          // own marker is replaced, never doubled). Indent is kept.
          const { lineStart, lineEnd } = getSelectedLineBounds(content, start, end);
          const block = content.slice(lineStart, lineEnd);
          const lines = block.split('\n');
          const nextLines = lines.map((l) => {
            // Blank lines take no task marker (same rule as
            // prefixLines): a blank line is not a task item.
            if (l.trim() === '') return l;
            // Checked task -> plain (drop the whole `- [x] ` prefix).
            if (/^\s*[-*+]\s*\[[xX]\]\s?/.test(l)) {
              return l.replace(/^(\s*)[-*+]\s*\[[xX]\]\s?/, '$1');
            }
            // Unchecked task -> checked.
            if (/^\s*[-*+]\s*\[ \]\s?/.test(l)) {
              return l.replace(/^(\s*[-*+]\s*\[) (\])/, '$1x$2');
            }
            // Bullet -> unchecked task.
            if (/^\s*[-*+]\s+/.test(l)) {
              return l.replace(/^(\s*)[-*+]\s+/, '$1- [ ] ');
            }
            // Numbered -> unchecked task. Both list delimiters
            // count — LIST_RE, the continuation and the renumber
            // scan all accept [.)], so a "1)" item converts too
            // instead of falling through to the plain branch and
            // keeping its number as text.
            if (/^\s*\d+[.)]\s+/.test(l)) {
              return l.replace(/^(\s*)\d+[.)]\s+/, '$1- [ ] ');
            }
            // Plain -> unchecked task (after any indent).
            return l.replace(/^(\s*)/, '$1- [ ] ');
          });
          const newBlock = nextLines.join('\n');
          const newValue = content.slice(0, lineStart) + newBlock + content.slice(lineEnd);
          if (start === end) {
            const caret = collapsedCaretFor(lineStart, block, newBlock);
            applyEditRange(newValue, caret, caret);
          } else {
            applyEditRange(newValue, lineStart, lineStart + newBlock.length);
          }
          return;
        }
        case 'quote':
          prefixLines('> ', /^> /);
          return;
        case 'codeblock': {
          // Toggle off: the selection sits between a fence line above
          // (``` or ```lang — a language tag must not defeat the
          // toggle) and a closing fence below.
          const openFence = before.match(/```[^\n`]*\n$/);
          const closeRun = after.startsWith('\n```') ? after.slice(1).match(/^`+/) : null;
          if (openFence && closeRun) {
            const openLen = openFence[0].length;
            const newValue =
              before.slice(0, before.length - openLen) +
              selected +
              after.slice(1 + closeRun[0].length);
            applyEditRange(newValue, start - openLen, end - openLen);
            return;
          }
          if (selected) {
            const newValue = before + '```\n' + selected + '\n```' + after;
            applyEditRange(newValue, start + 4, end + 4);
          } else {
            const newValue = before + '```\n\n```' + after;
            applyEditRange(newValue, start + 4, start + 4);
          }
          return;
        }
        case 'hr': {
          const sep = (before === '' || before.endsWith('\n\n') ? '' : before.endsWith('\n') ? '\n' : '\n\n');
          const tail = after.startsWith('\n') ? '' : '\n';
          const insert = sep + '---' + tail;
          const newValue = before + insert + after;
          applyEditRange(newValue, start + insert.length, start + insert.length);
          return;
        }
      }
    },
    [isTrashView, applyEditRange]
  );

  // Flip the Nth task item in the note (`- [ ]` <-> `- [x]`), N in
  // document order — the index the sanitizer stamps on each preview
  // checkbox as `data-task`. The index→source mapping comes from
  // marked's own lexer (findTaskCheckbox), so it counts exactly the
  // tasks the renderer produced — fenced-code lookalikes excluded,
  // blockquote tasks included. Content + history + autosave update,
  // but focus stays where it was: the user clicked in the preview,
  // so stealing focus to the textarea would be jarring (and in
  // preview-only mode there is no visible textarea at all).
  const toggleTaskAtIndex = useCallback(
    (index: number) => {
      if (isTrashView) return;
      // A failed-load note is read-only: its preview checkboxes must
      // not mutate the buffer either (scheduleSave would refuse the
      // write, leaving screen and disk silently diverged, with undo
      // gated off as well).
      if (noteLoadErrorRef.current) return;
      // Snapshot the content NOW, synchronously: the index→position
      // mapping is only valid for the text the user was looking at
      // when they clicked. If the buffer changes while the markdown
      // chunk loads (a keystroke, a note switch), the click is stale
      // — applying it would flip whatever task now sits at the
      // computed position.
      const snapshot = contentRef.current;
      void loadMarkdown()
        .then(({ findTaskCheckbox }) => {
          if (contentRef.current !== snapshot) return;
          const loc = findTaskCheckbox(snapshot, index);
          if (!loc) return;
          const newValue =
            snapshot.slice(0, loc.pos) + (loc.checked ? ' ' : 'x') + snapshot.slice(loc.pos + 1);
          const caret = textareaRef.current?.selectionStart ?? 0;
          setContent(newValue);
          historyRef.current.record(newValue, caret, caret, 'other', true);
          scheduleSave(newValue);
        })
        .catch(() => {
          // Chunk failed to load (loadMarkdown already dropped the
          // memoized rejection, so the next click retries). The
          // preview pane shows the load error with its own retry.
        });
    },
    [isTrashView, scheduleSave]
  );

  // Find-in-note: matches for the current query, computed by the
  // SHARED findRanges from search.ts (the same folder the note search
  // uses): case- and diacritic-insensitive folding with an index map
  // back into the original text, so lengths and positions stay exact
  // even where folding changes a string's length ('İ', final sigma).
  // Capped at 5000 matches; the counter shows "5000+" when capped.
  const findData = useMemo(() => {
    if (!findOpen || !findQuery) {
      return { matches: [] as { start: number; length: number }[], capped: false };
    }
    const { ranges, truncated } = findRanges(content, [findQuery]);
    return {
      matches: ranges.map(([start, end]) => ({ start, length: end - start })),
      capped: truncated,
    };
  }, [findOpen, findQuery, content]);
  const findMatches = findData.matches;

  const selectFindMatch = useCallback(
    (idx: number, focusEditor = true) => {
      const ta = textareaRef.current;
      if (!ta || findMatches.length === 0) return;
      const wrapped = ((idx % findMatches.length) + findMatches.length) % findMatches.length;
      setFindIndex(wrapped);
      const match = findMatches[wrapped]!;
      if (focusEditor) ta.focus();
      ta.setSelectionRange(match.start, match.start + match.length);
    },
    [findMatches],
  );

  // Opening the bar or changing the query selects the FIRST match as
  // soon as matches exist, so there is always a real "current" match:
  // Enter then advances from it (previously nothing was selected on
  // open, and the first Enter jumped straight to the second match).
  // The auto-select does not steal focus — while the user is typing
  // the query, focus stays in the find input.
  const findMatchesRef = useRef(findMatches);
  findMatchesRef.current = findMatches;
  useEffect(() => {
    if (!findOpen) return;
    if (findMatchesRef.current.length === 0) return;
    selectFindMatch(0, false);
    // On open / query change / NOTE SWITCH: the bar reseeds on the new
    // note, so the current match is match 0 of THIS note, never a
    // stale index into the previous one. Plain editing while the bar
    // is open does not reseed (content is not a dep).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [findOpen, findQuery, note?.fileName, note?.folder]);

  const openFind = useCallback(() => {
    const ta = textareaRef.current;
    if (ta && ta.selectionStart !== null && ta.selectionEnd !== null) {
      if (ta.selectionStart !== ta.selectionEnd) {
        setFindQuery(contentRef.current.slice(ta.selectionStart, ta.selectionEnd));
      } else {
        // No selection: seed with the word under the caret.
        const text = contentRef.current;
        const pos = ta.selectionStart;
        const isWord = (ch: string | undefined) =>
          ch !== undefined && /[\p{L}\p{N}_]/u.test(ch);
        if (isWord(text[pos]) || isWord(text[pos - 1])) {
          let s = pos;
          let e = pos;
          while (s > 0 && isWord(text[s - 1])) s--;
          while (e < text.length && isWord(text[e])) e++;
          if (e > s) setFindQuery(text.slice(s, e));
        }
      }
    }
    setFindOpen(true);
    setFindIndex(0);
    requestAnimationFrame(() => {
      findInputRef.current?.focus();
      findInputRef.current?.select();
    });
  }, []);

  const closeFind = useCallback(() => {
    setFindOpen(false);
    textareaRef.current?.focus();
  }, []);

  // Replace (current match) / Replace All: both go through history as
  // ONE forced step and schedule a save, like every other edit. The
  // match ranges come from the same findRanges the find side uses, so
  // what gets replaced is exactly what the counter counts.
  const doReplace = useCallback(
    (all: boolean) => {
      if (isTrashView || noteLoadErrorRef.current || !findQuery) return;
      const text = contentRef.current;
      const { ranges } = findRanges(text, [findQuery]);
      if (ranges.length === 0) return;
      const cursorBefore = textareaRef.current?.selectionStart ?? 0;
      let targets: [number, number][];
      if (all) {
        targets = ranges;
      } else {
        const cur =
          findMatches[Math.min(findIndex, findMatches.length - 1)] ?? null;
        const curRange: [number, number] | undefined = cur
          ? [cur.start, cur.start + cur.length]
          : ranges.find(([s]) => s >= cursorBefore) ?? ranges[0];
        if (!curRange) return;
        targets = [curRange];
      }
      let out = '';
      let last = 0;
      let caret = 0;
      for (const [s, e] of targets) {
        out += text.slice(last, s) + replaceQuery;
        caret = out.length;
        last = e;
      }
      out += text.slice(last);
      setContent(out);
      historyRef.current.record(out, cursorBefore, caret, 'other', true);
      scheduleSave(out);
      // Land on the next match (same ordinal — it is the following
      // occurrence now), once the matches recompute for the new text.
      requestAnimationFrame(() => {
        const matches = findMatchesRef.current;
        const ta = textareaRef.current;
        if (!ta || matches.length === 0) return;
        const idx = Math.min(findIndex, matches.length - 1);
        setFindIndex(idx);
        const m = matches[idx]!;
        ta.setSelectionRange(m.start, m.start + m.length);
      });
    },
    [isTrashView, findQuery, replaceQuery, findMatches, findIndex, scheduleSave],
  );

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const isCtrlOrCmd = e.ctrlKey || e.metaKey;

    // Ctrl+F opens the in-note find bar. App's global Ctrl+F deliberately
    // skips events whose target is this textarea, so this is the only
    // handler that fires for it.
    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      openFind();
      return;
    }

    // F3 / Shift+F3: next / previous find match, while the bar is open.
    if (e.key === 'F3' && findOpen) {
      e.preventDefault();
      selectFindMatch(findIndex + (e.shiftKey ? -1 : 1));
      return;
    }

    // Escape in the editor closes the find bar and keeps focus here.
    if (e.key === 'Escape' && findOpen) {
      e.preventDefault();
      closeFind();
      return;
    }

    // Shift+F10 / the Menu key opens the editor context menu near the
    // caret (the menu clamps itself into the viewport).
    if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
      e.preventDefault();
      const rect = e.currentTarget.getBoundingClientRect();
      setEditorMenu({ isOpen: true, x: rect.left + 32, y: rect.top + 32 });
      return;
    }

    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'b') {
      e.preventDefault();
      applyFormat('bold');
      return;
    }

    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'i') {
      e.preventDefault();
      applyFormat('italic');
      return;
    }

    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      applyFormat('link');
      return;
    }

    // Ctrl/Cmd+S — force an immediate save (autosave already runs, but a
    // manual "save now" is expected muscle memory).
    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 's') {
      e.preventDefault();
      void flushSave(true);
      return;
    }

    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      undo();
      return;
    }

    if ((isCtrlOrCmd && e.key.toLowerCase() === 'y') || (isCtrlOrCmd && e.shiftKey && e.key.toLowerCase() === 'z')) {
      e.preventDefault();
      redo();
      return;
    }

    // Alt+ArrowUp/Down: move the current line(s) up or down.
    if (e.altKey && !isCtrlOrCmd && (e.key === 'ArrowUp' || e.key === 'ArrowDown')) {
      e.preventDefault();
      if (isTrashView || noteLoadErrorRef.current) return;
      const start = e.currentTarget.selectionStart;
      const end = e.currentTarget.selectionEnd;
      const current = contentRef.current;
      const { lineStart, lineEnd } = getSelectedLineBounds(current, start, end);
      const block = current.slice(lineStart, lineEnd);
      let newValue: string;
      let delta: number;
      if (e.key === 'ArrowUp') {
        if (lineStart === 0) return;
        const prevEnd = lineStart - 1;
        const prevStart = current.lastIndexOf('\n', prevEnd - 1) + 1;
        const prev = current.slice(prevStart, prevEnd);
        newValue = current.slice(0, prevStart) + block + '\n' + prev + current.slice(lineEnd);
        delta = -(prev.length + 1);
      } else {
        if (lineEnd >= current.length) return;
        const nextStart = lineEnd + 1;
        const nextEndIdx = current.indexOf('\n', nextStart);
        const nextEnd = nextEndIdx === -1 ? current.length : nextEndIdx;
        const next = current.slice(nextStart, nextEnd);
        newValue = current.slice(0, lineStart) + next + '\n' + block + current.slice(nextEnd);
        delta = next.length + 1;
      }
      setContent(newValue);
      historyRef.current.record(newValue, start, start + delta, 'other', true);
      scheduleSave(newValue);
      requestAnimationFrame(() => {
        const ta = textareaRef.current;
        if (ta) {
          ta.selectionStart = start + delta;
          ta.selectionEnd = end + delta;
        }
      });
      return;
    }

    // Ctrl+D: duplicate the current line (collapsed caret) or the
    // selection.
    if (isCtrlOrCmd && !e.shiftKey && e.key.toLowerCase() === 'd') {
      e.preventDefault();
      if (isTrashView || noteLoadErrorRef.current) return;
      const start = e.currentTarget.selectionStart;
      const end = e.currentTarget.selectionEnd;
      const current = contentRef.current;
      let newValue: string;
      let newStart: number;
      let newEnd: number;
      if (start === end) {
        const { lineStart, lineEnd } = getSelectedLineBounds(current, start, end);
        const line = current.slice(lineStart, lineEnd);
        newValue = current.slice(0, lineEnd) + '\n' + line + current.slice(lineEnd);
        newStart = newEnd = start + line.length + 1;
      } else {
        const selected = current.slice(start, end);
        newValue = current.slice(0, end) + selected + current.slice(end);
        newStart = end;
        newEnd = end + selected.length;
      }
      setContent(newValue);
      historyRef.current.record(newValue, start, newStart, 'other', true);
      scheduleSave(newValue);
      requestAnimationFrame(() => {
        const ta = textareaRef.current;
        if (ta) {
          ta.selectionStart = newStart;
          ta.selectionEnd = newEnd;
        }
      });
      return;
    }

    // Enter: continue the list / task / quote markup on the new line
    // (or exit it on an empty item) — one forced history step.
    if (e.key === 'Enter' && !isCtrlOrCmd && !e.shiftKey && !e.altKey) {
      if (isTrashView) return;
      // Read-only (failed-load) notes must not be edited through Enter
      // either — the textarea's readOnly blocks typing, not this.
      if (noteLoadErrorRef.current) return;
      // An IME composition Enter confirms the composed text — it is
      // not a newline, and must not continue markup.
      if (e.nativeEvent.isComposing) return;
      const start = e.currentTarget.selectionStart;
      const end = e.currentTarget.selectionEnd;
      // Inside a fenced code block the default Enter runs: a "- "
      // line there is code, not a list item.
      if (isCaretInFence(contentRef.current, start)) return;
      const result = enterContinuation(contentRef.current, start, end);
      if (result) {
        e.preventDefault();
        setContent(result.content);
        historyRef.current.record(result.content, start, result.cursor, 'other', true);
        scheduleSave(result.content);
        requestAnimationFrame(() => {
          const ta = textareaRef.current;
          if (ta) {
            ta.selectionStart = result.cursor;
            ta.selectionEnd = result.cursor;
          }
        });
        return;
      }
    }

    // Backspace right after a markup marker removes one markup level
    // (checkbox → list marker → quote level) instead of one character.
    if (e.key === 'Backspace' && !isCtrlOrCmd && !e.altKey && !e.metaKey) {
      if (isTrashView) return;
      // Same read-only gate as Enter: readOnly blocks typing, not this.
      if (noteLoadErrorRef.current) return;
      if (e.nativeEvent.isComposing) return;
      const start = e.currentTarget.selectionStart;
      if (start === e.currentTarget.selectionEnd) {
        // Inside a fenced code block, Backspace deletes one character
        // as usual — the marker levels are code there, not markup.
        if (isCaretInFence(contentRef.current, start)) return;
        const result = backspaceMarkup(contentRef.current, start);
        if (result) {
          e.preventDefault();
          setContent(result.content);
          historyRef.current.record(result.content, start, result.cursor, 'other', true);
          scheduleSave(result.content);
          requestAnimationFrame(() => {
            const ta = textareaRef.current;
            if (ta) {
              ta.selectionStart = result.cursor;
              ta.selectionEnd = result.cursor;
            }
          });
          return;
        }
      }
    }

    if (e.key === 'Tab') {
      // The gates run BEFORE preventDefault: in Trash (or on a
      // failed-load note) the textarea is read-only, and swallowing
      // Tab there would trap keyboard focus inside it forever.
      if (isTrashView) return;
      // Read-only (failed-load) notes must not be edited through Tab
      // either — the textarea's readOnly blocks typing, not this.
      if (noteLoadErrorRef.current) return;
      e.preventDefault();
      const start = e.currentTarget.selectionStart;
      const end = e.currentTarget.selectionEnd;
      const current = contentRef.current;
      // A selection ending exactly on a newline does not include the next
      // line, so the touched block is computed precisely.
      const { lineStart, lineEnd } = getSelectedLineBounds(current, start, end);
      const lines = current.slice(lineStart, lineEnd).split('\n');

      const removedForLine = (line: string): number => {
        const m = line.match(/^( {1,2}|\t)/);
        return m && m[1] ? m[1].length : 0;
      };

      let nextLines: string[];
      let newStart: number;
      let newEnd: number;

      if (e.shiftKey) {
        // Shift+Tab: outdent every touched line. Each line loses at most
        // one tab or two spaces.
        let totalRemoved = 0;
        const removedPerLine: number[] = [];
        nextLines = lines.map((line) => {
          const removed = removedForLine(line);
          removedPerLine.push(removed);
          totalRemoved += removed;
          return removed > 0 ? line.slice(removed) : line;
        });
        const firstRemoved = removedPerLine[0] ?? 0;
        const caretInFirstLine = Math.max(0, start - lineStart);
        const removedBeforeStart = Math.min(firstRemoved, caretInFirstLine);
        const lastLine = lines[lines.length - 1] ?? '';
        const lastRemoved = removedPerLine[removedPerLine.length - 1] ?? 0;
        const lastLineStart = lineEnd - lastLine.length;
        const endOffsetInLast = Math.max(0, end - lastLineStart);
        const removedBeforeEnd =
          totalRemoved - lastRemoved + Math.min(lastRemoved, endOffsetInLast);
        newStart = start - removedBeforeStart;
        newEnd = Math.max(newStart, end - removedBeforeEnd);
      } else {
        // Tab: indent every touched line by two spaces.
        nextLines = lines.map((line) => '  ' + line);
        newStart = start + 2;
        newEnd = end + 2 * lines.length;
      }

      const newBlock = nextLines.join('\n');
      const newText = current.slice(0, lineStart) + newBlock + current.slice(lineEnd);
      setContent(newText);
      historyRef.current.record(newText, start, newStart, 'other', true);
      scheduleSave(newText);
      requestAnimationFrame(() => {
        if (textareaRef.current) {
          textareaRef.current.selectionStart = newStart;
          textareaRef.current.selectionEnd = newEnd;
        }
      });
    }
  };

  // Keep the line-number gutter scrolled in sync with the textarea, and
  // drive the preview pane in split view (unless the preview is the one
  // driving right now). The gutter follows immediately; the cross-pane
  // sync is coalesced to one run per animation frame.
  const handleTextareaScroll = () => {
    if (gutterRef.current && textareaRef.current) {
      gutterRef.current.scrollTop = textareaRef.current.scrollTop;
    }
    updateGutterWindow();
    const mark = syncMarkRef.current;
    if (mark && mark.source === 'preview' && performance.now() - mark.at < 100) return;
    if (editorSyncRafRef.current !== null) return;
    editorSyncRafRef.current = requestAnimationFrame(() => {
      editorSyncRafRef.current = null;
      syncPreviewToEditor();
    });
  };

  useEffect(() => {
    const handleOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      // The portal menu lives outside folderDropdownRef, so check both.
      if (
        folderDropdownRef.current && !folderDropdownRef.current.contains(target) &&
        !(folderPortalRef.current && folderPortalRef.current.contains(target))
      ) {
        setShowFolderDropdown(false);
      }
    };
    // Escape closes the dropdown as well as an outside click.
    const handleEsc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setShowFolderDropdown(false);
    };
    if (showFolderDropdown) {
      window.addEventListener('mousedown', handleOutside);
      window.addEventListener('keydown', handleEsc);
    }
    return () => {
      window.removeEventListener('mousedown', handleOutside);
      window.removeEventListener('keydown', handleEsc);
    };
  }, [showFolderDropdown]);

  // Measure the folder button and clamp the portal menu inside the viewport.
  useLayoutEffect(() => {
    if (!showFolderDropdown || !folderButtonRef.current) {
      setFolderMenuPos(null);
      return;
    }
    const measure = () => {
      const btn = folderButtonRef.current;
      if (!btn) return;
      const rect = btn.getBoundingClientRect();
      const menuW = 192; // w-48
      const menuH = 220; // header + "No folder" + folder rows, clamped
      const x = Math.max(8, Math.min(rect.left, window.innerWidth - menuW - 8));
      const y = Math.max(8, Math.min(rect.bottom + 8, window.innerHeight - menuH - 8));
      setFolderMenuPos({ x, y });
    };
    measure();
    window.addEventListener('resize', measure);
    return () => window.removeEventListener('resize', measure);
  }, [showFolderDropdown]);

  // "More" overflow menu: outside-click + Escape + viewport-clamped position.
  useEffect(() => {
    const handleOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        moreButtonRef.current && !moreButtonRef.current.contains(target) &&
        !(morePortalRef.current && morePortalRef.current.contains(target))
      ) {
        setShowMoreMenu(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setShowMoreMenu(false);
    };
    if (showMoreMenu) {
      window.addEventListener('mousedown', handleOutside);
      window.addEventListener('keydown', handleKeyDown);
    }
    return () => {
      window.removeEventListener('mousedown', handleOutside);
      window.removeEventListener('keydown', handleKeyDown);
    };
  }, [showMoreMenu]);

  useLayoutEffect(() => {
    if (!showMoreMenu || !moreButtonRef.current) {
      setMoreMenuPos(null);
      return;
    }
    const measure = () => {
      const btn = moreButtonRef.current;
      if (!btn) return;
      const rect = btn.getBoundingClientRect();
      const menuW = 208; // w-52
      const menuH = 264; // six actions + divider, clamped
      const x = Math.max(8, Math.min(rect.right - menuW, window.innerWidth - menuW - 8));
      const y = Math.max(8, Math.min(rect.bottom + 8, window.innerHeight - menuH - 8));
      setMoreMenuPos({ x, y });
    };
    measure();
    window.addEventListener('resize', measure);
    return () => window.removeEventListener('resize', measure);
  }, [showMoreMenu]);

  const handleCopyMarkdown = async () => {
    if (!contentRef.current) return;
    const ok = await safeClipboardCopy(contentRef.current);
    if (ok) {
      setCopyFeedback(true);
      setTimeout(() => setCopyFeedback(false), 1500);
    }
  };

  const handleDownloadMarkdown = () => {
    if (!note) return;
    const blob = new Blob([contentRef.current], { type: 'text/markdown;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = note.fileName;
    a.click();
    // revoking immediately races WebView2 starting the download, so
    // the revoke waits a second.
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  // Word/char stats and tags recompute on a 500 ms debounce (the
  // autosave tick's cadence), not per keystroke — they walk the whole
  // buffer. The gutter's line count stays per-keystroke (one split).
  const [debouncedContent, setDebouncedContent] = useState('');
  useEffect(() => {
    const t = setTimeout(() => setDebouncedContent(contentRef.current), 500);
    return () => clearTimeout(t);
  }, [content]);
  const stats = useMemo(() => calculateTextStats(debouncedContent), [debouncedContent]);
  const tags = useMemo(() => extractNoteTags(debouncedContent), [debouncedContent]);
  // A newline-count loop, not a split: the count runs per keystroke,
  // and splitting built an array of every line in the note just to
  // measure its length.
  const totalLines = useMemo(() => {
    let n = 1;
    for (let i = 0; i < content.length; i++) {
      if (content[i] === '\n') n++;
    }
    return n;
  }, [content]);
  // The gutter renders only the visible window of line numbers (a
  // 40-line margin on each side), padded with spacers so its scroll
  // geometry matches the textarea's exactly. The old code rendered a
  // flat prefix capped at 5000 rows: past the cap the numbers simply
  // stopped while the text kept scrolling — a permanent desync.
  const [gutterRange, setGutterRange] = useState<{ start: number; end: number }>({
    start: 1,
    end: 200,
  });
  const updateGutterWindow = useCallback(() => {
    const ta = textareaRef.current;
    if (!ta) return;
    const lineHeightPx = settings.editorFontSize * 1.7;
    const first = Math.floor(ta.scrollTop / lineHeightPx) + 1;
    const visible = Math.ceil(ta.clientHeight / lineHeightPx) + 1;
    const start = Math.max(1, first - 40);
    const end = first + visible + 40;
    setGutterRange((prev) =>
      prev.start === start && prev.end === end ? prev : { start, end },
    );
  }, [settings.editorFontSize]);
  const editorFontSize = settings.editorFontSize;
  // Editor font family. System = the app font (Segoe UI stack); Serif =
  // Georgia, easier on the eyes for long reading; Mono = Cascadia Mono.
  // The textarea and gutter pin fontWeight 400, so the "Bold interface
  // text" setting can never bold what the user writes.
  const editorFontFamily =
    settings.editorFontFamily === 'serif'
      ? "Georgia, 'Times New Roman', serif"
      : settings.editorFontFamily === 'mono'
        ? 'var(--font-mono)'
        : 'var(--font-sans)';
  const editorFontLabel =
    settings.editorFontFamily === 'serif'
      ? 'Serif'
      : settings.editorFontFamily === 'mono'
        ? 'Mono'
        : 'System';
  const readingMinutes = stats.readingTimeMinutes;
  // The preview is only parsed while it is visible. In edit mode the
  // preview pane is not rendered at all, so parsing on every keystroke
  // would burn the whole marked + sanitize pass for nothing (measured:
  // ~18ms per keystroke on a 50KB note, ~74ms on a 200KB note, before
  // the sanitize walk on top). The last rendered HTML is kept in a ref
  // and returned as-is while editing; switching to preview or split
  // re-runs this memo (viewMode is a dep) and parses the current text.
  // Large notes (>300 KB) skip the preview re-parse per keystroke: the
  // preview shows the last rendered version instead of janking the UI.
  const lastRenderedHtmlRef = useRef('');
  // The preview renders a 200 ms-debounced copy of the buffer; switching
  // notes or view modes renders the current text immediately.
  const [previewContent, setPreviewContent] = useState('');
  useEffect(() => {
    setPreviewContent(contentRef.current);
  }, [note?.fileName, viewMode]);
  useEffect(() => {
    if (viewMode === 'edit') return;
    const t = setTimeout(() => setPreviewContent(contentRef.current), 200);
    return () => clearTimeout(t);
  }, [content, viewMode]);

  // Relative image srcs in the preview resolve against the note's folder
  // inside the data dir's Notes/ tree, through Tauri's asset protocol.
  // The path is normalized segment by segment against that folder: '.'
  // drops, '..' pops one level, and a '..' that would climb OUT of the
  // note's folder refuses the rewrite (the raw src is returned, and the
  // sanitizer drops it) — a note must not pull images from elsewhere on
  // disk through the asset protocol.
  const resolveImage = useCallback(
    (src: string): string => {
      if (!isTauri() || !dataDir) return src;
      const sep = dataDir.includes('\\') ? '\\' : '/';
      const base = currentFolderRef.current
        ? `${dataDir}${sep}Notes${sep}${currentFolderRef.current}`
        : `${dataDir}${sep}Notes`;
      const parts: string[] = [];
      for (const rawSeg of src.split(/[/\\]/)) {
        // Percent-decode each segment on its own (a file named
        // "my pic.png" arrives as "my%20pic.png"): guarded, because a
        // malformed % sequence must not kill the whole rewrite — the
        // raw segment is used instead. A segment that decodes INTO a
        // path separator is refused outright: it was never one path
        // segment to begin with.
        let seg = rawSeg;
        try {
          seg = decodeURIComponent(rawSeg);
        } catch {
          seg = rawSeg;
        }
        if (seg.includes('/') || seg.includes('\\')) return src;
        if (seg === '' || seg === '.') continue;
        if (seg === '..') {
          if (parts.length === 0) return src;
          parts.pop();
        } else {
          parts.push(seg);
        }
      }
      try {
        return convertFileSrc([base, ...parts].join(sep));
      } catch {
        return src;
      }
    },
    [dataDir],
  );

  const [renderedHtml, setRenderedHtml] = useState('');
  // A failed markdown-chunk load shows a visible error (with retry) in
  // the preview pane instead of a silently blank pane.
  const [previewError, setPreviewError] = useState(false);
  const [previewRetry, setPreviewRetry] = useState(0);
  useEffect(() => {
    if (viewMode === 'edit') return; // keep the last HTML; the pane is hidden
    if (previewContent.length > 300 * 1024) {
      const paused =
        '<p><em>Preview paused for very large notes — switch to Edit (Ctrl+E) to keep editing.</em></p>';
      renderedHtmlRef.current = paused;
      setRenderedHtml(paused);
      return;
    }
    let cancelled = false;
    void loadMarkdown()
      .then(({ renderMarkdown }) => {
        if (cancelled) return;
        // A renderMarkdown throw lands in the .catch below and shows
        // the preview error (with Retry) — never a silent blank pane.
        const html = renderMarkdown(previewContent || '*No content yet*', { resolveImage });
        lastRenderedHtmlRef.current = html;
        renderedHtmlRef.current = html;
        setRenderedHtml(html);
        setPreviewError(false);
      })
      .catch(() => {
        if (cancelled) return;
        setPreviewError(true);
      });
    return () => {
      cancelled = true;
    };
  }, [previewContent, viewMode, resolveImage, previewRetry]);

  // Split-view scroll sync via data-line anchors. Each pane converts its
  // scroll position to a source line (interpolating between anchors) and
  // drives the other pane; syncMarkRef marks the driver so the driven
  // pane's own scroll event does not bounce back.
  // The preview pane resizing (window resize, split drag) invalidates
  // the anchor cache: wrapped lines move every anchor below them.
  useEffect(() => {
    const container = previewRef.current;
    if (!container || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => {
      anchorsCacheRef.current = null;
    });
    ro.observe(container);
    return () => ro.disconnect();
    // note.fileName is a dep on purpose: the preview div remounts on
    // every note switch (its wrapper is keyed by file name), so an
    // observer bound only on viewMode would keep watching the
    // detached pane from before the switch.
  }, [viewMode, note?.fileName]);

  const previewAnchors = useCallback((): { line: number; top: number }[] => {
    const container = previewRef.current;
    if (!container) return [];
    const cached = anchorsCacheRef.current;
    if (
      cached &&
      cached.html === renderedHtmlRef.current &&
      cached.width === container.clientWidth
    ) {
      return cached.anchors;
    }
    const cRect = container.getBoundingClientRect();
    const out: { line: number; top: number }[] = [];
    container.querySelectorAll<HTMLElement>('[data-line]').forEach((el) => {
      const line = Number(el.dataset.line);
      if (!Number.isFinite(line)) return;
      out.push({
        line,
        top: el.getBoundingClientRect().top - cRect.top + container.scrollTop,
      });
    });
    const anchors = out.sort((a, b) => a.line - b.line);
    anchorsCacheRef.current = {
      html: renderedHtmlRef.current,
      width: container.clientWidth,
      anchors,
    };
    return anchors;
  }, []);

  const syncPreviewToEditor = useCallback(() => {
    const ta = textareaRef.current;
    const container = previewRef.current;
    if (!ta || !container || viewMode !== 'split') return;
    // Wrap mode (line numbers off): a visual row is not a source
    // line — long paragraphs wrap to many rows — so the line math
    // below would drift further ahead with every wrapped line. Sync
    // by scroll fraction instead; it is exact at both ends and
    // monotonic in between.
    if (!settings.lineNumbers) {
      const taMax = ta.scrollHeight - ta.clientHeight;
      const frac = taMax > 0 ? ta.scrollTop / taMax : 0;
      syncMarkRef.current = { source: 'editor', at: performance.now() };
      container.scrollTop = frac * Math.max(0, container.scrollHeight - container.clientHeight);
      return;
    }
    const lineHeightPx = settings.editorFontSize * 1.7;
    const topLine = ta.scrollTop / lineHeightPx + 1;
    const anchors = previewAnchors();
    if (anchors.length === 0) return;
    let target: number;
    if (topLine <= anchors[0]!.line) {
      target = anchors[0]!.top;
    } else {
      target = container.scrollHeight;
      for (let i = 0; i < anchors.length; i++) {
        const a = anchors[i]!;
        const b = anchors[i + 1];
        if (!b || topLine < b.line) {
          target = b
            ? a.top + ((topLine - a.line) / Math.max(1, b.line - a.line)) * (b.top - a.top)
            : a.top;
          break;
        }
      }
    }
    syncMarkRef.current = { source: 'editor', at: performance.now() };
    container.scrollTop = Math.max(0, target - 32);
  }, [previewAnchors, viewMode, settings.editorFontSize, settings.lineNumbers]);

  const syncEditorToPreview = useCallback(() => {
    const ta = textareaRef.current;
    const container = previewRef.current;
    if (!ta || !container || viewMode !== 'split') return;
    // Wrap mode: scroll fraction, mirroring syncPreviewToEditor —
    // the anchor/line math assumes one visual row per source line.
    if (!settings.lineNumbers) {
      const pvMax = container.scrollHeight - container.clientHeight;
      const frac = pvMax > 0 ? container.scrollTop / pvMax : 0;
      syncMarkRef.current = { source: 'preview', at: performance.now() };
      ta.scrollTop = frac * Math.max(0, ta.scrollHeight - ta.clientHeight);
      if (gutterRef.current) gutterRef.current.scrollTop = ta.scrollTop;
      return;
    }
    const anchors = previewAnchors();
    if (anchors.length === 0) return;
    const pos = container.scrollTop + 32;
    let line = anchors[0]!.line;
    for (let i = 0; i < anchors.length; i++) {
      const a = anchors[i]!;
      const b = anchors[i + 1];
      if (!b || pos < b.top) {
        line = b
          ? a.line + ((pos - a.top) / Math.max(1, b.top - a.top)) * (b.line - a.line)
          : a.line;
        break;
      }
    }
    const lineHeightPx = settings.editorFontSize * 1.7;
    syncMarkRef.current = { source: 'preview', at: performance.now() };
    ta.scrollTop = Math.max(0, (line - 1) * lineHeightPx);
    if (gutterRef.current) gutterRef.current.scrollTop = ta.scrollTop;
  }, [previewAnchors, viewMode, settings.editorFontSize, settings.lineNumbers]);

  const handlePreviewScroll = useCallback(() => {
    // Ignore the echo of our own drive: the preview's scroll event
    // from syncPreviewToEditor lands within the ~100 ms guard window.
    const mark = syncMarkRef.current;
    if (mark && mark.source === 'editor' && performance.now() - mark.at < 100) return;
    if (previewSyncRafRef.current !== null) return;
    previewSyncRafRef.current = requestAnimationFrame(() => {
      previewSyncRafRef.current = null;
      syncEditorToPreview();
    });
  }, [syncEditorToPreview]);

  if (!note) {
    return (
      <main className="flex-1 h-full flex flex-col items-center justify-center p-8 text-center select-none animate-fade-in">
        {orphan && (
          <div
            className="mb-6 px-4 py-2.5 flex flex-wrap items-center justify-between gap-3 rounded-2xl text-xs text-left"
            style={{
              background: 'var(--glass-strong)',
              border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
              color: 'var(--text)',
            }}
          >
            <span className="flex items-center gap-2 font-medium">
              <AlertTriangle className="w-3.5 h-3.5 theme-danger" />
              A note you were editing was deleted outside Folio. Its text is still here.
            </span>
            <span className="flex items-center gap-2 shrink-0">
              <button
                onClick={() => void handleOrphanSaveCopy()}
                className="px-3 py-1.5 rounded-lg btn-accent font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
              >
                Save a copy
              </button>
              <button
                onClick={() => setOrphan(null)}
                className="px-3 py-1.5 rounded-lg btn-ghost theme-muted font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
              >
                Discard
              </button>
            </span>
          </div>
        )}
        <div className="w-16 h-16 rounded-3xl glass flex items-center justify-center theme-accent mb-4">
          <Sparkles className="w-8 h-8 opacity-90" />
        </div>
        <h2 className="text-base font-bold tracking-tight theme-text">No Note Selected</h2>
        <p className="text-xs theme-muted max-w-sm mt-1.5 leading-relaxed">
          Select a note from the left sidebar or click below to start writing. Your first line becomes the note. Everything is autosaved.
        </p>
        <button
          onClick={onNewNote}
          className="mt-5 px-5 py-2.5 rounded-2xl btn-accent font-semibold text-xs transition-all duration-150 hover:scale-105 active:scale-95 flex items-center gap-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
        >
          <Edit3 className="w-4 h-4" />
          <span>Write a note</span>
        </button>
      </main>
    );
  }

  const viewModeOptions: { id: ViewMode; label: string; title: string; icon: React.ReactNode; hidden?: boolean }[] = [
    { id: 'edit', label: 'Edit', title: 'Edit mode', icon: <Edit3 className="w-3.5 h-3.5" /> },
    { id: 'split', label: 'Split', title: 'Split view (Edit + Preview)', icon: <Columns className="w-3.5 h-3.5" />, hidden: true },
    { id: 'preview', label: 'Preview', title: 'Markdown preview (Ctrl+E)', icon: <Eye className="w-3.5 h-3.5" /> },
  ];

  const iconBtnClass =
    'p-1.5 rounded-xl theme-muted hover:text-[var(--text)] hover:bg-[var(--raised)] transition-all duration-150 hover:scale-[1.06] active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60 disabled:opacity-40 disabled:cursor-not-allowed disabled:hover:scale-100';

  // The gutter's rendered window, clamped to the note's real extent.
  const gutterLineHeightPx = editorFontSize * 1.7;
  const gutterStart = Math.min(gutterRange.start, totalLines);
  const gutterEnd = Math.min(Math.max(gutterRange.end, gutterStart), totalLines);

  return (
    <main className="flex-1 h-full flex flex-col min-w-0 overflow-hidden">
      <div key={note.fileName} className="flex-1 flex flex-col min-h-0 animate-fade-in">
        {isTrashView && (
          <div
            className="shrink-0 mx-3 mt-2.5 px-4 py-2.5 flex flex-wrap items-center justify-between gap-3 rounded-2xl text-xs animate-slide-in"
            style={{
              background: 'var(--glass-strong)',
              border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
              boxShadow: 'inset 0 1px 0 var(--glass-highlight)',
              color: 'var(--text)',
            }}
          >
            <span className="flex items-center gap-2 theme-danger font-medium">
              <AlertTriangle className="w-3.5 h-3.5" />
              This note is in Trash — it is read-only here.
            </span>
            <span className="flex items-center gap-2 shrink-0">
              {onRestoreNote && (
                <button
                  onClick={() => onRestoreNote(note.fileName)}
                  className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg btn-accent font-semibold transition-all duration-150 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
                >
                  <RotateCcw className="w-3 h-3" />
                  Restore
                </button>
              )}
              {onDeleteForever && (
                <button
                  onClick={() => onDeleteForever(note.fileName)}
                  className="px-3 py-1.5 rounded-lg border font-semibold theme-danger transition-all duration-150 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--danger)]/60"
                  style={{ borderColor: 'color-mix(in srgb, var(--danger) 40%, transparent)' }}
                >
                  Delete forever
                </button>
              )}
              {onEmptyTrash && (
                <button
                  onClick={onEmptyTrash}
                  className="px-3 py-1.5 rounded-lg btn-ghost theme-muted font-semibold transition-all duration-150 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
                >
                  Empty Trash
                </button>
              )}
            </span>
          </div>
        )}

        {note.loadError && (
          <div
            className="shrink-0 mx-3 mt-2.5 px-4 py-2.5 flex items-center gap-2 rounded-2xl text-xs animate-slide-in"
            style={{
              background: 'var(--glass-strong)',
              border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
              color: 'var(--text)',
            }}
          >
            <AlertTriangle className="w-3.5 h-3.5 theme-danger shrink-0" />
            <span>
              This note could not be read ({note.loadError}) — it is read-only here so the file on
              disk stays untouched.
            </span>
          </div>
        )}

        {!note.loadError && note.needsTranscode && !isTrashView && (
          <p className="shrink-0 mx-3 mt-2.5 px-1 text-[11px] theme-muted">
            This file will be converted to UTF-8 when saved.
          </p>
        )}

        {saveConflict && saveConflict.fileName === note.fileName && saveConflict.folder === (note.folder ?? '') && !isTrashView && (
          <div
            className="shrink-0 mx-3 mt-2.5 px-4 py-2.5 flex flex-wrap items-center justify-between gap-3 rounded-2xl text-xs animate-slide-in"
            style={{
              background: 'var(--glass-strong)',
              border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
              color: 'var(--text)',
            }}
          >
            <span className="flex items-center gap-2 font-medium">
              <AlertTriangle className="w-3.5 h-3.5 theme-danger" />
              This note changed outside Folio. Your edits here are not saved yet.
            </span>
            <span className="flex items-center gap-2 shrink-0">
              <button
                onClick={() => void handleConflictReload()}
                className="px-3 py-1.5 rounded-lg btn-accent font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
              >
                Reload from disk
              </button>
              <button
                onClick={handleConflictOverwrite}
                className="px-3 py-1.5 rounded-lg border font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
                style={{ borderColor: 'var(--glass-border)' }}
              >
                Overwrite
              </button>
              <button
                onClick={() => void handleConflictSaveCopy()}
                className="px-3 py-1.5 rounded-lg btn-ghost theme-muted font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
              >
                Save a copy
              </button>
            </span>
          </div>
        )}

        {orphan && orphan.fileName === note.fileName && orphan.folder === (note.folder ?? '') && (
          <div
            className="shrink-0 mx-3 mt-2.5 px-4 py-2.5 flex flex-wrap items-center justify-between gap-3 rounded-2xl text-xs animate-slide-in"
            style={{
              background: 'var(--glass-strong)',
              border: '1px solid color-mix(in srgb, var(--danger) 30%, var(--glass-border))',
              color: 'var(--text)',
            }}
          >
            <span className="flex items-center gap-2 font-medium">
              <AlertTriangle className="w-3.5 h-3.5 theme-danger" />
              This note was deleted outside Folio while you were editing it.
            </span>
            <span className="flex items-center gap-2 shrink-0">
              <button
                onClick={() => void handleOrphanSaveCopy()}
                className="px-3 py-1.5 rounded-lg btn-accent font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
              >
                Save a copy
              </button>
              <button
                onClick={() => setOrphan(null)}
                className="px-3 py-1.5 rounded-lg btn-ghost theme-muted font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
              >
                Discard
              </button>
            </span>
          </div>
        )}

        <div className="h-12 mx-3 mt-2.5 px-3 flex items-center justify-between gap-4 select-none glass-panel !rounded-2xl shrink-0">
          <div className="flex items-center gap-2 relative min-w-0" ref={folderDropdownRef}>
            <button
              ref={folderButtonRef}
              onClick={() => !isTrashView && setShowFolderDropdown(!showFolderDropdown)}
              disabled={isTrashView}
              className="flex items-center gap-1.5 px-3 py-1.5 rounded-xl text-xs font-medium btn-ghost hover:scale-[1.03] active:scale-95 transition-all duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)] disabled:opacity-60 disabled:cursor-not-allowed disabled:hover:scale-100"
              title={isTrashView ? 'Trashed note — restore it to move it' : 'Move note to folder'}
            >
              <FolderInput className="w-3.5 h-3.5 theme-accent" />
              <span className="truncate max-w-[130px]">{note.folder ? note.folder : 'No folder'}</span>
            </button>

            <button
              onClick={() => !isTrashView && onPinToggle(note.fileName)}
              disabled={isTrashView}
              className={`p-1.5 rounded-xl transition-all duration-150 hover:scale-[1.06] active:scale-95 border focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60 disabled:opacity-60 disabled:cursor-not-allowed disabled:hover:scale-100 ${
                note.pinned
                  ? 'text-amber-500 bg-amber-400/15 border-amber-400/30'
                  : 'theme-muted border-transparent hover:bg-[var(--raised)]'
              }`}
              title={note.pinned ? 'Unpin note' : 'Pin note (Ctrl+Shift+P)'}
            >
              {note.pinned ? <Pin className="w-3.5 h-3.5 fill-amber-500/30" /> : <PinOff className="w-3.5 h-3.5 opacity-50" />}
            </button>
          </div>
          {showFolderDropdown && !isTrashView && createPortal(
            <div
              ref={folderPortalRef}
              role="menu"
              aria-label="Move note to folder"
              onKeyDown={folderMenuKeys.onKeyDown}
              style={{
                position: 'fixed',
                left: `${folderMenuPos?.x ?? 8}px`,
                top: `${folderMenuPos?.y ?? 8}px`,
                zIndex: 99999,
              }}
              className="w-48 glass-menu p-1.5 flex flex-col gap-0.5 animate-menu-in max-h-64 overflow-y-auto"
            >
              <div className="px-2.5 py-1 text-[10px] uppercase font-bold theme-faint tracking-wider">
                Move note to:
              </div>
              <button
                role="menuitem"
                onClick={() => {
                  onMoveToFolder(note.fileName, '');
                  setShowFolderDropdown(false);
                }}
                className={`flex items-center gap-2 px-2.5 py-1.5 rounded-xl text-left text-xs transition-all duration-100 active:scale-[0.98] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)] ${
                  !note.folder ? 'theme-accent font-semibold bg-[var(--raised)]' : 'hover:bg-[var(--raised)]'
                }`}
              >
                <span>No folder (Root)</span>
                {!note.folder && <Check className="w-3 h-3 ml-auto" />}
              </button>
              {folders.map((f) => (
                <button
                  role="menuitem"
                  key={f.name}
                  onClick={() => {
                    onMoveToFolder(note.fileName, f.name);
                    setShowFolderDropdown(false);
                  }}
                  className={`flex items-center justify-between px-2.5 py-1.5 rounded-xl text-left text-xs truncate transition-all duration-100 active:scale-[0.98] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)] ${
                    note.folder === f.name ? 'theme-accent font-semibold bg-[var(--raised)]' : 'hover:bg-[var(--raised)]'
                  }`}
                >
                  <span className="truncate">{f.name}</span>
                  <span className="flex items-center gap-1.5 shrink-0">
                    {note.folder === f.name && <Check className="w-3 h-3" />}
                    <span className="text-[10px] theme-faint font-mono">{f.count}</span>
                  </span>
                </button>
              ))}
            </div>,
            document.body
          )}

          <div className="flex items-center gap-2 sm:gap-2.5 min-w-0">
            <div className="flex items-center p-1 rounded-xl glass shrink-0">
              {viewModeOptions.map((opt) => {
                const isActive = viewMode === opt.id;
                return (
                  <button
                    key={opt.id}
                    onClick={() => onViewModeChange(opt.id)}
                    title={opt.title}
                    aria-pressed={isActive}
                    className={`flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-[11px] font-medium transition-all duration-150 hover:scale-[1.04] active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60 ${
                      isActive ? 'btn-accent' : 'theme-muted hover:text-[var(--text)] hover:bg-[var(--raised)]'
                    } ${opt.hidden ? 'hidden md:flex' : 'flex'}`}
                  >
                    {opt.icon}
                    <span className="hidden lg:inline">{opt.label}</span>
                  </button>
                );
              })}
            </div>

            <div className="flex items-center gap-0.5 border-l pl-2 shrink-0" style={{ borderColor: 'var(--glass-border)' }}>
              <button
                onMouseDown={(e) => {
                  e.preventDefault();
                  textareaRef.current?.focus();
                }}
                onClick={undo}
                title="Undo (Ctrl+Z)"
                className={iconBtnClass}
                disabled={isTrashView}
              >
                <Undo2 className="w-3.5 h-3.5" />
              </button>
              <button
                onMouseDown={(e) => {
                  e.preventDefault();
                  textareaRef.current?.focus();
                }}
                onClick={redo}
                title="Redo (Ctrl+Y)"
                className={iconBtnClass}
                disabled={isTrashView}
              >
                <Redo2 className="w-3.5 h-3.5" />
              </button>
            </div>

            {/* Overflow menu — the header carries only the essential
                actions, everything else lives in this portal menu. */}
            <div className="flex items-center gap-1 border-l pl-2 shrink-0" style={{ borderColor: 'var(--glass-border)' }}>
              <button
                ref={moreButtonRef}
                onClick={() => setShowMoreMenu(!showMoreMenu)}
                title="More actions"
                aria-expanded={showMoreMenu}
                className={iconBtnClass}
              >
                <MoreHorizontal className="w-3.5 h-3.5" />
              </button>
            </div>
            {showMoreMenu && createPortal(
              <div
                ref={morePortalRef}
                role="menu"
                aria-label="More actions"
                onKeyDown={moreMenuKeys.onKeyDown}
                style={{
                  position: 'fixed',
                  left: `${moreMenuPos?.x ?? 8}px`,
                  top: `${moreMenuPos?.y ?? 8}px`,
                  zIndex: 99999,
                }}
                className="w-52 glass-menu p-1.5 flex flex-col gap-0.5 animate-menu-in text-xs select-none"
              >
                {onToggleFocus && (
                  <button role="menuitem"
                    onClick={() => { onToggleFocus(); setShowMoreMenu(false); }}
                    className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98]"
                  >
                    {isFocusMode ? <Minimize className="w-4 h-4 theme-faint" /> : <Maximize className="w-4 h-4 theme-faint" />}
                    <span>{isFocusMode ? 'Exit focus mode' : 'Focus mode'}</span>
                    <span className="ml-auto text-[10px] theme-faint">Ctrl+Shift+F</span>
                  </button>
                )}
                {onDuplicateNote && !isTrashView && (
                  <button role="menuitem"
                    onClick={() => { onDuplicateNote(note.fileName); setShowMoreMenu(false); }}
                    className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98]"
                  >
                    <Files className="w-4 h-4 theme-faint" />
                    <span>Duplicate note</span>
                  </button>
                )}
                <button role="menuitem"
                  onClick={() => { void handleCopyMarkdown(); setShowMoreMenu(false); }}
                  className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98]"
                >
                  {copyFeedback ? <Check className="w-4 h-4" style={{ color: 'var(--ok)' }} /> : <Copy className="w-4 h-4 theme-faint" />}
                  <span>{copyFeedback ? 'Copied!' : 'Copy markdown'}</span>
                </button>
                <button role="menuitem"
                  onClick={() => { handleDownloadMarkdown(); setShowMoreMenu(false); }}
                  className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98]"
                >
                  <Download className="w-4 h-4 theme-faint" />
                  <span>Download .md file</span>
                </button>
                {onExportNote && !isTrashView && (
                  <button role="menuitem"
                    onClick={() => { onExportNote(note.fileName); setShowMoreMenu(false); }}
                    className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98]"
                  >
                    <Upload className="w-4 h-4 theme-faint" />
                    <span>Export a copy to Exports</span>
                  </button>
                )}
                {!isTrashView && !note.loadError && isTauri() && (
                  <button role="menuitem"
                    onClick={() => { setShowMoreMenu(false); void openRevisions(); }}
                    className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98]"
                  >
                    <History className="w-4 h-4 theme-faint" />
                    <span>Previous versions</span>
                  </button>
                )}
                {!isTrashView && (
                  <>
                    <div className="my-1" style={{ borderTop: '1px solid var(--glass-border)' }} />
                    <button role="menuitem"
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => { setShowMoreMenu(false); handleDelete(); }}
                      className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-red-500/10 text-left transition-all duration-100 active:scale-[0.98] theme-danger"
                    >
                      <Trash2 className="w-4 h-4" />
                      <span>Move to Trash</span>
                    </button>
                  </>
                )}
              </div>,
              document.body
            )}
          </div>
        </div>

        {tags.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5 px-4 mt-2.5 shrink-0 animate-fade-in">
            <span className="text-[10px] uppercase font-bold theme-faint tracking-wider">Tags</span>
            {tags.map((tag) => (
              <span key={tag} className="glass-chip theme-accent font-mono">
                #{tag}
              </span>
            ))}
          </div>
        )}

        {/* formatting toolbar (standard Markdown toolbar behavior). Only in
            edit/split mode, never in preview, Trash, or for a note
            that failed to load (read-only — its file stays untouched).
            Buttons use onMouseDown preventDefault so clicking one
            never steals focus from the textarea — the selection stays
            intact for applyFormat. */}
        {(viewMode === 'edit' || viewMode === 'split') && !isTrashView && !note.loadError && (
          <div className="flex items-center gap-0.5 px-3 pt-2.5 shrink-0 select-none overflow-x-auto">
            {([
              { kind: 'bold' as FormatKind, icon: <Bold className="w-3.5 h-3.5" />, title: 'Bold (Ctrl+B)' },
              { kind: 'italic' as FormatKind, icon: <Italic className="w-3.5 h-3.5" />, title: 'Italic (Ctrl+I)' },
              { kind: 'strike' as FormatKind, icon: <Strikethrough className="w-3.5 h-3.5" />, title: 'Strikethrough' },
              { kind: 'code' as FormatKind, icon: <Code className="w-3.5 h-3.5" />, title: 'Inline code' },
            ]).map((b) => (
              <button
                key={b.kind}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => applyFormat(b.kind)}
                title={b.title}
                className="p-1.5 rounded-lg theme-muted hover:bg-[var(--raised)] hover:text-[var(--text)] transition-all duration-100 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60"
              >
                {b.icon}
              </button>
            ))}
            <span className="w-px h-4 mx-1.5 shrink-0" style={{ background: 'var(--glass-border)' }} />
            {([
              { kind: 'h1' as FormatKind, icon: <Heading1 className="w-3.5 h-3.5" />, title: 'Heading 1' },
              { kind: 'h2' as FormatKind, icon: <Heading2 className="w-3.5 h-3.5" />, title: 'Heading 2' },
              { kind: 'h3' as FormatKind, icon: <Heading3 className="w-3.5 h-3.5" />, title: 'Heading 3' },
            ]).map((b) => (
              <button
                key={b.kind}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => applyFormat(b.kind)}
                title={b.title}
                className="p-1.5 rounded-lg theme-muted hover:bg-[var(--raised)] hover:text-[var(--text)] transition-all duration-100 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60"
              >
                {b.icon}
              </button>
            ))}
            <span className="w-px h-4 mx-1.5 shrink-0" style={{ background: 'var(--glass-border)' }} />
            {([
              { kind: 'bullet' as FormatKind, icon: <List className="w-3.5 h-3.5" />, title: 'Bullet list' },
              { kind: 'numbered' as FormatKind, icon: <ListOrdered className="w-3.5 h-3.5" />, title: 'Numbered list' },
              { kind: 'task' as FormatKind, icon: <ListChecks className="w-3.5 h-3.5" />, title: 'Task list' },
              { kind: 'quote' as FormatKind, icon: <Quote className="w-3.5 h-3.5" />, title: 'Quote' },
              { kind: 'codeblock' as FormatKind, icon: <SquareCode className="w-3.5 h-3.5" />, title: 'Code block' },
            ]).map((b) => (
              <button
                key={b.kind}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => applyFormat(b.kind)}
                title={b.title}
                className="p-1.5 rounded-lg theme-muted hover:bg-[var(--raised)] hover:text-[var(--text)] transition-all duration-100 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60"
              >
                {b.icon}
              </button>
            ))}
            <span className="w-px h-4 mx-1.5 shrink-0" style={{ background: 'var(--glass-border)' }} />
            {([
              { kind: 'link' as FormatKind, icon: <Link2 className="w-3.5 h-3.5" />, title: 'Link (Ctrl+K)' },
              { kind: 'image' as FormatKind, icon: <Image className="w-3.5 h-3.5" />, title: 'Image' },
              { kind: 'hr' as FormatKind, icon: <Minus className="w-3.5 h-3.5" />, title: 'Horizontal rule' },
            ]).map((b) => (
              <button
                key={b.kind}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => applyFormat(b.kind)}
                title={b.title}
                className="p-1.5 rounded-lg theme-muted hover:bg-[var(--raised)] hover:text-[var(--text)] transition-all duration-100 hover:scale-105 active:scale-95 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]/60"
              >
                {b.icon}
              </button>
            ))}
          </div>
        )}

        {findOpen && !isTrashView && (
          <div className="shrink-0 mx-3 mt-2.5 px-3 py-2 flex flex-col gap-1.5 rounded-2xl glass-panel animate-slide-in">
            <div className="flex items-center gap-2">
              <Search className="w-3.5 h-3.5 theme-faint shrink-0" />
              <input
                ref={findInputRef}
                type="text"
                value={findQuery}
                disabled={viewMode === 'preview'}
                onChange={(e) => {
                  setFindQuery(e.target.value);
                  setFindIndex(0);
                }}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    // Focus stays in the find input while the bar is
                    // open: moving it into the textarea would make
                    // the NEXT Enter insert a newline at the match.
                    selectFindMatch(findIndex + (e.shiftKey ? -1 : 1), false);
                  } else if (e.key === 'F3') {
                    e.preventDefault();
                    selectFindMatch(findIndex + (e.shiftKey ? -1 : 1), false);
                  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
                    // Ctrl+F with the find input focused stays local:
                    // re-select the query instead of falling through
                    // to the app-level search.
                    e.preventDefault();
                    e.stopPropagation();
                    findInputRef.current?.select();
                  } else if (e.key === 'Escape') {
                    e.preventDefault();
                    closeFind();
                  }
                }}
                placeholder="Find in note…"
                aria-label="Find in note"
                className="flex-1 min-w-0 bg-transparent outline-none text-xs placeholder:text-[var(--faint)] disabled:opacity-50"
              />
              <span className="text-[10px] theme-faint font-mono tabular-nums whitespace-nowrap">
                {findQuery
                  ? findMatches.length > 0
                    ? `${Math.min(findIndex, findMatches.length - 1) + 1} / ${findMatches.length}${findData.capped ? '+' : ''}`
                    : '0 / 0'
                  : ''}
              </span>
              <button
                onClick={() => selectFindMatch(findIndex - 1, false)}
                disabled={viewMode === 'preview'}
                title="Previous match (Shift+Enter)"
                className="p-1 rounded-lg theme-muted hover:bg-[var(--raised)] transition-all duration-100 active:scale-95 disabled:opacity-40"
              >
                <ChevronUp className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={() => selectFindMatch(findIndex + 1, false)}
                disabled={viewMode === 'preview'}
                title="Next match (Enter)"
                className="p-1 rounded-lg theme-muted hover:bg-[var(--raised)] transition-all duration-100 active:scale-95 disabled:opacity-40"
              >
                <ChevronDown className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={closeFind}
                title="Close (Esc)"
                className="p-1 rounded-lg theme-muted hover:bg-[var(--raised)] transition-all duration-100 active:scale-95"
              >
                <X className="w-3.5 h-3.5" />
              </button>
            </div>
            <div className="flex items-center gap-2">
              <Replace className="w-3.5 h-3.5 theme-faint shrink-0" />
              <input
                ref={replaceInputRef}
                type="text"
                value={replaceQuery}
                disabled={viewMode === 'preview'}
                onChange={(e) => setReplaceQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') {
                    e.preventDefault();
                    doReplace(e.shiftKey);
                  } else if (e.key === 'Escape') {
                    e.preventDefault();
                    closeFind();
                  }
                }}
                placeholder="Replace with…"
                aria-label="Replace with"
                className="flex-1 min-w-0 bg-transparent outline-none text-xs placeholder:text-[var(--faint)] disabled:opacity-50"
              />
              {viewMode === 'preview' ? (
                <span className="text-[10px] theme-faint whitespace-nowrap">
                  Switch to Edit to find &amp; replace
                </span>
              ) : (
                <>
                  <button
                    onClick={() => doReplace(false)}
                    disabled={!findQuery || findMatches.length === 0}
                    title="Replace the current match"
                    className="px-2 py-1 rounded-lg theme-muted hover:bg-[var(--raised)] text-[11px] font-medium transition-all duration-100 active:scale-95 disabled:opacity-40"
                  >
                    Replace
                  </button>
                  <button
                    onClick={() => doReplace(true)}
                    disabled={!findQuery || findMatches.length === 0}
                    title="Replace all matches (one undo step)"
                    className="px-2 py-1 rounded-lg theme-muted hover:bg-[var(--raised)] text-[11px] font-medium transition-all duration-100 active:scale-95 disabled:opacity-40"
                  >
                    Replace All
                  </button>
                </>
              )}
            </div>
          </div>
        )}

        <div className="flex-1 flex overflow-hidden p-3 gap-3 min-h-0">
          {(viewMode === 'edit' || viewMode === 'split') && (
            <div className={`h-full flex flex-col overflow-hidden glass-panel !rounded-2xl min-h-0 ${viewMode === 'split' ? 'w-1/2' : 'w-full'}`}>
              <div className="flex-1 flex min-h-0 overflow-hidden">
              {settings.lineNumbers && (
                <div
                  ref={gutterRef}
                  aria-hidden="true"
                  className="h-full overflow-hidden select-none py-8 pl-4 pr-3 text-right font-mono theme-faint tabular-nums shrink-0"
                  style={{
                    fontSize: `${editorFontSize}px`,
                    fontFamily: editorFontFamily,
                    fontWeight: 400,
                    lineHeight: 1.7,
                    borderRight: '1px solid var(--glass-border)',
                    background: 'color-mix(in srgb, var(--bg) 30%, transparent)',
                  }}
                >
                  <div style={{ height: `${(gutterStart - 1) * gutterLineHeightPx}px` }} />
                  <GutterNumbers start={gutterStart} end={gutterEnd} />
                  <div style={{ height: `${(totalLines - gutterEnd) * gutterLineHeightPx}px` }} />
                </div>
              )}
                <textarea
                  ref={textareaRef}
                  id="folio-editor-textarea"
                  dir="auto"
                  value={content}
                  onChange={handleTextChange}
                  onBeforeInput={handleBeforeInput}
                  onSelect={trackCaret}
                  onKeyDown={handleKeyDown}
                  onScroll={handleTextareaScroll}
                  onContextMenu={handleEditorContextMenu}
                  onBlur={() => void flushSave()}
                  placeholder="First line is your note… Just start typing."
                  spellCheck={settings.spellCheck}
                  readOnly={isTrashView || !!note.loadError}
                  wrap={settings.lineNumbers ? 'off' : 'soft'}
                  className="flex-1 min-w-0 min-h-0 p-8 bg-transparent placeholder:text-[var(--faint)] outline-none resize-none leading-relaxed"
                  style={{
                    color: 'var(--text)',
                    fontSize: `${editorFontSize}px`,
                    fontFamily: editorFontFamily,
                    // Pinned to 400 — the "Bold interface text" setting must
                    // never bold the note text.
                    fontWeight: 400,
                    lineHeight: 1.7,
                    // Line numbers ON means one visual row per source
                    // line (the gutter counts source lines), so wrapping
                    // must go off — a wrapped line would desync every
                    // number below it. OFF restores soft wrapping.
                    whiteSpace: settings.lineNumbers ? 'pre' : 'pre-wrap',
                    textShadow: '0 0 12px rgba(255,255,255,0.02)',
                  }}
                />
              </div>
                <div
                  className="shrink-0 flex items-center justify-between gap-3 px-4 py-1.5 text-[10px] font-mono theme-faint tabular-nums"
                  style={{ borderTop: '1px solid var(--glass-border)' }}
                >
                  <span className="flex items-center gap-3 min-w-0">
                    {/* Save status: compact, always visible, never truncated.
                        A failed save shows in red with the reason on hover. */}
                    {saveStatus === 'saving' ? (
                      <span className="flex items-center gap-1 theme-accent whitespace-nowrap">
                        <Loader2 className="w-2.5 h-2.5 animate-spin" />
                        <span>Saving…</span>
                      </span>
                    ) : saveStatus === 'failed' ? (
                      <span
                        className="flex items-center gap-1 theme-danger whitespace-nowrap"
                        title={saveError || 'The file on disk could not be written. Your text is kept in the app — edit again to retry.'}
                      >
                        <span className="w-1.5 h-1.5 rounded-full shrink-0" style={{ backgroundColor: 'var(--danger)' }} />
                        <span>Couldn&apos;t save</span>
                      </span>
                    ) : (
                      <span className="flex items-center gap-1 whitespace-nowrap">
                        <Check className="w-2.5 h-2.5" style={{ color: 'var(--ok)' }} />
                        <span>Autosaved</span>
                      </span>
                    )}
                    <span className="whitespace-nowrap truncate">Ln {caretPos.line}, Col {caretPos.col} · {stats.words} words · {stats.characters} chars · {readingMinutes}m read</span>
                  </span>
                  <span className="whitespace-nowrap shrink-0">{editorFontLabel} · {isTrashView ? 'Read-only' : 'Markdown'}</span>
                </div>
            </div>
          )}

          {(viewMode === 'preview' || viewMode === 'split') && (
            <div
              ref={previewRef}
              onScroll={handlePreviewScroll}
              className={`h-full overflow-y-auto p-8 glass-panel !rounded-2xl md-preview select-text min-h-0 ${viewMode === 'split' ? 'w-1/2' : 'w-full'}`}
              dir="auto"
            >
              {previewError ? (
                <div className="flex flex-col items-start gap-3 text-sm" role="alert">
                  <p className="flex items-center gap-2 font-medium">
                    <AlertTriangle className="w-4 h-4 theme-danger shrink-0" />
                    The preview could not be loaded — the Markdown renderer failed to load or render.
                  </p>
                  <p className="theme-muted text-xs leading-relaxed">
                    Your note is safe; editing still works. Try the preview again.
                  </p>
                  <button
                    onClick={() => {
                      setPreviewError(false);
                      setPreviewRetry((n) => n + 1);
                    }}
                    className="px-3 py-1.5 rounded-lg btn-accent text-xs font-semibold transition-all duration-150 hover:scale-105 active:scale-95"
                  >
                    Retry preview
                  </button>
                </div>
              ) : (
              <div
                dir="auto"
                dangerouslySetInnerHTML={{ __html: renderedHtml }}
                className="max-w-none text-sm leading-relaxed space-y-4"
                style={{ fontSize: `${editorFontSize}px` }}
                onClick={async (e) => {
                  // A task checkbox in the preview toggles the matching
                  // source line (data-task = its index among task items,
                  // document order). The box flips in the source, so the
                  // preview re-renders checked — no DOM state to keep in
                  // sync, and no focus is stolen from the editor.
                  const box = (e.target as HTMLElement).closest('input[type="checkbox"]');
                  if (box) {
                    const idx = Number(box.getAttribute('data-task'));
                    if (!Number.isNaN(idx)) toggleTaskAtIndex(idx);
                    return;
                  }
                  // Intercept link clicks inside the preview: javascript:/data:
                  // URLs are already stripped by the sanitizer, and external
                  // http(s) links open in the system browser via the Tauri
                  // opener.
                  const target = (e.target as HTMLElement).closest('a');
                  if (!target) return;
                  e.preventDefault();
                  const href = target.getAttribute('href') ?? '';
                  if (!href) return;
                  // In-note anchor link (#heading): scroll the target
                  // heading into view inside the preview instead of
                  // dropping the click on the floor.
                  if (href.startsWith('#')) {
                    const id = href.slice(1);
                    if (!id) return;
                    let el: Element | null = null;
                    try {
                      el = previewRef.current?.querySelector(`[id="${CSS.escape(id)}"]`) ?? null;
                    } catch {
                      el = null;
                    }
                    if (!el) {
                      const byId = document.getElementById(id);
                      if (byId && previewRef.current?.contains(byId)) el = byId;
                    }
                    el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
                    return;
                  }
                  // Outside Tauri (browser preview) the opener plugin does
                  // not exist — open the link in a new tab instead of
                  // swallowing the click. hrefs here already passed the
                  // sanitizer's allowlist.
                  if (!isTauri()) {
                    window.open(href, '_blank', 'noopener,noreferrer');
                    return;
                  }
                  try {
                    const { openUrl } = await import('@tauri-apps/plugin-opener');
                    await openUrl(href);
                  } catch {
                    // Opener unavailable — ignore.
                  }
                }}
              />
              )}
            </div>
          )}
        </div>
      </div>

      {showRevisions && (
        <div className="fixed inset-0 z-[99999] flex items-center justify-center p-4 bg-black/50 animate-fade-in select-none">
          <div
            ref={revisionsDialogRef}
            role="dialog"
            aria-modal="true"
            aria-label="Previous versions"
            className="glass-strong w-full max-w-sm rounded-2xl p-5 animate-modal-in flex flex-col"
          >
            <div className="flex items-center justify-between mb-3">
              <h3 className="text-sm font-bold tracking-tight">Previous versions</h3>
              <button
                onClick={() => setShowRevisions(false)}
                title="Close (Esc)"
                className="p-1 rounded-lg theme-muted hover:bg-[var(--raised)] transition-all duration-100 active:scale-95"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
            {revisionsLoading ? (
              <p className="flex items-center gap-2 text-xs theme-muted py-4">
                <Loader2 className="w-3.5 h-3.5 animate-spin" /> Loading…
              </p>
            ) : revisions.length === 0 ? (
              <p className="text-xs theme-muted py-4 leading-relaxed">
                No previous versions yet. Folio keeps a snapshot each time a note is saved over.
              </p>
            ) : (
              <div className="flex flex-col gap-1 max-h-72 overflow-y-auto">
                {revisions.map((rev) => (
                  <div
                    key={rev.id}
                    className="flex items-center justify-between gap-3 px-3 py-2 rounded-xl hover:bg-[var(--raised)]"
                  >
                    <span className="text-xs min-w-0">
                      <span className="block font-medium truncate">
                        {new Date(rev.createdAt).toLocaleString()}
                      </span>
                      <span className="block text-[10px] theme-faint font-mono">
                        {rev.sizeBytes.toLocaleString()} bytes
                      </span>
                    </span>
                    <button
                      onClick={() => void restoreRevision(rev.id)}
                      className="px-2.5 py-1 rounded-lg btn-accent text-[11px] font-semibold shrink-0 transition-all duration-150 hover:scale-105 active:scale-95"
                    >
                      Restore
                    </button>
                  </div>
                ))}
              </div>
            )}
            <p className="text-[10px] theme-faint mt-3 leading-relaxed">
              Restoring replaces the current text — you can undo it with Ctrl+Z.
            </p>
          </div>
        </div>
      )}

      {editorMenu.isOpen &&
        createPortal(
          <div
            id="editor-context-menu"
            ref={editorMenuRef}
            role="menu"
            aria-label="Editor actions"
            onKeyDown={editorMenuKeys.onKeyDown}
            style={{
              position: 'fixed',
              left: `${Math.max(8, Math.min(editorMenu.x, window.innerWidth - 200 - 12))}px`,
              top: `${Math.max(8, Math.min(editorMenu.y, window.innerHeight - 180 - 12))}px`,
              zIndex: 99999,
            }}
            className="glass-menu w-48 p-1.5 text-xs select-none animate-menu-in"
          >
            <div className="flex flex-col gap-0.5">
              <button
                role="menuitem"
                onClick={handleMenuCut}
                disabled={isTrashView || !!note.loadError || !getSelection().selected}
                className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98] disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
              >
                <Scissors className="w-4 h-4 theme-faint" />
                <span>Cut</span>
                <span className="ml-auto text-[10px] theme-faint">Ctrl+X</span>
              </button>
              <button
                role="menuitem"
                onClick={handleMenuCopy}
                className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
              >
                <Copy className="w-4 h-4 theme-faint" />
                <span>Copy</span>
                <span className="ml-auto text-[10px] theme-faint">Ctrl+C</span>
              </button>
              <button
                role="menuitem"
                onClick={handleMenuPaste}
                disabled={isTrashView || !!note.loadError}
                className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98] disabled:opacity-40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
              >
                <ClipboardPaste className="w-4 h-4 theme-faint" />
                <span>Paste</span>
                <span className="ml-auto text-[10px] theme-faint">Ctrl+V</span>
              </button>
              <div className="my-1" style={{ borderTop: '1px solid var(--glass-border)' }} />
              <button
                role="menuitem"
                onClick={handleMenuSelectAll}
                className="flex items-center gap-2.5 px-3 py-2 rounded-xl hover:bg-[var(--raised)] text-left transition-all duration-100 active:scale-[0.98] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
              >
                <span className="w-4 h-4 flex items-center justify-center theme-faint text-[11px] font-bold">A</span>
                <span>Select all</span>
                <span className="ml-auto text-[10px] theme-faint">Ctrl+A</span>
              </button>
            </div>
          </div>,
          document.body
        )}
    </main>
  );
};

// Memoized: App re-renders on every search keystroke and watcher tick;
// with stable props the editor subtree only re-renders for its own state.
export const Editor = React.memo(EditorComponent);
