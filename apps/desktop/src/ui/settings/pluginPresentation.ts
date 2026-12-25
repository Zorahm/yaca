/** Display paths keep the useful ends; full paths remain available for copying. */
export function compactPluginPath(path: string): string {
  const normalized = path.replace(/\\/g, "/").replace(/^\/\/\?\//, "");
  const home = normalized.replace(
    /^(?:[A-Za-z]:\/Users\/[^/]+|\/Users\/[^/]+|\/home\/[^/]+)(?=\/)/i,
    "~",
  );
  if (home.length <= 56) return home;
  const parts = home.split("/");
  const tail = parts.pop() ?? "";
  return `${parts.slice(0, 3).join("/")}/…/${tail}`;
}

type ParsedSemver = {
  nums: [number, number, number];
  pre: string[];
};

function parseSemver(raw: string): ParsedSemver | null {
  const withoutBuild = raw.split("+")[0];
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/.exec(withoutBuild);
  if (!match) return null;
  return {
    nums: [Number(match[1]), Number(match[2]), Number(match[3])],
    pre: match[4] ? match[4].split(".") : [],
  };
}

export function newerPluginVersion(current: string | null, next: string | null): boolean {
  if (!current || !next) return false;
  const a = parseSemver(current);
  const b = parseSemver(next);
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) {
    if (a.nums[i] !== b.nums[i]) return b.nums[i] > a.nums[i];
  }
  if (a.pre.length === 0 && b.pre.length === 0) return false;
  if (a.pre.length > 0 && b.pre.length === 0) return true;
  if (a.pre.length === 0 && b.pre.length > 0) return false;
  const len = Math.max(a.pre.length, b.pre.length);
  for (let i = 0; i < len; i++) {
    const segA = a.pre[i];
    const segB = b.pre[i];
    if (segA === undefined) return true;
    if (segB === undefined) return false;
    if (segA === segB) continue;
    const numA = /^\d+$/.test(segA) ? Number(segA) : null;
    const numB = /^\d+$/.test(segB) ? Number(segB) : null;
    if (numA !== null && numB !== null) return numB > numA;
    if (numA !== null) return false;
    if (numB !== null) return true;
    return segB > segA;
  }
  return false;
}

