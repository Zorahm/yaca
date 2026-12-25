/**
 * Native local-file cards for artifacts delivered by `Send`.
 *
 * Desktop (Tauri) routes each file through `resolveActionPlan` in
 * `core/presentedFile.ts`: previewable files open in the side panel, office/
 * archive/binary files open via the OS default handler, temp files highlight
 * Save to…, executables never auto-launch (primary action is Reveal, with
 * Open code in panel for text scripts), and deleted files disable open/reveal
 * while keeping Copy path available. Web / non-Tauri environments keep preview
 * and Download unchanged.
 */

import {
  ArrowSquareOut,
  Check,
  Code,
  Copy,
  DotsThree,
  DownloadSimple,
  File,
  FloppyDisk,
  FolderOpen,
  SidebarSimple,
} from "@phosphor-icons/react";
import { DropdownMenu } from "radix-ui";
import { createContext, useContext, useState } from "react";

import type { SentFile as FileDelivery } from "../core/bindings/SentFile";
import {
  downloadSentFile,
  openPresentedFile,
  revealPresentedFile,
  savePresentedFileAs,
  sentFileUrl,
  workspaceFileUrl,
  type PresentedFileStatus,
} from "../core/client";
import { inTauri } from "../core/demo";
import {
  detectDesktopOs,
  fileExtOf,
  isAudioFile,
  isVideoFile,
  resolveActionPlan,
  revealLabelKey,
  type PresentedAction,
} from "../core/presentedFile";
import { sentImagePath } from "../core/sentImage";
import { t, tp } from "../i18n";
import { bytes } from "./format";
import { useCopy } from "./useCopy";
import { DeliveryRoot, PreviewRoot, PreviewSession, useOpenImage } from "./viewer/context";
import "./sent.css";

/** Batch-loaded disk statuses keyed by exact `file.canonicalPath`. */
export const PresentedStatuses = createContext<ReadonlyMap<string, PresentedFileStatus>>(
  new Map(),
);

function isRelativePath(path: string): boolean {
  return !path.startsWith("/") && !path.startsWith("\\") && !/^[a-zA-Z]:[\\/]/.test(path);
}

/** Kept exported for `ArtifactPanel` and web/legacy download actions. */
export function SentDownload({ file, root }: { file: FileDelivery; root: string }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <>
      <button
        type="button"
        className="btn btn-small"
        disabled={busy}
        title={t("sent.download")}
        onClick={() => {
          setBusy(true);
          setError(null);
          void downloadSentFile(root, file.id, file.name)
            .catch((err: unknown) => setError(String(err)))
            .finally(() => setBusy(false));
        }}
      >
        <DownloadSimple size={15} />
        {t("sent.download")}
      </button>
      {error && (
        <span className="sent-error" role="alert">
          {error}
        </span>
      )}
    </>
  );
}

export function SentFileGroup({
  files,
  onOpen,
  onOpenFile,
}: {
  files: FileDelivery[];
  onOpen: (file: FileDelivery) => void;
  onOpenFile?: (path: string, line?: number, mode?: "code" | "diff" | "render") => void;
}) {
  return (
    <div className="sent-group" role="group" aria-label={tp("sent.group_label", files.length)}>
      {files.map((file) => (
        <SentFile
          key={file.id}
          file={file}
          onOpen={onOpen}
          onOpenFile={onOpenFile}
          grouped
        />
      ))}
    </div>
  );
}

