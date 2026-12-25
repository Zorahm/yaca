/**
 * Tools (§10): shell, commit attribution, OS sandbox, context compaction, and web access.
 */

import { Check } from "@phosphor-icons/react";
import { useCallback, useEffect, useId, useRef, useState } from "react";

import {
  forgetApiKey,
  installedShells,
  sandboxStatus,
  searchKeySource,
  SEARCH_KEY_ITEM,
  setApiKey,
  type KeySource,
  type NetworkMode,
  type Preferences,
  type SandboxStatus,
  type ShellChoice,
} from "../../core/client";
import { t, type Key } from "../../i18n";
import { ComputerUseSection } from "./ComputerUseSection";
import { VerifySection } from "./VerifySection";
import { Badge, InlineConfirm, SettingsHeader, SettingsSection } from "./Primitives";
import { Row, Segments, Switch } from "./Row";

const SHELL_NAME: Record<ShellChoice, Key> = {
  auto: "tools.shell_auto",
  pwsh: "tools.shell_pwsh",
  windowsPowerShell: "tools.shell_windows",
};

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
  const [sandboxInfo, setSandboxInfo] = useState<SandboxStatus | null>(null);
  const mounted = useRef(true);
  const keyInputId = useId();

  useEffect(() => {
    mounted.current = true;
    let live = true;
    void installedShells().then(
      (list) => live && setShells(list),
      () => live && setShells([]),
    );
    void sandboxStatus().then(
      (info) => live && setSandboxInfo(info),
      () => live && setSandboxInfo(null),
    );
    return () => {
      live = false;
      mounted.current = false;
    };
  }, []);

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

      <SettingsSection title={t("settings.bypass_section")}>
        <div className="set-rows">
          <Row name={t("mode.bypass")} hint={t("tools.bypass_hint")}>
            <Switch
              on={prefs.bypassPermissions}
              label={t("mode.bypass")}
              onChange={(bypassPermissions) => onPatch({ bypassPermissions })}
            />
          </Row>
        </div>
      </SettingsSection>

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

          {prefs.sandbox && (
            <Row
              name={t("tools.sandbox_network")}
              hint={
                sandboxInfo
                  ? `${t("tools.sandbox_network_hint")} ${t("tools.sandbox_backend_status", {
                      backend: sandboxInfo.backend,
                      shell: sandboxInfo.shell,
                    })}`
                  : t("tools.sandbox_network_hint")
              }
            >
              {sandboxInfo && (
                <Badge>
                  {sandboxInfo.networkBrokerReady
                    ? t("tools.sandbox_broker_ready")
                    : t("tools.sandbox_broker_missing")}
                </Badge>
              )}
              <Segments<NetworkMode>
                label={t("tools.sandbox_network")}
                value={prefs.sandboxNetwork}
                options={[
                  { value: "offline", label: t("tools.sandbox_network_offline") },
                  { value: "allowlist-proxy", label: t("tools.sandbox_network_proxy") },
                ]}
                onChange={(sandboxNetwork) => onPatch({ sandboxNetwork })}
              />
            </Row>
          )}

          <Row name={t("tools.auto_compact")} hint={t("tools.auto_compact_hint")}>
            <Switch
              on={prefs.autoCompact}
              label={t("tools.auto_compact")}
              onChange={(autoCompact) => onPatch({ autoCompact })}
            />
          </Row>
        </div>
      </SettingsSection>

      <ComputerUseSection prefs={prefs} onPatch={onPatch} />
      <VerifySection />

      <SettingsSection title={t("settings.web_access")}>
        <div className="set-rows">
          <Row name={t("tools.web_search")} hint={t("tools.web_search_hint")}>
            <Switch
              on={prefs.webSearch}
              label={t("tools.web_search")}
              onChange={(webSearch) => onPatch({ webSearch })}
            />
          </Row>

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
