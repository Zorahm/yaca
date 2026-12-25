/**
 * Who writes an action caption (§5.4.1) and how the group summary reads (§5.4).
 *
 * The rule is simple: the UI captions only what it knows for certain and cannot
 * get wrong — creation, modification, deletion, move, failure. Everything else
 * is captioned by the model via `description`, and its caption is only displayed
 * here. When a tool fails, the model's description is dropped: it was written
 * before execution, so "Checked that no symbols remain" on a failed command
 * would be a lie.
 *
 * When there is no description at all — an older session or a model that left
 * the field empty — the command itself is shown in monospace. Never invent a
 * caption on the model's behalf.
 */

import { Image as ImageIcon } from "@phosphor-icons/react";
import type { ReactNode } from "react";

import { flatRows, MULTI_FILE_TOOLS, type ActionRow } from "../core/feed";
import { capitalize, t, tp, type Key, type PluralBase } from "../i18n";
import { baseName, plainPath } from "./format";
import { actionFailed, inputPath, pathKey } from "./fileActivity";
import { parseRead } from "./readOutput";
import { isImagePath } from "./viewer/gallery";

/** Tools whose actions are captioned by the UI, mapped to their present-tense key. */
const FILE_TOOLS: Record<string, Key> = {
  Send: "sent.sending",
  // A read is captioned here as well: which file was read is known exactly,
  // and the name has to be the thing a person can press.
  Read: "act.reading",
  ReadImage: "act.analyzing_image",
  Write: "act.creating",
  Edit: "act.modifying",
  NotebookEdit: "act.modifying",
  Delete: "act.deleting",
  DeleteDir: "act.deleting_dir",
  Move: "act.moving",
};

/**
 * Human-readable status captions for system tools and for regular tools while
 * their arguments (`description`/`target`) are still streaming.
 */
const TOOL_STATUS_KEYS: Record<string, { running: Key; done: Key }> = {
  ExitPlanMode: { running: "tool.exit_plan_running", done: "tool.exit_plan_done" },
  TodoWrite: { running: "tool.todo_running", done: "tool.todo_done" },
  AskUser: { running: "tool.ask_running", done: "tool.ask_done" },
  Decision: { running: "tool.decision_running", done: "tool.decision_done" },
  Skill: { running: "tool.skill_running", done: "tool.skill_done" },
  Memory: { running: "tool.memory_running", done: "tool.memory_done" },
  Task: { running: "tool.task_running", done: "tool.task_done" },
  SetTitle: { running: "tool.set_title_running", done: "tool.set_title_done" },
  SendText: { running: "tool.send_text_running", done: "tool.send_text_done" },
  Bash: { running: "tool.bash_running", done: "tool.bash_done" },
  BashOutput: { running: "tool.bash_output_running", done: "tool.bash_output_done" },
  BashWait: { running: "tool.bash_wait_running", done: "tool.bash_wait_done" },
  BashKill: { running: "tool.bash_kill_running", done: "tool.bash_kill_done" },
  BashRestart: { running: "tool.bash_restart_running", done: "tool.bash_restart_done" },
  Glob: { running: "tool.glob_running", done: "tool.glob_done" },
  Grep: { running: "tool.grep_running", done: "tool.grep_done" },
  Lsp: { running: "tool.lsp_running", done: "tool.lsp_done" },
  WebFetch: { running: "tool.web_fetch_running", done: "tool.web_fetch_done" },
  WebSearch: { running: "tool.web_search_running", done: "tool.web_search_done" },
  SearchMessage: { running: "tool.search_message_running", done: "tool.search_message_done" },
  ExtractMessage: { running: "tool.extract_message_running", done: "tool.extract_message_done" },
  ExtractImages: { running: "tool.extract_images_running", done: "tool.extract_images_done" },
  ReadImage: { running: "tool.read_image_running", done: "tool.read_image_done" },
  Rename: { running: "tool.rename_running", done: "tool.rename_done" },
  Read: { running: "tool.read_running", done: "tool.read_done" },
  Write: { running: "tool.write_running", done: "tool.write_done" },
  Edit: { running: "tool.edit_running", done: "tool.edit_done" },
  NotebookEdit: { running: "tool.edit_running", done: "tool.edit_done" },
  Delete: { running: "tool.delete_running", done: "tool.delete_done" },
  DeleteDir: { running: "tool.delete_dir_running", done: "tool.delete_dir_done" },
  Move: { running: "tool.move_running", done: "tool.move_done" },
  Send: { running: "tool.send_running", done: "tool.send_done" },
  ComputerObserve: { running: "tool.computer_observe_running", done: "tool.computer_observe_done" },
  ComputerAct: { running: "tool.computer_act_running", done: "tool.computer_act_done" },
  ComputerWindow: { running: "tool.computer_window_running", done: "tool.computer_window_done" },
  verify_process: { running: "tool.verify_process_running", done: "tool.verify_process_done" },
  verify_browser: { running: "tool.verify_browser_running", done: "tool.verify_browser_done" },
  verify_http: { running: "tool.verify_http_running", done: "tool.verify_http_done" },
  verify_exec: { running: "tool.verify_exec_running", done: "tool.verify_exec_done" },
};

