/**
 * Provider description form (§10): name, protocol, base URL, headers, key.
 */

import { Check, Eye, EyeSlash, Plus, X } from "@phosphor-icons/react";
import { useState } from "react";

import type { OpenRouterRouting, OpenRouterSort, Protocol, ProviderSpec } from "../../core/client";
import {
  applyVertexAuthHeaders,
  applyYandexHeaders,
  buildVertexBaseUrl,
  buildYandexBaseUrl,
  detectVertexAuthMode,
  detectYandexAuthMode,
  detectYandexBilling,
  extractYandexFolderId,
  GOOGLE_VERTEX_PROVIDER_ID,
  isOpenRouter,
  parseVertexBaseUrl,
  YANDEX_AI_STUDIO_PROVIDER_ID,
  type VertexAuthMode,
  type YandexAuthMode,
  type YandexBillingMode,
} from "../../core/provider";
import { t } from "../../i18n";
import { PROTOCOL_LABEL_KEY, PROTOCOL_NAME, ProtocolMark } from "../brand";
import { HeadersEditor } from "./HeadersEditor";
import { Badge, InlineConfirm, RowDisclosure, SettingsHeader } from "./Primitives";
import { Segments } from "./Row";
import { useProviderForm } from "./useProviderForm";
import { endpointPreview, isPreset, normalizeOpenRouterRouting, type ProviderDraft } from "./provider";

