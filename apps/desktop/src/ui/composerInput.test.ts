import { describe, expect, it, vi } from "vitest";

import { isCompositionKeyEvent, syncTextareaHeight, type TextareaResizeTarget } from "./composerInput";

describe("isCompositionKeyEvent", () => {
  it("recognizes active composition, IME keyCode 229, Process, and Dead keys", () => {
    expect(isCompositionKeyEvent({ key: "Enter" }, true)).toBe(true);
    expect(isCompositionKeyEvent({ isComposing: true, key: "Enter" })).toBe(true);
    expect(isCompositionKeyEvent({ keyCode: 229, key: "Enter" })).toBe(true);
    expect(isCompositionKeyEvent({ key: "Process" })).toBe(true);
    expect(isCompositionKeyEvent({ key: "Dead" })).toBe(true);
  });

  it("allows regular key events outside composition", () => {
    expect(isCompositionKeyEvent({ isComposing: false, keyCode: 13, key: "Enter" }, false)).toBe(
      false,
    );
    expect(isCompositionKeyEvent({ isComposing: false, keyCode: 65, key: "a" })).toBe(false);
  });
});

describe("syncTextareaHeight", () => {
  function makeTarget(heights: { offsetHeight: number; clientHeight: number; scrollHeight: number }) {
    const heightLog: string[] = [];
    let currentHeight = "";
    const setSelectionRange = vi.fn();
    const target: TextareaResizeTarget = {
      style: {
        get height() {
          return currentHeight;
        },
        set height(next: string) {
          currentHeight = next;
          heightLog.push(next);
        },
      },
      offsetHeight: heights.offsetHeight,
      clientHeight: heights.clientHeight,
      scrollHeight: heights.scrollHeight,
      parentElement: { style: { minHeight: "" } },
      setSelectionRange,
    };
    return { target, heightLog, setSelectionRange };
  }

  it("never collapses height to auto or moves selection during active composition", () => {
    const { target, heightLog, setSelectionRange } = makeTarget({
      offsetHeight: 42,
      clientHeight: 42,
      scrollHeight: 63,
    });

    const appliedCaret = syncTextareaHeight(target, true, 5);
    expect(appliedCaret).toBe(false);
    expect(heightLog).toEqual(["63px"]);
    expect(setSelectionRange).not.toHaveBeenCalled();
  });

  it("leaves height untouched during composition when content fits", () => {
    const { target, heightLog, setSelectionRange } = makeTarget({
      offsetHeight: 42,
      clientHeight: 42,
      scrollHeight: 42,
    });

    expect(syncTextareaHeight(target, true, null)).toBe(false);
    expect(heightLog).toEqual([]);
    expect(setSelectionRange).not.toHaveBeenCalled();
  });

  it("performs full auto-resize and applies pending caret outside composition", () => {
    const { target, heightLog, setSelectionRange } = makeTarget({
      offsetHeight: 63,
      clientHeight: 63,
      scrollHeight: 21,
    });

    const appliedCaret = syncTextareaHeight(target, false, 7);
    expect(appliedCaret).toBe(true);
    expect(heightLog).toEqual(["auto", "21px"]);
    expect(target.parentElement?.style.minHeight).toBe("");
    expect(setSelectionRange).toHaveBeenCalledWith(7, 7);
  });
});
