/**
 * The window's own controls overlay (`core/frame`): minimize, maximize/restore,
 * and close buttons floating over the top-right corner of the 40 px horizon.
 *
 * Dragging is handled by `data-tauri-drag-region` on the underlying header strips
 * (`TopBar`, `Home`, `Sidebar`).
 */

import { CopySimple, Minus, Square, X } from "@phosphor-icons/react";
import { useEffect, useState } from "react";

import { windowControls, type WindowControls } from "../core/frame";
import { t } from "../i18n";

import "./titlebar.css";

export function TitleBar(_props: {
  onCheckUpdates?: () => void;
  onAbout?: () => void;
}) {
  const [controls, setControls] = useState<WindowControls | null>(null);
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    let live = true;
    void windowControls().then((answer) => {
      if (live) setControls(answer);
    });
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => controls?.watchMaximized(setMaximized), [controls]);

  if (controls === null) return null;

  return (
    <div className="title-controls-overlay">
      <button
        type="button"
        className="title-button"
        aria-label={t("title.minimize")}
        title={t("title.minimize")}
        onClick={controls.minimize}
      >
        <Minus size={14} />
      </button>
      <button
        type="button"
        className="title-button"
        aria-label={maximized ? t("title.restore") : t("title.maximize")}
        title={maximized ? t("title.restore") : t("title.maximize")}
        onClick={controls.toggleMaximize}
      >
        {maximized ? <CopySimple size={13} /> : <Square size={12} />}
      </button>
      <button
        type="button"
        className="title-button title-close"
        aria-label={t("title.close")}
        title={t("title.close")}
        onClick={controls.close}
      >
        <X size={14} />
      </button>
    </div>
  );
}
