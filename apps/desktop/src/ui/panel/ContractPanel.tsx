/**
 * Right-hand panel for the active task contract (`goal`, `scope`, `never`,
 * `constraints`, `done_when` verification checks, and `criteria`).
 *
 * Pure projection of `feed.contract` from `AgentEvent::ContractUpdated`, with
 * an inline form that dispatches `Command::SetContract` to the core.
 */

import {
  Check,
  PencilSimple,
  Plus,
  Prohibit,
  ShieldCheck,
  Trash,
  X,
} from "@phosphor-icons/react";
import { useState } from "react";

import type { ContractCheckResult, ContractState, TaskContract } from "../../core/client";
import { t, type Key } from "../../i18n";
import { Panel } from "./Panel";

type Draft = {
  goal: string;
  scope: string;
  never: string;
  constraints: string;
  checks: string;
  criteria: string;
};

function draftFrom(contract: TaskContract | null): Draft {
  if (!contract) {
    return {
      goal: "",
      scope: "",
      never: "",
      constraints: "",
      checks: "",
      criteria: "",
    };
  }
  return {
    goal: contract.goal,
    scope: contract.scope.join("\n"),
    never: contract.never.join("\n"),
    constraints: contract.constraints.join("\n"),
    checks: contract.checks.map((c) => c.command).join("\n"),
    criteria: contract.criteria.join("\n"),
  };
}

