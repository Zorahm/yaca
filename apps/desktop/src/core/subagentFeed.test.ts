import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { AgentEvent } from "./bindings/AgentEvent";
import { emptyFeed, reduceAll } from "./feed";
import {
  subagentIdForCall,
  subagentMessageCount,
  subagentThreadById,
  subagentThreadsOf,
  subagentThreadTokens,
} from "./subagentFeed";
import { foldSubagentBlocks } from "./work";
import { t } from "../i18n";
import { PanelFrameContext, type PanelFrame } from "../ui/panel/Panel";
import { SubagentChatPanel } from "../ui/panel/SubagentChatPanel";

const multiTurnEvents: AgentEvent[] = [
  {
    type: "toolCallStarted",
    turnId: "turn_1",
    callId: "t1",
    tool: "Task",
    description: "Inspect date parser",
    target: null,
    input: { prompt: "Find where dates are parsed." },
    parent: null,
  },
  {
    type: "subagentMessage",
    subagentId: "sub_1",
    callId: "t1",
    agent: "reviewer",
    title: "Inspect date parser",
    text: "Find where dates are parsed.",
    at: 1000,
  },
  {
    type: "subagentThinkingDelta",
    subagentId: "sub_1",
    callId: "t1",
    blockId: "blk_th1",
    text: "Checking dates.rs first.",
  },
  {
    type: "toolCallStarted",
    turnId: "turn_1",
    callId: "r1",
    tool: "Read",
    description: null,
    target: "src/dates.rs",
    input: { path: "src/dates.rs" },
    parent: "t1",
  },
  {
    type: "toolCallFinished",
    callId: "r1",
    meta: { lines: 10, items: null, truncated: false, durationMs: 12, pictures: [] },
  },
  {
    type: "subagentTextDelta",
    subagentId: "sub_1",
    callId: "t1",
    blockId: "blk_txt1",
    text: "Dates are parsed in `src/dates.rs:1`.",
  },
  {
    type: "subagentUsage",
    callId: "t1",
    tokens: { input: 200, output: 50, cacheWrite: 0, cacheRead: 0 },
  },
  {
    type: "toolCallFinished",
    callId: "t1",
    meta: { lines: 1, items: null, truncated: false, durationMs: 320, pictures: [] },
  },
  // Second turn continuing the exact same subagent conversation
  {
    type: "toolCallStarted",
    turnId: "turn_2",
    callId: "t2",
    tool: "Task",
    description: "Follow up on timezone handling",
    target: null,
    input: { subagent_id: "sub_1", prompt: "Does it handle UTC offsets?" },
    parent: null,
  },
  {
    type: "subagentMessage",
    subagentId: "sub_1",
    callId: "t2",
    agent: "reviewer",
    title: "Follow up on timezone handling",
    text: "Does it handle UTC offsets?",
    at: 2000,
  },
  {
    type: "subagentTextDelta",
    subagentId: "sub_1",
    callId: "t2",
    blockId: "blk_txt2",
    text: "Yes, ISO-8601 offsets are preserved.",
  },
  {
    type: "subagentUsage",
    callId: "t2",
    tokens: { input: 300, output: 40, cacheWrite: 0, cacheRead: 0 },
  },
  {
    type: "toolCallFinished",
    callId: "t2",
    meta: { lines: 1, items: null, truncated: false, durationMs: 180, pictures: [] },
  },
];

describe("subagent side-chat reducer", () => {
  it("groups multi-turn messages, thoughts, tool calls, and replies under one subagent thread", () => {
    const feed = reduceAll(emptyFeed, multiTurnEvents);
    const threads = subagentThreadsOf(feed);
    expect(threads).toHaveLength(1);
    const thread = threads[0];
    expect(thread.id).toBe("sub_1");
    expect(thread.agent).toBe("reviewer");
    expect(thread.callIds).toEqual(["t1", "t2"]);
    expect(subagentIdForCall(feed, "t1")).toBe("sub_1");
    expect(subagentIdForCall(feed, "t2")).toBe("sub_1");
    expect(subagentMessageCount(thread)).toBe(2);
    expect(subagentThreadTokens(thread)).toBe(590);
    expect(thread.durationMs).toBe(500);
    expect(thread.state).toBe("done");

    const folded = foldSubagentBlocks(thread.blocks);
    expect(folded.map((item) => item.kind)).toEqual(["lead", "work", "agent", "lead", "agent"]);
  });

  it("synthesizes a read-only thread for legacy journals without subagentMessage events", () => {
    const feed = reduceAll(emptyFeed, [
      {
        type: "toolCallStarted",
        turnId: "turn_1",
        callId: "legacy_1",
        tool: "Task",
        description: "Legacy scan",
        target: null,
        input: { prompt: "Scan repo." },
        parent: null,
      },
      {
        type: "toolCallProgress",
        callId: "legacy_1",
        chunk: "Found 3 modules.",
      },
      {
        type: "toolCallFinished",
        callId: "legacy_1",
        meta: { lines: 1, items: null, truncated: false, durationMs: 100, pictures: [] },
      },
    ]);
    const thread = subagentThreadById(feed, "legacy_1");
    expect(thread).not.toBeNull();
    expect(thread?.title).toBe("Legacy scan");
    expect(thread?.blocks.map((b) => b.kind)).toEqual(["lead", "agent"]);
  });
});

describe("SubagentChatPanel", () => {
  it("renders lead agent messages, work trace, and subagent replies inside a closable side chat", () => {
    const feed = reduceAll(emptyFeed, multiTurnEvents);
    const frame: PanelFrame = {
      current: "subagent",
      filePath: null,
      subagentTitle: "Inspect date parser",
      subagentRunning: false,
      onCloseSubagent: () => {},
      hasAgents: true,
      width: 480,
      initialWidth: 480,
      bounds: null,
      onSwitch: () => {},
      onClose: () => {},
      onResize: () => {},
    };
    const html = renderToStaticMarkup(
      createElement(
        PanelFrameContext.Provider,
        { value: frame },
        createElement(SubagentChatPanel, {
          feed,
          subagentId: "sub_1",
          onBack: () => {},
          onOpenFile: () => {},
          onRetry: async () => {},
        }),
      ),
    );
    expect(html).toContain(t("agents.lead_message"));
    expect(html).toContain("Find where dates are parsed.");
    expect(html).toContain("Does it handle UTC offsets?");
    expect(html).toContain("Yes, ISO-8601 offsets are preserved.");
    expect(html).toContain("reviewer");
    expect(html).toContain("panel-tab-close");
  });
});
