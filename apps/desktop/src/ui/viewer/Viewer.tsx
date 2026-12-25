/**
 * Image viewer: one for the whole window.
 *
 * Opens from any tile: an attachment in the composer, a message card, or a delivered image.
 * Dialog behaviour belongs to Radix, as for the panels (§1.1): focus trap, `Esc`, roles (§14).
 * Zoom, gestures, and actions live in `useImageStage.ts` so the side FilePanel shares them.
 */

import {
  ArrowClockwise,
  ArrowsIn,
  CaretLeft,
  CaretRight,
  Check,
  Checkerboard,
  Copy,
  DownloadSimple,
  MagnifyingGlassMinus,
  MagnifyingGlassPlus,
  X,
} from "@phosphor-icons/react";
import { ContextMenu, Dialog } from "radix-ui";
import { useCallback, useState, type KeyboardEvent, type ReactNode } from "react";

import { sentImage } from "../../core/sentImage";
import { t } from "../../i18n";
import { useBrowserCover } from "../browser/cover";
import { plainPath } from "../format";
import { DeliveryRoot, OpenImage, PreviewRoot, PreviewSession } from "./context";
import { findGalleryIndex } from "./gallery";
import { useImageStage, type ImageAction } from "./useImageStage";
import { percent } from "./zoom";

/**
 * Gives the window the root for thumbnails and the viewer for everything drawn in it.
 *
 * `gallery` is the conversation's pictures in order. A picture opened from it is paged through
 * it; one opened not from it — an attachment not yet sent — is shown alone.
 */
export function Pictures({
  root,
  deliveryRoot = root,
  session = null,
  gallery,
  children,
}: {
  root: string | null;
  deliveryRoot?: string | null;
  session?: string | null;
  gallery: string[];
  children: ReactNode;
}) {
  const [at, setAt] = useState<{ list: string[]; index: number } | null>(null);
  // The viewer covers the window, and the browser's page with it.
  useBrowserCover(at !== null);

  const open = useCallback(
    (path: string) => {
      const index = findGalleryIndex(gallery, path);
      setAt(index === -1 ? { list: [path], index: 0 } : { list: gallery, index });
    },
    [gallery],
  );

  return (
    <PreviewRoot.Provider value={root}>
      <PreviewSession.Provider value={session}>
        <DeliveryRoot.Provider value={deliveryRoot}>
          <OpenImage.Provider value={open}>
            {children}
            {at !== null && root !== null && (
              <Viewer
                root={root}
                deliveryRoot={deliveryRoot ?? root}
                session={session}
                list={at.list}
                index={at.index}
                onIndex={(index) => setAt({ list: at.list, index })}
                onClose={() => setAt(null)}
              />
            )}
          </OpenImage.Provider>
        </DeliveryRoot.Provider>
      </PreviewSession.Provider>
    </PreviewRoot.Provider>
  );
}

