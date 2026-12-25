/**
 * Pure presentation and action-matrix logic for files delivered by `Send`.
 *
 * Keeps desktop/web routing, panel-preview eligibility, OS file-manager labels,
 * and executable safety rules in one testable module shared by `SentFile`,
 * `ArtifactPanel`, and Vitest tests.
 */

import type { SentFile } from "./bindings/SentFile";
import type { PresentedFileStatus } from "./client";

export type DesktopOs = "windows" | "macos" | "linux";

export type PresentedActionKind =
  | "open_panel"
  | "open_code_panel"
  | "open_system"
  | "reveal"
  | "save_as"
  | "save_copy"
  | "save_to"
  | "copy_path"
  | "download"
  | "preview";

export type PresentedAction = {
  kind: PresentedActionKind;
  disabled: boolean;
};

export type ActionPlan = {
  primary: PresentedAction | null;
  secondary: PresentedAction[];
  overflow: PresentedAction[];
  isMissing: boolean;
  isExecutable: boolean;
  isTextScript: boolean;
  isTemp: boolean;
  isLegacy: boolean;
  isPreviewable: boolean;
  isImage: boolean;
  canClickThumbnail: boolean;
  copyValue: string | null;
};

/** Must stay aligned with `yaca_core::sent::EXECUTABLE_EXTENSIONS`. */
export const EXECUTABLE_EXTENSIONS = new Set([
  "exe",
  "msi",
  "bat",
  "cmd",
  "ps1",
  "vbs",
  "scr",
  "com",
  "pif",
  "sh",
  "appimage",
  "command",
  "dmg",
  "pkg",
]);

/** Must stay aligned with `yaca_core::sent::TEXT_SCRIPT_EXTENSIONS`. */
export const TEXT_SCRIPT_EXTENSIONS = new Set(["ps1", "sh", "bat", "cmd"]);

const IMAGE_EXTENSIONS = new Set([
  "png",
  "jpg",
  "jpeg",
  "jfif",
  "gif",
  "webp",
  "bmp",
  "ico",
  "avif",
]);

const OFFICE_EXTENSIONS = new Set(["docx", "xlsx", "pptx"]);
const ARCHIVE_EXTENSIONS = new Set(["zip", "jar", "tar", "gz", "7z", "rar"]);

/** Formats the right-hand preview panel renders natively (excluding office/archives/executables). */
const PANEL_PREVIEW_EXTENSIONS = new Set([
  ...IMAGE_EXTENSIONS,
  "svg",
  "html",
  "htm",
  "xhtml",
  "md",
  "markdown",
  "mdown",
  "mkd",
  "mdx",
  "csv",
  "tsv",
  "json",
  "geojson",
  "jsonl",
  "ndjson",
  "ipynb",
  "pdf",
  "mp3",
  "wav",
  "ogg",
  "opus",
  "flac",
  "m4a",
  "aac",
  "mp4",
  "m4v",
  "webm",
  "mov",
  "ogv",
  "ttf",
  "otf",
  "woff",
  "woff2",
  // Plain text and source code
  "txt",
  "log",
  "xml",
  "css",
  "scss",
  "sass",
  "less",
  "js",
  "jsx",
  "mjs",
  "cjs",
  "ts",
  "tsx",
  "mts",
  "cts",
  "rs",
  "py",
  "pyi",
  "go",
  "java",
  "kt",
  "kts",
  "c",
  "h",
  "cpp",
  "hpp",
  "cc",
  "cs",
  "rb",
  "php",
  "swift",
  "sql",
  "toml",
  "yaml",
  "yml",
  "ini",
  "cfg",
  "conf",
  "diff",
  "patch",
  "graphql",
  "gql",
  "proto",
  "prisma",
  "tf",
  "r",
  "lua",
  "zig",
  "dart",
  "scala",
  "ex",
  "exs",
  "erl",
  "clj",
  "hs",
  "ml",
  "vue",
  "svelte",
  "astro",
  "tex",
  "rst",
  "adoc",
  "org",
  "properties",
]);

export function fileExtOf(file: Pick<SentFile, "name" | "extension">): string {
  if (file.extension && file.extension.trim() !== "") {
    return file.extension.trim().replace(/^\./, "").toLowerCase();
  }
  const base = file.name.split(/[/\\]/).pop() ?? "";
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : "";
}

