/**
 * Project file tree pane inside the Files column.
 *
 * Lazy-loads directory children on expand, shows Git and session change
 * indicators, supports live search across the project, a "Changed" filter, and
 * full file operations (new file/folder, rename, confirmed delete, copy path,
 * reveal in Explorer, attach to chat).
 */

import {
  ArrowClockwise,
  CaretDown,
  CaretRight,
  Copy,
  DotsThree,
  FilePlus,
  Folder,
  FolderOpen,
  FolderPlus,
  GitBranch,
  GitDiff,
  MagnifyingGlass,
  MinusSquare,
  Paperclip,
  PencilSimple,
  Trash,
  X,
} from "@phosphor-icons/react";
import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { createPortal } from "react-dom";

import {
  workspaceFiles,
  type DirEntry,
  type GitStatusKind,
  type GitStatusReport,
} from "../../core/client";
import { t, type Key } from "../../i18n";
import { baseName } from "../format";
import { FileTypeIcon } from "./fileIcons";
import {
  ancestorDirs,
  buildStatusMaps,
  gitStatusLetter,
  parentDir,
  type TreeStatus,
} from "./filesState";

type CreateDraft = {
  kind: "file" | "dir";
  parentDir: string;
  value: string;
};

type RenameDraft = {
  path: string;
  isDir: boolean;
  value: string;
};

type MenuTarget = {
  path: string;
  name: string;
  isDir: boolean;
  x: number;
  y: number;
};

const GIT_STATUS_KEY: Record<GitStatusKind, Key> = {
  modified: "files.git_modified",
  added: "files.git_added",
  deleted: "files.git_deleted",
  renamed: "files.git_renamed",
  untracked: "files.git_untracked",
  conflicted: "files.git_conflicted",
};