/** System tools whose live status always uses the friendly dictionary caption rather than raw target/tool. */
const SYSTEM_CAPTION_TOOLS = new Set(["ExitPlanMode", "TodoWrite", "AskUser", "SetTitle", "SendText"]);

/** System tools that transition into dedicated feed cards and should not inflate "called N tools". */
const FEED_BACKED_TOOLS = new Set(["ExitPlanMode", "TodoWrite", "AskUser"]);

/** Returns the live status label for the latest active system tool in `rows`, if any. */
export function liveSystemStatus(rows: ActionRow[]): string | null {
  for (let i = rows.length - 1; i >= 0; i -= 1) {
    const row = rows[i];
    if (row.state === "running" && FEED_BACKED_TOOLS.has(row.tool)) {
      const entry = TOOL_STATUS_KEYS[row.tool];
      if (entry) return t(entry.running);
    }
  }
  return null;
}

function sendBatchCount(row: ActionRow): number {
  if (
    row.tool !== "Send" ||
    typeof row.input !== "object" ||
    row.input === null ||
    !Array.isArray((row.input as Record<string, unknown>).files)
  ) {
    return 0;
  }
  return ((row.input as Record<string, unknown>).files as unknown[]).length;
}

/**
 * Returns a present-tense status label for the latest running action in `rows`,
 * used in the group header when no actions have finished yet.
 */
export function liveWorkStatus(rows: ActionRow[]): string | null {
  const all = flatRows(rows);
  for (let i = all.length - 1; i >= 0; i -= 1) {
    const row = all[i];
    if (row.state !== "running") continue;
    if (FEED_BACKED_TOOLS.has(row.tool)) {
      const entry = TOOL_STATUS_KEYS[row.tool];
      if (entry) return t(entry.running);
    }
    if (row.tool === "Move") {
      const pair = movePaths(row);
      if (pair) return t("act.moving", { from: baseName(pair.from), to: baseName(pair.to) });
      return t("tool.move_running");
    }
    const batch = sendBatchCount(row);
    if (batch > 1) return tp("sent.sending_many", batch);
    const image = isImageRead(row);
    const form: Key | undefined = image ? "act.analyzing_image" : FILE_TOOLS[row.tool];
    const name = fileName(row);
    if (form && name) return t(form, { name });
    if (row.tool === "WebSearch" && row.target) {
      return t("tool.web_search_query", { query: row.target });
    }
    if (row.tool === "WebFetch" && row.target) {
      return t("tool.web_fetch_url", { url: row.target });
    }
    const entry = TOOL_STATUS_KEYS[row.tool];
    if (entry) return t(entry.running);
    if (row.description) return row.description;
    return t("act.running");
  }
  return null;
}

/**
 * A directory has no `FileFact`: its row is one action over many files, and
 * a fact names one. The caption comes from the tool and the path, the count
 * from how many files went (§5.5).
 */
