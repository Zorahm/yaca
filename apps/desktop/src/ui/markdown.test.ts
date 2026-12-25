import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { parseFileLink } from "./FileReferences";
import { extractFrontmatter } from "./frontmatter";
import { fenceOf } from "./languages";
import { Markdown } from "./Markdown";
import { MarkdownDoc } from "./MarkdownDoc";
import { parseMarkdown } from "./markdownTree";
import { PreviewRoot } from "./viewer/context";

describe("chat Markdown", () => {
  it("keeps commit details under their numbered item and renders code inside bold text", () => {
    const text = [
      "1. **`cd4dc3d` fix(release)**",
      "",
      "   - First detail",
      "   - Second detail",
      "",
      "2. **`7c1bdbd` feat(reasoning)**",
    ].join("\n");

    const html = renderToStaticMarkup(createElement(Markdown, { text }));
    expect(html).toContain(
      '<ol start="1" class="md-loose"><li><p><strong><code class="code-inline">cd4dc3d</code> fix(release)</strong></p>',
    );
    expect(html).toContain(
      '<ul><li><span class="md-tight">First detail</span></li><li><span class="md-tight">Second detail</span></li></ul></li><li>',
    );
    expect(html).toContain('<strong><code class="code-inline">7c1bdbd</code> feat(reasoning)</strong>');
  });

  it("honors the start of a separate ordered list", () => {
    const html = renderToStaticMarkup(createElement(Markdown, { text: "1. First\n\n- Note\n\n3. Third\n4. Fourth" }));
    expect(html).toContain('<ol start="3">');
  });

  it("renders an unfinished code fence and preserves its contents while streaming", () => {
    const html = renderToStaticMarkup(createElement(Markdown, {
      text: "````text\n\tIndented\n```\n[ref]: example.md\n<script>alert(1)</script>",
    }));
    expect(html).toContain('<pre class="output">\tIndented\n```\n[ref]: example.md\n&lt;script&gt;alert(1)&lt;/script&gt;</pre>');
  });

  it("shows external link destinations as text", () => {
    const html = renderToStaticMarkup(createElement(Markdown, { text: "[**Docs**](https://example.com)" }));
    expect(html).toContain("<strong>Docs</strong>");
    expect(html).toContain("(https://example.com)");
    expect(html).not.toContain("<a ");
  });

  it("renders file:// mentions as clickable file links with icon and relative path resolution", () => {
    const html = renderToStaticMarkup(
      createElement(
        PreviewRoot.Provider,
        { value: "\\\\?\\C:\\Kod" },
        createElement(Markdown, {
          text: "See [crates/yaca-core/src/session/mod.rs](file:///c:/Kod/crates/yaca-core/src/session/mod.rs#L420-L435) for details.",
          onOpenFile: () => {},
        }),
      ),
    );
    expect(html).toContain('class="file-link"');
    expect(html).toContain('title="crates/yaca-core/src/session/mod.rs#L420-L435"');
    expect(html).toContain("crates/yaca-core/src/session/mod.rs");
    expect(html).not.toContain("file:///");
  });

  it("parses Windows, Unix, line-range, and relative file links while ignoring web URLs", () => {
    expect(
      parseFileLink("file:///c:/Kod/crates/yaca-core/src/session/mod.rs", "\\\\?\\C:\\Kod"),
    ).toEqual({
      path: "crates/yaca-core/src/session/mod.rs",
      line: undefined,
      endLine: undefined,
    });
    expect(
      parseFileLink("file:///c:/Kod/src/my%20file.ts#L12-L24", "C:\\Kod"),
    ).toEqual({
      path: "src/my file.ts",
      line: 12,
      endLine: 24,
    });
    expect(parseFileLink("file:///home/dev/proj/src/lib.rs:88", "/home/dev/proj")).toEqual({
      path: "src/lib.rs",
      line: 88,
      endLine: undefined,
    });
    expect(parseFileLink("src/App.tsx#L10", "C:\\Kod")).toEqual({
      path: "src/App.tsx",
      line: 10,
      endLine: undefined,
    });
    expect(parseFileLink("https://example.com/a.rs", "C:\\Kod")).toBeNull();
    expect(parseFileLink("mailto:test@example.com", "C:\\Kod")).toBeNull();
    expect(parseFileLink("#section", "C:\\Kod")).toBeNull();
  });
});

