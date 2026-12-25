/**
 * Recorded event stream for a window without the shell.
 *
 * It exists for the same reason as `MockProvider` in the core: the interface is promised
 * as a pure function of the `AgentEvent` stream, and that must be checkable without
 * Tauri, without a key and without money. `npm run dev` opens the window in a browser and
 * plays this back.
 *
 * It is switched on only when Tauri is absent. It takes no part in a real window:
 * replacing live events with recorded ones is exactly the interface that lies about its state.
 */

import type { AgentEvent } from "./bindings/AgentEvent";
import type { LspServerSummary } from "./bindings/LspServerSummary";
import type { McpServerSummary } from "./bindings/McpServerSummary";
import type { ModelInfo } from "./bindings/ModelInfo";
import type { SessionState } from "./bindings/SessionState";
import { demoBackgroundEvents } from "./demoProcesses";
import { demoCheckpoints } from "./demoCheckpoints";

export const inTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const demoState: SessionState = {
  projectRoot: "D:/Kod",
  provider: "anthropic",
  model: "claude-opus-5",
  mode: "manual",
  effort: "extra",
  busy: false,
  bypass: false,
  autoCompact: true,
};

/**
 * The stand's MCP servers: one for each state the `/mcp` panel can draw with a button —
 * ready, waiting for approval, and failed.
 */
/** The stand's language servers: one up, one that never started. */
export const demoLsp: LspServerSummary[] = [
  {
    name: "rust-analyzer",
    command: "rust-analyzer",
    extensions: ["rs"],
    status: "ready",
    reason: null,
    label: "rust-analyzer 1.85.0",
    installation: null,
  },
  {
    name: "typescript-language-server",
    command: "typescript-language-server --stdio",
    extensions: ["ts", "tsx", "js", "jsx"],
    status: "missing",
    reason: null,
    label: null,
    installation: "npm install --prefix ~/.config/yaca/lsp/tools/typescript-language-server typescript-language-server typescript@5",
  },
];

export const demoMcp: McpServerSummary[] = [
  {
    name: "linear",
    source: "global",
    transport: "http",
    target: "https://mcp.linear.example/mcp",
    status: "needsLogin",
    reason: null,
    label: null,
    tools: [],
    resources: false,
    prompts: [],
    loginUrl: null,
    loggedIn: false,
  },
  {
    name: "docs",
    source: "global",
    transport: "http",
    target: "https://docs.example.test/mcp",
    status: "ready",
    reason: null,
    label: "docs-server 1.4.0",
    tools: [
      { name: "search", description: "Search the documentation.", readOnly: true },
      { name: "add_note", description: "Attach a note to a page.", readOnly: false },
    ],
    resources: true,
    loginUrl: null,
    loggedIn: true,
    prompts: [
      {
        command: "mcp__docs__explain",
        description: "Explain a page of the documentation.",
        arguments: ["page", "audience"],
      },
    ],
  },
  {
    name: "files",
    source: "projectFile",
    transport: "stdio",
    target: "npx -y @example/server-files .",
    status: "needsApproval",
    reason: null,
    label: null,
    tools: [],
    resources: false,
    prompts: [],
    loginUrl: null,
    loggedIn: false,
  },
  {
    name: "tracker",
    source: "project",
    transport: "stdio",
    target: "tracker-mcp --workspace yaca",
    status: "failed",
    reason: "the server process exited with code 1:\nerror: TRACKER_TOKEN is not set",
    label: null,
    tools: [],
    resources: false,
    prompts: [],
    loginUrl: null,
    loggedIn: false,
  },
];

