/**
 * Real-time observer side panel for Yaca Verify.
 *
 * Streams `VerifyStreamEvent`s directly from the Rust core over a Tauri IPC
 * Channel: live browser screencast + SVG action overlay, auto-scrolling logs
 * with Watchdog/Egress badges, network & console table, interactive pre-flight
 * prompts, and the final VerifyReport card.
 */

import { Play, ShieldCheck, Stop } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";

import {
  abortVerify,
  subscribeVerify,
  type VerifyPromptReply,
  type VerifyPromptRequest,
  type VerifyReport,
  type VerifyStreamEvent,
} from "../../core/client";
import type { Feed } from "../../core/feed";
import { t } from "../../i18n";
import { Panel } from "./Panel";
import { VerifyCanvas, type VerifyOverlayState } from "./VerifyCanvas";
import { formatVerifyDuration, VerifyReportCard, verifyStatusKey, verifyStatusTone } from "./VerifyReportCard";

import "./verify.css";

type VerifyTab = "live" | "logs" | "network";

type LogEntry = Extract<VerifyStreamEvent, { type: "process_log" }>;
type NetEntry = Extract<VerifyStreamEvent, { type: "network_event" }>;
type ConsoleEntry = Extract<VerifyStreamEvent, { type: "console_event" }>;

const MAX_LOGS = 600;
const MAX_NET = 250;
const MAX_CONSOLE = 250;

