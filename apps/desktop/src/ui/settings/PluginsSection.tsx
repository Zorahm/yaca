import { ArrowsClockwise, FolderOpen, Plus } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  discoverCatalog,
  ignorePluginDuplicates,
  listInstalledSkills,
  listMarketplaces,
  listPlugins,
  openPluginsFolder,
  preferPluginCopy,
  refreshMarketplace,
  removeInstalledSkill,
  setPluginEnabled,
  uninstallPlugin,
  updateInstalledSkill,
  updatePlugin,
  type CatalogEntry,
  type InstalledSkillSummary,
  type MarketplaceSummary,
  type PluginReport,
  type PluginSummary,
} from "../../core/client";
import { t, tp } from "../../i18n";
import { InspectorDrawer, SkillDocBody } from "./InspectorDrawer";
import { Marketplaces } from "./Marketplaces";
import { PLUGIN_ORIGIN_LABEL, PluginCard } from "./PluginCard";
import { PluginDiscover } from "./PluginDiscover";
import {
  PluginAvatar,
  PluginChip,
  PluginConfirm,
  PluginContentsView,
  PluginManifestStats,
  PluginMenu,
  PluginOriginal,
} from "./PluginParts";
import { PluginQuickInstall, type PendingInspect } from "./PluginQuickInstall";
import { compactPluginPath, isOfficialUnfetchedMarketplace, newerPluginVersion } from "./pluginPresentation";
import { SettingsHeader, SettingsSection, SettingsTabs } from "./Primitives";
import "./plugins.css";

type InspectorTarget =
  | { kind: "plugin-skill"; plugin: PluginSummary; skill: string }
  | { kind: "plugin-details"; plugin: PluginSummary }
  | { kind: "installed-skill"; skill: InstalledSkillSummary };

function InstalledSkillCard({
  skill,
  busy,
  onInspect,
  onUpdate,
  onRemove,
}: {
  skill: InstalledSkillSummary;
  busy: boolean;
  onInspect: () => void;
  onUpdate: () => void;
  onRemove: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const meta = [t(skill.scope === "project" ? "plug.scope_project" : "plug.scope_user"), skill.source]
    .filter(Boolean)
    .join(" · ");
  return (
    <article className="plugin-card" aria-label={skill.name}>
      <div className="plugin-card-header">
        <div className="plugin-card-main">
          <PluginAvatar name={skill.name} category="productivity" />
          <div className="plugin-card-title-block">
            <div className="plugin-identity">
              <button type="button" className="plugin-title-btn" onClick={onInspect}>
                {skill.name}
              </button>
              {skill.scope === "project" && (
                <PluginChip tone="accent">{t("plug.scope_project")}</PluginChip>
              )}
            </div>
            <div className="plugin-meta-line">{meta}</div>
          </div>
        </div>
        <PluginMenu
          label={t("plug.actions", { name: skill.name })}
          disabled={busy}
          items={[
            { label: t("plug.details"), onSelect: onInspect },
            { label: t("plug.update_source"), onSelect: onUpdate },
            { label: t("plug.remove"), onSelect: () => setConfirming(true) },
          ]}
        />
      </div>
      {skill.description && <p className="plugin-card-desc">{skill.description}</p>}
      {confirming && (
        <PluginConfirm
          text={t("plug.skill_remove_question", { name: skill.name })}
          busy={busy}
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            onRemove();
          }}
        />
      )}
    </article>
  );
}

