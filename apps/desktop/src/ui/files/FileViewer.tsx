/**
 * File preview & diff pane inside the Workspace Files column.
 *
 * Displays clickable path breadcrumbs, mode toggles (Code / Diff / Render),
 * Git (HEAD) and Session diffs (with per-hunk revert for session edits),
 * in-file search (`Ctrl+F`), soft line wrap, and universal previews for images,
 * Markdown, HTML, SVG, tables, JSON, Notebooks, PDF, media, Office, and archives.
 */

import {
  ArrowClockwise,
  CaretDown,
  CaretRight,
  CaretUp,
  Check,
  Code,
  Copy,
  DotsThreeVertical,
  DownloadSimple,
  Eye,
  FolderOpen,
  GitDiff,
  MagnifyingGlass,
  Paperclip,
  TextAlignLeft,
  TreeStructure,
  X,
} from "@phosphor-icons/react";
import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";

import {
  saveWorkspaceFile,
  workspaceFileInfo,
  workspaceFiles,
  workspaceFileUrl,
  type DiffLine,
  type FileView,
  type GitFileDiff,
  type WorkspaceFilePreview,
  type WorkspaceTextFile,
} from "../../core/client";
import { inTauri } from "../../core/demo";
import type { Feed } from "../../core/feed";
import { t } from "../../i18n";
import { Diff } from "../Diff";
import { bytes } from "../format";
import { FileDiffView } from "../panel/FileDiffView";
import {
  classifyFile,
  defaultTextView,
  isBinaryPreviewCategory,
  supportsRenderView,
} from "../panel/fileKind";
import { RenderedFileView } from "../panel/FilePanel";
import { BinaryBody } from "../panel/previews/BinaryFilePreview";
import { useCopy } from "../useCopy";
import { DeliveryRoot, PreviewRoot, PreviewSession } from "../viewer/context";
import { ImageStage } from "../viewer/ImageStage";
import { useImageStage } from "../viewer/useImageStage";
import { FileTypeIcon } from "./fileIcons";
import { pathBreadcrumbs } from "./filesState";
import type { FileOpenLocation, FileViewMode } from "./useFilesColumn";

