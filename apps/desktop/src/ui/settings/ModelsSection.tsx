import { useEffect, useState } from "react";
import type { ModelDefaults, ModelInfo } from "../../core/client";
import { t } from "../../i18n";
import { chatModels, modelKey, modelLabel } from "../modelSearch";
import { SettingsHeader, SettingsSection } from "./Primitives";
import { Row, Select } from "./Row";
import { RoutingSection } from "./RoutingSection";

const NONE = "<none>";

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
  const selected = choices.find(
    (m) => m.id === values.model && (!values.provider || m.providerId === values.provider),
  );
  const mainValue = selected
    ? modelKey(selected)
    : values.model
      ? `${values.provider ?? ""}\n${values.model}`
      : NONE;
  const mainOptions = choices.map((m) => ({
    value: modelKey(m),
    label: `${modelLabel(m)} · ${m.providerId}`,
  }));
  if (mainValue !== NONE && !mainOptions.some((o) => o.value === mainValue)) {
    mainOptions.unshift({
      value: mainValue,
      label: t("models.unavailable", { id: values.model! }),
    });
  }

  return (
    <div className="set-rows">
      <Row name={t("models.default")} hint={t("models.default_hint")}>
        <Select
          label={t("models.default")}
          value={mainValue}
          options={[
            { value: NONE, label: t(inherited ? "settings.inherit" : "models.first_configured") },
            ...mainOptions,
          ]}
          onChange={(value) => {
            const model = choices.find((m) => modelKey(m) === value);
            onPatch({ model: model?.id ?? null, provider: model?.providerId ?? null });
          }}
        />
      </Row>
      {(["compactModel", "subagentModel"] as const).map((field) => {
        const label = t(field === "compactModel" ? "models.compact" : "models.subagent");
        const options = Array.from(
          new Map(
            choices.map((m) => [m.id, { value: m.id, label: `${modelLabel(m)} · ${m.providerId}` }]),
          ).values(),
        );
        const value = values[field];
        if (value && !options.some((o) => o.value === value)) {
          options.unshift({ value, label: t("models.unavailable", { id: value }) });
        }
        return (
          <Row
            key={field}
            name={label}
            hint={t(field === "compactModel" ? "models.compact_hint" : "models.subagent_hint")}
          >
            <Select
              label={label}
              value={value ?? NONE}
              options={[
                { value: NONE, label: t(inherited ? "settings.inherit" : "models.compact_same") },
                ...options,
              ]}
              onChange={(next) => onPatch({ [field]: next === NONE ? null : next })}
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
  onPatch,
  onChanged,
  routingDraft,
  onRoutingDraftChange,
}: {
  values: ModelDefaults | null;
  error: string | null;
  onRetry: () => void;
  models: ModelInfo[];
  onPatch: (change: Partial<ModelDefaults>) => void;
  onChanged: () => void;
  routingDraft: string | null;
  onRoutingDraftChange: (draft: string | null) => void;
}) {
  const local = chatModels(models).filter(
    (m) =>
      /^(?:[a-z]:[/\\]|[/\\]|~[/\\])/i.test(m.id) ||
      /\.(?:gguf|ggml|safetensors|bin)$/i.test(m.id),
  );

  return (
    <>
      <SettingsHeader title={t("settings.models")} lede={t("settings.models_hint")} />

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

          <RoutingSection
            models={models}
            onChanged={onChanged}
            draft={routingDraft}
            onDraftChange={onRoutingDraftChange}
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
