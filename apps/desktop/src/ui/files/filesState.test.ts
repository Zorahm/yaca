import { describe, expect, it } from "vitest";

import {
  ancestorDirs,
  buildStatusMaps,
  closeAllTabsInPanel,
  closeTabInList,
  closeTabInPanel,
  gitStatusLetter,
  INITIAL_FILES_PANEL_STATE,
  normalizeRelPath,
  openFileInPanel,
  openTabInList,
  parentDir,
  pathBreadcrumbs,
  removeDeletedTabs,
  removeDeletedTabsInPanel,
  renameTabsInList,
  toggleFilesPanel,
} from "./filesState";

describe("filesState", () => {
  it("normalizes relative paths and computes breadcrumbs and ancestors", () => {
    expect(normalizeRelPath("./src\\ui\\App.tsx")).toBe("src/ui/App.tsx");
    expect(ancestorDirs("src/ui/files/FileTree.tsx")).toEqual([
      "src",
      "src/ui",
      "src/ui/files",
    ]);
    expect(parentDir("src/ui/App.tsx")).toBe("src/ui");
    expect(parentDir("README.md")).toBe("");
    expect(pathBreadcrumbs("src/ui/App.tsx")).toEqual([
      { name: "src", path: "src", isFile: false },
      { name: "ui", path: "src/ui", isFile: false },
      { name: "App.tsx", path: "src/ui/App.tsx", isFile: true },
    ]);
  });

  it("opens, closes, renames, and removes deleted tabs cleanly", () => {
    let tabs = openTabInList([], "a.ts");
    tabs = openTabInList(tabs, "dir/b.ts");
    tabs = openTabInList(tabs, "dir/nested/c.ts");
    tabs = openTabInList(tabs, "./a.ts");
    expect(tabs.map((t) => t.path)).toEqual(["a.ts", "dir/b.ts", "dir/nested/c.ts"]);

    const renamed = renameTabsInList(tabs, "dir/nested/c.ts", "dir", "pkg");
    expect(renamed.tabs.map((t) => t.path)).toEqual(["a.ts", "pkg/b.ts", "pkg/nested/c.ts"]);
    expect(renamed.activePath).toBe("pkg/nested/c.ts");

    const closed = closeTabInList(renamed.tabs, "pkg/b.ts", "pkg/b.ts");
    expect(closed.tabs.map((t) => t.path)).toEqual(["a.ts", "pkg/nested/c.ts"]);
    expect(closed.activePath).toBe("pkg/nested/c.ts");

    const removed = removeDeletedTabs(renamed.tabs, "pkg/b.ts", "pkg");
    expect(removed.tabs.map((t) => t.path)).toEqual(["a.ts"]);
    expect(removed.activePath).toBe("a.ts");
  });

  it("closes the Files panel when the last tab is closed or deleted, and reopens cleanly", () => {
    let state = openFileInPanel(INITIAL_FILES_PANEL_STATE, "src/a.ts");
    state = openFileInPanel(state, "src/b.ts");
    state = { ...state, full: true };
    expect(state.open).toBe(true);
    expect(state.activePath).toBe("src/b.ts");

    // Closing one of two tabs keeps the panel open with the remaining tab active.
    state = closeTabInPanel(state, "src/b.ts");
    expect(state.open).toBe(true);
    expect(state.full).toBe(true);
    expect(state.tabs.map((t) => t.path)).toEqual(["src/a.ts"]);
    expect(state.activePath).toBe("src/a.ts");

    // Closing the last tab shuts the panel and resets fullscreen.
    state = closeTabInPanel(state, "src/a.ts");
    expect(state).toEqual(INITIAL_FILES_PANEL_STATE);

    // Reopening a file opens the panel again and activates the tab.
    state = openFileInPanel(state, "docs/DESIGN.md");
    expect(state.open).toBe(true);
    expect(state.activePath).toBe("docs/DESIGN.md");
    expect(state.tabs.map((t) => t.path)).toEqual(["docs/DESIGN.md"]);

    // Deleting the last open file also closes the panel.
    state = removeDeletedTabsInPanel(state, "docs");
    expect(state).toEqual(INITIAL_FILES_PANEL_STATE);

    // Manual toggle opens and closes cleanly even with no tabs open.
    state = toggleFilesPanel(state);
    expect(state.open).toBe(true);
    expect(state.tabs).toEqual([]);
    state = toggleFilesPanel(state);
    expect(state.open).toBe(false);

    // Closing all tabs shuts the panel as well.
    state = openFileInPanel(openFileInPanel(state, "a.ts"), "b.ts");
    expect(closeAllTabsInPanel()).toEqual(INITIAL_FILES_PANEL_STATE);
  });

  it("rolls up Git and session statuses to parent folders with priority", () => {
    const maps = buildStatusMaps(
      [
        { path: "src/a.ts", status: "untracked" },
        { path: "src/sub/b.ts", status: "modified" },
        { path: "src/sub/c.ts", status: "deleted" },
      ],
      ["src/a.ts", "docs/readme.md"],
    );
    expect(maps.files.get("src/a.ts")).toEqual({ git: "untracked", session: true });
    expect(maps.files.get("docs/readme.md")).toEqual({ session: true });
    expect(maps.dirs.get("src/sub")?.git).toBe("deleted");
    expect(maps.dirs.get("src")).toEqual({ git: "deleted", session: true });
    expect(maps.dirs.get("docs")).toEqual({ git: undefined, session: true });
    expect(maps.changedPaths).toEqual([
      "docs/readme.md",
      "src/a.ts",
      "src/sub/b.ts",
      "src/sub/c.ts",
    ]);
    expect(gitStatusLetter("modified")).toBe("M");
    expect(gitStatusLetter("untracked")).toBe("U");
  });
});
