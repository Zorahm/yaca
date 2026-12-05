import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ActionRow } from "../core/feed";
import { fold, type WorkStep } from "../core/work";
import { t, tp } from "../i18n";
import { ActionRowView } from "./ActionRow";
import { actionNotices } from "./editNotices";
import { uniqueFileNames } from "./fileActivity";
import { FileLspBadge } from "./LspBadge";
import { Work } from "./Work";
import type { FeedActions } from "./Feed";

function call(key: string, tool: string, path: string, patch: Partial<ActionRow> = {}) {
  return {
    kind: "action", key, row: {
      callId: key, tool, description: null, target: path, input: {}, state: "done",
      message: null, meta: null, output: "", fact: null, diff: null, children: [], tokens: null, ...patch,
    },
  } satisfies WorkStep;
}

const read = (language: string) => call(`read-${language}`, "Read", `src/i18n/${language}/settings.ts`);
const edit = (language: string, patch?: Partial<ActionRow>) => {
  const path = `src/i18n/${language}/settings.ts`;
  return call(`edit-${language}`, "Edit", path, {
    fact: { kind: "modified", path, added: 1, removed: 1, movedFrom: null }, ...patch,
  });
};
const write = (path: string, added = 12) =>
  call(`write-${path}`, "Write", path, {
    fact: { kind: "created", path, added, removed: 0, movedFrom: null },
  });

describe("file activity rendering", () => {
  it("keeps a model message as a boundary between work blocks", () => {
    const one = read("ja");
    const two = read("de");
    const items = fold([
      { kind: "actions", key: "a", rows: [one.row] },
      { kind: "agent", key: "b", blockId: "b", text: "Next file" },
      { kind: "actions", key: "c", rows: [two.row] },
    ]);
    expect(items.map((item) => item.kind)).toEqual(["work", "agent", "work"]);
  });

  it("resolves path collisions across directories", () => {
    expect([...uniqueFileNames([
      "src/a/ja/settings.ts", ".\\src\\b\\ja\\settings.ts", "src/de/settings.ts", "src/other.ts",
    ]).values()]).toEqual(["a/ja/settings.ts", "b/ja/settings.ts", "de/settings.ts", "other.ts"]);
  });

  it("renders multiple created files individually without nested file-activity grouping", () => {
    const steps = [
      write("notes/storage.py", 66),
      write("notes/cli.py", 61),
      write("notes/__init__.py", 3),
      write("README.md", 35),
    ];
    const workHtml = renderToStaticMarkup(createElement(Work, {
      steps,
      live: false,
      preview: null,
      actions: {} as FeedActions,
    }));
    expect(workHtml).not.toContain("file-activity");
    expect(workHtml).toContain('aria-expanded="false"');
    expect(workHtml).toContain("+165");

    const rowsHtml = steps
      .map((step) => renderToStaticMarkup(createElement(ActionRowView, { row: step.row, onOpenFile: () => {} })))
      .join("");
    expect(rowsHtml).toContain("storage.py");
    expect(rowsHtml).toContain("cli.py");
    expect(rowsHtml).toContain("__init__.py");
    expect(rowsHtml).toContain("README.md");
    expect(rowsHtml).toContain("+66");
  });

  it("replaces a pending check with its late report and counts checked files", () => {
    const path = "src/i18n/ja/settings.ts";
    const pending = "Diagnostics from ts did not arrive within 2 s: no answer.";
    const clean = `Diagnostics from ts: 0 errors, 0 warnings in ${path}`;
    const waiting = actionNotices(edit("ja", { output: pending }).row);
    const checked = actionNotices(edit("ja", { output: `${pending}\nFile: ${path}\n\n${clean}` }).row);
    expect(checked.map((notice) => notice.kind)).toEqual(["lsp-clean"]);
    expect(renderToStaticMarkup(createElement(FileLspBadge, { files: [waiting, checked] })))
      .toContain(tp("file_group.pending", 1));
    expect(renderToStaticMarkup(createElement(FileLspBadge, { files: [checked] })))
      .toContain(t("file_group.checked", { n: 1 }));
  });
});