describe("YAML frontmatter and YAML code blocks", () => {
  it("parses simple frontmatter at document start without turning it into hr or setext heading", () => {
    const text = [
      "---",
      "name: Yaca Guide",
      "version: 2",
      "draft: false",
      "---",
      "",
      "# Overview",
      "",
      "Body paragraph.",
    ].join("\n");

    const blocks = parseMarkdown(text);
    expect(blocks[0]).toMatchObject({
      t: "frontmatter",
      data: { name: "Yaca Guide", version: 2, draft: false },
    });
    expect(blocks[1]).toMatchObject({ t: "heading", level: 1 });

    const html = renderToStaticMarkup(createElement(Markdown, { text }));
    expect(html).toContain('class="md-frontmatter md-frontmatter-open"');
    expect(html).toContain("Yaca Guide");
    expect(html).toContain("<h1>Overview</h1>");
    expect(html).not.toContain("<hr/>");
  });

  it("parses nested YAML frontmatter with long description and renders collapsible preview", () => {
    const longDescription =
      "A warm, calm desktop interface specification with high-contrast typography and quiet surfaces across both paper and night themes.";
    const text = [
      "---",
      "name: Yaca Design System",
      `description: ${longDescription}`,
      "colors:",
      "  paper:",
      "    bg: '#f7f5f0'",
      "    ink: '#1e1c1a'",
      "typography:",
      "  fonts: [Inter, JetBrains Mono]",
      "...",
      "",
      "## Principles",
    ].join("\n");

    const extracted = extractFrontmatter(text.split("\n"));
    expect(extracted?.data).toEqual({
      name: "Yaca Design System",
      description: longDescription,
      colors: { paper: { bg: "#f7f5f0", ink: "#1e1c1a" } },
      typography: { fonts: ["Inter", "JetBrains Mono"] },
    });

    const html = renderToStaticMarkup(createElement(Markdown, { text }));
    expect(html).toContain('class="md-fm-head"');
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain("Yaca Design System");
    expect(html).toContain(longDescription);
    expect(html).toContain("<h2>Principles</h2>");
  });

  it("keeps ordinary horizontal rules mid-document as hr elements", () => {
    const text = "# Title\n\nFirst paragraph.\n\n---\n\nSecond paragraph.";
    const blocks = parseMarkdown(text);
    expect(blocks.some((b) => b.t === "frontmatter")).toBe(false);
    expect(blocks.some((b) => b.t === "hr")).toBe(true);

    const html = renderToStaticMarkup(createElement(Markdown, { text }));
    expect(html).toContain("<hr/>");
  });

  it("falls back to a YAML code block when frontmatter YAML is invalid", () => {
    const text = [
      "---",
      "title: [unclosed",
      "  bad: : :",
      "---",
      "",
      "# Still renders body",
    ].join("\n");

    const blocks = parseMarkdown(text);
    expect(blocks[0]).toMatchObject({ t: "frontmatter", data: null });
    expect(blocks[1]).toMatchObject({ t: "heading", level: 1 });

    const html = renderToStaticMarkup(createElement(Markdown, { text }));
    expect(html).toContain("md-frontmatter-fallback");
    expect(html).toContain("<h1>Still renders body</h1>");
  });

  it("renders HTML links, badges, and alignment in MarkdownDoc", () => {
    const text = [
      '<h1 align="center"><img src="logo.svg" alt="Yaca" height="64"></h1>',
      '<p align="center"><a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT"></a> <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.85%2B-dea584.svg" alt="Rust: 1.85+"></a></p>',
    ].join("\n\n");

    const html = renderToStaticMarkup(createElement(MarkdownDoc, { text }));
    expect(html).toContain('<h1 id="yaca" style="text-align:center">');
    expect(html).toContain('<p style="text-align:center">');
    expect(html).toContain('data-href="LICENSE"');
    expect(html).toContain('class="md-dead"');
    expect(html).toContain('href="https://www.rust-lang.org/"');
    expect(html).toContain("License: MIT");
    expect(html).toContain("Rust: 1.85+");
    expect(html).not.toContain("&lt;img");
    expect(html).not.toContain("&lt;a ");
  });

  it("recognizes yaml and yml fenced code blocks for syntax highlighting", () => {
    expect(fenceOf("yaml")).toBe("yaml");
    expect(fenceOf("yml")).toBe("yaml");
  });
});
