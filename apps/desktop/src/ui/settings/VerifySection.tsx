/**
 * User-level Yaca Verify security settings (stored in `<config_dir>/verify.json`,
 * strictly outside project repositories).
 */

import { useEffect, useState } from "react";

import {
  saveVerifySettings,
  verifySettings,
  type VerifyEnvPolicy,
  type VerifyUserSettings,
} from "../../core/client";
import { t } from "../../i18n";
import { SettingsSection } from "./Primitives";
import { Row, Segments, Switch } from "./Row";

export function VerifySection() {
  const [settings, setSettings] = useState<VerifyUserSettings | null>(null);
  const [allowlistText, setAllowlistText] = useState("");
  const [browserPathText, setBrowserPathText] = useState("");
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    let alive = true;
    void verifySettings().then(
      (loaded) => {
        if (!alive) return;
        setSettings(loaded);
        setAllowlistText(loaded.egressAllowlist.join(", "));
        setBrowserPathText(loaded.browserPath ?? "");
      },
      () => {},
    );
    return () => {
      alive = false;
    };
  }, []);

  if (settings === null) return null;

  const commit = (next: VerifyUserSettings) => {
    setSettings(next);
    setSaved(false);
    void saveVerifySettings(next).then(
      (persisted) => {
        setSettings(persisted);
        setSaved(true);
        window.setTimeout(() => setSaved(false), 1500);
      },
      () => {},
    );
  };

  return (
    <SettingsSection title={t("verify.settings_title")}>
      <div className="set-rows">
        <Row name={t("verify.settings_env_policy")} hint={t("verify.settings_env_policy_hint")}>
          <Segments<VerifyEnvPolicy>
            label={t("verify.settings_env_policy")}
            value={settings.envPolicy}
            options={[
              { value: "block_and_shadow", label: t("verify.settings_env_shadow") },
              { value: "strict_worktree", label: t("verify.settings_env_worktree") },
            ]}
            onChange={(envPolicy) => commit({ ...settings, envPolicy })}
          />
        </Row>

        <Row name={t("verify.settings_egress")} hint={t("verify.settings_egress_hint")}>
          <Switch
            on={settings.blockEgress}
            label={t("verify.settings_egress")}
            onChange={(blockEgress) => commit({ ...settings, blockEgress })}
          />
        </Row>

        <div className="set-row set-row-stack">
          <div className="set-row-text">
            <span className="set-row-name">{t("verify.settings_allowlist")}</span>
            <span className="set-row-hint">{t("verify.settings_allowlist_hint")}</span>
          </div>
          <form
            className="set-key-form"
            onSubmit={(e) => {
              e.preventDefault();
              commit({
                ...settings,
                egressAllowlist: allowlistText
                  .split(",")
                  .map((s) => s.trim())
                  .filter(Boolean),
              });
            }}
          >
            <input
              className="prov-input prov-input-mono"
              value={allowlistText}
              onChange={(e) => setAllowlistText(e.target.value)}
            />
            <button type="submit" className="btn btn-small">
              {saved ? t("verify.settings_saved") : t("verify.settings_save")}
            </button>
          </form>
        </div>

        <div className="set-row set-row-stack">
          <div className="set-row-text">
            <span className="set-row-name">{t("verify.settings_browser_path")}</span>
            <span className="set-row-hint">{t("verify.settings_browser_path_hint")}</span>
          </div>
          <form
            className="set-key-form"
            onSubmit={(e) => {
              e.preventDefault();
              commit({
                ...settings,
                browserPath: browserPathText.trim() || null,
              });
            }}
          >
            <input
              className="prov-input prov-input-mono"
              value={browserPathText}
              onChange={(e) => setBrowserPathText(e.target.value)}
            />
            <button type="submit" className="btn btn-small">
              {saved ? t("verify.settings_saved") : t("verify.settings_save")}
            </button>
          </form>
        </div>

        <Row name={t("verify.settings_strict")} hint={t("verify.settings_strict_hint")}>
          <Switch
            on={settings.strictMode}
            label={t("verify.settings_strict")}
            onChange={(strictMode) => commit({ ...settings, strictMode })}
          />
        </Row>
      </div>
    </SettingsSection>
  );
}
