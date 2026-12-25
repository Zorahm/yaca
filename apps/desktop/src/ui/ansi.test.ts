import { describe, expect, it } from "vitest";

import { stripAnsi } from "./ansi";

describe("stripAnsi", () => {
  it("strips SGR color and style sequences from vitest-like output", () => {
    const raw = "\x1b[1m\x1b[32m✓\x1b[39m\x1b[22m src/ui/captions.test.ts \x1b[2m(12 tests)\x1b[22m\x1b[32m 15ms\x1b[39m";
    expect(stripAnsi(raw)).toBe("✓ src/ui/captions.test.ts (12 tests) 15ms");
  });

  it("strips OSC hyperlinks and 2-byte escape sequences while keeping plain text intact", () => {
    expect(stripAnsi("\x1b]8;;https://example.com\x07docs\x1b]8;;\x07\x1b(B")).toBe("docs");
    expect(stripAnsi("plain text [32m without ESC")).toBe("plain text [32m without ESC");
  });
});
