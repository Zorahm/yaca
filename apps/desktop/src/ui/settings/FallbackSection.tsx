/**
 * Automatic model fallback in Settings → Models: enables switching to the next
 * available backup model in priority order when the active model fails.
 */

import { ArrowDown, ArrowUp, X } from "@phosphor-icons/react";

import type { FallbackConfig, ModelInfo, ModelRef } from "../../core/client";
import { t } from "../../i18n";
import { ModelSelector } from "../ModelSelector";
import { modelKey, modelLabel } from "../modelSearch";
import {
  addFallbackModel,
  addableFallbackModels,
  eligibleFallbackModels,
  fallbackRefKey,
  moveFallbackModel,
  removeFallbackModel,
} from "./fallbackList";
import { SettingsSection } from "./Primitives";
import { Row, Switch } from "./Row";

export function FallbackSection({
  config,
  models,
  onChange,
}: {
  config: FallbackConfig;
  models: ModelInfo[];
  onChange: (next: FallbackConfig) => void;
}) {
  const eligible = eligibleFallbackModels(models);
  const byKey = new Map(eligible.map((m) => [modelKey(m), m]));
  const addable = addableFallbackModels(models, config.models);

  const updateModels = (next: ModelRef[]) => onChange({ ...config, models: next });

  return (
    <SettingsSection title={t("fallback.title")} hint={t("fallback.lede")}>
      <div className="set-rows">
        <Row name={t("fallback.enable")} hint={t("fallback.enable_hint")}>
          <Switch
            on={config.enabled}
            label={t("fallback.enable")}
            onChange={(enabled) => onChange({ ...config, enabled })}
          />
        </Row>

        {config.models.map((entry, index) => {
          const key = fallbackRefKey(entry);
          const found = byKey.get(key);
          const label = found
            ? `${modelLabel(found)} · ${found.providerId}`
            : t("models.unavailable", { id: `${entry.model} · ${entry.provider}` });
          return (
            <div className="set-row fallback-item" key={key}>
              <span className="fallback-rank" aria-hidden="true">
                {index + 1}
              </span>
              <div className="set-row-text">
                <span className={found ? "set-row-name fallback-name" : "set-row-name fallback-name fallback-missing"}>
                  {label}
                </span>
              </div>
              <div className="set-row-control fallback-actions">
                <button
                  type="button"
                  className="btn btn-row fallback-icon-btn"
                  disabled={index === 0}
                  aria-label={t("fallback.move_up")}
                  title={t("fallback.move_up")}
                  onClick={() => updateModels(moveFallbackModel(config.models, index, -1))}
                >
                  <ArrowUp size={13} />
                </button>
                <button
                  type="button"
                  className="btn btn-row fallback-icon-btn"
                  disabled={index === config.models.length - 1}
                  aria-label={t("fallback.move_down")}
                  title={t("fallback.move_down")}
                  onClick={() => updateModels(moveFallbackModel(config.models, index, 1))}
                >
                  <ArrowDown size={13} />
                </button>
                <button
                  type="button"
                  className="btn btn-row btn-danger fallback-icon-btn"
                  aria-label={t("fallback.remove")}
                  title={t("fallback.remove")}
                  onClick={() => updateModels(removeFallbackModel(config.models, index))}
                >
                  <X size={13} />
                </button>
              </div>
            </div>
          );
        })}

        <Row
          name={t("fallback.add")}
          hint={
            eligible.length === 0
              ? t("fallback.no_models")
              : config.models.length === 0
                ? t("fallback.empty")
                : addable.length === 0
                  ? t("fallback.none_available")
                  : undefined
          }
        >
          {addable.length > 0 ? (
            <ModelSelector
              mono
              label={t("fallback.add")}
              variant="select"
              models={addable}
              value={null}
              placeholder={t("fallback.add_pick")}
              onChange={(chosen) => {
                if (!chosen) return;
                updateModels(
                  addFallbackModel(config.models, {
                    provider: chosen.providerId,
                    model: chosen.id,
                  }),
                );
              }}
            />
          ) : (
            <span className="set-row-hint">—</span>
          )}
        </Row>
      </div>
    </SettingsSection>
  );
}
