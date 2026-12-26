/**
 * Keyboard.
 *
 * Only the shortcuts that have an action behind them. `⌘K`, `⌘N`, `⌘F` and
 * `⌘,` lead to the command palette, the session list, search and settings; none
 * of those is in this slice, and a shortcut that does nothing is no better than
 * a button that does nothing.
 *
 * `Esc Esc` rolls back to the previous message: it finds the last checkpoint
 * taken before that message and shows the file list. The person confirms the
 * rollback itself. `Esc` pressed inside the right panel does not reach here: the
 * panel closes itself and stops the event.
 */

import { useEffect, useRef } from "react";

/** How soon a second `Esc` must follow the first to count as the second. */
const DOUBLE_ESC_MS = 600;

export type Shortcuts = {
  stop: () => void;
  rollbackToPreviousMessage: () => void;
  nextMode: () => void;
  /** While a permission request is pending, the keys belong to it. */
  suspended: boolean;
  /** The right panel is open. */
  panelOpen: boolean;
  /** `⌘⇧O` — close the right panel (fallback when `togglePanel` is not supplied). */
  closePanel: () => void;
  /** `⌘⇧O` — toggle the right panel open/closed. */
  togglePanel?: () => void;
  /** `⌘⇧B` — toggle the browser column open/closed. */
  toggleBrowser?: () => void;
  /** `⌘⇧E` — toggle the workspace files column open/closed. */
  toggleFiles?: () => void;
  /** `⌥←` / `⌥→` — the adjacent file in the file panel. */
  prevFile: () => void;
  nextFile: () => void;
};

export function useShortcuts(shortcuts: Shortcuts): void {
  const lastEsc = useRef(0);
  const current = useRef(shortcuts);
  current.current = shortcuts;

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      const s = current.current;
      if (
        s.suspended ||
        event.defaultPrevented ||
        event.isComposing ||
        event.keyCode === 229 ||
        event.key === "Process" ||
        event.key === "Dead" ||
        hasOpenModal()
      ) return;

      const meta = event.ctrlKey || event.metaKey;

      if (event.key === "Escape") {
        if (inMenuTarget(event.target)) return;
        const now = Date.now();
        if (now - lastEsc.current < DOUBLE_ESC_MS) {
          lastEsc.current = 0;
          event.preventDefault();
          s.rollbackToPreviousMessage();
          return;
        }
        lastEsc.current = now;
        s.stop();
        return;
      }

      if (meta && event.shiftKey && !event.altKey) {
        const upper = event.key.toUpperCase();
        if (upper === "O") {
          if (s.togglePanel) {
            event.preventDefault();
            s.togglePanel();
            return;
          }
          if (s.panelOpen) {
            event.preventDefault();
            s.closePanel();
            return;
          }
        }
        if (upper === "B" && s.toggleBrowser) {
          event.preventDefault();
          s.toggleBrowser();
          return;
        }
        if (upper === "E" && s.toggleFiles) {
          event.preventDefault();
          s.toggleFiles();
          return;
        }
      }

      if (s.panelOpen && event.altKey && !meta) {
        if (event.key === "ArrowLeft") {
          event.preventDefault();
          s.prevFile();
          return;
        }
        if (event.key === "ArrowRight") {
          event.preventDefault();
          s.nextFile();
          return;
        }
      }

      // A bare `⇥` is not intercepted: only one mode axis is left, so there is
      // no longer a reason to take the plain focus move away from the field.
      if (event.key === "Tab" && event.shiftKey && inComposer(event.target)) {
        event.preventDefault();
        s.nextMode();
      }
    }

    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

type TargetLike = {
  tagName?: string;
  isContentEditable?: boolean;
  closest?: (selector: string) => unknown;
};

function asTargetLike(target: EventTarget | null): TargetLike | null {
  if (target === null || typeof target !== "object") return null;
  return target as TargetLike;
}

/** Whether keyboard shortcuts should defer to text entry in an editable control. */
export function isEditableTarget(target: EventTarget | null): boolean {
  const el = asTargetLike(target);
  if (!el) return false;
  if (el.isContentEditable === true) return true;
  return el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT";
}

/** Whether a modal dialog or the settings overlay is currently open above the feed. */
export function hasOpenModal(): boolean {
  if (typeof document === "undefined") return false;
  return document.querySelector('[role="dialog"], [role="alertdialog"], .settings-overlay') !== null;
}

/** Whether the target sits inside an open menu or listbox popup. */
export function inMenuTarget(target: EventTarget | null): boolean {
  const el = asTargetLike(target);
  return typeof el?.closest === "function" && el.closest('[role="menu"], [role="listbox"], .menu') !== null;
}

/** `⇧⇥` switches the mode only from the composer: in a list or other editors it is focus traversal. */
export function inComposer(target: EventTarget | null): boolean {
  const el = asTargetLike(target);
  if (!el || el.tagName !== "TEXTAREA" || typeof el.closest !== "function") return false;
  return el.closest(".composer") !== null;
}
