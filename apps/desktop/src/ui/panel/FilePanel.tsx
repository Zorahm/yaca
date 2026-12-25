/**
 * File panel: universal previewer for workspace files at full height.
 *
 * Opened by clicking a file name in an action row, checkpoint, report, or
 * attachment. Supports:
 * - Raster images (PNG, JPEG, GIF, WebP, BMP, ICO, AVIF) via interactive `ImageFileView`
 * - Binary/rich formats (PDF, audio, video, fonts, Office DOCX/XLSX/PPTX, ZIP/JAR archives,
 *   plus honest metadata cards for unknown binaries) via `BinaryFilePreview`
 * - Text-backed viewable formats with Render + Code (+ Diff when modified in session):
 *   HTML, SVG, Markdown, CSV/TSV, JSON/JSONL, Jupyter Notebooks (`.ipynb`)
 * - All source code & text files with syntax highlighting, search (`Ctrl+F`), line jumps,
 *   and session diff / hunk revert.
 */

import {
  ArrowLeft,
  ArrowsInSimple,
  ArrowsOutSimple,
  CaretDown,
  CaretLeft,
  CaretRight,
  CaretUp,
  Check,
  Code,
  Copy,
  Eye,
  GitDiff,
  MagnifyingGlass,
  X,
} from "@phosphor-icons/react";
import { useEffect, useMemo, useRef, useState } from "react";

import type { DiffLine, FileView } from "../../core/client";
import { inTauri } from "../../core/demo";
import type { Feed } from "../../core/feed";
import { t } from "../../i18n";
import { Diff } from "../Diff";
import { plainPath } from "../format";
import { MarkdownDoc } from "../MarkdownDoc";
import { useCopy } from "../useCopy";
import { FileDiffView } from "./FileDiffView";
import {
  classifyFile,
  defaultTextView,
  isBinaryPreviewCategory,
  supportsRenderView,
  type FileCategory,
} from "./fileKind";
import { ImageFileView } from "./ImageFileView";
import { Panel } from "./Panel";
import { BinaryFilePreview } from "./previews/BinaryFilePreview";
import { HtmlPreview } from "./previews/HtmlPreview";
import { JsonPreview } from "./previews/JsonPreview";
import { NotebookPreview } from "./previews/NotebookPreview";
import { SvgPreview } from "./previews/SvgPreview";
import { TablePreview } from "./previews/TablePreview";

