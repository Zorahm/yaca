/**
 * Feed: a vertical stream of blocks, drawn through a window.
 *
 * Virtualised: `virtua` (VList) renders only the visible area and measures the
 * block heights itself, with a ResizeObserver inside. Blocks of different heights
 * are the norm; row keys give the library its own size per block (indexes are not
 * used).
 *
 * Auto-scroll down while the person has not scrolled up; after that a return
 * button appears with a counter of new blocks. The scroll is not taken away: an
 * agent that drags the screen down while you read is the worst thing that can
 * happen in such a feed. The decisions "the person is at the bottom", "have they
 * left?" and "where to stand" are pure arithmetic in `ui/feedScroll`, checked by
 * tests; the component only measures and applies. Letting go is held not by a
 * threshold from the measured bottom (it lags by a frame, and a jerk of growth
 * would cover the margin in the middle of a stream), but by the person's movement
 * up relative to our last scroll command.
 *
 * A growing last block during streaming shifts the tail of the feed by one frame
 * of measurement: the library measures the growth after the frame, the feed
 * catches up on the next delta frame, and the error is limited to the height of
 * one batch and is invisible to the eye. Jumps along the feed (the header arrows,
 * the return button) go through the window by index: a block outside the visible
 * area is not marked up, and `getElementById` on it is dead.
 */

import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type Ref } from "react";

import { VList, type VListHandle } from "virtua";

import type { ElicitationReply, PermissionAnswer, QuestionReply, TodoItem } from "../core/client";
import type { Feed as FeedModel } from "../core/feed";
import { visible } from "../core/feed";
import { closesReply, fold, isLiveWork, replyText, type FeedItem } from "../core/work";
import { AgentsPlate } from "./AgentsPlate";
import { t } from "../i18n";
import {
  AgentText,
  Checkpoint,
  Compaction,
  ErrorBlock,
  HumanMessage,
  ShownText,
  Simple,
  Todos,
  HookNote,
  RouteNote,
} from "./Blocks";
import { PlanBlock } from "./PlanBlock";
import { Permission } from "./Permission";
import { Elicitation } from "./Elicitation";
import { Question } from "./Question";
import { timeOf } from "./format";
import { tp } from "../i18n";
import { bottomGap, canScroll, followTarget, shouldHold, shouldStick, type ScrollState } from "./feedScroll";
import { Work } from "./Work";
import { SentFile } from "./SentFile";
import type { SentFile as FileDelivery } from "../core/bindings/SentFile";
import { ProcessStatus, TurnLive, TurnTime } from "./TurnTime";

/** Maximum follow-up scrollToIndex retries while virtualized items finish measuring. */
const MAX_JUMP_PASSES = 4;

/** How close (px) to the measured bottom counts as converged after a jump. */
const SETTLED_PX = 4;

/** A manual jump to a block by its key goes entirely through the window, not
   through the DOM: a block outside the visible area is not marked up, and
   `getElementById` returns null. */
export type FeedJump = {
  /** Scroll the feed to the block with this key; the top of the block stands under the window's header. */
  jumpTo: (key: string) => void;
};

export type FeedActions = {
  answer: (requestId: string, answer: PermissionAnswer) => void;
  /** The `AskUser` question: an answer or a refusal to answer. */
  answerQuestion: (requestId: string, reply: QuestionReply) => void;
  /** A form from an MCP server, answered by its id: several may be open. */
  answerElicitation: (requestId: string, reply: ElicitationReply) => void;
  previewCheckpoint: (id: string) => void;
  restoreCheckpoint: (id: string) => void;
  cancelPreview: () => void;
  /** A click on a checkpoint line opens the panel with all the points. */
  openCheckpoints: () => void;
  openProcesses: () => void;
  editSummary: (text: string) => void;
  openFile: (path: string, line?: number) => void;
  openArtifact: (file: FileDelivery) => void;
  openPlan?: (key: string, plan: string) => void;
  /** Opens the agents panel on these subagents, by their `Task` call ids. */
  openAgents: (ids: string[]) => void;
  executePlan?: (editedPlan: string | null) => void;
  revisePlan?: (feedback: string, editedPlan: string | null) => void;
  /** Updates the task list in place and syncs changes to the core. */
  updateTodos?: (items: TodoItem[]) => void;
  retry: () => void;
};

