import { ArrowsClockwise, FolderOpen, Plus } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  ignorePluginDuplicates,
  listMarketplaces,
  listPlugins,
  marketplaceCatalog,
  openPluginsFolder,
  preferPluginCopy,
  setPluginEnabled,
  uninstallPlugin,
  updatePlugin,
  type MarketplaceSummary,
  type PluginReport,
} from "../../core/client";
import { t } from "../../i18n";
import { Marketplaces } from "./Marketplaces";
import { PluginCard } from "./PluginCard";
import { PluginCatalog } from "./PluginCatalog";
import { PluginOriginal } from "./PluginParts";
import { SettingsHeader, SettingsTabs } from "./Primitives";
import { compactPluginPath, newerPluginVersion } from "./pluginPresentation";
import "./plugins.css";

export function PluginsSection({
  onNewChat,
  onRegisterEscape,
}: {
  onNewChat?: () => void;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const [report, setReport] = useState<PluginReport | null>(null);
  const [markets, setMarkets] = useState<MarketplaceSummary[]>([]);
  const [versions, setVersions] = useState<Record<string, string>>({});
  const [tab, setTab] = useState<"installed" | "markets">("installed");
  const [catalogName, setCatalogName] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [pendingChat, setPendingChat] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const reloadMarkets = useCallback(async () => {
    const next = await listMarketplaces();
    if (!mounted.current) return;
    setMarkets(next);
    const catalogs = await Promise.allSettled(
      next.filter((m) => m.fetched && !m.error).map((m) => marketplaceCatalog(m.name)),
    );
    if (!mounted.current) return;
    const available: Record<string, string> = {};
    for (const result of catalogs) {
      if (result.status === "fulfilled") {
        for (const entry of result.value) {
          if (entry.version) available[entry.id] = entry.version;
        }
      }
    }
    setVersions(available);
  }, []);

  const reloadPluginsOnly = useCallback(async () => {
    const plugins = await listPlugins();
    if (mounted.current) setReport(plugins);
  }, []);

  const reload = useCallback(async () => {
    const [plugins, marketplaces] = await Promise.allSettled([listPlugins(), reloadMarkets()]);
    if (!mounted.current) return;
    const errs: string[] = [];
    if (plugins.status === "fulfilled") setReport(plugins.value);
    else errs.push(String(plugins.reason));
    if (marketplaces.status === "rejected") errs.push(String(marketplaces.reason));
    setError(errs.length > 0 ? errs.join("\n") : null);
  }, [reloadMarkets]);

  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    if (!pendingChat) return;
    const timer = window.setTimeout(() => setPendingChat(false), 12000);
    return () => window.clearTimeout(timer);
  }, [pendingChat, report]);

  const run = async (id: string, action: () => Promise<boolean | void>, skipReload = false) => {
    if (busy !== null) return;
    setBusy(id);
    setError(null);
    setNotice(null);
    let actionFailed = false;
    try {
      const changed = await action();
      if (mounted.current && changed === true) setPendingChat(true);
    } catch (e) {
      actionFailed = true;
      if (mounted.current) setError(String(e));
    } finally {
      if (!skipReload) {
        try {
          await reload();
        } catch (e) {
          if (mounted.current && !actionFailed) setError(String(e));
        }
      }
      if (mounted.current) setBusy(null);
    }
  };

  const updateOne = async (id: string): Promise<boolean> => {
    const outcome = await updatePlugin(id);
    if (mounted.current) {
      setNotice(
        outcome.changed
          ? t("plug.updated", { id, from: outcome.from, to: outcome.to })
          : t("plug.up_to_date", { id }),
      );
    }
    return outcome.changed;
  };

  if (catalogName !== null) {
    return (
      <PluginCatalog
        name={catalogName}
        onRegisterEscape={onRegisterEscape}
        onInstalled={() => {
          setPendingChat(true);
          void reloadPluginsOnly().catch(() => undefined);
        }}
        onClose={() => setCatalogName(null)}
      />
    );
  }

  const managed = report?.plugins.filter((p) => p.origin === "marketplace") ?? [];

  return (
    <div className="plugins-page">
      <SettingsHeader
        title={t("plug.title")}
        lede={t("plug.lede")}
        actions={
          <div className="plugin-actions">
            {tab === "installed" && (
              <button
                type="button"
                className="btn btn-small btn-accent"
                onClick={() => setTab("markets")}
              >
                <Plus size={14} aria-hidden="true" />
                {t("mkt.install")}
              </button>
            )}
            <button
              type="button"
              className="btn btn-small"
              onClick={() => void run("folder", () => openPluginsFolder(), true)}
              disabled={busy !== null}
            >
              <FolderOpen size={14} aria-hidden="true" />
              {t("plug.folder")}
            </button>
            <button
              type="button"
              className="btn btn-small"
              disabled={busy !== null || managed.length === 0}
              title={t("plug.update_source")}
              onClick={() =>
                void run("all", async () => {
                  const errors: string[] = [];
                  let anyChanged = false;
                  for (const p of managed) {
                    try {
                      if (await updateOne(p.id)) anyChanged = true;
                    } catch (e) {
                      errors.push(`${p.name}: ${String(e)}`);
                    }
                  }
                  if (mounted.current && errors.length < managed.length) {
                    setNotice(t("plug.update_all_done"));
                  }
                  if (errors.length) throw new Error(errors.join("\n"));
                  return anyChanged;
                })
              }
            >
              <ArrowsClockwise size={14} className={busy === "all" ? "spin" : undefined} aria-hidden="true" />
              {t("plug.update_all")}
            </button>
          </div>
        }
      />

      <SettingsTabs
        label={t("plug.title")}
        value={tab}
        onChange={setTab}
        tabs={[
          {
            value: "installed",
            label: t("plug.installed_tab"),
            badge: report?.plugins.length ?? "…",
          },
          {
            value: "markets",
            label: t("mkt.title"),
            badge: markets.length,
          },
        ]}
      />

      {error && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}
      {notice && (
        <div className="set-notice-info" role="status">
          {notice}
        </div>
      )}
      {pendingChat && (
        <div className="plugin-toast" role="status">
          <span>{t("plug.next_chat")}</span>
          {onNewChat && (
            <button type="button" className="btn btn-small" onClick={onNewChat}>
              {t("plug.new_chat")}
            </button>
          )}
          <button type="button" className="set-link" onClick={() => setPendingChat(false)}>
            {t("common.close")}
          </button>
        </div>
      )}

      {tab === "installed" && (
        <div role="tabpanel" aria-label={t("plug.installed_tab")}>
          {report === null && !error && <div className="set-empty">{t("mkt.loading")}</div>}
          {report?.plugins.length === 0 && <div className="set-empty">{t("plug.none")}</div>}
          {!!report?.diagnostics.length && (
            <div className="plugin-errors" role="alert">
              <strong>{t("plug.attention", { count: report.diagnostics.length })}</strong>
              {report.diagnostics.map((d, i) => (
                <div key={`${d.path}-${i}`}>
                  <p>{t("plug.load_failed")}</p>
                  <code title={d.path}>{compactPluginPath(d.path)}</code>
                  <PluginOriginal text={`${d.message}\n${d.path}`} />
                </div>
              ))}
            </div>
          )}
          <div className="plugin-list">
            {report?.plugins.map((p) => (
              <PluginCard
                key={p.id}
                plugin={p}
                busy={busy !== null}
                nextVersion={
                  newerPluginVersion(p.version, versions[p.id] ?? null) ? versions[p.id] : null
                }
                onToggle={(on) =>
                  void run(p.id, async () => {
                    const next = await setPluginEnabled(p.id, on);
                    if (mounted.current) setReport(next);
                    return true;
                  })
                }
                onUpdate={() => void run(p.id, () => updateOne(p.id))}
                onRemove={() =>
                  void run(p.id, async () => {
                    await uninstallPlugin(p.id);
                    return true;
                  })
                }
                onPrefer={(path) =>
                  void run(p.id, async () => {
                    const next = await preferPluginCopy(p.name, path);
                    if (mounted.current) setReport(next);
                    return true;
                  })
                }
                onIgnore={(ignored) =>
                  void run(p.id, async () => {
                    const next = await ignorePluginDuplicates(p.name, ignored);
                    if (mounted.current) setReport(next);
                    return false;
                  })
                }
              />
            ))}
          </div>
        </div>
      )}

      {tab === "markets" && (
        <div role="tabpanel" aria-label={t("mkt.title")}>
          <Marketplaces
            list={markets}
            onChanged={reloadMarkets}
            onOpenCatalog={(name) => setCatalogName(name)}
          />
        </div>
      )}
    </div>
  );
}