export function VerifyPanel({
  session,
  feed,
  onStart,
  onResolvePrompt,
}: {
  session: string;
  feed: Feed;
  onStart: (prompt: string | null, strict: boolean) => void;
  onResolvePrompt: (requestId: string, reply: VerifyPromptReply) => void;
}) {
  const [tab, setTab] = useState<VerifyTab>("live");
  const [strictToggle, setStrictToggle] = useState(false);
  const [active, setActive] = useState(feed.verify.active);
  const [round, setRound] = useState(feed.verify.round || 0);
  const [maxRounds, setMaxRounds] = useState(feed.verify.maxRounds || 3);
  const [elapsedMs, setElapsedMs] = useState(0);
  const [frame, setFrame] = useState<Extract<VerifyStreamEvent, { type: "screencast_frame" }> | null>(null);
  const [overlay, setOverlay] = useState<VerifyOverlayState | null>(null);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [network, setNetwork] = useState<NetEntry[]>([]);
  const [consoleEvents, setConsoleEvents] = useState<ConsoleEntry[]>([]);
  const [prompt, setPrompt] = useState<VerifyPromptRequest | null>(feed.verify.prompt);
  const [report, setReport] = useState<VerifyReport | null>(feed.verify.lastReport);
  const overlaySeq = useRef(0);
  const logsEndRef = useRef<HTMLDivElement | null>(null);
  const startedAtRef = useRef<number | null>(null);

  useEffect(() => {
    setActive(feed.verify.active);
    if (feed.verify.round > 0) setRound(feed.verify.round);
    if (feed.verify.maxRounds > 0) setMaxRounds(feed.verify.maxRounds);
    if (feed.verify.prompt !== null) setPrompt(feed.verify.prompt);
    if (feed.verify.lastReport !== null) setReport(feed.verify.lastReport);
  }, [feed.verify]);

  useEffect(() => {
    let alive = true;
    const stopPromise = subscribeVerify(session, (event) => {
      if (!alive) return;
      switch (event.type) {
        case "session_started":
          setActive(true);
          setReport(null);
          setLogs([]);
          setNetwork([]);
          setConsoleEvents([]);
          setFrame(null);
          setOverlay(null);
          startedAtRef.current = Date.now();
          setElapsedMs(0);
          break;
        case "round_changed":
          setRound(event.round);
          setMaxRounds(event.max_rounds);
          break;
        case "process_log":
          setLogs((prev) => {
            const next = prev.length >= MAX_LOGS ? prev.slice(prev.length - MAX_LOGS + 1) : prev;
            return [...next, event];
          });
          break;
        case "egress_blocked":
          setLogs((prev) => {
            const entry: LogEntry = {
              type: "process_log",
              stream: event.source,
              line: `[BLOCKED EGRESS: ${event.host}]`,
              is_error: false,
              ts_ms: event.ts_ms,
            };
            const next = prev.length >= MAX_LOGS ? prev.slice(prev.length - MAX_LOGS + 1) : prev;
            return [...next, entry];
          });
          break;
        case "screencast_frame":
          setFrame(event);
          break;
        case "agent_action_overlay":
          overlaySeq.current += 1;
          setOverlay({
            action: event.action,
            label: event.label,
            x: event.x,
            y: event.y,
            bbox: event.bbox,
            seq: overlaySeq.current,
          });
          break;
        case "network_event":
          setNetwork((prev) => {
            const next = prev.length >= MAX_NET ? prev.slice(prev.length - MAX_NET + 1) : prev;
            return [...next, event];
          });
          break;
        case "console_event":
          setConsoleEvents((prev) => {
            const next =
              prev.length >= MAX_CONSOLE ? prev.slice(prev.length - MAX_CONSOLE + 1) : prev;
            return [...next, event];
          });
          break;
        case "prompt_requested":
          setPrompt(event.request);
          break;
        case "prompt_resolved":
          setPrompt((cur) => (cur?.id === event.request_id ? null : cur));
          break;
        case "session_finished":
          setActive(false);
          setReport(event.report);
          startedAtRef.current = null;
          setElapsedMs(event.report.duration_ms);
          break;
      }
    });
    return () => {
      alive = false;
      void stopPromise.then((stop) => stop());
    };
  }, [session]);

  useEffect(() => {
    if (!active) return;
    if (startedAtRef.current === null) startedAtRef.current = Date.now();
    const id = window.setInterval(() => {
      if (startedAtRef.current !== null) {
        setElapsedMs(Date.now() - startedAtRef.current);
      }
    }, 500);
    return () => window.clearInterval(id);
  }, [active]);

  useEffect(() => {
    if (tab === "logs") {
      logsEndRef.current?.scrollIntoView({ block: "end" });
    }
  }, [logs, tab]);

  const badgeTone = active ? "accent" : report ? verifyStatusTone(report.status) : "muted";
  const badgeLabel = active
    ? t("verify.status_running")
    : report
      ? t(verifyStatusKey(report.status))
      : t("verify.status_idle");

  return (
    <Panel>
      <div className="panel-body verify-panel">
        <div className="verify-header">
          <div className="verify-header-left">
            <span className={`verify-badge verify-badge-${badgeTone}`}>
              {active && <span className="spinner verify-spinner" aria-hidden="true" />}
              <span>{badgeLabel}</span>
            </span>
            {round > 0 && (
              <span className="verify-meta">{t("verify.round", { round, max: maxRounds })}</span>
            )}
            <span className="verify-meta">{formatVerifyDuration(elapsedMs)}</span>
          </div>
          {active ? (
            <button
              type="button"
              className="btn btn-small verify-stop-btn"
              onClick={() => void abortVerify(session)}
            >
              <Stop size={12} weight="fill" aria-hidden="true" />
              <span>{t("verify.stop")}</span>
            </button>
          ) : (
            <div className="verify-start-controls">
              <label className="verify-strict-toggle">
                <input
                  type="checkbox"
                  checked={strictToggle}
                  onChange={(e) => setStrictToggle(e.target.checked)}
                />
                <ShieldCheck size={13} aria-hidden="true" />
                <span>{t("verify.strict_badge")}</span>
              </label>
              <button
                type="button"
                className="btn btn-small btn-accent"
                onClick={() => onStart(null, strictToggle)}
              >
                <Play size={12} weight="fill" aria-hidden="true" />
                <span>{t("verify.start")}</span>
              </button>
            </div>
          )}
        </div>

        {prompt && (
          <div className="verify-prompt" role="alertdialog">
            {prompt.kind.type === "remote_db_uri" ? (
              <>
                <div className="verify-prompt-title">{t("verify.prompt_db_title")}</div>
                <p className="verify-prompt-hint">{t("verify.prompt_db_hint")}</p>
                <ul className="verify-prompt-list">
                  {prompt.kind.findings.map((f, i) => (
                    <li key={`${f.file}:${f.key}:${i}`}>
                      <code>{f.key}</code> ({f.scheme}://{f.host}) — {f.file}
                    </li>
                  ))}
                </ul>
                <div className="verify-prompt-actions">
                  <button
                    type="button"
                    className="btn btn-small btn-accent"
                    onClick={() =>
                      onResolvePrompt(prompt.id, { type: "remote_db", decision: "shadow" })
                    }
                  >
                    {t("verify.prompt_db_shadow")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() =>
                      onResolvePrompt(prompt.id, { type: "remote_db", decision: "allow" })
                    }
                  >
                    {t("verify.prompt_db_allow")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() =>
                      onResolvePrompt(prompt.id, { type: "remote_db", decision: "abort" })
                    }
                  >
                    {t("verify.prompt_db_abort")}
                  </button>
                </div>
              </>
            ) : (
              <>
                <div className="verify-prompt-title">{t("verify.prompt_browser_title")}</div>
                <p className="verify-prompt-hint">
                  {t("verify.prompt_browser_hint", {
                    platform: prompt.kind.platform,
                    mb: prompt.kind.estimated_mb,
                  })}
                </p>
                <div className="verify-prompt-actions">
                  <button
                    type="button"
                    className="btn btn-small btn-accent"
                    onClick={() =>
                      onResolvePrompt(prompt.id, { type: "browser_download", allow: true })
                    }
                  >
                    {t("verify.prompt_browser_download")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() =>
                      onResolvePrompt(prompt.id, { type: "browser_download", allow: false })
                    }
                  >
                    {t("verify.prompt_browser_cancel")}
                  </button>
                </div>
              </>
            )}
          </div>
        )}

        <div className="verify-subtabs" role="tablist">
          {(["live", "logs", "network"] as VerifyTab[]).map((id) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              className={tab === id ? "verify-subtab verify-subtab-on" : "verify-subtab"}
              onClick={() => setTab(id)}
            >
              {t(
                id === "live"
                  ? "verify.tab_live"
                  : id === "logs"
                    ? "verify.tab_logs"
                    : "verify.tab_network",
              )}
              {id === "logs" && logs.some((l) => l.is_error) && (
                <span className="panel-agent-error" aria-hidden="true" />
              )}
            </button>
          ))}
        </div>

        <div className="verify-content">
          {!active && !report && frame === null && logs.length === 0 ? (
            <div className="verify-idle">
              <div className="verify-idle-title">{t("verify.empty_title")}</div>
              <p className="verify-idle-hint">{t("verify.empty_hint")}</p>
            </div>
          ) : tab === "live" ? (
            <VerifyCanvas session={session} frame={frame} overlay={overlay} />
          ) : tab === "logs" ? (
            <div className="verify-logs" role="log">
              {logs.length === 0 ? (
                <div className="verify-empty-pane">{t("verify.no_logs")}</div>
              ) : (
                logs.map((entry, idx) => {
                  const isEgress = entry.line.includes("[BLOCKED EGRESS:");
                  return (
                    <div
                      key={idx}
                      className={
                        entry.is_error
                          ? "verify-log-line verify-log-err"
                          : isEgress
                            ? "verify-log-line verify-log-egress"
                            : "verify-log-line"
                      }
                    >
                      <span className="verify-log-stream">{entry.stream}</span>
                      {entry.is_error && (
                        <span className="verify-chip verify-chip-err">
                          {t("verify.watchdog_badge")}
                        </span>
                      )}
                      {isEgress && (
                        <span className="verify-chip verify-chip-warn">
                          {t("verify.egress_badge")}
                        </span>
                      )}
                      <span className="verify-log-text">{entry.line}</span>
                    </div>
                  );
                })
              )}
              <div ref={logsEndRef} />
            </div>
          ) : (
            <div className="verify-net-pane">
              <div className="verify-section-label">{t("verify.network_heading")}</div>
              {network.length === 0 ? (
                <div className="verify-empty-small">{t("verify.no_network")}</div>
              ) : (
                <table className="verify-net-table">
                  <thead>
                    <tr>
                      <th>{t("verify.col_method")}</th>
                      <th>{t("verify.col_url")}</th>
                      <th>{t("verify.col_status")}</th>
                      <th>{t("verify.col_time")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {network.map((req, idx) => (
                      <tr key={idx} className={req.failed ? "verify-net-fail" : undefined}>
                        <td className="verify-mono">{req.method}</td>
                        <td className="verify-net-url verify-mono" title={req.url}>
                          {req.url}
                        </td>
                        <td className="verify-mono">{req.status ?? "ERR"}</td>
                        <td className="verify-mono">
                          {req.duration_ms !== null ? `${req.duration_ms}ms` : "—"}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}

              <div className="verify-section-label">{t("verify.console_heading")}</div>
              {consoleEvents.length === 0 ? (
                <div className="verify-empty-small">{t("verify.no_console")}</div>
              ) : (
                <div className="verify-console-list">
                  {consoleEvents.map((ev, idx) => (
                    <div
                      key={idx}
                      className={
                        ev.level === "error" || ev.level === "pageerror"
                          ? "verify-console-line verify-log-err"
                          : ev.level === "warning"
                            ? "verify-console-line verify-log-egress"
                            : "verify-console-line"
                      }
                    >
                      <span className="verify-log-stream">{ev.level}</span>
                      <span className="verify-log-text">{ev.text}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>

        {report && (
          <div className="verify-footer">
            <VerifyReportCard session={session} report={report} />
          </div>
        )}
      </div>
    </Panel>
  );
}