export function FilePanel({
  path,
  location,
  feed,
  onRead,
  onRevertHunk,
  touchedFiles,
  gallery,
  reloadKey,
  onSelectFile,
  onBackToAgents,
}: {
  path: string;
  location?: { line: number } | null;
  feed: Feed;
  /** Asks the core for the whole file. */
  onRead: (path: string) => void;
  onRevertHunk?: (path: string, hunkIndex: number) => void;
  touchedFiles?: string[];
  gallery?: string[];
  reloadKey?: number;
  onSelectFile?: (path: string) => void;
  onBackToAgents?: (() => void) | null;
}) {
  const category = classifyFile(path, feed);
  const isImage = category === "raster-image";
  const isBinaryPreview = isBinaryPreviewCategory(category);

  // The request goes out when the panel shows another text file and when the agent writes
  // again: `writes` grows with every write, and the view has to follow it. The callback is
  // read through a ref so a parent re-render does not loop with the core's answer.
  const readRef = useRef(onRead);
  useEffect(() => {
    readRef.current = onRead;
  });
  useEffect(() => {
    if (!isImage && !isBinaryPreview) readRef.current(path);
  }, [path, feed.writes, reloadKey, isImage, isBinaryPreview]);

  // `undefined`: the core has not answered for this file yet; `null`: missing, binary, or
  // outside the project.
  const viewed = feed.fileView;
  const shown = viewed !== null && viewed.path === path ? viewed.view : undefined;
  const lines = useMemo(() => (shown ? currentLines(shown) : []), [shown]);
  const deleted = shown !== undefined && shown !== null && shown.fact?.kind === "deleted";
  const gone = shown === null || deleted;
  const ready = shown !== undefined && shown !== null && !gone;

  const [full, setFull] = useState(false);
  const canRender = supportsRenderView(category);
  const hasDiff =
    shown !== undefined &&
    shown !== null &&
    shown.fact !== null &&
    shown.segments.some((s) => s.kind === "hunk");

  const [view, setView] = useState<"diff" | "code" | "render">(() =>
    location ? "code" : defaultTextView(category),
  );
  useEffect(() => {
    setView(location ? "code" : defaultTextView(category));
  }, [path, category, location]);

  const effectiveView =
    view === "diff" && !hasDiff
      ? "code"
      : view === "render" && !canRender
        ? "code"
        : view;
  const rendered = effectiveView === "render";
  const showingDiff = effectiveView === "diff";
  const viewModes: ("diff" | "code" | "render")[] = [
    ...(hasDiff ? (["diff"] as const) : []),
    "code",
    ...(canRender ? (["render"] as const) : []),
  ];
  const text = useMemo(() => lines.map((line) => line.text).join("\n"), [lines]);
  const { copied, copy } = useCopy();

  // `null`: search is closed. An open search with an empty string finds nothing.
  const [query, setQuery] = useState<string | null>(null);
  useEffect(() => {
    if (showingDiff) setQuery(null);
  }, [showingDiff]);
  useEffect(() => {
    if (location) {
      setView("code");
      setQuery(null);
    }
  }, [location]);
  const [step, setStep] = useState(0);
  const found = useMemo(() => find(lines, query ?? ""), [lines, query]);
  useEffect(() => setStep(0), [found]);
  const hits = useMemo(() => new Set(found), [found]);
  const move = (by: number) =>
    found.length > 0 && setStep((now) => (now + by + found.length) % found.length);

  const copyLabel = t(copied ? "feed.copied" : "file.copy");
  const fullLabel = t(full ? "file.shrink" : "file.expand");
  const fileIndex = touchedFiles ? touchedFiles.indexOf(path) : -1;
  const canNav = Boolean(touchedFiles && touchedFiles.length > 1 && onSelectFile);
  const canPrev = canNav && fileIndex > 0;
  const canNext =
    canNav &&
    touchedFiles !== undefined &&
    (fileIndex === -1 ? touchedFiles.length > 0 : fileIndex < touchedFiles.length - 1);

  if (isImage) {
    return (
      <ImageFileView
        path={path}
        reloadKey={(reloadKey ?? 0) + feed.writes}
        gallery={gallery}
        touchedFiles={touchedFiles}
        onSelectFile={onSelectFile}
        onBackToAgents={onBackToAgents}
      />
    );
  }

  // Known binary formats (PDF, audio, video, fonts, Office, ZIP) go straight to
  // BinaryFilePreview. Unknown extensions where `ReadFileView` returned `null` (not
  // deleted) also fall back to BinaryFilePreview in Tauri so binary files get an honest
  // metadata/preview view instead of a generic error.
  if (isBinaryPreview || (shown === null && !deleted && inTauri)) {
    return (
      <BinaryFilePreview
        path={path}
        reloadKey={(reloadKey ?? 0) + feed.writes}
        touchedFiles={touchedFiles}
        onSelectFile={onSelectFile}
        onBackToAgents={onBackToAgents}
      />
    );
  }

  return (
    <Panel
      full={full}
      // `Esc` closes the search first and the panel only after it.
      onEscape={(event) => {
        if (query === null) return;
        event.preventDefault();
        setQuery(null);
      }}
      onKeyDown={(event) => {
        if (
          ready &&
          !rendered &&
          !showingDiff &&
          (event.ctrlKey || event.metaKey) &&
          event.key.toLowerCase() === "f"
        ) {
          event.preventDefault();
          setQuery((now) => now ?? "");
        }
      }}
    >
      <div className="file-bar">
        {onBackToAgents && (
          <button
            type="button"
            className="btn btn-row file-back"
            aria-label={t("panel.back_to_agents")}
            title={t("panel.back_to_agents")}
            onClick={onBackToAgents}
          >
            <ArrowLeft size={13} />
            <span>{t("panel.back_to_agents")}</span>
          </button>
        )}
        <span className="file-path" title={plainPath(path)}>
          {plainPath(path)}
        </span>
        {canNav && touchedFiles && onSelectFile && (
          <div className="file-nav">
            <button
              type="button"
              className="top-icon"
              aria-label={t("panel.prev_file")}
              title={`${t("panel.prev_file")} (Alt+←)`}
              disabled={!canPrev}
              onClick={() => onSelectFile(touchedFiles[Math.max(0, fileIndex - 1)])}
            >
              <CaretLeft size={14} />
            </button>
            <button
              type="button"
              className="top-icon"
              aria-label={t("panel.next_file")}
              title={`${t("panel.next_file")} (Alt+→)`}
              disabled={!canNext}
              onClick={() => onSelectFile(touchedFiles[fileIndex === -1 ? 0 : fileIndex + 1])}
            >
              <CaretRight size={14} />
            </button>
          </div>
        )}
        {viewModes.length > 1 && (
          <div className="file-view" role="group">
            {viewModes.map((kind) => {
              const label = t(
                kind === "diff"
                  ? "file.view_diff"
                  : kind === "code"
                    ? "file.view_code"
                    : "file.view_render",
              );
              return (
                <button
                  key={kind}
                  type="button"
                  className="file-view-btn"
                  aria-pressed={effectiveView === kind}
                  title={label}
                  onClick={() => {
                    setView(kind);
                    if (kind !== "code") setQuery(null);
                  }}
                >
                  {kind === "diff" ? (
                    <GitDiff size={14} />
                  ) : kind === "code" ? (
                    <Code size={14} />
                  ) : (
                    <Eye size={14} />
                  )}
                  {label}
                </button>
              );
            })}
          </div>
        )}
        <button
          type="button"
          className="top-icon"
          aria-label={t("file.search")}
          title={t("file.search")}
          aria-pressed={query !== null}
          disabled={!ready || rendered || showingDiff}
          onClick={() => setQuery((now) => (now === null ? "" : null))}
        >
          <MagnifyingGlass size={15} />
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={copyLabel}
          title={copyLabel}
          disabled={!ready}
          onClick={() => copy(text)}
        >
          {copied ? <Check size={15} weight="bold" /> : <Copy size={15} />}
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={fullLabel}
          title={fullLabel}
          onClick={() => setFull(!full)}
        >
          {full ? <ArrowsInSimple size={15} /> : <ArrowsOutSimple size={15} />}
        </button>
      </div>

      {query !== null && !rendered && !showingDiff && (
        <div className="file-search">
          <input
            className="file-search-input"
            autoFocus
            value={query}
            placeholder={t("file.search_placeholder")}
            aria-label={t("file.search")}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") move(event.shiftKey ? -1 : 1);
            }}
          />
          <span className="file-search-count">
            {query === ""
              ? ""
              : found.length === 0
                ? t("file.search_none")
                : t("file.search_count", { at: step + 1, of: found.length })}
          </span>
          <button
            type="button"
            className="top-icon"
            aria-label={t("file.search_prev")}
            title={t("file.search_prev")}
            disabled={found.length === 0}
            onClick={() => move(-1)}
          >
            <CaretUp size={14} />
          </button>
          <button
            type="button"
            className="top-icon"
            aria-label={t("file.search_next")}
            title={t("file.search_next")}
            disabled={found.length === 0}
            onClick={() => move(1)}
          >
            <CaretDown size={14} />
          </button>
          <button
            type="button"
            className="top-icon"
            aria-label={t("file.search_close")}
            title={t("file.search_close")}
            onClick={() => setQuery(null)}
          >
            <X size={14} />
          </button>
        </div>
      )}

      <div className="panel-file">
        {shown === undefined && <div className="panel-empty">{t("file.loading")}</div>}
        {gone && <div className="panel-empty">{t("file.unavailable")}</div>}
        {ready && rendered && (
          <RenderedFileView
            category={category}
            path={path}
            text={text}
            truncated={shown.truncated}
            onSwitchToCode={() => setView("code")}
          />
        )}
        {ready && showingDiff && shown.fact && (
          <FileDiffView
            path={path}
            segments={shown.segments}
            truncated={shown.truncated}
            onRevertHunk={onRevertHunk ? (index) => onRevertHunk(path, index) : undefined}
          />
        )}
        {ready && !rendered && !showingDiff && (
          <Diff
            body={{
              lines,
              truncated: shown.truncated,
              hits,
              current: found.length > 0 ? found[step] : null,
            }}
            location={location}
            path={path}
          />
        )}
      </div>
    </Panel>
  );
}

