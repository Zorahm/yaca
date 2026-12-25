/**
 * Sandboxed live HTML preview for the right panel and artifact viewer.
 *
 * Renders HTML inside an opaque-origin `<iframe sandbox="allow-scripts">` with
 * a strict inline CSP, optional responsive viewport widths, and a reload action.
 */

import {
  ArrowClockwise,
  Desktop,
  DeviceMobile,
  DeviceTablet,
} from "@phosphor-icons/react";
import { useMemo, useState } from "react";

import { t } from "../../../i18n";
import { buildSandboxedHtml } from "./htmlSandbox";

type ViewportPreset = "full" | "tablet" | "mobile";

const PRESET_WIDTHS: Record<ViewportPreset, string | undefined> = {
  full: undefined,
  tablet: "768px",
  mobile: "390px",
};

export function HtmlPreview({
  text,
  title,
  truncated = false,
  compact = false,
}: {
  text: string;
  title?: string;
  truncated?: boolean;
  /** Hides the viewport footer when embedded inside a notebook output cell. */
  compact?: boolean;
}) {
  const [viewport, setViewport] = useState<ViewportPreset>("full");
  const [nonce, setNonce] = useState(0);
  const srcDoc = useMemo(() => buildSandboxedHtml(text), [text]);
  const width = PRESET_WIDTHS[viewport];

  return (
    <div className={compact ? "preview-html preview-html-compact" : "preview-html"}>
      {truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      <div className={viewport === "full" ? "preview-html-stage" : "preview-html-stage preview-html-framed"}>
        <iframe
          key={nonce}
          className="preview-html-frame"
          style={width ? { width } : undefined}
          title={title ?? t("file.view_render")}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
          srcDoc={srcDoc}
        />
      </div>
      {!compact && (
        <footer className="viewer-bar panel-image-bar preview-html-bar">
          <div className="file-view" role="group" aria-label={t("file.viewport")}>
            <button
              type="button"
              className="file-view-btn"
              aria-pressed={viewport === "full"}
              title={t("file.viewport_full")}
              onClick={() => setViewport("full")}
            >
              <Desktop size={13} />
              <span>100%</span>
            </button>
            <button
              type="button"
              className="file-view-btn"
              aria-pressed={viewport === "tablet"}
              title={t("file.viewport_tablet")}
              onClick={() => setViewport("tablet")}
            >
              <DeviceTablet size={13} />
              <span>768px</span>
            </button>
            <button
              type="button"
              className="file-view-btn"
              aria-pressed={viewport === "mobile"}
              title={t("file.viewport_mobile")}
              onClick={() => setViewport("mobile")}
            >
              <DeviceMobile size={13} />
              <span>390px</span>
            </button>
          </div>
          <button
            type="button"
            className="top-icon"
            aria-label={t("file.reload")}
            title={t("file.reload")}
            onClick={() => setNonce((n) => n + 1)}
          >
            <ArrowClockwise size={14} />
          </button>
        </footer>
      )}
    </div>
  );
}
