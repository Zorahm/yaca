/**
 * Pure subagent side-chat state derived from the session's `AgentEvent` stream.
 *
 * Each persistent subagent (`SubagentId`) accumulates a chronological chat of:
 * - "Message from lead agent" bubbles (`lead`)
 * - streamed reasoning (`reasoning`) and assistant replies (`agent`)
 * - tool call rows (`actions`) attached via `ToolCallStarted.parent`
 * - error / stopped outcomes when a turn fails or is cancelled
 *
 * Older journals written before `SubagentMessage` existed are synthesized on
 * demand from legacy `Task` rows so every session can be watched in the same
 * side chat.
 */

import type { ActionRow, ActionState, Feed } from "./feed";
import type { FileDiff } from "./bindings/FileDiff";
import type { FileFact } from "./bindings/FileFact";
import type { TokenCounts } from "./bindings/TokenCounts";
import type { ToolMeta } from "./bindings/ToolMeta";
import { agentPrompt, agentsOf } from "./agents";

export type SubagentBlock =
  | { kind: "lead"; key: string; callId: string; text: string; at: number }
  | { kind: "agent"; key: string; blockId: string; text: string }
  | { kind: "reasoning"; key: string; blockId: string; text: string }
  | { kind: "actions"; key: string; rows: ActionRow[] }
  | { kind: "error"; key: string; message: string }
  | { kind: "stopped"; key: string };

export type SubagentThread = {
  /** Persistent `SubagentId` (or legacy `Task` `callId` for old journals). */
  id: string;
  /** Optional named agent from `.yaca/agents` / user / plugin catalogs. */
  agent: string | null;
  /** Display title from the opening `Task` caption or prompt. */
  title: string;
  /** Every `Task` call belonging to this conversation, in chronological order. */
  callIds: string[];
  /** Chronological chat blocks for this subagent. */
  blocks: SubagentBlock[];
  /** Currently running `Task` call, or `null` when idle. */
  activeCallId: string | null;
  /** Epoch ms when the active turn started, for the live timer. */
  turnStartedAt: number | null;
  /** State of the latest `Task` call in this conversation. */
  state: ActionState;
  /** Failure/cancellation message of the latest `Task` call, if any. */
  message: string | null;
  /** Per-call token usage so totals across multiple turns never double-count. */
  usageByCall: Record<string, TokenCounts>;
  /** Total completed duration across turns in this conversation. */
  durationMs: number;
};

export type SubagentState = {
  threads: Record<string, SubagentThread>;
  order: string[];
  /** Maps `Task` `callId` -> `SubagentId`. */
  byCall: Record<string, string>;
  /** Maps child tool `callId` -> `SubagentId`. */
  childOwner: Record<string, string>;
};

export const emptySubagentState: SubagentState = {
  threads: {},
  order: [],
  byCall: {},
  childOwner: {},
};

let subSeq = 0;
function subKey(prefix: string): string {
  subSeq += 1;
  return `${prefix}_${subSeq}`;
}

function updateThread(
  state: SubagentState,
  id: string,
  change: (thread: SubagentThread) => SubagentThread,
): SubagentState {
  const existing = state.threads[id];
  if (!existing) return state;
  return {
    ...state,
    threads: {
      ...state.threads,
      [id]: change(existing),
    },
  };
}

export function applySubagentMessage(
  state: SubagentState,
  event: {
    subagentId: string;
    callId: string;
    agent: string | null;
    title: string | null;
    text: string;
    at: number;
  },
): SubagentState {
  const existing = state.threads[event.subagentId];
  const fallbackTitle =
    event.title?.trim() ||
    event.text
      .split("\n")
      .find((line) => line.trim())
      ?.trim() ||
    "";
  const leadBlock: SubagentBlock = {
    kind: "lead",
    key: subKey("sublead"),
    callId: event.callId,
    text: event.text,
    at: event.at,
  };
  const thread: SubagentThread = existing
    ? {
        ...existing,
        title: existing.title || fallbackTitle,
        agent: existing.agent ?? event.agent,
        callIds: existing.callIds.includes(event.callId)
          ? existing.callIds
          : [...existing.callIds, event.callId],
        blocks: [...existing.blocks, leadBlock],
        activeCallId: event.callId,
        turnStartedAt: event.at > 0 ? event.at : existing.turnStartedAt,
        state: "running",
        message: null,
      }
    : {
        id: event.subagentId,
        agent: event.agent,
        title: fallbackTitle,
        callIds: [event.callId],
        blocks: [leadBlock],
        activeCallId: event.callId,
        turnStartedAt: event.at > 0 ? event.at : null,
        state: "running",
        message: null,
        usageByCall: {},
        durationMs: 0,
      };
  return {
    threads: { ...state.threads, [event.subagentId]: thread },
    order: existing ? state.order : [...state.order, event.subagentId],
    byCall: { ...state.byCall, [event.callId]: event.subagentId },
    childOwner: state.childOwner,
  };
}

