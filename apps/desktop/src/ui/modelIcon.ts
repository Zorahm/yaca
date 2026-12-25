import { DARK_ONLY_DEVICONS, DEVICON_EXPORTS } from "virtual:devicons-index";

export interface ResolvedModelIcon {
  /** Component export name in `@dev.icons/react` (and `@dev.icons/react/mono`). */
  name: string;
  /** True when the color SVG is dark/black-only and should render via `/mono`. */
  mono: boolean;
}

const DARK_ONLY_SET = new Set<string>(DARK_ONLY_DEVICONS);

function normalizeKey(value: string): string {
  return value.toLowerCase().replace(/[^a-z0-9]/g, "");
}

/**
 * Normalized base name -> preferred Devicons export name.
 * Prefers `...Icon` marks over bare wordmarks (which turn into hairlines at
 * 13–15 px), falling back to the bare export when no `...Icon` exists (e.g.
 * `Deepseek`, `Zai`, `Nvidia`).
 */
const ICON_BY_KEY = (() => {
  const map = new Map<string, string>();
  for (const name of DEVICON_EXPORTS) {
    const isIcon = name.endsWith("Icon");
    const key = normalizeKey(isIcon ? name.slice(0, -4) : name);
    if (!key) continue;
    const existing = map.get(key);
    if (!existing || (isIcon && !existing.endsWith("Icon"))) {
      map.set(key, name);
    }
  }
  return map;
})();

/** Model-family tokens whose names differ from their Devicons component name. */
const MODEL_ALIASES: Record<string, string> = {
  gpt: "openai",
  chatgpt: "openai",
  codex: "openai",
  o1: "openai",
  o3: "openai",
  o4: "openai",
  glm: "zai",
  llama: "meta",
  muse: "meta",
  codestral: "mistralai",
  pixtral: "mistralai",
  devstral: "mistralai",
  ministral: "mistralai",
  gemini: "googlegemini",
  gemma: "googlegemma",
  palm: "googlepalm",
  moonshotai: "moonshot",
};

/** Provider-id fallbacks whose names differ from their Devicons component name. */
const PROVIDER_ALIASES: Record<string, string> = {
  google: "googleaistudio",
  moonshotai: "moonshot",
};

/**
 * Common model qualifiers and short names that collide with unrelated developer
 * tools in Devicons (`Base`, `Flow`, `Flux`, `Go`, `Play`, `Lite`, etc.).
 */
const IGNORED_TOKENS = new Set([
  "amp",
  "apex",
  "arc",
  "atom",
  "aura",
  "ava",
  "base",
  "beam",
  "bolt",
  "box",
  "bun",
  "dash",
  "dart",
  "echo",
  "edge",
  "flow",
  "flux",
  "git",
  "go",
  "halo",
  "hero",
  "iris",
  "iron",
  "jade",
  "lit",
  "lite",
  "lua",
  "make",
  "max",
  "mcp",
  "mono",
  "neat",
  "neon",
  "next",
  "nova",
  "onyx",
  "orca",
  "play",
  "poe",
  "pro",
  "pug",
  "pure",
  "pwa",
  "rift",
  "rush",
  "sage",
  "slim",
  "solo",
  "spark",
  "tor",
  "velo",
  "vim",
  "wave",
  "wise",
  "wix",
  "zero",
]);

function tokenize(value: string): string[] {
  return value
    .toLowerCase()
    .split(/[\s/._:-]+/)
    .filter(Boolean);
}

function lookupCandidate(
  candidate: string,
  aliases: Record<string, string>,
  allowIgnored: boolean,
): string | null {
  const aliased = aliases[candidate];
  if (aliased) {
    return ICON_BY_KEY.get(aliased) ?? null;
  }
  if (!allowIgnored && (candidate.length < 3 || IGNORED_TOKENS.has(candidate))) {
    return null;
  }
  return ICON_BY_KEY.get(candidate) ?? null;
}

function matchTokens(
  tokens: string[],
  aliases: Record<string, string>,
  allowIgnored = false,
): string | null {
  // Check adjacent pairs first so compound brand names like `mistral-ai`,
  // `google-gemini`, or `hugging-face` win over single-word matches.
  for (let i = 0; i < tokens.length - 1; i++) {
    const pair = tokens[i] + tokens[i + 1];
    const match = lookupCandidate(pair, aliases, allowIgnored);
    if (match) return match;
  }
  for (const token of tokens) {
    const match = lookupCandidate(token, aliases, allowIgnored);
    if (match) return match;
    const stripped = token.replace(/\d+$/, "");
    if (stripped && stripped !== token) {
      const strippedMatch = lookupCandidate(stripped, aliases, allowIgnored);
      if (strippedMatch) return strippedMatch;
    }
  }
  return null;
}

function toResult(name: string): ResolvedModelIcon {
  return { name, mono: DARK_ONLY_SET.has(name) };
}

/**
 * Resolves the best `@dev.icons/react` export for a model by matching tokens
 * from the model name (after the last `/`), then its namespace prefix, then
 * the provider id.
 */
export function resolveModelIcon(
  modelId: string,
  providerId?: string | null,
): ResolvedModelIcon | null {
  const slash = modelId.lastIndexOf("/");
  const modelPart = slash >= 0 ? modelId.slice(slash + 1) : modelId;
  const prefixPart = slash >= 0 ? modelId.slice(0, slash) : "";

  const modelMatch = matchTokens(tokenize(modelPart), MODEL_ALIASES);
  if (modelMatch) return toResult(modelMatch);

  if (prefixPart) {
    const prefixTokens = tokenize(prefixPart);
    const prefixJoined = normalizeKey(prefixPart);
    const prefixMatch =
      lookupCandidate(prefixJoined, MODEL_ALIASES, false) ??
      matchTokens(prefixTokens, MODEL_ALIASES);
    if (prefixMatch) return toResult(prefixMatch);
  }

  if (providerId) {
    const providerKey = normalizeKey(providerId);
    const providerMatch =
      lookupCandidate(providerKey, PROVIDER_ALIASES, true) ??
      matchTokens(tokenize(providerId), PROVIDER_ALIASES);
    if (providerMatch) return toResult(providerMatch);
  }

  return null;
}
