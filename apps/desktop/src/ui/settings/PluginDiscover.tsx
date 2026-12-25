/** Compact marketplace & skills.sh catalog showcase with a 2-column uniform card grid. */

import { ArrowSquareOut, Check, CircleNotch, Warning, X } from "@phosphor-icons/react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  discardPluginPreview,
  installReviewedPlugin,
  previewPlugin,
  searchRemoteSkills,
  type CatalogEntry,
  type MarketplaceSummary,
  type PluginPreview,
  type PluginScope,
  type RemoteSkillHit,
} from "../../core/client";
import { t, tp } from "../../i18n";
import { InspectorDrawer } from "./InspectorDrawer";
import {
  PluginAvatar,
  PluginContentsView,
  PluginManifestStats,
  PluginOriginal,
  PluginScopePicker,
} from "./PluginParts";
import {
  catalogEntryRepoUrl,
  hasExecutableComponents,
  isOfficialUnfetchedMarketplace,
} from "./pluginPresentation";
import { SearchInput } from "./Primitives";
import { Select } from "./Row";

type Mode = "plugins" | "skills";

export function PluginDiscover({
  entries,
  markets,
  selectedMarket,
  onSelectMarket,
  onRefreshMarket,
  project,
  busy,
  onInspectRaw,
  onInstalled,
  onLoadOfficial,
}: {
  entries: CatalogEntry[];
  markets: MarketplaceSummary[];
  selectedMarket: string;
  onSelectMarket: (name: string) => void;
  onRefreshMarket: (name: string) => void;
  project: string | null;
  busy: boolean;
  onInspectRaw: (raw: string) => void;
  onInstalled: (name: string) => void;
  onLoadOfficial: () => void;
}) {
  const [mode, setMode] = useState<Mode>("plugins");
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState("all");

  const [skillQuery, setSkillQuery] = useState("");
  const [skillHits, setSkillHits] = useState<RemoteSkillHit[] | null>(null);
  const [skillBusy, setSkillBusy] = useState(false);
  const [skillError, setSkillError] = useState<string | null>(null);

  const [installingId, setInstallingId] = useState<string | null>(null);
  const [installedIds, setInstalledIds] = useState<Record<string, string>>({});
  const [cardError, setCardError] = useState<string | null>(null);

  const [activeEntry, setActiveEntry] = useState<CatalogEntry | null>(null);
  const [activeSkill, setActiveSkill] = useState<RemoteSkillHit | null>(null);
  const [drawerPreview, setDrawerPreview] = useState<PluginPreview | null>(null);
  const [drawerLoading, setDrawerLoading] = useState(false);
  const [drawerError, setDrawerError] = useState<string | null>(null);
  const [drawerScope, setDrawerScope] = useState<PluginScope>("user");
  const [drawerInstalling, setDrawerInstalling] = useState(false);

  const mounted = useRef(true);
  const previewTokenRef = useRef<string | null>(null);
  const previewSeqRef = useRef(0);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (previewTokenRef.current) {
        void discardPluginPreview(previewTokenRef.current).catch(() => undefined);
      }
    };
  }, []);

  const discardDrawerPreview = useCallback(async () => {
    const token = previewTokenRef.current;
    previewTokenRef.current = null;
    if (token) {
      await discardPluginPreview(token).catch(() => undefined);
    }
  }, []);

  const closeDrawer = useCallback(() => {
    previewSeqRef.current += 1;
    setActiveEntry(null);
    setActiveSkill(null);
    setDrawerPreview(null);
    setDrawerError(null);
    setDrawerLoading(false);
    void discardDrawerPreview();
  }, [discardDrawerPreview]);

  const openEntryDrawer = useCallback(
    (entry: CatalogEntry, existingPreview?: PluginPreview) => {
      const seq = previewSeqRef.current + 1;
      previewSeqRef.current = seq;
      setActiveSkill(null);
      setActiveEntry(entry);
      setDrawerError(null);
      setDrawerScope("user");

      if (existingPreview) {
        previewTokenRef.current = existingPreview.token;
        setDrawerPreview(existingPreview);
        setDrawerLoading(false);
        return;
      }

      setDrawerPreview(null);
      if (entry.installed !== null || installedIds[entry.id] || entry.unavailable) {
        setDrawerLoading(false);
        void discardDrawerPreview();
        return;
      }

      setDrawerLoading(true);
      void discardDrawerPreview()
        .then(() => previewPlugin(entry.id, project))
        .then((preview) => {
          if (!mounted.current || previewSeqRef.current !== seq) {
            void discardPluginPreview(preview.token).catch(() => undefined);
            return;
          }
          previewTokenRef.current = preview.token;
          setDrawerPreview(preview);
        })
        .catch((e: unknown) => {
          if (mounted.current && previewSeqRef.current === seq) {
            setDrawerError(String(e));
          }
        })
        .finally(() => {
          if (mounted.current && previewSeqRef.current === seq) {
            setDrawerLoading(false);
          }
        });
    },
    [discardDrawerPreview, installedIds, project],
  );

  const confirmDrawerInstall = async () => {
    if (!activeEntry || !previewTokenRef.current || drawerInstalling) return;
    const token = previewTokenRef.current;
    previewTokenRef.current = null;
    setDrawerInstalling(true);
    setDrawerError(null);
    try {
      const summary = await installReviewedPlugin(token, drawerScope, project);
      if (mounted.current) {
        setInstalledIds((prev) => ({ ...prev, [activeEntry.id]: summary.version ?? "ok" }));
        setDrawerPreview(null);
        onInstalled(summary.name);
      }
    } catch (e: unknown) {
      if (mounted.current) setDrawerError(String(e));
    } finally {
      if (mounted.current) setDrawerInstalling(false);
    }
  };

  const quickInstallEntry = async (entry: CatalogEntry) => {
    if (installingId !== null || entry.unavailable) return;
    setInstallingId(entry.id);
    setCardError(null);
    try {
      const preview = await previewPlugin(entry.id, project);
      if (!mounted.current) {
        void discardPluginPreview(preview.token).catch(() => undefined);
        return;
      }
      if (hasExecutableComponents(preview.contents)) {
        openEntryDrawer(entry, preview);
        return;
      }
      const summary = await installReviewedPlugin(preview.token, "user", project);
      if (mounted.current) {
        setInstalledIds((prev) => ({ ...prev, [entry.id]: summary.version ?? "ok" }));
        onInstalled(summary.name);
      }
    } catch (e: unknown) {
      if (mounted.current) setCardError(String(e));
    } finally {
      if (mounted.current) setInstallingId(null);
    }
  };

  const marketNames = useMemo(
    () => Array.from(new Set(markets.map((m) => m.name))).sort((a, b) => a.localeCompare(b)),
    [markets],
  );
  const activeMarket =
    selectedMarket !== "all" && marketNames.includes(selectedMarket) ? selectedMarket : "all";
  const selectedMarketSummary =
    activeMarket === "all" ? null : (markets.find((m) => m.name === activeMarket) ?? null);

  const scopedEntries = useMemo(
    () =>
      activeMarket === "all"
        ? entries
        : entries.filter((entry) => entry.marketplace === activeMarket),
    [entries, activeMarket],
  );

  const categories = useMemo(() => {
    const set = new Set<string>();
    for (const entry of scopedEntries) {
      if (entry.category?.trim()) set.add(entry.category.trim());
    }
    return ["all", ...Array.from(set).sort((a, b) => a.localeCompare(b))];
  }, [scopedEntries]);

  const activeCategory = categories.includes(category) ? category : "all";

  const filteredPlugins = useMemo(() => {
    const q = query.trim().toLowerCase();
    return scopedEntries.filter((entry) => {
      if (activeCategory !== "all" && entry.category?.trim() !== activeCategory) return false;
      if (!q) return true;
      return `${entry.name} ${entry.marketplace} ${entry.category ?? ""} ${entry.description ?? ""}`
        .toLowerCase()
        .includes(q);
    });
  }, [scopedEntries, query, activeCategory]);

  const hasOfficialUnfetched = markets.some(isOfficialUnfetchedMarketplace);

  const runSkillSearch = async () => {
    const q = skillQuery.trim();
    if (q.length < 2 || skillBusy) return;
    setSkillBusy(true);
    setSkillError(null);
    try {
      const hits = await searchRemoteSkills(q, 24);
      if (mounted.current) setSkillHits(hits);
    } catch (e) {
      if (mounted.current) setSkillError(String(e));
    } finally {
      if (mounted.current) setSkillBusy(false);
    }
  };

  const activeEntryInstalled =
    activeEntry !== null && (activeEntry.installed !== null || activeEntry.id in installedIds);
  const activeEntryRepo = activeEntry ? catalogEntryRepoUrl(activeEntry, markets) : null;

  return (
    <section className="plugin-discover">
      <div className="plugin-discover-toolbar">
        {mode === "plugins" ? (
          <SearchInput
            className="plugin-toolbar-search"
            value={query}
            onChange={setQuery}
            placeholder={t("mkt.search")}
            label={t("mkt.search")}
            clearLabel={t("set.clear_search")}
          />
        ) : (
          <form
            className="plugin-toolbar-skill-form"
            onSubmit={(e) => {
              e.preventDefault();
              void runSkillSearch();
            }}
          >
            <SearchInput
              className="plugin-toolbar-search"
              value={skillQuery}
              onChange={setSkillQuery}
              placeholder={t("plug.skills_search_placeholder")}
              label={t("plug.skills_search_placeholder")}
              clearLabel={t("set.clear_search")}
            />
            <button
              type="submit"
              className="btn btn-small"
              disabled={skillBusy || skillQuery.trim().length < 2}
            >
              {skillBusy ? (
                <CircleNotch size={13} className="spin" aria-hidden="true" />
              ) : (
                t("plug.skills_search_btn")
              )}
            </button>
          </form>
        )}

        <div className="segments plugin-mode-seg" role="group" aria-label={t("plug.discover_tab")}>
          <button
            type="button"
            className="segment"
            aria-pressed={mode === "plugins"}
            onClick={() => setMode("plugins")}
          >
            {t("plug.discover_plugins_short")}
          </button>
          <button
            type="button"
            className="segment"
            aria-pressed={mode === "skills"}
            onClick={() => setMode("skills")}
          >
            {t("plug.discover_skills_short")}
          </button>
        </div>

        {mode === "plugins" && categories.length > 2 && (
          <div className="plugin-category-select">
            <Select
              label={t("plug.category_label")}
              value={activeCategory}
              options={categories.map((cat) => ({
                value: cat,
                label:
                  cat === "all"
                    ? `${t("plug.category_label")}: ${t("plug.discover_all_categories")}`
                    : cat,
              }))}
              onChange={setCategory}
            />
          </div>
        )}
      </div>

      {mode === "plugins" && activeMarket !== "all" && (
        <div className="plugin-active-filter">
          <span className="plugin-filter-chip">
            <span>{activeMarket}</span>
            <button
              type="button"
              aria-label={t("set.clear_search")}
              onClick={() => {
                onSelectMarket("all");
                setCategory("all");
              }}
            >
              <X size={11} aria-hidden="true" />
            </button>
          </span>
        </div>
      )}

      {cardError && (
        <div className="set-error" role="alert">
          {cardError}
        </div>
      )}

      {mode === "plugins" && (
        <>
          {entries.length === 0 ? (
            <div className="plugin-discover-empty">
              <p className="set-empty">{t("plug.discover_no_fetched")}</p>
              {hasOfficialUnfetched && (
                <button
                  type="button"
                  className="btn btn-small btn-accent"
                  disabled={busy}
                  onClick={onLoadOfficial}
                >
                  {t("plug.discover_load_official")}
                </button>
              )}
            </div>
          ) : scopedEntries.length === 0 && selectedMarketSummary !== null ? (
            <div className="plugin-discover-empty">
              <p className="set-empty">
                {t(selectedMarketSummary.fetched ? "mkt.empty" : "mkt.not_fetched")}
              </p>
              <button
                type="button"
                className="btn btn-small btn-accent"
                disabled={busy}
                onClick={() => onRefreshMarket(selectedMarketSummary.name)}
              >
                {t(selectedMarketSummary.fetched ? "plug.update_source" : "mkt.fetch")}
              </button>
            </div>
          ) : filteredPlugins.length === 0 ? (
            <p className="set-empty">{t("mkt.empty")}</p>
          ) : (
            <div className="plugin-catalog-grid">
              {filteredPlugins.map((entry) => {
                const isInstalled = entry.installed !== null || entry.id in installedIds;
                const isInstalling = installingId === entry.id;
                const meta = [entry.marketplace, entry.category].filter(Boolean).join(" · ");
                return (
                  <article
                    className="plugin-grid-card"
                    key={entry.id}
                    role="button"
                    tabIndex={0}
                    onClick={() => openEntryDrawer(entry)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        openEntryDrawer(entry);
                      }
                    }}
                  >
                    <div className="plugin-grid-head">
                      <PluginAvatar name={entry.name} category={entry.category} />
                      <div className="plugin-grid-identity">
                        <h3 className="plugin-grid-title">{entry.name}</h3>
                        <div className="plugin-meta-line">{meta}</div>
                      </div>
                      <button
                        type="button"
                        className={`btn btn-small plugin-grid-action${isInstalled ? " is-installed" : ""}`}
                        disabled={
                          isInstalled || isInstalling || busy || installingId !== null || entry.unavailable !== null
                        }
                        onClick={(e) => {
                          e.stopPropagation();
                          void quickInstallEntry(entry);
                        }}
                      >
                        {isInstalling ? (
                          <CircleNotch size={13} className="spin" aria-hidden="true" />
                        ) : isInstalled ? (
                          <>
                            <Check size={12} weight="bold" aria-hidden="true" />
                            {t("plug.state_installed")}
                          </>
                        ) : (
                          t("mkt.install")
                        )}
                      </button>
                    </div>
                    <p className="plugin-grid-desc">{entry.description ?? ""}</p>
                  </article>
                );
              })}
            </div>
          )}
        </>
      )}

      {mode === "skills" && (
        <>
          {skillError && (
            <div className="set-error" role="alert">
              {skillError}
            </div>
          )}

          {skillHits === null && !skillError && (
            <p className="set-empty">{t("plug.skills_search_hint")}</p>
          )}
          {skillHits?.length === 0 && <p className="set-empty">{t("mkt.empty")}</p>}

          {skillHits && skillHits.length > 0 && (
            <div className="plugin-catalog-grid">
              {skillHits.map((hit) => {
                const meta = [
                  hit.source,
                  hit.installs !== null ? tp("plug.skills_installs", hit.installs) : null,
                ]
                  .filter(Boolean)
                  .join(" · ");
                return (
                  <article
                    className="plugin-grid-card"
                    key={hit.id}
                    role="button"
                    tabIndex={0}
                    onClick={() => {
                      setActiveEntry(null);
                      setActiveSkill(hit);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        setActiveEntry(null);
                        setActiveSkill(hit);
                      }
                    }}
                  >
                    <div className="plugin-grid-head">
                      <PluginAvatar name={hit.name} category="productivity" />
                      <div className="plugin-grid-identity">
                        <h3 className="plugin-grid-title">{hit.name}</h3>
                        <div className="plugin-meta-line">{meta}</div>
                      </div>
                      <button
                        type="button"
                        className="btn btn-small plugin-grid-action"
                        disabled={busy}
                        onClick={(e) => {
                          e.stopPropagation();
                          onInspectRaw(hit.installSpec);
                        }}
                      >
                        {t("mkt.install")}
                      </button>
                    </div>
                    <p className="plugin-grid-desc">{hit.description ?? ""}</p>
                  </article>
                );
              })}
            </div>
          )}
        </>
      )}

      <InspectorDrawer
        open={activeEntry !== null}
        title={activeEntry?.name ?? ""}
        subtitle={
          activeEntry
            ? [activeEntry.marketplace, activeEntry.category, activeEntry.version]
                .filter(Boolean)
                .join(" · ")
            : undefined
        }
        leading={
          activeEntry ? (
            <PluginAvatar name={activeEntry.name} category={activeEntry.category} />
          ) : undefined
        }
        onClose={closeDrawer}
        footer={
          activeEntry && !activeEntry.unavailable ? (
            activeEntryInstalled ? (
              <div className="insp-foot-row">
                <span className="plugin-installed-status">
                  <Check size={14} weight="bold" aria-hidden="true" />
                  {t("plug.state_installed")}
                </span>
              </div>
            ) : (
              <>
                <PluginScopePicker
                  value={drawerScope}
                  onChange={setDrawerScope}
                  hasProject={project !== null}
                  disabled={drawerInstalling || drawerLoading}
                />
                <div className="insp-foot-row">
                  <button
                    type="button"
                    className="btn btn-small btn-accent"
                    disabled={drawerLoading || drawerInstalling || drawerPreview === null}
                    onClick={() => void confirmDrawerInstall()}
                  >
                    {drawerInstalling ? (
                      <>
                        <CircleNotch size={13} className="spin" aria-hidden="true" />
                        {t("plug.installing")}
                      </>
                    ) : (
                      t("mkt.install")
                    )}
                  </button>
                </div>
              </>
            )
          ) : undefined
        }
      >
        {activeEntry && (
          <>
            {activeEntry.description && (
              <section className="insp-section">
                <p className="insp-desc">{activeEntry.description}</p>
              </section>
            )}

            {activeEntryRepo && (
              <section className="insp-section">
                <button
                  type="button"
                  className="insp-link-btn"
                  onClick={() => void openUrl(activeEntryRepo).catch(() => undefined)}
                >
                  <ArrowSquareOut size={14} aria-hidden="true" />
                  {t("plug.open_repo")}
                </button>
              </section>
            )}

            {activeEntry.unavailable && (
              <section className="insp-section">
                <div className="plugin-warning">
                  <p>{t("plug.load_failed")}</p>
                  <PluginOriginal text={activeEntry.unavailable} />
                </div>
              </section>
            )}

            {drawerLoading && (
              <section className="insp-section">
                <div className="insp-state" role="status">
                  <span className="insp-loading">
                    <CircleNotch size={14} className="spin" aria-hidden="true" />
                    {t("plug.quick_checking")}
                  </span>
                </div>
              </section>
            )}

            {drawerError && (
              <section className="insp-section">
                <div className="set-error" role="alert">
                  {drawerError}
                </div>
              </section>
            )}

            {drawerPreview && (
              <>
                <section className="insp-section">
                  <h3 className="insp-section-title">{t("plug.contents")}</h3>
                  <PluginManifestStats contents={drawerPreview.contents} />
                  {hasExecutableComponents(drawerPreview.contents) && (
                    <div className="plugin-warning plugin-warning-inline">
                      <Warning size={14} aria-hidden="true" />
                      <strong>{t("plug.launch_warning")}</strong>
                    </div>
                  )}
                </section>
                <section className="insp-section">
                  <PluginContentsView contents={drawerPreview.contents} />
                </section>
                {drawerPreview.notes.length > 0 && (
                  <section className="insp-section">
                    <div className="plugin-warning">
                      <p>{t("plug.component_notes")}</p>
                      <PluginOriginal text={drawerPreview.notes.join("\n")} />
                    </div>
                  </section>
                )}
              </>
            )}
          </>
        )}
      </InspectorDrawer>

      <InspectorDrawer
        open={activeSkill !== null}
        title={activeSkill?.name ?? ""}
        subtitle={
          activeSkill
            ? [
                activeSkill.source,
                activeSkill.installs !== null
                  ? tp("plug.skills_installs", activeSkill.installs)
                  : null,
              ]
                .filter(Boolean)
                .join(" · ")
            : undefined
        }
        leading={
          activeSkill ? <PluginAvatar name={activeSkill.name} category="productivity" /> : undefined
        }
        onClose={closeDrawer}
        footer={
          activeSkill ? (
            <div className="insp-foot-row">
              <button
                type="button"
                className="btn btn-small btn-accent"
                onClick={() => {
                  const spec = activeSkill.installSpec;
                  closeDrawer();
                  onInspectRaw(spec);
                }}
              >
                {t("mkt.install")}
              </button>
            </div>
          ) : undefined
        }
      >
        {activeSkill && (
          <>
            {activeSkill.description && (
              <section className="insp-section">
                <p className="insp-desc">{activeSkill.description}</p>
              </section>
            )}
            <section className="insp-section">
              <h3 className="insp-section-title">{t("plug.source_short")}</h3>
              <code className="plugin-inline-code">{activeSkill.installSpec}</code>
            </section>
          </>
        )}
      </InspectorDrawer>
    </section>
  );
}
