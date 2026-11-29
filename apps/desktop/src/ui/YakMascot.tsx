import { useLayoutEffect, useRef, useSyncExternalStore } from "react";

import { YacaGlyph } from "./Logo";
import "./yak-mascot.css";

const motionQuery = "(prefers-reduced-motion: reduce)";
/** Typing is answered now and then: a subtle core glance, then quiet for this long. */
const reactionGapMs = 3000;
// The reaction waits for `beginElement()`; `fill="remove"` lets the glyph settle
// back to rest when it ends.
const reactionTiming = {
  begin: "indefinite",
  fill: "remove",
  "data-yak-reaction": "",
} as const;

function subscribeToMotion(onChange: () => void) {
  const query = window.matchMedia(motionQuery);
  query.addEventListener("change", onChange);
  return () => query.removeEventListener("change", onChange);
}

function readReducedMotion() {
  return window.matchMedia(motionQuery).matches;
}

/**
 * The emblem on the home screen. It has no controls: now and then, while the
 * person types, the core glances subtly left and right of the stem. Under
 * reduced motion it stays still.
 */
export function YakMascot({ keystrokes }: { keystrokes: number }) {
  const svg = useRef<SVGSVGElement>(null);
  const lastReaction = useRef(Number.NEGATIVE_INFINITY);
  const reducedMotion = useSyncExternalStore(subscribeToMotion, readReducedMotion, () => true);

  useLayoutEffect(() => {
    if (keystrokes === 0 || reducedMotion) return;
    const now = performance.now();
    if (now - lastReaction.current < reactionGapMs) return;
    lastReaction.current = now;
    // begin="indefinite" with beginElement() rather than begin="0s": the SVG's
    // timeline has been running since the home screen opened, so 0s would
    // already be in the past.
    svg.current?.querySelectorAll<SVGAnimationElement>("[data-yak-reaction]")
      .forEach((animation) => animation.beginElement());
  }, [keystrokes, reducedMotion]);

  // The core keeps its place and size; a reaction makes it glance left and right of the stem.
  const coreAnimation = !reducedMotion && (
    <animateTransform
      {...reactionTiming} dur="1.2s" attributeName="transform" type="translate"
      values="0 0;-1.5 0;1.5 0;0 0" keyTimes="0;0.3;0.7;1" calcMode="spline"
      keySplines="0.05 0.7 0.1 1;0.4 0 0.2 1;0.05 0.7 0.1 1"
    />
  );

  return (
    <div className="yak-mascot">
      <svg ref={svg} viewBox="0 0 48 48" fill="currentColor" aria-hidden="true" focusable="false">
        <YacaGlyph coreAnimation={coreAnimation} />
      </svg>
    </div>
  );
}
