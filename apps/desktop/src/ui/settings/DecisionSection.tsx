/**
 * Decision models (System One) settings section: server connection, active model
 * selection, live `/v1/systemone` probe, safety reviewer & tool parameters, and
 * the model router (`routing.json`).
 */

import { CaretLeft, CheckCircle, Plus, Pulse, WarningCircle } from "@phosphor-icons/react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";

import {
  decisionSettings,
  probeDecisionModel,
  saveDecisionSettings,
  type DecisionConfig,
  type DecisionProbeResult,
  type DecisionSettingsState,
  type ModelInfo,
  type ProviderSpec,
} from "../../core/client";
import { DECISION_PROVIDER_ID, isDecisionProvider } from "../../core/provider";
import { t } from "../../i18n";
import { useBackClose } from "../back";
import { PROTOCOL_LABEL_KEY } from "../brand";
import { ModelSelector } from "../ModelSelector";
import {
  decisionCandidates,
  formatThreshold,
  formatTimeoutSeconds,
  parseThresholdInput,
  parseTimeoutSeconds,
} from "./decisionConfig";
import { ModelCatalog } from "./ModelCatalog";
import { Badge, SettingsHeader, SettingsSection } from "./Primitives";
import { ProviderForm } from "./ProviderForm";
import { ProviderRow, SOURCE_LABEL } from "./ProviderRow";
import { RoutingSection } from "./RoutingSection";
import { Row, Switch } from "./Row";
import { draftFromSpec, emptyDraft, type ProviderDraft } from "./provider";
import { pollErrorLabel, providerAddress, providerStatus } from "./providerStatus";
import { useProviders } from "./useProviders";

import "./providers.css";

type Editing = { draft: ProviderDraft; isNew: boolean; focusKey?: boolean };

