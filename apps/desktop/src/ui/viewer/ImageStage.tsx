/**
 * Reusable interactive image stage and bottom control bar shared by
 * `ImageFileView`, `SvgPreview`, and `ArtifactPanel`.
 */

import {
  ArrowClockwise,
  ArrowsIn,
  Checkerboard,
  Copy,
  DownloadSimple,
  MagnifyingGlassMinus,
  MagnifyingGlassPlus,
} from "@phosphor-icons/react";
import { ContextMenu } from "radix-ui";
import { useState, type ReactNode } from "react";

import { t } from "../../i18n";
import type { useImageStage } from "./useImageStage";
import { percent } from "./zoom";

export type ImageStageController = ReturnType<typeof useImageStage>;

export function ImageStage({
  path,
  stageCtrl,
  showSaveInMenu = true,
  failedAction,
  extraFooter,
}: {
  path: string;
  stageCtrl: ImageStageController;
  showSaveInMenu?: boolean;
  /** Optional custom button rendered beside Retry when loading fails (e.g. switch SVG to Code). */
  failedAction?: ReactNode;
  /** Optional extra status badge on the left of the footer bar. */
  extraFooter?: ReactNode;
}) {
  const [contextOpen, setContextOpen] = useState(false);

  return (
    <div className="panel-file panel-image-body">
      <ContextMenu.Root
        open={contextOpen}
        onOpenChange={(open) => {
          if (open && !stageCtrl.gestures.canOpenMenu()) return;
          if (open) stageCtrl.gestures.reset();
          setContextOpen(open);
        }}
      >
        <ContextMenu.Trigger asChild>
          <div
            ref={stageCtrl.setStage}
            tabIndex={-1}
            data-bg={stageCtrl.bg === "default" ? undefined : stageCtrl.bg}
            className={
              stageCtrl.gestures.dragging
                ? "viewer-stage panel-image-stage viewer-dragging"
                : "viewer-stage panel-image-stage"
            }
            {...stageCtrl.gestures.handlers}
            onPointerDown={(event) => {
              stageCtrl.gestures.handlers.onPointerDown(event);
              if (
                event.pointerType !== "mouse" &&
                !stageCtrl.onImage(stageCtrl.fromCentre(event))
              ) {
                event.preventDefault();
              }
            }}
            onContextMenu={(event) => {
              if (!stageCtrl.onImage(stageCtrl.fromCentre(event))) event.preventDefault();
            }}
            onDoubleClick={(event) => {
              if (!stageCtrl.gestures.isTouch()) {
                stageCtrl.toggleZoom(stageCtrl.fromCentre(event), false);
              }
            }}
          >
            {stageCtrl.image === null && (
              <span className="viewer-note">{t("viewer.loading")}</span>
            )}
            {stageCtrl.image === "failed" && (
              <div
                className="viewer-note viewer-failed"
                onPointerDown={(e) => e.stopPropagation()}
              >
                <span>{t("viewer.failed")}</span>
                <div className="preview-failed-actions">
                  <button type="button" className="btn btn-small" onClick={stageCtrl.retry}>
                    {t("viewer.retry")}
                  </button>
                  {failedAction}
                </div>
              </div>
            )}
            {stageCtrl.loaded !== null && stageCtrl.view !== null && (
              <img
                className="viewer-image"
                src={stageCtrl.loaded.element.src}
                alt=""
                draggable={false}
                style={{
                  width: stageCtrl.loaded.size.width,
                  height: stageCtrl.loaded.size.height,
                  transform: `translate(-50%, -50%) translate(${stageCtrl.view.x}px, ${stageCtrl.view.y}px) scale(${stageCtrl.view.scale}) rotate(${stageCtrl.view.turns * 90}deg)`,
                }}
              />
            )}
          </div>
        </ContextMenu.Trigger>
        <ContextMenu.Content
          className="pop viewer-menu"
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            stageCtrl.stage?.focus({ preventScroll: true });
          }}
        >
          <ContextMenu.Item
            className="pop-item"
            disabled={stageCtrl.actionsDisabled}
            onSelect={() => void stageCtrl.runAction("copy")}
          >
            <Copy size={14} />
            {t("viewer.copy")}
          </ContextMenu.Item>
          {showSaveInMenu && (
            <ContextMenu.Item
              className="pop-item"
              disabled={stageCtrl.actionsDisabled}
              onSelect={() => void stageCtrl.runAction("save")}
            >
              <DownloadSimple size={14} />
              {t("viewer.save")}
            </ContextMenu.Item>
          )}
        </ContextMenu.Content>
      </ContextMenu.Root>

      <footer className="viewer-bar panel-image-bar">
        {extraFooter}
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.zoom_out")}
          title={t("viewer.zoom_out")}
          disabled={stageCtrl.view === null}
          onClick={stageCtrl.zoomOut}
        >
          <MagnifyingGlassMinus size={15} />
        </button>
        <span className="viewer-count">
          {stageCtrl.view === null ? "—" : `${percent(stageCtrl.view)}%`}
        </span>
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.zoom_in")}
          title={t("viewer.zoom_in")}
          disabled={stageCtrl.view === null}
          onClick={stageCtrl.zoomIn}
        >
          <MagnifyingGlassPlus size={15} />
        </button>
        <span className="viewer-gap" />
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.fit")}
          title={t("viewer.fit")}
          aria-pressed={stageCtrl.view !== null && stageCtrl.zoomMode === "fit"}
          disabled={stageCtrl.view === null}
          onClick={stageCtrl.fit}
        >
          <ArrowsIn size={15} />
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.actual")}
          title={t("viewer.actual")}
          aria-pressed={stageCtrl.view !== null && stageCtrl.zoomMode === "actual"}
          disabled={stageCtrl.view === null}
          onClick={stageCtrl.full}
        >
          <span className="viewer-one">1:1</span>
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.rotate")}
          title={t("viewer.rotate")}
          disabled={stageCtrl.view === null}
          onClick={stageCtrl.turn}
        >
          <ArrowClockwise size={15} />
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.bg_toggle")}
          title={t("viewer.bg_toggle")}
          aria-pressed={stageCtrl.bg !== "default"}
          onClick={stageCtrl.cycleBg}
        >
          <Checkerboard size={15} />
        </button>
        {stageCtrl.feedback?.path === path && (
          <span className="panel-image-feedback" role="status">
            {t(stageCtrl.feedback.message)}
          </span>
        )}
      </footer>
    </div>
  );
}
