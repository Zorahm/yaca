/** Project context layers: pinned instructions summary + segmented tabs for skills, commands, memory, instructions, and diagnostics. */

import { ArrowClockwise, Check, Copy } from "@phosphor-icons/react";
import { useCallback, useEffect, useRef, useState } from "react";

import {
  openProjectInstructions,
  projectCommands,
  projectInstructionsPreview,
  projectMemoryList,
  projectSkills,
  type MemoryNote,
  type SkillInfo,
  type SkillReport,
  type SlashCommand,
} from "../../core/client";
import { t, tp, type Key } from "../../i18n";
import { useCopy } from "../useCopy";
import {
  Badge,
  FilterPills,
  SearchInput,
  SettingsHeader,
  SettingsTabs,
} from "./Primitives";
import {
  countByScope,
  countLines,
  filterSkills,
  firstMeaningfulLine,
  skillInvocationKey,
  type ContextTab,
  type SkillScopeFilter,
} from "./contextFilter";
import { MemoryTab, type MemoryEditorState } from "./MemoryTab";
import { InspectorDrawer, SkillDocBody } from "./InspectorDrawer";
import { compactPluginPath } from "./pluginPresentation";
import "./context.css";

const SCOPE_LABEL: Record<SkillInfo["scope"], Key> = {
  project: "proj.skills_project",
  user: "proj.skills_user",
  plugin: "proj.skills_plugin",
};

const SCOPE_ORDER: SkillScopeFilter[] = ["all", "project", "user", "plugin"];

