/**
 * Scroll-intent decisions of the feed (§4), extracted as pure arithmetic.
 *
 * Virtualization (virtua) gives us measurements, but the *decision* of what to
 * do with them belongs to the feed. Keeping it free of DOM, scroll events and
 * the clock is what makes the streaming case provable in tests: jsdom/node
 * cannot lay out text, so the repeated-append scenario is checked as a frame
 * sequence over these functions instead of by eyeballing a browser window.
 */

export type ScrollState = {
  /** Distance scrolled from the top. */
  offset: number;
  /** Total scrollable content height. */
  scrollSize: number;
  /** Visible height of the scrollport. */
  viewportSize: number;
};

/** How close to the bottom counts as "the human is at the bottom". */
export const STICK_PX = 80;

/** Whether the content overflows the viewport enough to scroll at all. */
export function canScroll(state: ScrollState): boolean {
  return state.scrollSize > state.viewportSize + 1;
}

/** Gap between the bottom edge of the scrollport and the content end. */
export function bottomGap(state: ScrollState): number {
  return Math.max(0, state.scrollSize - state.offset - state.viewportSize);
}

/**
 * Whether the human is at (or within `stickPx` of) the bottom right now.
 * While true the feed owns the scroll; while false scrolling is the human's.
 */
export function shouldStick(state: ScrollState, stickPx: number = STICK_PX): boolean {
  return bottomGap(state) <= stickPx;
}

/**
 * Where the viewport must sit to show the very end of the content.
 * This is what the feed applies on every frame while holding the bottom.
 */
export function followTarget(state: ScrollState): number {
  return Math.max(0, state.scrollSize - state.viewportSize);
}

/**
 * How far below the commanded spot a scroll reading may still be ours, not
 * the human's. Browser clamping and library-side adjustments move a few
 * pixels; a wheel notch moves tens.
 */
export const DRIFT_PX = 8;

/**
 * Updates the pinned scroll anchor when the viewport height grows.
 *
 * When the composer shrinks (e.g. exiting input mode or clearing lines) or a
 * notice bar closes, the scrollport grows and the browser clamps `scrollTop`
 * downward by up to that height increase. Shifting the commanded anchor by the
 * same delta keeps that clamp from looking like a human scroll upward.
 */
export function shiftCommandedForViewport(
  commanded: number | null,
  prevViewportSize: number,
  nextViewportSize: number,
): number | null {
  if (commanded === null) return null;
  const grew = Math.max(0, nextViewportSize - prevViewportSize);
  return grew > 0 ? Math.max(0, commanded - grew) : commanded;
}

/**
 * Whether a pinned viewport still belongs to the feed.
 *
 * When `userDriven` is `false` (no active scrollbar drag, touch swipe, or
 * pointer-scroll gesture), a `scroll` reading cannot be the human scrolling up:
 * it comes from browser scroll clamping, `virtua` re-measuring items on a tab
 * or width change, or focus/visibility transitions. Holding the pin in that
 * case prevents involuntary rewinds to older messages.
 *
 * When `userDriven` is `true`, pinned release checks motion above the last
 * commanded anchor (`Math.min(commanded, followTarget(state))`) rather than a
 * bare bottom threshold, because the measured bottom lags a frame during
 * streaming. Without a command yet, `shouldStick` applies.
 */
export function shouldHold(
  state: ScrollState,
  commanded: number | null,
  driftPx: number = DRIFT_PX,
  userDriven: boolean = true,
): boolean {
  if (!userDriven) return true;
  if (commanded === null) return shouldStick(state);
  const anchor = Math.min(commanded, followTarget(state));
  return state.offset >= anchor - driftPx || shouldStick(state);
}
