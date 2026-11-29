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

import { CaretDown, CaretRight, Check, Copy } from "@phosphor-icons/react";
import { useState } from "react";

import type { ActionRow } from "../core/feed";
import { inProcessesPanel } from "../core/backgroundCommands";
import { t, tp } from "../i18n";
import { caption, fileChildren, isFileRow, rowCounts, rowFiles } from "./captions";
import { ActionNotices } from "./ActionNotice";
import { actionNotices, diagnosticsForPath, type ActionNotice } from "./editNotices";
import { actionFailed, activityPath, pathKey, uniqueFileNames } from "./fileActivity";
import { LspBadge } from "./LspBadge";
import { CodeBlock } from "./CodeBlock";
import { Diff } from "./Diff";
import { baseName, durationOf, plainPath } from "./format";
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
  fileDetail,
}: {
  row: ActionRow;
  onOpenFile: (path: string, line?: number) => void;
  inheritedNotices?: ActionNotice[];
  displayName?: string;
  pendingCallId?: string | null;
  fileDetail?: {
    label: string;
    directoryPrefix: string;
    sharedName: boolean;
    attempt?: number;
    open: boolean;
    onToggle: () => void;
  };
}) {
  const pendingPermission = pendingCallId != null && pendingCallId === row.callId;
  const running = row.state === "running" || pendingPermission;
  const [expanded, setExpanded] = useState(false);
  const open = fileDetail?.open ?? expanded;
  const counts = rowCounts(row);
  const files = rowFiles(row);
  // What the model asked and what came back must not look alike: the request
  // (a command, a pattern, a path) sits in a framed box, and under it the
  // tool's answer is plain text. `Bash` adds a prompt. A row with a diff keeps
  // its path as a plain line: the diff is its own answer.
  const prompt = row.tool === "Bash";
  // A row about a file is laid out around the file's name: the counters and
  // the caret stand right after it, and the body is the path and, framed, the
  // file's lines — never a command box.
  const file = isFileRow(row);
  // What was read is drawn like a diff — numbers in a gutter, text in the
  // file's colours — not as the padded listing the tool wrote for the model.
  const read = row.tool === "Read" && row.state === "done" ? parseRead(row.output) : null;
  // A rename shows its files, each a row with its own diff, in place of the
  // list the tool wrote for the model: the rows are that list.
  const fileRows = fileChildren(row);
  const childNames = uniqueFileNames(fileRows.flatMap((child) => child.fact ? [child.fact.path] : []));
  const boxed = !file;
  const path = row.fact?.path ?? row.target ?? "";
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
        onClick={fileDetail?.onToggle ?? (() => setExpanded(!open))}
      >
        <RowSign row={row} />
        {/* A click on the file name opens the file panel, a click elsewhere
            expands the row. Names of tools without a fact are not clickable. */}
        <span className="row-caption">{fileDetail ? <>
          <span className="file-detail-directory">{fileDetail.label.slice(0, fileDetail.label.lastIndexOf("/") + 1)}</span>
          <span className={fileDetail.sharedName ? "file-detail-name row-dim" : "file-detail-name"}>
            {baseName(fileDetail.label)}
          </span>
          {fileDetail.attempt !== undefined && <span className="row-dim"> · #{fileDetail.attempt}</span>}
          {actionFailed(row) && <span className="group-failed"> · {tp("group.failed", 1)}</span>}
        </> : caption(row, onOpenFile, displayName)}</span>
        {counts && (
          <span className="counts counts-pill">
            <span className="count-add">+{counts.added}</span>
            <span className="count-del">−{counts.removed}</span>
          </span>
        )}
        {files !== null && <span className="counts">{tp("row.files", files)}</span>}
        {row.state === "done" && row.meta?.durationMs != null && (
          <span className="row-duration">{durationOf(row.meta.durationMs)}</span>
        )}
        <LspBadge compactClean={!!fileDetail}
          notices={fileRows.length ? notices.filter((notice) => notice.kind !== "lsp-clean") : notices} />
        <span className="caret">{open ? <CaretDown size={12} /> : <CaretRight size={12} />}</span>
      </button>

      {open && (
        <div className={boxed ? "row-body row-body-cmd" : "row-body row-body-file"}>
          {/* The body's first line is the full path or the full command. */}
          {row.target && !boxed && !fileDetail && (
            <div className="row-target">{plainPath(row.target)}</div>
          )}

          {boxed && (row.target || (hasBoxedOutput && (row.output.trim() || showEmpty || row.meta?.truncated))) && (
            <div className="cmd-well">
              {row.target && (
                <CommandHeader
                  command={prompt ? row.target : plainPath(row.target)}
                  prompt={prompt}
                />
              )}
              {hasBoxedOutput && (
                row.output.trim() ? (
                  <CodeBlock text={row.output} error={row.state === "failed"} plain />
                ) : showEmpty ? (
                  <div className="cmd-well-empty">{t("row.no_output")}</div>
                ) : null
              )}
              {row.meta?.truncated && !row.diff && (
                <div className="row-truncated-bar">
                  <span className="row-truncated">{t("row.truncated")}</span>
                </div>
              )}
            </div>
          )}

          {/* What the model looked at, the person sees too: "read a screenshot"
              without the screenshot is a report with nothing to check it against. */}
          {row.tool === "ReadImage" && row.target && row.state === "done" && (
            <Thumb path={row.target} />
          )}
          {/* And what a tool handed back as images — a page's screenshot:
              the files the core kept of them (`ToolMeta.pictures`). */}
          {row.state === "done" &&
            row.meta?.pictures?.map((path) => <Thumb key={path} path={path} />)}

          {fileRows.length > 0 ? (
            <div className="group-list">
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
          ) : !boxed ? (
            <>
              {row.output.trim() ? (
                <CodeBlock text={row.output} error={row.state === "failed"} />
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
            directoryPrefix={fileDetail?.directoryPrefix}
            notices={fileRows.length ? notices.filter((notice) =>
              !fileRows.some((child) =>
                notice.path === child.fact?.path || diagnosticsForPath([notice], child.fact?.path ?? "").length > 0)) : notices}
            onOpenFile={onOpenFile}
          />

          {/* The reason an action did not go through is shown in full: the caption
              cuts it to one line, and there is nothing to fix from a truncated text. */}
          {row.message && row.state !== "denied" && row.state !== "stopped" && (
            <div className="row-target row-dim">{row.message}</div>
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
    <div className="cmd-well-head">
      <pre className="cmd-well-cmd">
        {prompt && <span className="cmd-prompt">$ </span>}
        {command}
      </pre>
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
