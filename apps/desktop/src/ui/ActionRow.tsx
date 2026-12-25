/**
 * Action row and its expansion.
 *
 * The expansion happens inside the group: the row grows downward, the neighbours
 * stay in place. Rows open only on request, so arriving calls and results do
 * not expand the feed while someone is reading it.
 *
 * There is no `Task` row here: subagents stand in the feed as a plate
 * (`AgentsPlate`), and their actions are these same rows in the agents panel.
 */

import { CaretRight, Check, Copy, ShieldCheck } from "@phosphor-icons/react";
import { useState } from "react";

import type { ActionRow } from "../core/feed";
import { inProcessesPanel } from "../core/backgroundCommands";
import { t, tp } from "../i18n";
import {
  caption,
  fileChildren,
  filePath,
  isFileRow,
  isImageRead,
  rowCounts,
  rowFiles,
  rowSources,
} from "./captions";
import { ActionNotices } from "./ActionNotice";
import { actionNotices, diagnosticsForPath, type ActionNotice } from "./editNotices";
import { activityPath, pathKey, uniqueFileNames } from "./fileActivity";
import { LspBadge } from "./LspBadge";
import { stripAnsi } from "./ansi";
import { CodeBlock } from "./CodeBlock";
import { Diff } from "./Diff";
import { plainPath } from "./format";
import { parseRead } from "./readOutput";
import { RowSign } from "./RowSign";
import { Thumb } from "./Thumb";
import { useCopy } from "./useCopy";

