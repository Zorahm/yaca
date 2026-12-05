/**
 * An MCP server as the settings form holds it (§10).
 */

import type { McpServerSettings } from "../../core/client";
import type { Key } from "../../i18n";

export type McpKind = "stdio" | "http";

export type McpDraft = {
  name: string;
  kind: McpKind;
  command: string;
  args: string;
  env: string;
  cwd: string;
  url: string;
  headers: string;
  disabled: boolean;
  kept: Pick<McpServerSettings, "startupTimeoutSecs" | "toolTimeoutSecs">;
};

export function kindOf(settings: McpServerSettings): McpKind {
  return settings.url !== null && settings.command === null ? "http" : "stdio";
}

export function emptyDraft(): McpDraft {
  return {
    name: "",
    kind: "stdio",
    command: "",
    args: "",
    env: "",
    cwd: "",
    url: "",
    headers: "",
    disabled: false,
    kept: { startupTimeoutSecs: null, toolTimeoutSecs: null },
  };
}

function pairsText(map: { [key in string]?: string }, separator: string): string {
  return Object.entries(map)
    .map(([name, value]) => `${name}${separator}${value ?? ""}`)
    .join("\n");
}

export function draftOf(name: string, settings: McpServerSettings): McpDraft {
  return {
    name,
    kind: kindOf(settings),
    command: settings.command ?? "",
    args: settings.args.join("\n"),
    env: pairsText(settings.env, "="),
    cwd: settings.cwd ?? "",
    url: settings.url ?? "",
    headers: pairsText(settings.headers, ": "),
    disabled: settings.disabled,
    kept: {
      startupTimeoutSecs: settings.startupTimeoutSecs,
      toolTimeoutSecs: settings.toolTimeoutSecs,
    },
  };
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");

function pairs(text: string, separator: string): Record<string, string> | null {
  const out: Record<string, string> = {};
  for (const line of lines(text)) {
    const at = line.indexOf(separator);
    if (at <= 0) return null;
    out[line.slice(0, at).trim()] = line.slice(at + separator.length).trim();
  }
  return out;
}

export function settingsOf(draft: McpDraft): McpServerSettings {
  const stdio = draft.kind === "stdio";
  const blank = (text: string) => (text.trim() === "" ? null : text.trim());
  return {
    command: stdio ? blank(draft.command) : null,
    args: stdio ? lines(draft.args) : [],
    env: stdio ? (pairs(draft.env, "=") ?? {}) : {},
    cwd: stdio ? blank(draft.cwd) : null,
    type: stdio ? null : "http",
    url: stdio ? null : blank(draft.url),
    headers: stdio ? {} : (pairs(draft.headers, ":") ?? {}),
    disabled: draft.disabled,
    ...draft.kept,
  };
}

const NAME = /^[A-Za-z0-9_-]+$/;

export function problemsOf(draft: McpDraft, taken: string[], isNew: boolean): Key[] {
  const out: Key[] = [];
  const name = draft.name.trim();
  if (name === "") out.push("mcp.problem_name_empty");
  else if (!NAME.test(name)) out.push("mcp.problem_name_chars");
  else if (isNew && taken.includes(name)) out.push("mcp.problem_name_taken");

  if (draft.kind === "stdio") {
    if (draft.command.trim() === "") out.push("mcp.problem_command_empty");
    if (pairs(draft.env, "=") === null) out.push("mcp.problem_env");
  } else {
    if (!/^https?:\/\/\S+$/.test(draft.url.trim())) out.push("mcp.problem_url");
    if (pairs(draft.headers, ":") === null) out.push("mcp.problem_headers");
  }
  return out;
}

export function targetOf(settings: McpServerSettings): string {
  if (kindOf(settings) === "http") return settings.url ?? "";
  return [settings.command ?? "", ...settings.args].join(" ").trim();
}
