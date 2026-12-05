/**
 * The quick setup of the router (§10): three models, one ready configuration.
 */

import type { ModelInfo } from "../../core/client";
import { modelKey } from "../modelSearch";

export const NO_MODEL = "-";

export type Picks = {
  decider: string;
  fallback: string;
  strong: string;
};

export const emptyPicks: Picks = { decider: NO_MODEL, fallback: NO_MODEL, strong: NO_MODEL };

const TIMEOUT_MS = 3000;

export function configText(models: ModelInfo[], picks: Picks): string | null {
  const find = (key: string) => models.find((m) => modelKey(m) === key);
  const decider = find(picks.decider);
  const fallback = find(picks.fallback);
  const strong = find(picks.strong);
  if (decider === undefined || fallback === undefined || strong === undefined) return null;

  const ref = (m: ModelInfo) => ({ provider: m.providerId, model: m.id });
  return JSON.stringify(
    {
      name: "auto",
      decisionModel: { ...ref(decider), timeoutMs: TIMEOUT_MS },
      default: ref(fallback),
      signals: [
        {
          name: "needs_reasoning",
          question: {
            type: "noul",
            instructions: "Does answering this request need multi-step reasoning?",
          },
        },
      ],
      decisions: [
        {
          name: "hard",
          priority: 100,
          onUnknown: "noMatch",
          rules: { signal: { name: "needs_reasoning", predicate: { gte: 0.7 } } },
          model: ref(strong),
        },
      ],
    },
    null,
    2,
  );
}

type ModelRef = { provider?: unknown; model?: unknown };

function matchRef(models: ModelInfo[], ref: unknown): string {
  if (!ref || typeof ref !== "object") return NO_MODEL;
  const { provider, model } = ref as ModelRef;
  if (typeof provider !== "string" || typeof model !== "string") return NO_MODEL;
  const found = models.find((m) => m.providerId === provider && m.id === model);
  return found ? modelKey(found) : NO_MODEL;
}

/** Hydrates quick-setup picks from a parseable `routing.json` when possible. */
export function picksFromConfigText(models: ModelInfo[], text: string): Picks {
  try {
    const parsed = JSON.parse(text) as {
      decisionModel?: unknown;
      default?: unknown;
      decisions?: Array<{ model?: unknown }>;
    };
    if (!parsed || typeof parsed !== "object") return emptyPicks;
    return {
      decider: matchRef(models, parsed.decisionModel),
      fallback: matchRef(models, parsed.default),
      strong: matchRef(models, parsed.decisions?.[0]?.model),
    };
  } catch {
    return emptyPicks;
  }
}
