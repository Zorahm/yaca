import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { emptyFeed, type Feed } from "../../../core/feed";
import { FilePanel } from "../FilePanel";
import { PanelFrameContext, type PanelFrame } from "../Panel";
import { HtmlPreview } from "./HtmlPreview";
import { buildSandboxedHtml, HTML_SANDBOX_CSP, svgToDataUrl } from "./htmlSandbox";
import { JsonPreview, parseJsonDocument } from "./JsonPreview";
import { NotebookPreview } from "./NotebookPreview";
import { SvgPreview } from "./SvgPreview";
import { TablePreview } from "./TablePreview";

const frame = (filePath: string): PanelFrame => ({
  current: "file",
  filePath,
  fileKind: "file",
  onCloseFile: () => {},
  hasAgents: false,
  width: 560,
  initialWidth: 560,
  bounds: null,
  onSwitch: () => {},
  onClose: () => {},
  onResize: () => {},
});

const feedWithText = (path: string, text: string): Feed => ({
  ...emptyFeed,
  fileView: {
    path,
    view: {
      fact: null,
      truncated: false,
      segments: [
        {
          kind: "unchanged",
          lines: text.split("\n").map((line, i) => ({
            kind: "context",
            oldLine: i + 1,
            newLine: i + 1,
            text: line,
            spans: [],
          })),
        },
      ],
    },
  },
});

describe("htmlSandbox helpers", () => {
  it("injects the strict CSP meta into head while preserving doctype", () => {
    const doc = "<!DOCTYPE html><html><head><title>Hi</title></head><body><h1>Ok</h1></body></html>";
    const out = buildSandboxedHtml(doc);
    expect(out.startsWith("<!DOCTYPE html><html><head><meta http-equiv=\"Content-Security-Policy\"")).toBe(true);
    expect(out).toContain(HTML_SANDBOX_CSP);
    expect(out).toContain("<title>Hi</title>");
  });

  it("wraps bare HTML fragments with doctype and CSP", () => {
    const out = buildSandboxedHtml("<div>Hello</div>");
    expect(out).toContain("<!doctype html>");
    expect(out).toContain(HTML_SANDBOX_CSP);
    expect(out).toContain("<div>Hello</div>");
  });

  it("encodes UTF-8 SVG into a base64 image/svg+xml data URL and rejects non-SVG", () => {
    const url = svgToDataUrl('<svg xmlns="http://www.w3.org/2000/svg"><text>Привет</text></svg>');
    expect(url).not.toBeNull();
    expect(url!.startsWith("data:image/svg+xml;base64,")).toBe(true);
    expect(svgToDataUrl("<html>not svg</html>")).toBeNull();
  });
});

describe("preview components", () => {
  it("renders HtmlPreview inside a sandboxed iframe without allow-same-origin", () => {
    const html = renderToStaticMarkup(
      createElement(HtmlPreview, { text: "<h1>Report</h1>", title: "report.html" }),
    );
    expect(html).toContain("<iframe");
    expect(html).toContain('sandbox="allow-scripts"');
    expect(html).not.toContain("allow-same-origin");
    expect(html).toContain("768px");
    expect(html).toContain("390px");
  });

  it("renders TablePreview for CSV and TSV files", () => {
    const tsv = renderToStaticMarkup(
      createElement(TablePreview, { text: "name\tscore\nAlice\t42\nBob\t19", delimiter: "\t" }),
    );
    expect(tsv).toContain("Alice");
    expect(tsv).toContain("42");
    expect(tsv).toContain("Bob");
  });

  it("parses and renders JSON and JSONL documents", () => {
    expect(parseJsonDocument('{"a":1}\n{"a":2}\n', true)).toEqual({
      ok: true,
      value: [{ a: 1 }, { a: 2 }],
      records: 2,
    });
    const html = renderToStaticMarkup(
      createElement(JsonPreview, { text: '{"name":"Yaca","ok":true}' }),
    );
    expect(html).toContain("json-tree");
    expect(html).toContain("Yaca");
  });

  it("renders NotebookPreview cells and rich outputs", () => {
    const nb = JSON.stringify({
      nbformat: 4,
      metadata: { kernelspec: { display_name: "Python 3", language: "python" } },
      cells: [
        { cell_type: "markdown", source: ["# Analysis"] },
        {
          cell_type: "code",
          execution_count: 2,
          source: ["print('hi')"],
          outputs: [
            { output_type: "stream", name: "stdout", text: ["hi\n"] },
            { output_type: "display_data", data: { "image/png": "iVBORw0KGgo=" } },
          ],
        },
      ],
    });
    const html = renderToStaticMarkup(createElement(NotebookPreview, { text: nb }));
    expect(html).toContain("Python 3");
    expect(html).toContain("Analysis");
    expect(html).toContain("In [2]");
    expect(html).toContain("data:image/png;base64,iVBORw0KGgo=");
  });

  it("renders SvgPreview stage for valid SVG and fallback for invalid content", () => {
    const ok = renderToStaticMarkup(
      createElement(SvgPreview, {
        path: "logo.svg",
        text: '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"/>',
      }),
    );
    expect(ok).toContain("panel-image-stage");

    const bad = renderToStaticMarkup(
      createElement(SvgPreview, { path: "bad.svg", text: "not xml", onSwitchToCode: () => {} }),
    );
    expect(bad).toContain("preview-empty-stack");
  });

  it("FilePanel renders HTML in preview mode by default and PNG in ImageFileView", () => {
    const htmlOut = renderToStaticMarkup(
      createElement(
        PanelFrameContext.Provider,
        { value: frame("index.html") },
        createElement(FilePanel, {
          path: "index.html",
          feed: feedWithText("index.html", "<h1>Hello</h1>"),
          onRead: () => {},
        }),
      ),
    );
    expect(htmlOut).toContain("preview-html-frame");
    expect(htmlOut).toContain('sandbox="allow-scripts"');

    const pngOut = renderToStaticMarkup(
      createElement(
        PanelFrameContext.Provider,
        { value: frame("chart.png") },
        createElement(FilePanel, {
          path: "chart.png",
          feed: emptyFeed,
          onRead: () => {},
        }),
      ),
    );
    expect(pngOut).toContain("panel-image-stage");
    expect(pngOut).toContain("chart.png");
  });
});
