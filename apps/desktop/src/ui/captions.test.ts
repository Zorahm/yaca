/**
 * A deleted directory in the feed (§5.5): `Deleted directory <name>`, counted
 * in files rather than lines, and in files in the group's summary too.
 */

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { ActionRow } from "../core/feed";
import type { PermissionRequest } from "../core/client";
import { capitalize, t, tp } from "../i18n";
import { caption, filePath, isFileRow, isImageRead, liveSystemStatus, liveWorkStatus, readRange, rowCounts, rowFiles, rowSources, summary } from "./captions";
import { ActionRowView } from "./ActionRow";
import { Permission } from "./Permission";
import { RowSign } from "./RowSign";
import { Work } from "./Work";

function row(patch: Partial<ActionRow>): ActionRow {
  return {
    callId: "c1",
    tool: "DeleteDir",
    description: null,
    target: "build/old",
    input: { path: "build/old" },
    state: "done",
    message: null,
    meta: { lines: 1, items: 3, truncated: false, durationMs: 5 },
    output: "",
    fact: null,
    diff: null,
    children: [],
    tokens: null,
    ...patch,
  };
}

/** The caption as text, without the markup around the name. */
function text(node: ReturnType<typeof caption>): string {
  return renderToStaticMarkup(createElement("span", null, node)).replace(/<[^>]+>/g, "");
}

describe("a deleted directory", () => {
  it("is captioned as a directory while it goes and once it is gone", () => {
    expect(text(caption(row({ state: "running", meta: null })))).toBe(
      t("act.deleting_dir", { name: "old" }),
    );
    expect(text(caption(row({})))).toBe(t("act.deleted_dir", { name: "old" }));
  });

  it("counts files, not lines", () => {
    expect(rowFiles(row({}))).toBe(3);
    expect(rowCounts(row({}))).toBeNull();
    // Nothing to count until it is done.
    expect(rowFiles(row({ state: "running", meta: null }))).toBeNull();
  });

  it("adds its files to the deleted ones in the summary", () => {
    const { parts } = summary([row({})]);
    expect(parts.map((p) => p.text)).toEqual([capitalize(tp("group.deleted.with", 3))]);
  });

  it("does not report a running DeleteDir as deleted in the summary", () => {
    const { parts } = summary([row({ state: "running", meta: null })]);
    expect(parts).toEqual([]);
  });
});

describe("web search and web fetch feed rows", () => {
  it("shows live query caption while searching and source count when finished", () => {
    const running = row({
      tool: "WebSearch",
      description: null,
      target: "rust 1.85 release notes",
      state: "running",
      meta: null,
    });
    expect(text(caption(running))).toBe(
      t("tool.web_search_query", { query: "rust 1.85 release notes" }),
    );
    expect(rowSources(running)).toBeNull();

    const done = row({
      tool: "WebSearch",
      description: null,
      target: "rust 1.85 release notes",
      state: "done",
      meta: { lines: 12, items: 5, truncated: false, durationMs: 420 },
    });
    expect(rowSources(done)).toBe(5);
  });

  it("shows the URL being read while WebFetch is running", () => {
    const fetching = row({
      tool: "WebFetch",
      description: null,
      target: "https://blog.rust-lang.org/2025/02/20/Rust-1.85.0.html",
      state: "running",
      meta: null,
    });
    expect(text(caption(fetching))).toBe(
      t("tool.web_fetch_url", { url: "https://blog.rust-lang.org/2025/02/20/Rust-1.85.0.html" }),
    );
  });
});

describe("the question about deleting a directory", () => {
  const request = (files: PermissionRequest["files"]): PermissionRequest => ({
    id: "r1",
    callId: "c1",
    kind: "deleteDirectory",
    target: "old",
    detail: "build/old",
    note: null,
    sizeBytes: null,
    files,
    unsaved: null,
    invariant: null, server: null,
    scopes: [],
    position: 1,
    total: 1,
  });
  const markup = (files: PermissionRequest["files"]) =>
    renderToStaticMarkup(createElement(Permission, { request: request(files), onAnswer: () => {} }));

  it("says how many files go with it", () => {
    expect(markup({ files: 3, more: false })).toContain(tp("ask.files", 3));
  });

  it("says when the count stopped short", () => {
    expect(markup({ files: 10000, more: true })).toContain(tp("ask.files_more", 10000));
  });
});

