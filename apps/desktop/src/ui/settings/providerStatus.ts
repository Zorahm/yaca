import type { ProviderSpec } from "../../core/client";
import type { ProviderPoll } from "../../core/bindings/ProviderPoll";
import {
  GOOGLE_VERTEX_PROVIDER_ID,
  YANDEX_AI_STUDIO_PROVIDER_ID,
} from "../../core/provider";
import { locale, t } from "../../i18n";
import type { KeyState } from "./provider";

export type ProviderStatus = "ready" | "missing_key" | "unasked" | "error" | "asking" | "loading" | "unknown" | "empty";

export function providerStatus(spec: ProviderSpec, key: KeyState, poll: ProviderPoll | undefined, asking = false, error?: string): ProviderStatus {
  if (asking) return "asking";
  if (key.kind === "loading") return "loading";
  if (key.kind === "none") return "missing_key";
  if (key.kind === "unknown") return "unknown";
  if (error || poll?.error) return "error";
  if (poll && spec.models.length === 0) return "empty";
  return spec.models.length > 0 ? "ready" : "unasked";
}

export const STATUS_ORDER: Record<ProviderStatus, number> = {
  error: 0, empty: 1, ready: 2, asking: 3, unasked: 4, missing_key: 5, unknown: 6, loading: 7,
};

export function providerAddress(baseUrl: string): { host: string; local: boolean } {
  try {
    const url = new URL(baseUrl);
    const hostname = url.hostname.toLowerCase().replace(/\.$/, "");
    return {
      host: url.host,
      local: hostname === "localhost" || hostname.endsWith(".localhost") || hostname === "[::1]" || /^127\./.test(hostname),
    };
  } catch {
    return { host: baseUrl.replace(/^https?:\/\//i, ""), local: false };
  }
}

export function pollErrorLabel(error: string): string {
  if (/\b401\b/.test(error)) return t("prov.status_unauthorized");
  if (/\b403\b/.test(error)) return t("prov.status_forbidden");
  if (/\b404\b/.test(error)) return t("prov.status_not_found");
  if (/network:|timed?\s*out|timeout|connection|connect error/i.test(error)) return t("prov.status_offline");
  return t("prov.status_error");
}

/** Provider-specific troubleshooting hint for common cloud HTTP failures. */
export function pollErrorHint(error: string, providerId?: string): string | null {
  if (providerId === GOOGLE_VERTEX_PROVIDER_ID) {
    if (/\b401\b/.test(error) || /API_KEY_SERVICE_BLOCKED/i.test(error)) {
      return t("prov.hint_vertex_401");
    }
    if (/\b403\b/.test(error)) return t("prov.hint_vertex_403");
    if (/\b404\b/.test(error)) return t("prov.hint_vertex_404");
  }
  if (providerId === YANDEX_AI_STUDIO_PROVIDER_ID) {
    if (/\b401\b/.test(error)) return t("prov.hint_yandex_401");
    if (/\b403\b/.test(error)) return t("prov.hint_yandex_403");
    if (/\b404\b/.test(error)) return t("prov.hint_yandex_404");
  }
  return null;
}

export function pollAge(checkedAt: number, now: number): string {
  const minutes = Math.max(0, Math.floor((now - checkedAt) / 60_000));
  const format = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  if (minutes === 0) return t("prov.checked_now");
  if (minutes < 60) return format.format(-minutes, "minute");
  if (minutes < 1440) return format.format(-Math.floor(minutes / 60), "hour");
  return format.format(-Math.floor(minutes / 1440), "day");
}
