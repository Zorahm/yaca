/**
 * The mark at the left of an action row: what kind of thing the action is.
 *
 * It repeats what the caption already says, so it is hidden from assistive
 * technology: it is a second channel, never the only one (§14).
 *
 * A row that is running keeps its own glyph, thinned: what kind of thing is
 * happening is still worth seeing while it happens. The caption of a running
 * row carries the shimmer instead (`.text-shimmer`).
 * Everything else is grey and differs by shape; a failure is an XCircle in the
 * error colour, and is also its own shape, because a state resting on colour
 * alone is a state half the readers cannot see.
 */

import {
  FileText,
  Globe,
  Image as ImageIcon,
  MagnifyingGlass,
  Monitor,
  PencilSimple,
  Terminal,
  Trash,
  Wrench,
  XCircle,
} from "@phosphor-icons/react";

import type { ActionRow } from "../core/feed";
import { isImageRead } from "./captions";

export function isCuaDriverTool(tool: string): boolean {
  const lower = tool.toLowerCase();
  return lower.startsWith("mcp__cua-driver__") || lower.startsWith("mcp__cua_driver__");
}

function iconFor(tool: string, imageRead: boolean) {
  if (imageRead) return ImageIcon;
  if (tool.startsWith("Bash")) return Terminal;
  if (isCuaDriverTool(tool)) {
    return Monitor;
  }
  switch (tool) {
    case "Read":
      return FileText;
    case "Grep":
    case "Glob":
    case "SearchMessage":
      return MagnifyingGlass;
    case "Edit":
    case "Write":
    case "NotebookEdit":
    case "Rename":
    case "Move":
    case "ExtractMessage":
      return PencilSimple;
    case "Delete":
    case "DeleteDir":
      return Trash;
    case "WebFetch":
    case "WebSearch":
    case "verify_http":
      return Globe;
    case "ComputerObserve":
    case "ComputerAct":
    case "ComputerWindow":
    case "verify_browser":
      return Monitor;
    case "verify_process":
    case "verify_exec":
      return Terminal;
    default:
      return Wrench;
  }
}

/** The sign of one action row, in the row's own left column. */
export function RowSign({ row }: { row: ActionRow }) {
  const imageRead = isImageRead(row);
  const running = row.state === "running";
  // A finished image read already carries its image icon inline right before
  // the clickable filename (`Analyzed [img] shot.png`), so avoid a duplicate sign.
  if (imageRead && row.state === "done") return null;

  const failed = row.state === "failed";
  const refused = row.state === "rejected" || row.state === "denied" || row.state === "stopped";
  const classes = ["sign", failed ? "sign-failed" : "", running ? "sign-live" : ""];
  if (refused) classes.push("sign-refused");
  const Icon = failed ? XCircle : iconFor(row.tool, imageRead);
  return (
    <span className={classes.filter(Boolean).join(" ")} aria-hidden="true">
      <Icon size={14} />
    </span>
  );
}

/** Running right now. Same 14 px box as a glyph, so the caption does not move. */
export function Spinner() {
  return (
    <span className="sign" aria-hidden="true">
      <span className="spinner" />
    </span>
  );
}