describe("group header with a subagent", () => {
  it("counts what the subagent did to the project", () => {
    const created = { path: "a.txt", kind: "created" as const, movedFrom: null, added: 3, removed: 0 };
    const task = row({
      tool: "Task",
      target: null,
      meta: null,
      children: [
        row({ callId: "w1", tool: "Write", target: "a.txt", fact: created }),
        row({ callId: "b1", tool: "Bash", target: "npm test", meta: null }),
      ],
    });

    const head = summary([task]);
    // The file was created and the command run — by whom does not matter to the
    // header: it is about the project.
    expect(head.parts).toHaveLength(3);
    expect(head.added).toBe(3);
  });
});

describe("a read file", () => {
  const read = (patch: Partial<ActionRow>) =>
    row({ tool: "Read", target: "crates/yaca-cli/Cargo.toml", meta: null, ...patch });

  it("is captioned by the interface, with the file's name", () => {
    // The model's own description gives way: the name has to be in the row.
    const done = read({ description: "Read the manifest" });
    expect(text(caption(done))).toBe(t("act.read", { name: "Cargo.toml" }));
    expect(text(caption(read({ state: "running" })))).toBe(
      t("act.reading", { name: "Cargo.toml" }),
    );
  });

  it("opens in the file panel once it is read, by the path it was read by", () => {
    expect(filePath(read({}))).toBe("crates/yaca-cli/Cargo.toml");
    expect(filePath(read({ state: "running" }))).toBeNull();
    expect(isFileRow(read({}))).toBe(true);
  });

  it("carries the path as the name's tooltip", () => {
    const html = renderToStaticMarkup(
      createElement("span", null, caption(read({}), () => {})),
    );
    expect(html).toContain('title="crates/yaca-cli/Cargo.toml"');
  });

  it("uses the read-failure caption rather than edit-failure when a read fails", () => {
    const failed = read({ state: "failed", message: "not found" });
    expect(text(caption(failed))).toBe(t("act.read_failed", { name: "Cargo.toml" }));
    expect(text(caption(failed))).not.toBe(t("act.edit_failed", { name: "Cargo.toml" }));
  });
});

describe("a read image", () => {
  const imageRead = (patch: Partial<ActionRow> = {}) =>
    row({
      tool: "Read",
      target: "./docs/01-feed-config-validation.png",
      input: { path: "./docs/01-feed-config-validation.png" },
      output: "docs/01-feed-config-validation.png: 1200×800",
      meta: {
        lines: 1,
        items: null,
        truncated: false,
        durationMs: 4,
        pictures: ["docs/01-feed-config-validation.png"],
      },
      ...patch,
    });

  it("recognizes image reads from meta.pictures, extension, or legacy ReadImage", () => {
    expect(isImageRead(imageRead())).toBe(true);
    expect(isImageRead(imageRead({ target: "opaque.bin" }))).toBe(true);
    expect(isImageRead(imageRead({ state: "running", meta: null, output: "" }))).toBe(true);
    expect(
      isImageRead(
        row({ tool: "ReadImage", target: "shot.png", meta: null, output: "shot.png: 10×10" }),
      ),
    ).toBe(true);
    // A `.png` that actually decoded as text lines stays a regular text Read.
    expect(
      isImageRead(
        row({
          tool: "Read",
          target: "fake.png",
          meta: { lines: 1, items: 1, truncated: false, durationMs: 2 },
          output: "     1\t<html>not an image</html>\n",
        }),
      ),
    ).toBe(false);
  });

  it("captions with analyzed_image, inline icon, and opens via normalized meta.pictures path", () => {
    const done = imageRead();
    expect(isFileRow(done)).toBe(true);
    expect(filePath(done)).toBe("docs/01-feed-config-validation.png");
    expect(text(caption(done))).toBe(
      t("act.analyzed_image", { name: "01-feed-config-validation.png" }),
    );
    expect(
      text(caption(imageRead({ state: "running", meta: null, output: "" }))),
    ).toBe(t("act.analyzing_image", { name: "01-feed-config-validation.png" }));

    const html = renderToStaticMarkup(
      createElement("span", null, caption(done, () => {})),
    );
    expect(html).toContain("row-image-icon");
    expect(html).toContain("row-name-open row-name-image");
    expect(html).toContain('title="docs/01-feed-config-validation.png"');
  });

  it("omits the left RowSign icon once done so the inline icon is the only one", () => {
    expect(renderToStaticMarkup(createElement(RowSign, { row: imageRead() }))).toBe("");
    expect(
      renderToStaticMarkup(
        createElement(RowSign, { row: imageRead({ state: "running", meta: null, output: "" }) }),
      ),
    ).toContain("sign-live");
    expect(
      renderToStaticMarkup(
        createElement(RowSign, { row: imageRead({ state: "failed", meta: null, message: "broken" }) }),
      ),
    ).toContain("sign-failed");
  });

  it("counts image Read and legacy ReadImage under group read summary and dedupes normalized paths", () => {
    const legacy = row({
      callId: "c2",
      tool: "ReadImage",
      target: "docs/01-feed-config-validation.png",
      meta: null,
    });
    const other = imageRead({
      callId: "c3",
      target: "docs/02-other.png",
      meta: {
        lines: 1,
        items: null,
        truncated: false,
        durationMs: 4,
        pictures: ["docs/02-other.png"],
      },
    });
    const head = summary([imageRead(), legacy, other]);
    expect(head.parts.map((p) => p.text)).toEqual([capitalize(tp("group.read.with", 2))]);
  });

  it("renders the row with file layout and image caption styling", () => {
    const html = renderToStaticMarkup(
      createElement(ActionRowView, { row: imageRead(), onOpenFile: () => {} }),
    );
    expect(html).toContain("row-head-file");
    expect(html).toContain("row-caption-image");
    expect(html).toContain("row-image-icon");
    expect(html).toContain("01-feed-config-validation.png");
    expect(html).toContain('title="docs/01-feed-config-validation.png"');
  });
});

