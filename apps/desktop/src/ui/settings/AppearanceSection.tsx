/** Application appearance, theme, language, notifications, and diff density. */

import { Monitor, Moon, Sun } from "@phosphor-icons/react";
import type { Language, Preferences, Theme } from "../../core/client";
import { LOCALES, LOCALE_CODES, t } from "../../i18n";
import { OptionCards, SettingsHeader, SettingsSection } from "./Primitives";
import { Row, Select, Switch } from "./Row";
import { AppearancePreview } from "./AppearancePreview";
import { ZOOM_DEFAULT, clampZoom, stepZoom } from "../zoom";

export function AppearanceSection({
  prefs,
  onPatch,
}: {
  prefs: Preferences;
  onPatch: (change: Partial<Preferences>) => void;
}) {
  return (
    <>
      <SettingsHeader title={t("settings.general")} lede={t("settings.general_hint")} />

      <SettingsSection title={t("look.theme")} hint={t("look.theme_hint")}>
        <OptionCards<Theme>
          label={t("look.theme")}
          value={prefs.theme}
          columns={3}
          onChange={(theme) => onPatch({ theme })}
          options={[
            {
              value: "paper",
              title: t("look.theme_paper"),
              icon: <Sun size={16} />,
              preview: <ThemeSwatch kind="light" />,
            },
            {
              value: "night",
              title: t("look.theme_night"),
              icon: <Moon size={16} />,
              preview: <ThemeSwatch kind="dark" />,
            },
            {
              value: "system",
              title: t("look.theme_system"),
              icon: <Monitor size={16} />,
              preview: <ThemeSwatch kind="system" />,
            },
          ]}
        />
      </SettingsSection>

      <SettingsSection title={t("look.zoom")}>
        <div className="set-rows">
          <Row name={t("look.zoom")} hint={t("look.zoom_hint")}>
            <div className="segments set-zoom" role="group" aria-label={t("look.zoom")}>
              <button
                type="button"
                className="segment"
                aria-label={t("look.zoom_out")}
                title={t("look.zoom_out")}
                onClick={() => onPatch({ uiZoomPercent: stepZoom(prefs.uiZoomPercent, -1) })}
              >
                −
              </button>
              <span className="set-zoom-value" aria-live="polite">
                {clampZoom(prefs.uiZoomPercent)}%
              </span>
              <button
                type="button"
                className="segment"
                aria-label={t("look.zoom_in")}
                title={t("look.zoom_in")}
                onClick={() => onPatch({ uiZoomPercent: stepZoom(prefs.uiZoomPercent, 1) })}
              >
                +
              </button>
              <button
                type="button"
                className="segment"
                disabled={clampZoom(prefs.uiZoomPercent) === ZOOM_DEFAULT}
                title={t("look.zoom_reset")}
                onClick={() => onPatch({ uiZoomPercent: ZOOM_DEFAULT })}
              >
                100%
              </button>
            </div>
          </Row>
        </div>
      </SettingsSection>

      <SettingsSection title={t("notices.title")} hint={t("notices.lede")}>
        <div className="set-rows">
          <Row name={t("notices.language")} hint={t("notices.language_hint")}>
            <Select<Language>
              label={t("notices.language")}
              value={prefs.language}
              options={[
                { value: "system", label: t("notices.language_system") },
                ...LOCALE_CODES.map((code) => ({ value: code, label: LOCALES[code].name })),
              ]}
              onChange={(language) => onPatch({ language })}
            />
          </Row>

          <Row name={t("notices.toasts")} hint={t("notices.toasts_hint")}>
            <Switch
              on={prefs.notifications}
              label={t("notices.toasts")}
              onChange={(notifications) => onPatch({ notifications })}
            />
          </Row>
        </div>
      </SettingsSection>

      <SettingsSection title={t("look.diff_layout")}>
        <div className="set-rows">
          <Row name={t("look.line_numbers")} hint={t("look.line_numbers_hint")}>
            <Switch
              on={prefs.lineNumbers}
              label={t("look.line_numbers")}
              onChange={(lineNumbers) => onPatch({ lineNumbers })}
            />
          </Row>
        </div>
        <div className="set-diff-cards-wrap">
          <AppearancePreview
            prefs={prefs}
            onSelectCompact={(compact) => onPatch({ compact })}
          />
        </div>
      </SettingsSection>

      <SettingsSection title={t("look.todos")}>
        <div className="set-rows">
          <Row name={t("look.editable_todos")} hint={t("look.editable_todos_hint")}>
            <Switch
              on={prefs.editableTodos}
              label={t("look.editable_todos")}
              onChange={(editableTodos) => onPatch({ editableTodos })}
            />
          </Row>
        </div>
      </SettingsSection>
    </>
  );
}

function ThemeSwatch({ kind }: { kind: "light" | "dark" | "system" }) {
  if (kind === "system") {
    return (
      <div className="set-theme-swatch" aria-hidden="true">
        <div className="set-theme-half" data-preview="light">
          <SwatchContent />
        </div>
        <div className="set-theme-half" data-preview="dark">
          <SwatchContent />
        </div>
      </div>
    );
  }
  return (
    <div
      className={`set-theme-swatch ${kind === "light" ? "set-theme-swatch-light" : "set-theme-swatch-dark"}`}
      aria-hidden="true"
    >
      <SwatchContent />
    </div>
  );
}

function SwatchContent() {
  return (
    <>
      <div className="set-theme-side">
        <div className="set-theme-bar" />
        <div className="set-theme-bar short" />
      </div>
      <div className="set-theme-main">
        <div className="set-theme-pill" />
        <div className="set-theme-card" />
      </div>
    </>
  );
}
