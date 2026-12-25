import { useEffect, useState, type ReactNode } from "react";
import type { ModelDefaults, ModelInfo } from "../../core/client";
import { t } from "../../i18n";
import { ModelSelector } from "../ModelSelector";
import { chatModels, modelKey, modelLabel } from "../modelSearch";
import { SettingsHeader, SettingsSection } from "./Primitives";
import { Row } from "./Row";
import { FallbackSection } from "./FallbackSection";

export function ModelChoices({
  values,
  models,
  inherited = false,
  onPatch,
}: {
  values: ModelDefaults;
  models: ModelInfo[];
  inherited?: boolean;
  onPatch: (change: Partial<ModelDefaults>) => void;
}) {
  const choices = chatModels(models);
  const dedupedChoices = Array.from(new Map(choices.map((m) => [m.id, m])).values());

  return (
    <div className="set-rows">
      <Row name={t("models.default")} hint={t("models.default_hint")}>
        <ModelSelector
          models={choices}
          value={values.model ? { model: values.model, provider: values.provider } : null}
          label={t("models.default")}
          variant="select"
          noneLabel={t(inherited ? "settings.inherit" : "models.first_configured")}
          unavailableLabel={values.model ? t("models.unavailable", { id: values.model }) : undefined}
          onChange={(model) => onPatch({ model: model?.id ?? null, provider: model?.providerId ?? null })}
        />
      </Row>
      {(["compactModel", "subagentModel"] as const).map((field) => {
        const label = t(field === "compactModel" ? "models.compact" : "models.subagent");
        const value = values[field];
        return (
          <Row
            key={field}
            name={label}
            hint={t(field === "compactModel" ? "models.compact_hint" : "models.subagent_hint")}
          >
            <ModelSelector
              models={dedupedChoices}
              value={value ? { model: value } : null}
              label={label}
              variant="select"
              noneLabel={t(inherited ? "settings.inherit" : "models.compact_same")}
              unavailableLabel={value ? t("models.unavailable", { id: value }) : undefined}
              onChange={(next) => onPatch({ [field]: next?.id ?? null })}
            />
          </Row>
        );
      })}
    </div>
  );
}

export function ModelsSection({
  values,
  error,
  onRetry,
  models,
  scopeBar,
  onPatch,
}: {
  values: ModelDefaults | null;
  error: string | null;
  onRetry: () => void;
  models: ModelInfo[];
  scopeBar?: ReactNode;
  onPatch: (change: Partial<ModelDefaults>) => void;
}) {
  const local = chatModels(models).filter(
    (m) =>
      /^(?:[a-z]:[/\\]|[/\\]|~[/\\])/i.test(m.id) ||
      /\.(?:gguf|ggml|safetensors|bin)$/i.test(m.id),
  );

  return (
    <>
      <SettingsHeader title={t("settings.models")} lede={t("settings.models_hint")} />
      {scopeBar}

      {error !== null && (
        <div className="set-error" role="alert">
          <span>{error}</span>
          {values === null && (
            <button type="button" className="btn btn-small" onClick={onRetry}>
              {t("prov.retry")}
            </button>
          )}
        </div>
      )}

      {values === null && error === null && (
        <p className="set-empty" role="status">
          {t("mkt.loading")}
        </p>
      )}

      {values !== null && (
        <>
          <SettingsSection title={t("settings.defaults")}>
            <ModelChoices values={values} models={models} onPatch={onPatch} />
          </SettingsSection>

          <FallbackSection
            config={values.fallback ?? { enabled: false, models: [] }}
            models={models}
            onChange={(fallback) => onPatch({ fallback })}
          />

          <SettingsSection title={t("settings.local_models")} hint={t("settings.local_models_hint")}>
            {local.length === 0 ? (
              <p className="set-empty">{t("settings.local_none")}</p>
            ) : (
              <div className="set-rows">
                {local.map((model) => (
                  <LocalName
                    key={modelKey(model)}
                    model={model}
                    savedName={values.names?.[modelKey(model)] ?? ""}
                    onSave={(name) => {
                      const names = { ...(values.names ?? {}) };
                      if (name) names[modelKey(model)] = name;
                      else delete names[modelKey(model)];
                      onPatch({ names });
                    }}
                  />
                ))}
              </div>
            )}
          </SettingsSection>
        </>
      )}
    </>
  );
}

function LocalName({
  model,
  savedName,
  onSave,
}: {
  model: ModelInfo;
  savedName: string;
  onSave: (name: string) => void;
}) {
  const display = savedName || modelLabel(model);
  const [name, setName] = useState(display);
  const [savedFlag, setSavedFlag] = useState(false);

  useEffect(() => {
    setName(display);
  }, [display]);

  const dirty = name.trim() !== savedName && !(savedName === "" && name.trim() === modelLabel(model));

  return (
    <form
      className="set-local-name"
      onSubmit={(event) => {
        event.preventDefault();
        const trimmed = name.trim();
        onSave(trimmed);
        if (trimmed === "") setName(model.displayName);
        setSavedFlag(true);
      }}
    >
      <code title={model.id}>
        {model.providerId} · {model.id}
      </code>
      <input
        className="prov-input"
        aria-label={t("settings.model_name")}
        value={name}
        onChange={(e) => {
          setName(e.target.value);
          setSavedFlag(false);
        }}
      />
      <div className="set-inline-confirm">
        <button type="submit" className="btn btn-small" disabled={!dirty}>
          {t("project.save")}
        </button>
        {savedFlag && !dirty && <span className="set-row-hint">{t("routing.saved")}</span>}
      </div>
    </form>
  );
}
