/**
 * The frame of the right panel: a column of the window beside the feed.
 *
 * It is not a dialog. The feed stays live next to it, nothing is dimmed, and
 * focus is not trapped: the panel is read against the conversation, and a
 * person answers the agent with it open. `Esc` closes it only from inside,
 * because everywhere else `Esc` already means «stop the agent».
 *
 * One panel is open at a time and the window owns which: the header is the
 * strip of tabs that switches between them, and the same context carries the
 * column's width, since both are the window's state and not the business of
 * the four panels drawn inside.
 *
 * When the window is too narrow to keep the feed readable beside it
 * (`bounds` is `null`), the panel lies over the feed instead and cannot be
 * dragged.
 */

import {
  Article,
  FileArchive,
  FilePdf,
  FileText,
  FilmStrip,
  Globe,
  Image as ImageIcon,
  ListChecks,
  Robot,
  Table,
  X,
} from "@phosphor-icons/react";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";

import { t, tp, type Key } from "../../i18n";
import { baseName, plainPath } from "../format";
import type { Bounds } from "../resize";
import { Splitter } from "../Splitter";
import { useBrowserCover } from "../browser/cover";
import type { PanelFileIconKind } from "./fileKind";

export type PanelKind = "contract" | "verify" | "checkpoints" | "processes" | "mcp" | "lsp" | "agents" | "subagent" | "file";

export type PanelFrame = {
  current: PanelKind;
  /**
   * The file behind the `file` tab. The tab is listed only while there is
   * one: a tab with nothing behind it would be a button that does nothing.
   */
  filePath: string | null;
  /** Distinguishes workspace files, images, HTML, PDF, tables, media, archives, artifacts, and plans on the tab. */
  fileKind?: PanelFileIconKind;
  /** Closes the open file / artifact / plan tab without forcing the whole panel shut if another tab was active. */
  onCloseFile?: () => void;
  /** Title of the subagent side chat tab when one is open. */
  subagentTitle?: string | null;
  /** Whether the subagent in the open side chat tab is currently working. */
  subagentRunning?: boolean;
  /** Closes the subagent side chat tab without forcing the whole panel shut. */
  onCloseSubagent?: () => void;
  /** The conversation has sent subagents: only then is there an `agents` tab. */
  hasAgents: boolean;
  agentsStatus?: { running: number; failed: number };
  runningProcesses?: number;
  mcpError?: boolean;
  lspError?: boolean;
  contractStatus?: "none" | "active" | "running" | "error";
  verifyStatus?: "idle" | "running" | "passed" | "failed";
  onSwitch: (kind: PanelKind) => void;
  onClose: () => void;
  width: number;
  /** `null` — no room beside the feed: the panel lies over it. */
  bounds: Bounds | null;
  /** Where a double click on the handle returns the column. */
  initialWidth: number;
  onResize: (width: number) => void;
  /** Reserve space on the top-right for overlay window controls when merged. */
  reserveWindowControls?: boolean;
};

export const PanelFrameContext = createContext<PanelFrame | null>(null);

const TABS: { kind: Exclude<PanelKind, "file" | "subagent">; label: Key }[] = [
  { kind: "contract", label: "panel.tab_contract" },
  { kind: "verify", label: "panel.tab_verify" },
  { kind: "checkpoints", label: "top.checkpoints" },
  { kind: "processes", label: "top.processes" },
  { kind: "mcp", label: "panel.tab_mcp" },
  { kind: "lsp", label: "panel.tab_lsp" },
  { kind: "agents", label: "panel.tab_agents" },
];