export function SentFile({
  file,
  onOpen,
  onOpenFile,
  grouped = false,
  desktopOverride,
  statusOverride,
}: {
  file: FileDelivery;
  onOpen: (file: FileDelivery) => void;
  onOpenFile?: (path: string, line?: number, mode?: "code" | "diff" | "render") => void;
  grouped?: boolean;
  desktopOverride?: boolean;
  statusOverride?: PresentedFileStatus | null;
}) {
  const deliveryRoot = useContext(DeliveryRoot);
  const previewRoot = useContext(PreviewRoot);
  const session = useContext(PreviewSession);
  const statuses = useContext(PresentedStatuses);
  const openImage = useOpenImage();
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { copied, copy } = useCopy(1500);

  const isDesktop = desktopOverride ?? inTauri;
  const os = detectDesktopOs();
  const liveStatus =
    statusOverride !== undefined
      ? statusOverride
      : file.canonicalPath
        ? (statuses.get(file.canonicalPath) ?? null)
        : null;

  const plan = resolveActionPlan({ file, isDesktop, status: liveStatus });
  const liveSize = liveStatus?.exists && liveStatus.sizeBytes !== null ? liveStatus.sizeBytes : file.size;
  const liveMtime = liveStatus?.exists && liveStatus.mtimeMs !== null ? liveStatus.mtimeMs : file.mtimeMs;
  const displayPath = file.displayPath ?? file.name;
  const title = file.title && file.title.trim() !== "" ? file.title : file.name;
  const showPath = displayPath !== title;
  const ext = fileExtOf(file).toUpperCase();
  const hasRoot = deliveryRoot !== null;

  if (!hasRoot && plan.isLegacy && !isDesktop) {
    return <p role="alert">{t("file.unavailable")}</p>;
  }

  const mediaUrl = (() => {
    if (
      isDesktop &&
      file.origin === "workspace" &&
      file.displayPath &&
      isRelativePath(file.displayPath) &&
      previewRoot !== null
    ) {
      return workspaceFileUrl(previewRoot, file.displayPath, session, liveMtime ?? 0);
    }
    if (deliveryRoot !== null) {
      return sentFileUrl(deliveryRoot, file.id, liveMtime);
    }
    return null;
  })();

  const openInPanel = (codeMode = false) => {
    if (plan.isMissing) return;
    if (
      isDesktop &&
      !plan.isLegacy &&
      file.origin === "workspace" &&
      file.displayPath &&
      isRelativePath(file.displayPath) &&
      onOpenFile
    ) {
      onOpenFile(file.displayPath, undefined, codeMode ? "code" : undefined);
      return;
    }
    onOpen(file);
  };

  const runAction = (kind: PresentedAction["kind"]) => {
    setError(null);
    switch (kind) {
      case "open_panel":
      case "preview":
        openInPanel(false);
        return;
      case "open_code_panel":
        openInPanel(true);
        return;
      case "open_system": {
        if (!file.canonicalPath || plan.isExecutable || plan.isMissing) return;
        setBusy(true);
        void openPresentedFile(file.canonicalPath)
          .catch((err: unknown) => setError(String(err)))
          .finally(() => setBusy(false));
        return;
      }
      case "reveal": {
        if (!file.canonicalPath || plan.isMissing) return;
        setBusy(true);
        void revealPresentedFile(file.canonicalPath)
          .catch((err: unknown) => setError(String(err)))
          .finally(() => setBusy(false));
        return;
      }
      case "save_as":
      case "save_copy":
      case "save_to": {
        const label =
          kind === "save_to"
            ? t("sent.save_to")
            : kind === "save_copy"
              ? t("sent.save_copy")
              : t("sent.save_as");
        setBusy(true);
        const task =
          isDesktop && file.canonicalPath && !plan.isMissing
            ? savePresentedFileAs(file.canonicalPath, label)
            : deliveryRoot !== null
              ? downloadSentFile(deliveryRoot, file.id, file.name, label)
              : Promise.resolve(false);
        void task
          .catch((err: unknown) => setError(String(err)))
          .finally(() => setBusy(false));
        return;
      }
      case "download": {
        if (deliveryRoot === null) return;
        setBusy(true);
        void downloadSentFile(deliveryRoot, file.id, file.name)
          .catch((err: unknown) => setError(String(err)))
          .finally(() => setBusy(false));
        return;
      }
      case "copy_path": {
        if (plan.copyValue) copy(plan.copyValue);
        return;
      }
    }
  };

  const actionMeta = (kind: PresentedAction["kind"], compact: boolean) => {
    switch (kind) {
      case "open_panel":
        return { label: t("sent.open_panel"), title: t("sent.open_panel"), icon: SidebarSimple };
      case "open_code_panel":
        return {
          label: t("sent.open_code_panel"),
          title: t("sent.open_code_panel"),
          icon: Code,
        };
      case "preview":
        return { label: t("sent.preview"), title: t("sent.preview"), icon: SidebarSimple };
      case "open_system":
        return {
          label: t(compact ? "sent.open_system" : "sent.open_in_system"),
          title: t("sent.open_in_system"),
          icon: ArrowSquareOut,
        };
      case "reveal":
        return {
          label: t(revealLabelKey(os, compact)),
          title: t(revealLabelKey(os, false)),
          icon: FolderOpen,
        };
      case "save_as":
        return { label: t("sent.save_as"), title: t("sent.save_as"), icon: FloppyDisk };
      case "save_copy":
        return { label: t("sent.save_copy"), title: t("sent.save_copy"), icon: FloppyDisk };
      case "save_to":
        return { label: t("sent.save_to"), title: t("sent.save_to"), icon: FloppyDisk };
      case "download":
        return { label: t("sent.download"), title: t("sent.download"), icon: DownloadSimple };
      case "copy_path":
        return {
          label: t(copied ? "sent.path_copied" : "sent.copy_path"),
          title: t(copied ? "sent.path_copied" : "sent.copy_path"),
          icon: copied ? Check : Copy,
        };
    }
  };

  const renderButton = (action: PresentedAction, isPrimary: boolean, inMenu = false) => {
    // Use compact button labels inside card rows so long Russian/German titles stay readable;
    // tooltips and menu items keep the full descriptive label.
    const compact =
      !inMenu &&
      (action.kind === "open_system" ||
        (action.kind === "reveal" && !(isPrimary && plan.isExecutable)));
    const meta = actionMeta(action.kind, compact);
    const Icon = meta.icon;
    const isBusyDisabled = busy && action.kind !== "copy_path" && action.kind !== "open_panel" && action.kind !== "open_code_panel" && action.kind !== "preview";
    return (
      <button
        key={action.kind}
        type="button"
        className="btn btn-small"
        disabled={action.disabled || isBusyDisabled}
        title={meta.title}
        aria-label={meta.title}
        onClick={(event) => {
          event.stopPropagation();
          runAction(action.kind);
        }}
      >
        <Icon size={14} aria-hidden="true" />
        <span>{meta.label}</span>
      </button>
    );
  };

  const renderOverflowMenu = () => {
    if (plan.overflow.length === 0) return null;
    return (
      <DropdownMenu.Root>
        <DropdownMenu.Trigger asChild>
          <button
            type="button"
            className="sent-icon-btn"
            aria-label={t("sent.more_actions")}
            title={t("sent.more_actions")}
            onClick={(event) => event.stopPropagation()}
          >
            <DotsThree size={16} weight="bold" aria-hidden="true" />
          </button>
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content className="pop" align="end" sideOffset={4}>
            {plan.overflow.map((action) => {
              const meta = actionMeta(action.kind, false);
              const Icon = meta.icon;
              return (
                <DropdownMenu.Item
                  key={action.kind}
                  className="pop-item"
                  disabled={action.disabled}
                  onSelect={() => runAction(action.kind)}
                >
                  <Icon size={14} aria-hidden="true" />
                  <span>{meta.label}</span>
                </DropdownMenu.Item>
              );
            })}
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>
    );
  };

  const showImageThumb = plan.isImage && !plan.isMissing && !failed && mediaUrl !== null;
  const audio = isAudioFile(file) && !plan.isMissing && mediaUrl !== null && !isDesktop;
  const video = isVideoFile(file) && !plan.isMissing && mediaUrl !== null && !isDesktop;
  const onThumbnailClick = () => {
    if (!plan.canClickThumbnail) return;
    if (isDesktop) {
      openInPanel(false);
    } else {
      openImage(sentImagePath(file));
    }
  };

  const cardClass = [
    "sent-card",
    grouped ? "sent-card-grouped" : "",
    plan.isMissing ? "sent-card-missing" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const badges = (
    <>
      {plan.isTemp && <span className="sent-tag">{t("sent.temp_badge")}</span>}
      {plan.isExecutable && <span className="sent-tag sent-tag-exec">{t("sent.exec_badge")}</span>}
    </>
  );

  // Image presentation: compact thumbnail right in the feed with quiet controls below.
  if (showImageThumb) {
    return (
      <article className={cardClass} aria-label={title}>
        <button
          type="button"
          className="sent-picture"
          onClick={onThumbnailClick}
          aria-label={t("viewer.open", { name: title })}
        >
          <img src={mediaUrl} alt={title} onError={() => setFailed(true)} />
        </button>
        <div className="sent-image-bar">
          <div className="sent-image-meta">
            <div className="sent-title-line">
              <strong className="sent-title">{title}</strong>
              {badges}
            </div>
            <div className="sent-meta-line">
              {showPath && (
                <span className="sent-name" title={file.canonicalPath ?? displayPath}>
                  {displayPath}
                </span>
              )}
              <span className="sent-size">{bytes(liveSize)}</span>
            </div>
          </div>
          <div className="sent-actions">
            {plan.secondary.map((action) => renderButton(action, false))}
            {renderOverflowMenu()}
          </div>
        </div>
        {file.caption && <p className="sent-caption">{file.caption}</p>}
        {error && (
          <p className="sent-error" role="alert">
            {error}
          </p>
        )}
      </article>
    );
  }

  // Document, archive, temp, executable, missing, or generic artifact card:
  // clean two-row horizontal layout with extension badge, title/path+size, and actions.
  const canClickRow =
    plan.primary !== null && !plan.primary.disabled && plan.primary.kind !== "copy_path";

  return (
    <article className={cardClass} aria-label={title}>
      <div
        className={canClickRow ? "sent-row sent-row-clickable" : "sent-row"}
        onClick={canClickRow ? () => runAction(plan.primary!.kind) : undefined}
      >
        <div className="sent-row-head">
          <span
            className={[
              "sent-format",
              plan.isMissing ? "sent-format-muted" : "",
              plan.isExecutable && !plan.isMissing ? "sent-format-exec" : "",
            ]
              .filter(Boolean)
              .join(" ")}
          >
            {ext || <File size={16} aria-hidden="true" />}
          </span>
          <div className="sent-details">
            <div className="sent-title-line">
              <strong className="sent-title">{title}</strong>
              {badges}
            </div>
            <div className="sent-meta-line">
              {showPath && (
                <span className="sent-name" title={file.canonicalPath ?? displayPath}>
                  {displayPath}
                </span>
              )}
              <span className="sent-size">{bytes(liveSize)}</span>
            </div>
          </div>
        </div>
        <div className="sent-actions" onClick={(event) => event.stopPropagation()}>
          {plan.primary && renderButton(plan.primary, true)}
          {plan.secondary.map((action) => renderButton(action, false))}
          {renderOverflowMenu()}
        </div>
      </div>
      {file.caption && <p className="sent-caption">{file.caption}</p>}
      {plan.isMissing && <p className="sent-status-note">{t("sent.missing")}</p>}
      {plan.isExecutable && !plan.isMissing && (
        <p className="sent-exec-note">{t("sent.exec_hint")}</p>
      )}
      {audio && (
        <audio
          controls
          preload="metadata"
          src={mediaUrl}
          aria-label={title}
          onError={() => setFailed(true)}
        />
      )}
      {video && (
        <video
          controls
          preload="metadata"
          src={mediaUrl}
          aria-label={title}
          onError={() => setFailed(true)}
        />
      )}
      {!isDesktop && file.renderType === "attachment" && (
        <code className="sent-hash">SHA-256 {file.sha256}</code>
      )}
      {failed && !plan.isMissing && (
        <p className="sent-error" role="alert">
          {t("sent.unavailable")}
        </p>
      )}
      {error && (
        <p className="sent-error" role="alert">
          {error}
        </p>
      )}
    </article>
  );
}
