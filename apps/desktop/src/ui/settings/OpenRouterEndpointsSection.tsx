/**
 * Per-model OpenRouter inference provider picker inside an expanded ModelRow.
 *
 * Lazily fetches `GET /api/v1/models/{author}/{slug}/endpoints` via Tauri only
 * when mounted (i.e. when the user expands the model card), caches results in
 * memory for 8 minutes, and syncs a pinned endpoint's pricing and context limit
 * without overwriting manual overrides.
 */

import { ArrowClockwise, Check, Warning } from "@phosphor-icons/react";
import { useCallback, useEffect, useMemo, useState } from "react";

import {
  providers,
  type OpenRouterEndpoint,
  type OpenRouterModelRouting,
  type OpenRouterRouting,
} from "../../core/client";
import { t } from "../../i18n";
import { tokens } from "../format";
import {
  applyOpenRouterEndpoint,
  findIgnoredConflicts,
  formatPrice,
  normalizeOpenRouterModelRouting,
  type ProviderModelItem,
} from "./provider";

const CACHE_TTL_MS = 8 * 60 * 1000;

interface CacheEntry {
  fetchedAt: number;
  endpoints: OpenRouterEndpoint[];
}

const endpointCache = new Map<string, CacheEntry>();

function readCache(modelId: string): OpenRouterEndpoint[] | null {
  const entry = endpointCache.get(modelId);
  if (!entry) return null;
  if (Date.now() - entry.fetchedAt > CACHE_TTL_MS) {
    endpointCache.delete(modelId);
    return null;
  }
  return entry.endpoints;
}

export function clearOpenRouterEndpointCache(): void {
  endpointCache.clear();
}

