import { describe, expect, it } from "vitest";

import type { ModelInfo, ModelRef } from "../../core/client";
import {
  addFallbackModel,
  addableFallbackModels,
  eligibleFallbackModels,
  moveFallbackModel,
  removeFallbackModel,
} from "./fallbackList";

function model(providerId: string, id: string, displayName = id): ModelInfo {
  return {
    id,
    providerId,
    displayName,
    contextMax: 128_000,
    contextSource: "provider_reported",
    maxOutput: 8192,
    pricing: { input: 1, output: 2 },
    supportsEffort: false,
    supportsThinking: false,
    supportsImages: true,
    pricingByHand: false,
    byHand: false,
    enabled: true,
  };
}

describe("fallbackList helpers", () => {
  it("excludes virtual router and decision providers from eligible fallback targets", () => {
    const models = [
      model("anthropic", "claude-sonnet"),
      model("openai", "gpt-4o"),
      model("router", "auto"),
      model("decision", "systemone-mini"),
    ];
    expect(eligibleFallbackModels(models).map((m) => `${m.providerId}/${m.id}`)).toEqual([
      "anthropic/claude-sonnet",
      "openai/gpt-4o",
    ]);
  });

  it("filters already-selected models out of addable choices", () => {
    const models = [model("anthropic", "claude-sonnet"), model("openai", "gpt-4o")];
    const selected: ModelRef[] = [{ provider: "openai", model: "gpt-4o" }];
    expect(addableFallbackModels(models, selected).map((m) => m.id)).toEqual(["claude-sonnet"]);
  });

  it("adds, reorders, and removes models without duplicating", () => {
    const a: ModelRef = { provider: "anthropic", model: "claude" };
    const b: ModelRef = { provider: "openai", model: "gpt-4o" };
    const c: ModelRef = { provider: "google", model: "gemini" };

    let list: ModelRef[] = [];
    list = addFallbackModel(list, a);
    list = addFallbackModel(list, a);
    list = addFallbackModel(list, b);
    list = addFallbackModel(list, c);
    expect(list).toEqual([a, b, c]);

    list = moveFallbackModel(list, 2, -1);
    expect(list).toEqual([a, c, b]);

    // Boundary moves are no-ops.
    expect(moveFallbackModel(list, 0, -1)).toEqual([a, c, b]);
    expect(moveFallbackModel(list, 2, 1)).toEqual([a, c, b]);

    list = removeFallbackModel(list, 1);
    expect(list).toEqual([a, b]);
  });
});