export function applySubagentTextDelta(
  state: SubagentState,
  event: { subagentId: string; blockId: string; text: string },
): SubagentState {
  return updateThread(state, event.subagentId, (thread) => {
    const blocks = thread.blocks.slice();
    const last = blocks[blocks.length - 1];
    if (last && last.kind === "agent" && last.blockId === event.blockId) {
      blocks[blocks.length - 1] = { ...last, text: last.text + event.text };
    } else {
      blocks.push({
        kind: "agent",
        key: subKey("subtxt"),
        blockId: event.blockId,
        text: event.text,
      });
    }
    return { ...thread, blocks };
  });
}

export function applySubagentThinkingDelta(
  state: SubagentState,
  event: { subagentId: string; blockId: string; text: string },
): SubagentState {
  return updateThread(state, event.subagentId, (thread) => {
    const blocks = thread.blocks.slice();
    const last = blocks[blocks.length - 1];
    if (last && last.kind === "reasoning" && last.blockId === event.blockId) {
      blocks[blocks.length - 1] = { ...last, text: last.text + event.text };
    } else {
      blocks.push({
        kind: "reasoning",
        key: subKey("subthk"),
        blockId: event.blockId,
        text: event.text,
      });
    }
    return { ...thread, blocks };
  });
}

export function applySubagentUsage(
  state: SubagentState,
  callId: string,
  tokens: TokenCounts,
): SubagentState {
  const subId = state.byCall[callId];
  if (!subId) return state;
  return updateThread(state, subId, (thread) => ({
    ...thread,
    usageByCall: { ...thread.usageByCall, [callId]: tokens },
  }));
}

export function applySubagentToolStart(
  state: SubagentState,
  parentCallId: string,
  row: ActionRow,
): SubagentState {
  const subId = state.byCall[parentCallId];
  if (!subId) return state;
  const next = updateThread(state, subId, (thread) => {
    const blocks = thread.blocks.slice();
    if (patchBlockRows(blocks, row.callId, (old) => ({ ...old, ...row, children: old.children }))) {
      return { ...thread, blocks };
    }
    const last = blocks[blocks.length - 1];
    if (last && last.kind === "actions") {
      blocks[blocks.length - 1] = { ...last, rows: [...last.rows, row] };
    } else {
      blocks.push({ kind: "actions", key: subKey("subacts"), rows: [row] });
    }
    return { ...thread, blocks };
  });
  return {
    ...next,
    childOwner:
      next.childOwner[row.callId] === subId
        ? next.childOwner
        : { ...next.childOwner, [row.callId]: subId },
  };
}

export function applySubagentToolPatch(
  state: SubagentState,
  callId: string,
  change: (row: ActionRow) => ActionRow,
): SubagentState {
  const subId = state.childOwner[callId];
  if (!subId) return state;
  return updateThread(state, subId, (thread) => {
    const blocks = thread.blocks.slice();
    if (!patchBlockRows(blocks, callId, change)) return thread;
    return { ...thread, blocks };
  });
}

export function applySubagentFileChanged(
  state: SubagentState,
  callId: string,
  fact: FileFact,
  diff: FileDiff,
  multiFileTools: ReadonlySet<string>,
): SubagentState {
  return applySubagentToolPatch(state, callId, (row) =>
    multiFileTools.has(row.tool)
      ? { ...row, children: withSubFile(row, fact, diff) }
      : { ...row, fact, diff },
  );
}

