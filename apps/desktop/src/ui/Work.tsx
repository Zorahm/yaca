/**
 * A stretch of a turn's work: one quiet summary line, and under it the calls
 * and thoughts it is made of, in the order they happened.
 *
 * The summary counts what changed. Opened, it renders a lightweight indented
 * trace with one line per step:
 *
 * - a call is an individual action row (no nested "created N files" grouping);
 * - a thought is a row too: its first line stands as the caption, dimmed, and
 *   the row opens into the whole text.
 *
 * What the agent says is not in here: text divides the work (`core/work`).
 */

import { Brain, CaretRight, Check, WarningCircle } from "@phosphor-icons/react";
import { useState } from "react";

import type { WorkStep } from "../core/work";
import { flatRows } from "../core/feed";
import { workRows } from "../core/work";
import { t } from "../i18n";
import { ActionRowView } from "./ActionRow";
import { actionNotices } from "./editNotices";
import { activityPath, pathKey, uniqueFileNames } from "./fileActivity";
import { LspBadge } from "./LspBadge";
import { Checkpoint } from "./Blocks";
import { liveSystemStatus, liveWorkStatus, summary } from "./captions";
import type { FeedActions } from "./Feed";
import { MarkdownContent } from "./MarkdownContent";
import type { CheckpointChange } from "../core/client";

export function Work({
  steps,
  live,
  preview,
  actions,
  pendingCallId = null,
}: {
  steps: WorkStep[];
  /** The running turn is still adding to this item. */
  live: boolean;
  preview: { id: string; files: CheckpointChange[] } | null;
  actions: FeedActions;
  pendingCallId?: string | null;
}) {
  const [open, setOpen] = useState(false);

  const rows = workRows(steps);
  const names = open ? uniqueFileNames(rows.flatMap((row) => {
    const path = activityPath(row);
    return path ? [path] : [];
  })) : new Map<string, string>();
  const head = summary(rows);
  const liveStatus = live ? liveSystemStatus(rows) : null;
  const activeStatus = head.parts.length === 0 ? liveWorkStatus(rows) : null;
  const failed = head.failed > 0;
  const notices = flatRows(rows).flatMap(actionNotices).filter((notice) => notice.kind !== "lsp-clean");
  const lspIssues = notices.length > 0;

  return (
    <div className="group" data-open={open || undefined}>
      <button
        className="group-head"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {failed ? (
          <span className="group-state-failed" aria-hidden="true">
            <WarningCircle size={14} />
          </span>
        ) : (
          !lspIssues && (
            <span className="group-state" aria-hidden="true">
              <Check size={14} weight="bold" />
            </span>
          )
        )}
        <span className={live ? "group-title text-shimmer" : "group-title"}>
          {/* Nothing finished yet: show live action/system status if running, else thinking/thought. */}
          {head.parts.length === 0 && (liveStatus ?? activeStatus ?? t(live ? "work.thinking" : "work.thought"))}
          {head.parts.map((part, index) => (
            <span key={index}>
              {index > 0 && ", "}
              {part.text}
              {part.failedNote && (
                <span className="group-failed">{part.failedNote}</span>
              )}
            </span>
          ))}
          {head.parts.length > 0 && liveStatus && (
            <span>{" · "}{liveStatus}</span>
          )}
        </span>
        <LspBadge notices={notices} />
        {(head.added > 0 || head.removed > 0) && (
          <span className="counts">
            {head.added > 0 && <span className="count-add">+{head.added}</span>}
            {head.removed > 0 && <span className="count-del">−{head.removed}</span>}
          </span>
        )}
        <span className="caret" aria-hidden="true"><CaretRight size={12} /></span>
      </button>

      {open && (
        // The trace does not scroll: it grows and the feed scrolls. What limits
        // height is the content that can scroll itself — a diff, an output.
        <div className="group-list">
          {steps.map((step, index) => {
            switch (step.kind) {
              case "action": {
                const path = activityPath(step.row);
                return (
                  <ActionRowView
                    key={step.key}
                    row={step.row}
                    onOpenFile={actions.openFile}
                    displayName={path ? names.get(pathKey(path)) : undefined}
                    pendingCallId={pendingCallId}
                  />
                );
              }
              case "thought":
                return (
                  <Thought
                    key={step.key}
                    text={step.text}
                    live={live && index === steps.length - 1}
                    onOpenFile={actions.openFile}
                  />
                );
              case "checkpoint":
                return (
                  <div className="row step-checkpoint" key={step.key}>
                    <Checkpoint
                      block={step.block}
                      preview={preview}
                      onPreview={actions.previewCheckpoint}
                      onRestore={actions.restoreCheckpoint}
                      onCancel={actions.cancelPreview}
                      onOpenPanel={actions.openCheckpoints}
                    />
                  </div>
                );
            }
          })}
        </div>
      )}
    </div>
  );
}

/**
 * A thought as a row of the card, folded to its first line until opened.
 *
 * No duration: the stream carries no start time for a thought, and timing it
 * by the window's clock would show, in a reopened session, the time of a
 * different run.
 */
function Thought({
  text,
  live,
  onOpenFile,
}: {
  text: string;
  live: boolean;
  onOpenFile: (path: string, line?: number) => void;
}) {
  const [open, setOpen] = useState(false);
  const summaryLine = firstLine(text);

  return (
    <div className={open ? "row row-open" : "row"}>
      <button
        className="row-head"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <span className={live ? "sign sign-live" : "sign"} aria-hidden="true">
          <Brain size={14} />
        </span>
        <span className="row-caption thought-line">
          <span className={live ? "row-caption-text text-shimmer" : "row-caption-text"}>
            {summaryLine || t(live ? "work.thinking" : "work.thought")}
          </span>
        </span>
        <span className="caret" aria-hidden="true"><CaretRight size={12} /></span>
      </button>
      {open && (
        <div className="thought-body">
          <MarkdownContent text={text.trim()} onOpenFile={onOpenFile} />
        </div>
      )}
    </div>
  );
}

/** The line a folded thought shows: its first words, without Markdown marks. */
function firstLine(text: string): string {
  const line = text.split("\n").find((l) => l.trim() !== "") ?? "";
  return line.replace(/^[#>*\-\s]+/, "").replace(/[*_`]/g, "");
}
