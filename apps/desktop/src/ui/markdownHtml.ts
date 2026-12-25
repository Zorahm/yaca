/**
 * Safe HTML tag scanning helpers for `markdownTree.ts`.
 *
 * Extracts attributes and finds balanced closing tags for the small subset of
 * HTML commonly used in READMEs and Markdown documents, without invoking the
 * DOM or injecting raw HTML.
 */

import type { Align } from "./markdownTable";

const ENTITIES: Record<string, string> = {
  amp: "&",
  lt: "<",
  gt: ">",
  quot: '"',
  apos: "'",
  nbsp: "\u00a0",
  copy: "©",
  hellip: "…",
  mdash: "—",
  ndash: "–",
};

export function decodeEntity(name: string): string | null {
  if (name[0] === "#") {
    const code =
      name[1] === "x" || name[1] === "X"
        ? parseInt(name.slice(2), 16)
        : parseInt(name.slice(1), 10);
    if (!Number.isFinite(code) || code <= 0 || code > 0x10ffff) return null;
    return String.fromCodePoint(code);
  }
  return ENTITIES[name] ?? null;
}

export function decodeHtmlEntities(value: string): string {
  return value.replace(/&(#[xX]?[0-9a-fA-F]+|[a-zA-Z]+);/g, (whole, name: string) => {
    return decodeEntity(name) ?? whole;
  });
}

/** Parse attributes from the inside of an opening HTML tag. */
export function parseHtmlAttrs(raw: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  const pattern = /([a-zA-Z_:][a-zA-Z0-9_.:-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(raw)) !== null) {
    const name = match[1].toLowerCase();
    const val = match[2] ?? match[3] ?? match[4] ?? "";
    attrs[name] = decodeHtmlEntities(val);
  }
  return attrs;
}

/** Read a safe `align` attribute value for block elements. */
export function parseHtmlAlign(attrs: Record<string, string>): Align | undefined {
  const value = attrs.align?.toLowerCase();
  if (value === "left" || value === "center" || value === "right") return value;
  return undefined;
}

export type HtmlOpenTag = {
  name: string;
  attrs: Record<string, string>;
  selfClosing: boolean;
  /** Index immediately after the closing `>`. */
  end: number;
};

/**
 * Match an opening HTML tag starting at `text[at] === "<"`.
 * Returns `null` if it is not a well-formed opening tag.
 */
export function matchOpenTag(text: string, at: number): HtmlOpenTag | null {
  if (text[at] !== "<") return null;
  const nameMatch = /^<([a-zA-Z][a-zA-Z0-9-]*)(?=[\s/>])/.exec(text.slice(at));
  if (!nameMatch) return null;

  let i = at + nameMatch[0].length;
  let quote: '"' | "'" | null = null;
  while (i < text.length) {
    const ch = text[i];
    if (quote) {
      if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === ">") {
      const before = text[i - 1];
      const selfClosing = before === "/";
      const rawAttrs = text.slice(at + nameMatch[0].length, selfClosing ? i - 1 : i);
      return {
        name: nameMatch[1].toLowerCase(),
        attrs: parseHtmlAttrs(rawAttrs),
        selfClosing,
        end: i + 1,
      };
    }
    i += 1;
  }
  return null;
}

/**
 * Find the matching closing tag `</tagName>` starting at `from`, accounting
 * for nested tags with the same name.
 */
export function findClosingTag(
  text: string,
  from: number,
  tagName: string,
): { innerEnd: number; end: number } | null {
  const lower = tagName.toLowerCase();
  const token = new RegExp(`<(/?)${lower}\\b(?:[^>"']|"[^"]*"|'[^']*')*>`, "gi");
  token.lastIndex = from;
  let depth = 1;
  let match: RegExpExecArray | null;
  while ((match = token.exec(text)) !== null) {
    const isClose = match[1] === "/";
    const selfClosing = !isClose && match[0].endsWith("/>");
    if (isClose) {
      depth -= 1;
      if (depth === 0) {
        return { innerEnd: match.index, end: match.index + match[0].length };
      }
    } else if (!selfClosing) {
      depth += 1;
    }
  }
  return null;
}

/** Tags whose content is dropped completely rather than rendered as text. */
export const DROPPED_HTML_TAGS = new Set(["script", "style"]);

/** Tags that act as transparent wrappers around their inline/block children. */
export const TRANSPARENT_INLINE_TAGS = new Set(["picture", "span"]);

/** Void inline tags ignored when encountered inside Markdown or `<picture>`. */
export const IGNORED_VOID_TAGS = new Set(["source", "track", "wbr"]);

/** Paired inline tags mapped directly to safe inline formatting elements. */
export const PAIRED_INLINE_TAG_MAP: Record<string, "strong" | "em" | "del" | "sub" | "sup" | "kbd" | "mark" | "u" | "small"> = {
  strong: "strong",
  b: "strong",
  em: "em",
  i: "em",
  del: "del",
  s: "del",
  strike: "del",
  sub: "sub",
  sup: "sup",
  kbd: "kbd",
  mark: "mark",
  u: "u",
  small: "small",
};

/** Block-level HTML tag names recognized at the start of a line. */
export const BLOCK_HTML_TAG =
  /^ {0,3}<(h[1-6]|p|div|center|details|blockquote|picture)\b/i;

export const HTML_HR = /^ {0,3}<hr\s*\/?>\s*$/i;