export function Feed({
  feed,
  actions,
  ref,
  checkpointPreviewInPanel = false,
  promptShortcutsActive = true,
  planDraft = null,
}: {
  feed: FeedModel;
  actions: FeedActions;
  ref?: Ref<FeedJump>;
  checkpointPreviewInPanel?: boolean;
  promptShortcutsActive?: boolean;
  planDraft?: { key: string; text: string } | null;
}) {
  const handle = useRef<VListHandle>(null);
  const [stuck, setStuck] = useState(true);
  const [seen, setSeen] = useState(0);

  // Calls and reasoning between replies are one feed item (`core/work`).
  const blocks = useMemo(() => fold(visible(feed)), [feed.blocks]);
  const firstOpenElicitationId = useMemo(() => {
    const found = feed.blocks.find((b) => b.kind === "elicitation" && b.status === "open");
    return found && found.kind === "elicitation" ? found.request.id : null;
  }, [feed.blocks]);
  const busy = feed.state?.busy ?? false;
  const count = blocks.length;

  /**
   * While the person is at the bottom, the feed gives the scroll itself; other
   * movements are theirs. `commanded` is where we ourselves put the window last
   * time: a scroll noticeably above this point is a gesture of the person, not a
   * lagging measurement.
   */
  const stuckRef = useRef(stuck);
  const commanded = useRef<number | null>(null);
  const reading = useRef(false);
  /** Active programmatic jump to the bottom (mount or "Jump to bottom" click). */
  const jumping = useRef(false);
  const jumpPasses = useRef(0);
  const jumpTimer = useRef<number | null>(null);
  const initialJumped = useRef(false);
  const liveRow = busy && feed.turn !== null;
  // Index of the trailing `.feed-end` item inside `VList`.
  const endIndex = count + (liveRow ? 1 : 0);

  const clearJumpTimer = useCallback(() => {
    if (jumpTimer.current !== null) {
      window.clearTimeout(jumpTimer.current);
      jumpTimer.current = null;
    }
  }, []);

  const readState = useCallback((offset?: number): ScrollState => {
    const h = handle.current;
    const currentOffset = offset ?? (h ? h.scrollOffset : 0);
    return {
      offset: currentOffset,
      scrollSize: h ? h.scrollSize : currentOffset,
      viewportSize: h ? h.viewportSize : 0,
    };
  }, []);

  const finishJump = useCallback(() => {
    clearJumpTimer();
    jumping.current = false;
    jumpPasses.current = 0;
    const state = readState();
    if (stuckRef.current) {
      commanded.current = followTarget(state);
    }
  }, [clearJumpTimer, readState]);

  /**
   * Drives `VList` to the trailing `.feed-end` item using `scrollToIndex`, which
   * re-aligns automatically as `virtua` mounts and measures unvisited items.
   */
  const scrollToEnd = useCallback((isJump: boolean) => {
    const h = handle.current;
    if (!h || count === 0) return;
    if (isJump) {
      jumping.current = true;
      jumpPasses.current = 0;
      clearJumpTimer();
      // Safety net in case `onScrollEnd` never fires (e.g. already at bottom).
      jumpTimer.current = window.setTimeout(() => {
        if (!jumping.current) return;
        const state = readState();
        if (bottomGap(state) > SETTLED_PX && jumpPasses.current < MAX_JUMP_PASSES) {
          jumpPasses.current += 1;
          handle.current?.scrollToIndex(endIndex, { align: "end" });
          jumpTimer.current = window.setTimeout(finishJump, 180);
          return;
        }
        finishJump();
      }, 180);
    }
    h.scrollToIndex(endIndex, { align: "end" });
    commanded.current = followTarget(readState());
  }, [clearJumpTimer, count, endIndex, finishJump, readState]);

  useEffect(() => clearJumpTimer, [clearJumpTimer]);

  function releaseFollow() {
    const state = readState();
    // Never unpin or show "Jump to bottom" when the feed does not overflow.
    if (!canScroll(state)) return;
    clearJumpTimer();
    jumping.current = false;
    jumpPasses.current = 0;
    reading.current = true;
    stuckRef.current = false;
    commanded.current = null;
    setStuck(false);
  }

  /**
   * Keeps the viewport pinned to the bottom while `stuck` is true: on initial
   * mount, whenever new blocks or streamed deltas arrive, and when the live
   * timer row appears.
   */
  useEffect(() => {
    if (!stuck) return;
    setSeen(count);
    if (count === 0) return;
    if (!initialJumped.current) {
      initialJumped.current = true;
      scrollToEnd(true);
      return;
    }
    if (!jumping.current) {
      scrollToEnd(false);
    }
  }, [blocks, liveRow, stuck, count, scrollToEnd]);

  function onScroll(offset: number) {
    const state = readState(offset);
    // While a programmatic jump to the bottom is converging across virtualized
    // item measurements, ignore intermediate scroll readings so we do not
    // prematurely unpin halfway down a long conversation.
    if (jumping.current) {
      commanded.current = followTarget(state);
      return;
    }
    if (!canScroll(state)) {
      commanded.current = null;
      stuckRef.current = true;
      setStuck(true);
      setSeen(count);
      return;
    }
    let down = false;
    if (stuckRef.current) {
      // Sticking is not checked against a threshold from the bottom: the measured
      // bottom lags behind the real one, and a jerk of growth would cover the margin
      // in the middle of the stream. Only the person's movement up releases it, which
      // is what shouldHold keeps.
      down = shouldHold(state, commanded.current);
    } else if (!reading.current && shouldStick(state)) {
      down = true;
    }
    if (!down) commanded.current = null;
    stuckRef.current = down;
    setStuck(down);
    if (down) setSeen(count);
  }

  function onScrollEnd() {
    if (!jumping.current) return;
    const state = readState();
    // Newly mounted blocks near the bottom can expand after the first jump;
    // re-align until the viewport truly sits at the bottom.
    if (bottomGap(state) > SETTLED_PX && jumpPasses.current < MAX_JUMP_PASSES) {
      jumpPasses.current += 1;
      handle.current?.scrollToIndex(endIndex, { align: "end" });
      return;
    }
    finishJump();
  }

  /**
   * The jump handle reads blocks through a ref that is kept current: the factory is
   * frozen once and for all ([] at the end), and a `blocks` closed over on the first
   * render would stay silent about any block that arrived later — the whole fresh
   * conversation.
   */
  const blocksRef = useRef(blocks);
  blocksRef.current = blocks;

  useImperativeHandle(
    ref,
    () => ({
      jumpTo: (key: string) => {
        const at = blocksRef.current.findIndex((b) => b.key === key);
        if (at === -1) return;
        // The person has gone to look at the feed: letting go of the stickiness at
        // once, not by a scroll event — the target could have landed at the very bottom.
        clearJumpTimer();
        jumping.current = false;
        jumpPasses.current = 0;
        reading.current = true;
        stuckRef.current = false;
        commanded.current = null;
        handle.current?.scrollToIndex(at, { align: "start" });
        setStuck(false);
      },
    }),
    [clearJumpTimer],
  );

  const unread = Math.max(0, count - seen);

  return (
    <div
      className="feed-wrap"
      onClickCapture={(event) => {
        if (event.target instanceof Element && event.target.closest("button[aria-expanded]")) {
          releaseFollow();
        }
      }}
      onWheelCapture={(event) => {
        if (event.deltaY < 0) releaseFollow();
        else if (event.deltaY > 0) reading.current = false;
      }}
      onTouchStartCapture={() => { reading.current = false; }}
      onPointerDownCapture={(event) => {
        if (event.target === event.currentTarget.querySelector(".feed")) reading.current = false;
      }}
      onKeyDownCapture={(event) => {
        if (["ArrowUp", "PageUp", "Home"].includes(event.key)) releaseFollow();
        if (["ArrowDown", "PageDown", "End"].includes(event.key)) reading.current = false;
      }}
    >
      <VList
        className="feed"
        ref={handle}
        onScroll={onScroll}
        onScrollEnd={onScrollEnd}
        role="log"
        aria-live="polite"
      >
        {blocks.map((block, index) => (
          <div
            className={startsAgent(blocks, index) ? "block feed-item feed-turn" : "block feed-item"}
            data-kind={block.kind}
            id={block.key}
            key={block.key}
          >
            {startsAgent(blocks, index) && (
              <div className="label label-agent">{t("feed.agent")}</div>
            )}
            <Block
              block={block}
              feed={feed}
              preview={checkpointPreviewInPanel ? null : feed.preview}
              actions={actions}
              live={isLiveWork(blocks, index, busy)}
              copyable={block.kind === "agent" && closesReply(blocks, index, busy)}
              replyText={block.kind === "agent" ? replyText(blocks, index) : ""}
              promptShortcutsActive={promptShortcutsActive}
              firstOpenElicitationId={firstOpenElicitationId}
              planDraft={planDraft}
            />
          </div>
        ))}
        {/* A running turn counts up under everything it has said so far. */}
        {busy && feed.turn && (
          <div className="block feed-item" key="turn-live">
            <TurnLive startedAt={feed.turn.startedAt}>
              <ProcessStatus processes={feed.processes} onOpen={actions.openProcesses} />
            </TurnLive>
          </div>
        )}
        {/* Air between the last block and the composer. A feed item of its own,
            not a margin of the last block: that stops being the last with each
            new one, and its height would change under the scroll stuck to the
            bottom. */}
        <div className="feed-end" key="feed-end" aria-hidden="true" />
      </VList>

      {!stuck && (
        <button
          type="button"
          className="btn btn-small feed-jump"
          onClick={() => {
            reading.current = false;
            stuckRef.current = true;
            setSeen(count);
            setStuck(true);
            scrollToEnd(true);
          }}
        >
          {t("feed.jump")}{unread > 0 && <> · {unread}</>}
        </button>
      )}
    </div>
  );
}

