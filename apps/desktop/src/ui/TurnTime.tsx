/**
 * The clock of a turn: counting while it runs, and what it came to after.
 *
 * The figures come from the core's timestamps (`turnStarted.at` and the end
 * event's `at`), so a reopened chat shows what the live one did. Only the
 * ticking is the window's: the core sending an event every second would not
 * say anything new.
 */

import { useEffect, useState, type ReactNode } from "react";
import type { ProcessSummary } from "../core/client";
import type { RetryAttempt } from "../core/feed";

import { t } from "../i18n";
import { retryReason } from "./errorMessage";
import { dateTimeOf, durationOf, timeOf } from "./format";

/** `Worked 2 min 14 s · 13:28`; the full date is in the tooltip. */
export function TurnTime({
  startedAt,
  endedAt,
  retries = 0,
  inferenceProvider,
  children,
}: {
  startedAt: number;
  endedAt: number;
  /** How many times the request had to be sent again during the turn. */
  retries?: number;
  /** Actual inference provider reported by OpenRouter for this turn. */
  inferenceProvider?: string;
  children?: ReactNode;
}) {
  return (
    <div className="turn-time" title={dateTimeOf(endedAt)}>
      <span>
        {t("turn.worked", { time: durationOf(endedAt - startedAt) })} · {timeOf(endedAt)}
        {retries > 0 && ` · ${t("turn.retries", { n: retries })}`}
      </span>
      {inferenceProvider && (
        <span
          className="turn-provider"
          title={t("turn.provider_title", { provider: inferenceProvider })}
        >
          {t("turn.provider", { provider: inferenceProvider })}
        </span>
      )}
      {children}
    </div>
  );
}

/** `Working 42 s` while the turn is running. */
export function TurnLive({ startedAt, children }: { startedAt: number; children?: ReactNode }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);
  return (
    <div className="turn-time" title={dateTimeOf(startedAt)}>
      {t("turn.working", { time: durationOf(now - startedAt) })}
      {children}
    </div>
  );
}

export function ProcessStatus({ processes, onOpen }: { processes: ProcessSummary[]; onOpen: () => void }) {
  if (processes.length === 0) return null;
  const running = processes.filter((process) => process.state.type === "running").length;
  return <button className="feed-processes" onClick={onOpen}>
    {running > 0 && <span className="spinner" aria-hidden="true" />}
    {running > 0 ? t("proc.active_count", { n: running }) : t("proc.finished_count", { n: processes.length })}
  </button>;
}

/** The one live line of a retry: the countdown, then "sending again". */
export function RetryLine({ retry }: { retry: RetryAttempt }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(id);
  }, [retry]);
  const seconds = Math.ceil((retry.at + retry.delayMs - now) / 1000);
  const reason = retryReason(retry.reason);
  const vars = { seconds, attempt: retry.attempt, of: retry.of };
  const text =
    seconds <= 0
      ? t("err.retry_sending", vars)
      : reason
        ? t("err.retry_in_reason", { ...vars, reason })
        : t("err.retry_in", vars);
  return (
    <div className="retry-live" role="status">
      <span className="spinner" aria-hidden="true" />
      {text}
    </div>
  );
}