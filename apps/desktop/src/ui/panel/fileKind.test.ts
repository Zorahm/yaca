import { describe, expect, it } from "vitest";

import {
  classifyFile,
  defaultTextView,
  isBinaryPreviewCategory,
  supportsRenderView,
  tabIconKind,
} from "./fileKind";

describe("fileKind", () => {
  it("classifies raster images, vector SVG, web docs, data, notebooks, media, fonts, office, and archives", () => {
    expect(classifyFile("shot.png")).toBe("raster-image");
    expect(classifyFile("assets/hero.AVIF")).toBe("raster-image");
    expect(classifyFile("public/favicon.ico")).toBe("raster-image");
    expect(classifyFile("icons/logo.svg")).toBe("svg");
    expect(classifyFile("dist/index.html")).toBe("html");
    expect(classifyFile("legacy/page.HTM")).toBe("html");
    expect(classifyFile("README.md")).toBe("markdown");
    expect(classifyFile("data/metrics.csv")).toBe("csv");
    expect(classifyFile("data/metrics.tsv")).toBe("tsv");
    expect(classifyFile("package.json")).toBe("json");
    expect(classifyFile("logs/events.jsonl")).toBe("jsonl");
    expect(classifyFile("notebooks/eda.ipynb")).toBe("notebook");
    expect(classifyFile("docs/spec.pdf")).toBe("pdf");
    expect(classifyFile("media/clip.mp3")).toBe("audio");
    expect(classifyFile("media/demo.mp4")).toBe("video");
    expect(classifyFile("fonts/Onest.woff2")).toBe("font");
    expect(classifyFile("docs/report.docx")).toBe("office");
    expect(classifyFile("docs/budget.xlsx")).toBe("office");
    expect(classifyFile("docs/deck.pptx")).toBe("office");
    expect(classifyFile("build/bundle.zip")).toBe("archive");
    expect(classifyFile("src/main.rs")).toBe("code");
  });

  it("opens visual and document text formats in render view by default, keeping JSON and code in code view", () => {
    for (const cat of ["html", "svg", "markdown", "csv", "tsv", "notebook"] as const) {
      expect(supportsRenderView(cat), cat).toBe(true);
      expect(defaultTextView(cat), cat).toBe("render");
    }
    for (const cat of ["json", "jsonl"] as const) {
      expect(supportsRenderView(cat), cat).toBe(true);
      expect(defaultTextView(cat), cat).toBe("code");
    }
    expect(supportsRenderView("code")).toBe(false);
    expect(defaultTextView("code")).toBe("code");
  });

  it("identifies binary preview categories and tab icon kinds", () => {
    for (const cat of ["pdf", "audio", "video", "font", "office", "archive"] as const) {
      expect(isBinaryPreviewCategory(cat), cat).toBe(true);
    }
    expect(isBinaryPreviewCategory("html")).toBe(false);
    expect(isBinaryPreviewCategory("raster-image")).toBe(false);

    expect(tabIconKind("shot.png")).toBe("image");
    expect(tabIconKind("logo.svg")).toBe("image");
    expect(tabIconKind("index.html")).toBe("html");
    expect(tabIconKind("report.pdf")).toBe("pdf");
    expect(tabIconKind("table.csv")).toBe("table");
    expect(tabIconKind("clip.mp4")).toBe("media");
    expect(tabIconKind("bundle.zip")).toBe("archive");
    expect(tabIconKind("src/lib.rs")).toBe("file");
  });
});
