/**
 * Home screen §9.1: the window before a session exists.
 *
 * It owns its own state because nothing above it can: the greeting name and the
 * composer's settings are read or chosen before a session — and therefore
 * before `SessionState` — exists. The project is the exception. The sidebar
 * standing next to this screen lists that project's sessions, so the window
 * holds it and hands it down; two answers to «which project» would part ways
 * on the first folder picked. Starting the session goes up to the window too.
 *
 * The composer is the same component the session uses (§9.1), running on
 * settings this screen holds instead of ones the core reports. What is picked
 * here rides into the session with the first message.
 *
 * Provider editing (§10) lives in the panel next to the chips until the
 * settings window exists — an interim step recorded in §16.
 */

import { List } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";

import {
  chooseFiles,
  enabledPlugins,
  hasFileDialogs,
  projectStartup,
  rememberStartup,
  userName,
  type ModelInfo,
  type Startup,
} from "../core/client";
import { t } from "../i18n";
import type { MenuCommand } from "./slash";
import { Composer, type ComposerActions, type ComposerSettings } from "./Composer";
import { relativeTo } from "./format";
import { imageActions } from "./images";
import { hasOpenModal, inComposer } from "./keyboard";
import { MODES } from "./ModeMenu";
import { YakMascot } from "./YakMascot";
import { PanelLeft } from "./yaca-icons";
import type { Profile } from "../core/client";

