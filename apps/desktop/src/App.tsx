/**
 * Window: the frame and everything that is put into it.
 *
 * There is no feed state of its own here: everything drawn is derived from the
 * event stream by the `core/feed` reducer. There are several feeds now, one per
 * open chat (`ui/chats`), and they all live at once: a turn started in one
 * conversation keeps going while the other one is on screen.
 *
 * Its own state is only what lives in the window and is unknown to the core: the
 * list of projects, the home screen's project, whether the sidebar is shown,
 * which panel is open, which file is shown in it.
 *
 * The right panel is one state line, not four independent flags: exactly one is
 * open, and a closed panel unmounts and remembers nothing. It stands as a column
 * to the right of the feed, like the sidebar on the left; the person drags the
 * width of both themselves, and the window remembers it (`ui/resize`).
 *
 * Between the feed and the panel stands the browser column, with its own
 * button and its own width (`ui/browser`).
 */

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import {
  chooseFiles,
  chatRoot as getChatRoot,
  scratchRoot as getScratchRoot,
  enabledPlugins,
  commands,
  forgetProject as dropProject,
  hasFileDialogs,
  models as fetchModels,
  onOpenSettings,
  onProviders,
  projectCommands,
  projectSkills,
  projectEntries as listProjects,
  sessions,
  sendCommand,
  type Command,
  type Effort,
  type ModelInfo,
  type Preferences,
  type ProcessId,
  type Profile,
  type ProjectEntry,
} from "./core/client";
import { agentsOf, tally } from "./core/agents";
import { subagentIdForCall, subagentThreadById } from "./core/subagentFeed";
import { retryAgentMessage } from "./ui/agentState";
import { touchedFiles, visible } from "./core/feed";
import { relativeTo } from "./ui/format";
import { t } from "./i18n";
import { Feed, type FeedActions, type FeedJump } from "./ui/Feed";
import { Notices } from "./ui/Bars";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useUpdate, type UpdateNotice } from "./ui/update";
import { Composer, type ComposerActions, type ComposerDraft } from "./ui/Composer";
import { MODES } from "./ui/ModeMenu";
import { mcpPrompts, withSkills, type MenuCommand } from "./ui/slash";
import { Home } from "./ui/Home";
import { ProjectEditor } from "./ui/projects/ProjectEditor";
import {
  readSavedProject,
  resolveInitialProject,
  writeSavedProject,
} from "./ui/projects/projectSearch";
import { imageActions } from "./ui/images";
import { galleryOf } from "./ui/viewer/gallery";
import { Pictures } from "./ui/viewer/Viewer";
import { TitleBar } from "./ui/TitleBar";
import { TopBar } from "./ui/TopBar";
import { Sidebar } from "./ui/sidebar/Sidebar";
import { ProcessesPanel } from "./ui/panel/ProcessesPanel";
import { McpPanel } from "./ui/panel/McpPanel";
import { LspPanel } from "./ui/panel/LspPanel";
import Settings, { type Section as SettingsSection } from "./Settings";
import { ownTitleBar } from "./core/frame";
import { setHelpMenu } from "./core/menu";
import { usePreferences } from "./ui/prefs";
import { FilePanel } from "./ui/panel/FilePanel";
import { ArtifactPanel } from "./ui/panel/ArtifactPanel";
import { PlanPanel } from "./ui/panel/PlanPanel";
import type { SentFile } from "./core/bindings/SentFile";
import { PanelFrameContext, type PanelKind } from "./ui/panel/Panel";
import { CheckpointsPanel } from "./ui/panel/CheckpointsPanel";
import { AgentsPanel } from "./ui/panel/AgentsPanel";
import { SubagentChatPanel } from "./ui/panel/SubagentChatPanel";
import { useChats } from "./ui/chats";
import { BrowserColumn } from "./ui/browser/BrowserColumn";
import { useBrowserCover } from "./ui/browser/cover";
import { useBrowserColumn } from "./ui/browser/useBrowserColumn";
import { useShortcuts } from "./ui/keyboard";
import { useBackClose } from "./ui/back";
import {
  bothFit,
  clamp,
  FILE_SHARE,
  isNarrow,
  PANEL,
  panelBounds,
  SIDE,
  sideBounds,
  SUBAGENT_SHARE,
  useStoredWidth,
  useWindowWidth,
} from "./ui/resize";

import "./ui/fonts";
import "./ui/tokens.css";
import "./ui/app.css";
import "./ui/splitter.css";
import "./ui/popmenu.css";
import "./ui/agents.css";
import "./ui/feed.css";
import "./ui/diff.css";
import "./ui/syntax.css";
import "./ui/home.css";
import "./ui/panel/panel.css";
import "./ui/viewer/viewer.css";
import "./ui/sidebar/sidebar.css";

