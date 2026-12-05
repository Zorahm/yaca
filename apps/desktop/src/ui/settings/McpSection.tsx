/** Shared MCP editor, scoped by the hub to global or project configuration. */

import { CaretLeft, PencilSimple, Plus } from "@phosphor-icons/react";
import { useEffect, useState, type ReactNode } from "react";

import type { McpServerSettings } from "../../core/client";
import { t } from "../../i18n";
import { useBackClose } from "../back";
import { Badge, InlineConfirm, SettingsHeader, SettingsSection } from "./Primitives";
import { Segments, Switch } from "./Row";
import {
  draftOf,
  emptyDraft,
  kindOf,
  problemsOf,
  settingsOf,
  targetOf,
  type McpDraft,
  type McpKind,
} from "./mcp";

export type McpServers = { [key in string]?: McpServerSettings };

type Editing = { draft: McpDraft; isNew: boolean };

export function McpSection({
  title,
  lede,
  scopeBar,
  servers,
  error,
  inherited,
  onSave,
  onRegisterEscape,
}: {
  title: string;
  lede: string;
  scopeBar?: ReactNode;
  servers: McpServers | null;
  error: string | null;
  inherited?: McpServers;
  onSave: (next: McpServers) => void;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const [editing, setEditing] = useState<Editing | null>(null);

  useEffect(() => {
    if (servers === null && editing !== null) setEditing(null);
  }, [servers, editing]);

  useBackClose(editing !== null && servers !== null, () => setEditing(null));

  useEffect(() => {
    if (!onRegisterEscape) return;
    if (editing !== null && servers !== null) {
      onRegisterEscape(() => {
        setEditing(null);
        return true;
      });
    } else {
      onRegisterEscape(null);
    }
    return () => onRegisterEscape(null);
  }, [editing, servers, onRegisterEscape]);

  if (editing !== null && servers !== null) {
    return (
      <>
        <button type="button" className="prov-back" onClick={() => setEditing(null)}>
          <CaretLeft size={13} aria-hidden="true" /> {title}
        </button>
        <McpForm
          key={editing.isNew ? "new" : editing.draft.name}
          initial={editing.draft}
          isNew={editing.isNew}
          taken={Object.keys(servers)}
          error={error}
          onCancel={() => setEditing(null)}
          onSave={(draft) => {
            onSave({ ...servers, [draft.name.trim()]: settingsOf(draft) });
            setEditing(null);
          }}
        />
      </>
    );
  }

  const names = servers === null ? [] : Object.keys(servers).sort();
  const without = (name: string): McpServers => {
    const next = { ...servers };
    delete next[name];
    return next;
  };

  return (
    <>
      <SettingsHeader
        title={title}
        lede={lede}
        actions={
          servers !== null && (
            <button
              type="button"
              className="btn btn-small btn-accent"
              onClick={() => setEditing({ draft: emptyDraft(), isNew: true })}
            >
              <Plus size={14} aria-hidden="true" />
              {t("mcp.add")}
            </button>
          )
        }
      />

      {scopeBar}

      {error !== null && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}

      {servers === null && error === null && (
        <p className="set-empty" role="status">
          {t("mcp.loading")}
        </p>
      )}

      {servers !== null && names.length === 0 && (
        <div className="set-empty">{t("mcp.none_declared")}</div>
      )}

      {servers !== null && names.length > 0 && (
        <div className="set-rows">
          {names.map((name) => {
            const settings = servers[name];
            if (settings === undefined) return null;
            return (
              <div className="set-row" key={name}>
                <div className="set-row-text">
                  <div className="set-rule-row-main">
                    <span className="set-row-name">{name}</span>
                    <Badge tone="neutral">{kindOf(settings)}</Badge>
                  </div>
                  <span className="set-row-hint prov-mono-id">{targetOf(settings)}</span>
                </div>

                <div className="set-row-control">
                  <Switch
                    on={!settings.disabled}
                    label={t("mcp.enabled", { name })}
                    onChange={(on) =>
                      onSave({ ...servers, [name]: { ...settings, disabled: !on } })
                    }
                  />
                  <button
                    type="button"
                    className="btn btn-small"
                    aria-label={`${t("mcp.edit")}: ${name}`}
                    title={t("mcp.edit")}
                    onClick={() => setEditing({ draft: draftOf(name, settings), isNew: false })}
                  >
                    <PencilSimple size={14} aria-hidden="true" />
                  </button>
                  <InlineConfirm
                    triggerLabel={t("mcp.delete")}
                    confirmLabel={t("mcp.delete_confirm")}
                    cancelLabel={t("prov.form_cancel")}
                    onConfirm={() => onSave(without(name))}
                  />
                </div>
              </div>
            );
          })}
        </div>
      )}

      {inherited !== undefined && Object.keys(inherited).length > 0 && (
        <SettingsSection title={t("mcp.file_title")} hint={t("mcp.file_hint")}>
          <div className="set-rows">
            {Object.keys(inherited)
              .sort()
              .map((name) => {
                const settings = inherited[name];
                if (settings === undefined) return null;
                const replaced = servers !== null && servers[name] !== undefined;
                return (
                  <div className="set-row" key={name}>
                    <div className="set-row-text">
                      <div className="set-rule-row-main">
                        <span className="set-row-name">{name}</span>
                        <Badge tone="neutral">{kindOf(settings)}</Badge>
                      </div>
                      <span className="set-row-hint">
                        {replaced ? t("mcp.file_replaced") : targetOf(settings)}
                      </span>
                    </div>
                  </div>
                );
              })}
          </div>
        </SettingsSection>
      )}

      <p className="set-foot-note">{t("mcp.next_chat_note")}</p>
    </>
  );
}

const KINDS: McpKind[] = ["stdio", "http"];

function McpForm({
  initial,
  isNew,
  taken,
  error,
  onSave,
  onCancel,
}: {
  initial: McpDraft;
  isNew: boolean;
  taken: string[];
  error: string | null;
  onSave: (draft: McpDraft) => void;
  onCancel: () => void;
}) {
  const [draft, setDraft] = useState(initial);
  const [touched, setTouched] = useState(false);
  const patch = (change: Partial<McpDraft>) => {
    setTouched(true);
    setDraft((now) => ({ ...now, ...change }));
  };
  const problems = problemsOf(draft, taken, isNew);

  return (
    <form
      className="prov-form"
      onSubmit={(e) => {
        e.preventDefault();
        setTouched(true);
        if (problems.length === 0) onSave(draft);
      }}
    >
      <SettingsHeader title={isNew ? t("mcp.form_new") : draft.name} />

      {error !== null && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}

      <div className="set-rows">
        <div className="set-row set-row-stack">
          <div className="prov-grid">
            <label className="prov-field">
              <span className="prov-label">{t("mcp.form_name")}</span>
              <input
                className="prov-input prov-input-mono"
                value={draft.name}
                readOnly={!isNew}
                aria-readonly={!isNew}
                spellCheck={false}
                onChange={(e) => patch({ name: e.target.value })}
              />
              <span className="prov-hint">{t("mcp.form_name_hint")}</span>
            </label>
            <div className="prov-field">
              <span className="prov-label">{t("mcp.form_kind")}</span>
              <Segments<McpKind>
                label={t("mcp.form_kind")}
                value={draft.kind}
                options={KINDS.map((kind) => ({
                  value: kind,
                  label: t(kind === "stdio" ? "mcp.kind_stdio" : "mcp.kind_http"),
                }))}
                onChange={(kind) => patch({ kind })}
              />
            </div>
          </div>

          {draft.kind === "stdio" ? (
            <>
              <label className="prov-field">
                <span className="prov-label">{t("mcp.form_command")}</span>
                <input
                  className="prov-input prov-input-mono"
                  value={draft.command}
                  spellCheck={false}
                  placeholder="npx"
                  onChange={(e) => patch({ command: e.target.value })}
                />
                <span className="prov-hint">{t("mcp.form_command_hint")}</span>
              </label>
              <Area
                label={t("mcp.form_args")}
                hint={t("mcp.form_args_hint")}
                value={draft.args}
                onChange={(args) => patch({ args })}
              />
              <Area
                label={t("mcp.form_env")}
                hint={t("mcp.form_env_hint")}
                value={draft.env}
                placeholder="API_TOKEN=${API_TOKEN}"
                onChange={(env) => patch({ env })}
              />
              <label className="prov-field">
                <span className="prov-label">{t("mcp.form_cwd")}</span>
                <input
                  className="prov-input prov-input-mono"
                  value={draft.cwd}
                  spellCheck={false}
                  onChange={(e) => patch({ cwd: e.target.value })}
                />
                <span className="prov-hint">{t("mcp.form_cwd_hint")}</span>
              </label>
            </>
          ) : (
            <>
              <label className="prov-field">
                <span className="prov-label">{t("mcp.form_url")}</span>
                <input
                  className="prov-input prov-input-mono"
                  value={draft.url}
                  spellCheck={false}
                  placeholder="https://example.com/mcp"
                  onChange={(e) => patch({ url: e.target.value })}
                />
                <span className="prov-hint">{t("mcp.form_url_hint")}</span>
              </label>
              <Area
                label={t("mcp.form_headers")}
                hint={t("mcp.form_headers_hint")}
                value={draft.headers}
                placeholder="Authorization: Bearer ${API_TOKEN}"
                onChange={(headers) => patch({ headers })}
              />
            </>
          )}
        </div>
      </div>

      {touched && problems.length > 0 && (
        <div className="prov-problems" role="alert">
          {problems.map((problem) => (
            <div key={problem}>{t(problem)}</div>
          ))}
        </div>
      )}

      <div className="prov-form-foot">
        <button type="button" className="btn" onClick={onCancel}>
          {t("prov.form_cancel")}
        </button>
        <button type="submit" className="btn btn-accent" disabled={touched && problems.length > 0}>
          {t("mcp.form_save")}
        </button>
      </div>
    </form>
  );
}

function Area({
  label,
  hint,
  value,
  placeholder,
  onChange,
}: {
  label: string;
  hint: string;
  value: string;
  placeholder?: string;
  onChange: (value: string) => void;
}) {
  return (
    <label className="prov-field">
      <span className="prov-label">{label}</span>
      <textarea
        className="prov-input prov-input-mono prov-area"
        value={value}
        rows={Math.min(8, Math.max(2, value.split("\n").length))}
        spellCheck={false}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
      />
      <span className="prov-hint">{hint}</span>
    </label>
  );
}