export function Panel({
  full = false,
  onEscape,
  onKeyDown,
  children,
}: {
  /** Over the whole feed column instead of beside it: a file opened wide. */
  full?: boolean;
  /** `Esc` before it closes the panel: prevent the event to keep it open. */
  onEscape?: (event: KeyboardEvent) => void;
  onKeyDown?: (event: KeyboardEvent) => void;
  children: ReactNode;
}) {
  const frame = useContext(PanelFrameContext);
  const tabs = useRef<HTMLDivElement>(null);
  const [fade, setFade] = useState({ left: false, right: false });

  const updateFade = useCallback(() => {
    const el = tabs.current;
    if (!el) return;
    const left = el.scrollLeft > 2;
    const right = el.scrollLeft + el.clientWidth < el.scrollWidth - 2;
    setFade((now) => (now.left === left && now.right === right ? now : { left, right }));
  }, []);

  useEffect(() => {
    const el = tabs.current;
    if (!el) return;
    el.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" });
    updateFade();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(updateFade);
    observer.observe(el);
    return () => observer.disconnect();
  }, [frame?.current, frame?.filePath, frame?.subagentTitle, frame?.hasAgents, frame?.width, updateFade]);
  // A file opened wide covers the browser's column too.
  useBrowserCover(full);
  // A panel is only ever drawn by the window, which provides the frame.
  if (frame === null) return null;

  const displayFilePath = frame.filePath === null ? null : plainPath(frame.filePath);
  const fileName = displayFilePath === null ? null : baseName(displayFilePath);
  const name =
    frame.current === "file"
      ? (fileName ?? "")
      : frame.current === "subagent"
        ? (frame.subagentTitle ?? t("panel.tab_agents"))
        : t(TABS.find((tab) => tab.kind === frame.current)?.label ?? "top.processes");

  const tab = (kind: Exclude<PanelKind, "file" | "subagent">, label: string) => (
    <button
      key={kind}
      type="button"
      role="tab"
      aria-selected={kind === frame.current}
      className={kind === frame.current ? "panel-tab panel-tab-on" : "panel-tab"}
      aria-label={kind === "agents" ? [label, frame.agentsStatus?.running ? tp("agents.running", frame.agentsStatus.running) : "", frame.agentsStatus?.failed ? tp("agents.failed", frame.agentsStatus.failed) : ""].filter(Boolean).join(" · ") : undefined}
      onClick={() => kind !== frame.current && frame.onSwitch(kind)}
    >
      <span className="panel-tab-label">{label}</span>
      {kind === "processes" && (frame.runningProcesses ?? 0) > 0 && (
        <span className="panel-tab-count" aria-hidden="true">{frame.runningProcesses}</span>
      )}
      {kind === "contract" && frame.contractStatus === "running" && (
        <span className="spinner panel-agent-spinner" aria-hidden="true" />
      )}
      {kind === "contract" && frame.contractStatus === "error" && (
        <span className="panel-agent-error" aria-hidden="true" />
      )}
      {kind === "contract" && frame.contractStatus === "active" && (
        <span className="panel-contract-dot" aria-hidden="true" />
      )}
      {kind === "verify" && frame.verifyStatus === "running" && (
        <span className="spinner panel-agent-spinner" aria-hidden="true" />
      )}
      {kind === "verify" && frame.verifyStatus === "failed" && (
        <span className="panel-agent-error" aria-hidden="true" />
      )}
      {kind === "mcp" && frame.mcpError && <span className="panel-agent-error" aria-hidden="true" />}
      {kind === "lsp" && frame.lspError && <span className="panel-agent-error" aria-hidden="true" />}
      {kind === "agents" && frame.agentsStatus && <>
        {frame.agentsStatus.running > 0 && <span className="spinner panel-agent-spinner" aria-hidden="true" />}
        {frame.agentsStatus.failed > 0 && <span className="panel-agent-error" aria-hidden="true" />}
      </>}
    </button>
  );

  const FileTabIcon =
    frame.fileKind === "artifact"
      ? Article
      : frame.fileKind === "plan"
        ? ListChecks
        : frame.fileKind === "image"
          ? ImageIcon
          : frame.fileKind === "html"
            ? Globe
            : frame.fileKind === "pdf"
              ? FilePdf
              : frame.fileKind === "table"
                ? Table
                : frame.fileKind === "media"
                  ? FilmStrip
                  : frame.fileKind === "archive"
                    ? FileArchive
                    : FileText;

  return (
    <aside
      className={
        full
          ? "panel-dock panel-dock-full"
          : frame.bounds === null
            ? "panel-dock panel-dock-over"
            : "panel-dock"
      }
      style={full ? undefined : { width: frame.width }}
      aria-label={name}
      // Focusable by a click, so that keys pressed over the panel reach it.
      tabIndex={-1}
      onKeyDown={(event) => {
        onKeyDown?.(event);
        if (event.key !== "Escape") return;
        // The window's own `Esc` stops the agent; this one is the panel's.
        event.stopPropagation();
        onEscape?.(event);
        if (!event.defaultPrevented) frame.onClose();
      }}
    >
      {!full && frame.bounds !== null && (
        <Splitter
          edge="left"
          width={frame.width}
          bounds={frame.bounds}
          initial={frame.initialWidth}
          label={t("panel.resize")}
          onResize={frame.onResize}
        />
      )}
      <div className="panel">
        <header
          className={frame.reserveWindowControls && full ? "panel-head win-pad" : "panel-head"}
          data-tauri-drag-region={full || undefined}
        >
          <div
            className="panel-tabs"
            role="tablist"
            ref={tabs}
            data-tauri-drag-region={full || undefined}
            data-fade-left={fade.left || undefined}
            data-fade-right={fade.right || undefined}
            onScroll={updateFade}
          >
            {TABS.filter(
              // The open tab stays listed even with nothing behind it: another
              // chat was switched to, and the panel says so itself.
              ({ kind }) => kind !== "agents" || frame.hasAgents || frame.current === "agents",
            ).map(({ kind, label }) => tab(kind, t(label)))}
            {frame.subagentTitle && (
              <div
                key="subagent"
                className={
                  frame.current === "subagent"
                    ? "panel-tab-wrap panel-tab-file panel-tab-on"
                    : "panel-tab-wrap panel-tab-file"
                }
                onAuxClick={(event) => {
                  if (event.button === 1 && frame.onCloseSubagent) {
                    event.preventDefault();
                    frame.onCloseSubagent();
                  }
                }}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={frame.current === "subagent"}
                  className="panel-tab-file-btn"
                  title={frame.subagentTitle}
                  onClick={() => frame.current !== "subagent" && frame.onSwitch("subagent")}
                >
                  {frame.subagentRunning ? (
                    <span className="spinner panel-agent-spinner" aria-hidden="true" />
                  ) : (
                    <Robot size={14} aria-hidden="true" />
                  )}
                  <span className="panel-tab-name">{frame.subagentTitle}</span>
                </button>
                {frame.onCloseSubagent && (
                  <button
                    type="button"
                    className="panel-tab-close"
                    aria-label={t("panel.close_tab")}
                    title={t("panel.close_tab")}
                    onClick={(event) => {
                      event.stopPropagation();
                      frame.onCloseSubagent?.();
                    }}
                  >
                    <X size={11} weight="bold" aria-hidden="true" />
                  </button>
                )}
              </div>
            )}
            {fileName !== null && frame.filePath !== null && (
              <div
                key="file"
                className={
                  frame.current === "file"
                    ? "panel-tab-wrap panel-tab-file panel-tab-on"
                    : "panel-tab-wrap panel-tab-file"
                }
                onAuxClick={(event) => {
                  if (event.button === 1 && frame.onCloseFile) {
                    event.preventDefault();
                    frame.onCloseFile();
                  }
                }}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={frame.current === "file"}
                  className="panel-tab-file-btn"
                  title={displayFilePath ?? undefined}
                  onClick={() => frame.current !== "file" && frame.onSwitch("file")}
                >
                  <FileTabIcon size={14} aria-hidden="true" />
                  <span className="panel-tab-name">{fileName}</span>
                </button>
                {frame.onCloseFile && (
                  <button
                    type="button"
                    className="panel-tab-close"
                    aria-label={t("panel.close_tab")}
                    title={t("panel.close_tab")}
                    onClick={(event) => {
                      event.stopPropagation();
                      frame.onCloseFile?.();
                    }}
                  >
                    <X size={11} weight="bold" aria-hidden="true" />
                  </button>
                )}
              </div>
            )}
          </div>
          <button
            type="button"
            className="top-icon panel-head-close"
            aria-label={t("common.close")}
            title={t("common.close")}
            onClick={frame.onClose}
          >
            <X size={14} />
          </button>
        </header>
        {children}
      </div>
    </aside>
  );
}
