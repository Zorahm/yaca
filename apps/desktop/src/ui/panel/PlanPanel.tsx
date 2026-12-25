/**
 * Proposed plan viewer & editor in the right-hand panel.
 *
 * Uses the same panel frame and toolbar layout as `ArtifactPanel`, giving the
 * plan full vertical height, optional full-width expansion, Markdown preview,
 * a full-height editor, revision feedback, and execution controls.
 */

import {
  ArrowsInSimple,
  ArrowsOutSimple,
  Check,
  Copy,
  Eye,
  PencilSimple,
  Play,
  X,
} from "@phosphor-icons/react";
import { useState } from "react";

import type { TaskContract } from "../../core/client";
import { t } from "../../i18n";
import { MarkdownDoc } from "../MarkdownDoc";
import { useCopy } from "../useCopy";
import { Panel } from "./Panel";

export function PlanPanel({
  plan,
  contract = null,
  draft,
  busy,
  onChangeDraft,
  onExecute,
  onRevise,
}: {
  plan: string;
  contract?: TaskContract | null;
  draft: string;
  busy: boolean;
  onChangeDraft: (next: string) => void;
  onExecute: (editedPlan: string | null, contract: TaskContract | null) => void;
  onRevise: (feedback: string, editedPlan: string | null) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [full, setFull] = useState(false);
  const [commenting, setCommenting] = useState(false);
  const [comment, setComment] = useState("");
  const [applyContract, setApplyContract] = useState(true);
  const { copied, copy } = useCopy();

  const edited = draft.trim() !== plan.trim();
  const copyLabel = t(copied ? "feed.copied" : "feed.copy");
  const fullLabel = t(full ? "file.shrink" : "file.expand");

  const submitExecute = () => {
    if (busy) return;
    setEditing(false);
    setCommenting(false);
    onExecute(edited ? draft : null, applyContract ? contract : null);
  };

  const submitRevise = () => {
    if (busy) return;
    const note = comment.trim();
    if (!note && !edited) return;
    setEditing(false);
    setCommenting(false);
    setComment("");
    onRevise(note, edited ? draft : null);
  };

  return (
    <Panel full={full}>
      <div className="artifact-toolbar">
        <div className="file-view" role="group" aria-label={t("plan.title")}>
          <button
            type="button"
            className="file-view-btn"
            aria-pressed={!editing}
            onClick={() => setEditing(false)}
          >
            <Eye size={14} />
            {t("plan.preview")}
          </button>
          <button
            type="button"
            className="file-view-btn"
            aria-pressed={editing}
            onClick={() => setEditing(true)}
          >
            <PencilSimple size={14} />
            {t("plan.edit")}
          </button>
        </div>

        {edited && (
          <span className="plan-badge">{t("plan.edited")}</span>
        )}

        <div className="artifact-toolbar-actions">
          {edited && (
            <button
              type="button"
              className="btn btn-row"
              onClick={() => onChangeDraft(plan)}
            >
              <X size={13} />
              {t("plan.reset")}
            </button>
          )}
          <button
            type="button"
            className="top-icon"
            aria-label={copyLabel}
            title={copyLabel}
            onClick={() => copy(draft)}
          >
            {copied ? <Check size={15} weight="bold" /> : <Copy size={15} />}
          </button>
          <button
            type="button"
            className="top-icon"
            aria-label={fullLabel}
            title={fullLabel}
            onClick={() => setFull(!full)}
          >
            {full ? <ArrowsInSimple size={15} /> : <ArrowsOutSimple size={15} />}
          </button>
        </div>
      </div>

      <div className="plan-panel-body">
        {editing ? (
          <textarea
            className="plan-panel-editor"
            value={draft}
            aria-label={t("plan.title")}
            onChange={(e) => onChangeDraft(e.target.value)}
          />
        ) : (
          <div className="plan-panel-doc">
            <MarkdownDoc text={draft} />
          </div>
        )}
      </div>

      <div className="plan-panel-foot">
        {contract !== null && (
          <div className="plan-contract-preview">
            <label className="plan-contract-toggle">
              <input
                type="checkbox"
                checked={applyContract}
                onChange={(e) => setApplyContract(e.target.checked)}
              />
              <span>{t("plan.contract_apply")}</span>
            </label>
            {contract.scope.length > 0 && (
              <div className="contract-chips">
                {contract.scope.map((pat) => (
                  <code key={`s:${pat}`} className="contract-chip contract-chip-scope">
                    {pat}
                  </code>
                ))}
              </div>
            )}
            {contract.never.length > 0 && (
              <div className="contract-chips">
                {contract.never.map((pat) => (
                  <code key={`n:${pat}`} className="contract-chip contract-chip-never">
                    {pat}
                  </code>
                ))}
              </div>
            )}
            {contract.checks.length > 0 && (
              <div className="contract-chips">
                {contract.checks.map((c) => (
                  <code key={`c:${c.command}`} className="contract-chip">
                    {c.command}
                  </code>
                ))}
              </div>
            )}
          </div>
        )}
        {commenting && (
          <div className="plan-revise">
            <textarea
              className="plan-comment"
              rows={3}
              autoFocus
              value={comment}
              placeholder={t("plan.revise_placeholder")}
              aria-label={t("plan.revise")}
              onChange={(e) => setComment(e.target.value)}
              onKeyDown={(e) => {
                if (!busy && (e.ctrlKey || e.metaKey) && e.key === "Enter") {
                  e.preventDefault();
                  submitRevise();
                }
              }}
            />
            <div className="plan-revise-actions">
              <button
                type="button"
                className="btn btn-small"
                onClick={() => setCommenting(false)}
              >
                {t("plan.cancel")}
              </button>
              <button
                type="button"
                className="btn btn-small btn-accent"
                disabled={busy || (comment.trim() === "" && !edited)}
                onClick={submitRevise}
              >
                <Check size={13} />
                {t("plan.send_revise")}
              </button>
            </div>
          </div>
        )}

        <div className="plan-actions">
          <button
            type="button"
            className="btn btn-small"
            disabled={busy}
            onClick={() => setCommenting((now) => !now)}
          >
            {t("plan.revise")}
          </button>
          <button
            type="button"
            className="btn btn-small btn-accent"
            disabled={busy}
            onClick={submitExecute}
          >
            <Play size={13} weight="fill" />
            {edited ? t("plan.execute_edited") : t("plan.execute")}
          </button>
        </div>
      </div>
    </Panel>
  );
}
