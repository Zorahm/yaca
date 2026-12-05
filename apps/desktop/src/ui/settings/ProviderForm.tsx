/**
 * Provider description form (§10): name, protocol, base URL, headers, key.
 */

import { Check } from "@phosphor-icons/react";
import { useState } from "react";

import type { Protocol, ProviderSpec } from "../../core/client";
import { t } from "../../i18n";
import { PROTOCOL_NAME, ProtocolMark } from "../brand";
import { HeadersEditor } from "./HeadersEditor";
import { Badge, InlineConfirm, RowDisclosure, SettingsHeader } from "./Primitives";
import { Segments } from "./Row";
import { useProviderForm } from "./useProviderForm";
import { isPreset, type ProviderDraft } from "./provider";

const PROTOCOLS: Protocol[] = ["openai", "anthropic"];

export function ProviderForm({
  draft: initial,
  isNew,
  focusKey = false,
  taken,
  onSave,
  onSaved,
  onCancel,
  checkedAt,
}: {
  draft: ProviderDraft;
  isNew: boolean;
  focusKey?: boolean;
  taken: ReadonlyArray<string>;
  onSave: (spec: ProviderSpec) => Promise<boolean>;
  onSaved: () => void;
  onCancel: () => void;
  checkedAt?: number;
}) {
  const form = useProviderForm({
    draft: initial,
    isNew,
    taken,
    onSave,
    onSaved,
    checkedAt,
    autoAsk: false,
  });
  const { draft, keyState } = form;
  const [touched, setTouched] = useState(false);
  const canSave = !form.busy && form.problems.length === 0;
  const keyFilled = form.keyValue.trim().length > 0;
  const preset = !isNew && isPreset(draft.id);
  const showProblems = touched && form.problems.length > 0;

  const description = (
    <>
      <div className="prov-grid">
        <label className="prov-field">
          <span className="prov-label">{t("prov.form_name")}</span>
          <input
            className="prov-input"
            value={draft.displayName}
            spellCheck={false}
            onChange={(e) => {
              setTouched(true);
              form.patch({ displayName: e.target.value });
            }}
          />
        </label>
        <div className="prov-field">
          <span className="prov-label">{t("prov.form_protocol")}</span>
          <Segments<Protocol>
            label={t("prov.form_protocol")}
            value={draft.protocol}
            options={PROTOCOLS.map((protocol) => ({
              value: protocol,
              label: PROTOCOL_NAME[protocol],
              icon: <ProtocolMark protocol={protocol} size={13} />,
            }))}
            onChange={(protocol) => {
              setTouched(true);
              form.patch({ protocol });
            }}
          />
        </div>
      </div>

      <label className="prov-field">
        <span className="prov-label">{t("prov.form_base_url")}</span>
        <input
          className="prov-input prov-input-mono"
          value={draft.baseUrl}
          spellCheck={false}
          onChange={(e) => {
            setTouched(true);
            form.patch({ baseUrl: e.target.value });
          }}
        />
        <span className="prov-hint">{t("prov.form_base_url_hint")}</span>
      </label>

      <section className="prov-section">
        <span className="prov-label">{t("prov.form_headers")}</span>
        <div className="prov-hint">{t("prov.form_headers_hint")}</div>
        <HeadersEditor
          headers={draft.headers}
          onPatch={(index, next) => {
            setTouched(true);
            form.patchHeader(index, next);
          }}
          onAdd={() => {
            setTouched(true);
            form.addHeader();
          }}
          onRemove={(index) => {
            setTouched(true);
            form.removeHeader(index);
          }}
        />
      </section>
    </>
  );

  const keySection = keyState.kind !== "not_needed" && (
    <section className="prov-section">
      <div className="set-key-head">
        <div>
          <span className="prov-label">{t("prov.form_key_title")}</span>
          <div className="prov-hint">{t("prov.form_key_hint")}</div>
        </div>
        <div role="status">
          {keyState.kind === "loading" && (
            <Badge tone="neutral">{t("prov.key_checking")}</Badge>
          )}
          {keyState.kind === "keychain" && (
            <Badge tone="ok">
              <Check size={11} weight="bold" aria-hidden="true" />
              {t("prov.key_source_keychain")}
            </Badge>
          )}
          {keyState.kind === "environment" && (
            <Badge tone="ok">
              <Check size={11} weight="bold" aria-hidden="true" />
              {t("prov.key_source_environment")}
            </Badge>
          )}
          {keyState.kind === "none" && <Badge tone="neutral">{t("prov.key_source_none")}</Badge>}
          {keyState.kind === "unknown" && !isNew && (
            <Badge tone="neutral">{t("prov.key_source_unknown")}</Badge>
          )}
        </div>
      </div>

      <div className="prov-row">
        <input
          className="prov-input prov-input-mono prov-key-input"
          type="password"
          autoFocus={focusKey}
          autoComplete="off"
          spellCheck={false}
          disabled={keyState.kind === "loading"}
          value={form.keyValue}
          placeholder={
            keyState.kind === "keychain" || keyState.kind === "environment" ? "••••••••••••••••" : ""
          }
          aria-label={t("prov.form_key_title")}
          onChange={(e) => form.setKeyValue(e.target.value)}
        />
        {!isNew && (
          <button
            type="button"
            className="btn btn-small"
            disabled={!keyFilled || form.keyBusy || keyState.kind === "loading"}
            onClick={() => void form.saveKey()}
          >
            {keyState.kind === "keychain" || keyState.kind === "environment"
              ? t("prov.key_replace")
              : t("prov.key_save")}
          </button>
        )}
        {keyState.kind === "keychain" && (
          <InlineConfirm
            triggerLabel={t("prov.key_forget")}
            confirmLabel={t("prov.key_forget")}
            cancelLabel={t("prov.form_cancel")}
            disabled={form.keyBusy}
            onConfirm={() => void form.forgetKey()}
          />
        )}
      </div>
      {isNew && <div className="prov-hint">{t("prov.form_key_new_hint")}</div>}
      {form.keyError && (
        <div className="prov-problems" role="alert">
          {form.keyError}
        </div>
      )}
    </section>
  );

  return (
    <form
      className="prov-form"
      onSubmit={(e) => {
        e.preventDefault();
        setTouched(true);
        if (canSave) void form.submit();
      }}
    >
      <SettingsHeader title={isNew ? t("prov.form_new") : draft.displayName || draft.id} />

      <div className="set-rows">
        {!preset && <div className="set-row set-row-stack">{description}</div>}

        {keySection !== false && <div className="set-row set-row-stack">{keySection}</div>}

        {keyState.kind === "not_needed" && (
          <div className="set-row">
            <span className="set-row-hint">{t("prov.key_not_needed")}</span>
          </div>
        )}

        {preset && (
          <RowDisclosure label={t("prov.form_more")}>
            <div className="prov-more-body">{description}</div>
          </RowDisclosure>
        )}
      </div>

      {form.error && (
        <div className="set-error" role="alert">
          {form.error}
        </div>
      )}
      {showProblems && (
        <div className="prov-problems" role="alert">
          {form.problems.map((problem, index) => (
            <div key={index}>{t(problem.key, problem.params)}</div>
          ))}
        </div>
      )}

      <div className="prov-form-foot">
        <button type="button" className="btn" onClick={onCancel}>
          {t("prov.form_cancel")}
        </button>
        <button type="submit" className="btn btn-accent" disabled={form.busy || (touched && !canSave)}>
          {t("prov.form_save")}
        </button>
      </div>
    </form>
  );
}
