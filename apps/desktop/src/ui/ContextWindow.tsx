/**
 * The context window opened from the ring (§7.1): how full it is, a bar cut
 * into what fills it, and the same parts as a list with tokens and shares.
 *
 * The total is what the provider measured; the split is the core's estimate
 * by the size of each part's text, and the last line says so.
 */

import type { ModelInfo, UsageSnapshot } from "../core/client";
import { t, type Key } from "../i18n";
import { partsOf, shareOf, spendRowsOf, type PartKind, type SpendRowKind } from "./contextParts";
import { money, percent, tokens } from "./format";
import { getInferredPriceCatalog } from "./settings/provider";

const LABEL: Record<PartKind, Key> = {
  messages: "ctx.messages",
  systemPrompt: "ctx.system_prompt",
  tools: "ctx.tools",
  mcpTools: "ctx.mcp_tools",
  mcpNotes: "ctx.mcp_notes",
  instructions: "ctx.instructions",
  memory: "ctx.memory",
  skills: "ctx.skills",
  subagents: "ctx.subagents",
  decision: "ctx.decision",
  used: "ctx.used",
  reserved: "ctx.reserved",
  free: "ctx.free",
};

const SPEND_LABEL: Record<SpendRowKind, Key> = {
  main: "ctx.spend_main",
  subagents: "ctx.subagents",
  decision: "ctx.decision",
  other: "ctx.spend_other",
};

export function ContextWindow({
  usage,
  activeModel,
  autoCompact = true,
  onToggleAutoCompact,
  onCompact,
}: {
  usage: UsageSnapshot;
  activeModel?: ModelInfo;
  autoCompact?: boolean;
  onToggleAutoCompact?: (on: boolean) => void;
  onCompact?: () => void;
}) {
  const parts = partsOf(usage);
  const spendRows = spendRowsOf(usage);
  const inferredCatalog = activeModel ? getInferredPriceCatalog(activeModel) : null;
  const costPrefix = inferredCatalog ? "~" : "";
  const costTooltip = inferredCatalog
    ? t("prov.price_inferred_tooltip", { catalog: inferredCatalog })
    : undefined;
  const max = usage.contextMax;
  const of = (n: number) => (max > 0 ? n / max : 0);
  const usedParts = parts.filter((part) => part.kind !== "reserved" && part.kind !== "free");
  const tailParts = parts.filter((part) => part.kind === "reserved" || part.kind === "free");

  return (
    <div className="menu menu-context" role="dialog" aria-label={t("ctx.title")}>
      <div className="ctx-head">
        <span>{t("ctx.title")}</span>
        <span className="ctx-total">
          {tokens(usage.contextUsed)} / {tokens(max)} ({percent(shareOf(usage), 0)})
        </span>
      </div>

      {/* Decoration: every non-zero segment is a row of the list below. */}
      <div className="ctx-bar" aria-hidden="true">
        {parts
          .filter((part) => part.tokens > 0)
          .map((part) => (
            <span
              key={part.kind}
              className="ctx-seg"
              data-part={part.kind}
              style={{ flexGrow: part.tokens }}
            />
          ))}
      </div>

      <ul className="ctx-list">
        {usedParts.map((part) => (
          <li key={part.kind} className="ctx-row">
            <span className="ctx-swatch" data-part={part.kind} />
            <span className="ctx-label">{t(LABEL[part.kind])}</span>
            <span className="ctx-num">{tokens(part.tokens)}</span>
            <span className="ctx-num ctx-share">{percent(of(part.tokens), 1)}</span>
          </li>
        ))}
        {usedParts.length > 0 && tailParts.length > 0 && (
          <li className="ctx-sep" aria-hidden="true" />
        )}
        {tailParts.map((part) => (
          <li key={part.kind} className="ctx-row">
            <span className="ctx-swatch" data-part={part.kind} />
            <span className="ctx-label">{t(LABEL[part.kind])}</span>
            <span className="ctx-num">{tokens(part.tokens)}</span>
            <span className="ctx-num ctx-share">{percent(of(part.tokens), 1)}</span>
          </li>
        ))}
      </ul>

      {spendRows.length > 0 && (
        <div className="ctx-spend">
          <div className="ctx-spend-head">{t("ctx.spend_title")}</div>
          <ul className="ctx-list">
            {spendRows.map((row) => (
              <li key={row.kind} className="ctx-row">
                <span className="ctx-swatch" data-part={row.kind} />
                <span className="ctx-label">{t(SPEND_LABEL[row.kind])}</span>
                <span className="ctx-num">{tokens(row.tokens)}</span>
                <span className="ctx-num ctx-share" title={row.kind === "main" ? costTooltip : undefined}>
                  {row.costUsd > 0
                    ? `${row.kind === "main" ? costPrefix : ""}$${money(row.costUsd)}`
                    : "—"}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="ctx-foot">
        <div className="ctx-foot-meta">
          <span>{t("ctx.estimate")}</span>
          {usage.subscriptionCovered && usage.costUsd === 0 ? (
            <span className="ctx-cost">{t("ctx.cost_subscription")}</span>
          ) : usage.costUsd > 0 ? (
            <span className="ctx-cost" title={costTooltip}>
              {t(inferredCatalog ? "ctx.cost_inferred" : "ctx.cost", {
                cost: money(usage.costUsd),
              })}
            </span>
          ) : null}
        </div>
        {(onToggleAutoCompact || onCompact) && (
          <div className="ctx-foot-actions">
            {onToggleAutoCompact && (
              <button
                type="button"
                className="btn btn-row"
                aria-pressed={autoCompact}
                onClick={() => onToggleAutoCompact(!autoCompact)}
              >
                {t(autoCompact ? "ctx.auto_compact_on" : "ctx.auto_compact_off")}
              </button>
            )}
            {onCompact && (
              <button type="button" className="btn btn-row" onClick={onCompact}>
                {t("notice.compact")}
              </button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
