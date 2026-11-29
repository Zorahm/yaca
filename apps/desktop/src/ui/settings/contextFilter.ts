/** Pure helpers for filtering and summarizing project context layers. */

import type { SkillInfo, SkillScope } from "../../core/client";

export type ContextTab = "skills" | "commands" | "memory" | "instructions" | "problems";
export type SkillScopeFilter = "all" | SkillScope;

/**
 * Picks the first meaningful line for the pinned instructions summary,
 * preferring the first non-heading prose line when available.
 */
export function firstMeaningfulLine(text: string): string {
  const lines = text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  if (lines.length === 0) return "";
  const prose = lines.find((line) => !line.startsWith("#"));
  if (prose !== undefined) return prose;
  return lines[0].replace(/^#+\s*/, "");
}

/** Counts lines in an instructions file without inflating empty text to 1. */
export function countLines(text: string): number {
  if (text === "") return 0;
  return text.split(/\r?\n/).length;
}

/** Filters skills by scope and case-insensitive substring across name, description, and path. */
export function filterSkills(
  skills: readonly SkillInfo[],
  scope: SkillScopeFilter,
  query: string,
): SkillInfo[] {
  const needle = query.trim().toLowerCase();
  return skills.filter((skill) => {
    if (scope !== "all" && skill.scope !== scope) return false;
    if (needle === "") return true;
    return (
      skill.name.toLowerCase().includes(needle) ||
      skill.description.toLowerCase().includes(needle) ||
      skill.path.toLowerCase().includes(needle)
    );
  });
}

/** Counts skills per scope for filter pills. */
export function countByScope(skills: readonly SkillInfo[]): Record<SkillScopeFilter, number> {
  const counts: Record<SkillScopeFilter, number> = {
    all: skills.length,
    project: 0,
    user: 0,
    plugin: 0,
  };
  for (const skill of skills) {
    counts[skill.scope] += 1;
  }
  return counts;
}

/** Returns the i18n key describing how a skill can be invoked. */
export function skillInvocationKey(
  skill: Pick<SkillInfo, "modelInvocable" | "userInvocable">,
): "proj.skills_auto_and_slash" | "proj.skills_slash_only" | "proj.skills_model_only" {
  if (!skill.modelInvocable) return "proj.skills_slash_only";
  if (!skill.userInvocable) return "proj.skills_model_only";
  return "proj.skills_auto_and_slash";
}