export function isExecutableFile(
  file: Pick<SentFile, "name" | "extension" | "isExecutable">,
): boolean {
  if (file.isExecutable === true) return true;
  return EXECUTABLE_EXTENSIONS.has(fileExtOf(file));
}

export function isTextScriptFile(file: Pick<SentFile, "name" | "extension">): boolean {
  return TEXT_SCRIPT_EXTENSIONS.has(fileExtOf(file));
}

export function isImageFile(file: Pick<SentFile, "name" | "mime" | "extension">): boolean {
  if (file.mime.startsWith("image/")) return true;
  return IMAGE_EXTENSIONS.has(fileExtOf(file)) || fileExtOf(file) === "svg";
}

export function isAudioFile(file: Pick<SentFile, "mime">): boolean {
  return file.mime.startsWith("audio/");
}

export function isVideoFile(file: Pick<SentFile, "mime">): boolean {
  return file.mime.startsWith("video/");
}

export function isOfficeFile(file: Pick<SentFile, "name" | "extension">): boolean {
  return OFFICE_EXTENSIONS.has(fileExtOf(file));
}

export function isArchiveFile(file: Pick<SentFile, "name" | "extension">): boolean {
  return ARCHIVE_EXTENSIONS.has(fileExtOf(file));
}

export function isPanelPreviewable(
  file: Pick<SentFile, "name" | "mime" | "extension" | "isExecutable">,
): boolean {
  if (isExecutableFile(file)) return false;
  const ext = fileExtOf(file);
  if (OFFICE_EXTENSIONS.has(ext) || ARCHIVE_EXTENSIONS.has(ext)) return false;
  if (PANEL_PREVIEW_EXTENSIONS.has(ext)) return true;
  if (file.mime.startsWith("image/") || file.mime === "application/pdf") return true;
  if (file.mime.startsWith("text/") || file.mime === "application/json") return true;
  return false;
}

export function detectDesktopOs(): DesktopOs {
  if (typeof navigator === "undefined") return "linux";
  const hint = `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}`.toLowerCase();
  if (hint.includes("win")) return "windows";
  if (hint.includes("mac")) return "macos";
  return "linux";
}

export function revealLabelKey(os: DesktopOs, short = false) {
  if (short) {
    return os === "windows"
      ? ("sent.reveal_short_windows" as const)
      : os === "macos"
        ? ("sent.reveal_short_macos" as const)
        : ("sent.reveal_short_linux" as const);
  }
  return os === "windows"
    ? ("sent.reveal_windows" as const)
    : os === "macos"
      ? ("sent.reveal_macos" as const)
      : ("sent.reveal_linux" as const);
}

/**
 * Resolves the exact button layout for a presented file across desktop/web,
 * previewable/binary, temp, executable, legacy, and deleted states.
 */