const PROTOCOLS: Protocol[] = ["openai", "anthropic", "decision"];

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
  const [showKey, setShowKey] = useState(false);
  const [ignoreInput, setIgnoreInput] = useState("");
  const incomplete = isNew && (draft.displayName.trim() === "" || draft.baseUrl.trim() === "");
  const endpoint = endpointPreview(draft.protocol, draft.baseUrl);
  const preset = !isNew && isPreset(draft.id);
  const isVertex = !isNew && draft.id === GOOGLE_VERTEX_PROVIDER_ID;
  const isYandex = !isNew && draft.id === YANDEX_AI_STUDIO_PROVIDER_ID;
  const openrouter = isOpenRouter(draft.id, draft.baseUrl);
  const showProblems = touched && form.problems.length > 0;

  const vertexParsed = isVertex ? parseVertexBaseUrl(draft.baseUrl) : null;
  const vertexAuthMode = isVertex ? detectVertexAuthMode(draft.headers) : "api_key";
  const yandexFolderId = isYandex ? extractYandexFolderId(draft.headers) : "";
  const yandexBilling = isYandex ? detectYandexBilling(draft.baseUrl) : "payg";
  const yandexAuthMode = isYandex ? detectYandexAuthMode(draft.headers) : "api_key";

  const orRouting: OpenRouterRouting = draft.openrouterRouting ?? {
    sort: "auto",
    denyDataCollection: false,
    zdr: false,
    ignore: [],
  };
  const patchOrRouting = (patch: Partial<OpenRouterRouting>) => {
    setTouched(true);
    const next = normalizeOpenRouterRouting({ ...orRouting, ...patch });
    form.patch({ openrouterRouting: next });
  };
  const addIgnoredProviders = () => {
    const parts = ignoreInput
      .split(/[,\s]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (parts.length === 0) return;
    patchOrRouting({ ignore: [...(orRouting.ignore ?? []), ...parts] });
    setIgnoreInput("");
  };
  const removeIgnoredProvider = (slug: string) => {
    const next = (orRouting.ignore ?? []).filter((item) => item.toLowerCase() !== slug.toLowerCase());
    patchOrRouting({ ignore: next });
  };

  const basics = (
    <>
      <div className="prov-grid">
        <label className="prov-field">
          <span className="prov-label">{t("prov.form_name")}</span>
          <input
            className="prov-input"
            value={draft.displayName}
            placeholder={t("prov.ph_name")}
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
              title: t(PROTOCOL_LABEL_KEY[protocol]),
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
          placeholder={t("prov.ph_base_url")}
          spellCheck={false}
          onChange={(e) => {
            setTouched(true);
            form.patch({ baseUrl: e.target.value });
          }}
        />
        {endpoint !== null && (
          <span className="prov-endpoint" title={endpoint}>{t("prov.endpoint", { url: endpoint })}</span>
        )}
      </label>
    </>
  );

  const headersSection = (
    <RowDisclosure label={t("prov.form_headers")} defaultOpen={draft.headers.length > 0}>
      <div className="prov-headers-body">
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
      </div>
    </RowDisclosure>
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
          type={showKey ? "text" : "password"}
          autoFocus={focusKey}
          autoComplete="off"
          spellCheck={false}
          disabled={keyState.kind === "loading"}
          value={form.keyValue}
          placeholder={
            keyState.kind === "keychain" || keyState.kind === "environment" ? "••••••••••••••••" : t("prov.ph_key")
          }
          aria-label={t("prov.form_key_title")}
          onChange={(e) => form.setKeyValue(e.target.value)}
        />
        <button
          type="button"
          className="btn btn-row"
          aria-pressed={showKey}
          aria-label={t(showKey ? "prov.key_hide" : "prov.key_show")}
          title={t(showKey ? "prov.key_hide" : "prov.key_show")}
          onClick={() => setShowKey((shown) => !shown)}
        >
          {showKey ? <EyeSlash size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
        </button>        {keyState.kind === "keychain" && (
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
        {!preset && (
          <div className="set-row set-row-stack">
            <div className="prov-stack">
              {basics}
              {keySection}
              {headersSection}
            </div>
          </div>
        )}

        {isVertex && vertexParsed !== null && (
          <div className="set-row set-row-stack">
            <div className="prov-stack">
              <div className="prov-grid">
                <label className="prov-field">
                  <span className="prov-label">{t("prov.vertex_project_id")}</span>
                  <input
                    className="prov-input prov-input-mono"
                    value={vertexParsed.projectId}
                    placeholder={t("prov.vertex_project_ph")}
                    spellCheck={false}
                    onChange={(e) => {
                      setTouched(true);
                      form.patch({
                        baseUrl: buildVertexBaseUrl(e.target.value, vertexParsed.location),
                      });
                    }}
                  />
                </label>
                <label className="prov-field">
                  <span className="prov-label">{t("prov.vertex_location")}</span>
                  <input
                    className="prov-input prov-input-mono"
                    value={vertexParsed.location}
                    placeholder={t("prov.vertex_location_ph")}
                    spellCheck={false}
                    onChange={(e) => {
                      setTouched(true);
                      form.patch({
                        baseUrl: buildVertexBaseUrl(vertexParsed.projectId, e.target.value),
                      });
                    }}
                  />
                </label>
              </div>

              <div className="prov-field">
                <Segments<"global" | "us" | "eu">
                  label={t("prov.vertex_location")}
                  value={
                    vertexParsed.location === "us" || vertexParsed.location === "eu"
                      ? vertexParsed.location
                      : "global"
                  }
                  options={[
                    { value: "global", label: "global" },
                    { value: "us", label: "us" },
                    { value: "eu", label: "eu" },
                  ]}
                  onChange={(location) => {
                    setTouched(true);
                    form.patch({
                      baseUrl: buildVertexBaseUrl(vertexParsed.projectId, location),
                    });
                  }}
                />
              </div>

              <div className="prov-field">
                <span className="prov-label">{t("prov.vertex_auth_mode")}</span>
                <Segments<VertexAuthMode>
                  label={t("prov.vertex_auth_mode")}
                  value={vertexAuthMode}
                  options={[
                    { value: "api_key", label: t("prov.vertex_auth_api_key") },
                    { value: "oauth_token", label: t("prov.vertex_auth_oauth_token") },
                  ]}
                  onChange={(mode) => {
                    setTouched(true);
                    form.patch({
                      headers: applyVertexAuthHeaders(draft.headers, mode),
                    });
                  }}
                />
              </div>

              <div className="prov-field">
                <label className="prov-check-label">
                  <input
                    type="checkbox"
                    checked={Boolean(draft.priorityPaygo)}
                    onChange={(e) => {
                      setTouched(true);
                      form.patch({ priorityPaygo: e.target.checked });
                    }}
                  />
                  <span>{t("prov.vertex_priority_paygo")}</span>
                </label>
                <div className="prov-hint">{t("prov.vertex_priority_paygo_hint")}</div>
              </div>

              <div className="prov-field">
                <span className="prov-label">{t("prov.cloud_base_url_preview")}</span>
                <code className="prov-cloud-url-preview" title={draft.baseUrl}>
                  {draft.baseUrl}
                </code>
              </div>

              <RowDisclosure label={t("prov.vertex_guide_title")}>
                <p className="prov-cloud-guide">{t("prov.vertex_guide_body")}</p>
              </RowDisclosure>
            </div>
          </div>
        )}

        {isYandex && (
          <div className="set-row set-row-stack">
            <div className="prov-stack">
              <label className="prov-field">
                <span className="prov-label">{t("prov.yandex_folder_id")}</span>
                <input
                  className="prov-input prov-input-mono"
                  value={yandexFolderId}
                  placeholder={t("prov.yandex_folder_ph")}
                  spellCheck={false}
                  onChange={(e) => {
                    setTouched(true);
                    form.patch({
                      headers: applyYandexHeaders(draft.headers, yandexAuthMode, e.target.value),
                    });
                  }}
                />
              </label>

              <div className="prov-grid">
                <div className="prov-field">
                  <span className="prov-label">{t("prov.yandex_billing")}</span>
                  <Segments<YandexBillingMode>
                    label={t("prov.yandex_billing")}
                    value={yandexBilling}
                    options={[
                      { value: "payg", label: t("prov.yandex_billing_payg") },
                      { value: "subscription", label: t("prov.yandex_billing_subscription") },
                    ]}
                    onChange={(billing) => {
                      setTouched(true);
                      form.patch({ baseUrl: buildYandexBaseUrl(billing) });
                    }}
                  />
                </div>

                <div className="prov-field">
                  <span className="prov-label">{t("prov.yandex_auth_mode")}</span>
                  <Segments<YandexAuthMode>
                    label={t("prov.yandex_auth_mode")}
                    value={yandexAuthMode}
                    options={[
                      { value: "api_key", label: t("prov.yandex_auth_api_key") },
                      { value: "iam_token", label: t("prov.yandex_auth_iam_token") },
                    ]}
                    onChange={(mode) => {
                      setTouched(true);
                      form.patch({
                        headers: applyYandexHeaders(draft.headers, mode, yandexFolderId),
                      });
                    }}
                  />
                </div>
              </div>

              <div className="prov-field">
                <span className="prov-label">{t("prov.cloud_base_url_preview")}</span>
                <code className="prov-cloud-url-preview" title={draft.baseUrl}>
                  {draft.baseUrl}
                </code>
              </div>

              <RowDisclosure label={t("prov.yandex_guide_title")}>
                <p className="prov-cloud-guide">{t("prov.yandex_guide_body")}</p>
              </RowDisclosure>
            </div>
          </div>
        )}

        {preset && keySection !== false && <div className="set-row set-row-stack">{keySection}</div>}

        {keyState.kind === "not_needed" && (
          <div className="set-row">
            <span className="set-row-hint">{t("prov.key_not_needed")}</span>
          </div>
        )}

        {openrouter && (
          <div className="set-row set-row-stack">
            <section className="prov-section prov-or-global">
              <div>
                <span className="prov-label">{t("prov.or_routing_title")}</span>
                <div className="prov-hint">{t("prov.or_routing_hint")}</div>
              </div>

              <div className="prov-field">
                <span className="prov-label">{t("prov.or_sort_label")}</span>
                <Segments<"auto" | OpenRouterSort>
                  label={t("prov.or_sort_label")}
                  value={orRouting.sort ?? "auto"}
                  options={[
                    { value: "auto", label: t("prov.or_sort_auto") },
                    { value: "price", label: t("prov.or_sort_price") },
                    { value: "throughput", label: t("prov.or_sort_throughput") },
                    { value: "latency", label: t("prov.or_sort_latency") },
                  ]}
                  onChange={(val) => patchOrRouting({ sort: val })}
                />
              </div>

              <div className="prov-or-privacy">
                <span className="prov-label">{t("prov.or_privacy_label")}</span>
                <label className="prov-check-label">
                  <input
                    type="checkbox"
                    checked={Boolean(orRouting.denyDataCollection)}
                    onChange={(e) =>
                      patchOrRouting({ denyDataCollection: e.target.checked })
                    }
                  />
                  <span>{t("prov.or_deny_data_collection")}</span>
                </label>
                <label className="prov-check-label">
                  <input
                    type="checkbox"
                    checked={Boolean(orRouting.zdr)}
                    onChange={(e) => patchOrRouting({ zdr: e.target.checked })}
                  />
                  <span>{t("prov.or_zdr")}</span>
                </label>
              </div>

              <div className="prov-field">
                <span className="prov-label">{t("prov.or_ignore_label")}</span>
                <div className="prov-row">
                  <input
                    className="prov-input prov-input-mono"
                    value={ignoreInput}
                    placeholder={t("prov.or_ignore_placeholder")}
                    spellCheck={false}
                    onChange={(e) => setIgnoreInput(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        addIgnoredProviders();
                      }
                    }}
                  />
                  <button
                    type="button"
                    className="btn btn-row"
                    disabled={!ignoreInput.trim()}
                    onClick={addIgnoredProviders}
                    title={t("prov.or_ignore_add")}
                    aria-label={t("prov.or_ignore_add")}
                  >
                    <Plus size={14} aria-hidden="true" />
                  </button>
                </div>
                <div className="prov-hint">{t("prov.or_ignore_hint")}</div>
                {(orRouting.ignore?.length ?? 0) > 0 && (
                  <div className="prov-or-tags">
                    {(orRouting.ignore ?? []).map((slug) => (
                      <span key={slug} className="prov-or-tag">
                        <span>{slug}</span>
                        <button
                          type="button"
                          className="prov-or-tag-rm"
                          aria-label={t("prov.or_ignore_remove", { slug })}
                          onClick={() => removeIgnoredProvider(slug)}
                        >
                          <X size={11} aria-hidden="true" />
                        </button>
                      </span>
                    ))}
                  </div>
                )}
              </div>
            </section>
          </div>
        )}

        {preset && (
          <RowDisclosure label={t("prov.form_more")}>
            <div className="prov-more-body">{basics}{headersSection}</div>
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
        <button type="submit" className="btn btn-accent" disabled={form.busy || incomplete || (touched && !canSave)}>
          {t("prov.form_save")}
        </button>
      </div>
    </form>
  );
}