export function applySubagentCallFinished(
  state: SubagentState,
  callId: string,
  meta: ToolMeta,
): SubagentState {
  const subId = state.byCall[callId];
  if (!subId) return state;
  return updateThread(state, subId, (thread) => ({
    ...thread,
    blocks: cancelRunningBlocks(thread.blocks, true),
    activeCallId: thread.activeCallId === callId ? null : thread.activeCallId,
    turnStartedAt: thread.activeCallId === callId ? null : thread.turnStartedAt,
    state: "done",
    message: null,
    durationMs: thread.durationMs + meta.durationMs,
  }));
}

export function applySubagentCallEnded(
  state: SubagentState,
  callId: string,
  endState: Exclude<ActionState, "running" | "done">,
  message: string | null,
): SubagentState {
  const subId = state.byCall[callId];
  if (!subId) return state;
  return updateThread(state, subId, (thread) => {
    const blocks = cancelRunningBlocks(thread.blocks, true);
    if (endState === "stopped") {
      blocks.push({ kind: "stopped", key: subKey("substop") });
    } else if (message) {
      blocks.push({ kind: "error", key: subKey("suberr"), message });
    }
    return {
      ...thread,
      blocks,
      activeCallId: thread.activeCallId === callId ? null : thread.activeCallId,
      turnStartedAt: thread.activeCallId === callId ? null : thread.turnStartedAt,
      state: endState,
      message,
    };
  });
}

export function cancelSubagentState(state: SubagentState, preparingOnly = false): SubagentState {
  let changed = false;
  const threads: Record<string, SubagentThread> = { ...state.threads };
  for (const id of state.order) {
    const thread = threads[id];
    if (!thread) continue;
    const blocks = cancelRunningBlocks(thread.blocks, preparingOnly);
    const stopThread = !preparingOnly && thread.state === "running";
    if (blocks !== thread.blocks || stopThread) {
      changed = true;
      threads[id] = {
        ...thread,
        blocks: stopThread ? [...blocks, { kind: "stopped", key: subKey("substop") }] : blocks,
        ...(stopThread
          ? { state: "stopped" as const, activeCallId: null, turnStartedAt: null }
          : {}),
      };
    }
  }
  return changed ? { ...state, threads } : state;
}

function patchBlockRows(
  blocks: SubagentBlock[],
  callId: string,
  change: (row: ActionRow) => ActionRow,
): boolean {
  for (let i = blocks.length - 1; i >= 0; i -= 1) {
    const block = blocks[i];
    if (block.kind !== "actions") continue;
    const rows = patchRows(block.rows, callId, change);
    if (rows === null) continue;
    blocks[i] = { ...block, rows };
    return true;
  }
  return false;
}

function patchRows(
  rows: ActionRow[],
  callId: string,
  change: (row: ActionRow) => ActionRow,
): ActionRow[] | null {
  for (let i = rows.length - 1; i >= 0; i -= 1) {
    const row = rows[i];
    let next: ActionRow | null = null;
    if (row.callId === callId) {
      next = change(row);
    } else if (row.children.length > 0) {
      const children = patchRows(row.children, callId, change);
      if (children !== null) next = { ...row, children };
    }
    if (next === null) continue;
    const out = rows.slice();
    out[i] = next;
    return out;
  }
  return null;
}

function hasRunningRow(rows: ActionRow[], preparingOnly: boolean): boolean {
  return rows.some(
    (r) =>
      (r.state === "running" && (!preparingOnly || r.preparing)) ||
      hasRunningRow(r.children, preparingOnly),
  );
}

function cancelRunningBlocks(blocks: SubagentBlock[], preparingOnly: boolean): SubagentBlock[] {
  let changed = false;
  const out = blocks.map((block) => {
    if (block.kind !== "actions") return block;
    if (!hasRunningRow(block.rows, preparingOnly)) {
      return block;
    }
    changed = true;
    return { ...block, rows: block.rows.map((r) => cancelRow(r, preparingOnly)) };
  });
  return changed ? out : blocks;
}

function cancelRow(row: ActionRow, preparingOnly: boolean): ActionRow {
  return {
    ...row,
    ...(row.state === "running" && (!preparingOnly || row.preparing)
      ? { state: "failed" as const, message: null, preparing: false }
      : {}),
    children: row.children.map((c) => cancelRow(c, preparingOnly)),
  };
}

