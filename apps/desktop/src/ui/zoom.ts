/**
 * Native webview zoom (Ctrl/Cmd +, -, 0).
 *
 * Only the webview's own zoom is used: CSS `zoom`, transforms or a root
 * `font-size` would scale the layout without scaling what the webview itself
 * draws (scrollbars, native menus, the browser column's host rect).
 *
 * The zoom is applied at once; the preference is written after a short pause
 * so a held `+` does not hit the disk on every key repeat.
 */

import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useCallback, useEffect, useRef, useState } from "react";

import { preferences, setPreferences, type Preferences } from "../core/client";
import { inTauri } from "../core/demo";

/** Discrete zoom steps, in percent. */
export const ZOOM_STEPS = [70, 80, 90, 100, 110, 120, 125, 135, 150, 175, 200] as const;
export const ZOOM_DEFAULT = 100;
const ZOOM_MIN = ZOOM_STEPS[0];
const ZOOM_MAX = ZOOM_STEPS[ZOOM_STEPS.length - 1];

const SAVE_DELAY_MS = 280;
const HUD_MS = 1200;

export function clampZoom(percent: number): number {
  if (!Number.isFinite(percent)) return ZOOM_DEFAULT;
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(percent)));
}

/** The next step up or down; a value between steps moves to the neighbouring step. */
export function stepZoom(current: number, direction: 1 | -1): number {
  const now = clampZoom(current);
  if (direction === 1) return ZOOM_STEPS.find((s) => s > now) ?? ZOOM_MAX;
  return [...ZOOM_STEPS].reverse().find((s) => s < now) ?? ZOOM_MIN;
}

export type ZoomAction = "in" | "out" | "reset";

/**
 * What a key press asks of the zoom. `code` first so the binding survives any
 * layout (Russian included), `key` as the fallback; `Shift` is not required
 * because `+` is `Shift+=` on most keyboards.
 */
export function zoomAction(e: Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "altKey" | "code" | "key">): ZoomAction | null {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return null;
  if (e.code === "Equal" || e.code === "NumpadAdd" || e.key === "+" || e.key === "=") return "in";
  if (e.code === "Minus" || e.code === "NumpadSubtract" || e.key === "-") return "out";
  if (e.code === "Digit0" || e.code === "Numpad0" || e.key === "0") return "reset";
  return null;
}

async function applyZoom(percent: number): Promise<void> {
  if (!inTauri) return;
  try {
    await getCurrentWebview().setZoom(clampZoom(percent) / 100);
  } catch (e) {
    console.error("could not set webview zoom", e);
  }
}

/**
 * Owns the zoom of this window: keyboard, saved preference, HUD value.
 * Returns the percent to show in the HUD (`null` while hidden).
 */
export function useUiZoom(prefs: Preferences): number | null {
  const [hud, setHud] = useState<number | null>(null);
  const current = useRef(clampZoom(prefs.uiZoomPercent));
  const saveTimer = useRef<number | undefined>(undefined);
  const hudTimer = useRef<number | undefined>(undefined);
  const pending = useRef(false);

  // The preference changed elsewhere (settings control): follow it, unless a
  // local change is still waiting to be saved, which is newer.
  useEffect(() => {
    if (pending.current) return;
    const next = clampZoom(prefs.uiZoomPercent);
    if (next === current.current) return;
    current.current = next;
    void applyZoom(next);
  }, [prefs.uiZoomPercent]);

  // The saved value is applied by the shell before the window shows; this
  // covers the stand and a webview reload.
  useEffect(() => {
    void applyZoom(current.current);
  }, []);

  const save = useCallback(() => {
    window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      const value = current.current;
      void preferences()
        .then((latest) => setPreferences({ ...latest, uiZoomPercent: value }))
        .catch((e) => console.error("could not save zoom", e))
        .finally(() => {
          if (current.current === value) pending.current = false;
        });
    }, SAVE_DELAY_MS);
  }, []);

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.isComposing || e.keyCode === 229 || e.key === "Process" || e.key === "Dead") return;
      const action = zoomAction(e);
      if (action === null) return;
      e.preventDefault();
      e.stopPropagation();
      const next =
        action === "reset" ? ZOOM_DEFAULT : stepZoom(current.current, action === "in" ? 1 : -1);
      if (next !== current.current) {
        current.current = next;
        pending.current = true;
        void applyZoom(next);
        save();
      }
      setHud(next);
      window.clearTimeout(hudTimer.current);
      hudTimer.current = window.setTimeout(() => setHud(null), HUD_MS);
    }
    window.addEventListener("keydown", onKey, { capture: true });
    return () => {
      window.removeEventListener("keydown", onKey, { capture: true });
      window.clearTimeout(hudTimer.current);
    };
  }, [save]);

  return hud;
}
