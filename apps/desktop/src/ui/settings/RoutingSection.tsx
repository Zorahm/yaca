/**
 * The model router in the settings window (§10): `routing.json`.
 */

import { useCallback, useEffect, useRef, useState } from "react";

import {
  removeRouting,
  ROUTER_PROVIDER_ID,
  routingStatus,
  routingText,
  saveRouting,
  type ModelInfo,
  type RoutingStatus,
} from "../../core/client";
import { DECISION_PROVIDER_ID } from "../../core/provider";
import { t } from "../../i18n";
import { modelKey, modelLabel } from "../modelSearch";
import { Badge, InlineConfirm, SettingsSection } from "./Primitives";
import { Row, Select } from "./Row";
import {
  configText,
  emptyPicks,
  NO_MODEL,
  picksFromConfigText,
  type Picks,
} from "./routingWizard";

const TEMPLATE = JSON.stringify(
  {
    name: "auto",
    decisionModel: { provider: "decision", model: "<small model id>", timeoutMs: 3000 },
    default: { provider: "<provider id>", model: "<model id>" },
    signals: [
      {
        name: "needs_reasoning",
        question: {
          type: "noul",
          instructions: "Does answering this request need multi-step reasoning?",
        },
      },
    ],
    decisions: [
      {
        name: "hard",
        priority: 100,
        onUnknown: "noMatch",
        rules: { signal: { name: "needs_reasoning", predicate: { gte: 0.7 } } },
        model: { provider: "<provider id>", model: "<strong model id>" },
      },
    ],
  },
  null,
  2,
);