export function PluginsSection({
  project = null,
  onNewChat,
}: {
  project?: string | null;
  onNewChat?: () => void;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const [report, setReport] = useState<PluginReport | null>(null);
  const [installedSkills, setInstalledSkills] = useState<InstalledSkillSummary[]>([]);
  const [markets, setMarkets] = useState<MarketplaceSummary[]>([]);
  const [discoverEntries, setDiscoverEntries] = useState<CatalogEntry[]>([]);
  const [versions, setVersions] = useState<Record<string, string>>({});
  const [tab, setTab] = useState<"installed" | "discover" | "markets">("installed");
  const [discoverMarket, setDiscoverMarket] = useState<string>("all");
  const [installOpen, setInstallOpen] = useState(false);
  const [pendingInspect, setPendingInspect] = useState<PendingInspect | null>(null);
  const [inspector, setInspector] = useState<InspectorTarget | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [pendingChat, setPendingChat] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const mounted = useRef(true);
  const inspectSeq = useRef(0);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const reloadMarkets = useCallback(async () => {
    const [next, allCatalog] = await Promise.all([
      listMarketplaces(project),
      discoverCatalog(project),
    ]);
    if (!mounted.current) return;
    setMarkets(next);
    setDiscoverEntries(allCatalog);
    const available: Record<string, string> = {};
    for (const entry of allCatalog) {
      if (entry.version) available[entry.id] = entry.version;
    }
    setVersions(available);
  }, [project]);

  const reloadInstalled = useCallback(async () => {
    const [plugins, skills] = await Promise.all([
      listPlugins(project),
      listInstalledSkills(project),
    ]);
    if (!mounted.current) return;
    setReport(plugins);
    setInstalledSkills(skills);
  }, [project]);

  const reload = useCallback(async () => {
    const [installedRes, marketsRes] = await Promise.allSettled([
      reloadInstalled(),
      reloadMarkets(),
    ]);
    if (!mounted.current) return;
    const errs: string[] = [];
    if (installedRes.status === "rejected") errs.push(String(installedRes.reason));
    if (marketsRes.status === "rejected") errs.push(String(marketsRes.reason));
    setError(errs.length > 0 ? errs.join("\n") : null);
  }, [reloadInstalled, reloadMarkets]);

  useEffect(() => {
    void reload();
  }, [reload]);

  useEffect(() => {
    if (!pendingChat) return;
    const timer = window.setTimeout(() => setPendingChat(false), 12000);
    return () => window.clearTimeout(timer);
  }, [pendingChat, report, installedSkills]);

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

  const updateSkillOne = async (skill: InstalledSkillSummary): Promise<boolean> => {
    const outcome = await updateInstalledSkill(skill.name, skill.scope, project);
    if (mounted.current) {
      setNotice(
        outcome.changed
          ? t("plug.skill_updated", { name: skill.name })
          : t("plug.skill_up_to_date", { name: skill.name }),
      );
    }
    return outcome.changed;
  };

  const triggerInspect = (raw: string) => {
    inspectSeq.current += 1;
    setPendingInspect({ id: inspectSeq.current, raw });
    setInstallOpen(true);
  };

  const managedPlugins = report?.plugins.filter((p) => p.origin === "marketplace") ?? [];
  const totalManaged = managedPlugins.length + installedSkills.length;
  const installedCount = (report?.plugins.length ?? 0) + installedSkills.length;
  const liveInspectorPlugin =
    inspector?.kind === "plugin-details" || inspector?.kind === "plugin-skill"
      ? (report?.plugins.find((p) => p.id === inspector.plugin.id) ?? inspector.plugin)
      : null;

  return (
    <div className="plugins-page">
      <SettingsHeader
        title={t("plug.title")}
        lede={t("plug.lede")}
        actions={
          <div className="providers-toolbar plugin-header-actions">
            <button
              type="button"
              className="btn btn-small plugin-icon-btn"
              title={t("plug.folder")}
              aria-label={t("plug.folder")}
              onClick={() => void run("folder", () => openPluginsFolder(), true)}
              disabled={busy !== null}
            >
              <FolderOpen size={15} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="btn btn-small"
              disabled={busy !== null || totalManaged === 0}
              title={t("plug.update_source")}
              onClick={() =>
                void run("all", async () => {
                  const errors: string[] = [];
                  let anyChanged = false;
                  for (const p of managedPlugins) {
                    try {
                      if (await updateOne(p.id)) anyChanged = true;
                    } catch (e) {
                      errors.push(`${p.name}: ${String(e)}`);
                    }
                  }
                  for (const s of installedSkills) {
                    try {
                      if (await updateSkillOne(s)) anyChanged = true;
                    } catch (e) {
                      errors.push(`${s.name}: ${String(e)}`);
                    }
                  }
                  if (mounted.current && errors.length < totalManaged) {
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
            <button
              type="button"
              className="btn btn-small btn-accent"
              onClick={() => setInstallOpen(true)}
            >
              <Plus size={14} aria-hidden="true" />
              {t("mkt.install")}
            </button>
          </div>
        }
      />

      <SettingsTabs
        label={t("plug.title")}
        value={tab}
        onChange={setTab}
        className="plugin-tabs"
        tabs={[
          {
            value: "installed",
            label: t("plug.installed_tab"),
            badge: report === null ? "…" : installedCount,
          },
          {
            value: "discover",
            label: t("plug.discover_tab"),
            badge: discoverEntries.length > 0 ? discoverEntries.length : undefined,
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
          {report?.plugins.length === 0 && installedSkills.length === 0 && (
            <div className="set-empty">{t("plug.none")}</div>
          )}
          {!!report?.diagnostics.length && (
            <div className="plugin-errors" role="alert">
              <strong>{tp("plug.attention", report.diagnostics.length)}</strong>
              {report.diagnostics.map((d, i) => (
                <div key={`${d.path}-${i}`}>
                  <p>{t("plug.load_failed")}</p>
                  <code title={d.path}>{compactPluginPath(d.path)}</code>
                  <PluginOriginal text={`${d.message}\n${d.path}`} />
                </div>
              ))}
            </div>
          )}
          {!!report?.plugins.length && (
            <SettingsSection title={`${t("plug.plugins_section")} · ${report.plugins.length}`}>
              <div className="plugin-list">
                {report.plugins.map((p) => (
                  <PluginCard
                    key={p.id}
                    plugin={p}
                    busy={busy !== null}
                    nextVersion={
                      newerPluginVersion(p.version, versions[p.id] ?? null) ? versions[p.id] : null
                    }
                    onToggle={(on) =>
                      void run(p.id, async () => {
                        const next = await setPluginEnabled(p.id, on, project);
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
                    onInspectSkill={(skill) =>
                      setInspector({ kind: "plugin-skill", plugin: p, skill })
                    }
                    onInspectDetails={() =>
                      setInspector({ kind: "plugin-details", plugin: p })
                    }
                  />
                ))}
              </div>
            </SettingsSection>
          )}

          {installedSkills.length > 0 && (
            <SettingsSection title={`${t("plug.skills_section")} · ${installedSkills.length}`}>
              <div className="plugin-list">
                {installedSkills.map((skill) => (
                  <InstalledSkillCard
                    key={`${skill.scope}:${skill.name}`}
                    skill={skill}
                    busy={busy !== null}
                    onInspect={() => setInspector({ kind: "installed-skill", skill })}
                    onUpdate={() => void run(`skill:${skill.name}`, () => updateSkillOne(skill))}
                    onRemove={() =>
                      void run(`skill:${skill.name}`, async () => {
                        await removeInstalledSkill(skill.name, skill.scope, project);
                        return true;
                      })
                    }
                  />
                ))}
              </div>
            </SettingsSection>
          )}
        </div>
      )}

      {tab === "discover" && (
        <div role="tabpanel" aria-label={t("plug.discover_tab")}>
          <PluginDiscover
            entries={discoverEntries}
            markets={markets}
            selectedMarket={discoverMarket}
            onSelectMarket={setDiscoverMarket}
            onRefreshMarket={(name) => {
              void run(`refresh:${name}`, async () => {
                await refreshMarketplace(name, project);
              });
            }}
            project={project}
            busy={busy !== null}
            onInspectRaw={triggerInspect}
            onInstalled={() => {
              setPendingChat(true);
              void reload().catch(() => undefined);
            }}
            onLoadOfficial={() => {
              const builtin = markets.find(isOfficialUnfetchedMarketplace);
              if (!builtin) return;
              void run(`load:${builtin.name}`, async () => {
                await refreshMarketplace(builtin.name, project);
              });
            }}
          />
        </div>
      )}

      {tab === "markets" && (
        <div role="tabpanel" aria-label={t("mkt.title")}>
          <Marketplaces
            list={markets}
            project={project}
            onChanged={reloadMarkets}
            onOpenCatalog={(name) => {
              setDiscoverMarket(name);
              setTab("discover");
            }}
            onAdd={() => setInstallOpen(true)}
          />
        </div>
      )}

      <PluginQuickInstall
        open={installOpen}
        onOpenChange={setInstallOpen}
        project={project}
        pending={pendingInspect}
        onPluginInstalled={() => {
          setPendingChat(true);
          setTab("installed");
          void reload().catch(() => undefined);
        }}
        onMarketplaceAdded={(name) => {
          void reloadMarkets().catch(() => undefined);
          setDiscoverMarket(name);
          setTab("discover");
        }}
        onSkillsInstalled={(count) => {
          setPendingChat(true);
          setNotice(tp("plug.skills_installed_notice", count));
          setTab("installed");
          void reloadInstalled().catch(() => undefined);
        }}
      />

      <InspectorDrawer
        open={inspector !== null}
        title={
          inspector?.kind === "plugin-skill"
            ? inspector.skill
            : inspector?.kind === "installed-skill"
              ? inspector.skill.name
              : (liveInspectorPlugin?.name ?? "")
        }
        subtitle={
          inspector?.kind === "plugin-skill"
            ? `${inspector.plugin.name} · ${t("plug.skills")}`
            : inspector?.kind === "installed-skill"
              ? `${t(inspector.skill.scope === "project" ? "plug.scope_project" : "plug.scope_user")} · ${inspector.skill.source}`
              : liveInspectorPlugin
                ? [t(PLUGIN_ORIGIN_LABEL[liveInspectorPlugin.origin]), liveInspectorPlugin.version]
                    .filter(Boolean)
                    .join(" · ")
                : undefined
        }
        leading={
          inspector?.kind === "installed-skill" ? (
            <PluginAvatar name={inspector.skill.name} category="productivity" />
          ) : liveInspectorPlugin ? (
            <PluginAvatar name={liveInspectorPlugin.name} />
          ) : undefined
        }
        onClose={() => setInspector(null)}
      >
        {inspector?.kind === "plugin-skill" && (
          <SkillDocBody
            target={{
              kind: "plugin",
              pluginId: inspector.plugin.id,
              skill: inspector.skill,
            }}
            project={project}
          />
        )}

        {inspector?.kind === "installed-skill" && (
          <SkillDocBody
            target={{
              kind: "installed",
              name: inspector.skill.name,
              scope: inspector.skill.scope,
            }}
            project={project}
            fallbackDescription={inspector.skill.description}
            fallbackPath={inspector.skill.path}
          />
        )}

        {inspector?.kind === "plugin-details" && liveInspectorPlugin && (
          <>
            {liveInspectorPlugin.description && (
              <section className="insp-section">
                <p className="insp-desc">{liveInspectorPlugin.description}</p>
              </section>
            )}
            <section className="insp-section">
              <h3 className="insp-section-title">{t("plug.contents")}</h3>
              <PluginManifestStats contents={liveInspectorPlugin.contents} />
            </section>
            <section className="insp-section">
              <PluginContentsView contents={liveInspectorPlugin.contents} />
            </section>
            <section className="insp-section">
              <h3 className="insp-section-title">{t("plug.source_short")}</h3>
              <div className="plugin-path">
                <code title={liveInspectorPlugin.path}>
                  {compactPluginPath(liveInspectorPlugin.path)}
                </code>
              </div>
            </section>
            {liveInspectorPlugin.duplicates.map((d) => (
              <section className="insp-section" key={d.path}>
                <div className="plugin-warning">
                  <p>
                    {t("plug.duplicate_found", {
                      origin: t(PLUGIN_ORIGIN_LABEL[d.origin]),
                      name: d.id.split("@")[1] ?? d.id,
                      active: t(PLUGIN_ORIGIN_LABEL[liveInspectorPlugin.origin]),
                    })}
                  </p>
                  <code title={d.path}>{compactPluginPath(d.path)}</code>
                  <div className="plugin-actions">
                    <button
                      type="button"
                      className="btn btn-small"
                      disabled={busy !== null}
                      onClick={() =>
                        void run(liveInspectorPlugin.id, async () => {
                          const next = await preferPluginCopy(
                            liveInspectorPlugin.name,
                            d.path,
                            project,
                          );
                          if (mounted.current) setReport(next);
                          return true;
                        })
                      }
                    >
                      {t("plug.use_copy", { origin: t(PLUGIN_ORIGIN_LABEL[d.origin]) })}
                    </button>
                    <button
                      type="button"
                      className="btn btn-small"
                      disabled={busy !== null}
                      onClick={() =>
                        void run(liveInspectorPlugin.id, async () => {
                          const next = await ignorePluginDuplicates(
                            liveInspectorPlugin.name,
                            !d.ignored,
                            project,
                          );
                          if (mounted.current) setReport(next);
                          return false;
                        })
                      }
                    >
                      {t(d.ignored ? "plug.unignore" : "plug.ignore")}
                    </button>
                  </div>
                  <PluginOriginal text={`${d.message}\n${d.path}\n${liveInspectorPlugin.path}`} />
                </div>
              </section>
            ))}
            {liveInspectorPlugin.notes.length > 0 && (
              <section className="insp-section">
                <div className="plugin-warning">
                  <p>{t("plug.component_notes")}</p>
                  <PluginOriginal text={liveInspectorPlugin.notes.join("\n")} />
                </div>
              </section>
            )}
          </>
        )}
      </InspectorDrawer>
    </div>
  );
}
