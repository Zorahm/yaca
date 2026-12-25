/**
 * Rendered Jupyter Notebook (`.ipynb`) previewer for the right panel.
 *
 * Displays Markdown cells via `MarkdownDoc`, Code cells via `CodeBlock`, and
 * rich outputs (streams, errors, PNG/JPEG/GIF/WebP/SVG plots, sandboxed HTML,
 * Markdown, JSON, and plain text).
 */

import { useMemo } from "react";

import { t, tp } from "../../../i18n";
import { CodeBlock } from "../../CodeBlock";
import { MarkdownDoc } from "../../MarkdownDoc";
import { HtmlPreview } from "./HtmlPreview";
import { svgToDataUrl } from "./htmlSandbox";
import { JsonTree } from "./JsonPreview";

type NotebookCell = {
  cell_type?: string;
  execution_count?: number | null;
  source?: string | string[];
  outputs?: NotebookOutput[];
};

type NotebookOutput = {
  output_type?: string;
  name?: string;
  text?: string | string[];
  ename?: string;
  evalue?: string;
  traceback?: string[];
  data?: Record<string, unknown>;
};

type NotebookDoc = {
  cells?: NotebookCell[];
  metadata?: {
    kernelspec?: { language?: string; display_name?: string };
    language_info?: { name?: string };
  };
};

function joined(value: unknown): string {
  if (typeof value === "string") return value;
  if (Array.isArray(value)) {
    return value.filter((v): v is string => typeof v === "string").join("");
  }
  return "";
}

function stripAnsi(text: string): string {
  // Strip CSI escape sequences from Jupyter error tracebacks and stream outputs.
  // eslint-disable-next-line no-control-regex
  return text.replace(/\u001b\[[0-9;]*[A-Za-z]/g, "");
}

export function NotebookPreview({
  text,
  truncated = false,
  onSwitchToCode,
}: {
  text: string;
  truncated?: boolean;
  onSwitchToCode?: () => void;
}) {
  const parsed = useMemo(() => {
    try {
      const doc = JSON.parse(text) as NotebookDoc;
      if (!doc || !Array.isArray(doc.cells)) {
        return { ok: false as const, error: t("file.preview_invalid") };
      }
      const language =
        doc.metadata?.language_info?.name ??
        doc.metadata?.kernelspec?.language ??
        "python";
      const kernel = doc.metadata?.kernelspec?.display_name ?? language;
      return { ok: true as const, cells: doc.cells, language, kernel };
    } catch (error) {
      return {
        ok: false as const,
        error: error instanceof Error ? error.message : String(error),
      };
    }
  }, [text]);

  if (!parsed.ok) {
    return (
      <div className="panel-empty preview-empty-stack">
        <span role="alert" className="sent-error">
          {parsed.error}
        </span>
        {onSwitchToCode && (
          <button type="button" className="btn btn-small" onClick={onSwitchToCode}>
            {t("file.view_code")}
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="preview-nb-wrap">
      {truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      <div className="preview-subbar">
        <span className="preview-meta-pill">{parsed.kernel}</span>
        <span className="preview-meta-pill">
          {tp("file.nb_cells", parsed.cells.length)}
        </span>
      </div>

      <div className="preview-nb-scroll">
        {parsed.cells.length === 0 ? (
          <div className="panel-empty">{t("file.preview_empty")}</div>
        ) : (
          parsed.cells.map((cell, index) => {
            const source = joined(cell.source);
            const kind = cell.cell_type ?? "raw";
            if (kind === "markdown") {
              return (
                <section key={index} className="nb-cell nb-cell-md">
                  <MarkdownDoc text={source} />
                </section>
              );
            }
            if (kind === "code") {
              const exec =
                typeof cell.execution_count === "number"
                  ? `[${cell.execution_count}]`
                  : "[ ]";
              return (
                <section key={index} className="nb-cell nb-cell-code">
                  <div className="nb-cell-head">
                    <span className="nb-exec">In {exec}</span>
                    <span className="nb-kind">{parsed.language}</span>
                  </div>
                  <CodeBlock text={source} info={parsed.language} />
                  {cell.outputs && cell.outputs.length > 0 && (
                    <div className="nb-outputs">
                      {cell.outputs.map((output, outIdx) => (
                        <NotebookOutputView key={outIdx} output={output} />
                      ))}
                    </div>
                  )}
                </section>
              );
            }
            return (
              <section key={index} className="nb-cell nb-cell-raw">
                <pre className="nb-stream">{source}</pre>
              </section>
            );
          })
        )}
      </div>
    </div>
  );
}

function NotebookOutputView({ output }: { output: NotebookOutput }) {
  if (output.output_type === "stream") {
    const text = stripAnsi(joined(output.text));
    const isErr = output.name === "stderr";
    return <pre className={isErr ? "nb-stream nb-stream-err" : "nb-stream"}>{text}</pre>;
  }

  if (output.output_type === "error") {
    const header = `${output.ename ?? "Error"}: ${output.evalue ?? ""}`;
    const trace = (output.traceback ?? []).map(stripAnsi).join("\n");
    return (
      <pre className="nb-stream nb-stream-err">
        {trace ? `${header}\n${trace}` : header}
      </pre>
    );
  }

  const data = output.data;
  if (!data) return null;

  for (const mime of ["image/png", "image/jpeg", "image/gif", "image/webp"] as const) {
    const raw = joined(data[mime]).replace(/\s+/g, "");
    if (raw) {
      return (
        <div className="nb-image-wrap">
          <img className="nb-image" src={`data:${mime};base64,${raw}`} alt="" />
        </div>
      );
    }
  }

  const svg = joined(data["image/svg+xml"]);
  if (svg) {
    const src = svgToDataUrl(svg);
    if (src) {
      return (
        <div className="nb-image-wrap">
          <img className="nb-image" src={src} alt="" />
        </div>
      );
    }
  }

  const html = joined(data["text/html"]);
  if (html) {
    return (
      <div className="nb-html-wrap">
        <HtmlPreview text={html} compact />
      </div>
    );
  }

  const md = joined(data["text/markdown"]);
  if (md) {
    return (
      <div className="nb-md-out">
        <MarkdownDoc text={md} />
      </div>
    );
  }

  if (data["application/json"] !== undefined) {
    return (
      <div className="nb-json-out">
        <JsonTree value={data["application/json"]} />
      </div>
    );
  }

  const plain = joined(data["text/plain"]);
  if (plain) {
    return <pre className="nb-stream">{stripAnsi(plain)}</pre>;
  }

  return null;
}
