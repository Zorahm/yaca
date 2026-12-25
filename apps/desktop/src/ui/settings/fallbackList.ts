/**
 * Pure list operations for the Settings → Models fallback priority list.
 */

import { ROUTER_PROVIDER_ID, type ModelInfo, type ModelRef } from "../../core/client";
import { chatModels, modelKey } from "../modelSearch";

export function fallbackRefKey(ref: ModelRef): string {
  return `${ref.provider}\n${ref.model}`;
}

/** Chat-capable models that can act as fallback targets (excludes virtual router and decision models). */
export function eligibleFallbackModels(models: ModelInfo[]): ModelInfo[] {
  return chatModels(models).filter((m) => m.providerId !== ROUTER_PROVIDER_ID);
}

/** Eligible models not already present in `selected`. */
export function addableFallbackModels(models: ModelInfo[], selected: ModelRef[]): ModelInfo[] {
  const chosen = new Set(selected.map(fallbackRefKey));
  return eligibleFallbackModels(models).filter((m) => !chosen.has(modelKey(m)));
}

/** Appends a model to `selected` if it is not already there. */
export function addFallbackModel(selected: ModelRef[], ref: ModelRef): ModelRef[] {
  const key = fallbackRefKey(ref);
  if (selected.some((item) => fallbackRefKey(item) === key)) return selected;
  return [...selected, ref];
}

/** Removes the model at `index` from `selected`. */
export function removeFallbackModel(selected: ModelRef[], index: number): ModelRef[] {
  if (index < 0 || index >= selected.length) return selected;
  return selected.filter((_, idx) => idx !== index);
}

/** Moves the model at `index` up (`-1`) or down (`+1`) in priority order. */
export function moveFallbackModel(selected: ModelRef[], index: number, delta: -1 | 1): ModelRef[] {
  const next = index + delta;
  if (index < 0 || index >= selected.length || next < 0 || next >= selected.length) {
    return selected;
  }
  const copy = [...selected];
  const [item] = copy.splice(index, 1);
  copy.splice(next, 0, item);
  return copy;
}