export function FileViewer({
  project,
  projectName,
  session,
  path,
  feed,
  location,
  preferredMode,
  reloadKey,
  onRevealInTree,
  onAttachFile,
  onRevertHunk,
  onAfterMutate,
}: {
  project: string;
  projectName: string;
  session: string | null;
  path: string;
  feed: Feed | null;
  location: FileOpenLocation | null;
  preferredMode: { path: string; mode: FileViewMode; seq: number } | null;
  reloadKey: number;
  onRevealInTree: (path: string, isDir: boolean) => void;
  onAttachFile?: (path: string) => void;
  onRevertHunk?: (path: string, hunkIndex: number) => void;
  onAfterMutate: () => void;
}) {
  const category = classifyFile(path, feed);
  const isImage = category === "raster-image";
  const isBinaryCategory = isBinaryPreviewCategory(category);
  const canRender = supportsRenderView(category);

  const [localReload, setLocalReload] = useState(0);
  const effectiveReload = reloadKey + localReload + (feed?.writes ?? 0);

  const [textFile, setTextFile] = useState<WorkspaceTextFile | "error" | null>(null);
  const [textError, setTextError] = useState<string | null>(null);
  const [gitDiff, setGitDiff] = useState<GitFileDiff | null>(null);
  const [sessionView, setSessionView] = useState<FileView | null>(null);
  const [diffSource, setDiffSource] = useState<"git" | "session">("git");

  const [view, setView] = useState<FileViewMode>(() =>
    location ? "code" : defaultTextView(category),
  );
  const [wrap, setWrap] = useState(false);
  const [query, setQuery] = useState<string | null>(null);
  const [step, setStep] = useState(0);
  const [menuPos, setMenuPos] = useState<{ x: number; y: number } | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const { copied, copy } = useCopy();

  // Load text file contents (when not raster image or known binary category).
  useEffect(() => {
    if (isImage || isBinaryCategory) {
      setTextFile(null);
      setTextError(null);
      return;
    }
    let alive = true;
    setTextFile(null);
    setTextError(null);
    void workspaceFiles
      .readFile(project, path, session)
      .then((res) => {
        if (alive) setTextFile(res);
      })
      .catch((err: unknown) => {
        if (alive) {
          setTextFile("error");
          setTextError(err instanceof Error ? err.message : String(err));
        }
      });
    return () => {
      alive = false;
    };
  }, [project, session, path, effectiveReload, isImage, isBinaryCategory]);

  // Load Git diff and Session diff in parallel.
  useEffect(() => {
    let alive = true;
    void workspaceFiles
      .gitDiff(project, path, session)
      .then((res) => {
        if (alive) setGitDiff(res);
      })
      .catch(() => {
        if (alive) setGitDiff(null);
      });

    if (session) {
      void workspaceFiles
        .sessionDiff(session, path)
        .then((res) => {
          if (alive) setSessionView(res);
        })
        .catch(() => {
          if (alive) setSessionView(null);
        });
    } else {
      setSessionView(null);
    }

    return () => {
      alive = false;
    };
  }, [project, session, path, effectiveReload]);

  const hasGitDiff = gitDiff !== null && !gitDiff.isBinary && gitDiff.hunks.length > 0;
  const hasSessionDiff =
    sessionView !== null && sessionView.segments.some((s) => s.kind === "hunk");
  const hasDiff = hasGitDiff || hasSessionDiff;

  // Keep diffSource pointing at an available source.
  useEffect(() => {
    if (hasSessionDiff && !hasGitDiff) {
      setDiffSource("session");
    } else if (hasGitDiff && !hasSessionDiff) {
      setDiffSource("git");
    }
  }, [hasGitDiff, hasSessionDiff]);

  // Reset view mode when opening another file or jumping to a line / requested mode.
  useEffect(() => {
    if (preferredMode && preferredMode.path === path) {
      setView(preferredMode.mode);
      setQuery(null);
      return;
    }
    if (location) {
      setView("code");
      setQuery(null);
      return;
    }
    setView(defaultTextView(category));
    setQuery(null);
  }, [path, category, location, preferredMode]);

  // If the file is deleted on disk but has a diff, show the diff instead of an empty screen.
  const loadedText = textFile !== null && textFile !== "error" ? textFile : null;
  const isUnknownBinary = loadedText !== null && loadedText.isBinary && inTauri;
  const isDeleted = loadedText !== null && loadedText.deleted;

  const effectiveView: FileViewMode =
    isDeleted && hasDiff
      ? "diff"
      : view === "diff" && !hasDiff
        ? "code"
        : view === "render" && !canRender
          ? "code"
          : view;

  const lines: DiffLine[] = useMemo(() => {
    if (!loadedText || loadedText.isBinary || loadedText.deleted) return [];
    return loadedText.lines.map((line, index) => ({
      kind: "context" as const,
      oldLine: index + 1,
      newLine: index + 1,
      text: line,
      spans: [],
    }));
  }, [loadedText]);

  const fullText = useMemo(() => (loadedText ? loadedText.lines.join("\n") : ""), [loadedText]);

  const found = useMemo(() => {
    const needle = (query ?? "").toLowerCase();
    if (!needle) return [];
    const hits: number[] = [];
    for (let i = 0; i < lines.length; i += 1) {
      if (lines[i].text.toLowerCase().includes(needle)) hits.push(i);
    }
    return hits;
  }, [lines, query]);

  useEffect(() => setStep(0), [found]);
  const hitSet = useMemo(() => new Set(found), [found]);
  const moveHit = (delta: number) => {
    if (found.length === 0) return;
    setStep((now) => (now + delta + found.length) % found.length);
  };

  // Close more-actions menu on outside click.
  useEffect(() => {
    if (!menuPos) return;
    const onDown = (event: PointerEvent) => {
      if (menuRef.current && !menuRef.current.contains(event.target as Node)) {
        setMenuPos(null);
      }
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMenuPos(null);
    };
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [menuPos]);

  const crumbs = useMemo(() => pathBreadcrumbs(path), [path]);

  const handleReload = useCallback(() => {
    setLocalReload((n) => n + 1);
    onAfterMutate();
  }, [onAfterMutate]);

  const handleRevertHunk = useCallback(
    (hunkIndex: number) => {
      if (!onRevertHunk) return;
      onRevertHunk(path, hunkIndex);
      window.setTimeout(() => {
        setLocalReload((n) => n + 1);
        onAfterMutate();
      }, 150);
    },
    [onRevertHunk, path, onAfterMutate],
  );

  const openMoreMenu = (event: React.MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const menuWidth = 215;
    setMenuPos({
      x: Math.max(8, Math.min(rect.right - menuWidth, window.innerWidth - menuWidth - 8)),
      y: Math.min(rect.bottom + 4, window.innerHeight - 220),
    });
  };

  const copyRelative = () => void navigator.clipboard.writeText(path).catch(() => undefined);
  const copyFull = () =>
    void workspaceFiles
      .fullPath(project, path, session)
      .then((abs) => navigator.clipboard.writeText(abs))
      .catch(() => undefined);
  const revealExplorer = () =>
    void workspaceFiles.revealInExplorer(project, path, session).catch(() => undefined);

  const canSearch =
    !isImage &&
    !isBinaryCategory &&
    !isUnknownBinary &&
    loadedText !== null &&
    !isDeleted &&
    effectiveView === "code";

  const showBinary = isBinaryCategory || isUnknownBinary;

  const activeDiffSource: "git" | "session" =
    diffSource === "session" && hasSessionDiff
      ? "session"
      : hasGitDiff
        ? "git"
        : "session";

  const gitSegments = useMemo(
    () => (gitDiff ? gitDiff.hunks.map((hunk) => ({ kind: "hunk" as const, hunk })) : []),
    [gitDiff],
  );

  const sessionStats = useMemo(() => {
    if (!sessionView) return { added: 0, removed: 0 };
    let added = 0;
    let removed = 0;
    for (const seg of sessionView.segments) {
      if (seg.kind !== "hunk") continue;
      for (const l of seg.hunk.lines) {
        if (l.kind === "add") added += 1;
        if (l.kind === "del") removed += 1;
      }
    }
    return { added, removed };
  }, [sessionView]);

  return (
    <div
      className="files-viewer"
      onKeyDown={(event) => {
        if (
          canSearch &&
          (event.ctrlKey || event.metaKey) &&
          event.key.toLowerCase() === "f"
        ) {
          event.preventDefault();
          setQuery((now) => now ?? "");
        } else if (event.key === "Escape" && query !== null) {
          event.preventDefault();
          event.stopPropagation();
          setQuery(null);
        }
      }}
    >
      <div className="files-crumb-bar">
        <nav className="files-crumbs" aria-label={t("files.breadcrumbs")}>
          <button
            type="button"
            className="files-crumb"
            title={project}
            onClick={() => onRevealInTree("", true)}
          >
            {projectName}
          </button>
          {crumbs.map((seg) => (
            <span key={seg.path} className="files-crumb-item">
              <CaretRight size={11} className="files-crumb-sep" aria-hidden="true" />
              {seg.isFile ? (
                <button
                  type="button"
                  className="files-crumb files-crumb-file"
                  title={seg.path}
                  onClick={() => onRevealInTree(seg.path, false)}
                >
                  <FileTypeIcon path={seg.path} size={13} />
                  <span>{seg.name}</span>
                </button>
              ) : (
                <button
                  type="button"
                  className="files-crumb"
                  title={seg.path}
                  onClick={() => onRevealInTree(seg.path, true)}
                >
                  {seg.name}
                </button>
              )}
            </span>
          ))}
        </nav>

        <div className="files-viewer-tools">
          {!isImage && !showBinary && (hasDiff || canRender) && (
            <div className="files-mode-group" role="group">
              <button
                type="button"
                className="files-mode-btn"
                aria-pressed={effectiveView === "code"}
                title={t("file.view_code")}
                disabled={isDeleted}
                onClick={() => setView("code")}
              >
                <Code size={14} />
              </button>
              {hasDiff && (
                <button
                  type="button"
                  className="files-mode-btn"
                  aria-pressed={effectiveView === "diff"}
                  title={t("file.view_diff")}
                  onClick={() => {
                    setView("diff");
                    setQuery(null);
                  }}
                >
                  <GitDiff size={14} />
                </button>
              )}
              {canRender && (
                <button
                  type="button"
                  className="files-mode-btn"
                  aria-pressed={effectiveView === "render"}
                  title={t("file.view_render")}
                  disabled={isDeleted}
                  onClick={() => {
                    setView("render");
                    setQuery(null);
                  }}
                >
                  <Eye size={14} />
                </button>
              )}
            </div>
          )}

          {canSearch && (
            <button
              type="button"
              className="top-icon files-icon-sm"
              aria-label={t("file.search")}
              title={`${t("file.search")} (Ctrl+F)`}
              aria-pressed={query !== null}
              onClick={() => setQuery((now) => (now === null ? "" : null))}
            >
              <MagnifyingGlass size={14} />
            </button>
          )}

          {!isImage && !showBinary && effectiveView === "code" && !isDeleted && (
            <button
              type="button"
              className="top-icon files-icon-sm"
              aria-label={t("files.word_wrap")}
              title={t("files.word_wrap")}
              aria-pressed={wrap}
              onClick={() => setWrap((now) => !now)}
            >
              <TextAlignLeft size={14} />
            </button>
          )}

          <button
            type="button"
            className="top-icon files-icon-sm"
            aria-label={t("files.refresh")}
            title={t("files.refresh")}
            onClick={handleReload}
          >
            <ArrowClockwise size={14} />
          </button>

          {onAttachFile && !isDeleted && (
            <button
              type="button"
              className="top-icon files-icon-sm"
              aria-label={t("files.attach_to_chat")}
              title={t("files.attach_to_chat")}
              onClick={() => onAttachFile(path)}
            >
              <Paperclip size={14} />
            </button>
          )}

          <button
            type="button"
            className="top-icon files-icon-sm"
            aria-label={t("files.more_actions")}
            title={t("files.more_actions")}
            aria-expanded={menuPos !== null}
            onClick={openMoreMenu}
          >
            <DotsThreeVertical size={15} weight="bold" />
          </button>
        </div>
      </div>

      {query !== null && canSearch && (
        <div className="file-search">
          <input
            className="file-search-input"
            autoFocus
            value={query}
            placeholder={t("file.search_placeholder")}
            aria-label={t("file.search")}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") moveHit(event.shiftKey ? -1 : 1);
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
            onClick={() => moveHit(-1)}
          >
            <CaretUp size={14} />
          </button>
          <button
            type="button"
            className="top-icon"
            aria-label={t("file.search_next")}
            title={t("file.search_next")}
            disabled={found.length === 0}
            onClick={() => moveHit(1)}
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

      {!isImage && !showBinary && effectiveView === "diff" && hasDiff && (
        <div className="files-diff-bar">
          {hasGitDiff && hasSessionDiff ? (
            <div className="files-diff-switch" role="group">
              <button
                type="button"
                className="files-diff-pill"
                aria-pressed={activeDiffSource === "git"}
                onClick={() => setDiffSource("git")}
              >
                {t("files.diff_git")}
              </button>
              <button
                type="button"
                className="files-diff-pill"
                aria-pressed={activeDiffSource === "session"}
                onClick={() => setDiffSource("session")}
              >
                {t("files.diff_session")}
              </button>
            </div>
          ) : (
            <span className="files-diff-label">
              {activeDiffSource === "git" ? t("files.diff_git") : t("files.diff_session")}
            </span>
          )}
          <span className="files-diff-stats">
            {activeDiffSource === "git" && gitDiff ? (
              <>
                {gitDiff.added > 0 && <span className="delta-add">+{gitDiff.added}</span>}
                {gitDiff.removed > 0 && <span className="delta-del">−{gitDiff.removed}</span>}
              </>
            ) : (
              <>
                {sessionStats.added > 0 && <span className="delta-add">+{sessionStats.added}</span>}
                {sessionStats.removed > 0 && <span className="delta-del">−{sessionStats.removed}</span>}
              </>
            )}
          </span>
        </div>
      )}

      <div className="files-viewer-body panel-file">
        {isImage ? (
          <EmbeddedImageView path={path} reloadKey={effectiveReload} />
        ) : showBinary ? (
          <EmbeddedBinaryView path={path} reloadKey={effectiveReload} />
        ) : textFile === null ? (
          <div className="panel-empty">{t("file.loading")}</div>
        ) : textFile === "error" ? (
          <div className="panel-empty preview-empty-stack">
            <span>{t("file.unavailable")}</span>
            {textError && <span className="preview-error-detail">{textError}</span>}
          </div>
        ) : effectiveView === "diff" && hasDiff ? (
          activeDiffSource === "session" && sessionView ? (
            <FileDiffView
              path={path}
              segments={sessionView.segments}
              truncated={sessionView.truncated}
              onRevertHunk={onRevertHunk ? handleRevertHunk : undefined}
            />
          ) : (
            <FileDiffView
              path={path}
              segments={gitSegments}
              truncated={gitDiff?.truncated ?? false}
            />
          )
        ) : isDeleted ? (
          <div className="panel-empty">{t("file.unavailable")}</div>
        ) : effectiveView === "render" && canRender ? (
          <RenderedFileView
            category={category}
            path={path}
            text={fullText}
            truncated={loadedText?.truncated ?? false}
            onSwitchToCode={() => setView("code")}
          />
        ) : (
          <Diff
            body={{
              lines,
              truncated: loadedText?.truncated ?? false,
              hits: hitSet,
              current: found.length > 0 ? found[step] : null,
            }}
            wrap={wrap}
            location={location}
            path={path}
          />
        )}
      </div>

      {menuPos &&
        createPortal(
          <div
            ref={menuRef}
            className="files-context-menu"
            role="menu"
            style={{ position: "fixed", left: menuPos.x, top: menuPos.y, zIndex: 120 }}
          >
            {!isImage && !showBinary && loadedText && !isDeleted && (
              <button
                type="button"
                role="menuitem"
                className="files-menu-item"
                onClick={() => {
                  copy(fullText);
                  setMenuPos(null);
                }}
              >
                {copied ? <Check size={14} weight="bold" /> : <Copy size={14} />}
                <span>{t(copied ? "feed.copied" : "file.copy")}</span>
              </button>
            )}
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                copyRelative();
                setMenuPos(null);
              }}
            >
              <Copy size={14} />
              <span>{t("files.copy_rel_path")}</span>
            </button>
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                copyFull();
                setMenuPos(null);
              }}
            >
              <Copy size={14} />
              <span>{t("files.copy_full_path")}</span>
            </button>
            <div className="files-menu-sep" />
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                onRevealInTree(path, false);
                setMenuPos(null);
              }}
            >
              <TreeStructure size={14} />
              <span>{t("files.reveal_in_tree")}</span>
            </button>
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                revealExplorer();
                setMenuPos(null);
              }}
            >
              <FolderOpen size={14} />
              <span>{t("files.reveal_in_explorer")}</span>
            </button>
          </div>,
          document.body,
        )}
    </div>
  );
}