export default function App({ prefs }: { prefs: Preferences }) {
  // Application settings live in the shell: the subscription sets attributes on
  // <html> and redraws the tree when another theme or language is chosen.
  const livePrefs = usePreferences(prefs);
  // Settings float over the window rather than in a separate one: a second window
  // was created from a shell command and on Windows hung the whole program, and it
  // also hid the conversation the person would return to a second later.
  // Which section it stands on, or `null` while it is closed.
  const [settingsAt, setSettingsAt] = useState<SettingsSection | null>(null);
  // Opened as «Settings» from the sidebar, not on a section: a narrow window
  // then shows the list of sections first.
  const [settingsList, setSettingsList] = useState(false);

  // Both items of the Help menu lead to the same screen, on purpose: the row
  // there says that nothing is published to check against yet
  // (`AboutSection`).
  const openAbout = useCallback(() => {
    setSettingsList(false);
    setSettingsAt("about");
  }, []);

  useEffect(() => {
    let live = true;
    const off = onOpenSettings((section) => {
      if (!live) return;
      setSettingsList(false);
      setSettingsAt(section === "tools" ? "tools" : "appearance");
    });
    return () => {
      live = false;
      void off.then((stop) => stop());
    };
  }, []);
  const update = useUpdate();
  // Closing the card hides that version until the application restarts, and
  // only that version: a newer release brings the card back. A download that is
  // running is not hidden — that is where its progress is — and a new attempt
  // brings the card back even if this one was closed.
  const [dismissedUpdate, setDismissedUpdate] = useState<string | null>(null);
  const latest = update.check?.latest ?? null;
  const updateRunning =
    update.installPhase === "downloading" || update.installPhase === "installing";
  const shownUpdate =
    latest !== null && (updateRunning || latest.version !== dismissedUpdate) ? latest : null;
  const notice: UpdateNotice | null =
    shownUpdate === null
      ? null
      : {
          release: shownUpdate,
          phase: update.installPhase,
          percent: update.percent,
          error: update.installError,
          canInstall: update.canInstall,
        };
  // Where the shell can install by itself, «Update» downloads, checks and
  // restarts the application. The stand has nothing to install into, so there
  // the same button opens the installer.
  const installUpdate = useCallback(
    (force = false) => {
      if (update.canInstall) {
        setDismissedUpdate(null);
        update.install(force);
        return;
      }
      const release = update.check?.latest;
      if (release) void openUrl(release.downloadUrl ?? release.url).catch(() => undefined);
    },
    [update],
  );

  // Where the window keeps the system's frame, Help is the system's menu
  // (`core/menu`); where it draws its own, Help is in the title bar below.
  // Rebuilt when the language changes: its labels are the dictionary's, and
  // the menu is the one place a stale language would stay on screen with
  // nothing to redraw it.
  useEffect(() => {
    void setHelpMenu({
      title: t("menu.help"),
      items: [
        { id: "check-updates", text: t("menu.check_updates"), action: openAbout },
        { id: "about", text: t("menu.about"), action: openAbout },
      ],
    }).catch((e: unknown) => console.error("could not build the system menu", e));
  }, [livePrefs.language, openAbout]);

  // The window: its own title bar controls overlay when frameless, over everything else.
  const frame = (body: ReactNode) => (
    <div className={ownTitleBar ? "window window-framed" : "window"}>
      {ownTitleBar && <TitleBar />}
      <div className="window-body">{body}</div>
    </div>
  );

  const [error, setError] = useState<string | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [projects, setProjects] = useState<ProjectEntry[]>([]);
  const [creatingProject, setCreatingProject] = useState(false);
  const [editingProject, setEditingProject] = useState<ProjectEntry | null>(null);
  const [slashCommands, setSlashCommands] = useState<MenuCommand[]>([]);
  const [draft, setDraft] = useState<string | null>(() => readSavedProject(localStorage));
  const composerDraft = useRef<ComposerDraft>(null);
  const [profile, setProfile] = useState<Profile>("code");
  const [chatRoot, setChatRoot] = useState<string | null>(null);
  const [scratchRoot, setScratchRoot] = useState<string | null>(null);
  const [panel, setPanel] = useState<PanelKind | null>(null);
  const [filePanelPath, setFilePanelPath] = useState<string | null>(null);
  const [artifact, setArtifact] = useState<{ session: string; file: SentFile } | null>(null);
  const [planPanel, setPlanPanel] = useState<{ session: string; key: string; plan: string } | null>(null);
  const [planDraft, setPlanDraft] = useState<{ key: string; text: string } | null>(null);
  const [filePanelLocation, setFilePanelLocation] = useState<{ line: number } | null>(null);
  // The subagents the agents panel opens on: those of the plate last pressed.
  const [agentFocus, setAgentFocus] = useState<string[]>([]);
  const [subagentPanelId, setSubagentPanelId] = useState<string | null>(null);
  const [cameFromAgents, setCameFromAgents] = useState(false);
  const openedFileFrom = useRef<PanelKind | null>(null);
  const [sidebarOpen, setSidebarOpen] = useState(true);

  // Widths of the columns a person drags. What is stored is what they
  // chose; what is drawn is that, fitted to the window as it is now.
  const windowWidth = useWindowWidth();
  const [sideChosen, setSideWidth] = useStoredWidth("yaca.width.side");
  const [listChosen, setListWidth] = useStoredWidth("yaca.width.panel");
  const [fileChosen, setFileWidth] = useStoredWidth("yaca.width.file");
  const [subagentChosen, setSubagentWidth] = useStoredWidth("yaca.width.subagent");
  const sideLimits = sideBounds(windowWidth);
  const sideWidth = clamp(sideChosen ?? SIDE.initial, sideLimits);
  // Too narrow for the column: the sidebar is a drawer over the feed, shut
  // until asked for, and it takes no width from the window.
  const narrow = isNarrow(windowWidth);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const shutDrawer = useCallback(() => setDrawerOpen(false), []);
  const sideColumn = !narrow && sidebarOpen ? sideWidth : 0;
  useEffect(() => {
    if (!narrow) setDrawerOpen(false);
  }, [narrow]);

  const failed = useCallback((e: unknown) => setError(String(e)), []);
  const chats = useChats(failed);
  const active = chats.active;
  const currentSession = useRef(active?.id);
  currentSession.current = active?.id;

  const closePanel = useCallback(() => {
    setCameFromAgents(false);
    openedFileFrom.current = null;
    setPanel(null);
  }, []);
  const collapseSidebar = useCallback(() => setSidebarOpen(false), []);
  const closeSettings = useCallback(() => setSettingsAt(null), []);
  const browserColumn = useBrowserColumn({
    session: active?.id ?? null,
    windowWidth,
    sideWidth: sideColumn,
    panelOpen: panel !== null,
    closePanel,
    canFitWithoutSidebar: sidebarOpen && !narrow && bothFit(windowWidth, 0),
    collapseSidebar,
  });
  // Settings and the narrow-screen drawer lie over the whole window, the browser's page included.
  useBrowserCover(settingsAt !== null || (narrow && drawerOpen));

  // On a phone each of these covers the window, and Back closes the one on
  // top, the way it does in any Android app (`ui/back`).
  useBackClose(narrow && drawerOpen, shutDrawer);
  useBackClose(narrow && panel !== null, closePanel);
  useBackClose(narrow && browserColumn.open, browserColumn.close);
  useBackClose(narrow && settingsAt !== null, closeSettings);

  // A manual jump along the feed goes through its window: a block far from the
  // visible area is not marked up, and `getElementById` is dead on it. The jumps
  // here (the header arrows) are also the return via checkpoints, so one handle
  // serves both paths.
  const feedJump = useRef<FeedJump>(null);

  /**
   * Slash commands of the project the person is writing in right now.
   *
   * The list is needed only by the menu: the core expands a command by reading
   * the catalog on every message. That is why it is re-read on the composer's
   * request rather than by a subscription: the project's files live outside the
   * `AgentEvent` stream.
   */
  const homeProject = profile === "chat" ? chatRoot : (draft ?? scratchRoot);
  const project = active?.project ?? homeProject;
  // Clear chat-scoped panel and artifact state when switching conversations.
  useEffect(() => {
    setArtifact(null);
    setPlanPanel(null);
    setPlanDraft(null);
    setFilePanelPath(null);
    setFilePanelLocation(null);
    setAgentFocus([]);
    setSubagentPanelId(null);
    setCameFromAgents(false);
    openedFileFrom.current = null;
    setPanel((now) => (now === "file" || now === "subagent" ? null : now));
  }, [active?.id]);

  // The conversation's images in order — the viewer pages through them.
  const activeFeed = active?.feed ?? null;
  const deliveryCursor = useRef<{ session: string | null; id: string | null }>({ session: null, id: null });
  useEffect(() => {
    const latest = activeFeed ? [...activeFeed.blocks].reverse().find((block) => block.kind === "sent") : undefined;
    const file = latest?.kind === "sent" ? latest.file : null;
    const session = active?.id ?? null;
    const previous = deliveryCursor.current;
    deliveryCursor.current = { session, id: file?.id ?? null };
    // Reopening or switching a chat replays deliveries without stealing the panel.
    if (!session || previous.session !== session || !file || previous.id === file.id) return;
    if (file.renderType === "artifact") {
      setPlanPanel(null);
      setArtifact({ session, file });
      setFilePanelPath(file.name);
      setFilePanelLocation(null);
      setCameFromAgents(false);
      setPanel((now) => {
        if (now !== null && now !== "file") openedFileFrom.current = now;
        return now === null || now === "file" ? "file" : now;
      });
    }
  }, [activeFeed, active?.id]);

  const planCursor = useRef<{ session: string | null; key: string | null }>({ session: null, key: null });
  useEffect(() => {
    const latest = activeFeed ? [...activeFeed.blocks].reverse().find((block) => block.kind === "plan") : undefined;
    const planKey = latest?.kind === "plan" ? latest.key : null;
    const planText = latest?.kind === "plan" ? latest.plan : null;
    const session = active?.id ?? null;
    const previous = planCursor.current;
    planCursor.current = { session, key: planKey };
    // Reopening or switching a chat replays plans without stealing the panel.
    if (!session || previous.session !== session || !planKey || planText === null || previous.key === planKey) return;
    setArtifact(null);
    setPlanPanel({ session, key: planKey, plan: planText });
    setPlanDraft({ key: planKey, text: planText });
    setFilePanelPath(t("plan.title"));
    setFilePanelLocation(null);
    setCameFromAgents(false);
    setPanel((now) => {
      if (now !== null && now !== "file") openedFileFrom.current = now;
      return now === null || now === "file" ? "file" : now;
    });
  }, [activeFeed, active?.id]);
  const gallery = useMemo(() => galleryOf(activeFeed), [activeFeed]);
  const refreshCommands = useCallback(() => {
    if (project === null) return setSlashCommands([]);
    void Promise.all([projectCommands(project), projectSkills(project)]).then(
      ([commands, skills]) => setSlashCommands(withSkills(commands, skills.skills)),
      failed,
    );
  }, [project, failed]);

  useEffect(refreshCommands, [refreshCommands]);
  // The chat's own commands on top of the project's: its MCP servers' prompts.
  const activeMcp = active?.feed.mcp ?? null;
  const chatCommands = useMemo(
    () => [...slashCommands, ...mcpPrompts(activeMcp)],
    [slashCommands, activeMcp],
  );

  const selectProject = useCallback((path: string | null) => {
    setDraft(path);
    writeSavedProject(localStorage, path);
  }, []);

  useEffect(() => {
    // Projects remember the application's global settings: the project itself has
    // no place to keep the list, and it is needed before any project is known.
    void listProjects().then((list) => {
      setProjects(list);
      setDraft((now) => {
        const resolved = resolveInitialProject(now, list);
        if (resolved !== now) writeSavedProject(localStorage, resolved);
        return resolved;
      });
    }, failed);
  }, [failed]);

  useEffect(() => {
    void getChatRoot().then(setChatRoot, failed);
    void getScratchRoot().then(setScratchRoot, failed);
  }, [failed]);

  useEffect(() => {
    if (active && chatRoot) setProfile(active.project === chatRoot ? "chat" : "code");
  }, [active?.id, active?.project, chatRoot]);

  /** Models change in the providers panel and are re-read after it. */
  const refreshProviders = useCallback(() => {
    // The error must not be swallowed: a broken `providers.json` stops the model
    // list, and a silently empty switcher would not explain why it is empty.
    void fetchModels().then(setModels, failed);
  }, [failed]);

  useEffect(refreshProviders, [refreshProviders]);

  // Providers are edited in the settings window, and the model switcher must see
  // that: a list left unchanged after "Ask" is a window lying about the state.
  useEffect(() => {
    let live = true;
    const off = onProviders(() => live && refreshProviders());
    return () => {
      live = false;
      void off.then((stop) => stop());
    };
  }, [refreshProviders]);

  // The top bar's button shows and hides the panel as a whole. It comes back
  // on the tab it was closed on; before any was opened, that is processes.
  const lastPanel = useRef<PanelKind>("processes");
  useEffect(() => {
    if (panel !== null) lastPanel.current = panel;
  }, [panel]);
  const togglePanel = useCallback(
    () => { setAgentFocus([]); setPanel((now) => (now === null ? lastPanel.current : null)); },
    [],
  );

  // --- projects and chats ---------------------------------------------------

  /**
   * "New chat": the window shows this project's home screen.
   *
   * A session is born with the first message, and a button that started it at
   * once would leave an empty row in the list for every "changed my mind".
   * Chats already started go nowhere: they stay in the sidebar next to it.
   */
  const newChat = useCallback(
    (project: string | null) => {
      if (project !== chatRoot) {
        selectProject(project === scratchRoot ? null : project);
      }
      setPanel(null);
      chats.activate(null);
    },
    [chats, chatRoot, scratchRoot, selectProject],
  );

  const addProject = useCallback(() => setCreatingProject(true), []);

  const forgetProject = useCallback(
    async (project: string) => {
      try {
        await dropProject(project);
        const list = await listProjects();
        setProjects(list);
        if (draft === project) selectProject(null);
      } catch (e) {
        failed(e);
      }
    },
    [draft, failed, selectProject],
  );

  // --- feed and composer actions --------------------------------------------

  const humanKeys = useMemo(
    () =>
      active ? visible(active.feed).filter((b) => b.kind === "human").map((b) => b.key) : [],
    [active],
  );

  const send = useCallback(
    (command: Command) => {
      if (active) chats.send(active.id, command);
    },
    [active, chats],
  );

  const jumpTo = useCallback(
    (index: number) => {
      const key = humanKeys[index];
      if (!active || !key) return;
      chats.patch(active.id, { at: index });
      feedJump.current?.jumpTo(key);
    },
    [active, chats, humanKeys],
  );

  const lastCheckpoint = useCallback(
    (kind: "message") => {
      if (!active) return null;
      const points = active.feed.checkpoints;
      for (let i = points.length - 1; i >= 0; i -= 1) {
        if (points[i].reason.type === kind) return points[i].id;
      }
      return null;
    },
    [active],
  );

  const feedActions: FeedActions = {
    answer: (requestId, answer) => send(commands.answerPermission(requestId, answer)),
    answerElicitation: (requestId, reply) => send(commands.answerElicitation(requestId, reply)),
    answerQuestion: (requestId, reply) => send(commands.answerQuestion(requestId, reply)),
    updateTodos: livePrefs.editableTodos ? (items) => send(commands.updateTodos(items)) : undefined,
    previewCheckpoint: (id) => send(commands.previewCheckpoint(id)),
    openCheckpoints: () => setPanel("checkpoints"),
    openProcesses: () => setPanel("processes"),
    restoreCheckpoint: (id) => send(commands.restoreCheckpoint(id)),
    cancelPreview: () => {
      if (active) chats.patch(active.id, { feed: { ...active.feed, preview: null } });
    },
    editSummary: (text) => send(commands.editSummary(text)),
    // The file panel also opens from a file name in the action row.
    openFile: (path, line) => {
      if (panel !== null && panel !== "file") openedFileFrom.current = panel;
      setArtifact(null);
      setPlanPanel(null);
      setFilePanelPath(path);
      setFilePanelLocation(line === undefined ? null : { line });
      setCameFromAgents(false);
      setPanel("file");
    },
    openArtifact: (file) => {
      if (!active) return;
      if (panel !== null && panel !== "file") openedFileFrom.current = panel;
      setPlanPanel(null);
      setArtifact({ session: active.id, file });
      setFilePanelPath(file.name);
      setFilePanelLocation(null);
      setCameFromAgents(false);
      setPanel("file");
    },
    openPlan: (key, plan) => {
      if (!active) return;
      if (panel !== null && panel !== "file") openedFileFrom.current = panel;
      setArtifact(null);
      setPlanPanel({ session: active.id, key, plan });
      setPlanDraft((now) => (now?.key === key ? now : { key, text: plan }));
      setFilePanelPath(t("plan.title"));
      setFilePanelLocation(null);
      setCameFromAgents(false);
      setPanel("file");
    },
    openAgents: (ids) => {
      if (active) {
        const unique = [...new Set(ids.map((id) => subagentIdForCall(active.feed, id)).filter((id): id is string => id !== null))];
        if (unique.length === 1) {
          setSubagentPanelId(unique[0]);
          setPanel("subagent");
          return;
        }
      }
      setAgentFocus(ids);
      setPanel("agents");
    },
    executePlan: (editedPlan) => {
      if (!active) return;
      if (active.feed.state?.mode === "plan") {
        send(commands.setMode("auto"));
      }
      const message = editedPlan
        ? `Execute this edited plan:\n\n${editedPlan}`
        : "Plan approved. Proceed with execution.";
      send(commands.send(message));
    },
    revisePlan: (feedback, editedPlan) => {
      if (!active) return;
      const parts: string[] = [];
      if (editedPlan) parts.push(`Updated plan:\n\n${editedPlan}`);
      if (feedback) parts.push(`Feedback on the plan:\n${feedback}`);
      if (parts.length > 0) send(commands.send(parts.join("\n\n")));
    },
    retry: () => {
      if (!active) return;
      const last = [...visible(active.feed)].reverse().find((b) => b.kind === "human");
      if (last && last.kind === "human") send(commands.send(last.text, last.attachments));
    },
  };

  const composerActions: ComposerActions = {
    send: (text, attachments) => {
      if (!active) return;
      send(commands.send(text, attachments));
    },
    // The core's queue, drawn as it stands. Cancelling sends the id; the
    // list that comes back is what the chips show.
    cancelQueued: (id) => send(commands.cancelQueued(id)),
    // The `@` menu asks the core, and the answer comes back in the feed.
    searchFiles: (query) => send(commands.searchFiles(query)),
    stop: () => send(commands.cancel()),
    setMode: (mode) => send(commands.setMode(mode)),
    setProfile: (profile) => send(commands.setProfile(profile)),
    setBypass: (on) => send(commands.setBypass(on)),
    setModel: (model) => send(commands.setModel(model)),
    setEffort: (effort: Effort) => send(commands.setEffort(effort)),
    // Built-in commands are done by the interface: they are the same actions as
    // the notice bar's and the sidebar's "New chat" row.
    compact: () => send(commands.compact()),
    setAutoCompact: (on) => send(commands.setAutoCompact(on)),
    openCheckpoints: () => setPanel("checkpoints"),
    openMcp: () => setPanel("mcp"),
    openLsp: () => setPanel("lsp"),
    newChat: () => {
      if (active !== null) newChat(active.project);
    },
    // Paths are given relative to the project root: that is what the model sees
    // too, and the attachment card does not stretch with an absolute path.
    pickFiles: hasFileDialogs
      ? async () => {
          const root = active?.feed.state?.projectRoot;
          if (root === undefined) return [];
          const picked = await chooseFiles(root, t("composer.attach"));
          return picked.map((path) => relativeTo(root, path));
        }
      : undefined,
    // Plugins are folders on a machine: without the shell there are none to offer.
    listPlugins: hasFileDialogs ? enabledPlugins : undefined,
    ...imageActions(active?.feed.state?.projectRoot ?? null),
    refreshCommands,
  };

  // --- right panel -----------------------------------------------------------

  const watchProcess = useCallback(
    (id: ProcessId | null) => {
      if (!active) return;
      chats.patch(active.id, { watched: id });
      chats.send(active.id, commands.watchProcess(id));
    },
    [active, chats],
  );

  // ⌥← / ⌥→ step through the files of the current set without closing the panel.
  const shiftFile = useCallback(
    (delta: number) => {
      if (panel !== "file" || !active) return;
      const paths = touchedFiles(active.feed);
      if (paths.length === 0) return;
      const at = paths.indexOf(filePanelPath ?? "");
      const next = Math.min(paths.length - 1, Math.max(0, at === -1 ? 0 : at + delta));
      setArtifact(null);
      setFilePanelPath(paths[next]);
      setFilePanelLocation(null);
    },
    [panel, filePanelPath, active],
  );

  const overlayOpen = settingsAt !== null || creatingProject || editingProject !== null;
  const hasOpenElicitation =
    active?.feed.blocks.some((b) => b.kind === "elicitation" && b.status === "open") ?? false;

  useShortcuts({
    // Esc belongs to an open overlay, permission, question, or elicitation form.
    suspended:
      overlayOpen ||
      active?.feed.request != null ||
      active?.feed.question != null ||
      hasOpenElicitation,
    panelOpen: panel !== null,
    closePanel,
    togglePanel,
    toggleBrowser: browserColumn.supported ? browserColumn.toggle : undefined,
    prevFile: () => shiftFile(-1),
    nextFile: () => shiftFile(1),
    stop: () => {
      if (active?.feed.state?.busy) send(commands.cancel());
    },
    rollbackToPreviousMessage: () => {
      const id = lastCheckpoint("message");
      if (id) send(commands.previewCheckpoint(id));
    },
    nextMode: () => {
      // On the home screen the shortcut is silent: there is no session to send
      // `setMode` to, and the chip there is its own and lives in the `Home` state.
      // The keyboard was never extended to it — all of it hangs here — and this is
      // a visible gap, not a forgotten branch: before the start the mode is picked
      // with the mouse.
      const now = active?.feed.state?.mode;
      if (now === undefined) return;
      composerActions.setMode(MODES[(MODES.indexOf(now) + 1) % MODES.length]);
    },
  });

  // --- layout ---------------------------------------------------------------

  // The sidebar is the same on both screens: what differs is what stands on the right.
  // In the drawer, picking where to go also shuts it: the drawer is a way to
  // get somewhere, not a place to stay.
  const sidebar = (collapsed: boolean) => (
    <Sidebar
      projects={projects}
      onAddProject={addProject}
      onEditProject={setEditingProject}
      profile={profile}
      chatRoot={chatRoot}
      scratchRoot={scratchRoot}
      onProfile={(next) => {
        if (next === profile) return;
        setProfile(next);
        setPanel(null);
        chats.activate(null);
      }}
      chats={chats.chats}
      activeId={active?.id ?? null}
      current={active?.project ?? homeProject}
      // Re-reading the lists makes sense when they may have changed: a chat was
      // opened or closed, a turn ended, and a title changed.
      reload={chats.chats.map((chat) => `${chat.id}:${chat.title}`).join("|")}
      onNewChat={(project) => {
        shutDrawer();
        if (profile === "chat") {
          setPanel(null);
          chats.activate(null);
        } else newChat(project);
      }}
      onOpenSession={(project, id) => {
        shutDrawer();
        void chats.resume(project, id).catch(failed);
      }}
      onCloseChat={(id) => void chats.close(id).catch(failed)}
      onForgetProject={(project) => void forgetProject(project)}
      onOpenSettings={() => {
        shutDrawer();
        setSettingsList(true);
        setSettingsAt("appearance");
      }}
      onCheckUpdates={() => {
        shutDrawer();
        openAbout();
      }}
      onAbout={() => {
        shutDrawer();
        openAbout();
      }}
      update={notice}
      onDismissUpdate={() => setDismissedUpdate(shownUpdate?.version ?? null)}
      onInstallUpdate={() => installUpdate(false)}
      onForceInstallUpdate={() => installUpdate(true)}
      onUpdateDetails={() => {
        shutDrawer();
        openAbout();
      }}
      width={sideWidth}
      bounds={sideLimits}
      onResize={setSideWidth}
      collapsed={collapsed}
      drawer={narrow ? { open: drawerOpen, onShut: shutDrawer } : null}
    />
  );

  const settingsView = <>
    {(creatingProject || editingProject !== null) && <ProjectEditor entry={editingProject} onClose={() => { setCreatingProject(false); setEditingProject(null); }} onSaved={(list, path) => {
      setProjects(list);
      if (creatingProject) {
        selectProject(path);
        chats.activate(null);
      }
    }} />}
    {settingsAt !== null ? (
    <div className="settings-overlay">
      <Settings
        prefs={livePrefs}
        projects={projects}
        currentProject={project === chatRoot || project === scratchRoot ? null : project}
        onProjectsChanged={setProjects}
        currentProvider={active?.feed.state?.provider}
        section={settingsAt}
        onSection={setSettingsAt}
        onClose={closeSettings}
        onNewChat={(root) => { closeSettings(); newChat(root); }}
        narrow={narrow}
        startOnList={settingsList}
      />
    </div>
  ) : null}
  </>;

  // The state arrives together with the open chat, so `null` here means exactly
  // one thing: there is no open chat and the window is on the home screen.
  const state = active?.feed.state ?? null;

  if (active === null || state === null) {
    return frame(
      <Pictures root={project} gallery={gallery}>
      <div className="shell">
        {sidebar(!sidebarOpen)}

        <Home
          models={models}
          commands={slashCommands}
          onRefreshCommands={refreshCommands}
          project={homeProject}
          selectedProject={draft}
          projectEntry={projects.find((entry) => entry.path === homeProject) ?? null}
          projects={projects}
          profile={profile}
          error={error}
          onStart={(path, text, startup, attachments) =>
            void chats.start(path, text, startup, attachments).catch(failed)
          }
          onSelectProject={selectProject}
          onCreateProject={addProject}
          onOpenSettings={() => {
            setSettingsList(false);
            setSettingsAt("providers");
          }}
          onMenu={narrow ? () => setDrawerOpen(true) : undefined}
          onToggleSidebar={narrow ? undefined : () => setSidebarOpen((now) => !now)}
          sidebarOpen={narrow ? drawerOpen : sidebarOpen}
          reserveWindowControls={ownTitleBar}
        />
        {settingsView}
      </div>
      </Pictures>,
    );
  }

  const runningProcesses = active.feed.processes.filter(
    (p) => p.state.type === "running",
  ).length;
  const agentsStatus = tally(agentsOf(active.feed));
  const mcpError = active.feed.mcp?.some((s) => s.status === "failed") ?? false;
  const lspError = active.feed.lsp?.some((s) => s.status === "failed") ?? false;
  const panelAlert =
    agentsStatus.failed > 0 || mcpError || lspError
      ? "error"
      : runningProcesses > 0 || agentsStatus.running > 0
        ? "active"
        : "none";

  // The panel takes what the sidebar and the feed's floor leave it. A file or
  // a subagent side chat is opened to be read and starts wide; lists start narrow.
  const panelLimits = panelBounds(windowWidth, sideColumn + browserColumn.reserve);
  const panelInitial =
    panel === "file"
      ? Math.round(windowWidth * FILE_SHARE)
      : panel === "subagent"
        ? Math.round(windowWidth * SUBAGENT_SHARE)
        : PANEL.initial;
  const panelChosen =
    (panel === "file" ? fileChosen : panel === "subagent" ? subagentChosen : listChosen) ??
    panelInitial;
  const activeSubagent =
    subagentPanelId !== null ? subagentThreadById(active.feed, subagentPanelId) : null;
  // On a phone a panel is a screen of its own: a strip of feed left beside it
  // is too thin to read and only gets tapped by mistake.
  const panelWidth = narrow
    ? windowWidth
    : clamp(panelChosen, panelLimits ?? { min: PANEL.min, max: windowWidth });

  const chatTouchedFiles = touchedFiles(active.feed);

  return frame(
    <Pictures root={project} deliveryRoot={state.deliveryRoot ?? project} gallery={gallery}>
    <div className="shell shell-chat">
      {sidebar(!sidebarOpen)}

      <TopBar
        title={active.title}
        projectRoot={active.project === chatRoot ? null : state.projectRoot}
        noProject={active.project === scratchRoot}
        projectEntry={projects.find((entry) => entry.path === active.project) ?? null}
        folders={[state.projectRoot, ...(active.additionalFolders ?? [])]}
        canGoBack={humanKeys.length > 0 && active.at !== 0}
        canGoForward={active.at >= 0 && active.at < humanKeys.length - 1}
        onBack={() => jumpTo(active.at <= 0 ? humanKeys.length - 1 : active.at - 1)}
        onForward={() => jumpTo(active.at + 1)}
        onRename={(next) => {
          void sessions
            .rename(active.project, active.id, next)
            .then(() => chats.patch(active.id, { title: next }), failed);
        }}
        sidebarOpen={narrow ? drawerOpen : sidebarOpen}
        narrow={narrow}
        panelOpen={panel !== null}
        runningProcesses={runningProcesses}
        panelAlert={panelAlert}
        reserveWindowControls={ownTitleBar}
        onToggleSidebar={() =>
          narrow ? setDrawerOpen(true) : setSidebarOpen((now) => !now)
        }
        onTogglePanel={togglePanel}
        browser={
          browserColumn.supported
            ? {
                open: browserColumn.open,
                busy: browserColumn.state?.busy ?? false,
                onToggle: browserColumn.toggle,
              }
            : null
        }
      />

      <div className="app">

        <Feed
          key={`feed:${active.id}`}
          feed={active.feed}
          actions={feedActions}
          ref={feedJump}
          checkpointPreviewInPanel={panel === "checkpoints"}
          promptShortcutsActive={!overlayOpen}
          planDraft={planDraft}
        />

        <div className="bars">
          <Notices
            feed={active.feed}
            onCompact={() => send(commands.compact())}
            onOpenMcp={() => setPanel("mcp")}
            onOpenLsp={() => setPanel("lsp")}
            onApproveProjectTrust={() => send(commands.approveProjectSettings())}
          />
        </div>

        <Composer
          key={`composer:${active.id}`}
          ref={composerDraft}
          settings={{
            mode: state.mode,
            profile: state.profile,
            provider: state.provider,
            model: state.model,
            effort: state.effort,
            bypass: state.bypass,
            autoCompact: state.autoCompact,
          }}
          busy={state.busy}
          usage={active.feed.usage}
          models={
            state.provider
              ? models.filter((m) => !m.providerId || m.providerId === state.provider)
              : models
          }
          commands={chatCommands}
          queued={active.feed.queued}
          found={active.feed.found}
          actions={composerActions}
          mcp={active.feed.mcp}
          // The draft belongs to the conversation, not the project: a project has
          // several chats, and what is half-written in one must not surface in another.
          draftKey={`yaca.draft.${active.id}`}
        />
      </div>

      {browserColumn.open && (
        <BrowserColumn
          key={active.id}
          session={active.id}
          project={active.project === chatRoot || active.project === scratchRoot ? null : state.projectRoot}
          onDocument={feedActions.openFile}
          onChatContext={(text) => {
            if (currentSession.current === active.id) composerDraft.current?.append(text);
          }}
          state={browserColumn.state}
          width={browserColumn.width}
          bounds={browserColumn.bounds}
          initialWidth={browserColumn.initialWidth}
          reserveWindowControls={false}
          onResize={browserColumn.setWidth}
          onClose={browserColumn.close}
        />
      )}

      {panel !== null && (
        <PanelFrameContext.Provider
          value={{
            current: panel,
            filePath: filePanelPath,
            fileKind:
              artifact?.session === active.id
                ? "artifact"
                : planPanel?.session === active.id
                  ? "plan"
                  : "file",
            onCloseFile: () => {
              setArtifact(null);
              setPlanPanel(null);
              setFilePanelPath(null);
              setFilePanelLocation(null);
              if (lastPanel.current === "file") lastPanel.current = "processes";
              if (panel === "file") {
                if (cameFromAgents) {
                  setCameFromAgents(false);
                  const fallback = openedFileFrom.current === "subagent" ? "subagent" : "agents";
                  openedFileFrom.current = null;
                  setPanel(fallback);
                } else {
                  const fallback = openedFileFrom.current;
                  openedFileFrom.current = null;
                  setPanel(fallback);
                }
              }
            },
            subagentTitle: activeSubagent ? (activeSubagent.title || t("agents.untitled")) : null,
            subagentRunning: activeSubagent?.state === "running",
            onCloseSubagent: () => {
              setSubagentPanelId(null);
              if (lastPanel.current === "subagent") lastPanel.current = "agents";
              if (panel === "subagent") {
                setPanel(agentsOf(active.feed).length > 1 ? "agents" : null);
              }
            },
            hasAgents: agentsOf(active.feed).length > 0,
            agentsStatus,
            runningProcesses,
            mcpError,
            lspError,
            reserveWindowControls: ownTitleBar,
            onSwitch: (next) => {
              setAgentFocus([]);
              setCameFromAgents(false);
              if (next === "file" && panel !== "file") openedFileFrom.current = panel;
              setPanel(next);
            },
            onClose: closePanel,
            width: panelWidth,
            bounds: panelLimits,
            initialWidth: panelInitial,
            onResize:
              panel === "file"
                ? setFileWidth
                : panel === "subagent"
                  ? setSubagentWidth
                  : setListWidth,
          }}
        >
          {panel === "processes" && (
            <ProcessesPanel
              feed={active.feed}
              watched={active.watched}
              onWatch={watchProcess}
              onStop={(id) => send(commands.stopProcess(id))}
            />
          )}

          {panel === "file" && artifact?.session === active.id && project !== null && (
            <ArtifactPanel key={artifact.file.id} file={artifact.file} root={state.deliveryRoot ?? project} />
          )}
          {panel === "file" && artifact?.session !== active.id && planPanel?.session === active.id && (
            <PlanPanel
              key={planPanel.key}
              plan={planPanel.plan}
              draft={planDraft?.key === planPanel.key ? planDraft.text : planPanel.plan}
              busy={active.feed.state?.busy ?? false}
              onChangeDraft={(text) => setPlanDraft({ key: planPanel.key, text })}
              onExecute={(editedPlan) => feedActions.executePlan?.(editedPlan)}
              onRevise={(feedback, editedPlan) => feedActions.revisePlan?.(feedback, editedPlan)}
            />
          )}
          {panel === "file" && artifact?.session !== active.id && planPanel?.session !== active.id && filePanelPath !== null && (
            <FilePanel
              path={filePanelPath}
              location={filePanelLocation}
              feed={active.feed}
              onRead={(path) => send(commands.readFileView(path))}
              onRevertHunk={(path, hunkIndex) => send(commands.revertHunk(path, hunkIndex))}
              touchedFiles={chatTouchedFiles}
              onSelectFile={(path) => {
                setArtifact(null);
                setPlanPanel(null);
                setFilePanelPath(path);
                setFilePanelLocation(null);
              }}
              onBackToAgents={
                cameFromAgents
                  ? () => {
                      const dest = openedFileFrom.current === "subagent" ? "subagent" : "agents";
                      setCameFromAgents(false);
                      openedFileFrom.current = null;
                      setPanel(dest);
                    }
                  : null
              }
            />
          )}

          {panel === "mcp" && (
            <McpPanel
              key={active.id}
              servers={active.feed.mcp}
              onRefresh={() => void chats.refreshMcp(active.id).catch(failed)}
              onReconnect={(server) => send(commands.reconnectMcpServer(server))}
              onApprove={(server) => send(commands.approveMcpServer(server))}
              onLogin={(server) => send(commands.loginMcpServer(server))}
              onLogout={(server) => send(commands.logoutMcpServer(server))}
            />
          )}

          {panel === "lsp" && (
            <LspPanel
              servers={active.feed.lsp}
              onRestart={(server) => send(commands.restartLspServer(server))}
              onEnable={(server, enabled) => send(commands.setLspServerEnabled(server, enabled))}
              onInstall={(server) => send(commands.installLspServer(server))}
            />
          )}

          {panel === "agents" && (
            <AgentsPanel
              key={active.id}
              feed={active.feed}
              focus={agentFocus}
              onOpenChat={(subId) => {
                setSubagentPanelId(subId);
                setPanel("subagent");
              }}
              onOpenFile={(path, line) => {
                setArtifact(null);
                setFilePanelPath(path);
                setFilePanelLocation(line === undefined ? null : { line });
                openedFileFrom.current = "agents";
                setCameFromAgents(true);
                setPanel("file");
              }}
              onRetry={(row) => sendCommand(active.id, commands.send(retryAgentMessage(row)))}
            />
          )}

          {panel === "subagent" && subagentPanelId !== null && (
            <SubagentChatPanel
              key={`${active.id}:${subagentPanelId}`}
              feed={active.feed}
              subagentId={subagentPanelId}
              onBack={() => setPanel("agents")}
              onOpenFile={(path, line) => {
                setArtifact(null);
                setFilePanelPath(path);
                setFilePanelLocation(line === undefined ? null : { line });
                openedFileFrom.current = "subagent";
                setCameFromAgents(true);
                setPanel("file");
              }}
              onRetry={(row) => sendCommand(active.id, commands.send(retryAgentMessage(row)))}
            />
          )}

          {panel === "checkpoints" && (
            <CheckpointsPanel
              feed={active.feed}
              onPreview={feedActions.previewCheckpoint}
              onRestore={feedActions.restoreCheckpoint}
              onCancel={feedActions.cancelPreview}
              onOpenFile={feedActions.openFile}
            />
          )}
        </PanelFrameContext.Provider>
      )}
      {settingsView}
    </div>
    </Pictures>,
  );
}