export function resolveActionPlan({
  file,
  isDesktop,
  status,
}: {
  file: SentFile;
  isDesktop: boolean;
  status?: PresentedFileStatus | null;
}): ActionPlan {
  const isExecutable = isExecutableFile(file);
  const isTextScript = isExecutable && isTextScriptFile(file);
  const isTemp = file.origin === "temp";
  const isLegacy = !file.canonicalPath;
  const isMissing = isDesktop && !isLegacy && status?.exists === false;
  const isPreviewable = isPanelPreviewable(file);
  const isImage = isImageFile(file);
  const copyValue = file.canonicalPath ?? file.displayPath ?? file.name;

  // Web / non-Tauri environment: keep preview (if supported) + Download.
  if (!isDesktop) {
    const canWebPreview = !isExecutable && (isPreviewable || file.renderType === "artifact");
    return {
      primary: canWebPreview
        ? { kind: "preview", disabled: false }
        : { kind: "download", disabled: false },
      secondary: canWebPreview ? [{ kind: "download", disabled: false }] : [],
      overflow: [],
      isMissing: false,
      isExecutable,
      isTextScript,
      isTemp,
      isLegacy,
      isPreviewable: canWebPreview,
      isImage,
      canClickThumbnail: isImage && !isExecutable,
      copyValue,
    };
  }

  // Deleted or moved local file: disable open/reveal, leave only copy path.
  if (isMissing) {
    const openDisabled: PresentedAction = isExecutable
      ? { kind: "reveal", disabled: true }
      : isPreviewable
        ? { kind: "open_panel", disabled: true }
        : { kind: "open_system", disabled: true };
    const secondary: PresentedAction[] = [];
    if (openDisabled.kind !== "reveal") {
      secondary.push({ kind: "reveal", disabled: true });
    }
    if (copyValue) {
      secondary.push({ kind: "copy_path", disabled: false });
    }
    return {
      primary: openDisabled,
      secondary,
      overflow: [],
      isMissing: true,
      isExecutable,
      isTextScript,
      isTemp,
      isLegacy,
      isPreviewable,
      isImage,
      canClickThumbnail: false,
      copyValue,
    };
  }

  // Legacy history entry without a recorded canonical disk path: operate on snapshot safely.
  if (isLegacy) {
    const canLegacyPanel = isTextScript || (!isExecutable && (isPreviewable || file.renderType === "artifact"));
    return {
      primary: isExecutable
        ? isTextScript
          ? { kind: "open_code_panel", disabled: false }
          : { kind: "save_copy", disabled: false }
        : canLegacyPanel
          ? { kind: "open_panel", disabled: false }
          : { kind: "save_copy", disabled: false },
      secondary: canLegacyPanel ? [{ kind: "save_copy", disabled: false }] : [],
      overflow: copyValue ? [{ kind: "copy_path", disabled: false }] : [],
      isMissing: false,
      isExecutable,
      isTextScript,
      isTemp,
      isLegacy: true,
      isPreviewable: canLegacyPanel,
      isImage,
      canClickThumbnail: isImage && !isExecutable,
      copyValue,
    };
  }

  // Executable payload: never launch via OS; primary is Reveal.
  if (isExecutable) {
    return {
      primary: { kind: "reveal", disabled: false },
      secondary: isTextScript ? [{ kind: "open_code_panel", disabled: false }] : [],
      overflow: [
        ...(isTemp ? [{ kind: "save_to" as const, disabled: false }] : [{ kind: "save_copy" as const, disabled: false }]),
        { kind: "copy_path", disabled: false },
      ],
      isMissing: false,
      isExecutable: true,
      isTextScript,
      isTemp,
      isLegacy: false,
      isPreviewable: isTextScript,
      isImage: false,
      canClickThumbnail: false,
      copyValue,
    };
  }

  // Temporary file: highlight explicit Save to… and Reveal beside Open.
  if (isTemp) {
    return {
      primary: isPreviewable
        ? { kind: "open_panel", disabled: false }
        : { kind: "open_system", disabled: false },
      secondary: [
        { kind: "save_to", disabled: false },
        { kind: "reveal", disabled: false },
      ],
      overflow: [
        ...(isPreviewable ? [{ kind: "open_system" as const, disabled: false }] : []),
        { kind: "copy_path", disabled: false },
      ],
      isMissing: false,
      isExecutable: false,
      isTextScript: false,
      isTemp: true,
      isLegacy: false,
      isPreviewable,
      isImage,
      canClickThumbnail: isImage,
      copyValue,
    };
  }

  // Desktop previewable file (workspace or external).
  if (isPreviewable) {
    return {
      primary: { kind: "open_panel", disabled: false },
      secondary: isImage
        ? [
            { kind: "reveal", disabled: false },
            { kind: "open_system", disabled: false },
            { kind: "copy_path", disabled: false },
          ]
        : [{ kind: "reveal", disabled: false }],
      overflow: isImage
        ? [{ kind: "save_copy", disabled: false }]
        : [
            { kind: "open_system", disabled: false },
            { kind: "copy_path", disabled: false },
            { kind: "save_copy", disabled: false },
          ],
      isMissing: false,
      isExecutable: false,
      isTextScript: false,
      isTemp: false,
      isLegacy: false,
      isPreviewable: true,
      isImage,
      canClickThumbnail: isImage,
      copyValue,
    };
  }

  // Desktop office, archive, or binary file: open in system app.
  return {
    primary: { kind: "open_system", disabled: false },
    secondary: [{ kind: "reveal", disabled: false }],
    overflow: [
      { kind: "copy_path", disabled: false },
      { kind: "save_copy", disabled: false },
    ],
    isMissing: false,
    isExecutable: false,
    isTextScript: false,
    isTemp: false,
    isLegacy: false,
    isPreviewable: false,
    isImage: false,
    canClickThumbnail: false,
    copyValue,
  };
}
