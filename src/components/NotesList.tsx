import React, { useRef, useMemo, useEffect } from 'react';
import { Pin, Folder, FileText, SearchX, Plus, Trash2, AlertTriangle, Wrench } from 'lucide-react';
import { Note, noteKey } from '../types/note';
import { getNoteDisplay, formatNoteDate, extractNoteTags } from '../lib/utils';
import { tokenizeQuery, findRanges, getMatchSnippet } from '../lib/search';

interface NotesListProps {
  notes: Note[];
  /** Composite key (folder + fileName) of the selected note — bare
   *  file names are not unique across folders (Revamp3 F1-4). */
  activeKey: string | null;
  searchQuery: string;
  onSelectNote: (note: Note) => void;
  onContextMenu: (e: React.MouseEvent, note: Note) => void;
  onDragStart: (e: React.DragEvent, note: Note) => void;
  currentFolder: string | null;
  onNewNoteInFolder?: () => void;
  isTrashScope?: boolean;
  /** Repair a note whose file name is invalid (invalid_name / duplicate). */
  onRepairNote?: (fileName: string, folder: string) => void;
  /** Offered in the search empty state when the scope is not All notes. */
  onSearchAllNotes?: () => void;
}

const MARK_CLASS = 'bg-[var(--accent)]/25 text-[var(--text)] font-bold rounded-sm px-0.5';

/** Render text with the given ranges wrapped in <mark>. */
function highlightRanges(text: string, ranges: [number, number][]) {
  if (ranges.length === 0) return text;
  const parts: React.ReactNode[] = [];
  let last = 0;
  ranges.forEach(([start, end], i) => {
    if (start > last) parts.push(text.slice(last, start));
    parts.push(
      <mark key={i} className={MARK_CLASS}>
        {text.slice(start, end)}
      </mark>,
    );
    last = end;
  });
  if (last < text.length) parts.push(text.slice(last));
  return <>{parts}</>;
}

function loadErrorLabel(loadError: string): string {
  switch (loadError) {
    case 'too_large':
      return 'Too large to open';
    case 'unreadable':
      return 'Could not be read';
    case 'duplicate_name':
      return 'Duplicate name';
    default:
      return 'Read error';
  }
}

const NoteCard = React.memo(function NoteCard({
  note,
  index,
  isActive,
  isTabStop,
  isTrashScope,
  terms,
  onSelectNote,
  onContextMenu,
  onDragStart,
}: {
  note: Note;
  index: number;
  isActive: boolean;
  /** Roving tabindex: exactly one card is in the tab order — the
   *  active card, or the first card when nothing is active. */
  isTabStop: boolean;
  isTrashScope: boolean;
  terms: string[];
  onSelectNote: (note: Note) => void;
  onContextMenu: (e: React.MouseEvent, note: Note) => void;
  onDragStart: (e: React.DragEvent, note: Note) => void;
}) {
  const display = useMemo(() => getNoteDisplay(note.content), [note.content]);
  const { title, isUntitled } = display;
  const tags = useMemo(() => extractNoteTags(note.content), [note.content]);

  // While searching, the preview is the match snippet (the best
  // matching body line) instead of the note's opening lines.
  const searching = terms.length > 0;
  const snippet = useMemo(
    () => (searching ? getMatchSnippet(note.content, terms, note.contentHash) : ''),
    [searching, note.content, terms, note.contentHash],
  );
  const previewText = snippet || display.preview;
  const titleRanges = useMemo(
    () => (searching ? findRanges(title, terms).ranges : []),
    [searching, title, terms],
  );
  const previewRanges = useMemo(
    () => (searching ? findRanges(previewText, terms).ranges : []),
    [searching, previewText, terms],
  );

  return (
    <div
      data-note-file={note.fileName}
      data-note-key={noteKey(note)}
      draggable={!isTrashScope}
      tabIndex={isTabStop ? 0 : -1}
      role="option"
      aria-selected={isActive}
      onDragStart={(e) => onDragStart(e, note)}
      onClick={() => onSelectNote(note)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          onSelectNote(note);
        } else if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
          // Shift+F10 / the Menu key opens the same menu as right-click,
          // anchored at the card, with the card as the focus-return target.
          e.preventDefault();
          const rect = e.currentTarget.getBoundingClientRect();
          const synthetic = {
            clientX: rect.left + 12,
            clientY: rect.top + 12,
            currentTarget: e.currentTarget,
            preventDefault: () => {},
            // Marker App reads to pass openedByKeyboard to the menu:
            // a keyboard open moves focus into the menu, a mouse
            // (contextmenu) open must not steal it.
            folioKeyboardOpen: true,
          } as unknown as React.MouseEvent;
          onContextMenu(synthetic, note);
        }
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        onContextMenu(e, note);
      }}
      style={{ '--i': index } as React.CSSProperties}
      className={`group relative p-3 rounded-2xl cursor-pointer note-card focus-visible:outline-2 focus-visible:outline-[var(--accent)] focus-visible:-outline-offset-2 ${
        isActive ? 'active' : ''
      }`}
    >
      <div className="flex items-start justify-between gap-2">
        <h3
          dir="auto"
          className={`text-xs font-semibold line-clamp-1 flex-1 leading-snug tracking-tight ${
            isUntitled
              ? 'theme-muted italic font-normal'
              : isActive
              ? 'theme-accent font-bold'
              : ''
          }`}
        >
          {highlightRanges(title, titleRanges)}
        </h3>
        {note.pinned && (
          <div className="w-4 h-4 rounded-full bg-amber-500/15 flex items-center justify-center shrink-0 mt-0.5">
            <Pin className="w-2.5 h-2.5 text-amber-500 fill-amber-500/30" />
          </div>
        )}
      </div>

      <p dir="auto" className="text-[11px] theme-muted line-clamp-2 mt-1.5 leading-relaxed">
        {highlightRanges(previewText, previewRanges)}
      </p>

      {note.loadError && (
        <div className="flex items-center gap-1.5 mt-2 text-[10px] theme-danger">
          <AlertTriangle className="w-3 h-3 shrink-0" />
          <span>{loadErrorLabel(note.loadError)}</span>
        </div>
      )}

      <div className="flex flex-wrap items-center gap-1.5 text-[10px] theme-faint mt-2.5 font-mono tabular-nums">
        <span>{formatNoteDate(note.modifiedAt)}</span>
        {note.folder && (
          <>
            <span aria-hidden="true" className="opacity-40">·</span>
            <div className="flex items-center gap-1 truncate max-w-[110px]">
              <Folder className="w-2.5 h-2.5 opacity-70 theme-accent" />
              <span className="truncate">{note.folder}</span>
            </div>
          </>
        )}
        {tags.length > 0 && (
          <>
            <span aria-hidden="true" className="opacity-40">·</span>
            <div className="flex items-center gap-1.5 flex-wrap">
              {tags.slice(0, 3).map((tag) => (
                <span key={tag} className="theme-accent hover:underline">
                  #{tag}
                </span>
              ))}
            </div>
          </>
        )}
      </div>
    </div>
  );
});

