/**
 * Interactive proposed plan block in the feed.
 *
 * Lets the human read the plan rendered as Markdown, edit it inline before
 * execution, send comments/revisions while remaining in Plan mode, or approve
 * and execute the plan (switching out of Plan mode automatically).
 */

import { Check, PencilSimple, Play, X } from "@phosphor-icons/react";
import { useState } from "react";

import { t } from "../i18n";
import { MarkdownDoc } from "./MarkdownDoc";

export function PlanBlock({
  plan,
  busy,
  onExecute,
  onRevise,
}: {
  plan: string;
  busy: boolean;
  onExecute: (editedPlan: string | null) => void;
  onRevise: (feedback: string, editedPlan: string | null) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(plan);
  const [commenting, setCommenting] = useState(false);
  const [comment, setComment] = useState("");

  const edited = draft.trim() !== plan.trim();

  const submitExecute = () => {
    setEditing(false);
    setCommenting(false);
    onExecute(edited ? draft : null);
  };

  const submitRevise = () => {
    const note = comment.trim();
    if (!note && !edited) return;
    setEditing(false);
    setCommenting(false);
    setComment("");
    onRevise(note, edited ? draft : null);
  };

  return (
    <div className="plan plan-card">
      <div className="plan-head">
        <span className="plan-title">
          {t("plan.title")}
          {edited && <span className="plan-badge">{t("plan.edited")}</span>}
        </span>
        <div className="plan-head-actions">
          <button
            type="button"
            className="btn btn-row"
            onClick={() => setEditing((now) => !now)}
          >
            <PencilSimple size={13} />
            {editing ? t("plan.preview") : t("plan.edit")}
          </button>
          {edited && (
            <button
              type="button"
              className="btn btn-row"
              onClick={() => setDraft(plan)}
            >
              <X size={13} />
              {t("plan.reset")}
            </button>
          )}
        </div>
      </div>

      {editing ? (
        <textarea
          className="plan-editor"
          value={draft}
          rows={Math.min(24, Math.max(8, draft.split("\n").length + 1))}
          aria-label={t("plan.title")}
          onChange={(e) => setDraft(e.target.value)}
        />
      ) : (
        <div className="plan-body">
          <MarkdownDoc text={draft} />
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
              if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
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
  );
}
