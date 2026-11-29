/**
 * Small blocks of the feed: §5.1, §5.2, §5.6, §5.8, §5.10, §5.11.
 *
 * Each of them is a few lines of markup over what the reducer has already
 * computed, so they live together. The action group and the permission request
 * live apart: they have state of their own.
 */

import { CaretDown, CaretRight, Check, Circle, Copy } from "@phosphor-icons/react";
import { useState } from "react";

import type { FeedBlock } from "../core/feed";
import type { CheckpointChange } from "../core/client";
import { t, type Key } from "../i18n";
import { reasonText, willDo } from "./checkpoint";
import type { OpenReference } from "./FileReferences";
import { timeOf, tokens } from "./format";
import { Markdown } from "./Markdown";
import { Attachment } from "./Attachment";
import { CodeBlock } from "./CodeBlock";
import { useCopy } from "./useCopy";
import { errorMessage } from "./errorMessage";

/**
 * The row of actions under a message, which today is one: copy its text.
 *
 * An icon without a caption, so it needs a name (§14); `title` gives the same
 * to the mouse.
 */
function MessageActs({ text }: { text: string }) {
  const { copied, copy } = useCopy();
  const copyLabel = t(copied ? "feed.copied" : "feed.copy");

  return (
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
  );
}

/**
 * §5.1. The message stands at the right edge of the column as a slip of
 * lighter paper, with copy under it.
 */
export function HumanMessage({ text, attachments }: { text: string; attachments: string[] }) {
  return (
    <>
      <div className="label label-you">{t("feed.you")}</div>
      <div className="human">
        {attachments.length > 0 && (
          <div className="attachments">
            {attachments.map((path) => (
              <Attachment key={path} path={path} />
            ))}
          </div>
        )}
        {text}
      </div>
      <MessageActs text={text} />
    </>
  );
}

/**
 * §5.2. `copyable` is set on the text that closes a reply: what gets copied is
 * the whole answer as the model wrote it, markdown and all, every piece of it
 * and not only the last one.
 */
export function AgentText({
  text,
  copyable,
  replyText,
  onOpenFile,
}: {
  text: string;
  copyable: boolean;
  /** What the copy button takes: the whole reply, not only this piece. */
  replyText: string;
  onOpenFile?: OpenReference;
}) {
  return (
    <>
      <Markdown text={text} onOpenFile={onOpenFile} />
      {copyable && <MessageActs text={replyText} />}
    </>
  );
}

/**
 * A file's text the agent showed (`SendText`): where it is from, then the text.
 *
 * The line above is what tells it from the agent's own words, so it is always
 * there. Markdown is drawn as the answer is; anything else is a file's text
 * and stands as a code block, in the file's language.
 */
export function ShownText({
  block,
  onOpen,
}: {
  block: Extract<FeedBlock, { kind: "shown" }>;
  onOpen: OpenReference;
}) {
  const whole = block.lines === block.total;
  const extension = block.path.split(".").pop()?.toLowerCase() ?? "";
  return (
    <div className="shown">
      <div className="shown-head">
        {block.command !== null ? (
          // A command's output has no file to open: its line is the name.
          <span className="shown-path shown-command">$ {block.command}</span>
        ) : (
          <button className="shown-path" onClick={() => onOpen(block.path)}>
            {block.path}
          </button>
        )}
        {!whole && (
          <span className="shown-lines">
            {t("shown.lines", {
              from: block.firstLine,
              to: block.firstLine + block.lines - 1,
              total: block.total,
            })}
          </span>
        )}
      </div>
      {block.command === null && MARKDOWN.has(extension) ? (
        <Markdown text={block.text} onOpenFile={onOpen} />
      ) : (
        <CodeBlock text={block.text} info={extension} />
      )}
    </div>
  );
}

const MARKDOWN = new Set(["md", "markdown"]);

