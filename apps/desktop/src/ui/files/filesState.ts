/**
 * Pure state helpers for the workspace Files panel: path normalization, tab
 * management, folder status rollups, and breadcrumb segments.
 */

import type { GitFileStatus, GitStatusKind } from "../../core/client";

export type FileTab = {
  path: string;
};

export type TreeStatus = {
  git?: GitStatusKind;
  session?: boolean;
};

/** Normalizes a workspace-relative path to forward slashes without leading `./`. */
export function normalizeRelPath(raw: string): string {
  const slashed = raw.replace(/\\/g, "/").replace(/^\/+/, "");
  return slashed.replace(/^(?:\.\/)+/, "");
}

/** Splits a normalized relative path into clickable ancestor segments. */
export function pathBreadcrumbs(relPath: string): { name: string; path: string; isFile: boolean }[] {
  const clean = normalizeRelPath(relPath);
  if (!clean) return [];
  const parts = clean.split("/").filter(Boolean);
  return parts.map((name, index) => ({
    name,
    path: parts.slice(0, index + 1).join("/"),
    isFile: index === parts.length - 1,
  }));
}

/** Returns all ancestor directory paths for a relative file path, shallowest first. */
export function ancestorDirs(relPath: string): string[] {
  const clean = normalizeRelPath(relPath);
  const parts = clean.split("/").filter(Boolean);
  const dirs: string[] = [];
  for (let i = 1; i < parts.length; i += 1) {
    dirs.push(parts.slice(0, i).join("/"));
  }
  return dirs;
}

/** Parent directory of a relative path, or `""` for root-level entries. */
export function parentDir(relPath: string): string {
  const clean = normalizeRelPath(relPath);
  const slash = clean.lastIndexOf("/");
  return slash === -1 ? "" : clean.slice(0, slash);
}

/** Inserts or activates `path` in the tab strip without duplicates. */
export function openTabInList(tabs: FileTab[], path: string): FileTab[] {
  const clean = normalizeRelPath(path);
  if (!clean) return tabs;
  if (tabs.some((tab) => tab.path === clean)) return tabs;
  return [...tabs, { path: clean }];
}

/** Removes `path` from tabs and computes the next active path. */
export function closeTabInList(
  tabs: FileTab[],
  activePath: string | null,
  closingPath: string,
): { tabs: FileTab[]; activePath: string | null } {
  const index = tabs.findIndex((tab) => tab.path === closingPath);
  if (index === -1) return { tabs, activePath };
  const nextTabs = tabs.filter((tab) => tab.path !== closingPath);
  if (activePath !== closingPath) {
    return { tabs: nextTabs, activePath };
  }
  const neighbor = nextTabs[index] ?? nextTabs[index - 1] ?? null;
  return { tabs: nextTabs, activePath: neighbor ? neighbor.path : null };
}

/** Open/closed and tab state of the Workspace Files panel. */
export type FilesPanelState = {
  open: boolean;
  full: boolean;
  tabs: FileTab[];
  activePath: string | null;
};

export const INITIAL_FILES_PANEL_STATE: FilesPanelState = {
  open: false,
  full: false,
  tabs: [],
  activePath: null,
};

/** Opens `path` in the panel, adding a tab if absent and activating it. */
export function openFileInPanel(state: FilesPanelState, path: string): FilesPanelState {
  const clean = normalizeRelPath(path);
  if (!clean) return state;
  return {
    ...state,
    open: true,
    tabs: openTabInList(state.tabs, clean),
    activePath: clean,
  };
}

/** Closes one tab and automatically shuts the panel when no tabs remain. */
export function closeTabInPanel(state: FilesPanelState, closingPath: string): FilesPanelState {
  const result = closeTabInList(state.tabs, state.activePath, closingPath);
  if (result.tabs.length === 0) {
    return { ...result, open: false, full: false };
  }
  return { ...state, ...result };
}

/** Closes every tab and shuts the panel. */
export function closeAllTabsInPanel(): FilesPanelState {
  return INITIAL_FILES_PANEL_STATE;
}

/** Toggles the Files panel manually without altering existing tabs. */
export function toggleFilesPanel(state: FilesPanelState): FilesPanelState {
  return state.open
    ? { ...state, open: false, full: false }
    : { ...state, open: true };
}