function EmbeddedImageView({ path, reloadKey }: { path: string; reloadKey: number }) {
  const root = useContext(PreviewRoot);
  const deliveryRoot = useContext(DeliveryRoot);
  const session = useContext(PreviewSession);
  const stageCtrl = useImageStage({ root, deliveryRoot, session, path, reloadKey });

  return (
    <div className="files-embedded-stage">
      <div className="files-embedded-meta">
        {stageCtrl.loaded && (
          <span className="file-image-dims">
            {stageCtrl.loaded.size.width}×{stageCtrl.loaded.size.height}
          </span>
        )}
        <button
          type="button"
          className="btn btn-row"
          disabled={stageCtrl.actionsDisabled}
          onClick={() => void stageCtrl.runAction("copy")}
        >
          <Copy size={13} />
          <span>{t("viewer.copy")}</span>
        </button>
        <button
          type="button"
          className="btn btn-row"
          disabled={stageCtrl.actionsDisabled}
          onClick={() => void stageCtrl.runAction("save")}
        >
          <DownloadSimple size={13} />
          <span>{t("viewer.save")}</span>
        </button>
      </div>
      <ImageStage path={path} stageCtrl={stageCtrl} />
    </div>
  );
}

function EmbeddedBinaryView({ path, reloadKey }: { path: string; reloadKey: number }) {
  const root = useContext(PreviewRoot);
  const session = useContext(PreviewSession);
  const [info, setInfo] = useState<WorkspaceFilePreview | "error" | null>(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (root === null) {
      setInfo("error");
      return;
    }
    let alive = true;
    setInfo(null);
    setErrorText(null);
    void workspaceFileInfo(root, path, session).then(
      (res) => {
        if (alive) setInfo(res);
      },
      (err: unknown) => {
        if (alive) {
          setInfo("error");
          setErrorText(err instanceof Error ? err.message : String(err));
        }
      },
    );
    return () => {
      alive = false;
    };
  }, [root, session, path, reloadKey]);

  const url = useMemo(
    () => (root === null ? null : workspaceFileUrl(root, path, session, reloadKey)),
    [root, path, session, reloadKey],
  );

  const onSave = async () => {
    if (root === null || saving) return;
    setSaving(true);
    try {
      await saveWorkspaceFile(root, path, t("sent.download"), session);
    } catch {
      // Cancelled or failed inside dialog.
    } finally {
      setSaving(false);
    }
  };

  if (info === null) return <div className="panel-empty">{t("file.loading")}</div>;
  if (info === "error" || !url) {
    return (
      <div className="panel-empty preview-empty-stack">
        <span>{t("file.unavailable")}</span>
        {errorText && <span className="preview-error-detail">{errorText}</span>}
      </div>
    );
  }

  return (
    <div className="files-embedded-stage">
      <div className="files-embedded-meta">
        <span className="file-image-dims">{bytes(info.size)}</span>
        <button
          type="button"
          className="btn btn-row"
          disabled={saving}
          onClick={() => void onSave()}
        >
          <DownloadSimple size={13} />
          <span>{t("sent.download")}</span>
        </button>
      </div>
      <BinaryBody info={info} path={path} url={url} onSave={() => void onSave()} saving={saving} />
    </div>
  );
}