export function FileTree({
  project,
  projectName,
  session,
  activePath,
  revealTarget,
  gitStatus,
  sessionFiles,
  refreshKey,
  onOpenFile,
  onAttachFile,
  onRefreshAll,
  onRenamed,
  onDeleted,
}: {
  project: string;
  projectName: string;
  session: string | null;
  activePath: string | null;
  revealTarget: { path: string; isDir: boolean; seq: number } | null;
  gitStatus: GitStatusReport | null;
  sessionFiles: string[];
  refreshKey: number;
  onOpenFile: (path: string, options?: { mode?: "code" | "diff" }) => void;
  onAttachFile?: (path: string) => void;
  onRefreshAll: () => void;
  onRenamed: (from: string, to: string) => void;
  onDeleted: (path: string) => void;
}) {
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [cache, setCache] = useState<Map<string, DirEntry[]>>(() => new Map());
  const [loadingDirs, setLoadingDirs] = useState<Set<string>>(() => new Set());
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [selectedIsDir, setSelectedIsDir] = useState(false);

  const [filter, setFilter] = useState("");
  const [searchHits, setSearchHits] = useState<string[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [changedOnly, setChangedOnly] = useState(false);

  const [createDraft, setCreateDraft] = useState<CreateDraft | null>(null);
  const [renameDraft, setRenameDraft] = useState<RenameDraft | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<{ path: string; name: string; isDir: boolean } | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [menu, setMenu] = useState<MenuTarget | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const statusMaps = useMemo(
    () => buildStatusMaps(gitStatus?.entries ?? [], sessionFiles),
    [gitStatus, sessionFiles],
  );

  const loadDir = useCallback(
    async (dir: string) => {
      setLoadingDirs((prev) => {
        const next = new Set(prev);
        next.add(dir);
        return next;
      });
      try {
        const entries = await workspaceFiles.listDir(project, dir, session);
        setCache((prev) => {
          const next = new Map(prev);
          next.set(dir, entries);
          return next;
        });
      } catch (err) {
        setActionError(err instanceof Error ? err.message : String(err));
      } finally {
        setLoadingDirs((prev) => {
          if (!prev.has(dir)) return prev;
          const next = new Set(prev);
          next.delete(dir);
          return next;
        });
      }
    },
    [project, session],
  );

  // Reset tree cache when project changes.
  useEffect(() => {
    setExpanded(new Set());
    setCache(new Map());
    setSelectedPath(null);
    setFilter("");
    setSearchHits(null);
    setCreateDraft(null);
    setRenameDraft(null);
    setDeleteTarget(null);
    setActionError(null);
  }, [project]);

  // Load root and any currently expanded directories when project or refreshKey changes.
  const expandedRef = useRef(expanded);
  expandedRef.current = expanded;
  useEffect(() => {
    const dirs = ["", ...expandedRef.current];
    for (const dir of dirs) {
      void loadDir(dir);
    }
  }, [project, session, refreshKey, loadDir]);

  // Expand ancestors and select target when a breadcrumb or chat file is revealed.
  useEffect(() => {
    if (!revealTarget) return;
    const dirs = revealTarget.isDir
      ? [...ancestorDirs(revealTarget.path), revealTarget.path]
      : ancestorDirs(revealTarget.path);
    setChangedOnly(false);
    setFilter("");
    setSelectedPath(revealTarget.path);
    setSelectedIsDir(revealTarget.isDir);
    if (dirs.length > 0) {
      setExpanded((prev) => {
        const next = new Set(prev);
        for (const dir of dirs) next.add(dir);
        return next;
      });
      for (const dir of dirs) {
        void loadDir(dir);
      }
    }
  }, [revealTarget, loadDir]);

  // Live project-wide file search when filter text is entered.
  useEffect(() => {
    const trimmed = filter.trim();
    if (!trimmed) {
      setSearchHits(null);
      setSearching(false);
      return;
    }
    let alive = true;
    setSearching(true);
    const timer = window.setTimeout(() => {
      void workspaceFiles
        .search(project, trimmed, 120, session)
        .then((hits) => {
          if (!alive) return;
          setSearchHits(hits);
          setSearching(false);
        })
        .catch(() => {
          if (!alive) return;
          setSearchHits([]);
          setSearching(false);
        });
    }, 120);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [project, session, filter]);

  // Close context menu on outside click or Escape.
  useEffect(() => {
    if (!menu) return;
    const onDown = (event: PointerEvent) => {
      if (menuRef.current && !menuRef.current.contains(event.target as Node)) {
        setMenu(null);
      }
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMenu(null);
    };
    document.addEventListener("pointerdown", onDown, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [menu]);

  const toggleDir = (dirPath: string) => {
    setSelectedPath(dirPath);
    setSelectedIsDir(true);
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(dirPath)) {
        next.delete(dirPath);
      } else {
        next.add(dirPath);
        if (!cache.has(dirPath)) void loadDir(dirPath);
      }
      return next;
    });
  };

  const startCreate = (kind: "file" | "dir", explicitParent?: string) => {
    const base =
      explicitParent !== undefined
        ? explicitParent
        : selectedPath === null
          ? ""
          : selectedIsDir
            ? selectedPath
            : parentDir(selectedPath);
    setActionError(null);
    setDeleteTarget(null);
    setRenameDraft(null);
    setChangedOnly(false);
    setFilter("");
    if (base) {
      setExpanded((prev) => {
        const next = new Set(prev);
        for (const anc of ancestorDirs(base)) next.add(anc);
        next.add(base);
        return next;
      });
      void loadDir(base);
    }
    setCreateDraft({ kind, parentDir: base, value: "" });
  };

  const commitCreate = async () => {
    if (!createDraft) return;
    const name = createDraft.value.trim().replace(/^\/+|\/+$/g, "");
    if (!name) {
      setCreateDraft(null);
      return;
    }
    const targetPath = createDraft.parentDir ? `${createDraft.parentDir}/${name}` : name;
    setActionError(null);
    try {
      const created =
        createDraft.kind === "file"
          ? await workspaceFiles.createFile(project, targetPath, session)
          : await workspaceFiles.createDir(project, targetPath, session);
      setCreateDraft(null);
      await loadDir(createDraft.parentDir);
      const createdParent = parentDir(created);
      if (createdParent !== createDraft.parentDir) {
        await loadDir(createdParent);
      }
      if (createDraft.kind === "file") {
        onOpenFile(created);
      } else {
        setExpanded((prev) => new Set(prev).add(created));
        await loadDir(created);
      }
      onRefreshAll();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const commitRename = async () => {
    if (!renameDraft) return;
    const nextName = renameDraft.value.trim();
    const oldName = baseName(renameDraft.path);
    if (!nextName || nextName === oldName) {
      setRenameDraft(null);
      return;
    }
    const dir = parentDir(renameDraft.path);
    const nextPath = dir ? `${dir}/${nextName}` : nextName;
    setActionError(null);
    try {
      const renamed = await workspaceFiles.rename(project, renameDraft.path, nextPath, session);
      const from = renameDraft.path;
      setRenameDraft(null);
      setSelectedPath(renamed);
      await loadDir(dir);
      onRenamed(from, renamed);
      onRefreshAll();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget) return;
    const { path } = deleteTarget;
    setActionError(null);
    try {
      await workspaceFiles.remove(project, path, session);
      setDeleteTarget(null);
      if (selectedPath === path) setSelectedPath(null);
      await loadDir(parentDir(path));
      onDeleted(path);
      onRefreshAll();
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err));
    }
  };

  const openContextMenu = (
    event: MouseEvent,
    target: { path: string; name: string; isDir: boolean },
  ) => {
    event.preventDefault();
    event.stopPropagation();
    const menuWidth = 210;
    const menuHeight = 290;
    const x = Math.min(event.clientX, window.innerWidth - menuWidth - 8);
    const y = Math.min(event.clientY, window.innerHeight - menuHeight - 8);
    setMenu({ ...target, x: Math.max(8, x), y: Math.max(8, y) });
  };

  const copyRelative = (relPath: string) => {
    void navigator.clipboard.writeText(relPath).catch(() => undefined);
  };

  const copyFull = (relPath: string) => {
    void workspaceFiles
      .fullPath(project, relPath, session)
      .then((full) => navigator.clipboard.writeText(full))
      .catch(() => undefined);
  };

  const renderStatusBadge = (status: TreeStatus | undefined, isDir: boolean) => {
    if (!status) return null;
    if (isDir) {
      return (
        <span className="files-tree-badges">
          {status.session && (
            <span
              className="files-dot files-dot-session"
              title={t("files.session_changed")}
              aria-label={t("files.session_changed")}
            />
          )}
          {status.git && (
            <span
              className={`files-dot files-dot-${status.git}`}
              title={t(GIT_STATUS_KEY[status.git])}
              aria-label={t(GIT_STATUS_KEY[status.git])}
            />
          )}
        </span>
      );
    }
    return (
      <span className="files-tree-badges">
        {status.session && (
          <span
            className="files-badge-session"
            title={t("files.session_changed")}
            aria-label={t("files.session_changed")}
          >
            ●
          </span>
        )}
        {status.git && (
          <span
            className={`files-badge-git files-git-${status.git}`}
            title={t(GIT_STATUS_KEY[status.git])}
            aria-label={t(GIT_STATUS_KEY[status.git])}
          >
            {gitStatusLetter(status.git)}
          </span>
        )}
      </span>
    );
  };

  const renderCreateRow = (depth: number) => {
    if (!createDraft) return null;
    return (
      <div
        className="files-tree-inline"
        style={{ paddingLeft: `${10 + depth * 14}px` }}
      >
        <span className="files-tree-glyph">
          {createDraft.kind === "dir" ? <Folder size={14} /> : <FilePlus size={14} />}
        </span>
        <input
          type="text"
          className="files-tree-input"
          autoFocus
          value={createDraft.value}
          placeholder={
            createDraft.kind === "dir"
              ? t("files.new_folder_placeholder")
              : t("files.new_file_placeholder")
          }
          aria-label={
            createDraft.kind === "dir" ? t("files.new_folder") : t("files.new_file")
          }
          onChange={(event) => setCreateDraft({ ...createDraft, value: event.target.value })}
          onBlur={() => void commitCreate()}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              void commitCreate();
            } else if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              setCreateDraft(null);
            }
          }}
        />
      </div>
    );
  };

  const renderEntries = (dirPath: string, depth: number) => {
    const entries = cache.get(dirPath);
    const loading = loadingDirs.has(dirPath);
    const showCreateHere = createDraft !== null && createDraft.parentDir === dirPath;

    if (!entries && loading) {
      return (
        <div className="files-tree-hint" style={{ paddingLeft: `${26 + depth * 14}px` }}>
          {t("files.loading")}
        </div>
      );
    }

    return (
      <>
        {showCreateHere && renderCreateRow(depth)}
        {entries && entries.length === 0 && !showCreateHere && (
          <div className="files-tree-hint" style={{ paddingLeft: `${26 + depth * 14}px` }}>
            {t("files.empty_folder")}
          </div>
        )}
        {entries?.map((entry) => {
          const isOpen = entry.isDir && expanded.has(entry.path);
          const isActive = !entry.isDir && activePath === entry.path;
          const isSelected = selectedPath === entry.path;
          const status = entry.isDir
            ? statusMaps.dirs.get(entry.path)
            : statusMaps.files.get(entry.path);
          const isRenaming = renameDraft?.path === entry.path;

          return (
            <div key={entry.path}>
              {isRenaming ? (
                <div
                  className="files-tree-inline"
                  style={{ paddingLeft: `${10 + depth * 14}px` }}
                >
                  <span className="files-tree-glyph">
                    {entry.isDir ? <Folder size={14} /> : <FileTypeIcon path={entry.path} size={14} />}
                  </span>
                  <input
                    type="text"
                    className="files-tree-input"
                    autoFocus
                    value={renameDraft.value}
                    aria-label={t("files.rename")}
                    onFocus={(event) => {
                      const dot = renameDraft.isDir ? -1 : event.target.value.lastIndexOf(".");
                      event.target.setSelectionRange(0, dot > 0 ? dot : event.target.value.length);
                    }}
                    onChange={(event) =>
                      setRenameDraft({ ...renameDraft, value: event.target.value })
                    }
                    onBlur={() => void commitRename()}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        void commitRename();
                      } else if (event.key === "Escape") {
                        event.preventDefault();
                        event.stopPropagation();
                        setRenameDraft(null);
                      }
                    }}
                  />
                </div>
              ) : (
                <div
                  className={[
                    "files-tree-row",
                    isActive && "files-tree-row-active",
                    isSelected && !isActive && "files-tree-row-selected",
                    entry.name.startsWith(".") && "files-tree-row-hidden",
                  ]
                    .filter(Boolean)
                    .join(" ")}
                  style={{ paddingLeft: `${8 + depth * 14}px` }}
                  onContextMenu={(event) =>
                    openContextMenu(event, {
                      path: entry.path,
                      name: entry.name,
                      isDir: entry.isDir,
                    })
                  }
                >
                  <button
                    type="button"
                    className="files-tree-btn"
                    title={entry.path}
                    onClick={() => {
                      if (entry.isDir) {
                        toggleDir(entry.path);
                      } else {
                        setSelectedPath(entry.path);
                        setSelectedIsDir(false);
                        onOpenFile(entry.path);
                      }
                    }}
                  >
                    <span className="files-tree-caret" aria-hidden="true">
                      {entry.isDir ? (
                        isOpen ? <CaretDown size={11} weight="bold" /> : <CaretRight size={11} weight="bold" />
                      ) : null}
                    </span>
                    <span className="files-tree-glyph">
                      {entry.isDir ? (
                        isOpen ? <FolderOpen size={14} /> : <Folder size={14} />
                      ) : (
                        <FileTypeIcon path={entry.path} size={14} />
                      )}
                    </span>
                    <span className="files-tree-name">{entry.name}</span>
                    {renderStatusBadge(status, entry.isDir)}
                  </button>
                  <button
                    type="button"
                    className="files-tree-more"
                    aria-label={t("files.more_actions")}
                    title={t("files.more_actions")}
                    onClick={(event) =>
                      openContextMenu(event, {
                        path: entry.path,
                        name: entry.name,
                        isDir: entry.isDir,
                      })
                    }
                  >
                    <DotsThree size={14} weight="bold" />
                  </button>
                </div>
              )}
              {isOpen && renderEntries(entry.path, depth + 1)}
            </div>
          );
        })}
      </>
    );
  };

  const renderFlatRow = (relPath: string, openDiffOnClick: boolean) => {
    const status = statusMaps.files.get(relPath);
    const dir = parentDir(relPath);
    const name = baseName(relPath);
    const isActive = activePath === relPath;
    return (
      <div
        key={relPath}
        className={isActive ? "files-tree-row files-tree-row-active" : "files-tree-row"}
        style={{ paddingLeft: "10px" }}
        onContextMenu={(event) =>
          openContextMenu(event, { path: relPath, name, isDir: false })
        }
      >
        <button
          type="button"
          className="files-tree-btn files-tree-btn-flat"
          title={relPath}
          onClick={() => {
            setSelectedPath(relPath);
            setSelectedIsDir(false);
            onOpenFile(relPath, openDiffOnClick ? { mode: "diff" } : undefined);
          }}
        >
          <span className="files-tree-glyph">
            <FileTypeIcon path={relPath} size={14} />
          </span>
          <span className="files-tree-flat-text">
            <span className="files-tree-name">{name}</span>
            {dir && <span className="files-tree-dir">{dir}</span>}
          </span>
          {renderStatusBadge(status, false)}
        </button>
        <button
          type="button"
          className="files-tree-more"
          aria-label={t("files.more_actions")}
          title={t("files.more_actions")}
          onClick={(event) =>
            openContextMenu(event, { path: relPath, name, isDir: false })
          }
        >
          <DotsThree size={14} weight="bold" />
        </button>
      </div>
    );
  };

  const changedCount = statusMaps.changedPaths.length;
  const menuStatus = menu && !menu.isDir ? statusMaps.files.get(menu.path) : undefined;

  return (
    <div className="files-tree">
      <div className="files-tree-head">
        <span className="files-tree-project" title={project}>
          {projectName}
        </span>
        <div className="files-tree-actions">
          <button
            type="button"
            className="top-icon files-icon-xs"
            aria-label={t("files.new_file")}
            title={t("files.new_file")}
            onClick={() => startCreate("file")}
          >
            <FilePlus size={14} />
          </button>
          <button
            type="button"
            className="top-icon files-icon-xs"
            aria-label={t("files.new_folder")}
            title={t("files.new_folder")}
            onClick={() => startCreate("dir")}
          >
            <FolderPlus size={14} />
          </button>
          <button
            type="button"
            className="top-icon files-icon-xs"
            aria-label={t("files.collapse_all")}
            title={t("files.collapse_all")}
            disabled={expanded.size === 0}
            onClick={() => setExpanded(new Set())}
          >
            <MinusSquare size={14} />
          </button>
          <button
            type="button"
            className="top-icon files-icon-xs"
            aria-label={t("files.refresh")}
            title={t("files.refresh")}
            onClick={onRefreshAll}
          >
            <ArrowClockwise size={14} />
          </button>
        </div>
      </div>

      <div className="files-tree-controls">
        <div className="files-tree-filter">
          <MagnifyingGlass size={13} className="files-tree-filter-icon" aria-hidden="true" />
          <input
            type="text"
            className="files-tree-filter-input"
            value={filter}
            placeholder={t("files.filter_placeholder")}
            aria-label={t("files.filter_placeholder")}
            onChange={(event) => setFilter(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape" && filter) {
                event.preventDefault();
                event.stopPropagation();
                setFilter("");
              }
            }}
          />
          {filter && (
            <button
              type="button"
              className="files-tree-filter-clear"
              aria-label={t("file.search_close")}
              onClick={() => setFilter("")}
            >
              <X size={12} />
            </button>
          )}
        </div>
        <button
          type="button"
          className={changedOnly ? "files-changed-toggle files-changed-toggle-on" : "files-changed-toggle"}
          aria-pressed={changedOnly}
          title={t("files.changed_only")}
          onClick={() => setChangedOnly((now) => !now)}
        >
          <GitDiff size={13} aria-hidden="true" />
          {changedCount > 0 && <span className="files-changed-count">{changedCount}</span>}
        </button>
      </div>

      {actionError && (
        <div className="files-tree-error" role="alert">
          <span>{actionError}</span>
          <button
            type="button"
            className="top-icon files-icon-xs"
            aria-label={t("common.close")}
            onClick={() => setActionError(null)}
          >
            <X size={12} />
          </button>
        </div>
      )}

      {deleteTarget && (
        <div className="files-delete-confirm" role="alertdialog" aria-label={t("files.delete_confirm_title", { name: deleteTarget.name })}>
          <div className="files-delete-text">
            {t("files.delete_confirm_title", { name: deleteTarget.name })}
          </div>
          <div className="files-delete-actions">
            <button
              type="button"
              className="btn btn-row"
              onClick={() => setDeleteTarget(null)}
            >
              {t("contract.cancel")}
            </button>
            <button
              type="button"
              className="btn btn-row files-btn-danger"
              onClick={() => void confirmDelete()}
            >
              {t("files.delete")}
            </button>
          </div>
        </div>
      )}

      <div className="files-tree-scroll" role="tree" aria-label={t("files.tree_label")}>
        {searchHits !== null ? (
          searching && searchHits.length === 0 ? (
            <div className="files-tree-empty">{t("files.loading")}</div>
          ) : searchHits.length === 0 ? (
            <div className="files-tree-empty">{t("files.no_matches")}</div>
          ) : (
            searchHits.map((hit) => renderFlatRow(hit, false))
          )
        ) : changedOnly ? (
          changedCount === 0 ? (
            <div className="files-tree-empty">{t("files.no_changes")}</div>
          ) : (
            statusMaps.changedPaths.map((p) => renderFlatRow(p, true))
          )
        ) : (
          renderEntries("", 0)
        )}
      </div>

      {gitStatus?.isGitRepo && gitStatus.branch && (
        <div className="files-tree-foot">
          <GitBranch size={12} aria-hidden="true" />
          <span className="files-tree-branch">{gitStatus.branch}</span>
          {changedCount > 0 && (
            <span className="files-tree-foot-count">
              {changedCount}
            </span>
          )}
        </div>
      )}

      {menu &&
        createPortal(
          <div
            ref={menuRef}
            className="files-context-menu"
            role="menu"
            style={{ position: "fixed", left: menu.x, top: menu.y, zIndex: 120 }}
          >
            {!menu.isDir && (
              <button
                type="button"
                role="menuitem"
                className="files-menu-item"
                onClick={() => {
                  onOpenFile(menu.path);
                  setMenu(null);
                }}
              >
                <FileTypeIcon path={menu.path} size={14} />
                <span>{t("files.open")}</span>
              </button>
            )}
            {!menu.isDir && (menuStatus?.git || menuStatus?.session) && (
              <button
                type="button"
                role="menuitem"
                className="files-menu-item"
                onClick={() => {
                  onOpenFile(menu.path, { mode: "diff" });
                  setMenu(null);
                }}
              >
                <GitDiff size={14} />
                <span>{t("files.open_diff")}</span>
              </button>
            )}
            {!menu.isDir && onAttachFile && (
              <button
                type="button"
                role="menuitem"
                className="files-menu-item"
                onClick={() => {
                  onAttachFile(menu.path);
                  setMenu(null);
                }}
              >
                <Paperclip size={14} />
                <span>{t("files.attach_to_chat")}</span>
              </button>
            )}
            {menu.isDir && (
              <>
                <button
                  type="button"
                  role="menuitem"
                  className="files-menu-item"
                  onClick={() => {
                    startCreate("file", menu.path);
                    setMenu(null);
                  }}
                >
                  <FilePlus size={14} />
                  <span>{t("files.new_file")}</span>
                </button>
                <button
                  type="button"
                  role="menuitem"
                  className="files-menu-item"
                  onClick={() => {
                    startCreate("dir", menu.path);
                    setMenu(null);
                  }}
                >
                  <FolderPlus size={14} />
                  <span>{t("files.new_folder")}</span>
                </button>
              </>
            )}
            <div className="files-menu-sep" />
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                copyRelative(menu.path);
                setMenu(null);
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
                copyFull(menu.path);
                setMenu(null);
              }}
            >
              <Copy size={14} />
              <span>{t("files.copy_full_path")}</span>
            </button>
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                void workspaceFiles.revealInExplorer(project, menu.path, session).catch(() => undefined);
                setMenu(null);
              }}
            >
              <FolderOpen size={14} />
              <span>{t("files.reveal_in_explorer")}</span>
            </button>
            <div className="files-menu-sep" />
            <button
              type="button"
              role="menuitem"
              className="files-menu-item"
              onClick={() => {
                setDeleteTarget(null);
                setCreateDraft(null);
                setRenameDraft({ path: menu.path, isDir: menu.isDir, value: menu.name });
                setMenu(null);
              }}
            >
              <PencilSimple size={14} />
              <span>{t("files.rename")}</span>
            </button>
            <button
              type="button"
              role="menuitem"
              className="files-menu-item files-menu-item-danger"
              onClick={() => {
                setCreateDraft(null);
                setRenameDraft(null);
                setDeleteTarget({ path: menu.path, name: menu.name, isDir: menu.isDir });
                setMenu(null);
              }}
            >
              <Trash size={14} />
              <span>{t("files.delete")}</span>
            </button>
          </div>,
          document.body,
        )}
    </div>
  );
}