export function RoutingSection({
  models,
  onChanged,
  draft: savedDraft,
  onDraftChange,
}: {
  models: ModelInfo[];
  onChanged: () => void;
  draft: string | null;
  onDraftChange: (draft: string | null) => void;
}) {
  const [status, setStatus] = useState<RoutingStatus | null>(null);
  const [disk, setDisk] = useState<string | null>(null);
  const [draft, setDraft] = useState(savedDraft ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [picks, setPicks] = useState<Picks>(emptyPicks);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const routable = models
    .filter((m) => m.providerId !== ROUTER_PROVIDER_ID)
    .sort(
      (a, b) =>
        Number(b.providerId === DECISION_PROVIDER_ID) -
        Number(a.providerId === DECISION_PROVIDER_ID),
    );
  const decisionReady = routable.some((m) => m.providerId === DECISION_PROVIDER_ID);
  const chatTargets = routable.filter((m) => m.providerId !== DECISION_PROVIDER_ID);
  const built = configText(routable, picks);

  const load = useCallback(
    async (keepDraft = false) => {
      try {
        const [now, text] = await Promise.all([routingStatus(), routingText()]);
        if (!mounted.current) return;
        setStatus(now);
        setDisk(text);
        setError(null);
        const effective = keepDraft && savedDraft !== null ? savedDraft : (text ?? TEMPLATE);
        setDraft(effective);
        if (!keepDraft) onDraftChange(null);
        setPicks(picksFromConfigText(routable, effective));
      } catch (e) {
        if (mounted.current) setError(String(e));
      }
    },
    [onDraftChange, routable, savedDraft],
  );

  const loadedOnce = useRef(false);
  useEffect(() => {
    if (loadedOnce.current) return;
    loadedOnce.current = true;
    void load(savedDraft !== null);
  }, [load, savedDraft]);

  // Prune wizard picks when the model list refreshes and a chosen model vanishes.
  useEffect(() => {
    const valid = new Set(routable.map(modelKey));
    setPicks((now) => {
      const next: Picks = {
        decider: now.decider === NO_MODEL || valid.has(now.decider) ? now.decider : NO_MODEL,
        fallback: now.fallback === NO_MODEL || valid.has(now.fallback) ? now.fallback : NO_MODEL,
        strong: now.strong === NO_MODEL || valid.has(now.strong) ? now.strong : NO_MODEL,
      };
      return next.decider === now.decider &&
        next.fallback === now.fallback &&
        next.strong === now.strong
        ? now
        : next;
    });
  }, [routable]);

  const dirty = draft !== (disk ?? TEMPLATE);
  const hasExistingOrDirty = disk !== null || dirty;

  async function save() {
    if (busy) return;
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      await saveRouting(draft);
      if (!mounted.current) return;
      onDraftChange(null);
      await load(false);
      if (!mounted.current) return;
      setSaved(true);
      onChanged();
    } catch (e) {
      if (mounted.current) setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  async function remove() {
    if (busy) return;
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      await removeRouting();
      if (!mounted.current) return;
      onDraftChange(null);
      await load(false);
      if (mounted.current) onChanged();
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  const applyBuilt = () => {
    if (built === null) return;
    setDraft(built);
    onDraftChange(built);
    setSaved(false);
    setError(null);
  };

  return (
    <SettingsSection
      title={t("routing.title")}
      hint={t("routing.lede")}
      action={
        status !== null && (
          <Badge
            tone={
              status.state === "ready" ? "ok" : status.state === "broken" ? "err" : "neutral"
            }
          >
            {status.state === "absent" && t("routing.state_absent")}
            {status.state === "ready" && t("routing.state_ready", { name: status.model.id })}
            {status.state === "broken" && t("routing.state_broken", { error: status.error })}
          </Badge>
        )
      }
    >
      {error !== null && (
        <div className="set-error" role="alert">
          <span>{error}</span>
          {status === null && (
            <button type="button" className="btn btn-small" onClick={() => void load(false)}>
              {t("prov.retry")}
            </button>
          )}
        </div>
      )}

      <SettingsSection title={t("routing.wizard_title")} hint={t("routing.wizard_lede")}>
        {!decisionReady && <p className="set-subhint">{t("routing.decision_hint")}</p>}
        {routable.length > 0 && chatTargets.length === 0 && (
          <p className="set-subhint">{t("routing.decision_only_hint")}</p>
        )}
        {routable.length === 0 ? (
          <p className="set-empty">{t("routing.wizard_none")}</p>
        ) : (
          <div className="set-rows">
            {(
              [
                ["decider", "routing.wizard_decider"],
                ["fallback", "routing.wizard_default"],
                ["strong", "routing.wizard_strong"],
              ] as const
            ).map(([field, label]) => {
              const list = field === "decider" ? routable : chatTargets;
              return (
                <Row key={field} name={t(label)}>
                  <Select
                    mono
                    label={t(label)}
                    value={picks[field]}
                    options={[
                      { value: NO_MODEL, label: t("routing.wizard_pick") },
                      ...list.map((m) => ({
                        value: modelKey(m),
                        label: `${modelLabel(m)} · ${m.providerId}`,
                      })),
                    ]}
                    onChange={(value) => setPicks((now) => ({ ...now, [field]: value }))}
                  />
                </Row>
              );
            })}
            <div className="set-row">
              <div className="set-row-text">
                <span className="set-row-hint">{t("routing.next_chat")}</span>
              </div>
              <div className="set-row-control">
                {hasExistingOrDirty ? (
                  <InlineConfirm
                    triggerLabel={t("routing.wizard_build")}
                    confirmLabel={t("routing.wizard_overwrite")}
                    cancelLabel={t("prov.form_cancel")}
                    triggerClassName="btn btn-small"
                    disabled={built === null}
                    onConfirm={applyBuilt}
                  />
                ) : (
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={built === null}
                    onClick={applyBuilt}
                  >
                    {t("routing.wizard_build")}
                  </button>
                )}
              </div>
            </div>
          </div>
        )}
      </SettingsSection>

      <div className="set-section">
        <div className="routing-card">
          <textarea
            className="prov-input prov-input-mono routing-editor"
            aria-label={t("routing.editor")}
            spellCheck={false}
            value={draft}
            disabled={status === null}
            onChange={(event) => {
              const next = event.target.value;
              setDraft(next);
              onDraftChange(next);
              setSaved(false);
            }}
          />

          <div className="routing-actions">
            <button
              type="button"
              className="btn btn-small btn-accent"
              disabled={busy || !dirty || status === null}
              onClick={() => void save()}
            >
              {t("routing.save")}
            </button>
            {disk !== null && (
              <InlineConfirm
                triggerLabel={t("routing.remove")}
                confirmLabel={t("mcp.delete_confirm")}
                cancelLabel={t("prov.form_cancel")}
                triggerClassName="btn btn-small btn-danger"
                disabled={busy}
                onConfirm={() => void remove()}
              />
            )}
            {saved && (
              <span className="set-subhint" role="status">
                {t("routing.saved")}
              </span>
            )}
          </div>
        </div>
      </div>
    </SettingsSection>
  );
}
