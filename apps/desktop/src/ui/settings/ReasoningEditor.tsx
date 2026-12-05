import type { ModelInfo } from "../../core/client";
import { EFFORT_KEY, EFFORT_LEVELS, effortLevels } from "../../core/reasoning";
import { t } from "../../i18n";
import { editEffort, editEffortLevels } from "./provider";

export function ReasoningEditor({
  model,
  onUpdate,
}: {
  model: ModelInfo;
  onUpdate: (model: ModelInfo) => void;
}) {
  const levels = effortLevels(model);
  const configuredLevels = effortLevels({ ...model, supportsEffort: true });
  const unknownLevels =
    model.reasoning?.supportedEfforts === undefined &&
    (model.reasoning !== undefined || model.supportsEffort);
  return (
    <div className="prov-reasoning-editor">
      <div className="prov-effort-controls">
        {configuredLevels.length > 0 && (
          <button
            type="button"
            className="set-pill"
            aria-pressed={model.supportsEffort}
            onClick={() => onUpdate(editEffort(model, !model.supportsEffort))}
          >
            {t("prov.effort_enabled")}
          </button>
        )}
        {levels.map((level) => (
          <span key={level} className="chip-cap">
            {t(EFFORT_KEY[level])}
          </span>
        ))}
        {unknownLevels && <span className="prov-api-hint">{t("prov.effort_unknown")}</span>}
      </div>
      <details>
        <summary>{t("prov.effort_customize")}</summary>
        <div className="prov-effort-controls">
          {EFFORT_LEVELS.map((level) => {
            const active = configuredLevels.includes(level);
            return (
              <button
                key={level}
                type="button"
                className="set-pill"
                aria-pressed={active}
                disabled={level === "none" && model.reasoning?.mandatory}
                onClick={() =>
                  onUpdate(
                    editEffortLevels(
                      model,
                      active
                        ? configuredLevels.filter((item) => item !== level)
                        : [...configuredLevels, level],
                    ),
                  )
                }
              >
                {t(EFFORT_KEY[level])}
              </button>
            );
          })}
        </div>
      </details>
    </div>
  );
}
