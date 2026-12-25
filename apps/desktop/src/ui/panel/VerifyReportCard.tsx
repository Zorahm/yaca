/**
 * Summary card for a completed `VerifyReport` (used both in the Verify side
 * panel footer and inline inside the conversation feed).
 */

import { CaretRight, Check, Copy, WarningCircle, XCircle } from "@phosphor-icons/react";
import { useEffect, useState } from "react";

import { verifyArtifactData, type VerifyArtifact, type VerifyReport } from "../../core/client";
import { t, type Key } from "../../i18n";

export function verifyStatusKey(status: VerifyReport["status"]): Key {
  switch (status) {
    case "PASSED":
      return "verify.status_passed";
    case "FAILED":
      return "verify.status_failed";
    case "BLOCKED_ENV":
      return "verify.status_blocked_env";
    case "ABORTED":
      return "verify.status_aborted";
  }
}

export function verifyStatusTone(status: VerifyReport["status"]): "ok" | "err" | "warn" | "muted" {
  switch (status) {
    case "PASSED":
      return "ok";
    case "FAILED":
      return "err";
    case "BLOCKED_ENV":
      return "warn";
    case "ABORTED":
      return "muted";
  }
}

export function formatVerifyDuration(ms: number): string {
  const secs = Math.max(0, ms) / 1000;
  return secs < 60 ? `${secs.toFixed(1)}s` : `${Math.floor(secs / 60)}m ${Math.round(secs % 60)}s`;
}

export function VerifyReportCard({
  session,
  report,
}: {
  session: string;
  report: VerifyReport;
}) {
  const [copied, setCopied] = useState(false);
  const [showChecks, setShowChecks] = useState(false);
  const [lightbox, setLightbox] = useState<{ label: string; src: string } | null>(null);

  const tone = verifyStatusTone(report.status);
  const passed = report.checks.filter((c) => c.passed).length;
  const total = report.checks.length;

  const copyMarkdown = () => {
    void navigator.clipboard?.writeText(report.pr_markdown_summary).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    });
  };

  return (
    <div className="verify-report" data-tone={tone}>
      <div className="verify-report-head">
        <span className={`verify-badge verify-badge-${tone}`}>
          {tone === "ok" && <Check size={12} weight="bold" aria-hidden="true" />}
          {tone === "err" && <XCircle size={12} weight="bold" aria-hidden="true" />}
          {tone === "warn" && <WarningCircle size={12} weight="bold" aria-hidden="true" />}
          <span>{t(verifyStatusKey(report.status))}</span>
        </span>
        <span className="verify-report-meta">
          {t("verify.rounds_used", { n: report.rounds_used })}
          {" · "}
          {formatVerifyDuration(report.duration_ms)}
          {total > 0 && ` · ${t("verify.checks_summary", { passed, total })}`}
        </span>
        <button
          type="button"
          className="btn btn-small verify-copy-btn"
          onClick={copyMarkdown}
        >
          {copied ? <Check size={12} weight="bold" /> : <Copy size={12} />}
          <span>{copied ? t("verify.copied_pr") : t("verify.copy_pr")}</span>
        </button>
      </div>

      {(report.watchdog_errors.length > 0 || report.egress_blocked.length > 0) && (
        <div className="verify-report-alerts">
          {report.watchdog_errors.length > 0 && (
            <span className="verify-chip verify-chip-err">
              {t("verify.watchdog_count", { n: report.watchdog_errors.length })}
            </span>
          )}
          {report.egress_blocked.length > 0 && (
            <span className="verify-chip verify-chip-warn">
              {t("verify.egress_count", { n: report.egress_blocked.length })}
            </span>
          )}
        </div>
      )}

      {report.checks.length > 0 && (
        <div className="verify-checks-wrap">
          <button
            type="button"
            className="verify-checks-toggle"
            aria-expanded={showChecks}
            onClick={() => setShowChecks((v) => !v)}
          >
            <CaretRight size={12} className={showChecks ? "verify-caret-open" : undefined} />
            <span>{showChecks ? t("verify.hide_checks") : t("verify.show_checks")}</span>
          </button>
          {showChecks && (
            <ul className="verify-checks-list">
              {report.checks.map((c, idx) => (
                <li key={`${c.name}:${idx}`} className={c.passed ? "verify-check-ok" : "verify-check-fail"}>
                  <span className="verify-check-mark" aria-hidden="true">
                    {c.passed ? <Check size={12} weight="bold" /> : <XCircle size={12} weight="bold" />}
                  </span>
                  <span className="verify-check-name">{c.name}</span>
                  {c.detail && <span className="verify-check-detail">{c.detail}</span>}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}

      {report.artifacts.length > 0 && (
        <div className="verify-artifacts">
          <div className="verify-artifacts-title">{t("verify.artifacts_title")}</div>
          <div className="verify-artifacts-grid">
            {report.artifacts.map((art) => (
              <ArtifactThumb
                key={art.id}
                session={session}
                artifact={art}
                onOpen={(src) => setLightbox({ label: art.label, src })}
              />
            ))}
          </div>
        </div>
      )}

      {lightbox && (
        <div
          className="verify-lightbox"
          role="dialog"
          aria-label={lightbox.label}
          onClick={() => setLightbox(null)}
        >
          <img src={lightbox.src} alt={lightbox.label} onClick={(e) => e.stopPropagation()} />
        </div>
      )}
    </div>
  );
}

function ArtifactThumb({
  session,
  artifact,
  onOpen,
}: {
  session: string;
  artifact: VerifyArtifact;
  onOpen: (src: string) => void;
}) {
  const [src, setSrc] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    void verifyArtifactData(session, artifact.path).then(
      (url) => alive && setSrc(url),
      () => alive && setSrc(null),
    );
    return () => {
      alive = false;
    };
  }, [session, artifact.path]);

  return (
    <button
      type="button"
      className="verify-thumb"
      disabled={src === null}
      onClick={() => src && onOpen(src)}
      title={artifact.path}
    >
      {src ? <img src={src} alt={artifact.label} /> : <span className="verify-thumb-ph" />}
      <span className="verify-thumb-label">
        {artifact.label}
        {artifact.diffPercent !== null &&
          ` · ${t("verify.diff_percent", { pct: artifact.diffPercent.toFixed(1) })}`}
      </span>
    </button>
  );
}
