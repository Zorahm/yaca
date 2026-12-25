/**
 * Pure helpers for the Decision (System One) settings section: model sorting,
 * threshold/timeout parsing, and formatting.
 */

import { ROUTER_PROVIDER_ID, type ModelInfo, type ModelRef } from "../../core/client";
import { isDecisionModel } from "../../core/provider";
import { modelKey } from "../modelSearch";

/** Sentinel for Radix Select (which reserves `""` for unselected). */
export const AUTO_MODEL = "<auto>";

export const MIN_TIMEOUT_MS = 100;
export const MAX_TIMEOUT_MS = 300_000;

/** All models eligible to act as a Decision model, with Decision models first. */
export function decisionCandidates(models: ReadonlyArray<ModelInfo>): ModelInfo[] {
  return models
    .filter((m) => m.providerId !== ROUTER_PROVIDER_ID)
    .sort((a, b) => Number(isDecisionModel(b)) - Number(isDecisionModel(a)));
}

export function modelRefKey(ref: ModelRef): string {
  return `${ref.provider}\n${ref.model}`;
}

export function findCandidateByKey(
  candidates: ReadonlyArray<ModelInfo>,
  key: string,
): ModelRef | null {
  if (key === AUTO_MODEL) return null;
  const found = candidates.find((m) => modelKey(m) === key);
  return found ? { provider: found.providerId, model: found.id } : null;
}

/** Parses a `0..=1` probability threshold (accepts dot or comma). */
export function parseThresholdInput(raw: string): number | null {
  const cleaned = raw.trim().replace(",", ".");
  if (cleaned === "") return null;
  const value = Number(cleaned);
  if (!Number.isFinite(value) || value < 0 || value > 1) return null;
  return Math.round(value * 100) / 100;
}

export function formatThreshold(value: number): string {
  return value.toFixed(2);
}

/** Parses a timeout in seconds into milliseconds within `[MIN_TIMEOUT_MS, MAX_TIMEOUT_MS]`. */
export function parseTimeoutSeconds(raw: string): number | null {
  const cleaned = raw.trim().replace(",", ".");
  if (cleaned === "") return null;
  const seconds = Number(cleaned);
  if (!Number.isFinite(seconds)) return null;
  const ms = Math.round(seconds * 1000);
  if (ms < MIN_TIMEOUT_MS || ms > MAX_TIMEOUT_MS) return null;
  return ms;
}

export function formatTimeoutSeconds(ms: number): string {
  const seconds = ms / 1000;
  return Number.isInteger(seconds) ? String(seconds) : String(Number(seconds.toFixed(1)));
}
