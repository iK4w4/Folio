import React, { useEffect, useRef } from 'react';

/**
 * useMenuKeys — the shared keyboard engine for Folio's popup menus.
 *
 * Extracted from ContextMenu (Revamp3) so every menu in the app —
 * context menus, the Editor's More menu and folder dropdown, the App
 * sort menu — behaves identically and follows the ARIA APG menu
 * pattern:
 *
 *  - On a keyboard-driven open, focus moves to the first item (next
 *    animation frame). A mouse-driven open (openedByKeyboard: false)
 *    leaves focus where it is.
 *  - ArrowDown / ArrowUp move between items, wrapping at both ends.
 *    With nothing focused yet, Down lands on the first item and Up on
 *    the last.
 *  - Home / End jump to the first / last item.
 *  - A printable character typeaheads to the next item whose label
 *    starts with it (wrapping).
 *  - Escape closes one layer at a time: an open submenu first, then
 *    the menu itself.
 *  - Tab closes the menu (APG: Tab leaves a menu entirely rather than
 *    walking focus out of it item by item).
 *  - When the menu closes after having been open, focus returns to
 *    `returnFocusRef` (the element that opened it) — but only when
 *    the menu took focus in the first place (a keyboard-driven open,
 *    or focus inside the menu at close time). A mouse-opened menu
 *    leaves focus exactly where the user's click leaves it.
 *
 * Submenu support (optional, used by ContextMenu's Move-to-folder):
 * mark the submenu container with `data-submenu` and its trigger item
 * with `data-menu-move`. ArrowRight on the trigger opens the submenu
 * and focuses its first item; ArrowLeft inside the submenu closes it
 * and refocuses the trigger; Escape inside the submenu does the same
 * instead of stranding focus on the unmounting item. Both refocuses
 * set the returned `suppressSubmenuFocusOpenRef` first, so a trigger
 * that opens its submenu on focus can tell a return from an open
 * request and not reopen what the key just closed. While focus is
 * inside the submenu, the arrows navigate the submenu's items;
 * otherwise the main column's.
 *
 * Usage:
 *
 *   const menuRef = useRef<HTMLDivElement>(null);
 *   const { onKeyDown } = useMenuKeys({
 *     menuRef,
 *     open: menuOpen,
 *     onClose: () => setMenuOpen(false),
 *     returnFocusRef: triggerRef,          // optional
 *     submenu: { open, onOpen, onClose },  // optional
 *   });
 *   return (
 *     <div ref={menuRef} role="menu" onKeyDown={onKeyDown}>
 *       <button role="menuitem" onClick={...}>…</button>
 *       …
 *     </div>
 *   );
 *
 * Items are the menu root's enabled <button> descendants. The menu
 * root must be rendered only while open (or the hook's effects keyed
 * on `open` handle the closed state).
 */

/** The one item selector: enabled buttons only, everywhere. */
const ITEM_SELECTOR = 'button:not([disabled])';

export interface UseMenuKeysOptions {
  /** Ref of the menu root element (the role="menu" container). */
  menuRef: React.RefObject<HTMLElement | null>;
  /** Whether the menu is currently open. */
  open: boolean;
  /** Close the menu (Escape at the top layer, or Tab). */
  onClose: () => void;
  /** Element that opened the menu; focus returns to it on close. */
  returnFocusRef?: React.RefObject<HTMLElement | null>;
  /** Optional single-submenu wiring (see header). */
  submenu?: {
    open: boolean;
    onOpen: () => void;
    onClose: () => void;
  };
  /**
   * Whether this open was keyboard-driven (Shift+F10 / Menu key /
   * a key press on the trigger). Focus moves into the menu on open
   * only when this is not explicitly false: a mouse-opened menu must
   * not steal focus from where the user is working. Undefined keeps
   * the historical focus-in behavior (menus whose trigger is itself
   * keyboard-operated, like the sort menu).
   */
  openedByKeyboard?: boolean;
}

