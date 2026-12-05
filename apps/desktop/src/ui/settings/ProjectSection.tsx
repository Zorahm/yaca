/** Project folders, snapshot exclusions, and spending/token limits. */

import { LockSimple, Plus, X } from "@phosphor-icons/react";
import { useEffect, useId, useState } from "react";

import { shadowExcludedDirs, type BudgetSettings, type ProjectEntry, type Settings } from "../../core/client";
import { t } from "../../i18n";
import { ProjectFolders } from "../projects/ProjectEditor";
import { SettingsHeader, SettingsSection } from "./Primitives";
import { Row } from "./Row";

type BudgetKey = "maxTurnUsd" | "maxSessionUsd" | "maxTurnTokens" | "maxSessionTokens";

function cleanBudget(next: BudgetSettings): BudgetSettings | undefined {
  const empty =
    next.maxTurnUsd === null &&
    next.maxSessionUsd === null &&
    next.maxTurnTokens === null &&
    next.maxSessionTokens === null;
  return empty ? undefined : next;
}

export function ProjectSection({
  project,
  entry,
  onEdit,
  settings,
  onPatch,
}: {
  project: string;
  entry: ProjectEntry | null;
  onEdit: () => void;
  settings: Settings;
  onPatch: (change: (settings: Settings) => Settings) => void;
}) {
  const [fixed, setFixed] = useState<string[]>([]);
  const [adding, setAdding] = useState("");
  const [excludeError, setExcludeError] = useState<string | null>(null);
  const [budgetError, setBudgetError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void shadowExcludedDirs().then(
      (list) => live && setFixed(list),
      () => live && setFixed([]),
    );
    return () => {
      live = false;
    };
  }, []);

  const exclude = settings.shadow.exclude;

  const addExclude = () => {
    const name = adding.trim().replace(/^[/\\]+|[/\\]+$/g, "");
    if (name === "") return;
    if (fixed.includes(name) || exclude.includes(name)) {
      setExcludeError(t("proj.exclude_dup", { name }));
      return;
    }
    setExcludeError(null);
    onPatch((now) => ({
      ...now,
      shadow: { ...now.shadow, exclude: [...now.shadow.exclude, name] },
    }));
    setAdding("");
  };

  const commitBudget = (field: BudgetKey, integer: boolean, rawText: string): boolean => {
    const raw = rawText.trim();
    const val = raw === "" ? null : integer ? Math.floor(Number(raw)) : Number(raw);
    if (val !== null && (!Number.isFinite(val) || val < 0)) return false;

    const current: BudgetSettings = {
      maxTurnUsd: settings.budget?.maxTurnUsd ?? null,
      maxSessionUsd: settings.budget?.maxSessionUsd ?? null,
      maxTurnTokens: settings.budget?.maxTurnTokens ?? null,
      maxSessionTokens: settings.budget?.maxSessionTokens ?? null,
      [field]: val,
    };

    if (
      (current.maxTurnUsd !== null &&
        current.maxSessionUsd !== null &&
        current.maxTurnUsd > current.maxSessionUsd) ||
      (current.maxTurnTokens !== null &&
        current.maxSessionTokens !== null &&
        current.maxTurnTokens > current.maxSessionTokens)
    ) {
      setBudgetError(t("proj.budget_error_order"));
      return false;
    }

    setBudgetError(null);
    onPatch((now) => {
      const next: BudgetSettings = {
        maxTurnUsd: now.budget?.maxTurnUsd ?? null,
        maxSessionUsd: now.budget?.maxSessionUsd ?? null,
        maxTurnTokens: now.budget?.maxTurnTokens ?? null,
        maxSessionTokens: now.budget?.maxSessionTokens ?? null,
        [field]: val,
      };
      return { ...now, budget: cleanBudget(next) };
    });
    return true;
  };

  return (
    <>
      <SettingsHeader
        title={t("settings.configuration")}
        lede={entry?.name}
        actions={
          <button
            type="button"
            className="btn btn-small"
            disabled={entry === null}
            onClick={onEdit}
          >
            {t("project.edit")}
          </button>
        }
      />

      <SettingsSection title={t("project.folders")}>
        <div className="set-rows set-folders-pad">
          <ProjectFolders folders={entry?.folders ?? [project]} />
        </div>
        <p className="project-hint">{t("project.primary_hint")}</p>
        {entry && entry.folders.length > 1 && (
          <p className="project-hint">{t("project.rollback_hint")}</p>
        )}
      </SettingsSection>

      <SettingsSection title={t("proj.exclude")} hint={t("proj.exclude_hint")}>
        {excludeError !== null && (
          <div className="set-error" role="alert">
            {excludeError}
          </div>
        )}
        <div className="set-rows">
          <div className="set-exclude-body">
            <div className="set-chips">
              {fixed.map((name) => (
                <span key={name} className="set-chip set-chip-fixed" title={t("proj.exclude_fixed")}>
                  <LockSimple size={11} aria-hidden="true" />
                  {name}
                </span>
              ))}
              {exclude.map((name) => (
                <span key={name} className="set-chip">
                  <span>{name}</span>
                  <button
                    type="button"
                    className="btn btn-row"
                    aria-label={t("proj.exclude_remove", { name })}
                    onClick={() => {
                      setExcludeError(null);
                      onPatch((now) => ({
                        ...now,
                        shadow: {
                          ...now.shadow,
                          exclude: now.shadow.exclude.filter((other) => other !== name),
                        },
                      }));
                    }}
                  >
                    <X size={11} aria-hidden="true" />
                  </button>
                </span>
              ))}
            </div>
          </div>

          <form
            className="set-exclude-form"
            onSubmit={(e) => {
              e.preventDefault();
              addExclude();
            }}
          >
            <input
              className="prov-input prov-input-mono"
              value={adding}
              spellCheck={false}
              aria-label={t("proj.exclude")}
              placeholder={t("proj.exclude_placeholder")}
              onChange={(e) => {
                setAdding(e.target.value);
                if (excludeError !== null) setExcludeError(null);
              }}
            />
            <button type="submit" className="btn btn-small" disabled={adding.trim() === ""}>
              <Plus size={13} aria-hidden="true" />
              {t("proj.exclude_add")}
            </button>
          </form>
        </div>
      </SettingsSection>

      <SettingsSection title={t("proj.budget")} hint={t("proj.budget_hint")}>
        {budgetError !== null && (
          <div className="set-error" role="alert">
            {budgetError}
          </div>
        )}
        <div className="set-rows">
          <BudgetField
            label={t("proj.budget_turn_usd")}
            value={settings.budget?.maxTurnUsd ?? null}
            step="0.1"
            prefix="$"
            onCommit={(raw) => commitBudget("maxTurnUsd", false, raw)}
          />
          <BudgetField
            label={t("proj.budget_session_usd")}
            value={settings.budget?.maxSessionUsd ?? null}
            step="0.5"
            prefix="$"
            onCommit={(raw) => commitBudget("maxSessionUsd", false, raw)}
          />
          <BudgetField
            label={t("proj.budget_turn_tokens")}
            value={settings.budget?.maxTurnTokens ?? null}
            step="10000"
            suffix={t("prov.tokens_unit")}
            onCommit={(raw) => commitBudget("maxTurnTokens", true, raw)}
          />
          <BudgetField
            label={t("proj.budget_session_tokens")}
            value={settings.budget?.maxSessionTokens ?? null}
            step="50000"
            suffix={t("prov.tokens_unit")}
            onCommit={(raw) => commitBudget("maxSessionTokens", true, raw)}
          />
        </div>
      </SettingsSection>
    </>
  );
}

function BudgetField({
  label,
  value,
  step,
  prefix,
  suffix,
  onCommit,
}: {
  label: string;
  value: number | null;
  step: string;
  prefix?: string;
  suffix?: string;
  onCommit: (raw: string) => boolean;
}) {
  const [draft, setDraft] = useState(value === null ? "" : String(value));
  const inputId = useId();

  useEffect(() => {
    setDraft(value === null ? "" : String(value));
  }, [value]);

  const commit = () => {
    const ok = onCommit(draft);
    if (!ok) setDraft(value === null ? "" : String(value));
  };

  return (
    <Row name={<label htmlFor={inputId}>{label}</label>}>
      <div className="prov-input-with-tag set-budget-control">
        {prefix && <span className="prov-symbol" aria-hidden="true">{prefix}</span>}
        <input
          id={inputId}
          className="prov-input prov-input-mono prov-input-dense"
          type="number"
          min="0"
          step={step}
          placeholder={t("proj.budget_unlimited")}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.currentTarget.blur();
            } else if (e.key === "Escape") {
              setDraft(value === null ? "" : String(value));
            }
          }}
        />
        {suffix && <span className="prov-unit" aria-hidden="true">{suffix}</span>}
      </div>
    </Row>
  );
}
