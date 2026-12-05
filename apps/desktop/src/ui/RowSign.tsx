/**
 * The mark at the left of an action row: what kind of thing the action is.
 *
 * It repeats what the caption already says, so it is hidden from assistive
 * technology: it is a second channel, never the only one (§14).
 *
 * A row that is running shows a spinner in the same box instead of its glyph:
 * "something is happening right now" is the one state worth a moving mark.
 * Everything else is grey and differs by shape; a failure is an XCircle in the
 * error colour, and is also its own shape, because a state resting on colour
 * alone is a state half the readers cannot see.
 */

import {
  FileText,
  Globe,
  MagnifyingGlass,
  Monitor,
  PencilSimple,
  Terminal,
  Trash,
  Wrench,
  XCircle,
} from "@phosphor-icons/react";

import type { ActionRow } from "../core/feed";

function iconFor(tool: string) {
  if (tool.startsWith("Bash")) return Terminal;
  switch (tool) {
    case "Read":
    case "ReadImage":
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
      return Globe;
    case "ComputerObserve":
    case "ComputerAct":
    case "ComputerWindow":
      return Monitor;
    default:
      return Wrench;
  }
}

/** The sign of one action row, in the row's own left column. */
export function RowSign({ row }: { row: ActionRow }) {
  if (row.state === "running") return <Spinner />;

  const failed = row.state === "failed";
  const refused = row.state === "rejected" || row.state === "denied" || row.state === "stopped";
  const classes = ["sign", failed ? "sign-failed" : ""];
  if (refused) classes.push("sign-refused");
  const Icon = failed ? XCircle : iconFor(row.tool);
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