export function ActionRowView({
  row,
  onOpenFile,
  inheritedNotices = [],
  displayName,
  pendingCallId = null,
  defaultOpen = false,
}: {
  row: ActionRow;
  onOpenFile: (path: string, line?: number) => void;
  inheritedNotices?: ActionNotice[];
  displayName?: string;
  pendingCallId?: string | null;
  defaultOpen?: boolean;
}) {
  const pendingPermission = pendingCallId != null && pendingCallId === row.callId;
  const running = row.state === "running" || pendingPermission;
  const [open, setOpen] = useState(defaultOpen);
  const counts = rowCounts(row);
  const files = rowFiles(row);
  const sources = rowSources(row);
  // What the model asked and what came back must not look alike: the request
  // (a command, a pattern, a path) sits in a framed box, and under it the
  // tool's answer is plain text. `Bash` adds a prompt. A row with a diff keeps
  // its path as a plain line: the diff is its own answer.
  const prompt = row.tool === "Bash";
  // A row about a file is laid out around the file's name: the counters and
  // the caret stand right after it, and the body is the path and, framed, the
  // file's lines — never a command box.
  const file = isFileRow(row);
  const imageRead = isImageRead(row);
  // What was read is drawn like a diff — numbers in a gutter, text in the
  // file's colours — not as the padded listing the tool wrote for the model.
  const read =
    row.tool === "Read" && row.state === "done" && !imageRead ? parseRead(row.output) : null;
  const pictures =
    row.state === "done"
      ? row.meta?.pictures?.length
        ? row.meta.pictures
        : row.tool === "ReadImage" && row.target
          ? [row.target]
          : []
      : [];
  // A rename shows its files, each a row with its own diff, in place of the
  // list the tool wrote for the model: the rows are that list.
  const fileRows = fileChildren(row);
  const childNames = uniqueFileNames(fileRows.flatMap((child) => child.fact ? [child.fact.path] : []));
  const boxed = !file;
  const openablePath = filePath(row);
  const path = openablePath ?? row.fact?.path ?? row.target ?? "";
  const notices = [...actionNotices(row), ...inheritedNotices.filter((notice) =>
    notice.path === path || diagnosticsForPath([notice], path).length > 0)];

  if (inProcessesPanel(row)) return null;

  const hasBoxedOutput = fileRows.length === 0 && !row.diff && !read;
  const showEmpty = !running && hasBoxedOutput && !row.output.trim();

  return (
    <div className={["row", open && "row-open"].filter(Boolean).join(" ")}>
      <button
        className={file ? "row-head row-head-file" : "row-head"}
        aria-expanded={open}
        title={file && path ? plainPath(path) : undefined}
        onClick={() => setOpen(!open)}
      >
        <RowSign row={row} />
        {/* A click on the file name opens the file panel, a click elsewhere
            expands the row. Names of tools without a fact are not clickable. */}
        <span className="row-caption">
          <span
            className={[
              "row-caption-text",
              imageRead && "row-caption-image",
              running && "text-shimmer",
            ].filter(Boolean).join(" ")}
          >
            {caption(row, onOpenFile, displayName)}
          </span>
          {row.decisionReviewed && (
            <span
              className="row-decision-shield"
              role="img"
              aria-label={t("row.decision_verified")}
              title={t("row.decision_verified")}
            >
              <ShieldCheck size={14} weight="fill" aria-hidden="true" />
            </span>
          )}
        </span>
        {counts && (counts.added > 0 || counts.removed > 0) && (
          <span className="counts">
            {counts.added > 0 && <span className="count-add">+{counts.added}</span>}
            {counts.removed > 0 && <span className="count-del">−{counts.removed}</span>}
          </span>
        )}
        {files !== null && <span className="counts">{tp("row.files", files)}</span>}
        {sources !== null && <span className="counts">{tp("row.sources", sources)}</span>}
        <LspBadge
          notices={fileRows.length ? notices.filter((notice) => notice.kind !== "lsp-clean") : notices}
        />
        <span className="caret" aria-hidden="true"><CaretRight size={12} /></span>
      </button>

      {open && (
        <div className={boxed ? "row-body row-body-cmd" : "row-body row-body-file"}>
          {/* The body's first line is the full path or the full command. */}
          {(openablePath || row.target) && !boxed && (
            openablePath ? (
              <button
                type="button"
                className="row-target row-target-open"
                onClick={() => onOpenFile(openablePath)}
              >
                {plainPath(openablePath)}
              </button>
            ) : row.target ? (
              <div className="row-target">{plainPath(row.target)}</div>
            ) : null
          )}

          {boxed && row.target && (
            <CommandHeader
              command={prompt ? row.target : plainPath(row.target)}
              prompt={prompt}
            />
          )}

          {boxed && hasBoxedOutput && (
            row.output.trim() ? (
              <CommandOutput
                output={row.output}
                error={row.state === "failed"}
                truncated={Boolean(row.meta?.truncated && !row.diff)}
              />
            ) : showEmpty ? (
              <div className="cmd-empty">{t("row.no_output")}</div>
            ) : null
          )}

          {boxed && row.meta?.truncated && !row.diff && !row.output.trim() && (
            <div className="row-truncated-bar">
              <span className="row-truncated">{t("row.truncated")}</span>
            </div>
          )}

          {/* What the model looked at or a tool handed back as images (`ToolMeta.pictures`,
              or legacy `ReadImage` target): a click opens it in the side file panel. */}
          {pictures.map((pic) => (
            <Thumb key={pic} path={pic} revision={row.callId} onOpen={onOpenFile} />
          ))}

          {fileRows.length > 0 ? (
            <div className="row-children">
              {fileRows.map((child) => {
                const childPath = activityPath(child);
                return <ActionRowView key={child.callId} row={child} onOpenFile={onOpenFile}
                  inheritedNotices={notices} displayName={childPath ? childNames.get(pathKey(childPath)) : undefined}
                  pendingCallId={pendingCallId} />;
              })}
            </div>
          ) : row.diff ? (
            <Diff diff={row.diff} soft path={path || undefined}
              diagnostics={diagnosticsForPath(notices, path)} />
          ) : read ? (
            <>
              <Diff
                body={{ lines: read.lines, truncated: false }}
                soft
                path={row.target ?? undefined}
              />
              {read.note && <div className="row-target row-dim row-note">{read.note}</div>}
            </>
          ) : imageRead && row.state === "done" ? (
            row.output.trim() ? (
              <div className="row-target row-dim">{row.output.trim()}</div>
            ) : null
          ) : !boxed ? (
            <>
              {row.output.trim() ? (
                <CodeBlock text={stripAnsi(row.output)} />
              ) : !running ? (
                <div className="row-target row-dim">{t("row.no_output")}</div>
              ) : null}
              {row.meta?.truncated && (
                <div className="row-truncated-bar">
                  <span className="row-truncated">{t("row.truncated")}</span>
                </div>
              )}
            </>
          ) : null}

          <ActionNotices
            diff={row.diff}
            path={path}
            notices={fileRows.length ? notices.filter((notice) =>
              !fileRows.some((child) =>
                notice.path === child.fact?.path || diagnosticsForPath([notice], child.fact?.path ?? "").length > 0)) : notices}
            onOpenFile={onOpenFile}
          />

          {/* The reason an action did not go through is shown in full: the caption
              cuts it to one line, and there is nothing to fix from a truncated text. */}
          {row.message && row.state !== "denied" && row.state !== "stopped" && (
            <div className={row.state === "failed" ? "row-target row-error-message" : "row-target row-dim"}>
              {stripAnsi(row.message)}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function CommandHeader({ command, prompt }: { command: string; prompt: boolean }) {
  const { copied, copy } = useCopy();
  const label = t(copied ? "feed.copied" : "row.copy_cmd");

  return (
    <div className="cmd-input">
      {prompt && <span className="cmd-prompt" aria-hidden="true">$</span>}
      <pre className="cmd-input-code">{command}</pre>
      <button
        type="button"
        className="cmd-copy"
        aria-label={label}
        title={label}
        onClick={() => copy(command)}
      >
        {copied ? <Check size={13} weight="bold" /> : <Copy size={13} />}
      </button>
    </div>
  );
}

function CommandOutput({
  output,
  error,
  truncated,
}: {
  output: string;
  error: boolean;
  truncated: boolean;
}) {
  const { copied, copy } = useCopy();
  const label = t(copied ? "feed.copied" : "feed.copy");
  const clean = stripAnsi(output);

  return (
    <div className={error ? "cmd-output cmd-output-error" : "cmd-output"}>
      <div className="cmd-output-head">
        <span className="cmd-output-label">{t("row.output")}</span>
        {truncated && <span className="row-truncated">{t("row.truncated")}</span>}
        <button
          type="button"
          className="cmd-copy"
          aria-label={label}
          title={label}
          onClick={() => copy(clean)}
        >
          {copied ? <Check size={13} weight="bold" /> : <Copy size={13} />}
        </button>
      </div>
      <CodeBlock text={clean} plain hideCopy />
    </div>
  );
}
