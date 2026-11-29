import { describe, expect, it } from "vitest";

import { isHttpUrl } from "../mcpStatus";

describe("isHttpUrl", () => {
  it("allows http and https URLs", () => {
    expect(isHttpUrl("https://auth.example.com/authorize?client_id=1")).toBe(true);
    expect(isHttpUrl("http://localhost:8080/callback")).toBe(true);
  });

  it("rejects non-http schemes and malformed strings", () => {
    expect(isHttpUrl("file:///C:/Windows/System32/cmd.exe")).toBe(false);
    expect(isHttpUrl("javascript:alert(1)")).toBe(false);
    expect(isHttpUrl("data:text/html,<h1>x</h1>")).toBe(false);
    expect(isHttpUrl("not a url")).toBe(false);
    expect(isHttpUrl("")).toBe(false);
  });
});
