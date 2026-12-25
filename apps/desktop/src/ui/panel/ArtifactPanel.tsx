import { ArrowsInSimple, ArrowsOutSimple, ArrowSquareOut, Check, Code, Copy, Eye, FloppyDisk, FolderOpen } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import type { SentFile } from "../../core/bindings/SentFile";
import { openPresentedFile, revealPresentedFile, savePresentedFileAs, sentFileUrl, sentPreview } from "../../core/client";
import { inTauri } from "../../core/demo";
import { detectDesktopOs, isExecutableFile, isTextScriptFile, revealLabelKey } from "../../core/presentedFile";
import { sentImagePath } from "../../core/sentImage";
import { t } from "../../i18n";
import { CodeBlock } from "../CodeBlock";
import { MarkdownDoc } from "../MarkdownDoc";
import { SentDownload } from "../SentFile";
import { useCopy } from "../useCopy";
import { ImageStage } from "../viewer/ImageStage";
import { useImageStage } from "../viewer/useImageStage";
import { Panel } from "./Panel";
import { HtmlPreview } from "./previews/HtmlPreview";
import { JsonPreview } from "./previews/JsonPreview";
import { NotebookPreview } from "./previews/NotebookPreview";
import { TablePreview } from "./previews/TablePreview";

export function ArtifactPanel({ file, root }: { file: SentFile; root: string }) {
  const [code, setCode] = useState(false);
  const [full, setFull] = useState(false);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { copied, copy } = useCopy();
  const mime = file.mime;
  const office = /\.(docx|xlsx|pptx)$/i.test(file.name);
  const isNotebook = /\.ipynb$/i.test(file.name);
  const isTsv = /\.tsv$/i.test(file.name);
  const isJsonl = /\.(jsonl|ndjson)$/i.test(file.name);
  const isTextScript = isTextScriptFile(file);
  const isExecutable = isExecutableFile(file);
  const isImage = mime.startsWith("image/");
  const isText = office || isTextScript || mime.startsWith("text/") || mime === "application/json" || isNotebook;
  const hasNativeLocalPath = inTauri && Boolean(file.canonicalPath);
  const os = detectDesktopOs();
  useEffect(() => {
    let active = true;
    setText(null);
    setError(null);
    setCode(isTextScript);
    if (isText) {
      void sentPreview(root, file.id).then(
        (body) => {
          if (active) setText(body);
        },
        (err: unknown) => {
          if (active) setError(String(err));
        },
      );
    }
    return () => {
      active = false;
    };
  }, [root, file.id, isText, isTextScript]);

  const url = sentFileUrl(root, file.id, file.mtimeMs);
  const tabs = !office && !isTextScript && isText;
  const copyLabel = t(copied ? "feed.copied" : "feed.copy");
  const fullLabel = t(full ? "file.shrink" : "file.expand");

  const fullBleed =
    !error &&
    !code &&
    (isImage ||
      mime === "application/pdf" ||
      (text !== null &&
        (mime === "text/html" ||
          mime === "text/csv" ||
          isTsv ||
          mime === "application/json" ||
          isJsonl ||
          isNotebook)));

  return (
    <Panel full={full}>
      <div className="artifact-toolbar">
        {tabs && (
          <div className="file-view" role="group" aria-label={file.title}>
            <button
              type="button"
              className="file-view-btn"
              aria-pressed={!code}
              onClick={() => setCode(false)}
            >
              <Eye size={14} />
              {t("sent.preview")}
            </button>
            <button
              type="button"
              className="file-view-btn"
              aria-pressed={code}
              onClick={() => setCode(true)}
            >
              <Code size={14} />
              {t("file.view_code")}
            </button>
          </div>
        )}
        <div className="artifact-toolbar-actions">
          {hasNativeLocalPath && file.canonicalPath ? (
            <>
              <button
                type="button"
                className="top-icon"
                aria-label={t(revealLabelKey(os, false))}
                title={t(revealLabelKey(os, false))}
                onClick={() => void revealPresentedFile(file.canonicalPath!).catch((err: unknown) => setError(String(err)))}
              >
                <FolderOpen size={15} />
              </button>
              {!isExecutable && (
                <button
                  type="button"
                  className="top-icon"
                  aria-label={t("sent.open_in_system")}
                  title={t("sent.open_in_system")}
                  onClick={() => void openPresentedFile(file.canonicalPath!).catch((err: unknown) => setError(String(err)))}
                >
                  <ArrowSquareOut size={15} />
                </button>
              )}
              <button
                type="button"
                className="top-icon"
                aria-label={t("sent.save_copy")}
                title={t("sent.save_copy")}
                onClick={() => void savePresentedFileAs(file.canonicalPath!, t("sent.save_copy")).catch((err: unknown) => setError(String(err)))}
              >
                <FloppyDisk size={15} />
              </button>
            </>
          ) : (
            <SentDownload root={root} file={file} />
          )}
          {text !== null && (
            <button
              type="button"
              className="top-icon"
              aria-label={copyLabel}
              title={copyLabel}
              onClick={() => copy(text)}
            >
              {copied ? <Check size={15} weight="bold" /> : <Copy size={15} />}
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
      </div>

      {fullBleed ? (
        <div className="panel-file">
          {isImage ? (
            <ArtifactImage file={file} root={root} url={url} />
          ) : mime === "application/pdf" ? (
            <iframe className="preview-pdf-frame" title={file.title} src={url} />
          ) : text !== null && mime === "text/html" ? (
            <HtmlPreview text={text} title={file.title} />
          ) : text !== null && (mime === "text/csv" || isTsv) ? (
            <TablePreview
              text={text}
              delimiter={isTsv ? "\t" : ","}
              onSwitchToCode={() => setCode(true)}
            />
          ) : text !== null && isNotebook ? (
            <NotebookPreview text={text} onSwitchToCode={() => setCode(true)} />
          ) : text !== null && (mime === "application/json" || isJsonl) ? (
            <JsonPreview text={text} linesMode={isJsonl} onSwitchToCode={() => setCode(true)} />
          ) : null}
        </div>
      ) : (
        <div className="artifact-body">
          {office && <p className="sent-caption">{t("sent.office_text")}</p>}
          {error ? (
            <p role="alert" className="sent-error">
              {error}
            </p>
          ) : isText && text === null ? (
            <p>{t("viewer.loading")}</p>
          ) : text !== null ? (
            code ? (
              <CodeBlock text={text} info={file.name.split(".").pop()} />
            ) : mime === "text/markdown" ? (
              <MarkdownDoc text={text} />
            ) : (
              <pre className="artifact-text">{text}</pre>
            )
          ) : mime.startsWith("audio/") ? (
            <audio controls src={url} />
          ) : mime.startsWith("video/") ? (
            <video controls className="artifact-image" src={url} />
          ) : (
            <p>{t("sent.unavailable")}</p>
          )}
        </div>
      )}
    </Panel>
  );
}

function ArtifactImage({ file, root, url }: { file: SentFile; root: string; url: string }) {
  const path = sentImagePath(file);
  const stageCtrl = useImageStage({
    root,
    deliveryRoot: root,
    session: null,
    path,
    directSrc: url,
  });
  return (
    <ImageStage
      path={path}
      stageCtrl={stageCtrl}
      extraFooter={
        stageCtrl.loaded && (
          <span className="file-image-dims preview-stage-dims">
            {stageCtrl.loaded.size.width}×{stageCtrl.loaded.size.height}
          </span>
        )
      }
    />
  );
}
