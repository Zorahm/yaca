import { describe, expect, it } from "vitest";

import { inComposer, inMenuTarget, isEditableTarget } from "./keyboard";

describe("keyboard target helpers", () => {
  it("detects editable targets and ignores non-editable containers", () => {
    expect(isEditableTarget({ tagName: "INPUT" } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: "TEXTAREA" } as unknown as EventTarget)).toBe(true);
    expect(isEditableTarget({ tagName: "SELECT" } as unknown as EventTarget)).toBe(true);
    expect(
      isEditableTarget({ tagName: "DIV", isContentEditable: true } as unknown as EventTarget),
    ).toBe(true);
    expect(
      isEditableTarget({ tagName: "DIV", isContentEditable: false } as unknown as EventTarget),
    ).toBe(false);
    expect(isEditableTarget(null)).toBe(false);
  });

  it("matches only textareas inside the composer", () => {
    const composerTextarea = {
      tagName: "TEXTAREA",
      closest: (selector: string) => (selector === ".composer" ? {} : null),
    } as unknown as EventTarget;
    const summaryTextarea = {
      tagName: "TEXTAREA",
      closest: () => null,
    } as unknown as EventTarget;
    const composerButton = {
      tagName: "BUTTON",
      closest: (selector: string) => (selector === ".composer" ? {} : null),
    } as unknown as EventTarget;

    expect(inComposer(composerTextarea)).toBe(true);
    expect(inComposer(summaryTextarea)).toBe(false);
    expect(inComposer(composerButton)).toBe(false);
  });

  it("detects menu and listbox targets", () => {
    const insideMenu = {
      closest: (selector: string) =>
        selector.includes('[role="menu"]') || selector.includes(".menu") ? {} : null,
    } as unknown as EventTarget;
    const outsideMenu = {
      closest: () => null,
    } as unknown as EventTarget;

    expect(inMenuTarget(insideMenu)).toBe(true);
    expect(inMenuTarget(outsideMenu)).toBe(false);
    expect(inMenuTarget(null)).toBe(false);
  });
});
