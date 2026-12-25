import { Fragment, type ReactNode } from "react";

import { FileTypeIcon } from "./files/fileIcons";
import { plainPath, relativeTo } from "./format";

export type OpenReference = (path: string, line?: number) => void;

export type ParsedFileLink = {
  path: string;
  line?: number;
  endLine?: number;
};

export function fileReference(text: string): { path: string; line: number } | null {
  if (text.includes("://") || /[\n<>]/.test(text)) return null;
  const match = /^(.+\.[\w-]+):([1-9]\d*)(?::[1-9]\d*)?$/.exec(text);
  const line = Number(match?.[2]);
  return match && Number.isSafeInteger(line) ? { path: match[1], line } : null;
}

/**
 * Parses a Markdown link target that points to a local workspace file:
 * - `file:///c:/Kod/src/app.ts`
 * - `file:///c:/Kod/src/app.ts#L10` / `#L10-L20` / `#10`
 * - `file:///home/user/proj/src/app.ts:10`
 * - `file://src/app.ts`
 * - relative project paths like `src/app.ts#L10` (only when `allowRelative` is true)
 *
 * Returns `null` for external URLs (`http:`, `https:`, `mailto:`, etc.) and `#anchors`.
 */
export function parseFileLink(
  rawHref: string,
  projectRoot?: string | null,
  allowRelative = true,
): ParsedFileLink | null {
  const trimmed = rawHref.trim();
  if (!trimmed || trimmed.startsWith("#")) return null;

  const isFileScheme = /^file:\/\//i.test(trimmed);
  if (!isFileScheme) {
    if (!allowRelative) return null;
    // Reject any non-file URI scheme (`https:`, `mailto:`, `javascript:`, etc.) and protocol-relative URLs.
    if (/^[a-z][a-z0-9+.-]*:/i.test(trimmed) || trimmed.startsWith("//")) return null;
  }

  // Split optional `#L10` / `#L10-L20` / `#10` fragment.
  let line: number | undefined;
  let endLine: number | undefined;
  let withoutHash = trimmed;
  const hashIndex = trimmed.indexOf("#");
  if (hashIndex !== -1) {
    const fragment = trimmed.slice(hashIndex + 1);
    withoutHash = trimmed.slice(0, hashIndex);
    const lineMatch = /^L?([1-9]\d*)(?:-L?([1-9]\d*))?$/i.exec(fragment);
    if (lineMatch) {
      const start = Number(lineMatch[1]);
      if (Number.isSafeInteger(start)) line = start;
      if (lineMatch[2]) {
        const end = Number(lineMatch[2]);
        if (Number.isSafeInteger(end) && end >= start) endLine = end;
      }
    }
  }

  let rawPath = withoutHash;
  if (isFileScheme) {
    rawPath = rawPath.replace(/^file:\/\//i, "");
    // Strip optional `localhost` authority (`file://localhost/C:/...` or `file://localhost/home/...`).
    if (/^localhost\//i.test(rawPath)) {
      rawPath = rawPath.slice("localhost".length);
    }
    // Windows drive path in file URI: `/c:/Kod/...` -> `c:/Kod/...`
    if (/^\/[A-Za-z]:[\\/]/.test(rawPath)) {
      rawPath = rawPath.slice(1);
    }
  }

  try {
    rawPath = decodeURIComponent(rawPath);
  } catch {
    // Keep raw string when percent-encoding is malformed.
  }

  // Support trailing `:line` or `:line:col` when no `#L` fragment was given.
  if (line === undefined) {
    const colonMatch = /^(.+):([1-9]\d*)(?::[1-9]\d*)?$/.exec(rawPath);
    if (colonMatch) {
      const parsedLine = Number(colonMatch[2]);
      if (Number.isSafeInteger(parsedLine)) {
        rawPath = colonMatch[1];
        line = parsedLine;
      }
    }
  }

  rawPath = rawPath.replace(/\\/g, "/").replace(/^(?:\.\/)+/, "");
  if (!rawPath || /[\n<>]/.test(rawPath)) return null;

  // For relative non-file links, require a plausible file name with an extension.
  if (!isFileScheme && !/(?:^|\/)[^/]+\.[\w-]+$/.test(rawPath)) {
    return null;
  }

  const normalized =
    projectRoot !== undefined && projectRoot !== null && projectRoot.trim() !== ""
      ? relativeTo(plainPath(projectRoot), rawPath)
      : rawPath;

  return { path: normalized, line, endLine };
}

export function fileLinkTitle(link: ParsedFileLink): string {
  if (link.line === undefined) return link.path;
  if (link.endLine !== undefined && link.endLine !== link.line) {
    return `${link.path}#L${link.line}-L${link.endLine}`;
  }
  return `${link.path}:${link.line}`;
}

export function fileLinkNode(
  label: string,
  link: ParsedFileLink,
  onOpen?: OpenReference,
): ReactNode {
  const title = fileLinkTitle(link);
  const content = (
    <>
      <span className="file-link-icon">
        <FileTypeIcon path={link.path} size={14} />
      </span>
      <span className="file-link-label">{label}</span>
    </>
  );
  if (!onOpen) {
    return (
      <span className="file-link file-link-static" title={title}>
        {content}
      </span>
    );
  }
  return (
    <button
      type="button"
      className="file-link"
      title={title}
      onClick={() => onOpen(link.path, link.line)}
    >
      {content}
    </button>
  );
}

export function referenceNode(text: string, onOpen: OpenReference): ReactNode {
  const location = fileReference(text);
  return location ? (
    <button
      type="button"
      className="file-reference code-inline"
      onClick={() => onOpen(location.path, location.line)}
    >
      {text}
    </button>
  ) : (
    text
  );
}

export function referenceText(text: string, onOpen?: OpenReference): ReactNode {
  if (!onOpen) return text;
  const pattern = /(?<![\w:/\\])(?:[A-Za-z]:[\\/])?[\w@./\\-]+\.[\w-]+:[1-9]\d*(?::[1-9]\d*)?/g;
  const parts: ReactNode[] = [];
  let at = 0;
  for (const match of text.matchAll(pattern)) {
    parts.push(text.slice(at, match.index));
    parts.push(<Fragment key={match.index}>{referenceNode(match[0], onOpen)}</Fragment>);
    at = match.index! + match[0].length;
  }
  parts.push(text.slice(at));
  return parts;
}
