/**
 * Shared interactive image stage state for both the fullscreen viewer and the
 * side FilePanel image view: loading, resize fitting, wheel/pinch/pan gestures,
 * zoom/rotate/background controls, and copy/save actions.
 */

import { useCallback, useEffect, useLayoutEffect, useState } from "react";

import { imageFull, saveImage } from "../../core/client";
import { sentImage } from "../../core/sentImage";
import { t } from "../../i18n";
import { copyImage } from "./imageActions";
import { useImageGestures } from "./useImageGestures";
import {
  STEP,
  actual,
  clamp,
  fitted,
  hits,
  stepStage,
  toggleZoomStage,
  turned,
  zoomAt,
  type Point,
  type Size,
  type StageState,
  type View,
  type ZoomMode,
} from "./zoom";

export type { ZoomMode };

export type LoadedImage = { element: HTMLImageElement; size: Size };
export type ImageAction = "copy" | "save";
export type ImageFeedback =
  | "viewer.copied"
  | "viewer.saved"
  | "viewer.copy_failed"
  | "viewer.save_failed";
export type StageBg = "default" | "dark" | "light" | "checker";

const BG_ORDER: StageBg[] = ["default", "dark", "light", "checker"];

export function useImageStage({
  root,
  deliveryRoot,
  session,
  path,
  directSrc,
  reloadKey = 0,
  onBackdropTap,
}: {
  root: string | null;
  deliveryRoot: string | null;
  session: string | null;
  path: string;
  /** Optional pre-built image URL (e.g. an inline SVG `data:` URL or artifact URL). */
  directSrc?: string | null;
  reloadKey?: number;
  onBackdropTap?: () => void;
}) {
  const imageRoot = sentImage(path) === null ? root : (deliveryRoot ?? root);
  const [image, setImage] = useState<LoadedImage | "failed" | null>(null);
  const [box, setBox] = useState<Size | null>(null);
  const [stageState, setStageState] = useState<StageState>({ view: null, mode: "fit" });
  const [bg, setBg] = useState<StageBg>("default");
  const [attempt, setAttempt] = useState(0);
  // State, not `useRef`: portal/panel content mounts one pass later and needs a
  // measurement effect once the node attaches.
  const [stage, setStage] = useState<HTMLDivElement | null>(null);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<{ path: string; message: ImageFeedback } | null>(null);

  useLayoutEffect(() => {
    if (directSrc === undefined && imageRoot === null) {
      setImage("failed");
      setStageState({ view: null, mode: "fit" });
      return;
    }
    if (directSrc === null) {
      setImage("failed");
      setStageState({ view: null, mode: "fit" });
      return;
    }
    let alive = true;
    setImage(null);
    setStageState({ view: null, mode: "fit" });
    const sourcePromise =
      directSrc !== undefined
        ? Promise.resolve(directSrc)
        : imageFull(imageRoot!, path, session);
    sourcePromise.then(
      (src) => {
        const probe = new Image();
        probe.onload = () => {
          if (alive) {
            // SVGs without explicit width/height attributes may report 0 natural size in some engines.
            const width = probe.naturalWidth || probe.width || 600;
            const height = probe.naturalHeight || probe.height || 400;
            setImage({
              element: probe,
              size: { width, height },
            });
          }
        };
        probe.onerror = () => alive && setImage("failed");
        probe.src = src;
      },
      () => alive && setImage("failed"),
    );
    return () => {
      alive = false;
    };
  }, [imageRoot, session, path, directSrc, attempt, reloadKey]);

  useEffect(() => {
    if (feedback === null) return;
    const timer = window.setTimeout(() => setFeedback(null), 2000);
    return () => window.clearTimeout(timer);
  }, [feedback]);

  useLayoutEffect(() => {
    if (stage === null) return;
    const measure = () => setBox({ width: stage.clientWidth, height: stage.clientHeight });
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(stage);
    return () => watch.disconnect();
  }, [stage]);

  const loaded = image !== null && image !== "failed" ? image : null;
  const size = loaded?.size ?? null;

  useEffect(() => {
    if (size === null || box === null || box.width === 0 || box.height === 0) return;
    setStageState((now) => {
      if (now.view === null) return { view: fitted(size, box), mode: "fit" };
      return {
        view: now.mode === "fit" ? fitted(size, box, now.view.turns) : clamp(now.view, size, box),
        mode: now.mode,
      };
    });
  }, [size, box]);

  const change = useCallback(
    (next: (view: View, size: Size, box: Size) => View, nextMode?: ZoomMode) => {
      if (size === null || box === null || box.width === 0 || box.height === 0) return;
      setStageState((current) => stepStage(current, size, box, next, nextMode));
    },
    [size, box],
  );

  const fromCentre = useCallback(
    (event: { clientX: number; clientY: number }) => {
      const rect = stage?.getBoundingClientRect();
      if (rect === undefined) return { x: 0, y: 0 };
      return {
        x: event.clientX - rect.left - rect.width / 2,
        y: event.clientY - rect.top - rect.height / 2,
      };
    },
    [stage],
  );

  useEffect(() => {
    if (stage === null) return;
    function onWheel(event: WheelEvent) {
      // Trackpad pinch is delivered as Ctrl+wheel and would also zoom the webview.
      event.preventDefault();
      const at = fromCentre(event);
      const factor = Math.pow(STEP, -event.deltaY / 100);
      change((v, s, b) => zoomAt(v, factor, at, s, b));
    }
    stage.addEventListener("wheel", onWheel, { passive: false });
    return () => stage.removeEventListener("wheel", onWheel);
  }, [stage, fromCentre, change]);

  const { view, mode: zoomMode } = stageState;

  const onImage = useCallback(
    (at: Point) => view !== null && size !== null && hits(view, size, at),
    [view, size],
  );

  const toggleZoom = useCallback(
    (at: Point, touch: boolean) => {
      if (size === null || box === null || box.width === 0 || box.height === 0) return;
      setStageState((current) => toggleZoomStage(current, at, touch, size, box));
    },
    [size, box],
  );

  const gestures = useImageGestures(
    fromCentre,
    change,
    (at) => {
      if (onImage(at)) return true;
      onBackdropTap?.();
      return false;
    },
    (at) => toggleZoom(at, true),
  );

  const runAction = useCallback(
    async (action: ImageAction) => {
      if (loaded === null || busy) return;
      if (action === "save" && imageRoot === null) return;
      setBusy(true);
      setFeedback(null);
      try {
        if (action === "copy") {
          await copyImage(imageRoot ?? "", path, loaded.element);
          setFeedback({ path, message: "viewer.copied" });
        } else {
          const saved = await saveImage(imageRoot!, path, t("viewer.save"), session);
          if (saved) setFeedback({ path, message: "viewer.saved" });
        }
      } catch {
        setFeedback({
          path,
          message: action === "copy" ? "viewer.copy_failed" : "viewer.save_failed",
        });
      } finally {
        setBusy(false);
      }
    },
    [loaded, busy, imageRoot, path, session],
  );

  const centre = { x: 0, y: 0 };
  const zoomIn = () => change((v, s, b) => zoomAt(v, STEP, centre, s, b), "custom");
  const zoomOut = () => change((v, s, b) => zoomAt(v, 1 / STEP, centre, s, b), "custom");
  const fit = () => change((v, s, b) => fitted(s, b, v.turns), "fit");
  const full = () => change(actual, "actual");
  const turn = () => change(turned, zoomMode);
  const cycleBg = () => setBg((now) => BG_ORDER[(BG_ORDER.indexOf(now) + 1) % BG_ORDER.length]);
  const retry = () => setAttempt((n) => n + 1);
  const clearFeedback = () => setFeedback(null);

  return {
    image,
    loaded,
    view,
    zoomMode,
    bg,
    stage,
    setStage,
    busy,
    feedback,
    clearFeedback,
    actionsDisabled: loaded === null || busy,
    gestures,
    fromCentre,
    onImage,
    toggleZoom,
    runAction,
    zoomIn,
    zoomOut,
    fit,
    full,
    turn,
    cycleBg,
    retry,
  };
}
