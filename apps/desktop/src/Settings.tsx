/** Settings apply immediately; project files retain only explicit overrides. */

import {
  ArrowLeft,
  BookOpen,
  Cube,
  FolderSimple,
  Info,
  Palette,
  Plugs,
  PuzzlePiece,
  ShieldCheck,
  Wrench,
  X,
} from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";

import {
  globalMcpServers,
  models as fetchModels,
  projectMcpFile,
  saveGlobalMcpServers,
  setPreferences,
  type ModelInfo,
  type Preferences,
  type ProjectEntry,
} from "./core/client";
import { t, type Key } from "./i18n";
import { DecisionMark, McpMark } from "./ui/brand";
import { ProjectEditor } from "./ui/projects/ProjectEditor";
import { AboutSection } from "./ui/settings/AboutSection";
import { AppearanceSection } from "./ui/settings/AppearanceSection";
import { McpSection, type McpServers } from "./ui/settings/McpSection";
import { ContextSection } from "./ui/settings/ContextSection";
import { DecisionSection } from "./ui/settings/DecisionSection";
import { useModelDefaults } from "./ui/settings/useModelDefaults";
import { useUpdate } from "./ui/update";
import { ModelChoices, ModelsSection } from "./ui/settings/ModelsSection";
import { PluginsSection } from "./ui/settings/PluginsSection";
import { ProjectSection } from "./ui/settings/ProjectSection";
import { ProvidersSection } from "./ui/settings/ProvidersSection";
import { Segments, Select } from "./ui/settings/Row";
import { SettingsHeader } from "./ui/settings/Primitives";
import { RulesSection } from "./ui/settings/RulesSection";
import { ToolsSection } from "./ui/settings/ToolsSection";
import { useProjectSettings } from "./ui/settings/useProjectSettings";
import { useBackClose } from "./ui/back";

import "./ui/settings/settings.css";
import "./ui/settings/layout.css";

export type Section =
  | "providers"
  | "tools"
  | "mcp"
  | "plugins"
  | "appearance"
  | "notices"
  | "about"
  | "models"
  | "decision"
  | "rules"
  | "projectMcp"
  | "project"
  | "context";

type Item = { id: Section; name: Key; icon: ReactNode };

const GROUPS: { name: Key; items: Item[] }[] = [
  { name: "settings.general_group", items: [{ id: "appearance", name: "settings.general", icon: <Palette size={15} /> }] },
  { name: "settings.ai_group", items: [
    { id: "providers", name: "prov.title", icon: <Plugs size={15} /> },
    { id: "models", name: "settings.models", icon: <Cube size={15} /> },
    { id: "decision", name: "settings.decision", icon: <DecisionMark size={15} /> },
  ] },
  { name: "settings.tools_group", items: [
    { id: "tools", name: "settings.environment", icon: <Wrench size={15} /> },
    { id: "mcp", name: "mcp.title", icon: <McpMark size={15} /> },
    { id: "plugins", name: "plug.title", icon: <PuzzlePiece size={15} /> },
  ] },
];
const PROJECT_SECTIONS: Item[] = [
  { id: "project", name: "settings.configuration", icon: <FolderSimple size={15} /> },
  { id: "context", name: "settings.context", icon: <BookOpen size={15} /> },
  { id: "rules", name: "settings.permissions", icon: <ShieldCheck size={15} /> },
];
const ABOUT: Item = { id: "about", name: "about.title", icon: <Info size={15} /> };

function isProjectConfigSection(section: Section): boolean {
  return section === "rules" || section === "project";
}

function isAnyProjectSection(section: Section): boolean {
  return PROJECT_SECTIONS.some((item) => item.id === section);
}

function sectionTitleKey(section: Section): Key {
  for (const group of GROUPS) {
    const found = group.items.find((item) => item.id === section);
    if (found) return found.name;
  }
  const proj = PROJECT_SECTIONS.find((item) => item.id === section);
  if (proj) return proj.name;
  if (section === "about") return ABOUT.name;
  return "set.title";
}

