/**
 * About the application: the mark, the version, what it is, and whether a
 * newer release exists.
 */

import { openUrl } from "@tauri-apps/plugin-opener";
import { useEffect, useState } from "react";

import type { Preferences, ReleaseInfo } from "../../core/client";
import { appVersion } from "../../core/menu";
import { locale, t } from "../../i18n";
import { YacaMark } from "../Logo";
import { MarkdownDoc } from "../MarkdownDoc";
import { installErrorKey, updateErrorKey, type UpdateView } from "../update";
import { Badge, SettingsHeader } from "./Primitives";
import { Row, Switch } from "./Row";

export function AboutSection({
  prefs,
  onPatch,
  update,
}: {
  prefs: Preferences;
  onPatch: (change: Partial<Preferences>) => void;
  update: UpdateView;
}) {
  const [version, setVersion] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    appVersion().then(
      (answer) => {
        if (live) setVersion(answer);
      },
      () => {
        if (live) setVersion("");
      },
    );
    return () => {
      live = false;
    };
  }, []);

  const release = update.check?.latest ?? null;
  const running = update.installPhase === "downloading" || update.installPhase === "installing";

  let status: string | null = null;
  let statusState: "ok" | "new" | "error" = "ok";

  if (update.installPhase === "downloading") {
    status =
      update.percent === null
        ? t("about.update_downloading")
        : t("about.update_downloading_percent", { percent: update.percent });
    statusState = "new";
  } else if (update.installPhase === "installing") {
    status = t("about.update_installing");
    statusState = "new";
  } else if (update.checking) {
    // Button label already indicates checking; avoid duplicating text beside it.
    status = null;
  } else if (update.error !== null) {
    status = t(updateErrorKey(update.error));
    statusState = "error";
  } else if (update.installError !== null && release === null) {
    status = t(installErrorKey(update.installError));
    statusState = "error";
  } else if (release !== null) {
    status = t("about.update_available", { version: release.version });
    statusState = "new";
  } else if (update.check !== null) {
    status = t("about.update_latest");
    statusState = "ok";
  }

  return (
    <>
      <SettingsHeader title={t("about.title")} />

      <section className="about-card">
        <div className="about-head">
          <YacaMark size={48} aria-hidden="true" />
          <div className="about-identity">
            <div className="about-name-row">
              <h2 className="about-name">Yaca</h2>
              {version !== null && version !== "" && (
                <Badge tone="neutral" className="about-version">
                  {t("about.version", { version })}
                </Badge>
              )}
            </div>
          </div>
        </div>
        <p className="about-text">{t("about.what")}</p>
        <p className="about-text">{t("about.how")}</p>
      </section>

      <div className="set-rows">
        <Row name={t("about.updates")} hint={t("about.updates_hint")}>
          <div className="about-update-control">
            {status !== null && (
              <span className="about-value" role="status" data-state={statusState}>
                {status}
              </span>
            )}
            <button
              type="button"
              className="btn btn-small"
              disabled={update.checking || running}
              onClick={update.run}
            >
              {update.checking ? t("about.update_checking") : t("about.update_check")}
            </button>
          </div>
        </Row>
        <Row name={t("about.update_auto")} hint={t("about.update_auto_hint")}>
          <Switch
            on={prefs.checkUpdates}
            label={t("about.update_auto")}
            onChange={(checkUpdates) => onPatch({ checkUpdates })}
          />
        </Row>
        <Row name={t("about.license")}>
          <span className="about-value">MIT</span>
        </Row>
      </div>

      {release !== null && <ReleaseCard release={release} view={update} />}
    </>
  );
}

function ReleaseCard({ release, view }: { release: ReleaseInfo; view: UpdateView }) {
  const open = (url: string) => void openUrl(url).catch(() => undefined);
  const published = release.publishedAt === null ? null : new Date(release.publishedAt);
  const date =
    published !== null && !Number.isNaN(published.getTime())
      ? published.toLocaleDateString(locale)
      : null;

  let action: string;
  if (view.installPhase === "installing") action = t("about.update_installing");
  else if (view.installPhase === "downloading")
    action =
      view.percent === null
        ? t("about.update_downloading")
        : t("about.update_downloading_percent", { percent: view.percent });
  else if (view.installError === "busy") action = t("about.update_busy_do");
  else if (view.installPhase === "failed") action = t("about.update_retry");
  else action = t("about.update_install");

  return (
    <section className="about-release" aria-label={release.name}>
      <header className="about-release-head">
        <h2 className="about-release-name">{release.name}</h2>
        <span className="about-release-meta">
          {release.version}
          {release.prerelease && ` · ${t("about.update_prerelease")}`}
          {date !== null && ` · ${date}`}
        </span>
      </header>

      <h3 className="about-release-label">{t("about.update_changes")}</h3>
      <div className="about-release-body">
        {release.changelog === "" ? (
          <p className="about-value">{t("about.update_no_changes")}</p>
        ) : (
          <MarkdownDoc text={release.changelog} />
        )}
      </div>

      {view.installPhase === "downloading" && view.percent !== null && (
        <div className="about-progress" role="progressbar" aria-valuenow={view.percent} aria-valuemin={0} aria-valuemax={100}>
          <div className="about-progress-fill" style={{ width: `${view.percent}%` }} />
        </div>
      )}

      <div className="about-release-actions">
        {view.canInstall ? (
          <button
            type="button"
            className="btn btn-accent btn-small"
            disabled={view.installPhase === "downloading" || view.installPhase === "installing"}
            onClick={() => view.install(view.installError === "busy")}
          >
            {action}
          </button>
        ) : (
          <button
            type="button"
            className="btn btn-accent btn-small"
            onClick={() => open(release.downloadUrl ?? release.url)}
          >
            {t("about.update_download")}
          </button>
        )}
        <button type="button" className="btn btn-small" onClick={() => open(release.url)}>
          {t("about.update_page")}
        </button>
      </div>

      {view.installPhase === "failed" && view.installError !== null && (
        <p className="about-value" data-state="error" role="alert">
          {t(installErrorKey(view.installError))}
        </p>
      )}
    </section>
  );
}
