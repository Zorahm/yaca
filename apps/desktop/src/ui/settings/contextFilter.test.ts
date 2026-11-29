import { describe, expect, it } from "vitest";

import type { SkillInfo } from "../../core/client";
import {
  countByScope,
  countLines,
  filterSkills,
  firstMeaningfulLine,
  skillInvocationKey,
} from "./contextFilter";

const SKILLS: SkillInfo[] = [
  {
    name: "rust-core-tests",
    description: "Run golden MockProvider tests before commit.",
    path: "/repo/.yaca/skills/rust-core-tests/SKILL.md",
    scope: "project",
    modelInvocable: true,
    userInvocable: true,
  },
  {
    name: "release-notes",
    description: "Collect changelog entries since the last tag.",
    path: "/home/user/.yaca/skills/release-notes/SKILL.md",
    scope: "user",
    modelInvocable: false,
    userInvocable: true,
  },
  {
    name: "solo-git",
    description: "Commit and push only on explicit command.",
    path: "/home/user/.gemini/plugins/zowork/skills/solo-git/SKILL.md",
    scope: "plugin",
    modelInvocable: true,
    userInvocable: false,
  },
];

describe("contextFilter", () => {
  it("picks first non-heading line as excerpt and falls back to stripped heading", () => {
    expect(firstMeaningfulLine("")).toBe("");
    expect(firstMeaningfulLine("# Heading\n\nFirst body line.")).toBe("First body line.");
    expect(firstMeaningfulLine("## Only Heading\n")).toBe("Only Heading");
  });

  it("counts lines accurately across LF and CRLF", () => {
    expect(countLines("")).toBe(0);
    expect(countLines("one")).toBe(1);
    expect(countLines("one\r\ntwo\nthree")).toBe(3);
  });

  it("filters skills by scope and query across name, description, and path", () => {
    expect(filterSkills(SKILLS, "all", "")).toHaveLength(3);
    expect(filterSkills(SKILLS, "project", "").map((s) => s.name)).toEqual(["rust-core-tests"]);
    expect(filterSkills(SKILLS, "all", "GOLDEN").map((s) => s.name)).toEqual(["rust-core-tests"]);
    expect(filterSkills(SKILLS, "all", "zowork").map((s) => s.name)).toEqual(["solo-git"]);
    expect(filterSkills(SKILLS, "user", "golden")).toEqual([]);
  });

  it("counts skills by scope", () => {
    expect(countByScope(SKILLS)).toEqual({
      all: 3,
      project: 1,
      user: 1,
      plugin: 1,
    });
  });

  it("maps invocation flags to i18n keys", () => {
    expect(skillInvocationKey(SKILLS[0])).toBe("proj.skills_auto_and_slash");
    expect(skillInvocationKey(SKILLS[1])).toBe("proj.skills_slash_only");
    expect(skillInvocationKey(SKILLS[2])).toBe("proj.skills_model_only");
  });
});