export function marketplaceSourceTarget(
  source: string,
): { kind: "url" | "path"; value: string } | null {
  if (/^https?:\/\//i.test(source)) return { kind: "url", value: source.replace(/\.git$/, "") };
  const ssh = /^git@([^:]+):(.+?)(?:\.git)?$/.exec(source);
  if (ssh) return { kind: "url", value: `https://${ssh[1]}/${ssh[2]}` };
  if (/^(?:[A-Za-z]:[\\/]|\/|\\\\|\.\.?[\\/])/.test(source)) return { kind: "path", value: source };
  if (/^[\w.-]+\/[\w.-]+$/.test(source))
    return { kind: "url", value: `https://github.com/${source}` };
  return null;
}

export function showMarketplaceSource(name: string, source: string): boolean {
  return (
    source !== name &&
    !(/^[\w.-]+\/[\w.-]+$/.test(source) && source.split("/")[1] === name)
  );
}

/** Shared predicate matching the built-in official catalog across Discover & Sections. */
export function isOfficialUnfetchedMarketplace(market: {
  origin: string;
  fetched: boolean;
  error: string | null;
}): boolean {
  return market.origin === "builtin" && !market.fetched && !market.error;
}

export type InstallSourceKind = "github" | "skills" | "cli" | "local" | "url";

const CLI_PREFIX_RE = /^(?:\/plugins?\b|(?:claude|codex|yaca)\s+plugins?\b)/i;
const SKILLS_CLI_RE =
  /^(?:(?:npx|pnpx|bunx)\s+(?:(?:-y|--yes)\s+)?skills\s+(?:add|install)\b|(?:yaca\s+)?skills\s+(?:add|install)\b)/i;
const LOCAL_PATH_RE = /^(?:[A-Za-z]:[\\/]|\\\\|~[\\/]|\.\.?[\\/]|file:\/\/|\/)/i;
const GITHUB_URL_RE = /^https?:\/\/(?:www\.)?github\.com\/[\w.-]+\/[\w.-]+/i;
const GITHUB_SSH_RE = /^git@github\.com:[\w.-]+\/[\w.-]+/i;
const GITHUB_SHORTHAND_RE = /^[\w.-]+\/[\w.-]+(?:[@#/].*)?$/;
const BARE_DOMAIN_RE = /^(?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,}$/;

/** Detects the install source type live as the user types in the omni-input. */
export function detectInstallSourceKind(raw: string): InstallSourceKind | null {
  const s = raw.trim();
  if (!s) return null;
  if (SKILLS_CLI_RE.test(s) || /^https?:\/\/(?:www\.)?skills\.sh\b/i.test(s)) return "skills";
  if (CLI_PREFIX_RE.test(s)) return "cli";
  if (GITHUB_URL_RE.test(s) || GITHUB_SSH_RE.test(s)) return "github";
  if (LOCAL_PATH_RE.test(s)) return "local";
  if (/^https?:\/\//i.test(s) || /^git@/i.test(s) || /^(?:ssh|git):\/\//i.test(s)) return "url";
  const firstSegment = s.split("/")[0]?.split("@")[0]?.split("#")[0] ?? "";
  if (GITHUB_SHORTHAND_RE.test(s) && !BARE_DOMAIN_RE.test(firstSegment)) return "github";
  return null;
}

/** Avoids repeating the plugin's own name as a redundant source badge. */
export function showPluginSourceBadge(name: string, source: string | null): boolean {
  if (!source) return false;
  const trimmed = source.trim();
  if (!trimmed) return false;
  const normName = name.trim().toLowerCase();
  const normSource = trimmed.toLowerCase().replace(/\.git$/, "");
  if (normSource === normName) return false;
  const tail = normSource.split("/").pop()?.split("@")[0] ?? normSource;
  if (tail === normName) return false;
  return true;
}

/** Resolves a browsable repository/homepage URL for a catalog entry when available. */
export function catalogEntryRepoUrl(
  entry: { homepage: string | null; source: string; marketplace: string },
  markets: readonly { name: string; source: string }[],
): string | null {
  if (entry.homepage && /^https?:\/\//i.test(entry.homepage.trim())) {
    return entry.homepage.trim();
  }
  const direct = marketplaceSourceTarget(entry.source);
  if (direct?.kind === "url") return direct.value;
  const market = markets.find((m) => m.name === entry.marketplace);
  if (market) {
    const parent = marketplaceSourceTarget(market.source);
    if (parent?.kind === "url") return parent.value;
  }
  return null;
}

export function hasExecutableComponents(contents: {
  hooks: readonly unknown[];
  mcpServers: readonly unknown[];
  lspServers: readonly unknown[];
}): boolean {
  return contents.hooks.length > 0 || contents.mcpServers.length > 0 || contents.lspServers.length > 0;
}

export type PluginCategoryIcon =
  | "code"
  | "testing"
  | "security"
  | "design"
  | "productivity"
  | "data"
  | "ai"
  | "cloud"
  | "git"
  | "docs"
  | "terminal"
  | "monogram";

export function categoryIconKind(category: string | null): PluginCategoryIcon {
  if (!category) return "monogram";
  const c = category.trim().toLowerCase();
  if (/(security|audit|auth|vuln|compliance)/.test(c)) return "security";
  if (/(test|qa|debug|verify|lint|quality)/.test(c)) return "testing";
  if (/(design|ui|ux|frontend|style|css|figma|visual)/.test(c)) return "design";
  if (/(data|sql|db|database|analytics|postgres|mongo)/.test(c)) return "data";
  if (/(cloud|deploy|devops|infra|docker|k8s|ci|cd|monitoring|obs)/.test(c)) return "cloud";
  if (/(git|review|pr|commit|workflow|version)/.test(c)) return "git";
  if (/(doc|write|content|markdown|note|wiki|knowledge)/.test(c)) return "docs";
  if (/(ai|ml|llm|agent|model|prompt|eval|mcp)/.test(c)) return "ai";
  if (/(cli|shell|terminal|tool|script|auto)/.test(c)) return "terminal";
  if (/(prod|plan|task|project|manage|collab|comm)/.test(c)) return "productivity";
  if (/(dev|code|eng|lang|sdk|api|web|mobile|backend|build)/.test(c)) return "code";
  return "monogram";
}

export function pluginMonogram(name: string): string {
  const cleaned = name.trim().replace(/^[@./_-]+/, "");
  return (cleaned[0] ?? "?").toUpperCase();
}