const DIRECTORY_TOOL = "DeleteDir";

/** Placeholder substituted for the file name: a character that does not appear in text. */
const MARK = "\0";

/**
 * Whether this row is reading an image file (`Read` on an image, or legacy
 * `ReadImage`). Completed calls rely on byte-verified `meta.pictures`; running
 * and failed calls fall back to the path extension.
 */
export function isImageRead(row: ActionRow): boolean {
  if (row.tool === "ReadImage") return true;
  if (row.tool !== "Read") return false;
  if (row.state === "done") {
    if ((row.meta?.pictures?.length ?? 0) > 0) return true;
    return row.target !== null && isImagePath(row.target) && parseRead(row.output) === null;
  }
  return row.target !== null && isImagePath(row.target);
}

function readTarget(row: ActionRow): string | null {
  if ((row.tool === "Read" || row.tool === "ReadImage") && row.meta?.pictures?.length) {
    return row.meta.pictures[0];
  }
  return (row.target && row.target.trim() !== "" ? row.target : null) ?? inputPath(row);
}

function positiveInt(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) && value >= 1
    ? Math.floor(value)
    : null;
}

function formatLineSpan(from: number, to: number): string {
  return from === to ? String(from) : `${from}–${to}`;
}

const SHOWING_LINES = /\[showing lines (\d+)[–-](\d+) of (\d+)\]/;

/**
 * Returns a compact line range (e.g. `565–594`) for partial `Read` calls,
 * or `null` when the whole file was read or no range is known.
 */
export function readRange(row: ActionRow): string | null {
  if (row.tool !== "Read" || isImageRead(row)) return null;
  const input = typeof row.input === "object" && row.input !== null
    ? (row.input as Record<string, unknown>)
    : null;
  const offset = input ? positiveInt(input.offset) : null;
  const limit = input ? positiveInt(input.limit) : null;

  if (row.state === "running") {
    if (offset !== null && limit !== null) {
      return formatLineSpan(offset, offset + limit - 1);
    }
    if (offset !== null && offset > 1) return `${offset}…`;
    if (limit !== null) return formatLineSpan(1, limit);
    return null;
  }

  if (row.state !== "done") return null;

  const marker = SHOWING_LINES.exec(row.output);
  if (marker) {
    const from = Number(marker[1]);
    const to = Number(marker[2]);
    const total = Number(marker[3]);
    if (from > 1 || to < total) return formatLineSpan(from, to);
    return null;
  }

  const parsed = parseRead(row.output);
  const total = row.meta?.items ?? null;
  if (parsed && parsed.lines.length > 0) {
    const first = parsed.lines[0].newLine;
    const last = parsed.lines[parsed.lines.length - 1].newLine;
    if (first !== null && last !== null) {
      if (first > 1 || Boolean(row.meta?.truncated) || (total !== null && last < total)) {
        return formatLineSpan(first, last);
      }
      return null;
    }
  }

  if (offset !== null || limit !== null) {
    const start = offset ?? 1;
    if (limit !== null) {
      const rawEnd = start + limit - 1;
      const end = total !== null ? Math.min(rawEnd, total) : rawEnd;
      if (start === 1 && total !== null && end >= total && !row.meta?.truncated) {
        return null;
      }
      return formatLineSpan(start, Math.max(start, end));
    }
    if (start > 1) {
      if (total !== null && total >= start) return formatLineSpan(start, total);
      return `${start}…`;
    }
  }
  return null;
}

/**
 * A row about one file: a write, an edit, a deletion, a move, a read. Such a
 * row is laid out its own way (`ActionRow`): the counters and the caret stand
 * right after the name, not at the far edge.
 */
export function isFileRow(row: ActionRow): boolean {
  return row.fact !== null || (row.tool in FILE_TOOLS && readTarget(row) !== null);
}

/**
 * The path the file panel opens from this row, or `null` when there is no
 * file to show: a directory, or a file the action never got to.
 */
