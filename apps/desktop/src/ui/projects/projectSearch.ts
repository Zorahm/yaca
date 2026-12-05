import type { ProjectEntry } from "../../core/client";

/** `localStorage` key holding the last chosen project path, or `""` for No Project. */
export const HOME_PROJECT_KEY = "yaca.home.project";

type StorageReader = Pick<Storage, "getItem">;
type StorageWriter = Pick<Storage, "setItem">;

/** Returns `true` when every whitespace-separated word of `query` matches the project's name or folders. */
export function matchesProject(entry: ProjectEntry, query: string): boolean {
  const trimmed = query.trim().toLowerCase();
  if (!trimmed) return true;
  const text = `${entry.name}\n${entry.folders.join("\n")}`.toLowerCase();
  return trimmed.split(/\s+/).every((word) => text.includes(word));
}

/** Filters projects by `query` while preserving their recent-first order. */
export function filterProjects(projects: ReadonlyArray<ProjectEntry>, query: string): ProjectEntry[] {
  if (!query.trim()) return [...projects];
  return projects.filter((entry) => matchesProject(entry, query));
}

/** Reads the remembered project selection; returns `null` when unset or explicitly No Project. */
export function readSavedProject(storage: StorageReader | null | undefined): string | null {
  try {
    const raw = storage?.getItem(HOME_PROJECT_KEY);
    return raw ? raw : null;
  } catch {
    return null;
  }
}

/** Persists the chosen project path, or `""` when No Project is selected. */
export function writeSavedProject(storage: StorageWriter | null | undefined, path: string | null): void {
  try {
    storage?.setItem(HOME_PROJECT_KEY, path ?? "");
  } catch {
    // Storage can be refused in restricted contexts; in-memory selection still works.
  }
}

/** Keeps the saved project only if it still exists in `projects`; otherwise defaults to No Project (`null`). */
export function resolveInitialProject(
  saved: string | null,
  projects: ReadonlyArray<ProjectEntry>,
): string | null {
  if (saved === null) return null;
  return projects.some((entry) => entry.path === saved) ? saved : null;
}
