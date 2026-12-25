/**
 * The `{key}` rule, shared by everything that looks at a provider spec.
 *
 * This mirrors `crates/yaca-core/src/provider/registry.rs`: the placeholder,
 * the protocol's default headers and the "does this provider need a key"
 * rule. The frontend cannot ask the core about a draft (an unsaved provider
 * is not in the registry) and the stand's registry has no core behind it at
 * all, so the same rule is computed here — one implementation for the form
 * and for the stand, not two that drift apart.
 */

import type { ModelInfo } from "./bindings/ModelInfo";
import type { Protocol } from "./bindings/Protocol";
import type { ProviderSpec } from "./bindings/ProviderSpec";

/** `registry::ANTHROPIC_ID`: the one preset that speaks the Messages API. */
export const BUILTIN_PROVIDER_ID = "anthropic";

/** `registry::OPENAI_ID`. */
export const OPENAI_PROVIDER_ID = "openai";

/** `registry::CHATGPT_ID`: ChatGPT subscription OAuth preset (plan usage). */
export const CHATGPT_PROVIDER_ID = "chatgpt";

/**
 * `registry::DECISION_ID`: where the router's small model lives. An address to
 * be filled in with a local or a cloud server, not a service of its own.
 */
export const DECISION_PROVIDER_ID = "decision";

/** Built-in cloud platform preset IDs. */
export const GOOGLE_VERTEX_PROVIDER_ID = "google-vertex";
export const YANDEX_AI_STUDIO_PROVIDER_ID = "yandex-ai-studio";

export const VERTEX_PROJECT_PLACEHOLDER = "PROJECT_ID";
export const VERTEX_DEFAULT_BASE_URL =
  "https://aiplatform.googleapis.com/v1/projects/PROJECT_ID/locations/global/endpoints/openapi";
export const YANDEX_PAYG_BASE_URL = "https://ai.api.cloud.yandex.net/v1";
export const YANDEX_SUBSCRIPTION_BASE_URL = "https://apps.ai.api.cloud.yandex.net/v1";

export type VertexAuthMode = "api_key" | "oauth_token";
export type YandexBillingMode = "payg" | "subscription";
export type YandexAuthMode = "api_key" | "iam_token";

/**
 * `registry::presets`: the providers Yaca ships with, in the core's order.
 *
 * The window never builds its list from this — the list comes from the core.
 * The table is here for what has no core behind it: the stand's registry, the
 * "is this a preset" rule and the marks in `ui/brand`.
 */
export const PRESETS: ReadonlyArray<{
  id: string;
  displayName: string;
  protocol: Protocol;
  baseUrl: string;
  /** `registry::presets::Preset::keyless`: written down with `authorization` emptied. */
  keyless?: boolean;
  /** Plan-usage / OAuth subscription provider rather than a standard API-key provider. */
  subscription?: boolean;
  /** Default headers mirrored from `registry::presets::spec`. */
  defaultHeaders?: Readonly<Record<string, string>>;
}> = [
  {
    id: OPENAI_PROVIDER_ID,
    displayName: "OpenAI",
    protocol: "openai",
    baseUrl: "https://api.openai.com",
  },
  {
    id: CHATGPT_PROVIDER_ID,
    displayName: "ChatGPT",
    protocol: "openai",
    baseUrl: "https://api.openai.com",
    keyless: true,
    subscription: true,
  },
  {
    id: BUILTIN_PROVIDER_ID,
    displayName: "Anthropic",
    protocol: "anthropic",
    baseUrl: "https://api.anthropic.com",
  },
  {
    id: "google",
    displayName: "Google AI Studio",
    protocol: "openai",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
  },
  {
    id: "openrouter",
    displayName: "OpenRouter",
    protocol: "openai",
    baseUrl: "https://openrouter.ai/api",
  },
  {
    id: "deepseek",
    displayName: "DeepSeek",
    protocol: "openai",
    baseUrl: "https://api.deepseek.com",
  },
  {
    id: "zai",
    displayName: "z.ai (coding plan)",
    protocol: "openai",
    baseUrl: "https://api.z.ai/api/coding/paas/v4",
  },
  {
    id: DECISION_PROVIDER_ID,
    displayName: "Decision",
    protocol: "decision",
    baseUrl: "http://localhost:11434",
    keyless: true,
  },
  {
    id: GOOGLE_VERTEX_PROVIDER_ID,
    displayName: "Google Vertex",
    protocol: "openai",
    baseUrl: VERTEX_DEFAULT_BASE_URL,
    defaultHeaders: { authorization: "", "x-goog-api-key": "{key}" },
  },
  {
    id: YANDEX_AI_STUDIO_PROVIDER_ID,
    displayName: "Yandex AI Studio",
    protocol: "openai",
    baseUrl: YANDEX_PAYG_BASE_URL,
    defaultHeaders: { authorization: "Api-Key {key}" },
  },
];

/** `registry::is_preset`. The core refuses to delete one: the next load would
    put it back, and a delete that undoes itself lies (§0). */
