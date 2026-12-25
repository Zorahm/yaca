/**
 * Universal file format classification for the right-hand FilePanel.
 *
 * Keeps extension routing, default view modes, and tab icon hints in one pure
 * module so `FilePanel`, `Panel`, `App`, and tests agree on every format.
 */

import type { Feed } from "../../core/feed";
import { isFeedImage, isImagePath } from "../viewer/gallery";

export type FileCategory =
  | "raster-image"
  | "svg"
  | "html"
  | "markdown"
  | "csv"
  | "tsv"
  | "json"
  | "jsonl"
  | "notebook"
  | "pdf"
  | "audio"
  | "video"
  | "font"
  | "office"
  | "archive"
  | "code";

export type PanelFileIconKind =
  | "file"
  | "image"
  | "artifact"
  | "plan"
  | "html"
  | "pdf"
  | "table"
  | "media"
  | "archive";

const EXT_MAP: ReadonlyMap<string, FileCategory> = new Map([
  // Vector image (text-backed, supports Render + Code + Diff)
  ["svg", "svg"],
  // Web documents
  ["html", "html"],
  ["htm", "html"],
  ["xhtml", "html"],
  // Markdown
  ["md", "markdown"],
  ["markdown", "markdown"],
  ["mdown", "markdown"],
  ["mkd", "markdown"],
  ["mdx", "markdown"],
  // Tabular data
  ["csv", "csv"],
  ["tsv", "tsv"],
  // Structured JSON
  ["json", "json"],
  ["geojson", "json"],
  ["jsonl", "jsonl"],
  ["ndjson", "jsonl"],
  // Notebooks
  ["ipynb", "notebook"],
  // Binary viewable formats
  ["pdf", "pdf"],
  ["mp3", "audio"],
  ["wav", "audio"],
  ["ogg", "audio"],
  ["opus", "audio"],
  ["flac", "audio"],
  ["m4a", "audio"],
  ["aac", "audio"],
  ["mp4", "video"],
  ["m4v", "video"],
  ["webm", "video"],
  ["mov", "video"],
  ["ogv", "video"],
  ["ttf", "font"],
  ["otf", "font"],
  ["woff", "font"],
  ["woff2", "font"],
  ["docx", "office"],
  ["xlsx", "office"],
  ["pptx", "office"],
  ["zip", "archive"],
  ["jar", "archive"],
]);

export function fileExtension(path: string): string {
  const name = path.split(/[/\\]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export function classifyFile(path: string, feed?: Feed | null): FileCategory {
  if (isImagePath(path) || (feed !== undefined && isFeedImage(feed, path))) {
    return "raster-image";
  }
  const ext = fileExtension(path);
  return EXT_MAP.get(ext) ?? "code";
}

/** True for binary formats rendered via the `preview:` protocol or `workspace_file_info`. */
export function isBinaryPreviewCategory(category: FileCategory): boolean {
  return (
    category === "pdf" ||
    category === "audio" ||
    category === "video" ||
    category === "font" ||
    category === "office" ||
    category === "archive"
  );
}

/** True for text-backed formats that offer a rich Render/Preview view beside Code (and Diff). */
export function supportsRenderView(category: FileCategory): boolean {
  return (
    category === "svg" ||
    category === "html" ||
    category === "markdown" ||
    category === "csv" ||
    category === "tsv" ||
    category === "json" ||
    category === "jsonl" ||
    category === "notebook"
  );
}

/**
 * Default text view mode when opening a file without an explicit line number.
 *
 * Visual and document formats open directly in Render so PNG/SVG/HTML/Markdown/CSV/Notebook
 * files show their rendered form immediately; JSON/JSONL and code stay in Code with one-click Render.
 */
export function defaultTextView(category: FileCategory): "render" | "code" {
  switch (category) {
    case "svg":
    case "html":
    case "markdown":
    case "csv":
    case "tsv":
    case "notebook":
      return "render";
    default:
      return "code";
  }
}

export function tabIconKind(path: string, feed?: Feed | null): PanelFileIconKind {
  const category = classifyFile(path, feed);
  switch (category) {
    case "raster-image":
    case "svg":
      return "image";
    case "html":
      return "html";
    case "pdf":
      return "pdf";
    case "csv":
    case "tsv":
      return "table";
    case "audio":
    case "video":
      return "media";
    case "archive":
      return "archive";
    default:
      return "file";
  }
}