export function DecisionSection({
  models,
  onChanged,
  routingDraft,
  onRoutingDraftChange,
  onRegisterEscape,
}: {
  models: ModelInfo[];
  onChanged: () => void;
  routingDraft: string | null;
  onRoutingDraftChange: (draft: string | null) => void;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const { providers, error: providerError, keySources, pollErrors, reload, save, remove, ask } = useProviders();
  const [state, setState] = useState<DecisionSettingsState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [openedId, setOpenedId] = useState<string | null>(null);
  const [asking, setAsking] = useState<ReadonlySet<string>>(new Set());
  const inFlight = useRef(new Set<string>());
  const [probing, setProbing] = useState(false);
  const [probeResult, setProbeResult] = useState<DecisionProbeResult | null>(null);
  const [now, setNow] = useState(Date.now);

  const currentConfig = useRef<DecisionConfig | null>(null);
  const writes = useRef(Promise.resolve());
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  const loadDecision = useCallback(async () => {
    try {
      const next = await decisionSettings();
      if (!mounted.current) return;
      currentConfig.current = next.config;
      setState(next);
      setError(null);
    } catch (e: unknown) {
      if (mounted.current) setError(String(e));
    }
  }, []);

  useEffect(() => {
    void loadDecision();
  }, [loadDecision, models]);

  const patchConfig = useCallback(
    (change: Partial<DecisionConfig>) => {
      if (!currentConfig.current) return;
      const previous = currentConfig.current;
      const next: DecisionConfig = { ...previous, ...change };
      currentConfig.current = next;
      setState((prev) => (prev ? { ...prev, config: next } : prev));
      setError(null);
      if ("model" in change || "enabled" in change) setProbeResult(null);

      writes.current = writes.current.then(async () => {
        try {
          const saved = await saveDecisionSettings(next);
          if (!mounted.current) return;
          if (currentConfig.current === next) {
            currentConfig.current = saved.config;
            setState(saved);
          }
          setError(null);
          onChanged();
        } catch (e: unknown) {
          if (currentConfig.current === next) {
            currentConfig.current = previous;
            if (mounted.current) {
              setState((prev) => (prev ? { ...prev, config: previous } : prev));
            }
          }
          if (mounted.current) setError(String(e));
        }
      });
    },
    [onChanged],
  );

  const decisionProviders = useMemo(
    () =>
      (providers?.list ?? [])
        .filter(isDecisionProvider)
        .sort(
          (a, b) =>
            Number(b.id === DECISION_PROVIDER_ID) - Number(a.id === DECISION_PROVIDER_ID) ||
            a.displayName.localeCompare(b.displayName),
        ),
    [providers],
  );
  const opened = providers?.list.find((spec) => spec.id === openedId);

  const closeForm = useCallback(
    (preserveError = false) => {
      setEditing(null);
      void reload(preserveError);
      onChanged();
      void loadDecision();
    },
    [reload, onChanged, loadDecision],
  );

  useBackClose(opened !== undefined, () => setOpenedId(null));
  useBackClose(editing !== null, () => closeForm(false));

  useEffect(() => {
    if (!onRegisterEscape) return;
    if (editing !== null) {
      onRegisterEscape(() => {
        closeForm(false);
        return true;
      });
    } else if (opened !== undefined) {
      onRegisterEscape(() => {
        setOpenedId(null);
        return true;
      });
    } else {
      onRegisterEscape(null);
    }
    return () => onRegisterEscape(null);
  }, [editing, opened, closeForm, onRegisterEscape]);

  const askServer = async (spec: ProviderSpec) => {
    if (inFlight.current.has(spec.id)) return;
    inFlight.current.add(spec.id);
    setAsking(new Set(inFlight.current));
    try {
      await ask(spec);
    } finally {
      inFlight.current.delete(spec.id);
      if (mounted.current) {
        setAsking(new Set(inFlight.current));
        setNow(Date.now());
      }
      onChanged();
      void loadDecision();
    }
  };

  const candidates = useMemo(() => decisionCandidates(models), [models]);

  if (editing !== null) {
    return (
      <>
        <button type="button" className="prov-back" onClick={() => closeForm(false)}>
          <CaretLeft size={13} aria-hidden="true" /> {opened?.displayName ?? t("decision.title")}
        </button>
        <ProviderForm
          key={editing.isNew ? "new" : editing.draft.id}
          draft={editing.draft}
          isNew={editing.isNew}
          focusKey={editing.focusKey}
          taken={providers?.list.map((spec) => spec.id) ?? []}
          onSave={save}
          onSaved={() => closeForm(true)}
          onCancel={() => closeForm(false)}
          checkedAt={providers?.polls[editing.draft.id]?.checkedAt}
        />
      </>
    );
  }

  if (opened) {
    return (
      <div className="set-wide">
        <button type="button" className="prov-back" autoFocus onClick={() => setOpenedId(null)}>
          <CaretLeft size={13} aria-hidden="true" /> {t("decision.title")}
        </button>
        <SettingsHeader
          title={opened.displayName}
          lede={[
            t(PROTOCOL_LABEL_KEY[opened.protocol]),
            providerAddress(opened.baseUrl).host,
            t(SOURCE_LABEL[(keySources[opened.id] ?? { kind: "loading" as const }).kind]),
          ].join(" · ")}
          actions={
            <button
              type="button"
              className="btn btn-small"
              onClick={() => setEditing({ draft: draftFromSpec(opened), isNew: false })}
            >
              {t("prov.edit_row")}
            </button>
          }
        />
        {providerError !== null && (
          <div className="set-error" role="alert">
            {providerError}
          </div>
        )}
        {(() => {
          const raw = pollErrors[opened.id] ?? providers?.polls[opened.id]?.error;
          const local = providerAddress(opened.baseUrl).local;
          if (raw) {
            return (
              <div className="prov-banner" role="alert">
                <div className="prov-banner-title">{local ? t("prov.local_hint") : pollErrorLabel(raw)}</div>
                <div className="prov-banner-raw">{raw}</div>
              </div>
            );
          }
          return local ? <p className="set-lede">{t("prov.local_hint")}</p> : null;
        })()}
        <ModelCatalog
          key={opened.id}
          spec={opened}
          checkedAt={providers?.polls[opened.id]?.checkedAt}
          onSave={async (spec) => {
            const saved = await save(spec);
            if (saved) {
              onChanged();
              void loadDecision();
            }
            return saved;
          }}
        />
      </div>
    );
  }

  const config = state?.config ?? null;
  const resolved = state?.resolved ?? null;
  const probeTarget = resolved?.model ?? config?.model ?? null;

  const runProbe = async () => {
    if (!probeTarget || probing) return;
    setProbing(true);
    setProbeResult(null);
    try {
      const result = await probeDecisionModel(
        probeTarget.provider,
        probeTarget.model,
        config?.reviewTimeoutMs,
      );
      if (mounted.current) setProbeResult(result);
    } catch (e: unknown) {
      if (mounted.current) {
        setProbeResult({
          status: "failed",
          error: e instanceof Error ? e.message : String(e),
          latencyMs: 0,
        });
      }
    } finally {
      if (mounted.current) setProbing(false);
    }
  };

  const resolvedHint = (() => {
    if (!config) return undefined;
    if (!config.enabled) return t("decision.resolved_disabled");
    if (resolved) {
      const key =
        resolved.source === "explicit"
          ? "decision.resolved_explicit"
          : resolved.source === "router"
            ? "decision.resolved_router"
            : "decision.resolved_preset";
      return t(key, { model: resolved.model.model, provider: resolved.model.provider });
    }
    if (config.model) {
      return t("decision.resolved_missing", { model: config.model.model });
    }
    return t("decision.resolved_none");
  })();

  const sourceOf = (spec: ProviderSpec) => keySources[spec.id] ?? { kind: "loading" as const };
  const statusOf = (spec: ProviderSpec) =>
    providerStatus(
      spec,
      sourceOf(spec),
      providers?.polls[spec.id],
      asking.has(spec.id),
      pollErrors[spec.id],
    );

  return (
    <>
      <SettingsHeader
        title={t("decision.title")}
        lede={t("decision.lede")}
        actions={
          config !== null && (
            <Badge
              tone={!config.enabled ? "neutral" : resolved !== null ? "ok" : "warn"}
            >
              {!config.enabled
                ? t("decision.status_disabled")
                : resolved !== null
                  ? t("decision.status_active", { model: resolved.model.model })
                  : t("decision.status_unconfigured")}
            </Badge>
          )
        }
      />

      {(error !== null || providerError !== null) && (
        <div className="set-error" role="alert">
          <span>{error ?? providerError}</span>
          {state === null && (
            <button type="button" className="btn btn-small" onClick={() => void loadDecision()}>
              {t("prov.retry")}
            </button>
          )}
        </div>
      )}

      <SettingsSection
        title={t("decision.server_title")}
        hint={t("decision.server_hint")}
        action={
          <button
            type="button"
            className="btn btn-small btn-accent"
            onClick={() => setEditing({ draft: emptyDraft("decision"), isNew: true })}
          >
            <Plus size={14} aria-hidden="true" />
            {t("prov.add")}
          </button>
        }
      >
        {providers !== null ? (
          <div className="providers-list">
            {decisionProviders.map((spec) => (
              <ProviderRow
                key={spec.id}
                spec={spec}
                source={sourceOf(spec)}
                poll={providers.polls[spec.id]}
                status={statusOf(spec)}
                pollError={pollErrors[spec.id]}
                now={now}
                muted={false}
                current={false}
                locked={asking.has(spec.id)}
                onOpen={() => setOpenedId(spec.id)}
                onAsk={() => void askServer(spec)}
                onEdit={(focusKey = false) =>
                  setEditing({ draft: draftFromSpec(spec), isNew: false, focusKey })
                }
                onDelete={() =>
                  void remove(spec.id).then((ok) => {
                    if (ok) {
                      onChanged();
                      void loadDecision();
                    }
                  })
                }
              />
            ))}
          </div>
        ) : (
          <p className="set-empty" role="status">
            {t("prov.loading")}
          </p>
        )}
      </SettingsSection>

      {config !== null && (
        <>
          <SettingsSection title={t("decision.model_title")} hint={t("decision.model_hint")}>
            <div className="set-rows">
              <Row name={t("decision.enabled")} hint={t("decision.enabled_hint")}>
                <Switch
                  on={config.enabled}
                  label={t("decision.enabled")}
                  onChange={(enabled) => patchConfig({ enabled })}
                />
              </Row>

              <Row name={t("decision.active_model")} hint={resolvedHint}>
                <ModelSelector
                  mono
                  label={t("decision.active_model")}
                  variant="select"
                  models={candidates}
                  value={
                    config.model
                      ? { model: config.model.model, provider: config.model.provider }
                      : null
                  }
                  noneLabel={t("decision.model_auto")}
                  unavailableLabel={
                    config.model
                      ? t("models.unavailable", {
                          id: `${config.model.model} · ${config.model.provider}`,
                        })
                      : undefined
                  }
                  onChange={(chosen) => {
                    patchConfig({
                      model: chosen ? { provider: chosen.providerId, model: chosen.id } : null,
                    });
                  }}
                />
              </Row>

              <Row
                name={t("decision.probe_title")}
                hint={
                  probeResult ? (
                    <ProbeHint result={probeResult} />
                  ) : (
                    t("decision.probe_hint")
                  )
                }
              >
                <div className="decision-probe-control">
                  {probeResult !== null && <ProbeBadge result={probeResult} />}
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={probeTarget === null || probing}
                    onClick={() => void runProbe()}
                  >
                    <Pulse size={14} aria-hidden="true" />
                    {probing ? t("decision.probe_running") : t("decision.probe_run")}
                  </button>
                </div>
              </Row>
            </div>
          </SettingsSection>

          <SettingsSection title={t("decision.params_title")} hint={t("decision.params_hint")}>
            <div className="set-rows">
              <NumericSettingRow
                label={t("decision.review_threshold")}
                hint={t("decision.review_threshold_hint")}
                value={formatThreshold(config.reviewThreshold)}
                min="0"
                max="1"
                step="0.05"
                onCommit={(raw) => {
                  const parsed = parseThresholdInput(raw);
                  if (parsed === null) return false;
                  if (parsed !== config.reviewThreshold) {
                    patchConfig({ reviewThreshold: parsed });
                  }
                  return true;
                }}
              />

              <NumericSettingRow
                label={t("decision.review_timeout")}
                hint={t("decision.review_timeout_hint")}
                value={formatTimeoutSeconds(config.reviewTimeoutMs)}
                min="0.1"
                max="300"
                step="1"
                suffix={t("decision.unit_sec")}
                onCommit={(raw) => {
                  const parsed = parseTimeoutSeconds(raw);
                  if (parsed === null) return false;
                  if (parsed !== config.reviewTimeoutMs) {
                    patchConfig({ reviewTimeoutMs: parsed });
                  }
                  return true;
                }}
              />

              <Row name={t("decision.enable_tool")} hint={t("decision.enable_tool_hint")}>
                <Switch
                  on={config.enableTool}
                  label={t("decision.enable_tool")}
                  onChange={(enableTool) => patchConfig({ enableTool })}
                />
              </Row>

              {config.enableTool && (
                <NumericSettingRow
                  label={t("decision.tool_timeout")}
                  hint={t("decision.tool_timeout_hint")}
                  value={formatTimeoutSeconds(config.toolTimeoutMs)}
                  min="0.1"
                  max="300"
                  step="5"
                  suffix={t("decision.unit_sec")}
                  onCommit={(raw) => {
                    const parsed = parseTimeoutSeconds(raw);
                    if (parsed === null) return false;
                    if (parsed !== config.toolTimeoutMs) {
                      patchConfig({ toolTimeoutMs: parsed });
                    }
                    return true;
                  }}
                />
              )}

              <Row name={t("decision.chat_fallback")} hint={t("decision.chat_fallback_hint")}>
                <Switch
                  on={config.allowChatFallback}
                  label={t("decision.chat_fallback")}
                  onChange={(allowChatFallback) => patchConfig({ allowChatFallback })}
                />
              </Row>
            </div>
          </SettingsSection>
        </>
      )}

      <RoutingSection
        models={models}
        defaultDecider={resolved?.model ?? config?.model ?? null}
        onChanged={() => {
          onChanged();
          void loadDecision();
        }}
        draft={routingDraft}
        onDraftChange={onRoutingDraftChange}
      />
    </>
  );
}

function ProbeBadge({ result }: { result: DecisionProbeResult }) {
  if (result.status === "systemOne") {
    return (
      <Badge tone="ok">
        <CheckCircle size={12} aria-hidden="true" />
        {t("decision.probe_badge_systemone", { ms: result.latencyMs })}
      </Badge>
    );
  }
  if (result.status === "chatOnly") {
    return (
      <Badge tone="warn">
        <WarningCircle size={12} aria-hidden="true" />
        {t("decision.probe_badge_chat", { ms: result.latencyMs })}
      </Badge>
    );
  }
  return (
    <Badge tone="err">
      <WarningCircle size={12} aria-hidden="true" />
      {t("decision.probe_badge_failed")}
    </Badge>
  );
}

function ProbeHint({ result }: { result: DecisionProbeResult }) {
  if (result.status === "systemOne") {
    return (
      <>
        {t("decision.probe_ok_detail", {
          score: result.probability.toFixed(2),
          ms: result.latencyMs,
        })}
      </>
    );
  }
  if (result.status === "chatOnly") {
    return <>{t("decision.probe_chat_detail", { ms: result.latencyMs })}</>;
  }
  return <span className="decision-probe-error">{result.error}</span>;
}

function NumericSettingRow({
  label,
  hint,
  value,
  min,
  max,
  step,
  suffix,
  onCommit,
}: {
  label: string;
  hint: string;
  value: string;
  min: string;
  max: string;
  step: string;
  suffix?: string;
  onCommit: (raw: string) => boolean;
}) {
  const [draft, setDraft] = useState(value);
  const inputId = useId();

  useEffect(() => {
    setDraft(value);
  }, [value]);

  const commit = () => {
    if (!onCommit(draft)) {
      setDraft(value);
    }
  };

  return (
    <Row name={<label htmlFor={inputId}>{label}</label>} hint={hint}>
      <div className="prov-input-with-tag decision-num-control">
        <input
          id={inputId}
          className="prov-input prov-input-mono prov-input-dense"
          type="number"
          min={min}
          max={max}
          step={step}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.currentTarget.blur();
            } else if (e.key === "Escape") {
              setDraft(value);
            }
          }}
        />
        {suffix && (
          <span className="prov-unit" aria-hidden="true">
            {suffix}
          </span>
        )}
      </div>
    </Row>
  );
}
