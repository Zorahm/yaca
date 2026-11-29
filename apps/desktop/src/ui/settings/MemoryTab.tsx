/**
 * Project memory notes tab (`.yaca/memory/*.md`) inside Settings -> Context.
 *
 * Lists all notes, lets the user inspect, create, edit, and delete notes, and
 * keeps `MEMORY.md` rebuilt automatically via the core store.
 */

import { PencilSimple, Plus, Trash, X } from "@phosphor-icons/react";
import { useState } from "react";

import {
  projectMemoryDelete,
  projectMemorySave,
  type MemoryNote,
} from "../../core/client";
import { t } from "../../i18n";

type EditorState = {
  creating: boolean;
  name: string;
  title: string;
  hook: string;
  body: string;
};

export function MemoryTab({
  project,
  notes,
  onChanged,
  onError,
}: {
  project: string;
  notes: MemoryNote[];
  onChanged: () => void;
  onError: (msg: string | null) => void;
}) {
  const [editing, setEditing] = useState<EditorState | null>(null);
  const [busy, setBusy] = useState(false);

  const openNew = () => {
    onError(null);
    setEditing({ creating: true, name: "", title: "", hook: "", body: "" });
  };

  const openEdit = (note: MemoryNote) => {
    onError(null);
    setEditing({
      creating: false,
      name: note.name,
      title: note.title,
      hook: note.hook,
      body: note.body,
    });
  };

  const save = () => {
    if (!editing) return;
    const rawName = editing.name.trim();
    const normalizedName = rawName.endsWith(".md") ? rawName : `${rawName}.md`;
    setBusy(true);
    onError(null);
    void projectMemorySave(
      project,
      normalizedName,
      editing.title.trim() === "" ? null : editing.title.trim(),
      editing.hook.trim(),
      editing.body,
    )
      .then(() => {
        setEditing(null);
        onChanged();
      })
      .catch((e: unknown) => onError(String(e)))
      .finally(() => setBusy(false));
  };

  const remove = (name: string) => {
    setBusy(true);
    onError(null);
    void projectMemoryDelete(project, name)
      .then(() => {
        if (editing?.name === name) setEditing(null);
        onChanged();
      })
      .catch((e: unknown) => onError(String(e)))
      .finally(() => setBusy(false));
  };

  return (
    <div role="tabpanel" aria-label={t("proj.memory")}>
      <div className="ctx-memory-bar">
        <p className="ctx-layer-hint">{t("proj.memory_hint")}</p>
        {editing === null && (
          <button type="button" className="btn btn-small" onClick={openNew}>
            <Plus size={13} /> {t("proj.memory_add")}
          </button>
        )}
      </div>

      {editing !== null && (
        <div className="ctx-memory-form">
          <div className="ctx-memory-form-head">
            <span className="set-subname">
              {editing.creating ? t("proj.memory_new") : editing.name}
            </span>
            <button
              type="button"
              className="btn btn-row"
              aria-label={t("plan.cancel")}
              onClick={() => setEditing(null)}
            >
              <X size={13} />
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
                onChange={(e) => setEditing({ ...editing, name: e.target.value })}
              />
            </label>
          )}
          <label className="ctx-memory-field">
            <span>{t("proj.memory_title")}</span>
            <input
              className="prov-input"
              value={editing.title}
              placeholder={t("proj.memory_title_placeholder")}
              onChange={(e) => setEditing({ ...editing, title: e.target.value })}
            />
          </label>
          <label className="ctx-memory-field">
            <span>{t("proj.memory_hook")}</span>
            <input
              className="prov-input"
              value={editing.hook}
              placeholder={t("proj.memory_hook_placeholder")}
              onChange={(e) => setEditing({ ...editing, hook: e.target.value })}
            />
          </label>
          <label className="ctx-memory-field">
            <span>{t("proj.memory_body")}</span>
            <textarea
              className="prov-input ctx-memory-textarea"
              rows={8}
              value={editing.body}
              onChange={(e) => setEditing({ ...editing, body: e.target.value })}
            />
          </label>
          <div className="ctx-memory-actions">
            <button type="button" className="btn btn-small" onClick={() => setEditing(null)}>
              {t("plan.cancel")}
            </button>
            <button
              type="button"
              className="btn btn-small btn-accent"
              disabled={busy || editing.name.trim() === "" || editing.hook.trim() === ""}
              onClick={save}
            >
              {t("proj.memory_save")}
            </button>
          </div>
        </div>
      )}

      {notes.length === 0 ? (
        <div className="set-empty">{t("proj.memory_none")}</div>
      ) : (
        <div className="set-rows">
          {notes.map((note) => (
            <div key={note.name} className="ctx-cmd-row">
              <div className="ctx-cmd-head">
                <div className="ctx-cmd-main">
                  <span className="ctx-cmd-name">{note.title}</span>
                  <span className="ctx-skill-scope">{note.name}</span>
                  {note.hook !== "" && <span className="ctx-cmd-desc">{note.hook}</span>}
                </div>
                <div className="ctx-memory-row-actions">
                  <button
                    type="button"
                    className="btn btn-row"
                    disabled={busy}
                    onClick={() => openEdit(note)}
                  >
                    <PencilSimple size={13} /> {t("proj.memory_edit")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-row btn-danger"
                    disabled={busy}
                    aria-label={t("proj.memory_delete")}
                    onClick={() => remove(note.name)}
                  >
                    <Trash size={13} />
                  </button>
                </div>
              </div>
              {note.body.trim() !== "" && (
                <pre className="ctx-cmd-body">{note.body}</pre>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
