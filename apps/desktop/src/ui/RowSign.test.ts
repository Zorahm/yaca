import { describe, expect, it } from "vitest";

import { DEFAULT_PREFS } from "../core/client";
import { isCuaDriverTool } from "./RowSign";

describe("CUA Driver UI helpers and defaults", () => {
  it("recognizes cua-driver MCP tool names case-insensitively", () => {
    expect(isCuaDriverTool("mcp__cua-driver__click")).toBe(true);
    expect(isCuaDriverTool("mcp__cua_driver__get_window_state")).toBe(true);
    expect(isCuaDriverTool("mcp__CUA_DRIVER__click")).toBe(true);
    expect(isCuaDriverTool("mcp__CUA-Driver__screenshot")).toBe(true);
    expect(isCuaDriverTool("mcp__browser__click")).toBe(false);
    expect(isCuaDriverTool("ComputerAct")).toBe(false);
  });

  it("initializes DEFAULT_PREFS to native mode with cuaDriver defaults", () => {
    expect(DEFAULT_PREFS.computerUse).toBe(true);
    expect(DEFAULT_PREFS.computerUseMode).toBe("native");
    expect(DEFAULT_PREFS.cuaDriver).toEqual({
      binaryPath: null,
      overlay: true,
      extraTools: false,
    });
  });
});
