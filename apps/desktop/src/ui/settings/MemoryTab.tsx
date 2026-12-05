/**
 * Project memory notes tab (`.yaca/memory/*.md`) inside Settings -> Context.
 */

import { PencilSimple, Plus, X } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";

import {
  projectMemoryDelete,
  projectMemorySave,
  type MemoryNote,
} from "../../core/client";
import { t } from "../../i18n";
import { Badge, InlineConfirm } from "./Primitives";

export type MemoryEditorState = {
  creating: boolean;
  name: string;
  title: string;
  hook: string;
  body: string;
};

function normalizeMemoryName(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed === "" || trimmed === ".md") return null;
  if (/[\\/\0]/.test(trimmed) || trimmed.includes("..")) return null;
  const stem = trimmed.endsWith(".md") ? trimmed.slice(0, -3).trim() : trimmed;
  if (stem === "" || stem === "." || stem === "..") return null;
  return `${stem}.md`;
}

export function MemoryTab({
  project,
  notes,
  editing,
  onEditingChange,
  onChanged,
  onError,
  onRegisterEscape,
}: {
  project: string;
  notes: MemoryNote[];
  editing: MemoryEditorState | null;
  onEditingChange: (next: MemoryEditorState | null) => void;
  onChanged: () => void;
  onError: (msg: string | null) => void;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [expandedNote, setExpandedNote] = useState<string | null>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (!onRegisterEscape) return;
    if (editing !== null) {
      onRegisterEscape(() => {
        if (!busy) onEditingChange(null);
        return true;
      });
    } else {
      onRegisterEscape(null);
    }
    return () => onRegisterEscape(null);
  }, [editing, busy, onEditingChange, onRegisterEscape]);

  const openNew = () => {
    onError(null);
    setFormError(null);
    onEditingChange({ creating: true, name: "", title: "", hook: "", body: "" });
  };

  const openEdit = (note: MemoryNote) => {
    onError(null);
    setFormError(null);
    onEditingChange({
      creating: false,
      name: note.name,
      title: note.title,
      hook: note.hook,
      body: note.body,
    });
  };

  const normalizedDraftName = editing ? normalizeMemoryName(editing.name) : null;
  const willOverwrite =
    editing !== null &&
    editing.creating &&
    normalizedDraftName !== null &&
    notes.some((n) => n.name.toLowerCase() === normalizedDraftName.toLowerCase());

  const save = () => {
    if (!editing || busy) return;
    const normalizedName = normalizeMemoryName(editing.name);
    if (normalizedName === null) {
      setFormError(t("proj.memory_error_name"));
      return;
    }
    setBusy(true);
    setFormError(null);
    onError(null);
    void projectMemorySave(
      project,
      normalizedName,
      editing.title.trim() === "" ? null : editing.title.trim(),
      editing.hook.trim(),
      editing.body,
    )
      .then(() => {
        if (!mounted.current) return;
        onEditingChange(null);
        onChanged();
      })
      .catch((e: unknown) => {
        if (mounted.current) setFormError(String(e));
      })
      .finally(() => {
        if (mounted.current) setBusy(false);
      });
  };

  const remove = (name: string) => {
    if (busy) return;
    setBusy(true);
    onError(null);
    void projectMemoryDelete(project, name)
      .then(() => {
        if (!mounted.current) return;
        if (editing?.name === name) onEditingChange(null);
        onChanged();
      })
      .catch((e: unknown) => {
        if (mounted.current) onError(String(e));
      })
      .finally(() => {
        if (mounted.current) setBusy(false);
      });
  };

  return (
    <div role="tabpanel" aria-label={t("proj.memory")}>
      <div className="ctx-memory-bar">
        <p className="ctx-layer-hint">{t("proj.memory_hint")}</p>
        {editing === null && (
          <button type="button" className="btn btn-small" onClick={openNew}>
            <Plus size={13} aria-hidden="true" /> {t("proj.memory_add")}
          </button>
        )}
      </div>

      {editing !== null && (
        <form
          className="ctx-memory-form"
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <div className="ctx-memory-form-head">
            <span className="set-subname">
              {editing.creating ? t("proj.memory_new") : editing.name}
            </span>
            <button
              type="button"
              className="btn btn-row"
              disabled={busy}
              aria-label={t("plan.cancel")}
              onClick={() => onEditingChange(null)}
            >
              <X size={13} aria-hidden="true" />
            </button>
          </div>
          {editing.creating && (
            <label className="ctx-memory-field">
              <span>{t("proj.memory_name")}</span>
              <input
                className="prov-input prov-input-mono"
                value={editing.name}
                placeholder="architecture-notes.md"
                spellCheck={false}
                onChange={(e) => {
                  setFormError(null);
                  onEditingChange({ ...editing, name: e.target.value });
                }}
              />
            </label>
          )}
          {willOverwrite && normalizedDraftName !== null && (
            <div className="plugin-warning" role="status">
              {t("proj.memory_overwrite", { name: normalizedDraftName })}
            </div>
          )}
          <label className="ctx-memory-field">
            <span>{t("proj.memory_title")}</span>
            <input
              className="prov-input"
              value={editing.title}
              placeholder={t("proj.memory_title_placeholder")}
              onChange={(e) => onEditingChange({ ...editing, title: e.target.value })}
            />
          </label>
          <label className="ctx-memory-field">
            <span>{t("proj.memory_hook")}</span>
            <input
              className="prov-input"
              value={editing.hook}
              placeholder={t("proj.memory_hook_placeholder")}
              onChange={(e) => onEditingChange({ ...editing, hook: e.target.value })}
            />
          </label>
          <label className="ctx-memory-field">
            <span>{t("proj.memory_body")}</span>
            <textarea
              className="prov-input set-textarea ctx-memory-textarea"
              rows={8}
              value={editing.body}
              onChange={(e) => onEditingChange({ ...editing, body: e.target.value })}
            />
          </label>
          {formError !== null && (
            <div className="set-error" role="alert">
              {formError}
            </div>
          )}
          <div className="ctx-memory-actions">
            <button
              type="button"
              className="btn btn-small"
              disabled={busy}
              onClick={() => onEditingChange(null)}
            >
              {t("plan.cancel")}
            </button>
            <button
              type="submit"
              className="btn btn-small btn-accent"
              disabled={busy || editing.name.trim() === "" || editing.hook.trim() === ""}
            >
              {t("proj.memory_save")}
            </button>
          </div>
        </form>
      )}

      {notes.length === 0 ? (
        <div className="set-empty">{t("proj.memory_none")}</div>
      ) : (
        <div className="set-rows">
          {notes.map((note) => {
            const open = expandedNote === note.name;
            return (
              <div key={note.name} className="ctx-cmd-row">
                <div className="ctx-cmd-head">
                  <div className="ctx-cmd-main">
                    <div className="ctx-memory-title-line">
                      <span className="ctx-memory-title">{note.title || note.name}</span>
                      <Badge tone="neutral">{note.name}</Badge>
                    </div>
                    {note.hook !== "" && <span className="ctx-cmd-desc">{note.hook}</span>}
                  </div>
                  <div className="ctx-memory-row-actions">
                    {note.body.trim() !== "" && (
                      <button
                        type="button"
                        className="btn btn-small"
                        aria-expanded={open}
                        onClick={() => setExpandedNote(open ? null : note.name)}
                      >
                        {open ? t("proj.commands_hide_body") : t("proj.commands_show_body")}
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-small"
                      disabled={busy}
                      onClick={() => openEdit(note)}
                    >
                      <PencilSimple size={13} aria-hidden="true" /> {t("proj.memory_edit")}
                    </button>
                    <InlineConfirm
                      triggerLabel={t("mcp.delete")}
                      confirmLabel={t("mcp.delete_confirm")}
                      cancelLabel={t("prov.form_cancel")}
                      disabled={busy}
                      onConfirm={() => remove(note.name)}
                    />
                  </div>
                </div>
                {open && note.body.trim() !== "" && (
                  <pre className="ctx-cmd-body">{note.body}</pre>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