export function ContextSection({
  project,
  onRegisterEscape,
}: {
  project: string;
  onRegisterEscape?: (fn: (() => boolean) | null) => void;
}) {
  const [loading, setLoading] = useState(true);
  const [instructions, setInstructions] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [commands, setCommands] = useState<SlashCommand[]>([]);
  const [memories, setMemories] = useState<MemoryNote[]>([]);
  const [skills, setSkills] = useState<SkillReport>({ skills: [], diagnostics: [] });
  const [tab, setTab] = useState<ContextTab>("skills");
  const [scope, setScope] = useState<SkillScopeFilter>("all");
  const [query, setQuery] = useState("");
  const [expandedCmd, setExpandedCmd] = useState<string | null>(null);
  const [memoryEditing, setMemoryEditing] = useState<MemoryEditorState | null>(null);
  const [inspectedSkill, setInspectedSkill] = useState<SkillInfo | null>(null);
  const mounted = useRef(true);
  const loadSeq = useRef(0);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const reloadAll = useCallback(() => {
    const seq = ++loadSeq.current;
    setLoading(true);
    setError(null);

    void Promise.allSettled([
      projectInstructionsPreview(project),
      projectCommands(project),
      projectSkills(project),
      projectMemoryList(project),
    ]).then(([instRes, cmdRes, skillRes, memRes]) => {
      if (!mounted.current || seq !== loadSeq.current) return;
      const errors: string[] = [];

      if (instRes.status === "fulfilled") {
        setInstructions(instRes.value?.[0] ?? null);
        setText(instRes.value?.[1] ?? "");
      } else {
        errors.push(String(instRes.reason));
      }

      if (cmdRes.status === "fulfilled") {
        setCommands(cmdRes.value);
      } else {
        setCommands([]);
        errors.push(String(cmdRes.reason));
      }

      if (skillRes.status === "fulfilled") {
        setSkills(skillRes.value);
        if (skillRes.value.diagnostics.length === 0) {
          setTab((now) => (now === "problems" ? "skills" : now));
        }
      } else {
        setSkills({ skills: [], diagnostics: [] });
        errors.push(String(skillRes.reason));
      }

      if (memRes.status === "fulfilled") {
        setMemories(memRes.value);
      } else {
        setMemories([]);
        errors.push(String(memRes.reason));
      }

      if (errors.length > 0) setError(errors.join("\n"));
      setLoading(false);
    });
  }, [project]);

  useEffect(() => {
    setInstructions(null);
    setText("");
    setScope("all");
    setQuery("");
    setExpandedCmd(null);
    setMemoryEditing(null);
    reloadAll();
  }, [project, reloadAll]);

  const reloadMemories = () => {
    void projectMemoryList(project).then(
      (list) => {
        if (mounted.current) setMemories(list);
      },
      (e: unknown) => {
        if (mounted.current) setError(String(e));
      },
    );
  };

  const openEditor = () => {
    void openProjectInstructions(project).catch((e: unknown) => {
      if (mounted.current) setError(String(e));
    });
  };

  const lines = countLines(text);
  const excerpt = firstMeaningfulLine(text);
  const scopeCounts = countByScope(skills.skills);
  const filteredSkills = filterSkills(skills.skills, scope, query);
  const problemCount = skills.diagnostics.length;
  const visibleTab: ContextTab = tab === "problems" && problemCount === 0 ? "skills" : tab;

  return (
    <div className="ctx-page">
      <SettingsHeader
        title={t("settings.context")}
        lede={t("proj.context_lede")}
        actions={
          <button
            type="button"
            className="btn btn-small"
            disabled={loading}
            onClick={reloadAll}
          >
            <ArrowClockwise size={14} className={loading ? "spin" : undefined} aria-hidden="true" />
            {t("mcp.refresh")}
          </button>
        }
      />

      {error !== null && (
        <div className="set-error" role="alert">
          {error}
        </div>
      )}

      {loading ? (
        <div aria-busy="true" aria-label={t("mkt.loading")}>
          <div className="ctx-skeleton-bar" />
          <div className="ctx-cards-grid">
            <div className="ctx-skeleton-card" />
            <div className="ctx-skeleton-card" />
          </div>
        </div>
      ) : (
        <>
          <div className="ctx-pinned-card">
            <div className="ctx-pinned-left">
              <div className="ctx-pinned-title">
                {instructions !== null ? (
                  <>
                    <span className="ctx-pinned-file">{instructions}</span>
                    <Badge tone="ok">
                      {t("proj.instructions_active")} · {tp("proj.instructions_lines", lines)}
                    </Badge>
                  </>
                ) : (
                  <span className="ctx-pinned-name">{t("proj.instructions")}</span>
                )}
              </div>
              <div className="ctx-pinned-sub">
                {instructions !== null ? (excerpt || t("proj.instructions")) : t("proj.instructions_none")}
              </div>
            </div>
            {instructions !== null && (
              <div className="ctx-pinned-actions">
                {visibleTab !== "instructions" && (
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() => setTab("instructions")}
                  >
                    {t("proj.instructions_show")}
                  </button>
                )}
                <button type="button" className="btn btn-small btn-accent" onClick={openEditor}>
                  {t("settings.open_editor")}
                </button>
              </div>
            )}
          </div>

          <SettingsTabs<ContextTab>
            label={t("proj.context_tabs")}
            value={visibleTab}
            onChange={setTab}
            tabs={[
              { value: "skills", label: t("proj.skills"), badge: skills.skills.length },
              { value: "commands", label: t("proj.commands"), badge: commands.length },
              { value: "memory", label: t("proj.memory"), badge: memories.length },
              { value: "instructions", label: t("proj.instructions") },
              ...(problemCount > 0
                ? [
                    {
                      value: "problems" as const,
                      label: t("proj.problems_tab"),
                      badge: problemCount,
                      badgeTone: "err" as const,
                    },
                  ]
                : []),
            ]}
          />

          {visibleTab === "skills" && (
            <div role="tabpanel" aria-label={t("proj.skills")}>
              <p className="ctx-layer-hint">{t("proj.skills_hint")}</p>
              {skills.skills.length === 0 ? (
                <div className="set-empty">{t("proj.skills_none")}</div>
              ) : (
                <>
                  <div className="ctx-filter-bar">
                    <SearchInput
                      value={query}
                      onChange={setQuery}
                      placeholder={t("proj.skills_filter_placeholder")}
                      label={t("proj.skills_filter_placeholder")}
                      clearLabel={t("proj.filter_reset")}
                    />
                    <FilterPills<SkillScopeFilter>
                      label={t("proj.skills")}
                      value={scope}
                      onChange={setScope}
                      options={SCOPE_ORDER.map((key) => ({
                        value: key,
                        label: `${key === "all" ? t("agents.filter_all") : t(SCOPE_LABEL[key])} · ${scopeCounts[key]}`,
                      }))}
                    />
                  </div>

                  {filteredSkills.length === 0 ? (
                    <div className="ctx-empty-filtered">
                      <span>{t("mkt.empty")}</span>
                      <button
                        type="button"
                        className="btn btn-small"
                        onClick={() => {
                          setScope("all");
                          setQuery("");
                        }}
                      >
                        {t("proj.filter_reset")}
                      </button>
                    </div>
                  ) : (
                    <div className="ctx-cards-grid">
                      {filteredSkills.map((skill) => (
                        <SkillCard
                          key={`${skill.scope}:${skill.path}:${skill.name}`}
                          skill={skill}
                          onInspect={() => setInspectedSkill(skill)}
                        />
                      ))}
                    </div>
                  )}
                </>
              )}
            </div>
          )}

          {visibleTab === "commands" && (
            <div role="tabpanel" aria-label={t("proj.commands")}>
              <p className="ctx-layer-hint">{t("proj.commands_hint")}</p>
              {commands.length === 0 ? (
                <div className="set-empty">{t("proj.commands_none")}</div>
              ) : (
                <div className="set-rows">
                  {commands.map((command) => {
                    const open = expandedCmd === command.name;
                    return (
                      <div key={command.name} className="ctx-cmd-row">
                        <div className="ctx-cmd-head">
                          <div className="ctx-cmd-main">
                            <span className="ctx-cmd-name">/{command.name}</span>
                            {command.description !== "" && (
                              <span className="ctx-cmd-desc">{command.description}</span>
                            )}
                          </div>
                          {command.body.trim() !== "" && (
                            <button
                              type="button"
                              className="btn btn-small"
                              aria-expanded={open}
                              onClick={() => setExpandedCmd(open ? null : command.name)}
                            >
                              {open ? t("proj.commands_hide_body") : t("proj.commands_show_body")}
                            </button>
                          )}
                        </div>
                        {open && <pre className="ctx-cmd-body">{command.body}</pre>}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          )}

          {visibleTab === "memory" && (
            <MemoryTab
              project={project}
              notes={memories}
              editing={memoryEditing}
              onEditingChange={setMemoryEditing}
              onChanged={reloadMemories}
              onError={setError}
              onRegisterEscape={onRegisterEscape}
            />
          )}

          {visibleTab === "instructions" && (
            <InstructionsTab instructions={instructions} text={text} />
          )}

          {visibleTab === "problems" && (
            <div role="tabpanel" aria-label={t("proj.skills_problems")}>
              <p className="ctx-layer-hint">{t("proj.skills_problems")}</p>
              <div className="set-list">
                {skills.diagnostics.map((d, at) => (
                  <div
                    key={`${d.path}-${at}`}
                    className="diag"
                    data-skipped={d.skipped || undefined}
                  >
                    <span className="diag-message">
                      <span className="diag-kind">
                        {d.skipped ? t("proj.skills_skipped") : t("proj.skills_warning")}
                      </span>{" "}
                      {d.message}
                    </span>
                    <span className="diag-path">{d.path}</span>
                  </div>
                ))}
              </div>
            </div>
          )}
        </>
      )}

      <InspectorDrawer
        open={inspectedSkill !== null}
        title={inspectedSkill?.name ?? ""}
        subtitle={
          inspectedSkill
            ? `${t(SCOPE_LABEL[inspectedSkill.scope])} · ${t(skillInvocationKey(inspectedSkill))}`
            : undefined
        }
        onClose={() => setInspectedSkill(null)}
      >
        {inspectedSkill && (
          <SkillDocBody
            target={{ kind: "context", name: inspectedSkill.name, scope: inspectedSkill.scope }}
            project={project}
            fallbackDescription={inspectedSkill.description}
            fallbackPath={inspectedSkill.path}
          />
        )}
      </InspectorDrawer>
    </div>
  );
}

function SkillCard({
  skill,
  onInspect,
}: {
  skill: SkillInfo;
  onInspect: () => void;
}) {
  const { copied, copy } = useCopy();
  const displayPath = compactPluginPath(skill.path);
  return (
    <article
      className="ctx-skill-card ctx-skill-card-clickable"
      aria-label={skill.name}
      role="button"
      tabIndex={0}
      onClick={onInspect}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onInspect();
        }
      }}
    >
      <div className="ctx-skill-head">
        <span className="ctx-skill-title">{skill.name}</span>
        <Badge tone="neutral">{t(SCOPE_LABEL[skill.scope])}</Badge>
      </div>
      <p className="ctx-skill-desc">{skill.description}</p>
      <div className="ctx-skill-foot">
        <button
          type="button"
          className="ctx-path-btn"
          title={skill.path}
          aria-label={`${t("proj.skills_copy_path")}: ${skill.path}`}
          onClick={(e) => {
            e.stopPropagation();
            copy(skill.path);
          }}
        >
          <span className="ctx-path-text">{copied ? t("feed.copied") : displayPath}</span>
          <span className={`ctx-path-icon${copied ? " copied" : ""}`} aria-hidden="true">
            {copied ? <Check size={12} weight="bold" /> : <Copy size={12} />}
          </span>
        </button>
        <span className="ctx-invoke-tag" data-slash={!skill.modelInvocable || undefined}>
          {t(skillInvocationKey(skill))}
        </span>
      </div>
    </article>
  );
}

function InstructionsTab({
  instructions,
  text,
}: {
  instructions: string | null;
  text: string;
}) {
  const { copied, copy } = useCopy();
  if (instructions === null) {
    return (
      <div role="tabpanel" aria-label={t("proj.instructions")}>
        <div className="set-empty">{t("proj.instructions_none")}</div>
      </div>
    );
  }
  return (
    <div role="tabpanel" aria-label={t("proj.instructions")}>
      <div className="ctx-instructions-panel">
        <div className="ctx-instructions-bar">
          <span className="ctx-instructions-meta">
            {t("proj.instructions_found", { path: instructions })}
          </span>
          <button type="button" className="btn btn-small" onClick={() => copy(text)}>
            {copied ? <Check size={12} weight="bold" aria-hidden="true" /> : <Copy size={12} aria-hidden="true" />}
            {copied ? t("feed.copied") : t("feed.copy")}
          </button>
        </div>
        <pre className="ctx-instructions-pre" aria-label={t("proj.instructions")}>
          {text}
        </pre>
      </div>
    </div>
  );
}
