/**
 * Lightweight ANSI/VT100 escape sequence stripper for the UI.
 *
 * The Rust backend strips escapes from live shell output, and this fallback
 * keeps older persisted sessions readable too.
 */

// Matches CSI (\x1b[... / \x9b...), OSC (\x1b]...BEL/ST), DCS/SOS/PM/APC, and
// 2/3-byte ESC sequences.
// eslint-disable-next-line no-control-regex
const ANSI_ESCAPE = /\x1b(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[[0-?]*[ -/]*[@-~]|[PX^_][^\x1b]*\x1b\\|[ -/]*[@-~])|\x9b[0-?]*[ -/]*[@-~]/g;

export function stripAnsi(text: string): string {
  if (!text.includes("\x1b") && !text.includes("\x9b")) return text;
  return text.replace(ANSI_ESCAPE, "");
}
