import { Plus } from "@phosphor-icons/react";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import { useEffect, useRef, useState } from "react";
import {
  addMarketplace,
  refreshMarketplace,
  removeMarketplace,
  type MarketplaceSummary,
} from "../../core/client";
import { locale, t, type Key } from "../../i18n";
import { PluginChip, PluginConfirm, PluginMenu, PluginOriginal } from "./PluginParts";
import {
  compactPluginPath,
  marketplaceSourceTarget,
  showMarketplaceSource,
} from "./pluginPresentation";

const ORIGIN: Record<MarketplaceSummary["origin"], Key> = {
  builtin: "mkt.origin_builtin",
  claudeCode: "mkt.origin_claude",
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
  onChanged,
  onOpenCatalog,
}: {
  list: MarketplaceSummary[];
  onChanged: () => Promise<void>;
  onOpenCatalog: (name: string) => void;
}) {
  const [adding, setAdding] = useState(false);
  const [source, setSource] = useState("");
  const [addingBusy, setAddingBusy] = useState(false);
  const [addError, setAddError] = useState<string | null>(null);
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
    if (busy !== null || addingBusy) return;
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

  const refresh = (name: string) => run(name, () => refreshMarketplace(name));

  const add = async () => {
    if (busy !== null || addingBusy || !source.trim()) return;
    setAddingBusy(true);
    setAddError(null);
    try {
      const added = await addMarketplace(source.trim());
      await onChanged();
      if (!mounted.current) return;
      setSource("");
      setAdding(false);
      setNow(Date.now());
      onOpenCatalog(added.name);
    } catch (e) {
      if (mounted.current) setAddError(String(e));
    } finally {
      if (mounted.current) setAddingBusy(false);
    }
  };

  return (
    <section className="plugin-marketplaces">
      <div className="plugin-section-heading">
        <h2>{t("mkt.title")}</h2>
        <button
          type="button"
          className="btn btn-small"
          aria-expanded={adding}
          onClick={() => {
            setAdding((open) => !open);
            setAddError(null);
          }}
        >
          <Plus size={14} aria-hidden="true" />
          {t("mkt.add_marketplace")}
        </button>
      </div>
      {adding && (
        <form
          className="plugin-add"
          onSubmit={(e) => {
            e.preventDefault();
            void add();
          }}
        >
          <label htmlFor="marketplace-source">{t("mkt.add_placeholder")}</label>
          <div className="plugin-actions">
            <input
              id="marketplace-source"
              className="prov-input prov-input-mono"
              autoFocus
              spellCheck={false}
              value={source}
              onChange={(e) => setSource(e.target.value)}
            />
            <button
              type="submit"
              className="btn btn-small btn-accent"
              disabled={!source.trim() || busy !== null || addingBusy}
            >
              {addingBusy ? t("mkt.loading") : t("mkt.add")}
            </button>
          </div>
          {addError && (
            <div className="set-error" role="alert">
              {addError}
            </div>
          )}
        </form>
      )}
      <div className="plugin-list">
        {list.map((m) => {
          const error = errors[m.name] ?? m.error;
          const target = marketplaceSourceTarget(m.source);
          const sourceLabel = target?.kind === "path" ? compactPluginPath(m.source) : m.source;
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
                <div className="marketplace-status">
                  <PluginChip tone={error ? "error" : undefined}>
                    {error
                      ? t("mkt.failed")
                      : m.fetched
                        ? t("mkt.count", { count: m.plugins ?? 0 })
                        : t("mkt.not_fetched")}
                  </PluginChip>
                  {m.updatedAt !== null && !error && <small>{updatedAt(m.updatedAt, now)}</small>}
                </div>
                <div className="plugin-actions marketplace-actions">
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={busy !== null || addingBusy}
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
                    disabled={busy !== null || addingBusy}
                    items={[
                      { label: t("plug.update_source"), onSelect: () => void refresh(m.name) },
                      {
                        label: t("mkt.open_source"),
                        disabled: target === null,
                        onSelect: () =>
                          void run(m.name, () =>
                            target?.kind === "url"
                              ? openUrl(target.value)
                              : revealItemInDir(target!.value),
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
                  busy={busy !== null || addingBusy}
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
                      await removeMarketplace(m.name);
                      if (mounted.current) setConfirming(null);
                    })
                  }
                />
              )}
            </article>
          );
        })}
      </div>
    </section>
  );
}