export default function Settings({
  prefs,
  section,
  onSection,
  onClose,
  onNewChat,
  narrow = false,
  startOnList = false,
  currentProvider,
  projects,
  currentProject,
  onProjectsChanged,
}: {
  prefs: Preferences;
  /** Held by the window, not here: the Help menu opens the layer on a section
      of its choosing, and moves an open one there too. */
  section: Section;
  onSection: (section: Section) => void;
  onClose: () => void;
  onNewChat?: (project: string) => void;
  /** One screen at a time: the list, or a section (`isNarrow`). */
  narrow?: boolean;
  /** Opened as «Settings» rather than on a section: a narrow window shows the list first. */
  startOnList?: boolean;
  currentProvider?: string;
  projects: ProjectEntry[];
  currentProject: string | null;
  onProjectsChanged: (projects: ProjectEntry[]) => void;
}) {
  // Narrow only: the list, a section picked from it, or a section the layer
  // was opened on.
  const [view, setView] = useState<"list" | "picked" | "given">(startOnList ? "list" : "given");
  const prevSectionRef = useRef<Section>(section);
  useEffect(() => {
    if (prevSectionRef.current !== section) {
      prevSectionRef.current = section;
      setView((now) => (now === "list" ? "given" : now));
    }
  }, [section]);

  useBackClose(narrow && view === "picked", () => setView("list"));
  const setSection = (next: Section) => {
    prevSectionRef.current = next;
    onSection(next);
    setView("picked");
  };
  const [project, setProject] = useState<string | null>(
    () => projects.find((entry) => entry.path === currentProject)?.path ?? projects[0]?.path ?? null,
  );
  const [editingProject, setEditingProject] = useState(false);
  const entry = projects.find((item) => item.path === project) ?? null;
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [prefsError, setPrefsError] = useState<string | null>(null);
  const [routingDraft, setRoutingDraft] = useState<string | null>(null);

  useEffect(() => {
    setProject((now) => (projects.some((item) => item.path === now) ? now : projects[0]?.path ?? null));
  }, [projects]);

  useEffect(() => {
    if (entry === null) setEditingProject(false);
  }, [entry]);

  const subEscapeRef = useRef<(() => boolean) | null>(null);
  const registerSubEscape = useCallback((fn: (() => boolean) | null) => {
    subEscapeRef.current = fn;
  }, []);

  // Esc steps back out of an open sub-view if one is active; otherwise closes
  // the layer while focus is not in a form control.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.key !== "Escape") return;
      if (editingProject) return;
      const target = e.target as HTMLElement | null;
      if (target && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName)) return;
      if (subEscapeRef.current?.()) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, editingProject]);

  const modelsSeqRef = useRef(0);
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refreshModels = useCallback(() => {
    const seq = ++modelsSeqRef.current;
    void fetchModels().then(
      (next) => {
        if (mountedRef.current && seq === modelsSeqRef.current) setModels(next);
      },
      (e: unknown) => {
        console.error("could not refresh models", e);
      },
    );
  }, []);

  useEffect(refreshModels, [refreshModels]);

  const prefsRef = useRef(prefs);
  prefsRef.current = prefs;
  const prefsWriteRef = useRef(Promise.resolve());

  const patchPrefs = useCallback((change: Partial<Preferences>) => {
    const next = { ...prefsRef.current, ...change };
    prefsRef.current = next;
    setPrefsError(null);
    prefsWriteRef.current = prefsWriteRef.current.then(async () => {
      try {
        await setPreferences(next);
      } catch (e: unknown) {
        if (mountedRef.current) setPrefsError(String(e));
        console.error("could not save the application settings", e);
      }
    });
  }, []);

  const projectSettings = useProjectSettings(project);
  const defaults = useModelDefaults(refreshModels);
  const update = useUpdate();
  const [mcpScope, setMcpScope] = useState<"global" | "project">("global");
  const [modelsScope, setModelsScope] = useState<"global" | "project">("global");
  const ownMcp = useOwnMcp();
  const mcpFile = useMcpFile(project);

  // A project section has nothing to show without a project: the list is empty
  // until a folder has been opened.
  const normalized = section === "notices" ? "appearance" : section === "projectMcp" ? "mcp" : section;
  const shown = project === null && isAnyProjectSection(normalized) ? "appearance" : normalized;
  useEffect(() => {
    if (section === "projectMcp") setMcpScope("project");
  }, [section]);
  useEffect(() => {
    subEscapeRef.current = null;
  }, [shown]);

  const closeButton = (
    <button
      type="button"
      className="set-close-btn"
      onClick={onClose}
      aria-label={t("set.close")}
      title={t("set.close")}
    >
      <X size={16} aria-hidden="true" />
    </button>
  );

  const activeMcpScope = project ? mcpScope : "global";
  const mcpScopeBar = (
    <div className="set-scope-bar">
      <Segments
        label={t("settings.mcp_scope")}
        value={activeMcpScope}
        options={[
          { value: "global", label: t("settings.mcp_global") },
          ...(project ? [{ value: "project", label: t("settings.mcp_project") }] : []),
        ]}
        onChange={(scope) => setMcpScope(scope as "global" | "project")}
      />
      {project && activeMcpScope === "project" && (
        <Select
          align="start"
          label={t("set.project")}
          value={project}
          options={projects.map((item) => ({ value: item.path, label: item.name }))}
          onChange={setProject}
        />
      )}
    </div>
  );

  const activeModelsScope = project ? modelsScope : "global";
  const modelsScopeBar = (
    <div className="set-scope-bar">
      <Segments
        label={t("settings.models")}
        value={activeModelsScope}
        options={[
          { value: "global", label: t("settings.mcp_global") },
          ...(project ? [{ value: "project", label: t("settings.mcp_project") }] : []),
        ]}
        onChange={(scope) => setModelsScope(scope as "global" | "project")}
      />
      {project && activeModelsScope === "project" && (
        <Select
          align="start"
          label={t("set.project")}
          value={project}
          options={projects.map((item) => ({ value: item.path, label: item.name }))}
          onChange={setProject}
        />
      )}
    </div>
  );

  return (
    <>
      <div
        className={
          !narrow
            ? "settings"
            : view === "list"
              ? "settings settings-list"
              : "settings settings-section"
        }
      >
        <nav className="set-nav" aria-label={t("set.nav")}>
          {narrow ? (
            <header className="set-up" data-tauri-drag-region>
              <span className="set-up-title">{t("set.title")}</span>
              {closeButton}
            </header>
          ) : (
            <>
              <div className="set-nav-drag" data-tauri-drag-region />
              <button type="button" className="set-close" onClick={onClose}>
                <ArrowLeft size={15} aria-hidden="true" />
                <span>{t("set.close")}</span>
              </button>
            </>
          )}
          <div className="set-nav-scroll">
            {GROUPS.map((group) => (
              <div className="set-nav-group" key={group.name}>
                <div className="set-group">{t(group.name)}</div>
                {group.items.map((item) => (
                  <NavItem key={item.id} item={item} active={shown} onPick={setSection} />
                ))}
              </div>
            ))}

            {project !== null && (
              <div className="set-nav-group">
                <div className="set-group">{t("settings.project_group")}</div>
                {/* The switcher names the project whose repository settings are being edited. */}
                <Select
                  align="start"
                  className="set-project"
                  label={t("set.project")}
                  value={project}
                  options={projects.map((item) => ({
                    value: item.path,
                    label: item.name,
                  }))}
                  onChange={setProject}
                />
                {PROJECT_SECTIONS.map((item) => (
                  <NavItem key={item.id} item={item} active={shown} onPick={setSection} />
                ))}
              </div>
            )}
          </div>
          <div className="set-nav-footer">
            <NavItem item={ABOUT} active={shown} onPick={setSection} update={update.check?.latest != null} />
          </div>
        </nav>

        <main className="set-pane">
          {narrow ? (
            <header className="set-up" data-tauri-drag-region>
              <button
                type="button"
                className="top-icon"
                onClick={() => setView("list")}
                aria-label={t("set.title")}
              >
                <ArrowLeft size={18} aria-hidden="true" />
              </button>
              <span className="set-up-title">{t(sectionTitleKey(shown))}</span>
              {closeButton}
            </header>
          ) : (
            <div className="set-topbar" data-tauri-drag-region />
          )}
          <div className="set-scroll">
            <div className="set-content">
              {prefsError !== null && (
                <div className="set-error" role="alert">
                  {prefsError}
                </div>
              )}

              {shown === "providers" && (
                <ProvidersSection
                  onChanged={refreshModels}
                  currentProvider={currentProvider}
                  onRegisterEscape={registerSubEscape}
                />
              )}
              {shown === "tools" && <ToolsSection prefs={prefs} onPatch={patchPrefs} />}
              {shown === "mcp" &&
                (activeMcpScope === "global" || !project ? (
                  <McpSection
                    key="global"
                    title={t("mcp.title")}
                    lede={t("mcp.lede_app")}
                    scopeBar={mcpScopeBar}
                    servers={ownMcp.servers}
                    error={ownMcp.error}
                    onSave={ownMcp.save}
                    onRegisterEscape={registerSubEscape}
                  />
                ) : (
                  <McpSection
                    key={project}
                    title={t("mcp.title")}
                    lede={t("mcp.lede_project")}
                    scopeBar={mcpScopeBar}
                    servers={projectSettings.settings?.mcpServers ?? null}
                    error={projectSettings.error}
                    inherited={mcpFile}
                    onSave={(mcpServers) => projectSettings.patch((now) => ({ ...now, mcpServers }))}
                    onRegisterEscape={registerSubEscape}
                  />
                ))}
              {shown === "models" &&
                (activeModelsScope === "global" || !project ? (
                  <ModelsSection
                    values={defaults.values}
                    error={defaults.error}
                    onRetry={defaults.retry}
                    models={models}
                    scopeBar={modelsScopeBar}
                    onPatch={defaults.patch}
                  />
                ) : (
                  <>
                    <SettingsHeader title={t("settings.models")} lede={t("settings.override_hint")} />
                    {modelsScopeBar}
                    {projectSettings.error !== null && (
                      <div className="set-error" role="alert">
                        {projectSettings.error}
                      </div>
                    )}
                    {projectSettings.settings !== null ? (
                      <div className="set-section">
                        <ModelChoices
                          inherited
                          values={projectSettings.settings}
                          models={models}
                          onPatch={(change) => projectSettings.patch((now) => ({ ...now, ...change }))}
                        />
                      </div>
                    ) : projectSettings.error === null ? (
                      <p className="set-empty" role="status">
                        {t("mkt.loading")}
                      </p>
                    ) : null}
                  </>
                ))}
              {shown === "decision" && (
                <DecisionSection
                  models={models}
                  onChanged={refreshModels}
                  routingDraft={routingDraft}
                  onRoutingDraftChange={setRoutingDraft}
                  onRegisterEscape={registerSubEscape}
                />
              )}
              {shown === "plugins" && (
                <PluginsSection
                  project={project}
                  onNewChat={project && onNewChat ? () => onNewChat(project) : undefined}
                  onRegisterEscape={registerSubEscape}
                />
              )}
              {shown === "appearance" && <AppearanceSection prefs={prefs} onPatch={patchPrefs} />}
              {shown === "about" && <AboutSection prefs={prefs} onPatch={patchPrefs} update={update} />}
              {shown === "context" && project && (
                <ContextSection key={project} project={project} onRegisterEscape={registerSubEscape} />
              )}

              {isProjectConfigSection(shown) && project !== null && (
                <>
                  {projectSettings.settings === null && projectSettings.error !== null && (
                    <>
                      <SettingsHeader
                        title={t(sectionTitleKey(shown))}
                        actions={
                          <button type="button" className="btn btn-small" onClick={projectSettings.retry}>
                            {t("prov.retry")}
                          </button>
                        }
                      />
                      <div className="set-error" role="alert">
                        {projectSettings.error}
                      </div>
                    </>
                  )}
                  {projectSettings.settings !== null && (
                    <>
                      {projectSettings.error !== null && (
                        <div className="set-error" role="alert">
                          {projectSettings.error}
                        </div>
                      )}
                      {shown === "rules" && (
                        <RulesSection
                          key={project}
                          settings={projectSettings.settings}
                          onPatch={projectSettings.patch}
                        />
                      )}
                      {shown === "project" && (
                        <ProjectSection
                          key={project}
                          project={project}
                          entry={entry}
                          onEdit={() => {
                            if (entry !== null) setEditingProject(true);
                          }}
                          settings={projectSettings.settings}
                          onPatch={projectSettings.patch}
                        />
                      )}
                    </>
                  )}
                </>
              )}
            </div>
          </div>
        </main>
      </div>
      {editingProject && entry !== null && (
        <ProjectEditor
          entry={entry}
          onClose={() => setEditingProject(false)}
          onSaved={(entries) => onProjectsChanged(entries)}
        />
      )}
    </>
  );
}