export const demoModels: ModelInfo[] = [
  {
    id: "claude-opus-5",
    providerId: "anthropic",
    displayName: "Opus 5",
    contextMax: 1_000_000,
    maxOutput: 128_000,
    pricing: { input: 5, output: 25 },
    pricingByHand: false,
    supportsEffort: true,
    reasoning: { supportedEfforts: ["low", "medium", "high", "extra", "max"], mandatory: false, supportsMaxTokens: false },
    supportsThinking: true,
    contextSource: "provider_reported",
    byHand: false,
    enabled: true,
    supportsImages: true,
  },
  {
    id: "claude-sonnet-5",
    providerId: "anthropic",
    displayName: "Sonnet 5",
    contextMax: 1_000_000,
    maxOutput: 128_000,
    pricing: { input: 2, output: 10 },
    pricingByHand: false,
    supportsEffort: true,
    reasoning: { supportedEfforts: ["low", "medium", "high", "extra", "max"], mandatory: false, supportsMaxTokens: false },
    supportsThinking: true,
    contextSource: "provider_reported",
    byHand: false,
    enabled: true,
    supportsImages: true,
  },
];

function state(patch: Partial<SessionState>): AgentEvent {
  return { type: "stateChanged", state: { ...demoState, ...patch } };
}

function call(
  callId: string,
  tool: string,
  target: string,
  description: string | null,
): AgentEvent {
  return {
    type: "toolCallStarted",
    turnId: "t1",
    callId,
    tool,
    description,
    target,
    input: {},
    parent: null,
  };
}

function diff(added: string[], removed: string[]) {
  return {
    hunks: [
      {
        oldStart: 12,
        oldLines: removed.length + 2,
        newStart: 12,
        newLines: added.length + 2,
        lines: [
          {
            kind: "context" as const,
            oldLine: 12,
            newLine: 12,
            text: "export function parseSegment(raw: string) {",
            spans: [],
          },
          ...removed.map((text, i) => ({
            kind: "del" as const,
            oldLine: 13 + i,
            newLine: null,
            text,
            spans: [{ start: 9, end: 21 }],
          })),
          ...added.map((text, i) => ({
            kind: "add" as const,
            oldLine: null,
            newLine: 13 + i,
            text,
            spans: [{ start: 9, end: 25 }],
          })),
          {
            kind: "context" as const,
            oldLine: 15,
            newLine: 16,
            text: "}",
            spans: [],
          },
        ],
      },
    ],
    added: added.length,
    removed: removed.length,
    truncated: false,
  };
}

