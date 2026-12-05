/**
 * Read-only side chat for watching a subagent conversation live.
 *
 * Mirrors the main chat feed: messages from the lead agent sit in right-aligned
 * bubbles labelled "Message from lead agent", followed by folded work groups
 * (reasoning + tool calls with diffs) and Markdown replies. No composer is
 * rendered here because only the lead agent messages the subagent.
 */

import { ArrowLeft, Check, Copy, X } from "@phosphor-icons/react";
import { useEffect, useMemo, useRef, useState } from "react";

import { agentsOf } from "../../core/agents";
import type { ActionRow, Feed } from "../../core/feed";
import {
  subagentMessageCount,
  subagentThreadById,
  subagentThreadTokens,
} from "../../core/subagentFeed";
import { foldSubagentBlocks, type SubagentFeedItem } from "../../core/work";
import { t, tp } from "../../i18n";
import { agentIssue } from "../agentState";
import { AgentText, Simple } from "../Blocks";
import type { FeedActions } from "../Feed";
import { durationOf, tokens } from "../format";
import { Spinner } from "../RowSign";
import { TurnLive } from "../TurnTime";
import { useCopy } from "../useCopy";
import { Work } from "../Work";
import { RetryAgentButton } from "./AgentDetails";
import { Panel } from "./Panel";

const SUBAGENT_SIDE = new Set(["agent", "work"]);

function startsSubagentTurn(items: SubagentFeedItem[], index: number): boolean {
  if (!SUBAGENT_SIDE.has(items[index].kind)) return false;
  const before = items[index - 1];
  return before === undefined || !SUBAGENT_SIDE.has(before.kind);
}

function isLiveSubWork(items: SubagentFeedItem[], index: number, running: boolean): boolean {
  if (!running) return false;
  return index === items.length - 1;
}

function closesSubReply(items: SubagentFeedItem[], index: number, running: boolean): boolean {
  for (let i = index + 1; i < items.length; i += 1) {
    const kind = items[i].kind;
    if (kind === "lead") return true;
    if (kind === "agent" || kind === "work") return false;
  }
  return !running;
}

function subReplyText(items: SubagentFeedItem[], index: number): string {
  const parts: string[] = [];
  for (let i = index; i >= 0; i -= 1) {
    const item = items[i];
    if (item.kind === "lead") break;
    if (item.kind === "agent" && item.text.trim() !== "") parts.push(item.text.trim());
  }
  return parts.reverse().join("\n\n");
}

function LeadAgentMessage({ text }: { text: string }) {
  const { copied, copy } = useCopy();
  const copyLabel = t(copied ? "feed.copied" : "feed.copy");
  return (
    <>
      <div className="subchat-lead-label">{t("agents.lead_message")}</div>
      <div className="human">{text}</div>
      <div className="msg-acts">
        <button
          className="msg-act"
          aria-label={copyLabel}
          title={copyLabel}
          onClick={() => copy(text)}
        >
          {copied ? <Check size={13} weight="bold" /> : <Copy size={13} />}
        </button>
      </div>
    </>
  );
}

