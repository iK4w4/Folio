import React, { useState, useEffect, useRef } from 'react';
import { Trash2, Edit3, X, Info } from 'lucide-react';
import { useModalFocus } from '../hooks/useModalFocus';

export interface ConfirmDialogState {
  isOpen: boolean;
  type: 'delete-note' | 'delete-folder' | 'rename-folder' | 'delete-forever' | 'empty-trash' | 'info';
  title: string;
  message: string;
  confirmLabel: string;
  isDestructive?: boolean;
  targetFileName?: string;
  targetFolder?: string;
  initialValue?: string;
}

interface ConfirmModalProps {
  dialog: ConfirmDialogState;
  onConfirm: (inputValue?: string) => void | Promise<void>;
  onCancel: () => void;
}

export const ConfirmModal: React.FC<ConfirmModalProps> = ({
  dialog,
  onConfirm,
  onCancel,
}) => {
  const [inputValue, setInputValue] = useState('');
  const [isSubmitting, setIsSubmitting] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const backdropRef = useRef<HTMLDivElement>(null);
  // Latest cancel callback: the Escape guard below subscribes once per
  // open instead of re-subscribing on every parent render.
  const onCancelRef = useRef(onCancel);
  onCancelRef.current = onCancel;

  // Focus management — capture the trigger on open (only on the
  // closed -> open transition, so a delete dialog flipping into an
  // 'info' dialog while open can't capture a button inside itself),
  // focus in, Tab trap, restore on close — is the shared useModalFocus
  // hook.
  const dialogRef = useModalFocus(dialog.isOpen, onCancel);

  // Per-open reset: fresh input + submitting state, and the rename
  // dialog puts the caret in its input (overriding the hook's
  // first-control focus once the dialog has painted).
  useEffect(() => {
    if (!dialog.isOpen) return;
    setIsSubmitting(false);
    setInputValue(dialog.initialValue || '');
    if (dialog.type === 'rename-folder') {
      const t = setTimeout(() => inputRef.current?.focus(), 50);
      return () => clearTimeout(t);
    }
    return;
  }, [dialog.isOpen, dialog.type, dialog.initialValue]);

  // Escape guard, capture phase. This dialog stacks over Settings, and
  // Escape must close ONLY this dialog: the shared hook listens in the
  // bubble phase, where the Settings hook's listener would also see
  // the keydown (stopPropagation does not stop same-target listeners).
  // stopImmediatePropagation in the capture phase ends the event
  // before any bubble listener runs — the same guarantee this dialog
  // always engineered for itself.
  useEffect(() => {
    if (!dialog.isOpen) return;
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopImmediatePropagation();
        onCancelRef.current();
      }
    };
    window.addEventListener('keydown', handleKeyDown, true);
    return () => window.removeEventListener('keydown', handleKeyDown, true);
  }, [dialog.isOpen]);

  if (!dialog.isOpen) return null;

  const handleSubmit = (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    if (isSubmitting) return;
    // Enter submits the form even though the Save button is disabled on an
    // empty name — bail out quietly instead of cycling isSubmitting with no
    // feedback.
    if (dialog.type === 'rename-folder' && !inputValue.trim()) return;
    // The caller awaits async IPC (delete/rename/empty-trash); a fast
    // double-click would otherwise invoke it twice, and the second call
    // fails against the already-deleted target.
    setIsSubmitting(true);
    const done = () => setIsSubmitting(false);
    try {
      const result: unknown =
        dialog.type === 'rename-folder'
          ? inputValue.trim()
            ? onConfirm(inputValue.trim())
            : undefined
          : onConfirm();
      const thenable = result as { then?: unknown } | null | undefined;
      if (thenable && typeof thenable.then === 'function') {
        (thenable as Promise<void>).then(done, done);
      } else {
        done();
      }
    } catch {
      done();
    }
  };

  const isInfo = dialog.type === 'info';
  const chipStyle = dialog.isDestructive
    ? { backgroundColor: 'color-mix(in srgb, var(--danger) 15%, transparent)', borderColor: 'color-mix(in srgb, var(--danger) 35%, transparent)' }
    : { backgroundColor: 'color-mix(in srgb, var(--accent) 15%, transparent)', borderColor: 'color-mix(in srgb, var(--accent) 35%, transparent)' };

  return (
    <div
      ref={backdropRef}
      onClick={(e) => {
        if (e.target === backdropRef.current) onCancel();
      }}
      className="fixed inset-0 z-[99999] flex items-center justify-center p-4 bg-black/50 animate-fade-in select-none"
    >
      <div
        ref={dialogRef}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="confirm-modal-title"
        aria-describedby="confirm-modal-message"
        className="glass-strong w-full max-w-sm rounded-2xl p-6 animate-modal-in flex flex-col"
      >
        {/* Header Icon + Title */}
        <div className="flex items-start gap-3">
          <div
            className="w-10 h-10 rounded-2xl flex items-center justify-center shrink-0 border shadow-md animate-scale-in"
            style={chipStyle}
          >
            {dialog.isDestructive ? (
              <Trash2 className="w-5 h-5" style={{ color: 'var(--danger)' }} />
            ) : isInfo ? (
              <Info className="w-5 h-5 theme-accent" />
            ) : (
              <Edit3 className="w-5 h-5 theme-accent" />
            )}
          </div>

          <div className="flex-1 pr-1">
            <h3 id="confirm-modal-title" className="text-sm font-bold theme-text">{dialog.title}</h3>
            <p id="confirm-modal-message" className="text-xs theme-muted mt-1 leading-relaxed whitespace-pre-line">
              {dialog.message}
            </p>
          </div>

          <button
            onClick={onCancel}
            className="p-1 rounded-lg btn-ghost theme-faint hover:text-[var(--text)] transition-all hover:scale-105 active:scale-95"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Input field if renaming */}
        {dialog.type === 'rename-folder' && (
          <form onSubmit={handleSubmit} className="mt-4">
            <input
              ref={inputRef}
              type="text"
              value={inputValue}
              onChange={(e) => setInputValue(e.target.value)}
              placeholder="Enter new folder name..."
              className="w-full bg-[var(--bg)]/40 border control-border rounded-xl px-3 py-2 text-xs theme-text outline-none focus:border-[var(--accent)] focus:ring-2 focus:ring-[var(--accent)]/30 transition-all shadow-inner"
            />
          </form>
        )}

        {/* Action Buttons */}
        <div className="mt-5 pt-3.5 border-t theme-border flex items-center justify-end gap-2">
          {!isInfo && (
            <button
              type="button"
              data-autofocus=""
              onClick={onCancel}
              disabled={isSubmitting}
              className="btn-ghost px-4 py-2 rounded-xl text-xs font-medium transition-all duration-150 hover:scale-105 active:scale-95 disabled:opacity-50"
            >
              Cancel
            </button>
          )}

          <button
            type="button"
            {...(isInfo ? { 'data-autofocus': '' } : {})}
            onClick={() => handleSubmit()}
            disabled={isSubmitting || (dialog.type === 'rename-folder' && !inputValue.trim())}
            style={dialog.isDestructive ? { backgroundColor: 'var(--danger)', color: 'var(--danger-text)', borderColor: 'var(--danger)' } : undefined}
            className={`px-4 py-2 rounded-xl text-xs font-semibold shadow-md transition-all duration-150 hover:scale-105 hover:brightness-110 active:scale-95 disabled:opacity-50 disabled:hover:scale-100 ${
              dialog.isDestructive
                ? 'border border-[var(--danger)]'
                : 'btn-accent'
            }`}
          >
            {dialog.confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
};