describe("system and preparing tool statuses", () => {
  it("replaces bare system tool names with friendly captions while running", () => {
    expect(text(caption(row({ tool: "ExitPlanMode", target: null, state: "running" })))).toBe(
      t("tool.exit_plan_running"),
    );
    expect(text(caption(row({ tool: "TodoWrite", target: null, state: "running" })))).toBe(
      t("tool.todo_running"),
    );
    expect(text(caption(row({ tool: "AskUser", target: "Which mode?", state: "running" })))).toBe(
      t("tool.ask_running"),
    );
    expect(text(caption(row({ tool: "Decision", target: null, state: "running" })))).toBe(
      t("tool.decision_running"),
    );
    expect(text(caption(row({ tool: "Grep", target: null, state: "running" })))).toBe(
      t("tool.grep_running"),
    );
    expect(text(caption(row({ tool: "Read", target: null, input: {}, state: "running" })))).toBe(
      t("tool.read_running"),
    );
  });

  it("omits system tools from generic tool counts and shows live status in Work header", () => {
    const readDone = row({ callId: "r1", tool: "Read", target: "src/main.rs", meta: null });
    const exitPlan = row({ callId: "e1", tool: "ExitPlanMode", target: null, state: "running", meta: null });
    const head = summary([readDone, exitPlan]);
    expect(head.parts).toHaveLength(1);
    expect(liveSystemStatus([readDone, exitPlan])).toBe(t("tool.exit_plan_running"));

    const html = renderToStaticMarkup(
      createElement(Work, {
        steps: [
          { kind: "action", key: "r1", row: readDone },
          { kind: "action", key: "e1", row: exitPlan },
        ],
        live: true,
        preview: null,
        actions: {
          answer: () => {},
          answerElicitation: () => {},
          answerQuestion: () => {},
          previewCheckpoint: () => {},
          openCheckpoints: () => {},
          openProcesses: () => {},
          restoreCheckpoint: () => {},
          cancelPreview: () => {},
          editSummary: () => {},
          openFile: () => {},
          openAgents: () => {},
          openArtifact: () => {},
          retry: () => {},
        },
      }),
    );
    expect(html).toContain(t("tool.exit_plan_running"));
    expect(html).not.toContain("ExitPlanMode");
  });
});

describe("read line range in captions", () => {
  const read = (patch: Partial<ActionRow>) =>
    row({ tool: "Read", target: "apps/desktop/src/ui/feed.css", input: { path: "apps/desktop/src/ui/feed.css" }, meta: null, ...patch });

  it("shows expected line range while reading when offset and limit are present", () => {
    const running = read({
      state: "running",
      input: { path: "apps/desktop/src/ui/feed.css", offset: 565, limit: 30 },
    });
    expect(readRange(running)).toBe("565–594");
    const html = renderToStaticMarkup(createElement("span", null, caption(running)));
    expect(html).toContain('class="row-range"');
    expect(html).toContain("565–594");
  });

  it("extracts line range from output marker for legacy saved chats", () => {
    const legacy = read({
      state: "done",
      input: { path: "apps/desktop/src/ui/feed.css" },
      output: "   565\t.row {}\n[showing lines 565–594 of 800]\n",
      meta: { lines: 30, items: 800, truncated: false, durationMs: 4 },
    });
    expect(readRange(legacy)).toBe("565–594");
    expect(text(caption(legacy))).toContain("565–594");
  });

  it("omits line range when the entire file was read without truncation", () => {
    const full = read({
      state: "done",
      input: { path: "apps/desktop/src/ui/feed.css", offset: 1, limit: 200 },
      meta: { lines: 120, items: 120, truncated: false, durationMs: 3 },
    });
    expect(readRange(full)).toBeNull();
    expect(text(caption(full))).toBe(t("act.read", { name: "feed.css" }));
  });
});

