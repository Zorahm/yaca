import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { emptyFeed, type ActionRow, type Feed } from "../../core/feed";
import { t } from "../../i18n";
import { ActionRowView } from "../ActionRow";
import { Panel, PanelFrameContext, type PanelFrame } from "./Panel";
import { ProcessesPanel } from "./ProcessesPanel";

const baseFrame: PanelFrame = {
  current: "file",
  filePath: "reports/summary.md",
  fileKind: "artifact",
  onCloseFile: () => {},
  hasAgents: false,
  width: 420,
  initialWidth: 420,
  bounds: null,
  onSwitch: () => {},
  onClose: () => {},
  onResize: () => {},
};

describe("panel tabs", () => {
  it("renders a hover-closable file tab button when onCloseFile is provided", () => {
    const html = renderToStaticMarkup(
      createElement(
        PanelFrameContext.Provider,
        { value: baseFrame },
        createElement(Panel, null, "body"),
      ),
    );
    expect(html).toContain("panel-tab-wrap panel-tab-file panel-tab-on");
    expect(html).toContain("panel-tab-close");
    expect(html).toContain(t("panel.close_tab"));
    expect(html).toContain("summary.md");
  });

  it("omits the tab close button when onCloseFile is absent", () => {
    const html = renderToStaticMarkup(
      createElement(
        PanelFrameContext.Provider,
        { value: { ...baseFrame, onCloseFile: undefined } },
        createElement(Panel, null, "body"),
      ),
    );
    expect(html).not.toContain("panel-tab-close");
  });
});

describe("decision verification badge", () => {
  const bashRow = (decisionReviewed: boolean): ActionRow => ({
    callId: "c1",
    tool: "Bash",
    description: "Run status check",
    target: "git status --short",
    input: {},
    state: "done",
    decisionReviewed,
    message: null,
    meta: { lines: 1, items: null, truncated: false, durationMs: 20 },
    output: "M a.ts\n",
    fact: null,
    diff: null,
    children: [],
    tokens: null,
  });

  it("shows the shield badge only when decisionReviewed is true on an ActionRow", () => {
    const reviewed = renderToStaticMarkup(
      createElement(ActionRowView, { row: bashRow(true), onOpenFile: () => {} }),
    );
    const unreviewed = renderToStaticMarkup(
      createElement(ActionRowView, { row: bashRow(false), onOpenFile: () => {} }),
    );
    expect(reviewed).toContain("row-decision-shield");
    expect(reviewed).toContain(t("row.decision_verified"));
    expect(unreviewed).not.toContain("row-decision-shield");
  });

  it("shows the shield badge on background commands reviewed by Decision", () => {
    const launchReviewed: ActionRow = {
      ...bashRow(true),
      callId: "bg1",
      output: "Running in background with id 1\n",
    };
    const launchPlain: ActionRow = {
      ...bashRow(false),
      callId: "bg2",
      output: "Running in background with id 2\n",
    };
    const feed: Feed = {
      ...emptyFeed,
      blocks: [{ kind: "actions", key: "a", rows: [launchReviewed, launchPlain] }],
      processes: [
        { id: 1, command: "npm run dev", cwd: ".", state: { type: "running" }, startedAt: 1000, finishedAt: null, lines: 0, dropped: 0 },
        { id: 2, command: "npm test", cwd: ".", state: { type: "exited", code: 0 }, startedAt: 1000, finishedAt: 2000, lines: 0, dropped: 0 },
      ],
    };
    const html = renderToStaticMarkup(
      createElement(
        PanelFrameContext.Provider,
        { value: { ...baseFrame, current: "processes", filePath: null } },
        createElement(ProcessesPanel, { feed, watched: null, onWatch: () => {}, onStop: () => {} }),
      ),
    );
    expect(html.match(/row-decision-shield/g)).toHaveLength(1);
  });
});
