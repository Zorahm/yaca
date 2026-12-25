/** Read-only model summary and the expanded editor share the same effective values. */
import { ArrowClockwise, Check, Copy, Eye, EyeSlash, PencilSimple, Question } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import type { OpenRouterRouting, Protocol } from "../../core/client";
import { t } from "../../i18n";
import { DecisionMark } from "../brand";
import { tokens } from "../format";
import { InlineConfirm } from "./Primitives";
import {
  editCache,
  editContext,
  editDecision,
  editMaxOutput,
  editPrice,
  extractDateAlias,
  formatPrice,
  formatTokens,
  getEffectiveFieldSource,
  getInferredPriceCatalog,
  getModelCapabilities,
  getModelPriceStatus,
  trimVendorPrefix,
  hasEdits,
  isEdited,
  parsePriceInput,
  parseTokensInput,
  resetField,
  validContextSize,
  type FieldSource,
  type ProviderModelItem,
} from "./provider";
import { OpenRouterEndpointsSection } from "./OpenRouterEndpointsSection";
import { ReasoningEditor } from "./ReasoningEditor";

export function ModelRow({
  model,
  protocol = "openai",
  isOpenRouterProvider = false,
  openrouterRouting,
  isExpanded,
  isLocal,
  subscription = false,
  grouped = false,
  copiedId,
  onToggleExpand,
  onCopyId,
  onUpdate,
  onReset,
  onDelete,
}: {
  model: ProviderModelItem;
  protocol?: Protocol;
  isOpenRouterProvider?: boolean;
  openrouterRouting?: OpenRouterRouting;
  isExpanded: boolean;
  isLocal: boolean;
  subscription?: boolean;
  grouped?: boolean;
  copiedId: string | null;
  onToggleExpand: () => void;
  onCopyId: (id: string, e: React.MouseEvent) => void;
  onUpdate: (updated: ProviderModelItem) => void;
  onReset: () => void;
  onDelete?: () => void;
}) {
  const isEnabled = model.enabled;
  const isEditedContext = isEdited(model, "contextMax");
  const isEditedPrice = isEdited(model, "inputPrice") || isEdited(model, "outputPrice");
  const isEditedOutput = isEdited(model, "maxOutput");
  const isEditedEffort = isEdited(model, "supportsEffort") || isEdited(model, "reasoning");
  const isEditedDecision = isEdited(model, "decision");
  const hasAnyOverride = hasEdits(model);

  const priceStatus = getModelPriceStatus(model, isLocal);
  const inferredPriceCatalog = getInferredPriceCatalog(model);
  const supportsChat = protocol !== "decision";
  const capabilities = getModelCapabilities(model).filter((cap) => supportsChat || cap !== "reasoning");
  if (!supportsChat && !capabilities.includes("decision")) {
    capabilities.push("decision");
  }
  const dateAlias = extractDateAlias(model.id);
  const contextIsGuess = model.contextSource === "default_guess" && !isEditedContext;
  const outputIsGuess = model.fetched?.maxOutput === undefined && !isEditedOutput;

  const isDeprecated =
    (model.expirationDate && new Date(model.expirationDate) < new Date()) ||
    model.id.includes(":deprecated");

  return (
    <div className={`prov-row-wrap ${isExpanded ? "expanded" : ""} ${!isEnabled ? "disabled" : ""}`}>
      <div className="prov-row-collapsed">
        <button
          type="button"
          className={`prov-vis-btn ${isEnabled ? "active" : ""}`}
          onClick={() => onUpdate({ ...model, enabled: !isEnabled })}
          title={t("prov.toggle_visibility")}
          aria-label={`${t("prov.toggle_visibility")}: ${model.displayName}`}
          aria-pressed={isEnabled}
        >
          {isEnabled ? <Eye size={14} aria-hidden="true" /> : <EyeSlash size={14} aria-hidden="true" />}
        </button>

        <div className="prov-cell-model">
          <button
            type="button"
            className="prov-row-toggle-btn"
            aria-expanded={isExpanded}
            onClick={onToggleExpand}
          >
            <div className="prov-model-title">
              <span>{grouped ? trimVendorPrefix(model.displayName, model.id) : model.displayName}</span>
              {isDeprecated && (
                <span className="badge-deprecated">{t("prov.badge_deprecated")}</span>
              )}
              {model.byHand && (
                <span className="badge-manual">{t("prov.badge_manual")}</span>
              )}
            </div>
          </button>
          <div className="prov-model-meta">
            <span className="prov-mono-id" title={model.id}>
              {dateAlias.date ? dateAlias.base : model.id}
            </span>
            {dateAlias.date && (
              <span className="prov-date-chip">{dateAlias.date}</span>
            )}
            <button
              type="button"
              className="prov-copy-id-btn"
              onClick={(e) => onCopyId(model.id, e)}
              title={t("prov.copy_id")}
              aria-label={`${t("prov.copy_id")}: ${model.id}`}
            >
              {copiedId === model.id ? (
                <Check size={11} className="copy-ok" aria-hidden="true" />
              ) : (
                <Copy size={11} aria-hidden="true" />
              )}
            </button>
          </div>
        </div>

        <div className="prov-cell-context">
          {contextIsGuess ? (
            <span className="prov-val-default" title={t("prov.context_hint")}>
              {tokens(model.contextMax)} ({t("prov.default_short")}){" "}
              <Question size={11} aria-hidden="true" />
            </span>
          ) : isEditedContext ? (
            <span className="prov-val-edited">
              {tokens(model.contextMax)}
              <span className="dot-edited" title={t("prov.edited")}>
                •
              </span>
            </span>
          ) : (
            <span className="prov-val-api">{tokens(model.contextMax)}</span>
          )}
          {supportsChat && model.maxOutput > 0 && (
            <span className={`prov-subline ${outputIsGuess ? "prov-val-default" : ""}`}>
              {t("prov.output_up_to", { n: tokens(model.maxOutput) })}
              {outputIsGuess && <> ({t("prov.default_short")})</>}
            </span>
          )}
        </div>

        {!subscription && (
        <div className="prov-cell-pricing">
          {priceStatus.kind === "free" ? (
            <span className="prov-price-free">{t("prov.price_free")}</span>
          ) : priceStatus.kind === "variable" ? (
            <span className="prov-price-variable">{t("prov.price_variable")}</span>
          ) : priceStatus.kind === "unknown" ? (
            <span className="prov-price-unknown">
              — <span className="badge-warn">{t("prov.price_specify")}</span>
            </span>
          ) : (
            <span
              className={`prov-price-known${inferredPriceCatalog ? " prov-price-inferred" : ""}`}
              title={
                inferredPriceCatalog
                  ? t("prov.price_inferred_tooltip", { catalog: inferredPriceCatalog })
                  : undefined
              }
            >
              {inferredPriceCatalog && "~"}
              {priceStatus.input === undefined ? "—" : "$" + formatPrice(priceStatus.input)} /{" "}
              {priceStatus.output === undefined ? "—" : "$" + formatPrice(priceStatus.output)}
              {(priceStatus.input === undefined || priceStatus.output === undefined) && (
                <span className="badge-warn">{t("prov.price_specify")}</span>
              )}
              {isEditedPrice && (
                <span className="dot-edited" title={t("prov.edited")}>
                  •
                </span>
              )}
            </span>
          )}
        </div>
        )}

        <div className="prov-cell-caps">
          {capabilities.map((cap) => (
            <span key={cap} className={cap === "decision" ? "chip-cap chip-cap-decision" : "chip-cap"}>
              {cap === "decision" && <DecisionMark size={11} />}
              {cap === "tools"
                ? t("prov.cap_tools")
                : cap === "vision"
                  ? t("prov.cap_vision")
                  : cap === "reasoning"
                    ? t("prov.cap_reasoning")
                    : cap === "decision"
                      ? t("prov.cap_decision")
                      : t("prov.cap_structured")}
            </span>
          ))}
        </div>

        <button
          type="button"
          className="prov-edit-btn"
          onClick={onToggleExpand}
          aria-expanded={isExpanded}
          aria-label={`${t(isExpanded ? "prov.done" : "prov.edit_row")}: ${model.displayName}`}
          title={isExpanded ? t("prov.done") : t("prov.edit_row")}
        >
          <PencilSimple size={13} aria-hidden="true" />
        </button>
      </div>

      {isExpanded && (
        <div className="prov-row-expanded">
          <div className="prov-expanded-grid">
            <span className="prov-expanded-label">{t("prov.table_context")}</span>
            <div className="prov-input-with-tag">
              <NumberField
                label={t("prov.table_context")}
                value={model.contextMax}
                format={formatTokens}
                parse={parseTokensField}
                onCommit={(value) => onUpdate(editContext(model, value))}
              />
              <span className="prov-unit">{t("prov.tokens_unit")}</span>
            </div>
            <FieldState
              edited={isEditedContext}
              canReset={!model.byHand}
              source={getEffectiveFieldSource(model, "context")}
              fetchedSource={model.fieldSources?.context}
              stated={
                model.fetched?.contextMax !== undefined
                  ? formatTokens(model.fetched.contextMax)
                  : undefined
              }
              onReset={() => onUpdate(resetField(model, "contextMax"))}
            />

            {supportsChat && (
              <>
                <span className="prov-expanded-label">{t("prov.field_max_output")}</span>
                <div className="prov-input-with-tag">
                  <NumberField
                    label={t("prov.field_max_output")}
                    value={model.maxOutput}
                    format={formatTokens}
                    parse={parseTokensField}
                    onCommit={(value) => onUpdate(editMaxOutput(model, value))}
                  />
                  <span className="prov-unit">{t("prov.tokens_unit")}</span>
                </div>
                <FieldState
                  edited={isEditedOutput}
                  canReset={!model.byHand}
                  source={getEffectiveFieldSource(model, "maxOutput")}
                  fetchedSource={model.fieldSources?.maxOutput}
                  stated={
                    model.fetched?.maxOutput !== undefined
                      ? formatTokens(model.fetched.maxOutput)
                      : undefined
                  }
                  onReset={() => onUpdate(resetField(model, "maxOutput"))}
                />
              </>
            )}

            <span className="prov-expanded-label">{t("prov.field_input")}</span>
            <div className="prov-input-with-tag">
              <span className="prov-symbol">$</span>
              <NumberField
                label={t("prov.field_input")}
                value={model.pricing.input}
                format={formatPrice}
                parse={parsePriceInput}
                onCommit={(value) => onUpdate(editPrice(model, "input", value))}
              />
              <span className="prov-unit">{t("prov.per_1m")}</span>
            </div>
            <FieldState
              edited={isEdited(model, "inputPrice")}
              canReset={!model.byHand}
              source={getEffectiveFieldSource(model, "inputPrice")}
              fetchedSource={model.fieldSources?.inputPrice}
              stated={
                (model.fetched?.inputPrice ?? model.fetched?.pricing?.input) !== undefined
                  ? "$" + formatPrice((model.fetched?.inputPrice ?? model.fetched?.pricing?.input)!)
                  : undefined
              }
              onReset={() => onUpdate(resetField(model, "inputPrice"))}
            />

            <span className="prov-expanded-label">{t("prov.field_output")}</span>
            <div className="prov-input-with-tag">
              <span className="prov-symbol">$</span>
              <NumberField
                label={t("prov.field_output")}
                value={model.pricing.output}
                format={formatPrice}
                parse={parsePriceInput}
                onCommit={(value) => onUpdate(editPrice(model, "output", value))}
              />
              <span className="prov-unit">{t("prov.per_1m")}</span>
            </div>
            <FieldState
              edited={isEdited(model, "outputPrice")}
              canReset={!model.byHand}
              source={getEffectiveFieldSource(model, "outputPrice")}
              fetchedSource={model.fieldSources?.outputPrice}
              stated={
                (model.fetched?.outputPrice ?? model.fetched?.pricing?.output) !== undefined
                  ? "$" + formatPrice((model.fetched?.outputPrice ?? model.fetched?.pricing?.output)!)
                  : undefined
              }
              onReset={() => onUpdate(resetField(model, "outputPrice"))}
            />

            {(["cacheRead", "cacheWrite"] as const).map(
              (field) =>
                model[field] !== undefined && (
                  <CacheField key={field} model={model} field={field} onUpdate={onUpdate} />
                ),
            )}

            {supportsChat && (
              <>
                <span className="prov-expanded-label prov-expanded-label-top">{t("prov.effort_title")}</span>
                <div className="prov-reasoning-fields">
                  <ReasoningEditor model={model} onUpdate={onUpdate} />
                  <FieldState
                    edited={isEditedEffort}
                    canReset={!model.byHand}
                    source={getEffectiveFieldSource(model, "reasoning")}
                    fetchedSource={model.fieldSources?.reasoning}
                    stated={
                      model.fetched?.supportsEffort !== undefined
                        ? model.fetched.supportsEffort
                          ? t("prov.cap_reasoning")
                          : "—"
                        : undefined
                    }
                    onReset={() => onUpdate(resetField(resetField(model, "supportsEffort"), "reasoning"))}
                  />
                </div>

                <span className="prov-expanded-label">{t("prov.field_decision")}</span>
                <div className="prov-decision-fields">
                  <label className="prov-check-label">
                    <input
                      type="checkbox"
                      checked={Boolean(model.decision)}
                      onChange={(e) => onUpdate(editDecision(model, e.target.checked))}
                    />
                    <span>{t("prov.model_decision_toggle")}</span>
                  </label>
                  <FieldState
                    edited={isEditedDecision}
                    canReset={!model.byHand}
                    stated={
                      model.fetched?.decision !== undefined
                        ? model.fetched.decision
                          ? t("prov.cap_decision")
                          : "—"
                        : undefined
                    }
                    onReset={() => onUpdate(resetField(model, "decision"))}
                  />
                </div>
              </>
            )}
          </div>

          {isOpenRouterProvider && supportsChat && (
            <OpenRouterEndpointsSection
              model={model}
              globalRouting={openrouterRouting}
              onUpdate={onUpdate}
            />
          )}

          <div className="prov-expanded-foot">
            <div className="set-inline-confirm">
              {hasAnyOverride && model.fetched !== undefined && (
                <button type="button" className="btn btn-small" onClick={onReset}>
                  {t("prov.reset_to_provider")}
                </button>
              )}
              {onDelete && (
                <InlineConfirm
                  triggerLabel={t("prov.delete")}
                  confirmLabel={t("prov.delete_confirm")}
                  cancelLabel={t("prov.form_cancel")}
                  onConfirm={onDelete}
                />
              )}
            </div>
            <button type="button" className="btn btn-small btn-accent" onClick={onToggleExpand}>
              {t("prov.done")}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function CacheField({
  model,
  field,
  onUpdate,
}: {
  model: ProviderModelItem;
  field: "cacheRead" | "cacheWrite";
  onUpdate: (model: ProviderModelItem) => void;
}) {
  const value = model[field];
  if (value === undefined) return null;
  const stated = model.fetched?.[field];
  return (
    <>
      <span className="prov-expanded-label">
        {t(field === "cacheRead" ? "prov.field_cache_read" : "prov.field_cache_write")}
      </span>
      <div className="prov-input-with-tag">
        <span className="prov-symbol">$</span>
        <NumberField
          label={t(field === "cacheRead" ? "prov.field_cache_read" : "prov.field_cache_write")}
          value={value}
          format={formatPrice}
          parse={parsePriceInput}
          onCommit={(price) => onUpdate(editCache(model, field, price))}
        />
        <span className="prov-unit">{t("prov.per_1m")}</span>
      </div>
      <FieldState
        edited={isEdited(model, field)}
        canReset={!model.byHand}
        source={getEffectiveFieldSource(model, field)}
        fetchedSource={model.fieldSources?.[field]}
        stated={stated === undefined ? undefined : `$${formatPrice(stated)}`}
        onReset={() => onUpdate(resetField(model, field))}
      />
    </>
  );
}

function parseTokensField(text: string): number | null {
  const parsed = parseTokensInput(text);
  return parsed !== null && validContextSize(parsed) ? parsed : null;
}

function NumberField({
  label,
  value,
  format,
  parse,
  onCommit,
}: {
  label: string;
  value: number;
  format: (value: number) => string;
  parse: (text: string) => number | null;
  onCommit: (value: number) => void;
}) {
  const [text, setText] = useState(() => format(value));
  const focused = useRef(false);

  useEffect(() => {
    if (!focused.current) setText(format(value));
  }, [value, format]);

  return (
    <input
      className="prov-input prov-input-mono prov-input-dense"
      aria-label={label}
      spellCheck={false}
      value={text}
      onFocus={() => {
        focused.current = true;
      }}
      onBlur={() => {
        focused.current = false;
        setText(format(value));
      }}
      onChange={(event) => {
        setText(event.target.value);
        const parsed = parse(event.target.value);
        if (parsed !== null) onCommit(parsed);
      }}
    />
  );
}

function FieldState({
  edited,
  canReset,
  source,
  fetchedSource,
  stated,
  onReset,
}: {
  edited: boolean;
  canReset: boolean;
  source?: FieldSource;
  fetchedSource?: FieldSource;
  stated?: string;
  onReset: () => void;
}) {
  const displaySource = edited ? fetchedSource : source;
  const isInferred = !edited && displaySource?.kind === "catalog_inferred";
  const sourceLabel = (() => {
    if (stated === undefined) return null;
    if (displaySource?.kind === "catalog_inferred") {
      return edited
        ? t("prov.from_catalog", { catalog: displaySource.catalog, value: stated })
        : t("prov.from_catalog_inferred", { catalog: displaySource.catalog, value: stated });
    }
    if (displaySource?.kind === "catalog_exact") {
      return t("prov.from_catalog", { catalog: displaySource.catalog, value: stated });
    }
    return t("prov.from_api", { value: stated });
  })();

  return (
    <div className={`prov-api-hint${isInferred ? " prov-api-hint-inferred" : ""}`}>
      {sourceLabel !== null && <span>{sourceLabel}</span>}
      {edited && (
        <>
          <span className="badge-edited">{t("prov.edited")}</span>
          {(stated !== undefined || canReset) && (
            <button
              type="button"
              className="prov-reset-field"
              title={t("prov.reset_field")}
              aria-label={t("prov.reset_field")}
              onClick={onReset}
            >
              <ArrowClockwise size={11} aria-hidden="true" />
            </button>
          )}
        </>
      )}
    </div>
  );
}
