/**
 * Input-composition and auto-resize helpers for the composer textarea.
 *
 * macOS Dictation and CJK/accent IMEs drive `<textarea>` via WebKit's marked-text
 * composition (`compositionstart` .. `compositionend`). Intercepting composition
 * key events or collapsing `style.height = "auto"` / mutating selection mid-composition
 * causes WebKit to abort or prematurely commit the active dictation session.
 */

export type CompositionKeyLike = {
  isComposing?: boolean;
  keyCode?: number;
  key?: string;
};

/** Whether a keyboard event belongs to an active IME or macOS Dictation session. */
export function isCompositionKeyEvent(event: CompositionKeyLike, composing = false): boolean {
  return (
    composing ||
    event.isComposing === true ||
    event.keyCode === 229 ||
    event.key === "Process" ||
    event.key === "Dead"
  );
}

export type TextareaResizeTarget = {
  style: { height: string };
  offsetHeight: number;
  clientHeight: number;
  scrollHeight: number;
  parentElement: { style: { minHeight: string } } | null;
  setSelectionRange: (start: number, end: number) => void;
};

/**
 * Syncs textarea auto-height without disturbing active IME/Dictation marked text.
 *
 * While composing, avoid collapsing `style.height = "auto"` (which forces a shrinking
 * reflow that can drop marked text in WKWebView) and defer programmatic caret updates
 * until `compositionend`.
 */
export function syncTextareaHeight(
  node: TextareaResizeTarget,
  composing: boolean,
  pendingCaret: number | null,
): boolean {
  if (composing) {
    if (node.scrollHeight > node.clientHeight) {
      node.style.height = `${node.scrollHeight}px`;
    }
    return false;
  }

  const parent = node.parentElement;
  const prevHeight = node.offsetHeight;
  if (parent && prevHeight > 0) {
    parent.style.minHeight = `${prevHeight}px`;
  }
  node.style.height = "auto";
  node.style.height = `${node.scrollHeight}px`;
  if (parent) {
    parent.style.minHeight = "";
  }
  if (pendingCaret !== null) {
    node.setSelectionRange(pendingCaret, pendingCaret);
    return true;
  }
  return false;
}
