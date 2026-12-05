import type { ActionRow } from "../core/feed";
import { plainPath } from "./format";

type FileAction = "read" | "modified" | "created" | "deleted";

const fileTools: Partial<Record<string, FileAction>> = {
  Read: "read",
  Edit: "modified",
  NotebookEdit: "modified",
  Write: "created",
  Delete: "deleted",
};

export function activityPath(row: ActionRow): string | null {
  return row.fact?.path ?? (Object.prototype.hasOwnProperty.call(fileTools, row.tool) ? row.target : null);
}

export function pathKey(path: string): string {
  return plainPath(path).replace(/\\/g, "/").replace(/^(?:\.\/)+/, "");
}

/** Each distinct path gets its shortest unique suffix. Repeated calls share it. */
export function uniqueFileNames(paths: string[]): Map<string, string> {
  const keys = [...new Set(paths.map(pathKey))];
  const counts = new Map<string, number>();
  for (const path of keys) {
    let start = path.lastIndexOf("/");
    while (start >= 0) {
      const suffix = path.slice(start + 1);
      counts.set(suffix, (counts.get(suffix) ?? 0) + 1);
      start = start === 0 ? -1 : path.lastIndexOf("/", start - 1);
    }
    counts.set(path, (counts.get(path) ?? 0) + 1);
  }
  return new Map(keys.map((path) => {
    let start = path.lastIndexOf("/");
    while (start >= 0 && counts.get(path.slice(start + 1)) !== 1) {
      start = start === 0 ? -1 : path.lastIndexOf("/", start - 1);
    }
    return [path, path.slice(start + 1)];
  }));
}

export function actionFailed(row: ActionRow): boolean {
  return row.state === "failed" || row.state === "rejected" || row.state === "denied" || row.state === "stopped";
}
