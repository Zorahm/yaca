/**
 * The provider's model list (§10).
 */

import {
  ArrowClockwise,
  CaretDown,
  CaretRight,
  Info,
  Question,
  Sparkle,
  Warning,
  X,
} from "@phosphor-icons/react";
import { useEffect, useMemo, useRef, useState } from "react";

import type { ModelInfo, OpenRouterRouting, Protocol } from "../../core/client";
import { isOfficialUrl, isOpenRouter } from "../../core/provider";
import { t, tp } from "../../i18n";
import { ModelRow } from "./ModelRow";
import { FilterPills, SearchInput } from "./Primitives";
import {
  collectInferredCatalogs,
  compareModelsByName,
  DEFAULT_CONTEXT_MAX,
  DEFAULT_MAX_OUTPUT,
  inferVendor,
  getModelPriceStatus,
  parsePriceInput,
  parseTokensInput,
  resetModelToProvider,
  type ProviderModelItem,
} from "./provider";
import { pollAge } from "./providerStatus";

type FilterType = "all" | "enabled" | "edited" | "no_price";

export function ModelsList({
  providerId = "",
  baseUrl = "",
  protocol = "openai",
  openrouterRouting,
  models,
  busy,
  pickingCurrent = false,
  answered,
  error,
  isLocal = false,
  subscription = false,
  onAsk,
  onPickCurrent,
  onModelsChange,
  saveState = "idle",
  canAsk = true,
  checkedAt,
}: {
  providerId?: string;
  baseUrl?: string;
  protocol?: Protocol;
  openrouterRouting?: OpenRouterRouting;
  models: ModelInfo[];
  busy: boolean;
  pickingCurrent?: boolean;
  answered: boolean;
  error: string | null;
  isLocal?: boolean;
  subscription?: boolean;
  onAsk: () => void;
  onPickCurrent?: () => void;
  onModelsChange: (models: ModelInfo[]) => void;
  saveState?: "idle" | "saving" | "saved" | "error";
  canAsk?: boolean;
  checkedAt?: number;
}) {
  const isOpenRouterProvider = isOpenRouter(providerId, baseUrl);
  const [now, setNow] = useState(Date.now);
  const copyTimer = useRef<number | null>(null);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => {
      clearInterval(timer);
      if (copyTimer.current !== null) clearTimeout(copyTimer.current);
    };
  }, []);

  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<FilterType>("all");
  const [collapsedVendors, setCollapsedVendors] = useState<Set<string>>(new Set());
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [showAddForm, setShowAddForm] = useState(false);
  const [showHelp, setShowHelp] = useState(false);
  const [hasChanges, setHasChanges] = useState(false);

  const [addId, setAddId] = useState("");
  const [addName, setAddName] = useState("");
  const [addContext, setAddContext] = useState("1 000 000");
  const [addOutput, setAddOutput] = useState("128 000");
  const [addPriceIn, setAddPriceIn] = useState("");
  const [addPriceOut, setAddPriceOut] = useState("");
  const supportsChat = protocol !== "decision";
  const [addTools, setAddTools] = useState(supportsChat);
  const [addVision, setAddVision] = useState(false);
  const [addReasoning, setAddReasoning] = useState(false);
  const [addDecision, setAddDecision] = useState(protocol === "decision");
  const [addError, setAddError] = useState<string | null>(null);

  const copyId = (id: string, e: React.MouseEvent) => {
    e.stopPropagation();
    void navigator.clipboard.writeText(id);
    setCopiedId(id);
    if (copyTimer.current !== null) clearTimeout(copyTimer.current);
    copyTimer.current = window.setTimeout(() => {
      setCopiedId(null);
      copyTimer.current = null;
    }, 1500);
  };

  const toggleVendor = (vendor: string) => {
    setCollapsedVendors((current) => {
      const next = new Set(current);
      if (next.has(vendor)) next.delete(vendor);
      else next.add(vendor);
      return next;
    });
  };

  const updateModel = (updated: ProviderModelItem) => {
    setHasChanges(true);
    onModelsChange(models.map((m) => (m.id === updated.id ? updated : m)));
  };

  const resetModel = (id: string) => {
    setHasChanges(true);
    const target = models.find((m) => m.id === id) as ProviderModelItem | undefined;
    if (!target) return;
    updateModel(resetModelToProvider(target));
  };

  const deleteModel = (id: string) => {
    setHasChanges(true);
    if (expandedId === id) setExpandedId(null);
    onModelsChange(models.filter((m) => m.id !== id));
  };

  const submitAddModel = (e: React.FormEvent) => {
    e.preventDefault();
    const id = addId.trim();
    const name = addName.trim() || id;
    if (!id) {
      setAddError(t("prov.add_model_error_id"));
      return;
    }
    if (models.some((m) => m.id === id)) {
      setAddError(t("prov.add_model_error_dup", { id }));
      return;
    }

    const context = parseTokensInput(addContext);
    const outputText = supportsChat ? addOutput : "";
    const output = parseTokensInput(outputText);
    const reasoning = supportsChat && addReasoning;
    const pIn = parsePriceInput(addPriceIn);
    const pOut = parsePriceInput(addPriceOut);
    if ((addContext.trim() && context === null) || (outputText.trim() && output === null)) {
      setAddError(t("prov.error_context", { name }));
      return;
    }
    if ((addPriceIn.trim() && pIn === null) || (addPriceOut.trim() && pOut === null)) {
      setAddError(t("prov.error_price", { name }));
      return;
    }
    const ctx = context ?? DEFAULT_CONTEXT_MAX;
    const out = output ?? DEFAULT_MAX_OUTPUT;

    const newModel: ProviderModelItem = {
      id,
      providerId,
      displayName: name,
      contextMax: ctx,
      maxOutput: out,
      pricing: { input: pIn ?? 0, output: pOut ?? 0 },
      pricingByHand: pIn !== null || pOut !== null,
      supportsEffort: reasoning,
      supportsThinking: reasoning,
      contextSource: context === null ? "default_guess" : "hand",
      supportsImages: addVision,
      byHand: true,
      enabled: true,
      decision: protocol === "decision" || addDecision || undefined,
      overrides: {
        contextMax: context ?? undefined,
        maxOutput: output ?? undefined,
        inputPrice: pIn ?? undefined,
        outputPrice: pOut ?? undefined,
        supportsEffort: supportsChat ? reasoning : undefined,
        ...(supportsChat && addDecision ? { decision: true } : {}),
      },
      supportedParameters: addTools ? ["tools"] : [],
      inputModalities: addVision ? ["text", "image"] : ["text"],
    };

    setHasChanges(true);
    onModelsChange([...models, newModel]);

    setAddId("");
    setAddName("");
    setAddContext("1 000 000");
    setAddOutput("128 000");
    setAddPriceIn("");
    setAddPriceOut("");
    setAddTools(supportsChat);
    setAddVision(false);
    setAddReasoning(false);
    setAddDecision(protocol === "decision");
    setAddError(null);
    setShowAddForm(false);
    setExpandedId(id);
  };

  const filteredModels = useMemo(() => {
    return models.filter((m) => {
      const item = m as ProviderModelItem;
      if (search.trim()) {
        const q = search.toLowerCase().trim();
        if (!m.displayName.toLowerCase().includes(q) && !m.id.toLowerCase().includes(q)) {
          return false;
        }
      }
      if (filter === "enabled") {
        if (item.enabled === false) return false;
      } else if (filter === "edited") {
        const edited =
          m.contextSource === "hand" ||
          m.pricingByHand ||
          item.overrides !== undefined ||
          m.byHand;
        if (!edited) return false;
      } else if (filter === "no_price") {
        const status = getModelPriceStatus(m, isLocal);
        if (
          status.kind !== "unknown" &&
          !(status.kind === "known" && (status.input === undefined || status.output === undefined))
        ) {
          return false;
        }
      }
      return true;
    });
  }, [models, search, filter, isLocal]);

  const vendorGroups = useMemo(() => {
    const vendors = new Set<string>();
    for (const m of filteredModels) {
      const v = inferVendor(m.id);
      if (v) vendors.add(v);
    }
    if (vendors.size < 2) return null;

    const grouped = new Map<string, ModelInfo[]>();
    for (const m of filteredModels) {
      const v = inferVendor(m.id) || "other";
      if (!grouped.has(v)) grouped.set(v, []);
      grouped.get(v)!.push(m);
    }
    const groups: Array<{ vendor: string; list: ModelInfo[] }> = [];
    for (const [vendor, list] of grouped) {
      groups.push({ vendor, list: [...list].sort(compareModelsByName) });
    }
    groups.sort((a, b) => {
      if (a.vendor === "other") return 1;
      if (b.vendor === "other") return -1;
      return a.vendor.localeCompare(b.vendor, undefined, { sensitivity: "base" });
    });
    return groups;
  }, [filteredModels]);

  const filtersActive = search.trim() !== "" || filter !== "all";
  const inferredCatalogs = useMemo(() => collectInferredCatalogs(models), [models]);
  const showUnofficialBanner = !isLocal && !isOfficialUrl(baseUrl) && inferredCatalogs.length > 0;

  return (
    <div className="prov-models-container">
      <div className="prov-models-head-bar">
        <div className="prov-models-explanation-row">
          <span>{t("prov.models_explanation")}</span>
          <button
            type="button"
            className="prov-icon-btn"
            onClick={() => setShowHelp(!showHelp)}
            title={t("prov.models_help")}
            aria-label={t("prov.models_help")}
            aria-expanded={showHelp}
          >
            <Question size={13} aria-hidden="true" />
          </button>
        </div>

        <div className="prov-models-status-group">
          {error ? (
            <>
              <span className="prov-poll-error">{t("prov.poll_error_note")}</span>
              <button
                type="button"
                className="btn btn-small"
                onClick={onAsk}
                disabled={busy || !canAsk}
              >
                <ArrowClockwise size={13} className={busy ? "spin" : ""} aria-hidden="true" />
                {t("prov.retry")}
              </button>
            </>
          ) : (
            <>
              <span className="prov-poll-status">
                {models.length === 0
                  ? t("prov.models_none")
                  : answered
                    ? t("prov.poll_status_updated", {
                        time: checkedAt === undefined ? t("prov.just_now") : pollAge(checkedAt, now),
                        count: tp("prov.models_count", models.length),
                      })
                    : tp("prov.models_count", models.length)}
              </span>
              <button
                type="button"
                className="btn btn-small"
                onClick={onAsk}
                disabled={busy || pickingCurrent || !canAsk}
              >
                <ArrowClockwise size={13} className={busy ? "spin" : ""} aria-hidden="true" />
                {busy ? t("prov.models_asking") : t("prov.models_ask")}
              </button>
            </>
          )}

          {onPickCurrent && models.length > 0 && (
            <button
              type="button"
              className="btn btn-small"
              onClick={onPickCurrent}
              disabled={busy || pickingCurrent}
            >
              <Sparkle size={13} aria-hidden="true" />
              {pickingCurrent ? t("prov.picking_current") : t("prov.pick_current")}
            </button>
          )}

          {!subscription && (
            <button
              type="button"
              className="btn btn-small"
              onClick={() => setShowAddForm(!showAddForm)}
            >
              {t("prov.add_model_manual")}
            </button>
          )}
        </div>
      </div>

      {showUnofficialBanner && (
        <div className="prov-unofficial-banner" role="note">
          <Warning size={14} weight="bold" aria-hidden="true" />
          <span>
            {t("prov.unofficial_banner", { sources: inferredCatalogs.join(", ") })}
          </span>
        </div>
      )}

      {showHelp && (
        <div className="prov-help-box">
          <p>{t("prov.form_models_hint")}</p>
          <p>{t("prov.context_hint")}</p>
          {!subscription && <p>{t("prov.price_hint")}</p>}
        </div>
      )}

      {hasChanges && (
        <div className="prov-notice-banner">
          <Info size={14} weight="bold" aria-hidden="true" />
          <span>{t("prov.models_notice_reopen")}</span>
          {saveState !== "idle" && (
            <span className="prov-saved-badge" data-state={saveState} role="status">
              {t(
                saveState === "saved"
                  ? "prov.saved_indicator"
                  : saveState === "saving"
                    ? "prov.saving_indicator"
                    : "prov.save_failed",
              )}
            </span>
          )}
        </div>
      )}

      {showAddForm && (
        <form className="prov-add-model-card" onSubmit={submitAddModel}>
          <div className="prov-add-model-head">
            <span className="prov-add-model-title">{t("prov.add_model_title")}</span>
            <button
              type="button"
              className="prov-icon-btn"
              aria-label={t("common.close")}
              onClick={() => setShowAddForm(false)}
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>

          <div className="prov-add-model-grid">
            <label className="prov-field">
              <span className="prov-label">{t("prov.add_model_id")} *</span>
              <input
                className="prov-input prov-input-mono"
                required
                placeholder="vendor/model-name"
                value={addId}
                onChange={(e) => setAddId(e.target.value)}
              />
            </label>

            <label className="prov-field">
              <span className="prov-label">{t("prov.form_name")}</span>
              <input
                className="prov-input"
                placeholder={t("prov.form_name")}
                value={addName}
                onChange={(e) => setAddName(e.target.value)}
              />
            </label>

            <label className="prov-field">
              <span className="prov-label">{t("prov.table_context")}</span>
              <input
                className="prov-input prov-input-mono"
                placeholder="1M / 1 000 000"
                value={addContext}
                onChange={(e) => setAddContext(e.target.value)}
              />
            </label>

            {supportsChat && (
              <label className="prov-field">
                <span className="prov-label">{t("prov.form_model_output")}</span>
                <input
                  className="prov-input prov-input-mono"
                  placeholder="128k / 128 000"
                  value={addOutput}
                  onChange={(e) => setAddOutput(e.target.value)}
                />
              </label>
            )}

            <label className="prov-field">
              <span className="prov-label">{t("prov.price_input")}</span>
              <input
                className="prov-input prov-input-mono"
                placeholder="$5"
                value={addPriceIn}
                onChange={(e) => setAddPriceIn(e.target.value)}
              />
            </label>

            <label className="prov-field">
              <span className="prov-label">{t("prov.price_output")}</span>
              <input
                className="prov-input prov-input-mono"
                placeholder="$25"
                value={addPriceOut}
                onChange={(e) => setAddPriceOut(e.target.value)}
              />
            </label>
          </div>

          <div className="prov-add-model-checks">
            <label className="prov-check-label">
              <input
                type="checkbox"
                checked={addTools}
                onChange={(e) => setAddTools(e.target.checked)}
              />
              <span>{t("prov.cap_tools")}</span>
            </label>
            <label className="prov-check-label">
              <input
                type="checkbox"
                checked={addVision}
                onChange={(e) => setAddVision(e.target.checked)}
              />
              <span>{t("prov.cap_vision")}</span>
            </label>
            {supportsChat && (
              <label className="prov-check-label">
                <input
                  type="checkbox"
                  checked={addReasoning}
                  onChange={(e) => setAddReasoning(e.target.checked)}
                />
                <span>{t("prov.cap_reasoning")}</span>
              </label>
            )}
            {supportsChat && (
              <label className="prov-check-label">
                <input
                  type="checkbox"
                  checked={addDecision}
                  onChange={(e) => setAddDecision(e.target.checked)}
                />
                <span>{t("prov.cap_decision")}</span>
              </label>
            )}
          </div>

          {addError && (
            <div className="prov-problems" role="alert">
              {addError}
            </div>
          )}

          <div className="prov-add-model-foot">
            <button
              type="button"
              className="btn btn-small"
              onClick={() => setShowAddForm(false)}
            >
              {t("prov.form_cancel")}
            </button>
            <button type="submit" className="btn btn-small btn-accent">
              {t("prov.add_model_submit")}
            </button>
          </div>
        </form>
      )}

      <div className="prov-controls-bar">
        <SearchInput
          value={search}
          onChange={setSearch}
          placeholder={t("prov.search_models")}
          label={t("prov.search_models")}
          clearLabel={t("set.clear_search")}
        />

        <FilterPills<FilterType>
          label={t("prov.table_model")}
          value={filter}
          onChange={setFilter}
          options={
            subscription
              ? [
                  { value: "all", label: t("prov.filter_all") },
                  { value: "enabled", label: t("prov.filter_enabled") },
                  { value: "edited", label: t("prov.filter_edited") },
                ]
              : [
                  { value: "all", label: t("prov.filter_all") },
                  { value: "enabled", label: t("prov.filter_enabled") },
                  { value: "edited", label: t("prov.filter_edited") },
                  { value: "no_price", label: t("prov.filter_no_price") },
                ]
          }
        />
      </div>

      <div className={`prov-table${subscription ? " prov-table-subscription" : ""}`}>
        <div className="prov-table-head">
          <span />
          <span>{t("prov.table_model")}</span>
          <span>{t("prov.table_context")}</span>
          {!subscription && <span>{t("prov.table_pricing")}</span>}
          <span>{t("prov.table_capabilities")}</span>
          <span />
        </div>

        {filteredModels.length === 0 ? (
          <div className="prov-table-empty">
            {models.length === 0 ? (
              t("prov.models_none")
            ) : (
              <div className="ctx-empty-filtered">
                <span>{t("prov.models_filtered_empty")}</span>
                {filtersActive && (
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() => {
                      setSearch("");
                      setFilter("all");
                    }}
                  >
                    {t("proj.filter_reset")}
                  </button>
                )}
              </div>
            )}
          </div>
        ) : vendorGroups ? (
          vendorGroups.map((group) => {
            const isCollapsed = collapsedVendors.has(group.vendor);
            return (
              <div key={group.vendor} className="prov-vendor-section">
                <button
                  type="button"
                  className="prov-vendor-header"
                  aria-expanded={!isCollapsed}
                  onClick={() => toggleVendor(group.vendor)}
                >
                  {isCollapsed ? (
                    <CaretRight size={12} aria-hidden="true" />
                  ) : (
                    <CaretDown size={12} aria-hidden="true" />
                  )}
                  <span className="prov-vendor-name">{group.vendor}</span>
                  <span className="prov-vendor-count">({group.list.length})</span>
                </button>
                {!isCollapsed &&
                  group.list.map((model) => (
                    <ModelRow
                      key={model.id}
                      model={model as ProviderModelItem}
                      protocol={protocol}
                      isOpenRouterProvider={isOpenRouterProvider}
                      openrouterRouting={openrouterRouting}
                      isExpanded={expandedId === model.id}
                      isLocal={isLocal}
                      subscription={subscription}
                      grouped
                      copiedId={copiedId}
                      onToggleExpand={() =>
                        setExpandedId(expandedId === model.id ? null : model.id)
                      }
                      onCopyId={copyId}
                      onUpdate={updateModel}
                      onReset={() => resetModel(model.id)}
                      onDelete={model.byHand ? () => deleteModel(model.id) : undefined}
                    />
                  ))}
              </div>
            );
          })
        ) : (
          filteredModels.map((model) => (
            <ModelRow
              key={model.id}
              model={model as ProviderModelItem}
              protocol={protocol}
              isOpenRouterProvider={isOpenRouterProvider}
              openrouterRouting={openrouterRouting}
              isExpanded={expandedId === model.id}
              isLocal={isLocal}
              subscription={subscription}
              copiedId={copiedId}
              onToggleExpand={() =>
                setExpandedId(expandedId === model.id ? null : model.id)
              }
              onCopyId={copyId}
              onUpdate={updateModel}
              onReset={() => resetModel(model.id)}
              onDelete={model.byHand ? () => deleteModel(model.id) : undefined}
            />
          ))
        )}
      </div>
    </div>
  );
}