/** §5.6: updated in place, no new block is created. */
export function Todos({ items }: { items: { content: string; status: string }[] }) {
  const [open, setOpen] = useState(true);
  const completed = items.filter((item) => item.status === "completed").length;

  return (
    <div className="todos">
      <button
        type="button"
        className="todos-head"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <span className="todos-title">{t("todo.title")}</span>
        <span className="todos-count">
          {completed}/{items.length}
        </span>
        <span className="caret">{open ? <CaretDown size={12} /> : <CaretRight size={12} />}</span>
      </button>
      {open && (
        <div className="todos-list">
          {items.map((item, index) => {
            const cls =
              item.status === "completed"
                ? "todo todo-done"
                : item.status === "inProgress"
                  ? "todo todo-now"
                  : "todo todo-next";
            const mark =
              item.status === "completed" ? (
                <Check size={12} weight="bold" />
              ) : item.status === "inProgress" ? (
                <Circle size={11} weight="fill" />
              ) : (
                <Circle size={11} />
              );
            return (
              <div className={cls} key={index}>
                <span className={item.status === "inProgress" ? "todo-mark pulse" : "todo-mark"}>
                  {mark}
                </span>
                <span className="todo-text">{item.content}</span>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** §5.8: a thin divider line with an offer to roll back. */
export function Checkpoint({
  block,
  preview,
  onPreview,
  onRestore,
  onCancel,
  onOpenPanel,
}: {
  block: Extract<FeedBlock, { kind: "checkpoint" }>;
  preview: { id: string; files: CheckpointChange[] } | null;
  onPreview: (id: string) => void;
  onRestore: (id: string) => void;
  onCancel: () => void;
  /** §1.1: the line itself leads to the panel with all the points, the button on
      the right — to the rollback to this one. Two targets on one line, as §5.8
      draws them. */
  onOpenPanel: () => void;
}) {
  const { checkpoint } = block;
  const asking = preview?.id === checkpoint.id;

  return (
    <div>
      <div className="divider">
        <button
          className="divider-open"
          onClick={onOpenPanel}
          title={t("ckpt.open_panel")}
        >
          <span className="divider-dot"><Circle size={6} weight="fill" /></span>
          <span>{timeOf(checkpoint.at)}</span>
          <span>·</span>
          <span className="divider-reason">{reasonText(checkpoint.reason)}</span>
        </button>
        <span className="divider-line" />
        <button
          className="divider-action"
          onClick={() => onPreview(checkpoint.id)}
        >
          {t("ckpt.restore_here")}
        </button>
      </div>

      {/* §5.8: a rollback shows the list of affected files and requires
          confirmation — before anything has happened. */}
      {asking && (
        <div className="confirm">
          <div className="confirm-title">
            {t("ckpt.confirm_title", { time: timeOf(checkpoint.at) })}
          </div>
          {preview.files.length === 0 ? (
            <div className="confirm-list">{t("ckpt.confirm_nothing")}</div>
          ) : (
            <div className="confirm-list">
              {preview.files.map((file) => (
                <div className="confirm-file" key={file.path}>
                  <span>{file.path}</span>
                  <span className="confirm-what">{willDo(file)}</span>
                </div>
              ))}
            </div>
          )}
          <div className="error-actions">
            <button className="btn" onClick={onCancel}>
              {t("ckpt.confirm_no")}
            </button>
            <button
              className="btn btn-accent"
              onClick={() => onRestore(checkpoint.id)}
            >
              {t("ckpt.confirm_yes")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

/** §5.11: a divider, with the summary under it that can be corrected. */
export function Compaction({
  summary,
  freed,
  onEdit,
}: {
  summary: string;
  freed: number;
  onEdit: (text: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<string | null>(null);

  return (
    <div>
      <button className="divider" onClick={() => setOpen(!open)}>
        <span>{t("compact.divider", { tokens: tokens(freed) })}</span>
        <span className="caret">{open ? <CaretDown size={12} /> : <CaretRight size={12} />}</span>
      </button>

      {open && (
        <div className="summary-box">
          {draft === null ? (
            <>
              {summary}
              <div className="error-actions">
                <button className="btn btn-small" onClick={() => setDraft(summary)}>
                  {t("compact.edit")}
                </button>
              </div>
            </>
          ) : (
            <>
              <textarea value={draft} onChange={(e) => setDraft(e.target.value)} />
              <div className="error-actions">
                <button className="btn btn-small" onClick={() => setDraft(null)}>
                  {t("compact.cancel")}
                </button>
                <button
                  className="btn btn-small btn-accent"
                  onClick={() => {
                    onEdit(draft);
                    setDraft(null);
                  }}
                >
                  {t("compact.save")}
                </button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}

/** §5.10: title, the technical detail in monospace, actions. */
export function ErrorBlock({
  code,
  message,
  retryable,
  onRetry,
}: {
  code: string;
  message: string;
  retryable: boolean;
  onRetry: () => void;
}) {
  const explanation = errorMessage(code);
  return (
    <div className="error" role="alert">
      <div className="error-title">{t("err.title")}</div>
      <div className="error-explanation">{explanation ?? (message || t("err.failed_help"))}</div>
      <details className="error-detail">
        <summary>{t("err.details")}</summary>
        <div>{code}</div>
        {message && <div>{message}</div>}
      </details>
      {retryable && (
        <div className="error-actions">
          <button className="btn btn-small" onClick={onRetry}>
            {t("err.retry")}
          </button>
        </div>
      )}
    </div>
  );
}

export function Simple({ textKey }: { textKey: Key }) {
  return <div className="divider">{t(textKey)}</div>;
}

/**
 * A hook's word where no call row stands: a message it kept from the model, a
 * turn it sent back to work, or what it had to say. A project hook comes with
 * an empty `plugin`.
 */
export function HookNote({
  block,
}: {
  block: { plugin: string; event: string; text: string; blocked: boolean };
}) {
  const project = block.plugin === "";
  const backToWork = block.event === "Stop" || block.event === "SubagentStop";
  const label = !block.blocked
    ? project
      ? t("hook.project_said", { event: block.event })
      : t("hook.said", { plugin: block.plugin, event: block.event })
    : backToWork
      ? project
        ? t("hook.project_blocked_stop")
        : t("hook.blocked_stop", { plugin: block.plugin })
      : project
        ? t("hook.project_blocked_prompt")
        : t("hook.blocked_prompt", { plugin: block.plugin });
  return (
    <div className="hook-note" data-blocked={block.blocked || undefined}>
      <span className="hook-note-who">{label}</span> {block.text}
    </div>
  );
}

/**
 * Which model answers this turn, when a router chose it. Quiet, like the other
 * notes of the feed: it says who is about to write, and is not an event of the
 * work itself.
 */
export function RouteNote({
  block,
}: {
  block: { route: string | null; model: string };
}) {
  return (
    <div className="route-note">
      {t("routing.chip", {
        route: block.route ?? t("routing.default_route"),
        model: block.model,
      })}
    </div>
  );
}