const NotesListComponent: React.FC<NotesListProps> = ({
  notes,
  activeKey,
  searchQuery,
  onSelectNote,
  onContextMenu,
  onDragStart,
  currentFolder,
  onNewNoteInFolder,
  isTrashScope,
  onRepairNote,
  onSearchAllNotes,
}) => {
  const listRef = useRef<HTMLDivElement>(null);
  const terms = useMemo(() => tokenizeQuery(searchQuery), [searchQuery]);

  // Keep the selected note scrolled into view (keyboard arrows,
  // restore) — but only when the SELECTION changed. Running on every
  // notes change (every autosave / watcher refresh) yanked the list
  // back to the active card after the user wheel-scrolled away.
  const prevActiveKeyRef = useRef<string | null>(null);
  useEffect(() => {
    const keyChanged = prevActiveKeyRef.current !== activeKey;
    prevActiveKeyRef.current = activeKey;
    if (!keyChanged || !activeKey) return;
    const root = listRef.current;
    if (!root) return;
    // Look the card up by its data attribute: a file name may contain
    // characters that are invalid inside a CSS attribute selector (a quote
    // or a bracket), and querySelector() would throw on it. The composite
    // key disambiguates same-named notes in different folders.
    const cards = root.querySelectorAll<HTMLElement>('[data-note-key]');
    for (const card of cards) {
      if (card.dataset.noteKey === activeKey) {
        card.scrollIntoView({ block: 'nearest' });
        break;
      }
    }
  }, [notes, activeKey]);

  if (notes.length === 0) {
    if (searchQuery.trim()) {
      return (
        <div className="flex-1 flex flex-col items-center justify-center p-6 text-center select-none animate-fade-in">
          <div className="w-12 h-12 rounded-2xl glass flex items-center justify-center mb-3">
            <SearchX className="w-6 h-6 opacity-70 theme-accent" />
          </div>
          <p className="text-xs font-semibold theme-text">No notes found</p>
          <p className="text-[11px] theme-muted mt-1 max-w-[200px] leading-relaxed">
            No notes match &ldquo;<span className="theme-accent font-semibold">{searchQuery}</span>&rdquo;
          </p>
          {onSearchAllNotes && (
            <button
              onClick={onSearchAllNotes}
              className="mt-4 px-3.5 py-1.5 rounded-xl btn-accent font-medium text-xs shadow-md transition-all duration-150 hover:scale-105 active:scale-95"
            >
              Search all notes
            </button>
          )}
        </div>
      );
    }

    if (isTrashScope) {
      return (
        <div className="flex-1 flex flex-col items-center justify-center p-6 text-center select-none animate-fade-in">
          <div className="w-12 h-12 rounded-2xl glass flex items-center justify-center theme-accent mb-3">
            <Trash2 className="w-6 h-6 opacity-70 theme-danger" />
          </div>
          <p className="text-xs font-semibold theme-text">Trash is empty</p>
          <p className="text-[11px] theme-muted mt-1 max-w-[220px] leading-relaxed">
            Deleted notes land here and can be restored. Anything in Trash is kept until you delete it forever.
          </p>
        </div>
      );
    }

    // The "No folder" scope is selectedFolder === '' — falsy, so a plain
    // truthiness check would mislabel it as "All notes".
    const scopeLabel = currentFolder === '' ? 'No folder' : currentFolder;
    return (
      <div className="flex-1 flex flex-col items-center justify-center p-6 text-center select-none animate-fade-in">
        <div className="w-12 h-12 rounded-2xl glass flex items-center justify-center theme-accent mb-3">
          {currentFolder !== null ? <Folder className="w-6 h-6 opacity-80" /> : <FileText className="w-6 h-6 opacity-80" />}
        </div>
        <p className="text-xs font-semibold theme-text">
          {currentFolder !== null ? `"${scopeLabel}" is empty` : 'No notes yet'}
        </p>
        <p className="text-[11px] theme-muted mt-1 max-w-[210px] leading-relaxed">
          {currentFolder !== null
            ? `Write a note in "${scopeLabel}" or drag notes here to organize.`
            : 'Write your thoughts without titles or clutter. Everything autosaves.'}
        </p>

        {onNewNoteInFolder && (
          <button
            onClick={onNewNoteInFolder}
            className="mt-4 flex items-center gap-2 px-3.5 py-1.5 rounded-xl btn-accent font-medium text-xs shadow-md transition-all duration-150 hover:scale-105 active:scale-95"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>{currentFolder !== null ? `New note in ${scopeLabel}` : 'New note (Ctrl+N)'}</span>
          </button>
        )}
      </div>
    );
  }

  // Roving tabindex fallback: when no rendered card is the active one
  // (nothing selected, or the selection is filtered out), the first
  // card carries the tab stop so the list stays keyboard-reachable.
  const hasActiveCard = notes.some((n) => noteKey(n) === activeKey);

  // Notes whose file name is invalid get a Repair action. It renders
  // OUTSIDE the role="listbox" element: a listbox's children are its
  // options, and an interactive strip among them is outside the
  // pattern (it used to sit as a sibling row under the card, still
  // inside the listbox). The strips collect in a labeled block under
  // the list instead — each names its file, since it no longer sits
  // under its card.
  const repairNotes = onRepairNote
    ? notes.filter((n) => !!n.loadError && n.nameValid === false)
    : [];

  return (
    <div className="flex-1 min-h-0 flex flex-col">
      <div
        ref={listRef}
        role="listbox"
        aria-label="Notes"
        className="flex-1 min-h-0 overflow-y-auto px-2 py-2 space-y-1.5 select-none relative"
      >
        {notes.map((note, index) => {
          const key = noteKey(note);
          const isActive = key === activeKey;
          return (
            <NoteCard
              // Same-named notes in different folders are different
              // notes — the key must carry the folder or React would
              // reuse one card's state for the other.
              key={key}
              note={note}
              index={index}
              isActive={isActive}
              isTabStop={isActive || (!hasActiveCard && index === 0)}
              isTrashScope={isTrashScope ?? false}
              terms={terms}
              onSelectNote={onSelectNote}
              onContextMenu={onContextMenu}
              onDragStart={onDragStart}
            />
          );
        })}
      </div>
      {repairNotes.length > 0 && (
        <div className="px-2 pb-2 pt-1 space-y-1 select-none">
          {repairNotes.map((note) => (
            <div key={noteKey(note)} className="px-3 flex items-center gap-2">
              <span className="text-[10px] theme-faint truncate flex-1 font-mono">
                {note.fileName}
              </span>
              <button
                type="button"
                onClick={() => onRepairNote?.(note.fileName, note.folder)}
                className="flex items-center gap-1 px-1.5 py-0.5 rounded-md bg-[var(--danger)]/10 hover:bg-[var(--danger)]/20 text-[10px] theme-danger font-semibold transition-colors shrink-0"
              >
                <Wrench className="w-2.5 h-2.5" />
                Repair
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};

/**
 * Memoized (Revamp3 F1-11): the list re-renders only when its props
 * actually change — App stabilizes the callbacks it passes, so typing
 * in the editor no longer re-renders every card on each keystroke.
 */
export const NotesList = React.memo(NotesListComponent);
