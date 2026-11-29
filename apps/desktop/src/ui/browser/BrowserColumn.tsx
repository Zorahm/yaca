/** The page is a native WebView2 positioned inside this themed panel. */
import {
  ArrowClockwise, ArrowLeft, ArrowRight, ArrowSquareOut, Camera, Code,
  GearSix, Globe, Minus, Plus, Square, WarningCircle, X, ChatText,
} from "@phosphor-icons/react";
import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";

import { browser, type BrowserState, type BrowserStep, type SessionId } from "../../core/client";
import { t, type Key } from "../../i18n";
import type { Bounds } from "../resize";
import { Splitter } from "../Splitter";
import { BrowserAddress } from "./BrowserAddress";
import { BrowserAccess } from "./BrowserAccess";
import { useCovered } from "./cover";

import "./browser.css";

const PRESETS = ["panel", "mobile", "tablet", "desktop"] as const;
type Preset = (typeof PRESETS)[number];
const LOCAL = ["http://localhost:3000", "http://localhost:5173"];
const ZOOM = [25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
const ERRORS = {
  network: "browser.network",
  certificate: "browser.certificate",
  policy: "browser.blocked",
} as const satisfies Record<string, Key>;

export function BrowserColumn({
  session,
  state,
  project,
  width,
  bounds,
  initialWidth,
  reserveWindowControls = false,
  onResize,
  onClose,
  onDocument,
  onChatContext,
}: {
  session: SessionId;
  state: BrowserState | null;
  project: string | null;
  width: number;
  bounds: Bounds | null;
  initialWidth: number;
  reserveWindowControls?: boolean;
  onResize: (width: number) => void;
  onClose: () => void;
  onDocument: (path: string) => void;
  onChatContext: (text: string) => void;
}) {
  const body = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);
  const tabStrip = useRef<HTMLDivElement>(null);
  const covered = useCovered();
  const [problem, setProblem] = useState<Key | null>(null);
  const [options, setOptions] = useState(false);
  const [preset, setPreset] = useState<Preset>("panel");
  const [focus, setFocus] = useState(0);
  const [opening, setOpening] = useState(false);
  const tabs = state?.tabs ?? [];
  const url = state?.url === "about:blank" ? "" : state?.url ?? "";
  const error = state?.error ?? null;
  const hasPage = !!url && error === null;
  const isWeb = /^https?:\/\//i.test(url);
  const busy = state?.busy ?? false;
  const loading = state?.loading ?? false;
  const disabled = busy || opening;
  const zoom = state?.zoom ?? 100;
  const activePreset: Preset | null = state?.source === "panel"
    ? "panel"
    : state?.source === "model" && preset === "panel"
      ? null
      : preset;
  const emulating = state !== null && (activePreset !== "panel" || state.source === "model");

  usePlacement(body, session, covered || !hasPage);

  useEffect(() => {
    tabStrip.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [state?.activeTab, tabs.length]);

  const run = (work: Promise<unknown>) => {
    setProblem(null);
    return work.catch((err: unknown) => {
      const message = String(err);
      setProblem(message.includes("bad_address") ? "browser.bad_address" :
        message.includes("tab_limit") ? "browser.tab_limit" :
        message.includes("browser_busy") ? "browser.working" : "browser.action_failed");
    });
  };
  const open = (value: string) => {
    setOpening(true);
    void run(browser.open(session, value)).finally(() => setOpening(false));
  };
  const step = (which: BrowserStep) => void run(browser.go(session, which));
  const screenshot = () => void run(browser.screenshot(session, t("browser.screenshot")));
  const share = () => void run(browser.chatContext(session).then(onChatContext));
  const devtools = () => void run(browser.devtools(session));
  const external = () => void run(browser.external(session));
  const changeZoom = (direction: number) => {
    const next = direction === 0 ? 100 : direction > 0
      ? ZOOM.find((level) => level > zoom)
      : ZOOM.filter((level) => level < zoom).pop();
    if (next !== undefined) void run(browser.zoom(session, next));
  };
  const selectPreset = (next: Preset) => {
    setPreset(next);
    void run(browser.viewport(session, next));
  };
  const newTab = () => void run(browser.tab(session, "new"));
  const closeTab = (id = state?.activeTab) => void run(browser.tab(session, "close", id));

  useEffect(() => {
    const shortcut = (event: KeyboardEvent) => {
      if (covered || event.defaultPrevented || !panel.current?.contains(event.target as Node)) return;
      const key = event.key.toLowerCase();
      if (event.ctrlKey && !event.altKey && !event.shiftKey && key === "l" && !disabled) {
        event.preventDefault();
        setFocus((now) => now + 1);
      } else if (key === "f12" && hasPage) {
        event.preventDefault();
        devtools();
      } else if (event.ctrlKey && !event.altKey && !disabled) {
        if (event.shiftKey && key === "s" && hasPage) {
          event.preventDefault();
          screenshot();
        } else if (event.shiftKey && key === "enter" && hasPage) {
          event.preventDefault();
          share();
        } else if (event.shiftKey && key === "o" && hasPage && isWeb) {
          event.preventDefault();
          external();
        } else if (!event.shiftKey && key === "t") {
          event.preventDefault();
          newTab();
        } else if (!event.shiftKey && key === "w" && state !== null) {
          event.preventDefault();
          closeTab();
        } else if (hasPage && ["+", "=", "-", "0"].includes(key)) {
          event.preventDefault();
          changeZoom(key === "0" ? 0 : key === "-" ? -1 : 1);
        }
      }
    };
    document.addEventListener("keydown", shortcut);
    return () => document.removeEventListener("keydown", shortcut);
  });

  return (
    <aside
      ref={panel}
      className={bounds === null ? "browser-dock browser-dock-over" : "browser-dock"}
      style={{ width }}
      aria-label={t("browser.toggle")}
    >
      {bounds !== null && (
        <Splitter edge="left" width={width} bounds={bounds} initial={initialWidth}
          label={t("browser.resize")} onResize={onResize} />
      )}
      <div className="browser" data-agent={busy}>
        <header className={reserveWindowControls ? "browser-tabs win-pad" : "browser-tabs"} data-tauri-drag-region>
          <div className="browser-tab-strip" role="tablist" aria-label={t("browser.pages")} ref={tabStrip} data-tauri-drag-region>
            {tabs.length === 0 ? (
              <div role="tab" aria-selected="true" className="browser-tab browser-tab-active">
                <span className="browser-tab-main">
                  <Globe size={14} />
                  <span>{t("browser.new_tab")}</span>
                </span>
              </div>
            ) : (
              tabs.map((tab) => {
                const active = tab.id === state?.activeTab;
                const label = tab.title || tab.url || t("browser.new_tab");
                return (
                  <div
                    key={tab.id}
                    role="tab"
                    aria-selected={active}
                    className={active ? "browser-tab browser-tab-active" : "browser-tab"}
                  >
                    <button
                      type="button"
                      className="browser-tab-main"
                      title={label}
                      disabled={disabled}
                      onClick={() => !active && void run(browser.tab(session, "select", tab.id))}
                    >
                      {tab.favicon ? <img src={tab.favicon} alt="" /> : <Globe size={14} />}
                      <span>{label}</span>
                    </button>
                    <button
                      type="button"
                      className="browser-tab-close"
                      aria-label={t("browser.close_tab")}
                      title={t("browser.close_tab")}
                      disabled={disabled}
                      onClick={() => closeTab(tab.id)}
                    >
                      <X size={11} />
                    </button>
                  </div>
                );
              })
            )}
          </div>
          <IconButton label={t("browser.new_tab")} shortcut="Ctrl+T" disabled={disabled} onClick={newTab}>
            <Plus size={15} />
          </IconButton>
          <div className="browser-tabs-gap" data-tauri-drag-region />
          <button
            className="browser-close"
            type="button"
            aria-label={t("browser.close")}
            title={t("browser.close")}
            onClick={onClose}
          >
            <X size={14} />
          </button>
        </header>

        <div className="browser-head">
          <IconButton label={t("browser.back")} disabled={disabled || !state?.canGoBack} onClick={() => step("back")}>
            <ArrowLeft size={16} />
          </IconButton>
          <IconButton label={t("browser.forward")} disabled={disabled || !state?.canGoForward} onClick={() => step("forward")}>
            <ArrowRight size={16} />
          </IconButton>
          {loading ? (
            <IconButton label={t("browser.stop")} onClick={() => step("stop")}>
              <Square size={13} weight="fill" />
            </IconButton>
          ) : (
            <IconButton label={t("browser.reload")} disabled={disabled || !url}
              onClick={() => error ? open(url) : step("reload")}>
              <ArrowClockwise size={16} />
            </IconButton>
          )}
          <BrowserAddress key={state?.activeTab} url={url} focus={focus} disabled={disabled} onOpen={open} />
          <div className="browser-tools">
            {emulating && (
              <button
                type="button"
                className="browser-badge"
                title={t("browser.reset_size")}
                disabled={disabled}
                onClick={() => selectPreset("panel")}
              >
                {activePreset && activePreset !== "panel"
                  ? t(`browser.preset_${activePreset}`)
                  : `${Math.round(state.width)}×${Math.round(state.height)}`}
              </button>
            )}
            {zoom !== 100 && (
              <button
                type="button"
                className="browser-badge"
                title={t("browser.zoom_reset")}
                disabled={disabled || !hasPage}
                onClick={() => changeZoom(0)}
              >
                {zoom}%
              </button>
            )}
            <IconButton label={t("browser.screenshot")} shortcut="Ctrl+Shift+S" disabled={disabled || !hasPage} onClick={screenshot}>
              <Camera size={16} />
            </IconButton>
            <IconButton label={t("browser.share")} shortcut="Ctrl+Shift+Enter" disabled={disabled || !hasPage} onClick={share}>
              <ChatText size={16} />
            </IconButton>
            <IconButton label={t("browser.external")} shortcut="Ctrl+Shift+O" disabled={!hasPage || !isWeb} onClick={external}>
              <ArrowSquareOut size={16} />
            </IconButton>
            <IconButton label={t("browser.devtools")} shortcut="F12" disabled={!hasPage} onClick={devtools}>
              <Code size={17} />
              {!!state?.consoleErrors && <span className="browser-errors"
                aria-label={t("browser.console_errors", { count: state.consoleErrors })}>
                {Math.min(state.consoleErrors, 99)}{state.consoleErrors > 99 ? "+" : ""}
              </span>}
            </IconButton>
            <IconButton label={t("browser.settings")} expanded={options} onClick={() => setOptions(!options)}>
              <GearSix size={16} />
            </IconButton>
          </div>
          {loading && <span className="browser-progress" aria-label={t("browser.loading")} role="progressbar" />}
        </div>

        <BrowserAccess session={session} state={state} run={run} />
        {options && (
          <div className="browser-options">
            <div className="browser-presets" role="group" aria-label={t("browser.viewport")}>
              {PRESETS.map((name) => (
                <button
                  key={name}
                  type="button"
                  className="browser-preset"
                  aria-pressed={activePreset === name}
                  disabled={disabled || state === null}
                  onClick={() => selectPreset(name)}
                >
                  {t(`browser.preset_${name}`)}
                </button>
              ))}
              {state !== null && (
                <span className="browser-viewport-size">{Math.round(state.width)}×{Math.round(state.height)}</span>
              )}
            </div>
            <div className="browser-zoom">
              <IconButton label={t("browser.zoom_out")} shortcut="Ctrl+−" disabled={disabled || !hasPage} onClick={() => changeZoom(-1)}>
                <Minus size={14} />
              </IconButton>
              <button type="button" className="btn btn-row" title={t("browser.zoom_reset")} disabled={disabled || !hasPage} onClick={() => changeZoom(0)}>
                {zoom}%
              </button>
              <IconButton label={t("browser.zoom_in")} shortcut="Ctrl++" disabled={disabled || !hasPage} onClick={() => changeZoom(1)}>
                <Plus size={14} />
              </IconButton>
            </div>
          </div>
        )}
        {problem !== null && <div className="browser-problem" role="alert">{t(problem)}</div>}
        <div className="browser-body" ref={body}>
          {error !== null ? (
            <div className="browser-empty" role="alert">
              <WarningCircle size={28} />
              <strong>{t(ERRORS[error])}</strong>
              <span className="browser-error-url">{url}</span>
              <button className="btn" type="button" disabled={disabled} onClick={() => open(url)}>
                {t("browser.retry")}
              </button>
            </div>
          ) : !hasPage && (
            <BrowserHome project={project} recent={state?.recent ?? []} loading={loading || opening}
              disabled={disabled} onOpen={open} onDocument={onDocument} />
          )}
        </div>
      </div>
    </aside>
  );
}

function BrowserHome({ project, recent, loading, disabled, onOpen, onDocument }: {
  project: string | null;
  recent: string[];
  loading: boolean;
  disabled: boolean;
  onOpen: (url: string) => void;
  onDocument: (path: string) => void;
}) {
  const [docs, setDocs] = useState<string[]>([]);
  useEffect(() => {
    if (project === null) return;
    let active = true;
    void browser.projectDocs(project).then((paths) => {
      if (active) setDocs(paths);
    }, () => {
      if (active) setDocs([]);
    });
    return () => { active = false; };
  }, [project]);

  if (loading) {
    return <div className="browser-empty" role="status">{t("browser.loading")}</div>;
  }
  return (
    <div className="browser-empty browser-home">
      <Globe size={28} />
      <strong>{t("browser.new_tab")}</strong>
      <span>{t("browser.empty_body")}</span>
      {recent.length > 0 && (
        <section>
          <h3>{t("browser.recent")}</h3>
          {recent.map((url) => (
            <button className="browser-link" type="button" key={url} title={url}
              disabled={disabled} onClick={() => onOpen(url)}>{url}</button>
          ))}
        </section>
      )}
      <section>
        <h3>{t("browser.local_servers")}</h3>
        {LOCAL.map((url) => (
          <button className="browser-link" type="button" key={url} disabled={disabled}
            onClick={() => onOpen(url)}>{url.replace("http://", "")}</button>
        ))}
      </section>
      {docs.length > 0 && (
        <section>
          <h3>{t("browser.project_docs")}</h3>
          {docs.map((path) => (
            <button className="browser-link" type="button" key={path} onClick={() => onDocument(path)}>{path}</button>
          ))}
        </section>
      )}
    </div>
  );
}

export function IconButton({ label, shortcut, disabled, expanded, onClick, children }: {
  label: string;
  shortcut?: string;
  disabled?: boolean;
  expanded?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button type="button" className="browser-icon" aria-label={label} aria-expanded={expanded}
      title={shortcut ? label + " (" + shortcut + ")" : label} disabled={disabled} onClick={onClick}>
      {children}
    </button>
  );
}

/**
 * Tells the shell where the body of the column is whenever layout shifts.
 *
 * Observes `.browser-body` and its `.shell` ancestor/siblings via `ResizeObserver`
 * and `MutationObserver`, plus `resize` and `"yaca:layout"` events, scheduling a
 * single `requestAnimationFrame` sync on demand instead of spinning every frame.
 */
function usePlacement(body: RefObject<HTMLDivElement | null>, session: SessionId, covered: boolean) {
  useEffect(() => {
    const element = body.current;
    if (element === null) return;

    let frame = 0;
    let last = "";

    const sync = () => {
      const target = body.current;
      if (target === null) return;
      const r = target.getBoundingClientRect();
      const key = covered ? "covered" : `${r.left}:${r.top}:${r.width}:${r.height}`;
      if (key !== last) {
        last = key;
        const rect = covered ? null : { x: r.left, y: r.top, width: r.width, height: r.height };
        browser
          .place(rect === null ? null : session, rect)
          .catch((e: unknown) => console.error("browser placement failed", e));
      }
    };

    const schedule = () => {
      if (frame !== 0) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        sync();
      });
    };

    const shell = element.closest(".shell");
    const ro = new ResizeObserver(schedule);
    const observeShell = () => {
      ro.disconnect();
      ro.observe(element);
      if (shell !== null) {
        ro.observe(shell);
        for (const child of shell.children) ro.observe(child);
      }
    };
    observeShell();

    const mo = shell !== null ? new MutationObserver(() => {
      observeShell();
      schedule();
    }) : null;
    if (shell !== null && mo !== null) mo.observe(shell, { childList: true });

    window.addEventListener("resize", schedule);
    window.addEventListener("yaca:layout", schedule);
    schedule();

    return () => {
      if (frame !== 0) cancelAnimationFrame(frame);
      ro.disconnect();
      mo?.disconnect();
      window.removeEventListener("resize", schedule);
      window.removeEventListener("yaca:layout", schedule);
    };
  }, [body, session, covered]);

  // The column is gone: every page goes out of sight.
  useEffect(
    () => () => {
      browser.place(null, null).catch((e: unknown) => console.error("browser placement failed", e));
    },
    [],
  );
}