/** Script: everything the feed can draw, once each. */
export const demoScript: AgentEvent[] = [
  state({}),
  {
    type: "checkpointCreated",
    checkpoint: demoCheckpoints[0],
  },
  {
    type: "checkpointsUpdated",
    checkpoints: demoCheckpoints,
  },
  {
    type: "userMessage",
    turnId: "t1",
    text: "fix date parsing in segments — it fails at the time zone boundary",
    attachments: ["src/segments.ts"],
  },
  // The recording starts with the window so the live timer uses a real moment.
  { type: "turnStarted", turnId: "t1", at: Date.now() },
  state({ busy: true }),
  {
    type: "thinkingDelta",
    turnId: "t1",
    blockId: "b0",
    text: "Looks like the date is parsed in UTC but compared in the local zone.",
  },
  {
    type: "textDelta",
    turnId: "t1",
    blockId: "b1",
    text: "Looking at `parseSegment` — most likely the date\nis parsed as UTC, but then compared as local time.\n\n",
  },
  call("c1", "Read", "src/segments.ts", "Read the segment parser"),
  {
    type: "toolCallProgress",
    callId: "c1",
    // The listing as `Read` writes it: a right-aligned number, a tab, the line.
    chunk:
      "     1\texport function parseSegment(raw: string) {\n     2\t  return new Date(raw);\n     3\t}\n",
  },
  {
    type: "toolCallFinished",
    callId: "c1",
    meta: { lines: 3, items: null, truncated: false, durationMs: 8 },
  },
  call("c2", "Grep", "rg parseSegment src/", "Found three places that call it"),
  {
    type: "toolCallFinished",
    callId: "c2",
    meta: { lines: 3, items: 3, truncated: false, durationMs: 41 },
  },
  call("c2b", "Bash", "git status --short", "Checked repository status"),
  {
    type: "toolCallReviewed",
    callId: "c2b",
  },
  {
    type: "toolCallProgress",
    callId: "c2b",
    chunk: "M src/segments.ts\n",
  },
  {
    type: "toolCallFinished",
    callId: "c2b",
    meta: { lines: 1, items: null, truncated: false, durationMs: 32 },
  },
  // Three subagents sent together, one in each state the plate and the
  // agents panel draw: reported, still at work, and ended without a report.
  {
    type: "toolCallStarted",
    turnId: "t1",
    callId: "a1",
    tool: "Task",
    description: "Working out where else dates are parsed",
    target: null,
    input: {
      prompt:
        "Find all places in src/ where a string becomes a date: Date.parse, new Date(string), custom parsers.\n\nFor each place, say which zone the result comes out in — UTC or local. Change nothing.\n\nIn the report: a list of path:line and one line about each.",
    },
    parent: null,
  },
  {
    type: "toolCallStarted",
    turnId: "t1",
    callId: "a2",
    tool: "Task",
    description: "Checking how the tests compute the zone",
    target: null,
    input: { prompt: "Look at the segment tests: which zone they run in and where it is set." },
    parent: null,
  },
  {
    type: "toolCallStarted",
    turnId: "t1",
    callId: "a3",
    tool: "Task",
    description: "Looking up the date format in the docs",
    target: null,
    input: { prompt: "Find the description of the segment date format in docs/." },
    parent: null,
  },
  {
    type: "toolCallStarted",
    turnId: "t1",
    callId: "a1c1",
    tool: "Grep",
    description: "Found the date parsers",
    target: "rg \"Date.parse|new Date\\(\" src/",
    input: {},
    parent: "a1",
  },
  {
    type: "toolCallFinished",
    callId: "a1c1",
    meta: { lines: 4, items: 4, truncated: false, durationMs: 37 },
  },
  {
    type: "toolCallStarted",
    turnId: "t1",
    callId: "a1c2",
    tool: "Read",
    description: null,
    target: "src/zone.ts",
    input: {},
    parent: "a1",
  },
  {
    type: "toolCallProgress",
    callId: "a1c2",
    chunk: "     1\texport function offset(raw: string): number {\n     2\t  return 0;\n     3\t}\n",
  },
  {
    type: "toolCallFinished",
    callId: "a1c2",
    meta: { lines: 3, items: null, truncated: false, durationMs: 6 },
  },
  {
    type: "subagentUsage",
    callId: "a1",
    tokens: { input: 18400, output: 1260, cacheWrite: 0, cacheRead: 5200 },
  },
  {
    type: "toolCallProgress",
    callId: "a1",
    chunk:
      "Dates are parsed in two places, both give UTC:\n\n- `src/segments.ts:13` — `Date.parse(raw)`\n- `src/zone.ts:1` — `offset` always returns 0\n\nThere are no parsers of its own.",
  },
  {
    type: "toolCallFinished",
    callId: "a1",
    meta: { lines: 6, items: null, truncated: false, durationMs: 9400 },
  },
  {
    type: "toolCallStarted",
    turnId: "t1",
    callId: "a2c1",
    tool: "Read",
    description: null,
    target: "src/segments.test.ts",
    input: {},
    parent: "a2",
  },
  {
    type: "subagentUsage",
    callId: "a2",
    tokens: { input: 9100, output: 420, cacheWrite: 0, cacheRead: 0 },
  },
  {
    type: "subagentUsage",
    callId: "a3",
    tokens: { input: 3100, output: 90, cacheWrite: 0, cacheRead: 0 },
  },
  { type: "toolCallFailed", callId: "a3", message: "the subagent returned nothing" },
  call("c3", "Edit", "src/segments.ts", null),
  {
    type: "fileChanged",
    callId: "c3",
    fact: {
      path: "src/segments.ts",
      kind: "modified",
      movedFrom: null,
      added: 2,
      removed: 1,
    },
    diff: diff(
      ["  const at = Date.parse(raw);", "  return new Date(at + offset);"],
      ["  return new Date(raw);"],
    ),
  },
  {
    type: "toolCallProgress",
    callId: "c3",
    chunk: "Edited src/segments.ts\n\nDiagnostics from typescript-language-server: 1 errors\n" +
      "src/segments.ts:14:22: error [TS2365]: Operator '+' cannot be applied to types 'number' and '(raw: string) => number'.\n" +
      "  return new Date(at + offset);\n                     ^",
  },
  {
    type: "toolCallFinished",
    callId: "c3",
    meta: { lines: 6, items: null, truncated: false, durationMs: 215 },
  },
  call("c3fix", "Edit", "src/segments.ts", null),
  {
    type: "fileChanged",
    callId: "c3fix",
    fact: {
      path: "src/segments.ts", kind: "modified", movedFrom: null, added: 1, removed: 1,
    },
    diff: diff(["  return new Date(at + offset(raw));"], ["  return new Date(at + offset);"]),
  },
  {
    type: "toolCallFinished",
    callId: "c3fix",
    meta: { lines: 0, items: null, truncated: false, durationMs: 12 },
  },
  call("c3d", "DeleteDir", "src/legacy", null),
  ...demoBackgroundEvents,
  {
    type: "toolCallProgress",
    callId: "c3d",
    chunk: "Deleted directory src/legacy, files: 14\n",
  },
  {
    type: "toolCallFinished",
    callId: "c3d",
    meta: { lines: 1, items: 14, truncated: false, durationMs: 23 },
  },
  call("c4", "Edit", "src/app.rs", null),
  { type: "toolCallFailed", callId: "c4", message: "anchor occurs twice" },
  call("c5", "Write", "src/segments.test.ts", null),
  {
    type: "toolCallRejected",
    callId: "c5",
    reason: "src/segments.test.ts has not been read in this session",
  },
  call("c_todo", "TodoWrite", "", null),
  {
    type: "toolCallFinished",
    callId: "c_todo",
    meta: { lines: 1, items: null, truncated: false, durationMs: 4 },
  },
  {
    type: "todosUpdated",
    items: [
      { content: "Find where the date loses its zone", status: "completed" },
      { content: "Fix parseSegment", status: "inProgress" },
      { content: "Run the tests", status: "pending" },
    ],
  },
  {
    type: "questionAsked",
    request: {
      id: "ques_demo_settled",
      callId: "c2",
      question: "Which test runner should I use for the date parser?",
      options: [
        { label: "Vitest", description: "Fast unit run in watch or single-pass mode", recommended: true },
        { label: "Node test", description: "Built-in runner with zero config" },
      ],
      allowOther: true,
      multiSelect: false,
    },
  },
  {
    type: "questionResolved",
    requestId: "ques_demo_settled",
    reply: { type: "answered", selected: [0], other: null },
  },
  {
    type: "questionAsked",
    request: {
      id: "ques_demo_open",
      callId: "c6",
      question: "Which verification scope should run after fixing the timezone offset?",
      options: [
        {
          label: "Segment tests + typecheck",
          description: "Fast check covering date parsing and TypeScript types",
          recommended: true,
        },
        {
          label: "Full desktop suite",
          description: "Runs every Vitest file across UI and core reducers",
        },
        {
          label: "Build bundle too",
          description: "Also verifies Vite production bundling",
        },
      ],
      allowOther: true,
      multiSelect: true,
      otherPlaceholder: "e.g., also run cargo test -p yaca-core",
    },
  },
  {
    type: "textDelta",
    turnId: "t1",
    blockId: "b2",
    text:
      "## What changed\n\nFixed `parseSegment`: the zone offset is now **added** after parsing.\n\n" +
      "```ts\nconst at = Date.parse(raw);\nreturn new Date(at + offset(raw));\n```\n\n" +
      '```python\ndef count_lines(path: str) -> int:\n    with open(path, encoding="utf-8") as f:\n        return sum(1 for _ in f)\n```\n\n' +
      "- `segments.ts` — the parser itself\n- `app.rs` — the edit did not go through\n\n" +
      "| File | Lines | Status |\n| :-- | --: | :-: |\n" +
      "| `segments.ts` | 86 | **done** |\n| `app.rs` | 412 | not applied |\n| `a \\| b` | 3 | _waiting_ |\n\n" +
      "Running the tests.\n",
  },
  {
    type: "textShown",
    path: "src/segments.ts",
    command: null,
    firstLine: 12,
    lines: 4,
    total: 86,
    text:
      "export function parseSegment(raw: string): Date {\n" +
      "  const at = Date.parse(raw);\n" +
      "  return new Date(at + offset(raw));\n" +
      "}",
  },
  call("c6", "Bash", "npm test -- segments", "Ran the segment tests"),
  {
    type: "permissionRequested",
    request: {
      id: "req_1",
      callId: "c6",
      kind: "runCommand",
      target: "npm",
      detail: "npm test -- segments",
      note: "D:/Kod",
      sizeBytes: null,
      files: null,
      unsaved: null,
      invariant: null,
    server: null,
      scopes: [
        { type: "commandPrefix", prefix: "npm" },
        { type: "tool", name: "Bash" },
      ],
      position: 1,
      total: 1,
    },
  },
  {
    type: "toolCallPreparing",
    turnId: "t1",
    callId: "c_plan_prep",
    tool: "ExitPlanMode",
    description: null,
    target: null,
    input: {},
    parent: null,
  },
  {
    type: "usageUpdated",
    usage: {
      last: { input: 24_000, output: 800, cacheWrite: 0, cacheRead: 0 },
      total: { input: 24_000, output: 800, cacheWrite: 0, cacheRead: 0 },
      contextUsed: 24_800,
      contextMax: 1_000_000,
      breakdown: {
        systemPrompt: 2_100,
        instructions: 1_400,
        memory: 300,
        skills: 0,
        tools: 6_200,
        mcpTools: 0,
        mcpNotes: 0,
        subagents: 1_200,
        decision: 200,
        messages: 13_400,
        reserved: 157_600,
      },
      costUsd: 0.31,
      spend: {
        main: { tokens: { input: 19_000, output: 600, cacheWrite: 0, cacheRead: 0 }, costUsd: 0.25 },
        subagents: { tokens: { input: 4_500, output: 180, cacheWrite: 0, cacheRead: 0 }, costUsd: 0.05 },
        decision: { tokens: { input: 500, output: 20, cacheWrite: 0, cacheRead: 0 }, costUsd: 0.01 },
        other: { tokens: { input: 0, output: 0, cacheWrite: 0, cacheRead: 0 }, costUsd: 0 },
      },
      subscriptionCovered: false,
    },
  },
];

