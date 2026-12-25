/**
 * Window-level state for the dedicated Workspace Files column: open/closed,
 * tabs, active file, target line jump, full-window expansion, width, and
 * coexistence with the right panel and browser column.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import {
  BROWSER,
  clamp,
  FILES,
  FILES_SHARE,
  filesBounds,
  filesFitWith,
  isNarrow,
  PANEL,
  useStoredWidth,
  type Bounds,
} from "../resize";
import {
  closeAllTabsInPanel,
  closeTabInPanel,
  INITIAL_FILES_PANEL_STATE,
  normalizeRelPath,
  openFileInPanel,
  removeDeletedTabsInPanel,
  renameTabsInList,
  toggleFilesPanel,
  type FilesPanelState,
  type FileTab,
} from "./filesState";

export type { FileTab } from "./filesState";

export type FileViewMode = "code" | "diff" | "render";

export type FileOpenLocation = {
  line: number;
  seq: number;
};

export type FilesColumnState = {
  open: boolean;
  full: boolean;
  setFull: (full: boolean) => void;
  tabs: FileTab[];
  activePath: string | null;
  location: FileOpenLocation | null;
  preferredMode: { path: string; mode: FileViewMode; seq: number } | null;
  reloadKey: number;
  width: number;
  bounds: Bounds | null;
  initialWidth: number;
  setWidth: (width: number) => void;
  toggle: () => void;
  close: () => void;
  openFile: (path: string, options?: { line?: number; mode?: FileViewMode }) => void;
  selectTab: (path: string) => void;
  closeTab: (path: string) => void;
  closeAllTabs: () => void;
  stepTab: (delta: number) => void;
  handleRenamed: (from: string, to: string) => void;
  handleDeleted: (path: string) => void;
  reserve: number;
};

export function useFilesColumn({
  project,
  windowWidth,
  sideWidth,
  panelOpen,
  closePanel,
  browserOpen,
  closeBrowser,
  canFitWithoutSidebar,
  collapseSidebar,
}: {
  project: string | null;
  windowWidth: number;
  sideWidth: number;
  panelOpen: boolean;
  closePanel: () => void;
  browserOpen: boolean;
  closeBrowser: () => void;
  canFitWithoutSidebar?: boolean;
  collapseSidebar?: () => void;
}): FilesColumnState {
  const [panelState, setPanelState] = useState<FilesPanelState>(INITIAL_FILES_PANEL_STATE);
  const { open, full, tabs, activePath } = panelState;
  const [location, setLocation] = useState<FileOpenLocation | null>(null);
  const [preferredMode, setPreferredMode] = useState<{
    path: string;
    mode: FileViewMode;
    seq: number;
  } | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const seqRef = useRef(0);
  const [chosen, setChosen] = useStoredWidth("yaca.width.files");

  // Reset open file tabs when moving to a different project folder.
  const prevProject = useRef(project);
  useEffect(() => {
    if (prevProject.current === project) return;
    prevProject.current = project;
    setPanelState((now) => ({
      open: project === null ? false : now.open,
      full: false,
      tabs: [],
      activePath: null,
    }));
    setLocation(null);
    setPreferredMode(null);
  }, [project]);

  const effectiveOpen = open && project !== null;

  // Coexistence with the existing right panel and browser column.
  const fitsPanel = filesFitWith(windowWidth, sideWidth, PANEL.min);
  const fitsBrowser = filesFitWith(windowWidth, sideWidth, BROWSER.min);
  const before = useRef({ open: effectiveOpen, panelOpen, browserOpen });
  useEffect(() => {
    const was = before.current;
    before.current = { open: effectiveOpen, panelOpen, browserOpen };

    if (!effectiveOpen) return;

    if (panelOpen && !fitsPanel) {
      if (canFitWithoutSidebar && collapseSidebar) {
        collapseSidebar();
        return;
      }
      if (panelOpen && !was.panelOpen) {
        setPanelState((now) => ({ ...now, open: false, full: false }));
      } else {
        closePanel();
      }
      return;
    }

    if (browserOpen && !fitsBrowser) {
      if (canFitWithoutSidebar && collapseSidebar) {
        collapseSidebar();
        return;
      }
      if (browserOpen && !was.browserOpen) {
        setPanelState((now) => ({ ...now, open: false, full: false }));
      } else {
        closeBrowser();
      }
    }
  }, [
    effectiveOpen,
    panelOpen,
    browserOpen,
    fitsPanel,
    fitsBrowser,
    canFitWithoutSidebar,
    collapseSidebar,
    closePanel,
    closeBrowser,
  ]);

  const beside =
    (panelOpen && fitsPanel ? PANEL.min : 0) + (browserOpen && fitsBrowser ? BROWSER.min : 0);
  const bounds = filesBounds(windowWidth, sideWidth, beside);
  const initialWidth = Math.round(windowWidth * FILES_SHARE);
  const width = isNarrow(windowWidth)
    ? windowWidth
    : bounds === null
      ? Math.max(FILES.min, Math.min(chosen ?? initialWidth, windowWidth - sideWidth))
      : clamp(chosen ?? initialWidth, bounds);

  const setFull = useCallback((next: boolean) => {
    setPanelState((now) => (now.full === next ? now : { ...now, full: next }));
  }, []);

  const toggle = useCallback(() => {
    if (project === null) return;
    setPanelState(toggleFilesPanel);
  }, [project]);

  const close = useCallback(() => {
    setPanelState((now) => ({ ...now, open: false, full: false }));
  }, []);

  const openFile = useCallback(
    (path: string, options?: { line?: number; mode?: FileViewMode }) => {
      const clean = normalizeRelPath(path);
      if (!clean) return;
      seqRef.current += 1;
      const seq = seqRef.current;
      setPanelState((now) => openFileInPanel(now, clean));
      setLocation(options?.line !== undefined ? { line: options.line, seq } : null);
      if (options?.mode) {
        setPreferredMode({ path: clean, mode: options.mode, seq });
      } else {
        setPreferredMode(null);
      }
      setReloadKey((n) => n + 1);
    },
    [],
  );

  const selectTab = useCallback((path: string) => {
    setPanelState((now) => ({ ...now, activePath: path }));
    setLocation(null);
  }, []);

  const closeTab = useCallback((path: string) => {
    setPanelState((now) => closeTabInPanel(now, path));
    setLocation(null);
  }, []);

  const closeAllTabs = useCallback(() => {
    setPanelState(closeAllTabsInPanel);
    setLocation(null);
  }, []);

  const stepTab = useCallback(
    (delta: number) => {
      if (!effectiveOpen) return;
      setPanelState((now) => {
        if (now.tabs.length < 2) return now;
        const at = now.tabs.findIndex((tab) => tab.path === now.activePath);
        const next = (at === -1 ? 0 : at + delta + now.tabs.length) % now.tabs.length;
        return { ...now, activePath: now.tabs[next].path };
      });
      setLocation(null);
    },
    [effectiveOpen],
  );

  const handleRenamed = useCallback((from: string, to: string) => {
    setPanelState((now) => ({
      ...now,
      ...renameTabsInList(now.tabs, now.activePath, from, to),
    }));
  }, []);

  const handleDeleted = useCallback((path: string) => {
    setPanelState((now) => removeDeletedTabsInPanel(now, path));
  }, []);

  return {
    open: effectiveOpen,
    full: effectiveOpen && full,
    setFull,
    tabs,
    activePath,
    location,
    preferredMode,
    reloadKey,
    width,
    bounds,
    initialWidth,
    setWidth: setChosen,
    toggle,
    close,
    openFile,
    selectTab,
    closeTab,
    closeAllTabs,
    stepTab,
    handleRenamed,
    handleDeleted,
    reserve: effectiveOpen && !full && bounds !== null ? width : 0,
  };
}