describe("honest group summary and streaming edit filenames", () => {
  const noopActions = {
    answer: () => {},
    answerElicitation: () => {},
    answerQuestion: () => {},
    previewCheckpoint: () => {},
    openCheckpoints: () => {},
    openProcesses: () => {},
    restoreCheckpoint: () => {},
    cancelPreview: () => {},
    editSummary: () => {},
    openFile: () => {},
    openAgents: () => {},
    openArtifact: () => {},
    retry: () => {},
  };

  it("shows filename from streaming input during active Edit and Write", () => {
    const editing = row({
      tool: "Edit",
      target: null,
      input: { path: "apps/desktop/src/ui/feed.css" },
      state: "running",
      meta: null,
    });
    expect(text(caption(editing))).toBe(t("act.modifying", { name: "feed.css" }));

    const writing = row({
      tool: "Write",
      target: null,
      input: { path: "docs/notes.md" },
      state: "running",
      meta: null,
    });
    expect(text(caption(writing))).toBe(t("act.creating", { name: "notes.md" }));
  });

  it("excludes running actions from completed group summary and shows live status", () => {
    const runningEdit = row({
      callId: "e1",
      tool: "Edit",
      target: null,
      input: { path: "apps/desktop/src/ui/feed.css" },
      state: "running",
      meta: null,
    });
    expect(summary([runningEdit]).parts).toEqual([]);
    expect(liveWorkStatus([runningEdit])).toBe(t("act.modifying", { name: "feed.css" }));

    const html = renderToStaticMarkup(
      createElement(Work, {
        steps: [{ kind: "action", key: "e1", row: runningEdit }],
        live: true,
        preview: null,
        actions: noopActions,
      }),
    );
    expect(html).toContain(t("act.modifying", { name: "feed.css" }));
    expect(html).not.toContain(capitalize(tp("group.modified.with", 1)));
  });

  it("counts only finished and failed edits when another edit is still running", () => {
    const doneEdit = row({
      callId: "e1",
      tool: "Edit",
      target: "a.ts",
      input: { path: "a.ts" },
      state: "done",
      fact: { path: "a.ts", kind: "modified", movedFrom: null, added: 2, removed: 1 },
    });
    const failedEdit = row({
      callId: "e2",
      tool: "Edit",
      target: "b.ts",
      input: { path: "b.ts" },
      state: "failed",
      message: "mismatch",
      meta: null,
    });
    const runningEdit = row({
      callId: "e3",
      tool: "Edit",
      target: "c.ts",
      input: { path: "c.ts" },
      state: "running",
      meta: null,
    });
    const head = summary([doneEdit, failedEdit, runningEdit]);
    expect(head.parts.map((p) => p.text)).toEqual([capitalize(tp("group.modified.with", 2))]);
    expect(head.failed).toBe(1);
  });
});

describe("failed commands and ANSI stripping", () => {
  it("includes the failed command in the collapsed caption", () => {
    const failedCmd = row({
      tool: "Bash",
      target: "npm test",
      input: { command: "npm test" },
      state: "failed",
      message: '"npm test" exited with code 1',
      output: "\x1b[31mFAIL\x1b[0m src/ui/captions.test.ts",
      meta: null,
    });
    expect(text(caption(failedCmd))).toBe(t("act.command_failed", { command: "npm test" }));
    expect(text(caption(failedCmd))).not.toBe(t("act.failed"));
  });

  it("strips ANSI escape codes and keeps failed command output text neutral", () => {
    const failedCmd = row({
      tool: "Bash",
      target: "vitest run",
      input: { command: "vitest run" },
      state: "failed",
      message: '"vitest run" exited with code 1',
      output: "\x1b[32mPASS\x1b[0m ok\n\x1b[31mFAIL\x1b[0m broken",
      meta: { lines: 2, items: null, truncated: false, durationMs: 50 },
    });
    const html = renderToStaticMarkup(createElement(ActionRowView, { row: failedCmd, onOpenFile: () => {}, defaultOpen: true }));
    expect(html).toContain("PASS ok");
    expect(html).toContain("FAIL broken");
    expect(html).not.toContain("\x1b[");
    expect(html).not.toContain("[32m");
    expect(html).toContain("row-error-message");
    expect(html).toContain('<pre class="output output-plain">');
    expect(html).not.toContain('class="output output-error"');
  });
});
