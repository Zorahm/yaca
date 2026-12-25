import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { SentFile } from "./bindings/SentFile";
import { emptyFeed, reduceAll } from "./feed";
import {
  isExecutableFile,
  isPanelPreviewable,
  resolveActionPlan,
  revealLabelKey,
} from "./presentedFile";
import { fold } from "./work";
import { SentFile as SentFileCard, SentFileGroup } from "../ui/SentFile";
import { DeliveryRoot, PreviewRoot } from "../ui/viewer/context";

vi.mock("@tauri-apps/api/core", async (original) => ({
  ...(await original<typeof import("@tauri-apps/api/core")>()),
  convertFileSrc: (id: string, protocol: string) => `${protocol}://localhost/${id}`,
}));

const base: SentFile = {
  id: "delivery_00000000000000000000000000000001",
  name: "report.pdf",
  title: "Quarterly Report",
  caption: null,
  mime: "application/pdf",
  size: 2048,
  sha256: "abc",
  renderType: "artifact",
  canonicalPath: "C:\\Projects\\demo\\reports\\report.pdf",
  displayPath: "reports/report.pdf",
  extension: "pdf",
  mtimeMs: 1700000000000,
  origin: "workspace",
  isExecutable: false,
};

const legacy: SentFile = {
  id: "delivery_00000000000000000000000000000002",
  name: "old.pdf",
  title: "Old Report",
  caption: "From older history",
  mime: "application/pdf",
  size: 512,
  sha256: "def",
  renderType: "artifact",
};

function renderCard(
  file: SentFile,
  opts: { desktop?: boolean; status?: { path: string; exists: boolean; sizeBytes: number | null; mtimeMs: number | null } | null } = {},
) {
  return renderToStaticMarkup(
    createElement(
      PreviewRoot.Provider,
      { value: "C:/Projects/demo" },
      createElement(
        DeliveryRoot.Provider,
        { value: "C:/Projects/demo" },
        createElement(SentFileCard, {
          file,
          onOpen: () => {},
          desktopOverride: opts.desktop ?? true,
          statusOverride: opts.status,
        }),
      ),
    ),
  );
}

describe("presentedFile action matrix", () => {
  it("routes desktop previewable files to Open in panel with Reveal and System/Copy overflow", () => {
    for (const [name, mime, ext] of [
      ["shot.png", "image/png", "png"],
      ["icon.svg", "image/svg+xml", "svg"],
      ["page.html", "text/html", "html"],
      ["notes.md", "text/markdown", "md"],
      ["doc.pdf", "application/pdf", "pdf"],
      ["main.rs", "text/plain", "rs"],
    ] as const) {
      const file: SentFile = { ...base, name, mime, extension: ext, displayPath: name };
      expect(isPanelPreviewable(file), name).toBe(true);
      const plan = resolveActionPlan({ file, isDesktop: true });
      expect(plan.primary?.kind, name).toBe("open_panel");
      expect(plan.primary?.disabled).toBe(false);
      expect(plan.secondary.some((a) => a.kind === "reveal" && !a.disabled), name).toBe(true);
    }
  });

  it("routes office, archive, and binary files to Open in system app on desktop", () => {
    for (const [name, mime, ext] of [
      ["lab4.docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"],
      ["budget.xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"],
      ["slides.pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx"],
      ["bundle.zip", "application/zip", "zip"],
    ] as const) {
      const file: SentFile = { ...base, name, mime, extension: ext };
      expect(isPanelPreviewable(file), name).toBe(false);
      const plan = resolveActionPlan({ file, isDesktop: true });
      expect(plan.primary?.kind, name).toBe("open_system");
      expect(plan.secondary.map((a) => a.kind)).toEqual(["reveal"]);
      expect(plan.overflow.map((a) => a.kind)).toEqual(["copy_path", "save_copy"]);
    }
  });

  it("promotes Save to… and Reveal for temporary files", () => {
    const tempDoc: SentFile = {
      ...base,
      name: "export.docx",
      extension: "docx",
      mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
      origin: "temp",
    };
    const plan = resolveActionPlan({ file: tempDoc, isDesktop: true });
    expect(plan.primary?.kind).toBe("open_system");
    expect(plan.secondary.map((a) => a.kind)).toEqual(["save_to", "reveal"]);
    expect(plan.overflow.map((a) => a.kind)).toEqual(["copy_path"]);

    const tempMd: SentFile = { ...base, name: "draft.md", extension: "md", mime: "text/markdown", origin: "temp" };
    const mdPlan = resolveActionPlan({ file: tempMd, isDesktop: true });
    expect(mdPlan.primary?.kind).toBe("open_panel");
    expect(mdPlan.secondary.map((a) => a.kind)).toEqual(["save_to", "reveal"]);
    expect(mdPlan.overflow.map((a) => a.kind)).toEqual(["open_system", "copy_path"]);
  });

  it("never launches executables via OS and allows code view only for text scripts", () => {
    for (const ext of ["exe", "msi", "vbs", "scr", "com", "pif", "appimage", "command", "dmg", "pkg"]) {
      const execFile: SentFile = {
        ...base,
        name: `installer.${ext}`,
        extension: ext,
        isExecutable: true,
        renderType: "attachment",
      };
      expect(isExecutableFile(execFile), ext).toBe(true);
      const plan = resolveActionPlan({ file: execFile, isDesktop: true });
      expect(plan.primary?.kind, ext).toBe("reveal");
      expect(plan.secondary, ext).toEqual([]);
      expect([...plan.secondary, ...plan.overflow].some((a) => a.kind === "open_system"), ext).toBe(false);
    }

    for (const ext of ["ps1", "sh", "bat", "cmd"]) {
      const script: SentFile = {
        ...base,
        name: `script.${ext}`,
        extension: ext,
        isExecutable: true,
        renderType: "attachment",
      };
      const plan = resolveActionPlan({ file: script, isDesktop: true });
      expect(plan.primary?.kind, ext).toBe("reveal");
      expect(plan.secondary.map((a) => a.kind), ext).toEqual(["open_code_panel"]);
      expect(plan.overflow.some((a) => a.kind === "open_system"), ext).toBe(false);
    }
  });

  it("disables open and reveal for missing files while keeping Copy path enabled", () => {
    const plan = resolveActionPlan({
      file: base,
      isDesktop: true,
      status: { path: base.canonicalPath!, exists: false, sizeBytes: null, mtimeMs: null },
    });
    expect(plan.isMissing).toBe(true);
    expect(plan.primary?.disabled).toBe(true);
    expect(plan.secondary.find((a) => a.kind === "reveal")?.disabled).toBe(true);
    expect(plan.secondary.find((a) => a.kind === "copy_path")?.disabled).toBe(false);
    expect(plan.canClickThumbnail).toBe(false);
  });

  it("keeps Preview and Download on web / non-Tauri environments", () => {
    const previewPlan = resolveActionPlan({ file: base, isDesktop: false });
    expect(previewPlan.primary?.kind).toBe("preview");
    expect(previewPlan.secondary.map((a) => a.kind)).toEqual(["download"]);

    const binPlan = resolveActionPlan({
      file: { ...base, name: "archive.bin", extension: "bin", mime: "application/octet-stream", renderType: "attachment" },
      isDesktop: false,
    });
    expect(binPlan.primary?.kind).toBe("download");
    expect(binPlan.secondary).toEqual([]);
  });

  it("handles legacy payloads safely on both desktop and web", () => {
    const deskPlan = resolveActionPlan({ file: legacy, isDesktop: true });
    expect(deskPlan.isLegacy).toBe(true);
    expect(deskPlan.primary?.kind).toBe("open_panel");
    expect(deskPlan.secondary.map((a) => a.kind)).toEqual(["save_copy"]);
    expect(deskPlan.secondary.some((a) => a.kind === "reveal")).toBe(false);

    const legacyExe: SentFile = { ...legacy, name: "tool.exe", mime: "application/octet-stream", renderType: "attachment" };
    const exePlan = resolveActionPlan({ file: legacyExe, isDesktop: true });
    expect(exePlan.isExecutable).toBe(true);
    expect(exePlan.primary?.kind).toBe("save_copy");
    expect(exePlan.overflow.some((a) => a.kind === "open_system")).toBe(false);
  });

  it("picks OS-specific reveal label keys", () => {
    expect(revealLabelKey("windows")).toBe("sent.reveal_windows");
    expect(revealLabelKey("macos")).toBe("sent.reveal_macos");
    expect(revealLabelKey("linux")).toBe("sent.reveal_linux");
    expect(revealLabelKey("windows", true)).toBe("sent.reveal_short_windows");
  });
});

