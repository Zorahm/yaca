/**
 * Universal preview for binary and rich non-text workspace files inside the right-hand FilePanel:
 * PDF, audio, video, fonts, Office documents (DOCX/XLSX/PPTX), ZIP/JAR archives, and generic binaries.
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
  File,
  FileArchive,
  FileAudio,
  FileText,
  Folder,
  MagnifyingGlass,
  X,
} from "@phosphor-icons/react";
import { useContext, useEffect, useMemo, useState } from "react";

import {
  saveWorkspaceFile,
  workspaceFileInfo,
  workspaceFileUrl,
  type WorkspaceFilePreview,
} from "../../../core/client";
import { t, tp } from "../../../i18n";
import { baseName, bytes, plainPath } from "../../format";
import { useCopy } from "../../useCopy";
import { PreviewRoot, PreviewSession } from "../../viewer/context";
import { fileExtension } from "../fileKind";
import { Panel } from "../Panel";

const FONT_SIZES = [12, 16, 24, 36, 48] as const;
const DEFAULT_SAMPLE = "The quick brown fox jumps over the lazy dog — Съешь ещё этих мягких французских булок, да выпей чаю. 0123456789";

export function BinaryFilePreview({
  path,
  reloadKey = 0,
  touchedFiles,
  onSelectFile,
  onBackToAgents,
}: {
  path: string;
  reloadKey?: number;
  touchedFiles?: string[];
  onSelectFile?: (path: string) => void;
  onBackToAgents?: (() => void) | null;
}) {
  const root = useContext(PreviewRoot);
  const session = useContext(PreviewSession);
  const [full, setFull] = useState(false);
  const [nonce, setNonce] = useState(0);
  const [info, setInfo] = useState<WorkspaceFilePreview | "error" | null>(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const { copied, copy } = useCopy();

  useEffect(() => {
    if (root === null) {
      setInfo("error");
      setErrorText(null);
      return;
    }
    let alive = true;
    setInfo(null);
    setErrorText(null);
    workspaceFileInfo(root, path, session).then(
      (result) => {
        if (alive) setInfo(result);
      },
      (err: unknown) => {
        if (alive) {
          setInfo("error");
          setErrorText(err instanceof Error ? err.message : String(err));
        }
      },
    );
    return () => {
      alive = false;
    };
  }, [root, session, path, reloadKey, nonce]);

  useEffect(() => {
    if (!saved) return;
    const timer = window.setTimeout(() => setSaved(false), 2000);
    return () => window.clearTimeout(timer);
  }, [saved]);

  const previewUrl = useMemo(() => {
    if (root === null) return null;
    return workspaceFileUrl(root, path, session, reloadKey + nonce);
  }, [root, path, session, reloadKey, nonce]);

  const fileIndex = touchedFiles ? touchedFiles.indexOf(path) : -1;
  const canNav = Boolean(touchedFiles && touchedFiles.length > 1 && onSelectFile);
  const canPrev = canNav && fileIndex > 0;
  const canNext =
    canNav &&
    touchedFiles !== undefined &&
    (fileIndex === -1 ? touchedFiles.length > 0 : fileIndex < touchedFiles.length - 1);

  const loaded = info !== null && info !== "error" ? info : null;
  const fullLabel = t(full ? "file.shrink" : "file.expand");

  async function onSave() {
    if (root === null || saving) return;
    setSaving(true);
    try {
      const ok = await saveWorkspaceFile(root, path, t("sent.download"), session);
      if (ok) setSaved(true);
    } catch {
      // Save failed.
    } finally {
      setSaving(false);
    }
  }

  return (
    <Panel full={full}>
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
        {loaded && <span className="file-image-dims">{bytes(loaded.size)}</span>}
        {canNav && touchedFiles && onSelectFile && (
          <div className="file-nav">
            <button
              type="button"
              className="top-icon"
              aria-label={t("panel.prev_file")}
              title={`${t("panel.prev_file")} (Alt+←)`}
              disabled={!canPrev}
              onClick={() => onSelectFile(touchedFiles[Math.max(0, fileIndex - 1)])}
            >
              <CaretLeft size={14} />
            </button>
            <button
              type="button"
              className="top-icon"
              aria-label={t("panel.next_file")}
              title={`${t("panel.next_file")} (Alt+→)`}
              disabled={!canNext}
              onClick={() => onSelectFile(touchedFiles[fileIndex === -1 ? 0 : fileIndex + 1])}
            >
              <CaretRight size={14} />
            </button>
          </div>
        )}
        <button
          type="button"
          className="top-icon"
          aria-label={t("file.reload")}
          title={t("file.reload")}
          onClick={() => setNonce((n) => n + 1)}
        >
          <ArrowClockwise size={14} />
        </button>
        {loaded?.text && (
          <button
            type="button"
            className="top-icon"
            aria-label={t(copied ? "feed.copied" : "file.copy")}
            title={t(copied ? "feed.copied" : "file.copy")}
            onClick={() => copy(loaded.text ?? "")}
          >
            {copied ? <Check size={15} weight="bold" /> : <Copy size={15} />}
          </button>
        )}
        {loaded && (
          <button
            type="button"
            className="top-icon"
            aria-label={t("sent.download")}
            title={t("sent.download")}
            disabled={saving}
            onClick={() => void onSave()}
          >
            {saved ? <Check size={15} weight="bold" /> : <DownloadSimple size={15} />}
          </button>
        )}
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

      <div className="panel-file">
        {info === null && <div className="panel-empty">{t("file.loading")}</div>}
        {info === "error" && (
          <div className="panel-empty preview-empty-stack">
            <span>{t("file.unavailable")}</span>
            {errorText && <span className="preview-error-detail">{errorText}</span>}
          </div>
        )}
        {loaded && previewUrl && (
          <BinaryBody
            info={loaded}
            path={path}
            url={previewUrl}
            onSave={() => void onSave()}
            saving={saving}
          />
        )}
      </div>
    </Panel>
  );
}

export function BinaryBody({
  info,
  path,
  url,
  onSave,
  saving,
}: {
  info: WorkspaceFilePreview;
  path: string;
  url: string;
  onSave: () => void;
  saving: boolean;
}) {
  switch (info.kind) {
    case "pdf":
      return (
        <iframe
          className="preview-pdf-frame"
          title={baseName(path)}
          src={url}
        />
      );
    case "audio":
      return (
        <div className="preview-media-center">
          <div className="preview-audio-card">
            <div className="preview-audio-head">
              <span className="preview-format-badge">
                <FileAudio size={16} aria-hidden="true" />
                {fileExtension(path).toUpperCase() || "AUDIO"}
              </span>
              <div className="preview-audio-meta">
                <strong className="preview-card-name">{info.name}</strong>
                <span className="preview-card-sub">
                  {info.mime} · {bytes(info.size)}
                </span>
              </div>
            </div>
            <audio className="preview-audio-player" controls preload="metadata" src={url} />
          </div>
        </div>
      );
    case "video":
      return (
        <div className="preview-video-stage">
          <video className="preview-video-player" controls preload="metadata" src={url} />
        </div>
      );
    case "font":
      return <FontView info={info} url={url} />;
    case "office":
      return <OfficeView info={info} />;
    case "archive":
      return <ArchiveView info={info} />;
    default:
      return (
        <div className="preview-media-center">
          <div className="preview-binary-card">
            <span className="preview-format-badge">
              <File size={16} aria-hidden="true" />
              {fileExtension(path).toUpperCase() || "BIN"}
            </span>
            <strong className="preview-card-name">{info.name}</strong>
            <span className="preview-card-sub">
              {info.mime} · {bytes(info.size)}
            </span>
            <p className="preview-binary-note">{t("file.binary_note")}</p>
            <button type="button" className="btn btn-small" disabled={saving} onClick={onSave}>
              <DownloadSimple size={15} />
              <span>{t("sent.download")}</span>
            </button>
          </div>
        </div>
      );
  }
}

function FontView({ info, url }: { info: WorkspaceFilePreview; url: string }) {
  const [sample, setSample] = useState(DEFAULT_SAMPLE);
  const [family, setFamily] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (typeof FontFace === "undefined") {
      setFailed(true);
      return;
    }
    let alive = true;
    const id = `yaca-preview-font-${Math.random().toString(36).slice(2, 10)}`;
    const face = new FontFace(id, `url("${url}")`);
    setFamily(null);
    setFailed(false);
    face
      .load()
      .then((loaded) => {
        if (!alive) return;
        document.fonts.add(loaded);
        setFamily(id);
      })
      .catch(() => {
        if (alive) setFailed(true);
      });
    return () => {
      alive = false;
      document.fonts.delete(face);
    };
  }, [url]);

  if (failed) {
    return <div className="panel-empty">{t("sent.unavailable")}</div>;
  }

  return (
    <div className="preview-font-scroll">
      <div className="preview-font-head">
        <input
          type="text"
          className="file-search-input"
          value={sample}
          aria-label={t("file.font_sample")}
          placeholder={t("file.font_sample")}
          onChange={(event) => setSample(event.target.value)}
        />
        <span className="preview-meta-pill">{info.mime}</span>
      </div>
      {family === null ? (
        <div className="panel-empty">{t("viewer.loading")}</div>
      ) : (
        <div className="preview-font-waterfall" style={{ fontFamily: `"${family}", var(--sans)` }}>
          {FONT_SIZES.map((size) => (
            <div key={size} className="preview-font-row">
              <span className="preview-font-size">{size}px</span>
              <p className="preview-font-text" style={{ fontSize: `${size}px` }}>
                {sample || DEFAULT_SAMPLE}
              </p>
            </div>
          ))}
          <div className="preview-font-charset">
            <div>ABCDEFGHIJKLMNOPQRSTUVWXYZ</div>
            <div>abcdefghijklmnopqrstuvwxyz</div>
            <div>АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ</div>
            <div>абвгдеёжзийклмнопрстуфхцчшщъыьэюя</div>
            <div>0123456789 !@#$%^&amp;*()-_=+[]{};:&apos;&quot;,./?&lt;&gt;</div>
          </div>
        </div>
      )}
    </div>
  );
}

function OfficeView({ info }: { info: WorkspaceFilePreview }) {
  return (
    <div className="preview-office-scroll">
      <div className="preview-notice">{t("sent.office_text")}</div>
      {info.truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      {info.text && info.text.trim().length > 0 ? (
        <pre className="preview-office-text">{info.text}</pre>
      ) : (
        <p className="preview-office-empty">{t("file.preview_empty")}</p>
      )}
      {info.embeddedImages.length > 0 && (
        <section className="preview-office-media">
          <h3 className="preview-section-title">
            {t("file.embedded_images", { n: info.embeddedImages.length })}
          </h3>
          <div className="preview-office-grid">
            {info.embeddedImages.map((img) => (
              <figure key={img.name} className="preview-office-fig">
                <img src={img.dataUrl} alt={img.name} />
                <figcaption>{img.name}</figcaption>
              </figure>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}

function ArchiveView({ info }: { info: WorkspaceFilePreview }) {
  const [filter, setFilter] = useState("");
  const entries = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return info.archiveEntries;
    return info.archiveEntries.filter((entry) => entry.name.toLowerCase().includes(needle));
  }, [info.archiveEntries, filter]);

  const totalUncompressed = useMemo(
    () => info.archiveEntries.reduce((sum, entry) => sum + entry.size, 0),
    [info.archiveEntries],
  );

  return (
    <div className="preview-table-wrap">
      {info.truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      <div className="preview-subbar">
        <div className="preview-filter">
          <MagnifyingGlass size={13} className="preview-filter-icon" aria-hidden="true" />
          <input
            type="text"
            className="preview-filter-input"
            value={filter}
            placeholder={t("file.filter_entries")}
            aria-label={t("file.filter_entries")}
            onChange={(event) => setFilter(event.target.value)}
          />
          {filter && (
            <button
              type="button"
              className="preview-filter-clear"
              aria-label={t("file.search_close")}
              onClick={() => setFilter("")}
            >
              <X size={12} />
            </button>
          )}
        </div>
        <span className="preview-meta-pill">
          <FileArchive size={12} aria-hidden="true" />
          {tp("file.archive_stats", entries.length, { size: bytes(totalUncompressed) })}
        </span>
      </div>
      <div className="preview-table-scroll">
        <table className="preview-table preview-archive-table">
          <thead>
            <tr>
              <th>{t("file.archive_name")}</th>
              <th className="preview-num-col">{t("file.archive_size")}</th>
            </tr>
          </thead>
          <tbody>
            {entries.map((entry) => (
              <tr key={entry.name}>
                <td className="preview-archive-name">
                  {entry.isDir ? (
                    <Folder size={13} className="preview-entry-icon" aria-hidden="true" />
                  ) : (
                    <FileText size={13} className="preview-entry-icon" aria-hidden="true" />
                  )}
                  <span>{entry.name}</span>
                </td>
                <td className="preview-num-col">{entry.isDir ? "—" : bytes(entry.size)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}
