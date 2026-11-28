import React, { useEffect, useRef } from 'react';

/**
 * Shared modal focus management (extracted from the pattern the four
 * hand-rolled modals used to duplicate):
 *
 * - On open, the element that triggered the dialog is captured; focus
 *   moves to the first focusable control inside the dialog (or the
 *   dialog element itself when it has none — give it `tabIndex={-1}`).
 *   A control carrying `data-autofocus` inside the dialog wins over the
 *   first-focusable default (Revamp3 K3: ConfirmModal marks its Cancel
 *   button so a destructive dialog never opens with focus on the
 *   destructive action).
 * - Tab is trapped inside the dialog while it is open.
 * - Escape calls `onClose`.
 * - On close, focus returns to the captured trigger element.
 *
 * The containment check in the Tab trap keeps this inert when focus
 * sits inside a dialog stacked above this one, so stacked modals do
 * not fight over the keyboard.
 *
 * Usage:
 *   const dialogRef = useModalFocus(isOpen, onClose);
 *   if (!isOpen) return null;
 *   return <div ref={dialogRef} tabIndex={-1} role="dialog" …>…</div>;
 */

/**
 * The elements of every currently open dialog, in open order (the
 * last entry is the topmost). Escape ownership: the dialog that
 * contains the focus owns Escape; when focus sits inside NO open
 * dialog — it dropped to <body> after a click on non-focusable
 * dialog chrome, or the focused control unmounted — the topmost
 * dialog owns it instead of Escape going dead until the user clicks
 * back into a control.
 */
const openDialogStack: HTMLElement[] = [];

function registerOpenDialog(el: HTMLElement): void {
  if (!openDialogStack.includes(el)) openDialogStack.push(el);
}

function unregisterOpenDialog(el: HTMLElement): void {
  const i = openDialogStack.indexOf(el);
  if (i >= 0) openDialogStack.splice(i, 1);
}
export function useModalFocus(
  isOpen: boolean,
  onClose: () => void
): React.RefObject<HTMLDivElement | null> {
  const dialogRef = useRef<HTMLDivElement>(null);
  // Element that opened the dialog — focus returns to it on close.
  const triggerRef = useRef<HTMLElement | null>(null);
  // Only capture the trigger on the closed -> open transition. Capturing
  // on every render would store an element inside the dialog itself
  // when a stacked dialog flips state, breaking focus restoration.
  const wasOpenRef = useRef(false);
  // Latest close callback: the key handler subscribes once per open
  // instead of re-subscribing on every parent render.
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  // Capture the trigger and move focus into the dialog on open.
  useEffect(() => {
    const wasOpen = wasOpenRef.current;
    wasOpenRef.current = isOpen;
    if (!isOpen) return;
    if (!wasOpen) {
      triggerRef.current =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    const dialog = dialogRef.current;
    if (!dialog) return;
    // An explicit [data-autofocus] control takes initial focus when
    // present and usable; otherwise the first focusable control does.
    const preferred = dialog.querySelector<HTMLElement>('[data-autofocus]');
    if (preferred && !preferred.hasAttribute('disabled') && preferred.offsetParent !== null) {
      preferred.focus();
      return;
    }
    const focusables = Array.from(
      dialog.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), [href], select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
      )
    ).filter((el) => el.offsetParent !== null);
    (focusables[0] ?? dialog).focus();
  }, [isOpen]);

  // Focus restore: when the dialog closes, focus goes back to the
  // element that opened it instead of being dropped on the background.
  useEffect(() => {
    if (!isOpen && triggerRef.current) {
      triggerRef.current.focus();
      triggerRef.current = null;
    }
  }, [isOpen]);

  // App mounts its modals conditionally (`{open && <Modal/>}`), so on
  // close the component unmounts outright and the isOpen-keyed restore
  // above never sees the transition. Restore on unmount as well — when
  // the close did go through the effect above, triggerRef is already
  // null and this is a no-op.
  useEffect(() => {
    return () => {
      if (triggerRef.current) {
        triggerRef.current.focus();
        triggerRef.current = null;
      }
    };
  }, []);

  // Register in the open-dialog stack while open (see the stack's
  // comment): mount order is open order for conditionally mounted
  // modals, so the last registered dialog is the topmost.
  useEffect(() => {
    if (!isOpen) return;
    const el = dialogRef.current;
    if (el) registerOpenDialog(el);
    return () => {
      if (el) unregisterOpenDialog(el);
    };
  }, [isOpen]);

  // Escape closes; Tab is trapped inside the dialog.
  useEffect(() => {
    if (!isOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        // Only the dialog that contains the focus owns Escape — the
        // same containment check the Tab trap uses. Without it, every
        // stacked dialog's window listener fires on one Escape (they
        // are all on window, so stopPropagation can't separate them)
        // and the whole stack closes at once. The topmost dialog is
        // the one holding the focus, so it alone proceeds.
        const dialog = dialogRef.current;
        if (!dialog) return;
        if (!dialog.contains(document.activeElement)) {
          // Focus is inside no dialog here. If it is inside ANOTHER
          // open dialog, that dialog owns Escape — stay out. If it is
          // inside no open dialog at all (dropped to <body>), the
          // topmost dialog owns Escape; a non-topmost dialog still
          // stays out, so one Escape closes one layer.
          const focusInAnyDialog = openDialogStack.some((d) =>
            d.contains(document.activeElement),
          );
          if (focusInAnyDialog) return;
          if (openDialogStack[openDialogStack.length - 1] !== dialog) return;
        }
        e.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (e.key === 'Tab' && dialogRef.current) {
        if (!dialogRef.current.contains(document.activeElement)) return;
        const focusables = Array.from(
          dialogRef.current.querySelectorAll<HTMLElement>(
            'button, input, [href], select, textarea, [tabindex]:not([tabindex="-1"])'
          )
        ).filter((el) => !el.hasAttribute('disabled') && el.offsetParent !== null);
        if (focusables.length === 0) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        if (!first || !last) return;
        if (
          e.shiftKey &&
          (document.activeElement === first || document.activeElement === dialogRef.current)
        ) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isOpen]);

  return dialogRef;
}
