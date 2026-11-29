/** Project folders and snapshot exclusions; built-in exclusions stay locked. */

import { LockSimple, Plus, X } from "@phosphor-icons/react";
import { useEffect, useState } from "react";

import {
  shadowExcludedDirs,
  type Settings,
} from "../../core/client";
import { t } from "../../i18n";
import { ProjectFolders } from "../projects/ProjectEditor";

export function ProjectSection({
  project,
  entry,
  onEdit,
  settings,
  onPatch,
}: {
  project: string;
  entry: import("../../core/client").ProjectEntry | null;
  onEdit: () => void;
  settings: Settings;
  onPatch: (change: (settings: Settings) => Settings) => void;
}) {
  const [fixed, setFixed] = useState<string[]>([]);
  const [adding, setAdding] = useState("");

  // The built-in list is asked of the core once: it does not change while the app
  // is alive.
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

  const add = () => {
    const name = adding.trim();
    if (name === "" || fixed.includes(name) || exclude.includes(name)) return setAdding("");
    onPatch((now) => ({
      ...now,
      shadow: { ...now.shadow, exclude: [...now.shadow.exclude, name] },
    }));
    setAdding("");
  };

  return (
    <>
      <div className="set-head">
        <div>
          <h1 className="set-title">{t("settings.configuration")}</h1>
          <p className="set-lede">{entry?.name}</p>
        </div>
        <button type="button" className="btn btn-small" onClick={onEdit}>{t("project.edit")}</button>
      </div>
      <div className="set-subhead"><span className="set-subname">{t("project.folders")}</span></div>
      <ProjectFolders folders={entry?.folders ?? [project]} />
      <p className="project-hint">{t("project.primary_hint")}</p>
      {entry && entry.folders.length > 1 && <p className="project-hint">{t("project.rollback_hint")}</p>}

      <div className="set-subhead set-subhead-sep">
        <div>
          <span className="set-subname">{t("proj.exclude")}</span>
          <span className="set-subhint">{t("proj.exclude_hint")}</span>
        </div>
      </div>

      <div className="chips">
        {fixed.map((name) => (
          <span key={name} className="chip chip-fixed" title={t("proj.exclude_fixed")}>
            <LockSimple size={11} aria-hidden="true" />
            {name}
          </span>
        ))}
        {exclude.map((name) => (
          <span key={name} className="chip">
            {name}
            <button
              type="button"
              className="btn btn-row"
              aria-label={t("proj.exclude_remove", { name })}
              onClick={() =>
                onPatch((now) => ({
                  ...now,
                  shadow: {
                    ...now.shadow,
                    exclude: now.shadow.exclude.filter((other) => other !== name),
                  },
                }))
              }
            >
              <X size={11} />
            </button>
          </span>
        ))}
      </div>

      <div className="rule-add">
        <input
          className="prov-input prov-input-mono"
          value={adding}
          spellCheck={false}
          aria-label={t("proj.exclude")}
          placeholder={t("proj.exclude_placeholder")}
          onChange={(e) => setAdding(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
        />
        <button
          type="button"
          className="btn btn-small"
          disabled={adding.trim() === ""}
          onClick={add}
        >
          <Plus size={13} /> {t("proj.exclude_add")}
        </button>
      </div>

      <div className="set-subhead set-subhead-sep">
        <div>
          <span className="set-subname">{t("proj.budget")}</span>
          <span className="set-subhint">{t("proj.budget_hint")}</span>
        </div>
      </div>

      <div className="set-rows">
        <div className="set-row">
          <div className="set-row-text">
            <div className="set-row-name">{t("proj.budget_turn_usd")}</div>
          </div>
          <input
            className="prov-input prov-input-mono"
            type="number"
            min="0"
            step="0.1"
            placeholder={t("proj.budget_unlimited")}
            value={settings.budget?.maxTurnUsd ?? ""}
            onChange={(e) => {
              const raw = e.target.value.trim();
              const val = raw === "" ? null : Number(raw);
              if (val !== null && (!Number.isFinite(val) || val < 0)) return;
              onPatch((now) => {
                const next = {
                  maxTurnUsd: val,
                  maxSessionUsd: now.budget?.maxSessionUsd ?? null,
                  maxTurnTokens: now.budget?.maxTurnTokens ?? null,
                  maxSessionTokens: now.budget?.maxSessionTokens ?? null,
                };
                const empty =
                  next.maxTurnUsd === null &&
                  next.maxSessionUsd === null &&
                  next.maxTurnTokens === null &&
                  next.maxSessionTokens === null;
                return { ...now, budget: empty ? undefined : next };
              });
            }}
          />
        </div>
        <div className="set-row">
          <div className="set-row-text">
            <div className="set-row-name">{t("proj.budget_session_usd")}</div>
          </div>
          <input
            className="prov-input prov-input-mono"
            type="number"
            min="0"
            step="0.5"
            placeholder={t("proj.budget_unlimited")}
            value={settings.budget?.maxSessionUsd ?? ""}
            onChange={(e) => {
              const raw = e.target.value.trim();
              const val = raw === "" ? null : Number(raw);
              if (val !== null && (!Number.isFinite(val) || val < 0)) return;
              onPatch((now) => {
                const next = {
                  maxTurnUsd: now.budget?.maxTurnUsd ?? null,
                  maxSessionUsd: val,
                  maxTurnTokens: now.budget?.maxTurnTokens ?? null,
                  maxSessionTokens: now.budget?.maxSessionTokens ?? null,
                };
                const empty =
                  next.maxTurnUsd === null &&
                  next.maxSessionUsd === null &&
                  next.maxTurnTokens === null &&
                  next.maxSessionTokens === null;
                return { ...now, budget: empty ? undefined : next };
              });
            }}
          />
        </div>
        <div className="set-row">
          <div className="set-row-text">
            <div className="set-row-name">{t("proj.budget_turn_tokens")}</div>
          </div>
          <input
            className="prov-input prov-input-mono"
            type="number"
            min="0"
            step="10000"
            placeholder={t("proj.budget_unlimited")}
            value={settings.budget?.maxTurnTokens ?? ""}
            onChange={(e) => {
              const raw = e.target.value.trim();
              const val = raw === "" ? null : Math.floor(Number(raw));
              if (val !== null && (!Number.isFinite(val) || val < 0)) return;
              onPatch((now) => {
                const next = {
                  maxTurnUsd: now.budget?.maxTurnUsd ?? null,
                  maxSessionUsd: now.budget?.maxSessionUsd ?? null,
                  maxTurnTokens: val,
                  maxSessionTokens: now.budget?.maxSessionTokens ?? null,
                };
                const empty =
                  next.maxTurnUsd === null &&
                  next.maxSessionUsd === null &&
                  next.maxTurnTokens === null &&
                  next.maxSessionTokens === null;
                return { ...now, budget: empty ? undefined : next };
              });
            }}
          />
        </div>
        <div className="set-row">
          <div className="set-row-text">
            <div className="set-row-name">{t("proj.budget_session_tokens")}</div>
          </div>
          <input
            className="prov-input prov-input-mono"
            type="number"
            min="0"
            step="50000"
            placeholder={t("proj.budget_unlimited")}
            value={settings.budget?.maxSessionTokens ?? ""}
            onChange={(e) => {
              const raw = e.target.value.trim();
              const val = raw === "" ? null : Math.floor(Number(raw));
              if (val !== null && (!Number.isFinite(val) || val < 0)) return;
              onPatch((now) => {
                const next = {
                  maxTurnUsd: now.budget?.maxTurnUsd ?? null,
                  maxSessionUsd: now.budget?.maxSessionUsd ?? null,
                  maxTurnTokens: now.budget?.maxTurnTokens ?? null,
                  maxSessionTokens: val,
                };
                const empty =
                  next.maxTurnUsd === null &&
                  next.maxSessionUsd === null &&
                  next.maxTurnTokens === null &&
                  next.maxSessionTokens === null;
                return { ...now, budget: empty ? undefined : next };
              });
            }}
          />
        </div>
      </div>

    </>
  );
}