/** Blocks that the agent says, not the feed and not the person. */
const AGENT_SIDE = new Set(["agent", "work", "agents", "todos", "plan", "shown"]);

/**
 * The `Yaca` label is put on a reply once, not above each block: an agent that
 * introduces itself before every line of a report reads as a stutterer.
 *
 * The first block of a reply is not necessarily text: most often it is the turn's
 * work, and the label belongs to it.
 */
function startsAgent(blocks: FeedItem[], index: number): boolean {
  if (!AGENT_SIDE.has(blocks[index].kind)) return false;
  const before = blocks[index - 1];
  return before === undefined || !AGENT_SIDE.has(before.kind);
}

function Block({
  block,
  feed,
  preview,
  actions,
  live,
  copyable,
  replyText,
  promptShortcutsActive,
  firstOpenElicitationId,
  planDraft,
}: {
  block: FeedItem;
  feed: FeedModel;
  preview: FeedModel["preview"];
  actions: FeedActions;
  /** Only for the turn's work: the turn is still writing it. */
  live: boolean;
  /** Only for the agent's text: it is what ends a reply. */
  copyable: boolean;
  replyText: string;
  promptShortcutsActive: boolean;
  firstOpenElicitationId: string | null;
  planDraft: { key: string; text: string } | null;
}) {
  switch (block.kind) {
    case "human":
      return <HumanMessage text={block.text} attachments={block.attachments} />;

    case "agent":
      return <AgentText text={block.text} copyable={copyable} replyText={replyText} onOpenFile={actions.openFile} />;

    case "work":
      return (
        <Work
          steps={block.steps}
          live={live}
          preview={preview}
          actions={actions}
          pendingCallId={feed.request?.callId ?? null}
        />
      );

    case "agents":
      return <AgentsPlate rows={block.rows} onOpen={actions.openAgents} />;

    case "todos":
      return <Todos items={block.items} onUpdate={actions.updateTodos} />;

    case "permission":
      return (
        <Permission
          request={block.request}
          active={promptShortcutsActive && feed.request?.id === block.request.id}
          onAnswer={(answer) => actions.answer(block.request.id, answer)}
        />
      );

    case "question":
      return (
        <Question
          request={block.request}
          status={block.status}
          reply={block.reply}
          active={
            promptShortcutsActive &&
            feed.request === null &&
            feed.question?.id === block.request.id
          }
          onAnswer={(reply) => actions.answerQuestion(block.request.id, reply)}
        />
      );

    case "elicitation":
      return (
        <Elicitation
          request={block.request}
          status={block.status}
          active={
            promptShortcutsActive &&
            feed.request === null &&
            feed.question === null &&
            firstOpenElicitationId === block.request.id
          }
          onAnswer={(reply) => actions.answerElicitation(block.request.id, reply)}
        />
      );

    case "checkpointCreating":
      return <div className="divider" role="status"><span className="spinner" aria-hidden="true" /> {t("ckpt.creating")}</div>;

    case "checkpoint":
      return (
        <Checkpoint
          block={block}
          preview={preview}
          onPreview={actions.previewCheckpoint}
          onRestore={actions.restoreCheckpoint}
          onCancel={actions.cancelPreview}
          onOpenPanel={actions.openCheckpoints}
        />
      );

    case "restored":
      return (
        <div className="divider">
          {tp("ckpt.restored", block.files, { time: timeOf(block.at) })}
        </div>
      );

    case "compacted":
      return (
        <Compaction
          summary={block.summary}
          freed={block.freed}
          onEdit={actions.editSummary}
        />
      );

    case "plan": {
      const editedText = planDraft && planDraft.key === block.key && planDraft.text.trim() !== block.plan.trim()
        ? planDraft.text
        : null;
      return (
        <PlanBlock
          plan={block.plan}
          edited={editedText !== null}
          busy={feed.state?.busy ?? false}
          onOpen={() => actions.openPlan?.(block.key, block.plan)}
          onExecute={() => actions.executePlan?.(editedText)}
        />
      );
    }

    case "shown":
      return <ShownText block={block} onOpen={actions.openFile} />;

    case "sent":
      return <SentFile file={block.file} onOpen={actions.openArtifact} />;

    case "error":
      return (
        <ErrorBlock
          code={block.code}
          message={block.message}
          retryable={block.retryable}
          onRetry={actions.retry}
        />
      );

    case "retry":
      return (
        <div className="divider">
          {t("err.retry_in", {
            seconds: Math.round(block.delayMs / 1000),
            attempt: block.attempt,
            of: block.of,
          })}
        </div>
      );

    case "stopped":
      return <Simple textKey="err.stopped" />;

    case "route":
      return <RouteNote block={block} />;

    case "hook":
      return <HookNote block={block} />;

    case "turnTime":
      return <TurnTime startedAt={block.startedAt} endedAt={block.endedAt}>
        {!feed.turn && [...feed.blocks].reverse().find((item) => item.kind === "turnTime")?.key === block.key &&
          <ProcessStatus processes={feed.processes} onOpen={actions.openProcesses} />}
      </TurnTime>;
  }
}