export function filePath(row: ActionRow): string | null {
  if (row.fact) return row.fact.path;
  if ((row.tool === "Read" || row.tool === "ReadImage") && row.state === "done") {
    return readTarget(row);
  }
  return null;
}

/** Action row caption. The file name inside it uses weight 600 (§5.4). */
export function caption(
  row: ActionRow,
  onOpenFile?: (path: string) => void,
  displayName?: string,
): ReactNode {
  const namedFailure = (status: ReactNode) => displayName ? (
    <><span className="row-name">{displayName}</span>{" · "}{status}</>
  ) : status;
  switch (row.state) {
    // §5.5: a stopped call is a human decision like a permission denial,
    // but worded differently. Stopping carries no reason: the person clicked
    // Stop rather than writing why.
    case "stopped":
      return namedFailure(<span className="row-verb-fail">{t("act.stopped")}</span>);

    case "denied":
      return namedFailure(
        <span className="row-verb-fail">
          {row.message
            ? t("act.denied_why", { reason: row.message })
            : t("act.denied")}
        </span>
      );

    case "rejected":
      // §5.9: a triggered safeguard is not a crash; its verb uses the accent color.
      return namedFailure(withVerb("act.rejected", "reason", row.message ?? "", "row-verb-refused"));

    case "failed":
      return row.message === null ? namedFailure(failure(row)) : failure(row, displayName);

    case "running":
      return present(row, onOpenFile, displayName);

    default:
      return past(row, onOpenFile, displayName);
  }
}

function commandText(row: ActionRow): string | null {
  const raw = (row.target && row.target.trim() !== "" ? row.target : null)
    ?? (typeof row.input === "object" && row.input !== null
      ? ((row.input as Record<string, unknown>).command ?? (row.input as Record<string, unknown>).cmd)
      : null);
  if (typeof raw !== "string") return null;
  const singleLine = raw.replace(/\s+/g, " ").trim();
  return singleLine === "" ? null : singleLine;
}

function movePaths(row: ActionRow): { from: string; to: string } | null {
  if (typeof row.input !== "object" || row.input === null) return null;
  const obj = row.input as Record<string, unknown>;
  const from = typeof obj.from === "string" && obj.from.trim() !== "" ? obj.from.trim() : null;
  const to = typeof obj.to === "string" && obj.to.trim() !== "" ? obj.to.trim() : null;
  return from && to ? { from, to } : null;
}

function failure(row: ActionRow, displayName?: string): ReactNode {
  // Turn cancellation arrives without a message: unfinished tools show "cancelled".
  if (row.message === null) {
    return <span className="row-dim">{t("act.cancelled")}</span>;
  }
  const name = displayName ?? fileName(row);
  if (name) {
    const key: Key =
      row.tool === "Read" || row.tool === "ReadImage" ? "act.read_failed" : "act.edit_failed";
    return withVerb(key, "name", name, "row-verb-fail");
  }
  if (row.tool === "Bash") {
    const cmd = commandText(row);
    if (cmd) {
      return withVerbNode(
        "act.command_failed",
        "command",
        <span className="mono-target">{cmd}</span>,
        "row-verb-fail",
      );
    }
  }
  if (row.target && row.target.trim() !== "") {
    return (
      <>
        <span className="row-verb-fail">{t("act.failed")}</span>
        {" · "}
        <span className="mono-target">{row.target}</span>
      </>
    );
  }
  return <span className="row-verb-fail">{t("act.failed")}</span>;
}