export function SubagentChatPanel({
  feed,
  subagentId,
  onBack,
  onOpenFile,
  onRetry,
}: {
  feed: Feed;
  subagentId: string;
  onBack: () => void;
  onOpenFile: (path: string, line?: number) => void;
  onRetry: (row: ActionRow) => Promise<void>;
}) {
  const thread = useMemo(() => subagentThreadById(feed, subagentId), [feed, subagentId]);
  const items = useMemo(
    () => (thread ? foldSubagentBlocks(thread.blocks) : []),
    [thread],
  );
  const scroller = useRef<HTMLDivElement>(null);
  const [stuck, setStuck] = useState(true);
  const [retryState, setRetryState] = useState<"idle" | "sending" | "sent" | "failed">("idle");

  // Reset scroll follow and retry state when switching to a different subagent.
  useEffect(() => {
    setStuck(true);
    setRetryState("idle");
  }, [subagentId]);

  useEffect(() => {
    if (!stuck) return;
    const el = scroller.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [items, stuck, thread?.state]);

  const readOnlyActions = useMemo<FeedActions>(
    () => ({
      answer: () => {},
      answerQuestion: () => {},
      answerElicitation: () => {},
      previewCheckpoint: () => {},
      restoreCheckpoint: () => {},
      cancelPreview: () => {},
      openCheckpoints: () => {},
      openProcesses: () => {},
      editSummary: () => {},
      openFile: onOpenFile,
      openArtifact: () => {},
      openAgents: () => {},
      retry: () => {},
    }),
    [onOpenFile],
  );

  if (!thread) {
    return (
      <Panel>
        <div className="panel-empty">{t("agents.empty")}</div>
      </Panel>
    );
  }

  const running = thread.state === "running";
  const failed = thread.state !== "running" && thread.state !== "done";
  const spent = subagentThreadTokens(thread);
  const msgCount = subagentMessageCount(thread);
  const lastCallId = thread.callIds[thread.callIds.length - 1];
  const lastRow = lastCallId
    ? agentsOf(feed).find((row) => row.callId === lastCallId) ?? null
    : null;
  const issue = lastRow ? agentIssue(lastRow) : null;
  const speakerName = thread.agent ?? t("agents.subagent_label");

  async function retry() {
    if (!lastRow) return;
    setRetryState("sending");
    try {
      await onRetry(lastRow);
      setRetryState("sent");
    } catch {
      setRetryState("failed");
    }
  }

  function handleScroll() {
    const el = scroller.current;
    if (!el) return;
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight <= 48;
    setStuck(nearBottom);
  }

  return (
    <Panel>
      <div className="subchat-bar">
        <button
          type="button"
          className="subchat-back"
          onClick={onBack}
          aria-label={t("agents.back_to_list")}
          title={t("agents.back_to_list")}
        >
          <ArrowLeft size={14} aria-hidden="true" />
        </button>
        {running ? (
          <Spinner />
        ) : (
          <span
            className={`sign ${failed ? "subagent-bad" : "subagent-done"}`}
            aria-hidden="true"
          >
            {failed ? <X size={14} /> : <Check size={14} />}
          </span>
        )}
        <div className="subchat-meta">
          <div className="subchat-title" title={thread.title || t("agents.untitled")}>
            {thread.title || t("agents.untitled")}
          </div>
          <div className="subchat-subline">
            {thread.agent && <span className="subchat-agent-chip">{thread.agent}</span>}
            {msgCount > 0 && <span>{tp("agents.messages", msgCount)}</span>}
            {thread.durationMs > 0 && <span>{durationOf(thread.durationMs)}</span>}
            {spent !== null && (
              <span title={t("agents.tokens", { n: tokens(spent) })}>{tokens(spent)}</span>
            )}
          </div>
        </div>
        {failed && lastRow && (
          <RetryAgentButton state={retryState} onRetry={() => void retry()} />
        )}
      </div>

      <div className="subchat-feed-wrap">
        <div
          className="subchat-feed"
          ref={scroller}
          role="log"
          aria-live="polite"
          onScroll={handleScroll}
        >
          {items.map((item, index) => (
            <div
              key={item.key}
              className={
                startsSubagentTurn(items, index)
                  ? "block feed-item subchat-item feed-turn"
                  : "block feed-item subchat-item"
              }
              data-kind={item.kind === "lead" ? "human" : item.kind}
            >
              {startsSubagentTurn(items, index) && (
                <div className="subchat-agent-label">{speakerName}</div>
              )}

              {item.kind === "lead" && <LeadAgentMessage text={item.text} />}

              {item.kind === "work" && (
                <Work
                  steps={item.steps}
                  live={isLiveSubWork(items, index, running)}
                  preview={null}
                  actions={readOnlyActions}
                  pendingCallId={feed.request?.callId ?? null}
                />
              )}

              {item.kind === "agent" && (
                <AgentText
                  text={item.text}
                  copyable={closesSubReply(items, index, running)}
                  replyText={subReplyText(items, index)}
                  onOpenFile={onOpenFile}
                />
              )}

              {item.kind === "stopped" && <Simple textKey="err.stopped" />}

              {item.kind === "error" && (
                <div className="subagent-error">
                  <div className="subagent-error-title">{t("agents.error_title")}</div>
                  <div>{issue ? t(issue.reason) : item.message}</div>
                  {issue && <div className="subagent-error-help">{t(issue.help)}</div>}
                </div>
              )}
            </div>
          ))}

          {running && (
            <div className="block feed-item subchat-item" key="subchat-live">
              {thread.turnStartedAt !== null ? (
                <TurnLive startedAt={thread.turnStartedAt} />
              ) : (
                <div className="subchat-working">
                  <Spinner />
                  <span>{t("agents.working")}</span>
                </div>
              )}
            </div>
          )}

          <div className="subchat-end" aria-hidden="true" />
        </div>

        {!stuck && (
          <button
            type="button"
            className="btn btn-small feed-jump"
            onClick={() => {
              setStuck(true);
              const el = scroller.current;
              if (el) el.scrollTop = el.scrollHeight;
            }}
          >
            {t("feed.jump")}
          </button>
        )}
      </div>
    </Panel>
  );
}