export function useMenuKeys(options: UseMenuKeysOptions): {
  onKeyDown: (e: React.KeyboardEvent) => void;
  /**
   * One-shot flag the hook sets before IT refocuses the submenu
   * trigger (ArrowLeft / Escape out of the submenu). The trigger's
   * onFocus checks and clears it: that focus return must not reopen
   * the submenu the keypress just closed. The consumer wires it into
   * the trigger's focus handler.
   */
  suppressSubmenuFocusOpenRef: React.RefObject<boolean>;
} {
  const { menuRef, open, onClose, returnFocusRef, submenu, openedByKeyboard } = options;
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const submenuRef = useRef(submenu);
  submenuRef.current = submenu;
  const suppressSubmenuFocusOpenRef = useRef(false);

  // Focus the first item when the menu opens — for keyboard-driven
  // opens. A mouse open leaves focus where it is.
  useEffect(() => {
    if (!open) return;
    if (openedByKeyboard === false) return;
    const raf = requestAnimationFrame(() => {
      menuRef.current?.querySelector<HTMLElement>(ITEM_SELECTOR)?.focus();
    });
    return () => cancelAnimationFrame(raf);
  }, [open, menuRef, openedByKeyboard]);

  // Give focus back to the opener when the menu closes — but only
  // when the menu actually TOOK focus. A mouse-opened menu never
  // moved focus in, so returning it on close would yank the caret
  // out of the editor (or wherever the user is working) and park it
  // on the opener: the focus theft the mouse-open rule removed on
  // open, reappearing on close. The menu took focus when the open
  // was keyboard-driven, or when focus is inside the menu at close
  // time (it got there by keyboard navigation either way).
  const wasOpenRef = useRef(false);
  useEffect(() => {
    if (open) {
      wasOpenRef.current = true;
      return;
    }
    if (wasOpenRef.current) {
      wasOpenRef.current = false;
      const active = document.activeElement;
      const focusInsideMenu = !!(
        menuRef.current &&
        active &&
        menuRef.current.contains(active)
      );
      if (openedByKeyboard !== false || focusInsideMenu) {
        returnFocusRef?.current?.focus();
      }
    }
  }, [open, returnFocusRef, menuRef, openedByKeyboard]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    const sub = submenuRef.current;
    const root = menuRef.current;
    if (e.key === 'Escape' && sub?.open) {
      e.stopPropagation();
      sub.onClose();
      // Focus must land on the trigger, not be stranded on the
      // unmounting submenu item — and the trigger's focus-open must
      // not immediately reopen the submenu (one-shot suppression).
      suppressSubmenuFocusOpenRef.current = true;
      root?.querySelector<HTMLElement>('[data-menu-move]')?.focus();
      return;
    }
    if (e.key === 'Escape') {
      e.stopPropagation();
      closeRef.current();
      return;
    }
    if (e.key === 'Tab') {
      // APG: Tab closes the menu instead of walking focus out of it.
      e.preventDefault();
      closeRef.current();
      return;
    }
    if (!root) return;
    const active = document.activeElement as HTMLElement | null;
    const submenuEl = root.querySelector<HTMLElement>('[data-submenu]');
    const inSubmenu = !!(active && submenuEl && submenuEl.contains(active));
    // The navigable list is the submenu's items when focus is inside
    // it, otherwise the main column's items.
    const list = inSubmenu
      ? Array.from(submenuEl!.querySelectorAll<HTMLElement>(ITEM_SELECTOR))
      : Array.from(root.querySelectorAll<HTMLElement>(ITEM_SELECTOR)).filter(
          (b) => !submenuEl || !submenuEl.contains(b),
        );
    const idx = active ? list.indexOf(active) : -1;

    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (list.length === 0) return;
      // With nothing focused yet (idx === -1), Down lands on the first
      // item and Up on the LAST — the plain (idx - 1 + length) formula
      // would land Up on length - 2 instead.
      const next =
        e.key === 'ArrowDown'
          ? list[(idx + 1) % list.length]
          : idx === -1
            ? list[list.length - 1]
            : list[(idx - 1 + list.length) % list.length];
      (next ?? list[0])?.focus();
      return;
    }
    if (e.key === 'Home') {
      e.preventDefault();
      list[0]?.focus();
      return;
    }
    if (e.key === 'End') {
      e.preventDefault();
      list[list.length - 1]?.focus();
      return;
    }
    if (e.key === 'ArrowRight' && sub && active?.dataset.menuMove !== undefined) {
      e.preventDefault();
      sub.onOpen();
      requestAnimationFrame(() => {
        root
          .querySelector<HTMLElement>('[data-submenu]')
          ?.querySelector<HTMLElement>(ITEM_SELECTOR)
          ?.focus();
      });
      return;
    }
    if (e.key === 'ArrowLeft' && inSubmenu && sub) {
      e.preventDefault();
      sub.onClose();
      // Same suppression as the Escape path: refocusing the trigger
      // is a return, not an open request.
      suppressSubmenuFocusOpenRef.current = true;
      root.querySelector<HTMLElement>('[data-menu-move]')?.focus();
      return;
    }
    // Printable-character typeahead: jump to the next item whose label
    // starts with the typed character.
    if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const ch = e.key.toLowerCase();
      const start = idx + 1;
      for (let n = 0; n < list.length; n++) {
        const item = list[(start + n) % list.length];
        if (item && item.textContent?.trim().toLowerCase().startsWith(ch)) {
          e.preventDefault();
          item.focus();
          return;
        }
      }
    }
  };

  return { onKeyDown, suppressSubmenuFocusOpenRef };
}
