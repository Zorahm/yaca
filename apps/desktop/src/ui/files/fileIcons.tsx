/**
 * File-type icons for the workspace Files panel (tabs, breadcrumbs, tree rows).
 * Uses Phosphor regular weight to match the rest of Yaca's iconography.
 */

import {
  BracketsCurly,
  File,
  FileArchive,
  FileAudio,
  FileCode,
  FileImage,
  FilePdf,
  FileText,
  FileVideo,
  Globe,
  Table,
} from "@phosphor-icons/react";

import { classifyFile, fileExtension } from "../panel/fileKind";

const CODE_EXTENSIONS = new Set([
  "ts",
  "tsx",
  "js",
  "jsx",
  "mjs",
  "cjs",
  "rs",
  "py",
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
  "scala",
  "sh",
  "bash",
  "zsh",
  "ps1",
  "bat",
  "cmd",
  "css",
  "scss",
  "less",
  "sql",
  "toml",
  "yaml",
  "yml",
  "xml",
  "vue",
  "svelte",
  "astro",
  "lua",
  "zig",
  "dart",
  "r",
  "dockerfile",
  "makefile",
  "cmake",
  "gradle",
  "ini",
  "conf",
  "env",
  "nsh",
]);

export function FileTypeIcon({ path, size = 14 }: { path: string; size?: number }) {
  const category = classifyFile(path);
  switch (category) {
    case "raster-image":
    case "svg":
      return <FileImage size={size} aria-hidden="true" />;
    case "html":
      return <Globe size={size} aria-hidden="true" />;
    case "pdf":
      return <FilePdf size={size} aria-hidden="true" />;
    case "audio":
      return <FileAudio size={size} aria-hidden="true" />;
    case "video":
      return <FileVideo size={size} aria-hidden="true" />;
    case "archive":
      return <FileArchive size={size} aria-hidden="true" />;
    case "csv":
    case "tsv":
      return <Table size={size} aria-hidden="true" />;
    case "json":
    case "jsonl":
      return <BracketsCurly size={size} aria-hidden="true" />;
    case "markdown":
    case "office":
      return <FileText size={size} aria-hidden="true" />;
    case "notebook":
      return <FileCode size={size} aria-hidden="true" />;
    case "font":
      return <File size={size} aria-hidden="true" />;
    case "code": {
      const ext = fileExtension(path);
      if (CODE_EXTENSIONS.has(ext)) {
        return <FileCode size={size} aria-hidden="true" />;
      }
      return <FileText size={size} aria-hidden="true" />;
    }
  }
}