describe("SentFile rendering and grouping", () => {
  it("groups consecutive fileSent events sharing a batchId into one sentGroup item", () => {
    const f1: SentFile = { ...base, id: "delivery_00000000000000000000000000000011", name: "a.txt", batchId: "batch-1" };
    const f2: SentFile = { ...base, id: "delivery_00000000000000000000000000000012", name: "b.txt", batchId: "batch-1" };
    const feed = reduceAll(emptyFeed, [
      { type: "fileSent", file: f1 },
      { type: "fileSent", file: f2 },
    ]);
    const items = fold(feed.blocks);
    expect(items).toHaveLength(1);
    expect(items[0].kind).toBe("sentGroup");
    if (items[0].kind === "sentGroup") {
      expect(items[0].files).toHaveLength(2);
    }

    const html = renderToStaticMarkup(
      createElement(
        DeliveryRoot.Provider,
        { value: "C:/Projects/demo" },
        createElement(SentFileGroup, { files: [f1, f2], onOpen: () => {} }),
      ),
    );
    expect(html).toContain("sent-group");
    expect(html).toContain("sent-card-grouped");
  });

  it("renders cache-busted thumbnail for workspace images and muted state for missing files", () => {
    const img: SentFile = {
      ...base,
      name: "chart.png",
      title: "Chart",
      mime: "image/png",
      extension: "png",
      displayPath: "out/chart.png",
      renderType: "inline",
    };
    const imgHtml = renderCard(img, {
      desktop: true,
      status: { path: img.canonicalPath!, exists: true, sizeBytes: 4096, mtimeMs: 999888 },
    });
    expect(imgHtml).toContain("preview://localhost/chart.png");
    expect(imgHtml).toContain("v=999888");
    expect(imgHtml).toContain("4.0 KB");

    const missingHtml = renderCard(base, {
      desktop: true,
      status: { path: base.canonicalPath!, exists: false, sizeBytes: null, mtimeMs: null },
    });
    expect(missingHtml).toContain("sent-card-missing");
    expect(missingHtml).toContain("disabled");
  });

  it("renders legacy card markup without errors", () => {
    const html = renderCard(legacy, { desktop: true });
    expect(html).toContain("Old Report");
    expect(html).toContain("From older history");
  });
});
