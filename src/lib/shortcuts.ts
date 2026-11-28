/**
 * The single source of truth for keyboard shortcuts.
 *
 * The shortcuts modal renders THIS list, and the handlers in App.tsx /
 * Editor.tsx implement exactly these bindings — if a binding changes,
 * it changes here too, so the help can never drift from reality.
 */
export interface ShortcutDef {
  id: string;
  /** Display string, e.g. "Ctrl + Shift + P". */
  keys: string;
  description: string;
  scope: 'global' | 'editor' | 'list';
}

export const SHORTCUTS: ShortcutDef[] = [
  // Global (work anywhere, most of them even while typing).
  { id: 'new-note', keys: 'Ctrl + N', description: 'Create new note', scope: 'global' },
  { id: 'quick-switcher', keys: 'Ctrl + O', description: 'Quick switcher — jump to a note', scope: 'global' },
  { id: 'search', keys: 'Ctrl + F', description: 'Focus live search', scope: 'global' },
  { id: 'focus-mode', keys: 'Ctrl + Shift + F', description: 'Focus mode (hide sidebar, center editor)', scope: 'global' },
  { id: 'view-cycle', keys: 'Ctrl + E', description: 'Cycle Edit / Split / Preview', scope: 'global' },
  { id: 'pin', keys: 'Ctrl + Shift + P', description: 'Pin / unpin active note', scope: 'global' },
  { id: 'restore-trash', keys: 'Ctrl + Shift + T', description: 'Restore most recently trashed note', scope: 'global' },
  { id: 'shortcuts-modal', keys: 'Ctrl + /', description: 'Show keyboard shortcuts', scope: 'global' },
  { id: 'delete-note', keys: 'Delete', description: 'Move active note to Trash', scope: 'global' },
  { id: 'rename-folder', keys: 'F2', description: 'Rename the selected folder', scope: 'global' },
  { id: 'zoom-in', keys: 'Ctrl + =', description: 'Zoom UI in', scope: 'global' },
  { id: 'zoom-out', keys: 'Ctrl + -', description: 'Zoom UI out', scope: 'global' },
  { id: 'zoom-reset', keys: 'Ctrl + 0', description: 'Reset UI zoom to 100%', scope: 'global' },
  { id: 'escape', keys: 'Esc', description: 'Close menu / exit focus mode / clear search', scope: 'global' },

  // Notes list.
  { id: 'list-nav', keys: '↑ / ↓', description: 'Navigate notes list', scope: 'list' },
  { id: 'search-open', keys: 'Enter', description: 'In search: jump to the active note in the editor', scope: 'list' },
  { id: 'card-menu', keys: 'Shift + F10', description: 'Open the note context menu', scope: 'list' },

  // Editor.
  { id: 'find-in-note', keys: 'Ctrl + F', description: 'Find in current note (while editing)', scope: 'editor' },
  { id: 'undo', keys: 'Ctrl + Z', description: 'Undo (in editor)', scope: 'editor' },
  { id: 'redo', keys: 'Ctrl + Y / Ctrl + Shift + Z', description: 'Redo (in editor)', scope: 'editor' },
  { id: 'bold', keys: 'Ctrl + B', description: 'Bold selected text (in editor)', scope: 'editor' },
  { id: 'italic', keys: 'Ctrl + I', description: 'Italic selected text (in editor)', scope: 'editor' },
  { id: 'link', keys: 'Ctrl + K', description: 'Link selected text (in editor)', scope: 'editor' },
  { id: 'save', keys: 'Ctrl + S', description: 'Save note now', scope: 'editor' },
  { id: 'enter-continue', keys: 'Enter', description: 'Continue a list, task or quote (in editor)', scope: 'editor' },
  { id: 'indent', keys: 'Tab / Shift + Tab', description: 'Indent / outdent lines (in editor)', scope: 'editor' },
];