function withSubFile(row: ActionRow, fact: FileFact, diff: FileDiff): ActionRow[] {
  const file: ActionRow = {
    callId: `${row.callId}#${fact.path}`,
    tool: "Edit",
    description: null,
    target: fact.path,
    input: null,
    state: "done",
    message: null,
    meta: null,
    output: "",
    fact,
    diff,
    children: [],
    tokens: null,
  };
  const at = row.children.findIndex((child) => child.fact?.path === fact.path);
  if (at === -1) return [...row.children, file];
  const children = row.children.slice();
  children[at] = file;
  return children;
}

/** Synthesizes a read-only thread for legacy `Task` rows recorded before `SubagentMessage`. */
function legacyThread(row: ActionRow): SubagentThread {
  const prompt = agentPrompt(row);
  const title =
    row.description?.trim() ||
    prompt
      .split("\n")
      .find((line) => line.trim())
      ?.trim() ||
    "";
  const input =
    typeof row.input === "object" && row.input !== null
      ? (row.input as Record<string, unknown>)
      : {};
  const agent = typeof input.agent === "string" && input.agent.trim() ? input.agent.trim() : null;
  const blocks: SubagentBlock[] = [];
  if (prompt) {
    blocks.push({ kind: "lead", key: `legacy_lead_${row.callId}`, callId: row.callId, text: prompt, at: 0 });
  }
  if (row.children.length > 0) {
    blocks.push({ kind: "actions", key: `legacy_acts_${row.callId}`, rows: row.children });
  }
  if (row.state === "done" && row.output.trim()) {
    blocks.push({ kind: "agent", key: `legacy_out_${row.callId}`, blockId: row.callId, text: row.output });
  } else if (row.state === "stopped") {
    blocks.push({ kind: "stopped", key: `legacy_stop_${row.callId}` });
  } else if (row.state !== "running" && row.state !== "done" && row.message) {
    blocks.push({ kind: "error", key: `legacy_err_${row.callId}`, message: row.message });
  }
  return {
    id: row.callId,
    agent,
    title,
    callIds: [row.callId],
    blocks,
    activeCallId: row.state === "running" ? row.callId : null,
    turnStartedAt: null,
    state: row.state,
    message: row.message,
    usageByCall: row.tokens ? { [row.callId]: row.tokens } : {},
    durationMs: row.meta?.durationMs ?? 0,
  };
}

/** Every subagent conversation in this feed (new persistent threads plus legacy `Task` rows). */
export function subagentThreadsOf(feed: Feed): SubagentThread[] {
  const out: SubagentThread[] = [];
  const seen = new Set<string>();
  for (const id of feed.subagents.order) {
    const thread = feed.subagents.threads[id];
    if (!thread) continue;
    out.push(thread);
    for (const cid of thread.callIds) seen.add(cid);
  }
  for (const row of agentsOf(feed)) {
    if (seen.has(row.callId)) continue;
    out.push(legacyThread(row));
  }
  return out;
}

/** Resolves a `Task` call id (or `SubagentId`) to its thread id in `feed`. */
export function subagentIdForCall(feed: Feed, callOrSubId: string): string | null {
  if (feed.subagents.threads[callOrSubId]) return callOrSubId;
  const mapped = feed.subagents.byCall[callOrSubId];
  if (mapped && feed.subagents.threads[mapped]) return mapped;
  if (agentsOf(feed).some((row) => row.callId === callOrSubId)) return callOrSubId;
  return null;
}

/** Resolves a `SubagentThread` by its id (persistent or legacy `Task` `callId`). */
export function subagentThreadById(feed: Feed, id: string): SubagentThread | null {
  const live = feed.subagents.threads[id];
  if (live) return live;
  const mapped = feed.subagents.byCall[id];
  if (mapped && feed.subagents.threads[mapped]) return feed.subagents.threads[mapped];
  const row = agentsOf(feed).find((r) => r.callId === id);
  return row ? legacyThread(row) : null;
}

/** Total tokens spent across all turns of a subagent conversation. */
export function subagentThreadTokens(thread: SubagentThread): number | null {
  const entries = Object.values(thread.usageByCall);
  if (entries.length === 0) return null;
  let total = 0;
  for (const spent of entries) {
    total += spent.input + spent.output + spent.cacheWrite + spent.cacheRead;
  }
  return total;
}

/** Number of messages sent from the lead agent to this subagent. */
export function subagentMessageCount(thread: SubagentThread): number {
  return thread.blocks.filter((b) => b.kind === "lead").length;
}