function Viewer({
  root,
  deliveryRoot,
  session,
  list,
  index,
  onIndex,
  onClose,
}: {
  root: string;
  deliveryRoot: string;
  session: string | null;
  list: string[];
  index: number;
  onIndex: (index: number) => void;
  onClose: () => void;
}) {
  const path = list[index];
  const [contextOpen, setContextOpen] = useState(false);

  const stageCtrl = useImageStage({
    root,
    deliveryRoot,
    session,
    path,
    onBackdropTap: onClose,
  });

  const many = list.length > 1;
  const step = (by: number) => {
    stageCtrl.gestures.reset();
    stageCtrl.clearFeedback();
    onIndex((index + by + list.length) % list.length);
  };

  function onKeyDown(event: KeyboardEvent) {
    if (event.defaultPrevented || (event.target as HTMLElement).closest('[role="menu"]')) return;
    switch (event.key) {
      case "ArrowLeft":
        if (many) step(-1);
        break;
      case "ArrowRight":
        if (many) step(1);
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

  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()} modal={true}>
      <Dialog.Portal>
        <Dialog.Overlay className="viewer-overlay" />
        <Dialog.Content
          className="viewer"
          aria-describedby={undefined}
          onKeyDown={onKeyDown}
          onEscapeKeyDown={(e) => e.stopPropagation()}
        >
          <header className="viewer-head">
            <Dialog.Title className="viewer-title">
              {sentImage(path)?.name ?? plainPath(path)}
            </Dialog.Title>
            <span className="viewer-feedback" role="status">
              {stageCtrl.feedback?.path === path && t(stageCtrl.feedback.message)}
            </span>
            <Tool
              label={t("viewer.copy")}
              onClick={() => void stageCtrl.runAction("copy")}
              disabled={stageCtrl.actionsDisabled}
            >
              {copiedNow ? <Check size={15} weight="bold" /> : <Copy size={15} />}
            </Tool>
            <Tool
              label={t("viewer.save")}
              onClick={() => void stageCtrl.runAction("save")}
              disabled={stageCtrl.actionsDisabled}
            >
              {savedNow ? <Check size={15} weight="bold" /> : <DownloadSimple size={15} />}
            </Tool>
            <Dialog.Close
              className="top-icon"
              aria-label={t("common.close")}
              title={t("common.close")}
            >
              <X size={15} />
            </Dialog.Close>
          </header>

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
                  stageCtrl.gestures.dragging ? "viewer-stage viewer-dragging" : "viewer-stage"
                }
                {...stageCtrl.gestures.handlers}
                onPointerDown={(event) => {
                  stageCtrl.gestures.handlers.onPointerDown(event);
                  // Suppress Radix's long-press menu in the margins.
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
                    <button type="button" className="btn btn-small" onClick={stageCtrl.retry}>
                      {t("viewer.retry")}
                    </button>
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
              <ImageActions
                Item={ContextMenu.Item}
                disabled={stageCtrl.actionsDisabled}
                onAction={stageCtrl.runAction}
              />
            </ContextMenu.Content>
          </ContextMenu.Root>

          <footer className="viewer-bar">
            {many && (
              <>
                <Tool label={t("viewer.prev")} onClick={() => step(-1)}>
                  <CaretLeft size={15} />
                </Tool>
                <span className="viewer-count">
                  {t("viewer.count", { at: index + 1, of: list.length })}
                </span>
                <Tool label={t("viewer.next")} onClick={() => step(1)}>
                  <CaretRight size={15} />
                </Tool>
                <span className="viewer-gap" />
              </>
            )}
            <Tool
              label={t("viewer.zoom_out")}
              onClick={stageCtrl.zoomOut}
              disabled={stageCtrl.view === null}
            >
              <MagnifyingGlassMinus size={15} />
            </Tool>
            <span className="viewer-count">
              {stageCtrl.view === null ? "—" : `${percent(stageCtrl.view)}%`}
            </span>
            <Tool
              label={t("viewer.zoom_in")}
              onClick={stageCtrl.zoomIn}
              disabled={stageCtrl.view === null}
            >
              <MagnifyingGlassPlus size={15} />
            </Tool>
            <span className="viewer-gap" />
            <Tool
              label={t("viewer.fit")}
              onClick={stageCtrl.fit}
              disabled={stageCtrl.view === null}
              pressed={stageCtrl.view !== null && stageCtrl.zoomMode === "fit"}
            >
              <ArrowsIn size={15} />
            </Tool>
            <Tool
              label={t("viewer.actual")}
              onClick={stageCtrl.full}
              disabled={stageCtrl.view === null}
              pressed={stageCtrl.view !== null && stageCtrl.zoomMode === "actual"}
            >
              <span className="viewer-one">1:1</span>
            </Tool>
            <Tool
              label={t("viewer.rotate")}
              onClick={stageCtrl.turn}
              disabled={stageCtrl.view === null}
            >
              <ArrowClockwise size={15} />
            </Tool>
            <Tool
              label={t("viewer.bg_toggle")}
              onClick={stageCtrl.cycleBg}
              pressed={stageCtrl.bg !== "default"}
            >
              <Checkerboard size={15} />
            </Tool>
          </footer>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function ImageActions({
  Item,
  disabled,
  onAction,
}: {
  Item: typeof ContextMenu.Item;
  disabled: boolean;
  onAction: (action: ImageAction) => Promise<void>;
}) {
  return (
    <>
      <Item className="pop-item" disabled={disabled} onSelect={() => void onAction("copy")}>
        <Copy size={14} />
        {t("viewer.copy")}
      </Item>
      <Item className="pop-item" disabled={disabled} onSelect={() => void onAction("save")}>
        <DownloadSimple size={14} />
        {t("viewer.save")}
      </Item>
    </>
  );
}

function Tool({
  label,
  onClick,
  disabled = false,
  pressed,
  children,
}: {
  label: string;
  onClick: () => void;
  disabled?: boolean;
  pressed?: boolean;
  children: ReactNode;
}) {
  return (
    <button
      className="top-icon"
      aria-label={label}
      title={label}
      aria-pressed={pressed}
      disabled={disabled}
      onClick={onClick}
    >
      {children}
    </button>
  );
}
