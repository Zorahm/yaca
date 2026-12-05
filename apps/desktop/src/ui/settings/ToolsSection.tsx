/**
 * Tools (§10): shell, commit attribution, OS sandbox, context compaction, and web access.
 */

import { Check } from "@phosphor-icons/react";
import { useCallback, useEffect, useId, useRef, useState } from "react";

import {
  computerOverlayPreview,
  computerOverlayPreviewActive,
  computerOverlaySupported,
  forgetApiKey,
  installedShells,
  onComputerOverlayPreview,
  searchKeySource,
  SEARCH_KEY_ITEM,
  setApiKey,
  type GlowBrightness,
  type GlowStyle,
  type KeySource,
  type OverlayBarDock,
  type Preferences,
  type ShellChoice,
} from "../../core/client";
import { t, type Key } from "../../i18n";
import { Badge, InlineConfirm, SettingsHeader, SettingsSection } from "./Primitives";
import { Row, Segments, Select, Switch } from "./Row";

const SHELL_NAME: Record<ShellChoice, Key> = {
  auto: "tools.shell_auto",
  pwsh: "tools.shell_pwsh",
  windowsPowerShell: "tools.shell_windows",
};

const BRIGHTNESS_OPTIONS: { value: GlowBrightness; key: Key }[] = [
  { value: "soft", key: "tools.cu_brightness_soft" },
  { value: "medium", key: "tools.cu_brightness_medium" },
  { value: "bright", key: "tools.cu_brightness_bright" },
];

const STYLE_OPTIONS: { value: GlowStyle; key: Key }[] = [
  { value: "aurora", key: "tools.cu_style_aurora" },
  { value: "teal", key: "tools.cu_style_teal" },
];

const DOCK_OPTIONS: { value: OverlayBarDock; key: Key }[] = [
  { value: "top-left", key: "tools.cu_dock_top_left" },
  { value: "top-center", key: "tools.cu_dock_top_center" },
  { value: "top-right", key: "tools.cu_dock_top_right" },
  { value: "bottom-left", key: "tools.cu_dock_bottom_left" },
  { value: "bottom-center", key: "tools.cu_dock_bottom_center" },
  { value: "bottom-right", key: "tools.cu_dock_bottom_right" },
];