export function RenderedFileView({
  category,
  path,
  text,
  truncated,
  onSwitchToCode,
}: {
  category: FileCategory;
  path: string;
  text: string;
  truncated: boolean;
  onSwitchToCode: () => void;
}) {
  switch (category) {
    case "html":
      return <HtmlPreview text={text} title={plainPath(path)} truncated={truncated} />;
    case "svg":
      return (
        <SvgPreview
          path={path}
          text={text}
          truncated={truncated}
          onSwitchToCode={onSwitchToCode}
        />
      );
    case "csv":
    case "tsv":
      return (
        <TablePreview
          text={text}
          delimiter={category === "tsv" ? "\t" : ","}
          truncated={truncated}
          onSwitchToCode={onSwitchToCode}
        />
      );
    case "json":
    case "jsonl":
      return (
        <JsonPreview
          text={text}
          linesMode={category === "jsonl"}
          truncated={truncated}
          onSwitchToCode={onSwitchToCode}
        />
      );
    case "notebook":
      return (
        <NotebookPreview
          text={text}
          truncated={truncated}
          onSwitchToCode={onSwitchToCode}
        />
      );
    case "markdown":
    default:
      return (
        <div className="md-scroll">
          <MarkdownDoc text={text} />
          {truncated && <div className="md-note">{t("file.truncated")}</div>}
        </div>
      );
  }
}

/**
 * The file as it is now: every line of the new side, none of them marked.
 * Word-level spans go too — they point at what changed, and nothing is shown
 * as changed here.
 */
function currentLines(view: FileView): DiffLine[] {
  return view.segments
    .flatMap((segment) => (segment.kind === "hunk" ? segment.hunk.lines : segment.lines))
    .filter((line) => line.kind !== "del")
    .map((line) => ({ ...line, kind: "context" as const, spans: [] }));
}

/** Indexes of the lines that hold the query, case ignored. */
function find(lines: DiffLine[], query: string): number[] {
  const needle = query.toLowerCase();
  if (needle === "") return [];
  const out: number[] = [];
  for (const [at, line] of lines.entries()) {
    if (line.text.toLowerCase().includes(needle)) out.push(at);
  }
  return out;
}