/**
 * The human's own MCP servers: read once, written on every change.
 *
 * Shown as chosen even when the write fails, with the refusal beside it — the
 * same rule `useProjectSettings` follows, for the same reason.
 */
function useOwnMcp(): {
  servers: McpServers | null;
  error: string | null;
  save: (next: McpServers) => void;
} {
  const [servers, setServers] = useState<McpServers | null>(null);
  const [error, setError] = useState<string | null>(null);
  const writes = useRef(Promise.resolve());
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    let live = true;
    void globalMcpServers().then(
      (next) => {
        if (live) setServers(next);
      },
      (e: unknown) => {
        if (live) setError(String(e));
      },
    );
    return () => {
      live = false;
      mounted.current = false;
    };
  }, []);

  const save = useCallback((next: McpServers) => {
    setServers(next);
    setError(null);
    writes.current = writes.current.then(async () => {
      try {
        await saveGlobalMcpServers(next);
      } catch (e: unknown) {
        if (mounted.current) setError(String(e));
      }
    });
  }, []);

  return { servers, error, save };
}

/** What the project's `.mcp.json` declares. A file that cannot be read shows
    as no file: the section only displays it, and its own list still works. */
function useMcpFile(project: string | null): McpServers {
  const [servers, setServers] = useState<McpServers>({});

  useEffect(() => {
    setServers({});
    if (project === null) return;
    let live = true;
    void projectMcpFile(project).then(
      (next) => live && setServers(next),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [project]);

  return servers;
}

function NavItem({
  item,
  active,
  onPick,
  update = false,
}: {
  item: Item;
  active: Section;
  onPick: (section: Section) => void;
  update?: boolean;
}) {
  return (
    <button
      type="button"
      className="set-nav-item"
      aria-current={active === item.id ? "page" : undefined}
      onClick={() => onPick(item.id)}
    >
      <span className="set-nav-icon" aria-hidden="true">
        {item.icon}
      </span>
      <span className="set-nav-name">{t(item.name)}</span>
      {update && <span className="set-update-dot" role="img" aria-label={t("settings.update_available")} />}
    </button>
  );
}
