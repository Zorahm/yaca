/**
 * Other people's marks: the logos of the providers and of the MCP protocol.
 *
 * The interface's own icons are Phosphor, with one stroke across the whole
 * window. A logo was drawn by someone else, and redrawing it with that same
 * stroke would show a mark its owner does not have. So the marks come from
 * Devicons, from its single-colour set: it is painted in `currentColor` and sits
 * on the paper in the same ink as everything else (§2), with no brand colours in
 * the middle of a list.
 *
 * All of them pass through this file, so that a second icon set does not spread
 * across the window: where a mark fits is decided here, not in each section.
 */

// The `…Icon` components are the marks; the bare names are wordmarks, which at
// 15 px are a hairline. DeepSeek and z.ai ship one drawing each, under the
// bare name, and it is the mark.
import { useEffect, useState, type ComponentType } from "react";
import { Scales } from "@phosphor-icons/react";
import {
  ClaudeIcon as ClaudeColorIcon,
  Deepseek as DeepseekColorIcon,
  GoogleAiStudioIcon as GoogleAiStudioColorIcon,
  GoogleGeminiIcon as GoogleGeminiColorIcon,
  MetaIcon as MetaColorIcon,
  MistralAiIcon as MistralAiColorIcon,
  OpenrouterIcon as OpenrouterColorIcon,
  QwenIcon as QwenColorIcon,
} from "@dev.icons/react";
import {
  AnthropicIcon,
  Deepseek,
  GoogleAiStudioIcon,
  GoogleVertexAiIcon,
  GrokIcon,
  McpIcon,
  OpenaiIcon,
  OpenrouterIcon,
  Zai,
} from "@dev.icons/react/mono";

import type { Protocol } from "../core/client";
import {
  BUILTIN_PROVIDER_ID,
  CHATGPT_PROVIDER_ID,
  DECISION_PROVIDER_ID,
  GOOGLE_VERTEX_PROVIDER_ID,
  OPENAI_PROVIDER_ID,
  YANDEX_AI_STUDIO_PROVIDER_ID,
} from "../core/provider";
import type { Key as TranslationKey } from "../i18n";
import { resolveModelIcon } from "./modelIcon";

/** The Decision (System One) protocol and preset mark. */
export function DecisionMark({ size }: { size: number }) {
  return <Scales size={size} aria-hidden="true" />;
}

/** Official Yandex Cloud mark (`#5282FF`) for the Yandex AI Studio preset. */
function YandexCloudIcon({ size }: { size: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="#5282FF"
      aria-hidden="true"
    >
      <path d="M12 0C5.38 0 0 5.38 0 12s5.38 12 12 12 12-5.38 12-12S18.62 0 12 0zM7.163 20.618C4.152 18.927 2.12 15.702 2.12 12c0-5.46 4.42-9.88 9.88-9.88 1.429 0 2.496.536 3.029 1.187.534.65.684 1.715.5 3.253l-3.207.631c-2.905.532-4.506 2.148-5.06 5.065-.07.406-.15.812-.226 1.196-.031.157-.062.312-.09.46-.073.396-.143.773-.208 1.124-.093.505-.177.957-.247 1.34-.324 1.884-.06 3.276.672 4.242zm7.986-11.851c-.087.434-.167.867-.247 1.302-.081.434-.16.868-.247 1.301-.396 2.05-1.364 2.996-3.42 3.391l-2.391.474c.059-.296.119-.611.178-.927.022-.12.044-.241.067-.362.078-.421.157-.855.25-1.313.395-2.05 1.344-2.996 3.399-3.391l2.411-.475zM12 21.88c-1.429 0-2.496-.536-3.029-1.187s-.684-1.715-.5-3.253l3.18-.631c2.905-.532 4.507-2.148 5.08-5.046.069-.406.149-.812.226-1.196.031-.157.062-.311.09-.46.087-.471.171-.917.247-1.327.081-.432.154-.822.215-1.156.325-1.884.061-3.275-.671-4.242C19.848 5.073 21.88 8.298 21.88 12c0 5.46-4.42 9.88-9.88 9.88z" />
    </svg>
  );
}

/** By preset id (`core/provider` `PRESETS`). A map and not an object: a
    provider of one's own may be called `constructor`. */
const PROVIDER_MARKS = new Map<string, ComponentType<{ size: number }>>([
  [OPENAI_PROVIDER_ID, OpenaiIcon],
  [CHATGPT_PROVIDER_ID, OpenaiIcon],
  [BUILTIN_PROVIDER_ID, AnthropicIcon],
  ["google", GoogleAiStudioIcon],
  [GOOGLE_VERTEX_PROVIDER_ID, GoogleVertexAiIcon],
  [YANDEX_AI_STUDIO_PROVIDER_ID, YandexCloudIcon],
  ["openrouter", OpenrouterIcon],
  ["deepseek", Deepseek],
  ["zai", Zai],
  [DECISION_PROVIDER_ID, DecisionMark],
]);

/** The MCP protocol mark. Decorative: a label always stands beside it. */
export function McpMark({ size }: { size: number }) {
  return <McpIcon size={size} aria-hidden="true" />;
}

/**
 * The preset mark, or an optional initial for one's own provider.
 *
 * By identifier, not by address or name: presets are recognised exactly the way
 * the core recognises them. One's own gateway with the OpenAI address stays
 * without a mark — it belongs to someone else, and someone else's logo over it
 * would lie.
 */
