import { useCallback, useEffect, useRef, useState } from "react";
import { globalModels, saveGlobalModels, type ModelDefaults } from "../../core/client";

export function useModelDefaults(onChanged: () => void) {
  const [values, setValues] = useState<ModelDefaults | null>(null);
  const current = useRef<ModelDefaults | null>(null);
  const writes = useRef(Promise.resolve());
  const mounted = useRef(true);
  const [error, setError] = useState<string | null>(null);
  const [loadSeq, setLoadSeq] = useState(0);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    let live = true;
    setError(null);
    void globalModels().then(
      (next) => {
        if (live) {
          current.current = next;
          setValues(next);
        }
      },
      (e: unknown) => {
        if (live) setError(String(e));
      },
    );
    return () => {
      live = false;
    };
  }, [loadSeq]);

  const patch = useCallback(
    (change: Partial<ModelDefaults>) => {
      if (!current.current) return;
      const previous = current.current;
      const next = { ...previous, ...change };
      current.current = next;
      setValues(next);
      setError(null);
      // Navigation cannot cancel pending edits, and older writes cannot win.
      writes.current = writes.current.then(async () => {
        try {
          await saveGlobalModels(next);
          if (mounted.current) {
            setError(null);
            onChanged();
          }
        } catch (e: unknown) {
          // Roll back only if no newer optimistic patch has superseded `next`.
          if (current.current === next) {
            current.current = previous;
            if (mounted.current) setValues(previous);
          }
          if (mounted.current) setError(String(e));
        }
      });
    },
    [onChanged],
  );

  const retry = useCallback(() => {
    setLoadSeq((n) => n + 1);
  }, []);

  return { values, error, patch, retry };
}