export function isPreset(id: string): boolean {
  return PRESETS.some((preset) => preset.id === id);
}

function hostOfUrl(url: string): string | null {
  const afterScheme = url.includes("://") ? url.slice(url.indexOf("://") + 3) : url;
  const authority = afterScheme.split(/[/?#]/)[0] ?? "";
  const host = (authority.split("@").pop() ?? "").split(":")[0].trim().replace(/\.+$/, "").toLowerCase();
  return host.includes(".") && !host.includes("{") ? host : null;
}

/** Whether `baseUrl` points to a Google Vertex or Yandex AI Studio host. */
export function isOfficialCloudUrl(baseUrl: string): boolean {
  const host = hostOfUrl(baseUrl);
  if (host === null) return false;
  return (
    host === "aiplatform.googleapis.com" ||
    host === "aiplatform.us.rep.googleapis.com" ||
    host === "aiplatform.eu.rep.googleapis.com" ||
    host.endsWith("-aiplatform.googleapis.com") ||
    host === "ai.api.cloud.yandex.net" ||
    host === "apps.ai.api.cloud.yandex.net"
  );
}

/** `registry::is_official_url`. Whether `baseUrl` points to a built-in official cloud preset host. */
export function isOfficialUrl(baseUrl: string): boolean {
  if (isOfficialCloudUrl(baseUrl)) return true;
  const host = hostOfUrl(baseUrl);
  if (host === null) return false;
  return PRESETS.some((preset) => !preset.keyless && hostOfUrl(preset.baseUrl) === host);
}

/** Whether `baseUrl` points to OpenRouter (`openrouter.ai`). */
export function isOpenRouterUrl(baseUrl: string): boolean {
  const host = hostOfUrl(baseUrl);
  return host === "openrouter.ai" || (host !== null && host.endsWith(".openrouter.ai"));
}

/** Whether a provider id or base URL targets OpenRouter. */
export function isOpenRouter(id: string, baseUrl: string): boolean {
  return id.toLowerCase() === "openrouter" || isOpenRouterUrl(baseUrl);
}

/** `registry::KEY_PLACEHOLDER`. Substituted from the keychain at request time. */
export const KEY_PLACEHOLDER = "{key}";

/** What each shape sends when the spec says nothing (`registry::protocol_headers`). */
function protocolHeaders(protocol: Protocol): Array<[string, string]> {
  switch (protocol) {
    case "anthropic":
      return [
        ["accept", "text/event-stream"],
        ["anthropic-version", "2023-06-01"],
        ["content-type", "application/json"],
        ["x-api-key", KEY_PLACEHOLDER],
      ];
    case "openai":
      return [
        ["accept", "text/event-stream"],
        ["authorization", `Bearer ${KEY_PLACEHOLDER}`],
        ["content-type", "application/json"],
      ];
    case "decision":
      return [
        ["accept", "application/json"],
        ["authorization", `Bearer ${KEY_PLACEHOLDER}`],
        ["content-type", "application/json"],
      ];
  }
}

/** Whether a provider uses a subscription/OAuth plan instead of an API key. */
export function isSubscriptionProvider(provider: Pick<ProviderSpec, "id"> | string): boolean {
  const id = typeof provider === "string" ? provider : provider.id;
  return PRESETS.some((preset) => preset.subscription && preset.id === id);
}

/** Whether a provider is the ChatGPT subscription (OAuth plan usage) preset. */
export function isChatGptSubscription(id: string): boolean {
  return id === CHATGPT_PROVIDER_ID;
}

/** Whether a provider belongs to the Cloud platforms group. */
export function isCloudPlatformProvider(
  provider: Pick<ProviderSpec, "id"> | string,
): boolean {
  const id = typeof provider === "string" ? provider : provider.id;
  return id === GOOGLE_VERTEX_PROVIDER_ID || id === YANDEX_AI_STUDIO_PROVIDER_ID;
}

/** Builds a Google Vertex OpenAI-compatible base URL (already includes `/v1`). */
export function buildVertexBaseUrl(projectId: string, location: string): string {
  const project = projectId.trim() || VERTEX_PROJECT_PLACEHOLDER;
  const loc = location.trim().toLowerCase() || "global";
  const host =
    loc === "global"
      ? "aiplatform.googleapis.com"
      : loc === "us"
        ? "aiplatform.us.rep.googleapis.com"
        : loc === "eu"
          ? "aiplatform.eu.rep.googleapis.com"
          : `${loc}-aiplatform.googleapis.com`;
  return `https://${host}/v1/projects/${project}/locations/${loc}/endpoints/openapi`;
}

/** Extracts `{ projectId, location }` from a Google Vertex OpenAI-compatible base URL. */
export function parseVertexBaseUrl(baseUrl: string): { projectId: string; location: string } {
  const match = baseUrl.match(/\/projects\/([^/]+)\/locations\/([^/]+)/i);
  const rawProject = match?.[1] ?? "";
  const rawLocation = match?.[2] ?? "global";
  return {
    projectId: rawProject === VERTEX_PROJECT_PLACEHOLDER ? "" : rawProject,
    location: rawLocation.toLowerCase() || "global",
  };
}

/** Detects Vertex auth mode from provider headers (case-insensitive). */
export function detectVertexAuthMode(
  headers: ReadonlyArray<{ name: string; value: string }>,
): VertexAuthMode {
  const auth = headers.find((h) => h.name.trim().toLowerCase() === "authorization")?.value ?? "";
  return auth.trim().toLowerCase().startsWith("bearer ") ? "oauth_token" : "api_key";
}

/** Applies Vertex auth headers while preserving unrelated custom headers. */
export function applyVertexAuthHeaders(
  headers: ReadonlyArray<{ name: string; value: string }>,
  mode: VertexAuthMode,
): Array<{ name: string; value: string }> {
  const rest = headers.filter((h) => {
    const lower = h.name.trim().toLowerCase();
    return lower !== "authorization" && lower !== "x-goog-api-key";
  });
  if (mode === "oauth_token") {
    return [...rest, { name: "authorization", value: `Bearer ${KEY_PLACEHOLDER}` }];
  }
  return [
    ...rest,
    { name: "authorization", value: "" },
    { name: "x-goog-api-key", value: KEY_PLACEHOLDER },
  ];
}

/** Builds a Yandex AI Studio base URL (already includes `/v1`). */
export function buildYandexBaseUrl(billing: YandexBillingMode): string {
  return billing === "subscription" ? YANDEX_SUBSCRIPTION_BASE_URL : YANDEX_PAYG_BASE_URL;
}

/** Detects Yandex billing endpoint variant from its base URL. */
export function detectYandexBilling(baseUrl: string): YandexBillingMode {
  return hostOfUrl(baseUrl) === "apps.ai.api.cloud.yandex.net" ? "subscription" : "payg";
}

/** Detects Yandex auth mode from provider headers (case-insensitive). */
export function detectYandexAuthMode(
  headers: ReadonlyArray<{ name: string; value: string }>,
): YandexAuthMode {
  const auth = headers.find((h) => h.name.trim().toLowerCase() === "authorization")?.value ?? "";
  return auth.trim().toLowerCase().startsWith("bearer ") ? "iam_token" : "api_key";
}

/** Extracts the Yandex `OpenAI-Project` folder ID from headers (case-insensitive). */
export function extractYandexFolderId(
  headers: ReadonlyArray<{ name: string; value: string }>,
): string {
  return headers.find((h) => h.name.trim().toLowerCase() === "openai-project")?.value ?? "";
}

/** Applies Yandex auth and `OpenAI-Project` headers while preserving unrelated headers. */
export function applyYandexHeaders(
  headers: ReadonlyArray<{ name: string; value: string }>,
  mode: YandexAuthMode,
  folderId: string,
): Array<{ name: string; value: string }> {
  const rest = headers.filter((h) => {
    const lower = h.name.trim().toLowerCase();
    return lower !== "authorization" && lower !== "openai-project";
  });
  const next = [
    ...rest,
    {
      name: "authorization",
      value: mode === "iam_token" ? `Bearer ${KEY_PLACEHOLDER}` : `Api-Key ${KEY_PLACEHOLDER}`,
    },
  ];
  const folder = folderId.trim();
  if (folder !== "") {
    next.push({ name: "OpenAI-Project", value: folder });
  }
  return next;
}

/** Whether a provider is dedicated to Decision (System One) models. */
export function isDecisionProvider(spec: Pick<ProviderSpec, "id" | "protocol">): boolean {
  return spec.protocol === "decision" || spec.id === DECISION_PROVIDER_ID;
}

/** Whether a model is a Decision (System One) scoring model rather than a chat LLM. */
export function isDecisionModel(model: Pick<ModelInfo, "providerId" | "decision">): boolean {
  return Boolean(model.decision) || model.providerId === DECISION_PROVIDER_ID;
}

/**
 * Protocol defaults first, the spec's own over them — the same merge as
 * `ProviderSpec::all_headers`. Overriding a default with an empty value is
 * legitimate: that is how a local gateway drops `authorization` entirely.
 */
export function mergedHeaders(
  protocol: Protocol,
  headers: Array<readonly [string, string]>,
): Array<[string, string]> {
  const merged = new Map<string, string>(protocolHeaders(protocol));
  for (const [name, value] of headers) {
    if (name) merged.set(name.toLowerCase(), value);
  }
  return [...merged];
}

/**
 * `ProviderSpec::needs_key`: does any outgoing header ask for the key?
 * A provider that never mentions `{key}` needs no key, and the interface must
 * not demand one (§10).
 */
export function needsKey(
  protocol: Protocol,
  headers: Array<readonly [string, string]>,
): boolean {
  return mergedHeaders(protocol, headers).some(([, value]) =>
    value.includes(KEY_PLACEHOLDER),
  );
}