function present(row: ActionRow, onOpenFile?: (path: string) => void, displayName?: string): ReactNode {
  if (row.tool === "Move") {
    const pair = movePaths(row);
    if (pair) {
      return t("act.moving", { from: baseName(pair.from), to: baseName(pair.to) });
    }
    return <span className="row-verb">{t("tool.move_running")}</span>;
  }
  const batch = sendBatchCount(row);
  if (batch > 1) return <span className="row-verb">{tp("sent.sending_many", batch)}</span>;
  const image = isImageRead(row);
  const form: Key | undefined = image ? "act.analyzing_image" : FILE_TOOLS[row.tool];
  const name = displayName ?? fileName(row);
  if (form && name) {
    const range = readRange(row);
    return withName(
      form,
      name,
      onOpenFile,
      filePath(row) ?? undefined,
      image,
      range ? <span className="row-range">{range}</span> : undefined,
    );
  }

  const toolStatus = TOOL_STATUS_KEYS[row.tool];
  if (SYSTEM_CAPTION_TOOLS.has(row.tool) && toolStatus) {
    return <span className="row-verb">{t(toolStatus.running)}</span>;
  }

  // The model writes its caption in the past tense (§5.4.1). Rewriting its
  // words into the present tense would invent text for it, so show as-is.
  if (row.description) return row.description;
  if (row.tool === "WebSearch" && row.target) {
    return <span className="row-verb">{t("tool.web_search_query", { query: row.target })}</span>;
  }
  if (row.tool === "WebFetch" && row.target) {
    return <span className="row-verb">{t("tool.web_fetch_url", { url: row.target })}</span>;
  }
  if (row.target) return <span className="mono-target">{row.target}</span>;
  if (toolStatus) return <span className="row-verb">{t(toolStatus.running)}</span>;
  return <span className="mono-target">{row.tool}</span>;
}

function past(row: ActionRow, onOpenFile?: (path: string) => void, displayName?: string): ReactNode {
  if (row.tool === "Send") {
    const batch = sendBatchCount(row);
    if (batch > 1) return <span className="row-verb">{tp("sent.sent_many", batch)}</span>;
    if (row.target) return withName("sent.sent", baseName(row.target));
  }
  const fact = row.fact;
  if (fact) {
    if (fact.kind === "moved" && fact.movedFrom) {
      return t("act.moved", {
        from: baseName(fact.movedFrom),
        to: displayName ?? baseName(fact.path),
      });
    }
    const key: Key =
      fact.kind === "created"
        ? "act.created"
        : fact.kind === "deleted"
          ? "act.deleted"
          : "act.modified";
    return withName(key, displayName ?? baseName(fact.path), onOpenFile, fact.path);
  }
  // Not clickable: the file panel shows a file, and this was a directory.
  if (row.tool === DIRECTORY_TOOL && row.target) {
    return withName("act.deleted_dir", baseName(row.target));
  }
  const target = readTarget(row);
  if ((row.tool === "Read" || row.tool === "ReadImage") && target) {
    const image = isImageRead(row);
    const range = readRange(row);
    return withName(
      image ? "act.analyzed_image" : "act.read",
      displayName ?? baseName(target),
      onOpenFile,
      target,
      image,
      range ? <span className="row-range">{range}</span> : undefined,
    );
  }

  const toolStatus = TOOL_STATUS_KEYS[row.tool];
  if (SYSTEM_CAPTION_TOOLS.has(row.tool) && toolStatus) {
    return <span className="row-verb">{t(toolStatus.done)}</span>;
  }
  if (row.description) return row.description;
  if (row.target) return <span className="mono-target">{row.target}</span>;
  if (toolStatus) return <span className="row-verb">{t(toolStatus.done)}</span>;
  return <span className="mono-target">{row.tool}</span>;
}

/**
 * Places the file name into `{name}` and emphasizes it.
 *
 * Uses a placeholder rather than concatenating two strings: the dictionary
 * decides where the name sits in the sentence, since another language may put
 * it first.
 *
 * Surrounding words are muted: the file name is what is scanned in the row,
 * while "created" or "read" is already conveyed by the sign on the left.
 */
