import { describe, expect, it } from "vitest";

import { parseInline, parseMarkdown, plainText, slugOf } from "./markdownTree";

describe("markdown blocks", () => {
  it("reads ATX and setext headings with unique anchors", () => {
    const tree = parseMarkdown("# Title\n\nSub\n---\n\n## Title\n");
    expect(tree.map((b) => b.t === "heading" && [b.level, b.id])).toEqual([
      [1, "title"],
      [2, "sub"],
      [2, "title-1"],
    ]);
  });

  it("keeps an unclosed fence as code", () => {
    const [block] = parseMarkdown("```ts\nlet a = 1;");
    expect(block).toEqual({ t: "code", info: "ts", text: "let a = 1;" });
  });

  it("nests lists and reads task boxes", () => {
    const [list] = parseMarkdown("- [x] done\n- [ ] todo\n  - inner\n  - inner 2\n");
    if (list.t !== "list") throw new Error("not a list");
    expect(list.items.map((i) => i.task)).toEqual([true, false]);
    const nested = list.items[1].blocks.find((b) => b.t === "list");
    expect(nested && nested.t === "list" && nested.items).toHaveLength(2);
  });

  it("starts an ordered list where the file says", () => {
    const [list] = parseMarkdown("3. a\n4. b\n");
    expect(list).toMatchObject({ t: "list", ordered: true, start: 3 });
  });

  it("marks a list loose when items are separated by blank lines", () => {
    const [tight] = parseMarkdown("- a\n- b\n");
    const [loose] = parseMarkdown("- a\n\n- b\n");
    expect(tight).toMatchObject({ loose: false });
    expect(loose).toMatchObject({ loose: true });
  });

  it("puts blocks inside a quote", () => {
    const [quote] = parseMarkdown("> # Head\n> text\n");
    if (quote.t !== "quote") throw new Error("not a quote");
    expect(quote.blocks.map((b) => b.t)).toEqual(["heading", "para"]);
  });

  it("reads tables and rules, and drops comments", () => {
    const tree = parseMarkdown("<!-- hidden -->\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n***\n");
    expect(tree.map((b) => b.t)).toEqual(["table", "hr"]);
  });

  it("resolves reference links", () => {
    const [para] = parseMarkdown("see [docs][d]\n\n[d]: https://example.com \"Docs\"\n");
    if (para.t !== "para") throw new Error("not a paragraph");
    expect(para.c[1]).toMatchObject({ t: "link", href: "https://example.com", title: "Docs" });
  });

  it("collapses whitespace when matching reference link labels", () => {
    const [para] = parseMarkdown(
      "see [the   guide][My   Guide]\n\n[  my\t  guide ]: https://example.com/guide\n",
    );
    if (para.t !== "para") throw new Error("not a paragraph");
    expect(para.c[1]).toMatchObject({ t: "link", href: "https://example.com/guide" });
  });
});

describe("markdown inline", () => {
  it("handles marks, nested marks and code that shields them", () => {
    const nodes = parseInline("**bold *and em***, ~~gone~~ and `**raw**`");
    expect(nodes.map((n) => n.t)).toEqual(["strong", "text", "del", "text", "code"]);
    expect(nodes[4]).toEqual({ t: "code", v: "**raw**" });
  });

  it("keeps snake_case words intact", () => {
    expect(plainText(parseInline("a snake_case_name here"))).toBe("a snake_case_name here");
  });

  it("links, autolinks and images", () => {
    const nodes = parseInline("[a](https://x.io) <https://y.io> ![pic](p.png) www.z.io.");
    expect(nodes.filter((n) => n.t === "link")).toHaveLength(3);
    expect(nodes.find((n) => n.t === "image")).toMatchObject({ alt: "pic", src: "p.png" });
  });

  it("escapes and decodes entities", () => {
    expect(plainText(parseInline("\\*not\\* &amp; &#65;"))).toBe("*not* & A");
  });

  it("slugs headings like GitHub", () => {
    expect(slugOf("Hello, World! `x`")).toBe("hello-world-x");
  });

  it("parses HTML blocks, picture/img, aligned headings/paragraphs, and links", () => {
    const readme = [
      '<h1 align="center">',
      "  <picture>",
      '    <source media="(prefers-color-scheme: dark)" srcset="dark.svg">',
      '    <img src="light.svg" alt="Yaca" height="64">',
      "  </picture>",
      "</h1>",
      "",
      '<p align="center">',
      "  A desktop coding agent.",
      "</p>",
      "",
      '<p align="center">',
      '  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT"></a>',
      '  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.85%2B-dea584.svg" alt="Rust: 1.85+"></a>',
      "</p>",
    ].join("\n");

    const blocks = parseMarkdown(readme);
    expect(blocks).toHaveLength(3);
    expect(blocks[0]).toEqual({
      t: "heading",
      level: 1,
      id: "yaca",
      align: "center",
      c: [{ t: "image", src: "light.svg", alt: "Yaca" }],
    });
    expect(blocks[1]).toMatchObject({
      t: "para",
      align: "center",
      c: [{ t: "text", v: "A desktop coding agent." }],
    });
    if (blocks[2].t !== "para") throw new Error("expected para");
    const links = blocks[2].c.filter((n) => n.t === "link");
    expect(links).toHaveLength(2);
    expect(links[0]).toMatchObject({
      t: "link",
      href: "LICENSE",
      c: [{ t: "image", alt: "License: MIT" }],
    });
    expect(links[1]).toMatchObject({
      t: "link",
      href: "https://www.rust-lang.org/",
      c: [{ t: "image", alt: "Rust: 1.85+" }],
    });
  });

  it("parses HTML inline tags, details/summary, and drops scripts/unsafe hrefs", () => {
    const nodes = parseInline(
      '<b>bold</b> <i>em</i> <s>del</s> <code>*raw*</code> <kbd>Ctrl</kbd> <mark>hi</mark> <sub>2</sub> <sup>3</sup> <a href="javascript:alert(1)">nope</a> <script>alert(1)</script><!-- comment -->',
    );
    expect(nodes.filter((n) => n.t === "strong")).toHaveLength(1);
    expect(nodes.filter((n) => n.t === "em")).toHaveLength(1);
    expect(nodes.filter((n) => n.t === "del")).toHaveLength(1);
    expect(nodes.find((n) => n.t === "code")).toEqual({ t: "code", v: "*raw*" });
    expect(nodes.find((n) => n.t === "kbd")).toMatchObject({ t: "kbd" });
    expect(nodes.find((n) => n.t === "mark")).toMatchObject({ t: "mark" });
    expect(nodes.find((n) => n.t === "sub")).toMatchObject({ t: "sub" });
    expect(nodes.find((n) => n.t === "sup")).toMatchObject({ t: "sup" });
    expect(nodes.filter((n) => n.t === "link")).toHaveLength(0);
    expect(plainText(nodes)).toContain("nope");
    expect(plainText(nodes)).not.toContain("alert(1)");
    expect(plainText(nodes)).not.toContain("comment");

    const [details] = parseMarkdown("<details open>\n<summary>More</summary>\n\nBody text\n</details>");
    expect(details).toMatchObject({
      t: "details",
      open: true,
      summary: [{ t: "text", v: "More" }],
      blocks: [{ t: "para", c: [{ t: "text", v: "Body text" }] }],
    });
  });
});
