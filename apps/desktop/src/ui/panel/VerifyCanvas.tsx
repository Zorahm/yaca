/**
 * Live observer canvas for Yaca Verify screencasts.
 *
 * Paints incoming CDP JPEG frames onto `<canvas>` with explicit
 * `screencastFrameAck` backpressure, and overlays a transparent `<svg>` layer
 * rendering the agent's cursor dot, click ripple, highlighted element bbox, and
 * action caption. Observer-only: no user input takeover.
 */

import { useEffect, useRef, useState } from "react";

import { ackVerifyFrame, type VerifyStreamEvent } from "../../core/client";
import { t } from "../../i18n";

export type VerifyOverlayState = {
  action: string;
  label: string;
  x: number | null;
  y: number | null;
  bbox: [number, number, number, number] | null;
  seq: number;
};

export function VerifyCanvas({
  session,
  frame,
  overlay,
}: {
  session: string;
  frame: Extract<VerifyStreamEvent, { type: "screencast_frame" }> | null;
  overlay: VerifyOverlayState | null;
}) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [dimensions, setDimensions] = useState<{ w: number; h: number }>({
    w: frame?.width ?? 1440,
    h: frame?.height ?? 900,
  });

  useEffect(() => {
    if (!frame) return;
    let cancelled = false;
    const img = new Image();
    img.onload = () => {
      if (cancelled) return;
      const canvas = canvasRef.current;
      if (canvas) {
        const w = frame.width || img.naturalWidth || 1440;
        const h = frame.height || img.naturalHeight || 900;
        if (canvas.width !== w || canvas.height !== h) {
          canvas.width = w;
          canvas.height = h;
          setDimensions({ w, h });
        }
        const ctx = canvas.getContext("2d");
        ctx?.drawImage(img, 0, 0, w, h);
      }
      void ackVerifyFrame(session, frame.session_frame_id).catch(() => {});
    };
    img.onerror = () => {
      if (!cancelled) {
        void ackVerifyFrame(session, frame.session_frame_id).catch(() => {});
      }
    };
    img.src = `data:image/jpeg;base64,${frame.jpeg_base64}`;
    return () => {
      cancelled = true;
    };
  }, [session, frame]);

  return (
    <div className="verify-canvas-wrap">
      {frame === null ? (
        <div className="verify-empty-pane">{t("verify.no_frame")}</div>
      ) : (
        <div
          className="verify-stage"
          style={{ aspectRatio: `${dimensions.w} / ${dimensions.h}` }}
        >
          <canvas ref={canvasRef} className="verify-canvas" />
          <svg
            className="verify-overlay"
            viewBox={`0 0 ${dimensions.w} ${dimensions.h}`}
            preserveAspectRatio="xMidYMid meet"
            aria-hidden="true"
          >
            {overlay?.bbox && (
              <rect
                className="verify-overlay-bbox"
                x={overlay.bbox[0]}
                y={overlay.bbox[1]}
                width={overlay.bbox[2]}
                height={overlay.bbox[3]}
                rx={4}
              />
            )}
            {overlay && overlay.x !== null && overlay.y !== null && (
              <g key={overlay.seq}>
                {(overlay.action === "click" || overlay.action === "type") && (
                  <circle
                    className="verify-overlay-ripple"
                    cx={overlay.x}
                    cy={overlay.y}
                    r={18}
                  />
                )}
                <circle
                  className="verify-overlay-cursor"
                  cx={overlay.x}
                  cy={overlay.y}
                  r={7}
                />
              </g>
            )}
          </svg>
          {overlay && (
            <div className="verify-overlay-caption">
              <span className="verify-overlay-action">{overlay.action}</span>
              <span className="verify-overlay-label">{overlay.label}</span>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