function withName(
  key: Key,
  name: string,
  onOpenFile?: (path: string) => void,
  path?: string,
  imageIcon = false,
  suffix?: ReactNode,
): ReactNode {
  const [head, ...tail] = t(key, { name: MARK }).split(MARK);
  const rest = tail.join(MARK);
  const words = (text: string) => text && <span className="row-verb">{text}</span>;
  const icon = imageIcon ? (
    <ImageIcon size={15} className="row-image-icon" aria-hidden="true" />
  ) : null;
  const label = imageIcon ? <span className="row-name-label">{name}</span> : name;
  if (onOpenFile === undefined || path === undefined) {
    return (
      <>
        {words(head)}
        <span className={imageIcon ? "row-name row-name-image" : "row-name"}>
          {icon}
          {label}
        </span>
        {suffix}
        {words(rest)}
      </>
    );
  }
  // §1.1: clicking the file name opens the file panel. A span rather than a
  // button because the row header is already a button and nested interactive
  // controls are invalid HTML, so the file panel opens by pointer click only.
  return (
    <>
      {words(head)}
      <span
        className={imageIcon ? "row-name row-name-open row-name-image" : "row-name row-name-open"}
        title={plainPath(path)}
        onClick={(event) => {
          event.stopPropagation();
          onOpenFile(path);
        }}
      >
        {icon}
        {label}
      </span>
      {suffix}
      {words(rest)}
    </>
  );
}

/**
 * Styles the verb while keeping the interpolated value plain (§5.4, §5.9).
 *
 * Uses the same placeholder trick as file names: verb position belongs to the
 * dictionary and may follow the value in another language.
 */
function withVerb(
  key: Key,
  slot: string,
  value: string,
  className: string,
): ReactNode {
  return withVerbNode(key, slot, value, className);
}

function withVerbNode(
  key: Key,
  slot: string,
  value: ReactNode,
  className: string,
): ReactNode {
  const [head, ...tail] = t(key, { [slot]: MARK }).split(MARK);
  const rest = tail.join(MARK);
  return (
    <>
      {head && <span className={className}>{head}</span>}
      {value}
      {rest && <span className={className}>{rest}</span>}
    </>
  );
}

function fileName(row: ActionRow): string | null {
  if (row.fact) return baseName(row.fact.path);
  const target = readTarget(row);
  if (row.tool in FILE_TOOLS && target) return baseName(target);
  return null;
}

/** Row diff counters: `+124 −0` (§5.5). */
export function rowCounts(row: ActionRow): { added: number; removed: number } | null {
  if (row.fact) return { added: row.fact.added, removed: row.fact.removed };
  // A rename counts what it did to all its files together.
  const files = fileChildren(row);
  if (files.length === 0) return null;
  return files.reduce(
    (sum, child) => ({
      added: sum.added + (child.fact?.added ?? 0),
      removed: sum.removed + (child.fact?.removed ?? 0),
    }),
    { added: 0, removed: 0 },
  );
}

/** The file rows under a call that changed many files; empty for any other row. */
export function fileChildren(row: ActionRow): ActionRow[] {
  return MULTI_FILE_TOOLS.has(row.tool) ? row.children : [];
}

/** How many files a deleted directory took with it — its counter in §5.5. */
export function rowFiles(row: ActionRow): number | null {
  const files = fileChildren(row);
  if (files.length > 0) return files.length;
  if (row.tool !== DIRECTORY_TOOL || row.state !== "done") return null;
  return row.meta?.items ?? null;
}

/** How many web sources a completed `WebSearch` call returned. */
export function rowSources(row: ActionRow): number | null {
  if (row.tool !== "WebSearch" || row.state !== "done") return null;
  return row.meta?.items ?? null;
}

// --- §5.4 group summary -----------------------------------------------------

type Bucket = {
  /** Form with noun: e.g. "created 7 files". */
  full: PluralBase;
  /** Form without noun: e.g. "modified 1". `null` for non-file categories. */
  bare: PluralBase | null;
  count: number;
  failed: number;
};

/** One summary category: e.g. "modified 2" plus its own "(1 failed)" note. */
export type SummaryPart = {
  text: string;
  /** Failure note after this category; styled with `--err` (§5.4). */
  failedNote: string | null;
};

export type Summary = {
  parts: SummaryPart[];
  failed: number;
  added: number;
  removed: number;
};

/**
 * Builds the group summary by category: created files, modified, deleted, read,
 * commands run, and tool calls. Categories with zero items are omitted.
 *
 * Moves count as modifications: §5.4 lists five categories without a separate
 * move category, and a moved file is a modified file.
 *
 * Subagent actions count alongside top-level ones: the summary describes what
 * happened to the project, and a file created by a subagent was still created.
 */
