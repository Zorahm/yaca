/**
 * Compact proposed plan card in the feed.
 *
 * The full plan is viewed, edited, and revised in the right-hand `PlanPanel`
 * (mirroring how artifact files open in `ArtifactPanel`). The feed card keeps
 * the conversation readable and lets the human reopen the plan at any time.
 */

import { ArrowSquareOut, ListChecks, Play } from "@phosphor-icons/react";

import { t } from "../i18n";

export function PlanBlock({
  plan,
  hasContract = false,
  edited = false,
  busy,
  onOpen,
  onExecute,
}: {
  plan: string;
  hasContract?: boolean;
  edited?: boolean;
  busy: boolean;
  onOpen: () => void;
  onExecute: () => void;
}) {
  const preview = summaryLine(plan);

  return (
    <div className="plan plan-card plan-compact">
      <div className="plan-compact-row">
        <span className="plan-compact-icon" aria-hidden="true">
          <ListChecks size={16} />
        </span>
        <div className="plan-compact-info">
          <div className="plan-title">
            {t("plan.title")}
            {hasContract && <span className="plan-badge">{t("plan.contract_badge")}</span>}
            {edited && <span className="plan-badge">{t("plan.edited")}</span>}
          </div>
          {preview && <p className="plan-compact-preview">{preview}</p>}
        </div>
        <div className="plan-compact-actions">
          <button
            type="button"
            className="btn btn-small"
            onClick={onOpen}
          >
            <ArrowSquareOut size={14} />
            {t("plan.open")}
          </button>
          <button
            type="button"
            className="btn btn-small btn-accent"
            disabled={busy}
            onClick={onExecute}
          >
            <Play size={13} weight="fill" />
            {edited ? t("plan.execute_edited") : t("plan.execute")}
          </button>
        </div>
      </div>
    </div>
  );
}

function summaryLine(plan: string): string {
  for (const raw of plan.split("\n")) {
    const clean = raw.replace(/^[#>*\-\d.\s]+/, "").replace(/[*_`]/g, "").trim();
    if (clean) return clean;
  }
  return "";
}
