import { describe, expect, it } from "vitest";

import type { ModelInfo } from "../../core/client";
import { modelKey } from "../modelSearch";
import {
  AUTO_MODEL,
  decisionCandidates,
  findCandidateByKey,
  formatThreshold,
  formatTimeoutSeconds,
  modelRefKey,
  parseThresholdInput,
  parseTimeoutSeconds,
} from "./decisionConfig";

const model = (providerId: string, id: string, decision?: boolean): ModelInfo =>
  ({ providerId, id, displayName: id, decision }) as ModelInfo;

describe("decisionConfig helpers", () => {
  it("excludes the virtual router and places Decision provider and flagged Decision models first", () => {
    const list = [
      model("openai", "gpt-4o-mini"),
      model("router", "auto"),
      model("decision", "jev-2b"),
      model("ollama", "jev-local", true),
      model("jev-cloud", "jev-cloud-2b", true),
      model("anthropic", "claude-haiku"),
    ];
    expect(decisionCandidates(list).map((m) => `${m.providerId}/${m.id}`)).toEqual([
      "decision/jev-2b",
      "ollama/jev-local",
      "jev-cloud/jev-cloud-2b",
      "openai/gpt-4o-mini",
      "anthropic/claude-haiku",
    ]);
  });

  it("maps select keys back to ModelRef and handles automatic selection", () => {
    const candidates = [model("decision", "jev-2b"), model("openai", "gpt-4o-mini")];
    expect(findCandidateByKey(candidates, AUTO_MODEL)).toBeNull();
    expect(findCandidateByKey(candidates, modelKey(candidates[0]))).toEqual({
      provider: "decision",
      model: "jev-2b",
    });
    expect(modelRefKey({ provider: "decision", model: "jev-2b" })).toBe(modelKey(candidates[0]));
  });

  it("parses and formats noul probability thresholds", () => {
    expect(parseThresholdInput("0.6")).toBe(0.6);
    expect(parseThresholdInput("0,75")).toBe(0.75);
    expect(parseThresholdInput("0")).toBe(0);
    expect(parseThresholdInput("1")).toBe(1);
    expect(parseThresholdInput("-0.1")).toBeNull();
    expect(parseThresholdInput("1.05")).toBeNull();
    expect(parseThresholdInput("")).toBeNull();
    expect(parseThresholdInput("abc")).toBeNull();
    expect(formatThreshold(0.6)).toBe("0.60");
    expect(formatThreshold(0.85)).toBe("0.85");
  });

  it("parses and formats timeout seconds within bounds", () => {
    expect(parseTimeoutSeconds("15")).toBe(15_000);
    expect(parseTimeoutSeconds("1,5")).toBe(1_500);
    expect(parseTimeoutSeconds("0.1")).toBe(100);
    expect(parseTimeoutSeconds("300")).toBe(300_000);
    expect(parseTimeoutSeconds("0.05")).toBeNull();
    expect(parseTimeoutSeconds("301")).toBeNull();
    expect(parseTimeoutSeconds("-1")).toBeNull();
    expect(parseTimeoutSeconds("")).toBeNull();
    expect(formatTimeoutSeconds(15_000)).toBe("15");
    expect(formatTimeoutSeconds(1_500)).toBe("1.5");
  });
});
