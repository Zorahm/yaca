/**
 * Dedicated Workspace Files side panel: collapsible project file tree, multi-tab
 * file strip, quick file opener (`+` / `Ctrl+P`), file previewer, and Git +
 * session diff viewer.
 */

import {
  ArrowsInSimple,
  ArrowsOutSimple,
  FolderOpen,
  GitDiff,
  MagnifyingGlass,
  Plus,
  X,
} from "@phosphor-icons/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { workspaceFiles, type GitStatusReport } from "../../core/client";
import type { Feed } from "../../core/feed";
import { t } from "../../i18n";
import { useBrowserCover } from "../browser/cover";
import { baseName } from "../format";
import { clamp, useStoredWidth, type Bounds } from "../resize";
import { Splitter } from "../Splitter";
import { FileTypeIcon } from "./fileIcons";
import { FileQuickOpen } from "./FileQuickOpen";
import { buildStatusMaps, gitStatusLetter } from "./filesState";
import { FileTree } from "./FileTree";
import { FileViewer } from "./FileViewer";
import type { FileOpenLocation, FileTab, FileViewMode } from "./useFilesColumn";

import "./files.css";

const TREE_BOUNDS = { min: 168, max: 420, initial: 236 } as const;

export function FilesColumn({
  project,
  projectName,
  session,
  feed,
  sessionFiles,
  tabs,
  activePath,
  location,
  preferredMode,
  reloadKey,
  full,
  onSetFull,
  width,
  bounds,
  initialWidth,
  reserveWindowControls = false,
  onResize,
  onClose,
  onOpenFile,
  onSelectTab,
  onCloseTab,
  onAttachFile,
  onRevertHunk,
  onRenamed,
  onDeleted,
}: {
  project: string;
  projectName: string;
  session: string | null;
  feed: Feed | null;
  sessionFiles: string[];
  tabs: FileTab[];
  activePath: string | null;
  location: FileOpenLocation | null;
  preferredMode: { path: string; mode: FileViewMode; seq: number } | null;
  reloadKey: number;
  full: boolean;
  onSetFull: (full: boolean) => void;
  width: number;
  bounds: Bounds | null;
  initialWidth: number;
  reserveWindowControls?: boolean;
  onResize: (width: number) => void;
  onClose: () => void;
  onOpenFile: (path: string, options?: { line?: number; mode?: FileViewMode }) => void;
  onSelectTab: (path: string) => void;
  onCloseTab: (path: string) => void;
  onAttachFile?: (path: string) => void;
  onRevertHunk?: (path: string, hunkIndex: number) => void;
  onRenamed: (from: string, to: string) => void;
  onDeleted: (path: string) => void;
}) {
  const [quickOpen, setQuickOpen] = useState(false);
  const [refreshKey, setRefreshKey] = useState(0);
  const [gitStatus, setGitStatus] = useState<GitStatusReport | null>(null);
  const [revealTarget, setRevealTarget] = useState<{
    path: string;
    isDir: boolean;
    seq: number;
  } | null>(null);
  const revealSeq = useRef(0);

  const [treeChosen, setTreeWidth] = useStoredWidth("yaca.width.filesTree");
  const treeWidth = clamp(treeChosen ?? TREE_BOUNDS.initial, TREE_BOUNDS);
  const tabStrip = useRef<HTMLDivElement>(null);

  // Fullscreen files view covers the native browser column underneath.
  useBrowserCover(full);

  const refreshAll = useCallback(() => {
    setRefreshKey((n) => n + 1);
  }, []);

  // Load Git status for tree badges and empty-state quick diff links.
  useEffect(() => {
    let alive = true;
    void workspaceFiles
      .gitStatus(project, session)
      .then((report) => {
        if (alive) setGitStatus(report);
      })
      .catch(() => {
        if (alive) setGitStatus(null);
      });
    return () => {
      alive = false;
    };
  }, [project, session, refreshKey, feed?.writes]);

  useEffect(() => {
    tabStrip.current
      ?.querySelector('[aria-selected="true"]')
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [activePath, tabs.length]);

  const statusMaps = useMemo(
    () => buildStatusMaps(gitStatus?.entries ?? [], sessionFiles),
    [gitStatus, sessionFiles],
  );

  const revealInTree = useCallback((path: string, isDir: boolean) => {
    revealSeq.current += 1;
    setRevealTarget({ path, isDir, seq: revealSeq.current });
  }, []);

  // Internal drag-resizer for the tree sidebar inside the Files column.
  const startTreeDrag = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const startX = event.clientX;
    const startW = treeWidth;
    const target = event.currentTarget;
    target.setPointerCapture(event.pointerId);
    const onMove = (moveEvent: PointerEvent) => {
      const next = clamp(startW + (moveEvent.clientX - startX), TREE_BOUNDS);
      setTreeWidth(next);
    };
    const onUp = () => {
      target.removeEventListener("pointermove", onMove);
      target.removeEventListener("pointerup", onUp);
      target.removeEventListener("pointercancel", onUp);
    };
    target.addEventListener("pointermove", onMove);
    target.addEventListener("pointerup", onUp);
    target.addEventListener("pointercancel", onUp);
  };

  const fullLabel = t(full ? "file.shrink" : "file.expand");

  return (
    <aside
      className={
        full
          ? "files-dock files-dock-full"
          : bounds === null
            ? "files-dock files-dock-over"
            : "files-dock"
      }
      style={full ? undefined : { width }}
      aria-label={t("files.toggle")}
      tabIndex={-1}
      onKeyDown={(event) => {
        if ((event.ctrlKey || event.metaKey) && !event.altKey) {
          const lower = event.key.toLowerCase();
          if (lower === "p") {
            event.preventDefault();
            setQuickOpen((now) => !now);
            return;
          }
          if (lower === "w" && activePath !== null) {
            event.preventDefault();
            onCloseTab(activePath);
            return;
          }
        }
        if (event.key === "Escape") {
          event.stopPropagation();
          if (quickOpen) {
            event.preventDefault();
            setQuickOpen(false);
            return;
          }
          if (!event.defaultPrevented) {
            onClose();
          }
        }
      }}
    >
      {!full && bounds !== null && (
        <Splitter
          edge="left"
          width={width}
          bounds={bounds}
          initial={initialWidth}
          label={t("files.resize")}
          onResize={onResize}
        />
      )}

      <div className="files-shell">
        <header
          className={reserveWindowControls ? "files-head win-pad" : "files-head"}
          data-tauri-drag-region={full || undefined}
        >
          <div
            className="files-tabs"
            role="tablist"
            aria-label={t("files.open_tabs")}
            ref={tabStrip}
            data-tauri-drag-region={full || undefined}
          >
            {tabs.map((tab) => {
              const selected = tab.path === activePath;
              const status = statusMaps.files.get(tab.path);
              return (
                <div
                  key={tab.path}
                  className={selected ? "files-tab files-tab-on" : "files-tab"}
                  onAuxClick={(event) => {
                    if (event.button === 1) {
                      event.preventDefault();
                      onCloseTab(tab.path);
                    }
                  }}
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={selected}
                    className="files-tab-btn"
                    title={tab.path}
                    onClick={() => onSelectTab(tab.path)}
                  >
                    <FileTypeIcon path={tab.path} size={14} />
                    <span className="files-tab-name">{baseName(tab.path)}</span>
                    {status?.git && (
                      <span
                        className={`files-tab-status files-git-${status.git}`}
                        aria-hidden="true"
                      >
                        {gitStatusLetter(status.git)}
                      </span>
                    )}
                    {!status?.git && status?.session && (
                      <span className="files-dot files-dot-session" aria-hidden="true" />
                    )}
                  </button>
                  <button
                    type="button"
                    className="files-tab-close"
                    aria-label={t("panel.close_tab")}
                    title={t("panel.close_tab")}
                    onClick={(event) => {
                      event.stopPropagation();
                      onCloseTab(tab.path);
                    }}
                  >
                    <X size={11} weight="bold" aria-hidden="true" />
                  </button>
                </div>
              );
            })}
            <button
              type="button"
              className="top-icon files-icon-sm files-tab-add"
              aria-label={t("files.quick_open")}
              title={`${t("files.quick_open")} (Ctrl+P)`}
              aria-expanded={quickOpen}
              onClick={() => setQuickOpen((now) => !now)}
            >
              <Plus size={14} />
            </button>
          </div>

          <div className="files-head-actions">
            <button
              type="button"
              className="top-icon files-icon-sm"
              aria-label={fullLabel}
              title={fullLabel}
              onClick={() => onSetFull(!full)}
            >
              {full ? <ArrowsInSimple size={15} /> : <ArrowsOutSimple size={15} />}
            </button>
            <button
              type="button"
              className="top-icon files-icon-sm"
              aria-label={t("common.close")}
              title={t("common.close")}
              onClick={onClose}
            >
              <X size={14} />
            </button>
          </div>
        </header>

        <div className="files-body">
          {quickOpen && (
            <FileQuickOpen
              project={project}
              session={session}
              onPick={(path) => onOpenFile(path)}
              onClose={() => setQuickOpen(false)}
            />
          )}

          <div className="files-split">
            <div className="files-tree-pane" style={{ width: treeWidth }}>
              <FileTree
                project={project}
                projectName={projectName}
                session={session}
                activePath={activePath}
                revealTarget={revealTarget}
                gitStatus={gitStatus}
                sessionFiles={sessionFiles}
                refreshKey={refreshKey + (feed?.writes ?? 0)}
                onOpenFile={(path, opts) => onOpenFile(path, opts)}
                onAttachFile={onAttachFile}
                onRefreshAll={refreshAll}
                onRenamed={onRenamed}
                onDeleted={onDeleted}
              />
            </div>
            <div
              className="files-tree-splitter"
              role="separator"
              aria-orientation="vertical"
              aria-label={t("files.resize_tree")}
              onPointerDown={startTreeDrag}
              onDoubleClick={() => setTreeWidth(TREE_BOUNDS.initial)}
            />

            <div className="files-stage">
              {activePath !== null ? (
                <FileViewer
                  project={project}
                  projectName={projectName}
                  session={session}
                  path={activePath}
                  feed={feed}
                  location={location}
                  preferredMode={preferredMode}
                  reloadKey={reloadKey + refreshKey}
                  onRevealInTree={revealInTree}
                  onAttachFile={onAttachFile}
                  onRevertHunk={onRevertHunk}
                  onAfterMutate={refreshAll}
                />
              ) : (
                <div className="files-empty">
                  <FolderOpen size={28} className="files-empty-icon" aria-hidden="true" />
                  <strong>{projectName}</strong>
                  <p>{t("files.empty_hint")}</p>
                  <div className="files-empty-actions">
                    <button
                      type="button"
                      className="btn btn-small"
                      onClick={() => setQuickOpen(true)}
                    >
                      <MagnifyingGlass size={14} />
                      <span>{t("files.quick_open")}</span>
                    </button>
                  </div>
                  {statusMaps.changedPaths.length > 0 && (
                    <section className="files-empty-changes">
                      <h3>
                        <GitDiff size={13} aria-hidden="true" />
                        <span>{t("files.changed_section", { n: statusMaps.changedPaths.length })}</span>
                      </h3>
                      <div className="files-empty-list">
                        {statusMaps.changedPaths.slice(0, 12).map((p) => {
                          const st = statusMaps.files.get(p);
                          return (
                            <button
                              key={p}
                              type="button"
                              className="files-empty-file"
                              title={p}
                              onClick={() => onOpenFile(p, { mode: "diff" })}
                            >
                              <FileTypeIcon path={p} size={14} />
                              <span className="files-empty-file-path">{p}</span>
                              {st?.git && (
                                <span className={`files-badge-git files-git-${st.git}`}>
                                  {gitStatusLetter(st.git)}
                                </span>
                              )}
                            </button>
                          );
                        })}
                      </div>
                    </section>
                  )}
                </div>
              )}
            </div>
          </div>
        </div>
      </div>
    </aside>
  );
}
