import { describe, expect, it } from "vitest";

import type { ProjectEntry } from "../../core/client";
import {
  filterProjects,
  HOME_PROJECT_KEY,
  matchesProject,
  readSavedProject,
  resolveInitialProject,
  writeSavedProject,
} from "./projectSearch";

const PROJECTS: ProjectEntry[] = [
  { path: "C:/Kod/Yaca", name: "Yaca", folders: ["C:/Kod/Yaca", "C:/Kod/shared"], pinned: false },
  { path: "D:/Work/ai", name: "AI", folders: ["D:/Work/ai"], pinned: false },
  { path: "D:/Sites/zorahm", name: "zorahm.com", folders: ["D:/Sites/zorahm"], pinned: false },
];

describe("projectSearch", () => {
  it("preserves order when query is empty or whitespace", () => {
    expect(filterProjects(PROJECTS, "")).toEqual(PROJECTS);
    expect(filterProjects(PROJECTS, "   ")).toEqual(PROJECTS);
  });

  it("matches case-insensitively by name or folder path", () => {
    expect(filterProjects(PROJECTS, "yaca").map((p) => p.name)).toEqual(["Yaca"]);
    expect(filterProjects(PROJECTS, "shared").map((p) => p.name)).toEqual(["Yaca"]);
    expect(filterProjects(PROJECTS, "sites zorahm").map((p) => p.name)).toEqual(["zorahm.com"]);
    expect(matchesProject(PROJECTS[1], "d:/work ai")).toBe(true);
    expect(filterProjects(PROJECTS, "missing")).toEqual([]);
  });
});

describe("saved project selection", () => {
  function memoryStorage(initial: Record<string, string> = {}): Storage {
    const map = new Map<string, string>(Object.entries(initial));
    return {
      get length() {
        return map.size;
      },
      clear: () => map.clear(),
      key: (i) => [...map.keys()][i] ?? null,
      getItem: (k) => map.get(k) ?? null,
      setItem: (k, v) => {
        map.set(k, v);
      },
      removeItem: (k) => {
        map.delete(k);
      },
    };
  }

  it("defaults to null when unset or explicitly No Project", () => {
    const store = memoryStorage();
    expect(readSavedProject(store)).toBeNull();
    writeSavedProject(store, null);
    expect(store.getItem(HOME_PROJECT_KEY)).toBe("");
    expect(readSavedProject(store)).toBeNull();
  });

  it("remembers a selected project and restores it while it exists", () => {
    const store = memoryStorage();
    writeSavedProject(store, "D:/Work/ai");
    const saved = readSavedProject(store);
    expect(saved).toBe("D:/Work/ai");
    expect(resolveInitialProject(saved, PROJECTS)).toBe("D:/Work/ai");
  });

  it("falls back to No Project when saved project was removed or never set", () => {
    expect(resolveInitialProject(null, PROJECTS)).toBeNull();
    expect(resolveInitialProject("C:/Gone/project", PROJECTS)).toBeNull();
  });
});
