import { Plus } from "@phosphor-icons/react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useRef, useState } from "react";
import {
  refreshMarketplace,
  removeMarketplace,
  revealMarketplaceDir,
  type MarketplaceSummary,
} from "../../core/client";
import { locale, t, tp, type Key } from "../../i18n";
import { PluginChip, PluginConfirm, PluginMenu, PluginOriginal } from "./PluginParts";
import {
  compactPluginPath,
  marketplaceSourceTarget,
  showMarketplaceSource,
} from "./pluginPresentation";
import { SettingsSection } from "./Primitives";

const ORIGIN: Record<MarketplaceSummary["origin"], Key> = {
  builtin: "mkt.origin_builtin",
  claudeCode: "mkt.origin_claude",
  project: "mkt.origin_project",
  own: "mkt.origin_own",
};

function updatedAt(time: number, now: number): string {
  const minutes = Math.max(0, Math.round((now / 1000 - time) / 60));
  const relative = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  const text =
    minutes < 60
      ? relative.format(-minutes, "minute")
      : minutes < 1410
        ? relative.format(-Math.round(minutes / 60), "hour")
        : relative.format(-Math.max(1, Math.round(minutes / 1440)), "day");
  return t("mkt.updated_at", { time: text });
}

export function Marketplaces({
  list,
  project,
  onChanged,
  onOpenCatalog,
  onAdd,
}: {
  list: MarketplaceSummary[];
  project?: string | null;
  onChanged: () => Promise<void>;
  onOpenCatalog: (name: string) => void;
  onAdd: () => void;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [now, setNow] = useState(Date.now());
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    const timer = window.setInterval(() => setNow(Date.now()), 60000);
    return () => {
      mounted.current = false;
      window.clearInterval(timer);
    };
  }, []);

  const run = async (name: string, action: () => Promise<unknown>) => {
    if (busy !== null) return;
    setBusy(name);
    setErrors((prev) => {
      const next = { ...prev };
      delete next[name];
      return next;
    });
    try {
      await action();
      await onChanged();
      if (mounted.current) setNow(Date.now());
    } catch (e) {
      if (mounted.current) setErrors((prev) => ({ ...prev, [name]: String(e) }));
    } finally {
      if (mounted.current) setBusy(null);
    }
  };

  const refresh = (name: string) => run(name, () => refreshMarketplace(name, project));

  return (
    <SettingsSection
      title={`${t("mkt.title")} · ${list.length}`}
      action={
        <button type="button" className="btn btn-small" onClick={onAdd}>
          <Plus size={14} aria-hidden="true" />
          {t("mkt.add_marketplace")}
        </button>
      }
      className="plugin-marketplaces"
    >
      <div className="plugin-list">
        {list.map((m) => {
          const error = errors[m.name] ?? m.error;
          const target = marketplaceSourceTarget(m.source);
          const sourceLabel = target?.kind === "path" ? compactPluginPath(m.source) : m.source;
          const statusText = error
            ? t("mkt.failed")
            : m.fetched
              ? [tp("mkt.count", m.plugins ?? 0), m.updatedAt !== null ? updatedAt(m.updatedAt, now) : null]
                  .filter(Boolean)
                  .join(" · ")
              : t("mkt.not_fetched");
          return (
            <article
              className="plugin-card marketplace-card"
              key={m.name}
              aria-label={m.name}
              aria-busy={busy === m.name}
            >
              <div className="marketplace-row">
                <div className="marketplace-info">
                  <div className="plugin-identity">
                    <h3>{m.name}</h3>
                    <PluginChip>{t(ORIGIN[m.origin])}</PluginChip>
                  </div>
                  {showMarketplaceSource(m.name, m.source) && (
                    <code className="marketplace-source" title={m.source}>
                      {sourceLabel}
                    </code>
                  )}
                </div>
                <div className="marketplace-status" data-state={error ? "error" : m.fetched ? "ready" : "idle"}>
                  {error && <span className="marketplace-status-dot" aria-hidden="true" />}
                  <span>{statusText}</span>
                </div>
                <div className="plugin-actions marketplace-actions">
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={busy !== null}
                    onClick={() =>
                      error || !m.fetched ? void refresh(m.name) : onOpenCatalog(m.name)
                    }
                  >
                    {busy === m.name
                      ? t("mkt.loading")
                      : error
                        ? t("mkt.retry")
                        : m.fetched
                          ? t("mkt.open")
                          : t("mkt.fetch")}
                  </button>
                  <PluginMenu
                    label={t("plug.actions", { name: m.name })}
                    disabled={busy !== null}
                    items={[
                      { label: t("plug.update_source"), onSelect: () => void refresh(m.name) },
                      {
                        label: t("mkt.open_source"),
                        disabled: target === null,
                        onSelect: () =>
                          void run(m.name, () =>
                            target?.kind === "url"
                              ? openUrl(target.value)
                              : revealMarketplaceDir(m.name, project),
                          ),
                      },
                      {
                        label: t(m.origin === "builtin" ? "mkt.hide" : "mkt.remove"),
                        onSelect: () => setConfirming(m.name),
                      },
                    ]}
                  />
                </div>
              </div>
              {error && (
                <div className="plugin-market-error">
                  <PluginOriginal text={error} />
                </div>
              )}
              {confirming === m.name && (
                <PluginConfirm
                  busy={busy !== null}
                  label={t(m.origin === "builtin" ? "mkt.hide" : "mkt.remove")}
                  text={t(
                    m.origin === "claudeCode"
                      ? "mkt.remove_claude_question"
                      : "mkt.remove_question",
                    { name: m.name },
                  )}
                  onCancel={() => setConfirming(null)}
                  onConfirm={() =>
                    void run(m.name, async () => {
                      await removeMarketplace(m.name, project);
                      if (mounted.current) setConfirming(null);
                    })
                  }
                />
              )}
            </article>
          );
        })}
      </div>
    </SettingsSection>
  );
}