function splitLines(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

function statusKey(status: ContractCheckResult["status"]): Key {
  switch (status) {
    case "pending":
      return "contract.status_pending";
    case "running":
      return "contract.status_running";
    case "passed":
      return "contract.status_passed";
    case "failed":
      return "contract.status_failed";
    case "timedOut":
      return "contract.status_timed_out";
    case "broken":
      return "contract.status_broken";
  }
}

export function ContractPanel({
  state,
  onSave,
  onClear,
}: {
  state: ContractState | null;
  onSave: (contract: TaskContract) => void;
  onClear: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState<Draft>(() => draftFrom(state?.contract ?? null));
  const [validationError, setValidationError] = useState<string | null>(null);

  const openEditor = () => {
    setDraft(draftFrom(state?.contract ?? null));
    setValidationError(null);
    setEditing(true);
  };

  const submit = () => {
    const existingByCommand = new Map<string, TaskContract["checks"]>();
    for (const prev of state?.contract.checks ?? []) {
      const queue = existingByCommand.get(prev.command) ?? [];
      queue.push(prev);
      existingByCommand.set(prev.command, queue);
    }
    const next: TaskContract = {
      goal: draft.goal.trim(),
      scope: splitLines(draft.scope),
      never: splitLines(draft.never),
      constraints: splitLines(draft.constraints),
      checks: splitLines(draft.checks).map((command) => {
        const preserved = existingByCommand.get(command)?.shift();
        return {
          command,
          cwd: preserved?.cwd ?? null,
          timeoutSecs: preserved?.timeoutSecs ?? null,
        };
      }),
      criteria: splitLines(draft.criteria),
    };
    const empty =
      next.goal.length === 0 &&
      next.scope.length === 0 &&
      next.never.length === 0 &&
      next.constraints.length === 0 &&
      next.checks.length === 0 &&
      next.criteria.length === 0;
    if (empty) {
      setValidationError(t("contract.validation_empty"));
      return;
    }
    setValidationError(null);
    setEditing(false);
    onSave(next);
  };

  return (
    <Panel>
      <div className="panel-body contract-panel">
        {editing ? (
          <form
            className="contract-form"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <label className="contract-field">
              <span className="contract-label">{t("contract.goal")}</span>
              <input
                type="text"
                className="contract-input"
                value={draft.goal}
                placeholder={t("contract.goal_placeholder")}
                onChange={(e) => setDraft({ ...draft, goal: e.target.value })}
              />
            </label>

            <label className="contract-field">
              <span className="contract-label">{t("contract.scope")}</span>
              <textarea
                rows={3}
                className="contract-textarea contract-mono"
                value={draft.scope}
                placeholder={t("contract.scope_placeholder")}
                onChange={(e) => setDraft({ ...draft, scope: e.target.value })}
              />
            </label>

            <label className="contract-field">
              <span className="contract-label">{t("contract.never")}</span>
              <textarea
                rows={3}
                className="contract-textarea contract-mono"
                value={draft.never}
                placeholder={t("contract.never_placeholder")}
                onChange={(e) => setDraft({ ...draft, never: e.target.value })}
              />
            </label>

            <label className="contract-field">
              <span className="contract-label">{t("contract.constraints")}</span>
              <textarea
                rows={2}
                className="contract-textarea"
                value={draft.constraints}
                placeholder={t("contract.constraints_placeholder")}
                onChange={(e) => setDraft({ ...draft, constraints: e.target.value })}
              />
            </label>

            <label className="contract-field">
              <span className="contract-label">{t("contract.checks")}</span>
              <textarea
                rows={3}
                className="contract-textarea contract-mono"
                value={draft.checks}
                placeholder={t("contract.checks_placeholder")}
                onChange={(e) => setDraft({ ...draft, checks: e.target.value })}
              />
            </label>

            <label className="contract-field">
              <span className="contract-label">{t("contract.criteria")}</span>
              <textarea
                rows={2}
                className="contract-textarea"
                value={draft.criteria}
                placeholder={t("contract.criteria_placeholder")}
                onChange={(e) => setDraft({ ...draft, criteria: e.target.value })}
              />
            </label>

            {validationError && <p className="contract-error">{validationError}</p>}

            <div className="contract-actions">
              <button
                type="button"
                className="btn btn-small"
                onClick={() => setEditing(false)}
              >
                {t("contract.cancel")}
              </button>
              <button type="submit" className="btn btn-small btn-accent">
                <Check size={13} />
                {t("contract.save")}
              </button>
            </div>
          </form>
        ) : state === null ? (
          <div className="contract-empty">
            <ShieldCheck size={24} className="contract-empty-icon" aria-hidden="true" />
            <div className="contract-empty-title">{t("contract.empty_title")}</div>
            <p className="contract-empty-hint">{t("contract.empty_hint")}</p>
            <button
              type="button"
              className="btn btn-small btn-accent"
              onClick={openEditor}
            >
              <Plus size={14} />
              {t("contract.create")}
            </button>
          </div>
        ) : (
          <div className="contract-view">
            <div className="contract-toolbar">
              <button
                type="button"
                className="btn btn-small"
                onClick={openEditor}
              >
                <PencilSimple size={13} />
                {t("contract.edit")}
              </button>
              <button
                type="button"
                className="btn btn-small"
                onClick={onClear}
              >
                <Trash size={13} />
                {t("contract.clear")}
              </button>
            </div>

            {state.contract.goal && (
              <section className="contract-section">
                <div className="contract-label">{t("contract.goal")}</div>
                <p className="contract-goal">{state.contract.goal}</p>
              </section>
            )}

            <section className="contract-section">
              <div className="contract-label">{t("contract.scope")}</div>
              {state.contract.scope.length > 0 ? (
                <div className="contract-chips">
                  {state.contract.scope.map((pat) => (
                    <code key={pat} className="contract-chip contract-chip-scope">
                      {pat}
                    </code>
                  ))}
                </div>
              ) : (
                <p className="contract-muted">{t("contract.scope_any")}</p>
              )}
            </section>

            {state.contract.never.length > 0 && (
              <section className="contract-section">
                <div className="contract-label">{t("contract.never")}</div>
                <div className="contract-chips">
                  {state.contract.never.map((pat) => (
                    <code key={pat} className="contract-chip contract-chip-never">
                      <Prohibit size={11} aria-hidden="true" />
                      {pat}
                    </code>
                  ))}
                </div>
              </section>
            )}

            {state.contract.constraints.length > 0 && (
              <section className="contract-section">
                <div className="contract-label">{t("contract.constraints")}</div>
                <ul className="contract-list">
                  {state.contract.constraints.map((rule) => (
                    <li key={rule}>{rule}</li>
                  ))}
                </ul>
              </section>
            )}

            {state.contract.checks.length > 0 && (
              <section className="contract-section">
                <div className="contract-label">{t("contract.checks")}</div>
                <div className="contract-checks">
                  {state.contract.checks.map((check, index) => {
                    const result = state.results[index];
                    const status = result?.status ?? "pending";
                    return (
                      <div key={`${index}:${check.command}`} className="contract-check">
                        <div className="contract-check-row">
                          <span
                            className={`contract-check-mark contract-status-${status}`}
                            aria-hidden="true"
                          >
                            {status === "running" ? (
                              <span className="spinner" />
                            ) : status === "passed" ? (
                              <Check size={13} weight="bold" />
                            ) : status === "failed" ||
                              status === "timedOut" ||
                              status === "broken" ? (
                              <X size={13} weight="bold" />
                            ) : (
                              "○"
                            )}
                          </span>
                          <code className="contract-check-cmd">{check.command}</code>
                          <span className={`contract-check-status contract-status-${status}`}>
                            {t(statusKey(status))}
                          </span>
                        </div>
                        {result?.output && (
                          <pre className="contract-check-output">{result.output}</pre>
                        )}
                      </div>
                    );
                  })}
                </div>
              </section>
            )}

            {state.contract.criteria.length > 0 && (
              <section className="contract-section">
                <div className="contract-label">{t("contract.criteria")}</div>
                <ul className="contract-list">
                  {state.contract.criteria.map((item) => (
                    <li key={item}>{item}</li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        )}
      </div>
    </Panel>
  );
}
