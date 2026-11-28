import React from 'react';
import { X, Keyboard } from 'lucide-react';
import { SHORTCUTS, ShortcutDef } from '../lib/shortcuts';
import { useModalFocus } from '../hooks/useModalFocus';

interface KeyboardShortcutsModalProps {
  isOpen: boolean;
  onClose: () => void;
}

// The list comes from src/lib/shortcuts.ts — the single source of truth
// the App/Editor handlers also implement — so this help can never drift
// from the real bindings. Rows are grouped by the defs' scope.
const SCOPE_GROUPS: { scope: ShortcutDef['scope']; label: string }[] = [
  { scope: 'global', label: 'Everywhere' },
  { scope: 'list', label: 'Notes list' },
  { scope: 'editor', label: 'Editor' },
];

export const KeyboardShortcutsModal: React.FC<KeyboardShortcutsModalProps> = ({
  isOpen,
  onClose,
}) => {
  // Focus management (trigger capture, focus-in, Tab trap, Escape,
  // restore on close) is the shared useModalFocus hook.
  const dialogRef = useModalFocus(isOpen, onClose);

  if (!isOpen) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-black/50 animate-fade-in"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="Keyboard Shortcuts"
        className="glass-strong w-full max-w-md rounded-2xl p-6 select-none animate-modal-in flex flex-col"
      >
        <div className="flex items-center justify-between pb-3 border-b theme-border">
          <div className="flex items-center gap-2">
            <Keyboard className="w-4 h-4 theme-accent" />
            <h2 className="text-sm font-bold theme-text">Keyboard Shortcuts</h2>
          </div>
          <button
            onClick={onClose}
            className="p-1.5 rounded-lg btn-ghost theme-faint hover:text-[var(--text)] transition-all hover:scale-105 active:scale-95"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="py-4 text-xs max-h-[60vh] overflow-y-auto">
          {SCOPE_GROUPS.map((group) => {
            const rows = SHORTCUTS.filter((sc) => sc.scope === group.scope);
            if (rows.length === 0) return null;
            return (
              <div key={group.scope} className="mb-3 last:mb-0">
                <h3 className="px-2.5 pb-1 text-[10px] font-semibold uppercase tracking-wider theme-faint">
                  {group.label}
                </h3>
                <div className="space-y-1.5">
                  {rows.map((sc) => (
                    <div key={sc.id} className="flex items-center justify-between py-1.5 px-2.5 rounded-xl hover:bg-[var(--raised)] transition-colors duration-100">
                      <span className="theme-text">{sc.description}</span>
                      <kbd className="glass-chip font-mono text-[11px] shadow-sm">
                        {sc.keys}
                      </kbd>
                    </div>
                  ))}
                </div>
              </div>
            );
          })}
        </div>

        <div className="pt-3.5 border-t theme-border flex justify-end">
          <button
            onClick={onClose}
            className="px-5 py-2 rounded-xl btn-accent text-xs font-semibold shadow-md transition-all duration-150 hover:scale-105 active:scale-95"
          >
            Got it
          </button>
        </div>
      </div>
    </div>
  );
};
