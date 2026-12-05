/**
 * Project settings in the §10 window: read, edit, write.
 *
 * Written at once, on every edit. The section has no "Save" button: it would let the
 * window show one thing while `.yaca/settings.json` held another (§0). The price is
 * a write on every click, and it is small: the file is tiny and rarely clicked.
 *
 * A write error does not roll the screen back. The chosen value stays on screen, and
 * next to it a row with the refusal stands: a window that jumped back to the old value
 * and at the same time said "not written" would tell two stories at once.
 *
 * A broken file arrives as a refusal from the core and stays one: an empty list of
 * rules in place of a typo is an interface that lied that there were no rules.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import { projectSettings, saveProjectSettings, type Settings } from "../../core/client";

export type ProjectSettings = {
  /** `null` means still reading, or the read failed; see `error`. */
  settings: Settings | null;
  error: string | null;
  /** A whole-settings edit: takes the current settings, returns the new ones. */
  patch: (change: (settings: Settings) => Settings) => void;
  retry: () => void;
};

export function useProjectSettings(project: string | null): ProjectSettings {
  const [settings, setSettings] = useState<Settings | null>(null);
  const current = useRef<Settings | null>(null);
  const writes = useRef(Promise.resolve());
  const projectRef = useRef<string | null>(project);
  projectRef.current = project;
  const [error, setError] = useState<string | null>(null);
  const [loadSeq, setLoadSeq] = useState(0);

  useEffect(() => {
    current.current = null;
    if (project === null) {
      setSettings(null);
      setError(null);
      return;
    }
    let live = true;
    setSettings(null);
    setError(null);
    // Chain reads behind any in-flight writes so rapid A -> B -> A switching
    // never reads stale data before A's queued write finishes.
    void writes.current.then(() => {
      if (!live) return;
      return projectSettings(project).then(
        (next) => {
          if (live) {
            current.current = next;
            setSettings(next);
          }
        },
        (e: unknown) => {
          if (live) setError(String(e));
        },
      );
    });
    return () => {
      live = false;
    };
  }, [project, loadSeq]);

  const patch = useCallback(
    (change: (settings: Settings) => Settings) => {
      if (project === null || current.current === null) return;
      const next = change(current.current);
      current.current = next;
      setSettings(next);
      setError(null);
      // Serialize writes so older saves cannot overwrite newer ones.
      writes.current = writes.current.then(async () => {
        try {
          await saveProjectSettings(project, next);
        } catch (e: unknown) {
          if (projectRef.current === project) setError(String(e));
        }
      });
    },
    [project],
  );

  const retry = useCallback(() => {
    setLoadSeq((n) => n + 1);
  }, []);

  return { settings, error, patch, retry };
}