export function summary(rows: ActionRow[]): Summary {
  const buckets: Bucket[] = [
    { full: "group.created.with", bare: "group.created.bare", count: 0, failed: 0 },
    { full: "group.modified.with", bare: "group.modified.bare", count: 0, failed: 0 },
    { full: "group.deleted.with", bare: "group.deleted.bare", count: 0, failed: 0 },
    { full: "group.read.with", bare: null, count: 0, failed: 0 },
    { full: "group.commands", bare: null, count: 0, failed: 0 },
    { full: "group.tools", bare: null, count: 0, failed: 0 },
  ];
  const [created, modified, deleted, reads, commands, tools] = buckets;
  const seenFiles = new Map<Bucket, Set<string>>();

  let added = 0;
  let removed = 0;
  let failed = 0;

  for (const row of flatRows(rows)) {
    // Running/pending actions have not happened yet and must not inflate
    // completed counters in the group header.
    if (row.state === "running") continue;
    const bad = actionFailed(row);
    // System tools that render their own UI block don't count under generic tool calls unless they failed.
    if (!bad && FEED_BACKED_TOOLS.has(row.tool)) continue;
    // A rename that changed files is counted by its files, the rows under it.
    if (!bad && fileChildren(row).length > 0) continue;
    if (bad) failed += 1;

    // Failed/denied deletions did not delete files and count as unsuccessful tools.
    if ((row.tool === "Delete" || row.tool === DIRECTORY_TOOL) && row.state !== "done") {
      if (bad) {
        tools.count += 1;
        tools.failed += 1;
      }
      continue;
    }

    // Classify by fact when present; otherwise by tool — a failed edit is still
    // an edit and does not belong under generic tool calls.
    const bucket = row.fact
      ? row.fact.kind === "created"
        ? created
        : row.fact.kind === "deleted"
          ? deleted
          : modified
      : row.tool === "Write"
        ? created
        : row.tool === "Edit" ||
            row.tool === "Move" ||
            row.tool === "NotebookEdit" ||
            MULTI_FILE_TOOLS.has(row.tool)
          ? modified
          : row.tool === "Delete" || row.tool === DIRECTORY_TOOL
            ? deleted
            : row.tool === "Read" || row.tool === "ReadImage"
              ? reads
              : row.tool === "Bash"
                ? commands
                : tools;

    // A deleted directory counts the files it took: "deleted 14 files" is
    // what happened, and "deleted 1" would not be.
    const path =
      row.fact?.path ??
      (row.tool === "Read" || row.tool === "ReadImage" ? readTarget(row) : null);
    if (path && row.state === "done") {
      const seen = seenFiles.get(bucket) ?? new Set<string>();
      const key = pathKey(path);
      if (!seen.has(key)) bucket.count += 1;
      seen.add(key);
      seenFiles.set(bucket, seen);
    } else {
      bucket.count += rowFiles(row) ?? 1;
    }
    if (bad) bucket.failed += 1;
    if (row.fact) {
      added += row.fact.added;
      removed += row.fact.removed;
    }
  }

  // Only the first file category carries the noun; subsequent ones omit it
  // (§5.4: "Created 7 files, modified 1, ran 9 commands").
  let nounSpent = false;
  const parts: SummaryPart[] = [];
  for (const bucket of buckets) {
    if (bucket.count === 0) continue;

    const base = bucket.bare && nounSpent ? bucket.bare : bucket.full;
    if (bucket.bare) nounSpent = true;

    const text = tp(base, bucket.count);
    parts.push({
      // Only the first category is capitalized.
      text: parts.length === 0 ? capitalize(text) : text,
      // Failures are appended in parentheses after their own category (§5.4).
      failedNote:
        bucket.failed > 0 ? ` (${tp("group.failed", bucket.failed)})` : null,
    });
  }

  return { parts, failed, added, removed };
}