export function ProviderMark({ id, size, fallbackName }: { id: string; size: number; fallbackName?: string }) {
  const Mark = PROVIDER_MARKS.get(id);
  if (Mark !== undefined) return <Mark size={size} aria-hidden="true" />;
  if (fallbackName === undefined) return null;
  return (
    <span className="provider-initial" aria-hidden="true">
      {Array.from(fallbackName.trim())[0]?.toLocaleUpperCase() ?? "?"}
    </span>
  );
}

/**
 * The protocol as its owner writes it. Proper names are not translated, so they
 * live here and not in the dictionaries: it is the same word in both languages.
 */
export const PROTOCOL_NAME: Record<Protocol, string> = {
  anthropic: "Anthropic",
  openai: "OpenAI",
  decision: "Decision",
};

/** Descriptive protocol label key shown in headers and tooltips. */
export const PROTOCOL_LABEL_KEY: Record<Protocol, TranslationKey> = {
  anthropic: "prov.protocol_anthropic",
  openai: "prov.protocol_openai",
  decision: "prov.protocol_decision",
};

/** The protocol mark: the request form has the same owner as the mark. */
export function ProtocolMark({ protocol, size }: { protocol: Protocol; size: number }) {
  switch (protocol) {
    case "anthropic":
      return <AnthropicIcon size={size} aria-hidden="true" />;
    case "openai":
      return <OpenaiIcon size={size} aria-hidden="true" />;
    case "decision":
      return <DecisionMark size={size} />;
  }
}

type DeviconComponent = ComponentType<{
  size: number;
  className?: string;
  "aria-hidden"?: boolean | "true" | "false";
}>;

/**
 * Static fast path for the most common models so they render on the first
 * frame without waiting for the lazy full Devicons chunk.
 * Dark/black-only brand marks (`OpenaiIcon`, `AnthropicIcon`, `Zai`, `GrokIcon`)
 * come from `@dev.icons/react/mono` (`currentColor`) so they stay legible on
 * dark surfaces.
 */
const STATIC_MODEL_MARKS = new Map<string, DeviconComponent>([
  ["GoogleGeminiIcon", GoogleGeminiColorIcon],
  ["ClaudeIcon", ClaudeColorIcon],
  ["Deepseek", DeepseekColorIcon],
  ["QwenIcon", QwenColorIcon],
  ["MetaIcon", MetaColorIcon],
  ["MistralAiIcon", MistralAiColorIcon],
  ["GrokIcon", GrokIcon],
  ["OpenaiIcon", OpenaiIcon],
  ["AnthropicIcon", AnthropicIcon],
  ["Zai", Zai],
  ["GoogleAiStudioIcon", GoogleAiStudioColorIcon],
  ["OpenrouterIcon", OpenrouterColorIcon],
]);

type DeviconPack = Record<string, DeviconComponent>;

let colorPackCache: DeviconPack | null = null;
let colorPackPromise: Promise<DeviconPack> | null = null;
let monoPackCache: DeviconPack | null = null;
let monoPackPromise: Promise<DeviconPack> | null = null;

function getCachedIcon(name: string, mono: boolean): DeviconComponent | null {
  const staticHit = STATIC_MODEL_MARKS.get(name);
  if (staticHit) return staticHit;
  const pack = mono ? monoPackCache : colorPackCache;
  return pack?.[name] ?? null;
}

function loadIconPack(mono: boolean): Promise<DeviconPack> {
  if (mono) {
    if (monoPackCache) return Promise.resolve(monoPackCache);
    if (!monoPackPromise) {
      monoPackPromise = import("@dev.icons/react/mono").then((mod) => {
        monoPackCache = mod as unknown as DeviconPack;
        return monoPackCache;
      });
    }
    return monoPackPromise;
  }
  if (colorPackCache) return Promise.resolve(colorPackCache);
  if (!colorPackPromise) {
    colorPackPromise = import("@dev.icons/react").then((mod) => {
      colorPackCache = mod as unknown as DeviconPack;
      return colorPackCache;
    });
  }
  return colorPackPromise;
}

/**
 * Devicons mark for the active model in the composer chip.
 * Resolves automatically across all exports of `@dev.icons/react` (using
 * `@dev.icons/react/mono` for dark/black-only marks).
 */
export function ModelColorMark({
  modelId,
  providerId,
  size,
  className,
}: {
  modelId: string;
  providerId?: string | null;
  size: number;
  className?: string;
}) {
  const resolved = resolveModelIcon(modelId, providerId);
  const iconName = resolved?.name ?? null;
  const useMono = resolved?.mono ?? false;

  const [, setLoadedVersion] = useState(0);

  useEffect(() => {
    if (!iconName || getCachedIcon(iconName, useMono)) return;
    let cancelled = false;
    void loadIconPack(useMono).then(() => {
      if (!cancelled) setLoadedVersion((v) => v + 1);
    });
    return () => {
      cancelled = true;
    };
  }, [iconName, useMono]);

  if (iconName) {
    const Mark = getCachedIcon(iconName, useMono);
    if (Mark) {
      return <Mark size={size} className={className} aria-hidden="true" />;
    }
    return null;
  }

  if (providerId?.toLowerCase() === DECISION_PROVIDER_ID) {
    return (
      <span className={className} aria-hidden="true">
        <DecisionMark size={size} />
      </span>
    );
  }

  return null;
}