/** Updates open tabs and active path when a file or directory is renamed. */
export function renameTabsInList(
  tabs: FileTab[],
  activePath: string | null,
  from: string,
  to: string,
): { tabs: FileTab[]; activePath: string | null } {
  const cleanFrom = normalizeRelPath(from);
  const cleanTo = normalizeRelPath(to);
  const prefix = `${cleanFrom}/`;
  const remap = (p: string) =>
    p === cleanFrom ? cleanTo : p.startsWith(prefix) ? `${cleanTo}/${p.slice(prefix.length)}` : p;

  const seen = new Set<string>();
  const nextTabs: FileTab[] = [];
  for (const tab of tabs) {
    const mapped = remap(tab.path);
    if (!seen.has(mapped)) {
      seen.add(mapped);
      nextTabs.push({ path: mapped });
    }
  }
  return {
    tabs: nextTabs,
    activePath: activePath !== null ? remap(activePath) : null,
  };
}

/** Closes tabs for a deleted file or any files inside a deleted directory. */
export function removeDeletedTabs(
  tabs: FileTab[],
  activePath: string | null,
  deletedPath: string,
): { tabs: FileTab[]; activePath: string | null } {
  const clean = normalizeRelPath(deletedPath);
  const prefix = `${clean}/`;
  const matches = (p: string) => p === clean || p.startsWith(prefix);
  const nextTabs = tabs.filter((tab) => !matches(tab.path));
  if (activePath === null || !matches(activePath)) {
    return { tabs: nextTabs, activePath };
  }
  return { tabs: nextTabs, activePath: nextTabs[0]?.path ?? null };
}

/** Removes tabs for a deleted file/folder and shuts the panel if the last tab vanished. */
export function removeDeletedTabsInPanel(
  state: FilesPanelState,
  deletedPath: string,
): FilesPanelState {
  const result = removeDeletedTabs(state.tabs, state.activePath, deletedPath);
  if (state.tabs.length > 0 && result.tabs.length === 0) {
    return { ...result, open: false, full: false };
  }
  return { ...state, ...result };
}

const STATUS_PRIORITY: Record<GitStatusKind, number> = {
  conflicted: 6,
  deleted: 5,
  modified: 4,
  renamed: 3,
  added: 2,
  untracked: 1,
};

/**
 * Builds direct file status and rolled-up directory status maps from Git status
 * entries and session-touched paths.
 */
export function buildStatusMaps(
  gitEntries: GitFileStatus[],
  sessionFiles: string[],
): {
  files: Map<string, TreeStatus>;
  dirs: Map<string, TreeStatus>;
  changedPaths: string[];
} {
  const files = new Map<string, TreeStatus>();
  const dirs = new Map<string, TreeStatus>();
  const changedSet = new Set<string>();

  const bumpDir = (relPath: string, git?: GitStatusKind, session?: boolean) => {
    for (const dir of ancestorDirs(relPath)) {
      const current = dirs.get(dir) ?? {};
      const nextGit =
        git && (!current.git || STATUS_PRIORITY[git] > STATUS_PRIORITY[current.git])
          ? git
          : current.git;
      dirs.set(dir, {
        git: nextGit,
        session: current.session || session,
      });
    }
  };

  for (const entry of gitEntries) {
    const clean = normalizeRelPath(entry.path);
    if (!clean) continue;
    changedSet.add(clean);
    const prev = files.get(clean) ?? {};
    files.set(clean, { ...prev, git: entry.status });
    bumpDir(clean, entry.status, false);
  }

  for (const raw of sessionFiles) {
    const clean = normalizeRelPath(raw);
    if (!clean) continue;
    changedSet.add(clean);
    const prev = files.get(clean) ?? {};
    files.set(clean, { ...prev, session: true });
    bumpDir(clean, undefined, true);
  }

  const changedPaths = [...changedSet].sort((a, b) => a.localeCompare(b));
  return { files, dirs, changedPaths };
}

/** Short single-letter badge shown alongside Git-changed items. */
export function gitStatusLetter(kind: GitStatusKind): string {
  switch (kind) {
    case "modified":
      return "M";
    case "added":
      return "A";
    case "deleted":
      return "D";
    case "renamed":
      return "R";
    case "untracked":
      return "U";
    case "conflicted":
      return "!";
  }
}