export function OpenRouterEndpointsSection({
  model,
  globalRouting,
  onUpdate,
}: {
  model: ProviderModelItem;
  globalRouting?: OpenRouterRouting;
  onUpdate: (updated: ProviderModelItem) => void;
}) {
  const [endpoints, setEndpoints] = useState<OpenRouterEndpoint[] | null>(() =>
    readCache(model.id),
  );
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(
    async (forceRefresh: boolean) => {
      if (!forceRefresh) {
        const cached = readCache(model.id);
        if (cached !== null) {
          setEndpoints(cached);
          setError(null);
          return;
        }
      }
      setLoading(true);
      setError(null);
      try {
        const list = await providers.openrouterEndpoints(model.id, forceRefresh);
        endpointCache.set(model.id, { fetchedAt: Date.now(), endpoints: list });
        setEndpoints(list);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setLoading(false);
      }
    },
    [model.id],
  );

  useEffect(() => {
    void load(false);
  }, [load]);

  const routing = model.openrouterRouting;
  const selected = routing?.providers ?? [];
  const allowFallbacks = routing?.allowFallbacks !== false;

  const conflicts = useMemo(
    () => findIgnoredConflicts(selected, globalRouting?.ignore),
    [selected, globalRouting?.ignore],
  );

  const setRouting = (nextRouting: OpenRouterModelRouting | undefined, syncEndpoint?: OpenRouterEndpoint) => {
    const normalized = normalizeOpenRouterModelRouting(nextRouting);
    let updated: ProviderModelItem = {
      ...model,
      openrouterRouting: normalized,
    };
    if (syncEndpoint) {
      updated = applyOpenRouterEndpoint(updated, syncEndpoint);
    }
    onUpdate(updated);
  };

  const toggleProvider = (endpoint: OpenRouterEndpoint) => {
    const slug = endpoint.tag || endpoint.providerName;
    const key = slug.toLowerCase();
    const exists = selected.some((s) => s.toLowerCase() === key);
    const nextProviders = exists
      ? selected.filter((s) => s.toLowerCase() !== key)
      : [...selected, slug];

    if (nextProviders.length === 0) {
      setRouting(undefined);
      return;
    }

    const primarySlug = nextProviders[0].toLowerCase();
    const primaryEndpoint =
      endpoints?.find(
        (ep) =>
          (ep.tag || ep.providerName).toLowerCase() === primarySlug ||
          ep.providerName.toLowerCase() === primarySlug,
      ) ?? (exists ? undefined : endpoint);

    setRouting(
      {
        providers: nextProviders,
        allowFallbacks,
      },
      primaryEndpoint,
    );
  };

  const formatEndpointPrice = (ep: OpenRouterEndpoint): string => {
    if (!ep.pricing) return t("prov.or_price_unknown");
    if (ep.pricing.input === 0 && ep.pricing.output === 0) {
      return t("prov.price_free");
    }
    return `$${formatPrice(ep.pricing.input)} / $${formatPrice(ep.pricing.output)}`;
  };

  return (
    <div className="prov-or-section">
      <div className="prov-or-head">
        <span className="prov-expanded-label">{t("prov.or_inference_provider")}</span>
        <button
          type="button"
          className="btn btn-small prov-or-refresh"
          disabled={loading}
          onClick={() => void load(true)}
          title={t("prov.or_refresh_endpoints")}
        >
          <ArrowClockwise
            size={12}
            className={loading ? "spin" : undefined}
            aria-hidden="true"
          />
          <span>{t("prov.or_refresh_endpoints")}</span>
        </button>
      </div>

      <div className="prov-or-options" role="group" aria-label={t("prov.or_inference_provider")}>
        <button
          type="button"
          className={`prov-or-option prov-or-option-auto ${selected.length === 0 ? "selected" : ""}`}
          aria-pressed={selected.length === 0}
          onClick={() => setRouting(undefined)}
        >
          <span className="prov-or-check" aria-hidden="true">
            {selected.length === 0 && <Check size={11} weight="bold" />}
          </span>
          <span className="prov-or-name">{t("prov.or_provider_auto")}</span>
        </button>

        {loading && endpoints === null && (
          <div className="prov-or-status">{t("prov.or_endpoints_loading")}</div>
        )}

        {error && (
          <div className="prov-or-error" role="alert">
            {t("prov.or_endpoints_error", { error })}
          </div>
        )}

        {!loading && !error && endpoints !== null && endpoints.length === 0 && (
          <div className="prov-or-status">{t("prov.or_endpoints_empty")}</div>
        )}

        {endpoints &&
          endpoints.map((ep, idx) => {
            const slug = ep.tag || ep.providerName;
            const orderIdx = selected.findIndex((s) => s.toLowerCase() === slug.toLowerCase());
            const isSelected = orderIdx !== -1;
            const isIgnored = (globalRouting?.ignore ?? []).some(
              (ig) => ig.trim().toLowerCase() === slug.toLowerCase(),
            );
            return (
              <button
                key={`${slug}-${ep.quantization ?? ""}-${idx}`}
                type="button"
                className={`prov-or-option ${isSelected ? "selected" : ""}`}
                aria-pressed={isSelected}
                onClick={() => toggleProvider(ep)}
              >
                <span className="prov-or-check" aria-hidden="true">
                  {isSelected ? (
                    selected.length > 1 ? (
                      <span className="prov-or-order">{orderIdx + 1}</span>
                    ) : (
                      <Check size={11} weight="bold" />
                    )
                  ) : null}
                </span>
                <span className="prov-or-main">
                  <span className="prov-or-name">{ep.providerName}</span>
                  {ep.quantization && (
                    <span className="prov-or-badge">{ep.quantization}</span>
                  )}
                  {isIgnored && (
                    <span className="prov-or-badge prov-or-badge-warn">
                      {t("prov.or_badge_ignored")}
                    </span>
                  )}
                </span>
                <span className="prov-or-metrics">
                  <span className="prov-or-price">{formatEndpointPrice(ep)}</span>
                  {ep.contextLength !== undefined && ep.contextLength > 0 && (
                    <span className="prov-or-ctx">{tokens(ep.contextLength)}</span>
                  )}
                </span>
              </button>
            );
          })}
      </div>

      {selected.length > 0 && (
        <div className="prov-or-controls">
          <label className="prov-check-label">
            <input
              type="checkbox"
              checked={allowFallbacks}
              onChange={(e) =>
                setRouting({
                  providers: selected,
                  allowFallbacks: e.target.checked,
                })
              }
            />
            <span>{t("prov.or_allow_fallbacks")}</span>
          </label>
          <span className="prov-hint">
            {t(allowFallbacks ? "prov.or_fallbacks_on_hint" : "prov.or_fallbacks_off_hint")}
          </span>
        </div>
      )}

      {conflicts.length > 0 && (
        <div className="prov-or-conflict" role="status">
          <Warning size={13} aria-hidden="true" />
          <span>{t("prov.or_ignore_conflict", { providers: conflicts.join(", ") })}</span>
        </div>
      )}
    </div>
  );
}
