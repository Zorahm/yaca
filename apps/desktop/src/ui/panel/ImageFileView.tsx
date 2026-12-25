/**
 * Interactive image view inside the right-hand FilePanel.
 *
 * Opened when clicking an image filename in an action row (or any workspace
 * image path). Shares zoom, gestures, background toggle, copy and save with
 * the fullscreen viewer (`useImageStage` + `ImageStage`), while keeping the
 * feed live beside it.
 */

import {
  ArrowClockwise,
  ArrowLeft,
  ArrowsInSimple,
  ArrowsOutSimple,
  CaretLeft,
  CaretRight,
  Check,
  Copy,
  DownloadSimple,
} from "@phosphor-icons/react";
import { useContext, useState, type KeyboardEvent } from "react";

import { t } from "../../i18n";
import { plainPath } from "../format";
import { DeliveryRoot, PreviewRoot, PreviewSession } from "../viewer/context";
import { findGalleryIndex } from "../viewer/gallery";
import { ImageStage } from "../viewer/ImageStage";
import { useImageStage } from "../viewer/useImageStage";
import { Panel } from "./Panel";

export function ImageFileView({
  path,
  reloadKey = 0,
  gallery,
  touchedFiles,
  onSelectFile,
  onBackToAgents,
}: {
  path: string;
  reloadKey?: number;
  gallery?: string[];
  touchedFiles?: string[];
  onSelectFile?: (path: string) => void;
  onBackToAgents?: (() => void) | null;
}) {
  const root = useContext(PreviewRoot);
  const deliveryRoot = useContext(DeliveryRoot);
  const session = useContext(PreviewSession);
  const [full, setFull] = useState(false);

  const stageCtrl = useImageStage({
    root,
    deliveryRoot,
    session,
    path,
    reloadKey,
  });

  const galleryList = gallery ?? [];
  const galleryIndex = findGalleryIndex(galleryList, path);
  const useGalleryNav = Boolean(galleryList.length > 1 && galleryIndex !== -1 && onSelectFile);
  const touchedList = touchedFiles ?? [];
  const touchedIndex = touchedList.indexOf(path);
  const useTouchedNav = !useGalleryNav && Boolean(touchedList.length > 1 && onSelectFile);
  const canNav = useGalleryNav || useTouchedNav;

  const stepGallery = (by: number) => {
    if (!useGalleryNav || !onSelectFile) return;
    stageCtrl.gestures.reset();
    stageCtrl.clearFeedback();
    onSelectFile(galleryList[(galleryIndex + by + galleryList.length) % galleryList.length]);
  };

  const canPrevTouched = useTouchedNav && touchedIndex > 0;
  const canNextTouched =
    useTouchedNav && (touchedIndex === -1 ? touchedList.length > 0 : touchedIndex < touchedList.length - 1);

  function onKeyDown(event: KeyboardEvent) {
    if (event.defaultPrevented || (event.target as HTMLElement).closest('[role="menu"]')) return;
    switch (event.key) {
      case "ArrowLeft":
        if (useGalleryNav) stepGallery(-1);
        else return;
        break;
      case "ArrowRight":
        if (useGalleryNav) stepGallery(1);
        else return;
        break;
      case "+":
      case "=":
        stageCtrl.zoomIn();
        break;
      case "-":
        stageCtrl.zoomOut();
        break;
      case "0":
        stageCtrl.fit();
        break;
      case "1":
        stageCtrl.full();
        break;
      case "r":
      case "R":
      // The same key in the Russian keyboard layout.
      case "к":
      case "К":
        stageCtrl.turn();
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  const copiedNow =
    stageCtrl.feedback?.path === path && stageCtrl.feedback.message === "viewer.copied";
  const savedNow =
    stageCtrl.feedback?.path === path && stageCtrl.feedback.message === "viewer.saved";
  const fullLabel = t(full ? "file.shrink" : "file.expand");

  return (
    <Panel full={full} onKeyDown={onKeyDown}>
      <div className="file-bar">
        {onBackToAgents && (
          <button
            type="button"
            className="btn btn-row file-back"
            aria-label={t("panel.back_to_agents")}
            title={t("panel.back_to_agents")}
            onClick={onBackToAgents}
          >
            <ArrowLeft size={13} />
            <span>{t("panel.back_to_agents")}</span>
          </button>
        )}
        <span className="file-path" title={plainPath(path)}>
          {plainPath(path)}
        </span>
        {stageCtrl.loaded && (
          <span className="file-image-dims">
            {stageCtrl.loaded.size.width}×{stageCtrl.loaded.size.height}
          </span>
        )}
        {canNav && onSelectFile && (
          <div className="file-nav">
            {useGalleryNav ? (
              <>
                <button
                  type="button"
                  className="top-icon"
                  aria-label={t("viewer.prev")}
                  title={`${t("viewer.prev")} (Alt+←)`}
                  onClick={() => stepGallery(-1)}
                >
                  <CaretLeft size={14} />
                </button>
                <span className="file-image-count">
                  {t("viewer.count", { at: galleryIndex + 1, of: galleryList.length })}
                </span>
                <button
                  type="button"
                  className="top-icon"
                  aria-label={t("viewer.next")}
                  title={`${t("viewer.next")} (Alt+→)`}
                  onClick={() => stepGallery(1)}
                >
                  <CaretRight size={14} />
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  className="top-icon"
                  aria-label={t("panel.prev_file")}
                  title={`${t("panel.prev_file")} (Alt+←)`}
                  disabled={!canPrevTouched}
                  onClick={() => onSelectFile(touchedList[Math.max(0, touchedIndex - 1)])}
                >
                  <CaretLeft size={14} />
                </button>
                <button
                  type="button"
                  className="top-icon"
                  aria-label={t("panel.next_file")}
                  title={`${t("panel.next_file")} (Alt+→)`}
                  disabled={!canNextTouched}
                  onClick={() =>
                    onSelectFile(touchedList[touchedIndex === -1 ? 0 : touchedIndex + 1])
                  }
                >
                  <CaretRight size={14} />
                </button>
              </>
            )}
          </div>
        )}
        <button
          type="button"
          className="top-icon"
          aria-label={t("file.reload")}
          title={t("file.reload")}
          onClick={stageCtrl.retry}
        >
          <ArrowClockwise size={14} />
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.copy")}
          title={t("viewer.copy")}
          disabled={stageCtrl.actionsDisabled}
          onClick={() => void stageCtrl.runAction("copy")}
        >
          {copiedNow ? <Check size={15} weight="bold" /> : <Copy size={15} />}
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={t("viewer.save")}
          title={t("viewer.save")}
          disabled={stageCtrl.actionsDisabled}
          onClick={() => void stageCtrl.runAction("save")}
        >
          {savedNow ? <Check size={15} weight="bold" /> : <DownloadSimple size={15} />}
        </button>
        <button
          type="button"
          className="top-icon"
          aria-label={fullLabel}
          title={fullLabel}
          onClick={() => setFull(!full)}
        >
          {full ? <ArrowsInSimple size={15} /> : <ArrowsOutSimple size={15} />}
        </button>
      </div>

      <ImageStage path={path} stageCtrl={stageCtrl} />
    </Panel>
  );
}