export function Home({
  models,
  commands,
  onRefreshCommands,
  project,
  selectedProject,
  projectEntry,
  projects,
  profile,
  error,
  onStart,
  onSelectProject,
  onCreateProject,
  onOpenSettings,
  onMenu,
  onToggleSidebar,
  sidebarOpen = true,
  reserveWindowControls = false,
}: {
  models: ModelInfo[];
  /** The project's slash commands §7.3 — the same composer, the same menu. */
  commands: MenuCommand[];
  onRefreshCommands: () => void;
  /** The directory the session will start in: a project, `scratchRoot`, or `chatRoot`. */
  project: string | null;
  /** The user-picked project path in Code mode, or `null` when No Project is selected. */
  selectedProject: string | null;
  projectEntry: import("../core/client").ProjectEntry | null;
  projects: import("../core/client").ProjectEntry[];
  profile: Profile;
  /** A session start error: it comes from the window, not from here. */
  error: string | null;
  onStart: (
    project: string,
    text: string,
    startup: Startup,
    attachments: string[],
  ) => void;
  onSelectProject: (path: string | null) => void;
  onCreateProject: () => void;
  /** The "Set up a provider" button leads to the settings window §10. */
  onOpenSettings: () => void;
  /** Opens the drawer the sidebar is in a narrow window; absent where it is a column. */
  onMenu?: () => void;
  /** Toggles the sidebar column on desktop. */
  onToggleSidebar?: () => void;
  /** Whether the sidebar column is currently open. */
  sidebarOpen?: boolean;
  /** Reserve trailing space for the Windows overlay buttons. */
  reserveWindowControls?: boolean;
}) {
  const [name, setName] = useState<string | null>(null);
  const [startup, setStartup] = useState<Startup | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [keystrokes, setKeystrokes] = useState(0);

  useEffect(() => {
    void userName().then(setName);
  }, []);

  // Provider broadcasts also cover default-model edits: the composer must
  // resolve them again before the first message, without a restart.
  const configured = models.length > 0;
  // What the project itself would start with (§10), under the last pick made
  // here, is the base the composer shows; the human overrides it below,
  // before the first word. With no
  // provider configured the shell refuses, and the composer stays shut with
  // the reason above it.
  useEffect(() => {
    if (project === null) return;
    let current = true;
    projectStartup(project).then(
      (defaults) => {
        if (current) {
          setStartup({ ...defaults, profile });
          setFailure(null);
        }
      },
      (e: unknown) => {
        if (current) setFailure(String(e));
      },
    );
    return () => {
      current = false;
    };
  }, [project, models, profile]);

  const ready = project !== null && startup !== null;
  const settings: ComposerSettings = {
    mode: startup?.mode ?? "auto",
    profile,
    provider: startup?.provider ?? "",
    model: startup?.model ?? "",
    effort: startup?.effort ?? "extra",
    // Bypassing permissions is a decision about a running session, and there is nothing to bypass here.
    bypass: false,
  };

  // A pick is remembered for the next new chat, in this project or another.
  function change(patch: Partial<Startup>) {
    if (startup === null) return;
    const next = { ...startup, ...patch };
    setStartup(next);
    rememberStartup(next).catch((e: unknown) => console.error("could not remember the pick", e));
  }

  const latestChange = useRef(change);
  latestChange.current = change;
  const latestMode = useRef(startup?.mode ?? null);
  latestMode.current = startup?.mode ?? null;

  // Support `Shift+Tab` mode cycling on the home screen before a session exists.
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.isComposing || event.keyCode === 229 || hasOpenModal()) return;
      if (event.key === "Tab" && event.shiftKey && inComposer(event.target)) {
        const current = latestMode.current;
        if (current === null) return;
        event.preventDefault();
        const next = MODES[(MODES.indexOf(current) + 1) % MODES.length];
        latestChange.current({ mode: next });
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const actions: ComposerActions = {
    send: (text, attachments) => {
      if (project !== null && startup !== null) {
        onStart(project, text, { ...startup, profile }, attachments);
      }
    },
    // There is no stop button here: `busy` on the home screen is always false.
    stop: () => {},
    // A count rather than a flag: every keystroke must play the mascot's reaction again.
    typed: () => setKeystrokes((count) => count + 1),
    setMode: (mode) => change({ mode }),
    setProfile: (profile) => change({ profile }),
    setModel: (model, providerId) =>
      change(providerId ? { model, provider: providerId } : { model }),
    setEffort: (effort) => change({ effort }),
    // §7.2: the same `＋` as in a session. The root is known here too — the folder
    // is picked before the first message.
    pickFiles: hasFileDialogs
      ? async () => {
          if (project === null) return [];
          const picked = await chooseFiles(project, t("composer.attach"));
          return picked.map((path) => relativeTo(project, path));
        }
      : undefined,
    // Plugins do not need a session: what a new chat will load is already known.
    // MCP servers do, and there is no row for them on this screen.
    listPlugins: hasFileDialogs ? enabledPlugins : undefined,
    ...imageActions(project),
    // `@` file search (`searchFiles` / `found`) is currently session-scoped in core,
    // so `found` stays `null` on Home until a non-session file search API is wired.
    // §7.3: `/compact` and `/clear` are about the conversation in progress, and
    // there is none here yet. Project commands work: the core expands them, and the
    // first message starts the session already expanded.
    refreshCommands: onRefreshCommands,
  };

  const shown = failure ?? error;

  return (
    <div className="home">
      <header
        className={reserveWindowControls ? "home-top win-pad" : "home-top"}
        data-tauri-drag-region
      >
        {onMenu ? (
          <button
            type="button"
            className="top-icon"
            onClick={onMenu}
            aria-label={t("side.toggle")}
          >
            <List size={16} />
          </button>
        ) : (
          onToggleSidebar && (
            <button
              type="button"
              className="top-icon"
              aria-pressed={sidebarOpen}
              onClick={onToggleSidebar}
              aria-label={t("side.toggle")}
              title={t("side.toggle")}
            >
              <PanelLeft size={16} open={sidebarOpen} />
            </button>
          )
        )}
        <div className="top-gap" data-tauri-drag-region />
      </header>

      <div className="home-body">
        <div className="home-wrap">
          <div className="home-intro">
            <YakMascot keystrokes={keystrokes} />
            <div className="home-copy">
              <div className="home-greeting">
                <h1>{name === null ? t("home.greeting") : t("home.greeting_named", { name })}</h1>
              </div>
              <p className="home-lead">{t(profile === "chat" ? "home.lead_chat" : "home.lead")}</p>
            </div>
          </div>

          {/* Before the first message a provider may be missing, and that is
              said here, not discovered by a refused send (§9.1, §10). */}
          {!configured && (
            <div className="home-note" role="status">
              <span className="home-note-text">
                <b>{t("home.no_provider")}</b> {t("home.no_provider_hint")}
              </span>
              <button className="btn btn-small" onClick={onOpenSettings} title={t("prov.title")}>
                {t("prov.home_button")}
              </button>
            </div>
          )}

          {shown !== null && <div className="home-error">{shown}</div>}

          <Composer
            key={`home:${profile}`}
            settings={settings}
            busy={false}
            usage={null}
            models={models}
            commands={commands}
            queued={[]}
            found={null}
            actions={actions}
            projectPicker={
              profile === "code"
                ? {
                    selected: selectedProject,
                    entry: projectEntry,
                    projects,
                    onSelect: onSelectProject,
                    onCreate: onCreateProject,
                  }
                : undefined
            }
            disabled={!ready}
            draftKey={`yaca.draft.home.${profile}`}
          />

        </div>
      </div>
    </div>
  );
}