export function ToolsSection({
  prefs,
  onPatch,
}: {
  prefs: Preferences;
  onPatch: (change: Partial<Preferences>) => void;
}) {
  const [source, setSource] = useState<KeySource | null>(null);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [shells, setShells] = useState<ShellChoice[]>([]);
  const [overlaySupported, setOverlaySupported] = useState(false);
  const [previewing, setPreviewing] = useState(false);
  const mounted = useRef(true);
  const keyInputId = useId();

  useEffect(() => {
    mounted.current = true;
    let live = true;
    void installedShells().then(
      (list) => live && setShells(list),
      () => live && setShells([]),
    );
    void computerOverlaySupported().then(
      (ok) => live && setOverlaySupported(ok),
      () => live && setOverlaySupported(false),
    );
    void computerOverlayPreviewActive().then(
      (active) => live && setPreviewing(active),
      () => undefined,
    );
    const offPreview = onComputerOverlayPreview((active) => {
      if (live) setPreviewing(active);
    });
    return () => {
      live = false;
      mounted.current = false;
      void offPreview.then((stop) => stop());
    };
  }, []);

  const togglePreview = () => {
    const next = !previewing;
    setPreviewing(next);
    void computerOverlayPreview(next).then(
      (actual) => {
        if (mounted.current) setPreviewing(actual);
      },
      () => {
        if (mounted.current) setPreviewing(false);
      },
    );
  };

  const refresh = useCallback((clearError = false) => {
    void searchKeySource().then(
      (next) => {
        if (!mounted.current) return;
        setSource(next);
        if (clearError) setError(null);
      },
      (e: unknown) => {
        if (mounted.current && clearError) setError(String(e));
      },
    );
  }, []);

  useEffect(() => {
    refresh(true);
  }, [refresh]);

  const save = () => {
    const trimmed = value.trim();
    if (busy || trimmed.length === 0) return;
    setBusy(true);
    setError(null);
    void setApiKey(trimmed, SEARCH_KEY_ITEM)
      .then(() => {
        if (mounted.current) setValue("");
      })
      .catch((e: unknown) => {
        if (mounted.current) setError(String(e));
      })
      .finally(() => {
        if (mounted.current) setBusy(false);
        refresh(false);
      });
  };

  const forget = () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    void forgetApiKey(SEARCH_KEY_ITEM)
      .catch((e: unknown) => {
        if (mounted.current) setError(String(e));
      })
      .finally(() => {
        if (mounted.current) setBusy(false);
        refresh(false);
      });
  };

  return (
    <>
      <SettingsHeader title={t("settings.environment")} lede={t("settings.environment_hint")} />

      {error !== null && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}

      <SettingsSection title={t("settings.terminal_git")}>
        <div className="set-rows">
          {shells.length > 0 && (
            <Row name={t("tools.shell")} hint={t("tools.shell_hint")}>
              <Segments<ShellChoice>
                label={t("tools.shell")}
                value={prefs.shell}
                options={(["auto", ...shells] as ShellChoice[]).map((choice) => ({
                  value: choice,
                  label: t(SHELL_NAME[choice]),
                }))}
                onChange={(shell) => onPatch({ shell })}
              />
            </Row>
          )}

          <Row name={t("tools.co_author_commits")} hint={t("tools.co_author_commits_hint")}>
            <Switch
              on={prefs.coAuthorCommits}
              label={t("tools.co_author_commits")}
              onChange={(coAuthorCommits) => onPatch({ coAuthorCommits })}
            />
          </Row>

          <Row name={t("tools.sandbox")} hint={t("tools.sandbox_hint")}>
            <Switch
              on={prefs.sandbox}
              label={t("tools.sandbox")}
              onChange={(sandbox) => onPatch({ sandbox })}
            />
          </Row>

          <Row name={t("tools.auto_compact")} hint={t("tools.auto_compact_hint")}>
            <Switch
              on={prefs.autoCompact}
              label={t("tools.auto_compact")}
              onChange={(autoCompact) => onPatch({ autoCompact })}
            />
          </Row>
        </div>
      </SettingsSection>

      <SettingsSection title={t("settings.computer_use")}>
        <div className="set-rows">
          <Row name={t("tools.computer_use")} hint={t("tools.computer_use_hint")}>
            <Switch
              on={prefs.computerUse}
              label={t("tools.computer_use")}
              onChange={(computerUse) => {
                onPatch({ computerUse });
                if (!computerUse && previewing) {
                  setPreviewing(false);
                  void computerOverlayPreview(false);
                }
              }}
            />
          </Row>

          {prefs.computerUse && overlaySupported && (
            <>
              <Row name={t("tools.cu_glow")} hint={t("tools.cu_glow_hint")}>
                <Switch
                  on={prefs.computerUseGlow}
                  label={t("tools.cu_glow")}
                  onChange={(computerUseGlow) => onPatch({ computerUseGlow })}
                />
              </Row>

              {prefs.computerUseGlow && (
                <>
                  <Row name={t("tools.cu_brightness")} hint={t("tools.cu_brightness_hint")}>
                    <Segments<GlowBrightness>
                      label={t("tools.cu_brightness")}
                      value={prefs.computerUseGlowBrightness}
                      options={BRIGHTNESS_OPTIONS.map((opt) => ({
                        value: opt.value,
                        label: t(opt.key),
                      }))}
                      onChange={(computerUseGlowBrightness) =>
                        onPatch({ computerUseGlowBrightness })
                      }
                    />
                  </Row>

                  <Row name={t("tools.cu_style")} hint={t("tools.cu_style_hint")}>
                    <Segments<GlowStyle>
                      label={t("tools.cu_style")}
                      value={prefs.computerUseGlowStyle}
                      options={STYLE_OPTIONS.map((opt) => ({
                        value: opt.value,
                        label: t(opt.key),
                      }))}
                      onChange={(computerUseGlowStyle) => onPatch({ computerUseGlowStyle })}
                    />
                  </Row>
                </>
              )}

              <Row name={t("tools.cu_bar")} hint={t("tools.cu_bar_hint")}>
                <Switch
                  on={prefs.computerUseBar}
                  label={t("tools.cu_bar")}
                  onChange={(computerUseBar) => onPatch({ computerUseBar })}
                />
              </Row>

              {prefs.computerUseBar && (
                <Row name={t("tools.cu_dock")} hint={t("tools.cu_dock_hint")}>
                  <Select<OverlayBarDock>
                    label={t("tools.cu_dock")}
                    value={prefs.computerUseBarDock}
                    options={[
                      ...DOCK_OPTIONS.map((opt) => ({ value: opt.value, label: t(opt.key) })),
                      ...(prefs.computerUseBarDock === "free"
                        ? [{ value: "free" as const, label: t("tools.cu_dock_free") }]
                        : []),
                    ]}
                    onChange={(computerUseBarDock) =>
                      onPatch({
                        computerUseBarDock,
                        ...(computerUseBarDock !== "free"
                          ? { computerUseBarX: null, computerUseBarY: null }
                          : {}),
                      })
                    }
                  />
                </Row>
              )}

              <Row name={t("tools.cu_ripple")} hint={t("tools.cu_ripple_hint")}>
                <Switch
                  on={prefs.computerUseClickRipple}
                  label={t("tools.cu_ripple")}
                  onChange={(computerUseClickRipple) => onPatch({ computerUseClickRipple })}
                />
              </Row>

              <Row name={t("tools.cu_recordings")} hint={t("tools.cu_recordings_hint")}>
                <Switch
                  on={prefs.computerUseShowInRecordings}
                  label={t("tools.cu_recordings")}
                  onChange={(computerUseShowInRecordings) =>
                    onPatch({ computerUseShowInRecordings })
                  }
                />
              </Row>

              <Row name={t("tools.cu_preview")} hint={t("tools.cu_preview_hint")}>
                <button type="button" className="btn btn-small" onClick={togglePreview}>
                  {t(previewing ? "tools.cu_preview_stop" : "tools.cu_preview_start")}
                </button>
              </Row>
            </>
          )}
        </div>
      </SettingsSection>

      <SettingsSection title={t("settings.web_access")}>
        <div className="set-rows">
          <Row name={t("tools.web_summary")} hint={t("tools.web_summary_hint")}>
            <Switch
              on={prefs.summarizeWebFetch}
              label={t("tools.web_summary")}
              onChange={(summarizeWebFetch) => onPatch({ summarizeWebFetch })}
            />
          </Row>

          <Row name={t("tools.robots")} hint={t("tools.robots_hint")}>
            <Switch
              on={prefs.respectRobots}
              label={t("tools.robots")}
              onChange={(respectRobots) => onPatch({ respectRobots })}
            />
          </Row>

          <div className="set-row set-row-stack">
            <div className="set-key-head">
              <div className="set-row-text">
                <label htmlFor={keyInputId} className="set-row-name">
                  {t("tools.search_key")}
                </label>
                <span className="set-row-hint">{t("tools.search_key_hint")}</span>
              </div>
              <div role="status">
                {source === "keychain" && (
                  <Badge tone="ok">
                    <Check size={11} weight="bold" aria-hidden="true" />
                    {t("prov.key_source_keychain")}
                  </Badge>
                )}
                {source === "environment" && (
                  <Badge tone="ok">
                    <Check size={11} weight="bold" aria-hidden="true" />
                    {t("prov.key_source_environment")}
                  </Badge>
                )}
                {source === "none" && <Badge tone="neutral">{t("prov.key_source_none")}</Badge>}
              </div>
            </div>

            <form
              className="set-key-form"
              onSubmit={(e) => {
                e.preventDefault();
                save();
              }}
            >
              <input
                id={keyInputId}
                className="prov-input prov-input-mono"
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={value}
                onChange={(e) => setValue(e.target.value)}
              />
              <button
                type="submit"
                className="btn btn-small"
                disabled={busy || value.trim().length === 0}
              >
                {t("prov.key_save")}
              </button>
              {source === "keychain" && (
                <InlineConfirm
                  triggerLabel={t("prov.key_forget")}
                  confirmLabel={t("prov.key_forget")}
                  cancelLabel={t("prov.form_cancel")}
                  disabled={busy}
                  onConfirm={forget}
                />
              )}
            </form>
          </div>
        </div>
      </SettingsSection>
    </>
  );
}
