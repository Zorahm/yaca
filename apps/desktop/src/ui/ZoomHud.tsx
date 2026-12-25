/** The zoom level, shown briefly after a shortcut. Not a toast: one plate, reused. */

import "./zoomHud.css";

export function ZoomHud({ percent }: { percent: number | null }) {
  return (
    <div className="zoom-hud" data-show={percent !== null ? "on" : "off"} role="status" aria-live="polite">
      {percent !== null ? `${percent}%` : ""}
    </div>
  );
}