/**
 * The end of the recorded turn: what the core sends once the person has
 * answered the question the script stops on. Played by the stand on that
 * answer, so the finished state of a turn — the line with how long it took and
 * when it ended — can be looked at as well as the running one.
 */
export function demoFinish(): AgentEvent[] {
  return [
    { type: "permissionResolved", requestId: "req_1" },
    // The subagent left at work reports before the turn ends.
    {
      type: "toolCallFinished",
      callId: "a2c1",
      meta: { lines: 40, items: null, truncated: false, durationMs: 7 },
    },
    {
      type: "subagentUsage",
      callId: "a2",
      tokens: { input: 14800, output: 760, cacheWrite: 0, cacheRead: 9100 },
    },
    {
      type: "toolCallProgress",
      callId: "a2",
      chunk: "The tests run in UTC: the zone is set in `vitest.config.ts:4` via `TZ`.",
    },
    {
      type: "toolCallFinished",
      callId: "a2",
      meta: { lines: 1, items: null, truncated: false, durationMs: 21000 },
    },
    { type: "toolCallProgress", callId: "c6", chunk: "Tests: 12 of 12 passed.\n" },
    {
      type: "toolCallFinished",
      callId: "c6",
      meta: { lines: 1, items: null, truncated: false, durationMs: 3_200 },
    },
    {
      type: "toolCallFinished",
      callId: "c_plan_prep",
      meta: { lines: 1, items: null, truncated: false, durationMs: 900 },
    },
    { type: "textDelta", turnId: "t1", blockId: "b3", text: "Tests pass: 12 of 12." },
    state({ busy: false }),
    { type: "turnFinished", turnId: "t1", stopReason: "endTurn", at: Date.now() },
  ];
}
