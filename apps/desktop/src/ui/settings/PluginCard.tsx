import {
  BookOpen,
  Code,
  Lightning,
  Plugs,
  Robot,
  Terminal,
  Warning,
} from "@phosphor-icons/react";
import { useState } from "react";
import type { PluginSummary } from "../../core/client";
import { t, type Key } from "../../i18n";
import { Switch } from "./Row";
import {
  PluginAvatar,
  PluginChip,
  PluginConfirm,
  PluginMenu,
} from "./PluginParts";
import { showPluginSourceBadge } from "./pluginPresentation";

export const PLUGIN_ORIGIN_LABEL: Record<PluginSummary["origin"], Key> = {
  yaca: "plug.origin_yaca",
  marketplace: "plug.origin_yaca",
  claudeCode: "plug.origin_claude",
};

export function PluginCard({
  plugin: p,
  busy,
  nextVersion,
  onToggle,
  onUpdate,
  onRemove,
  onInspectSkill,
  onInspectDetails,
}: {
  plugin: PluginSummary;
  busy: boolean;
  nextVersion: string | null;
  onToggle: (on: boolean) => void;
  onUpdate: () => void;
  onRemove: () => void;
  onInspectSkill: (skillName: string) => void;
  onInspectDetails: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const duplicate = p.duplicates.some((d) => !d.ignored);
  const managed = p.origin === "marketplace";
  const showSource = showPluginSourceBadge(p.name, p.source);
  const metaParts = [
    t(PLUGIN_ORIGIN_LABEL[p.origin]),
    ...(p.version ? [nextVersion ? `${p.version} -> ${nextVersion}` : p.version] : []),
    ...(showSource && p.source ? [p.source] : []),
  ];

  const hasComponents =
    p.contents.skills.length > 0 ||
    p.contents.mcpServers.length > 0 ||
    p.contents.commands.length > 0 ||
    p.contents.agents.length > 0 ||
    p.contents.hooks.length > 0 ||
    p.contents.lspServers.length > 0;

  return (
    <article className="plugin-card" aria-label={p.name}>
      <div className="plugin-card-header">
        <div className="plugin-card-main">
          <PluginAvatar name={p.name} />
          <div className="plugin-card-title-block">
            <div className="plugin-identity">
              <button
                type="button"
                className="plugin-title-btn"
                onClick={onInspectDetails}
              >
                {p.name}
              </button>
              {p.scope === "project" && (
                <PluginChip tone="accent">{t("plug.scope_project")}</PluginChip>
              )}
              {duplicate && (
                <button
                  type="button"
                  className="plugin-warn-chip"
                  onClick={onInspectDetails}
                >
                  <Warning size={11} aria-hidden="true" />
                  {t("plug.duplicate")}
                </button>
              )}
            </div>
            <div className="plugin-meta-line">{metaParts.join(" · ")}</div>
          </div>
        </div>

        <div className="plugin-controls">
          {nextVersion && (
            <button
              type="button"
              className="btn btn-small"
              title={t("plug.update_source")}
              disabled={busy}
              onClick={onUpdate}
            >
              {t("plug.update")}
            </button>
          )}
          <fieldset disabled={busy} className="plugin-switch">
            <Switch on={p.enabled} label={t("plug.enabled", { name: p.name })} onChange={onToggle} />
          </fieldset>
          <PluginMenu
            label={t("plug.actions", { name: p.name })}
            disabled={busy}
            items={[
              { label: t("plug.details"), onSelect: onInspectDetails },
              ...(managed ? [{ label: t("plug.update_source"), onSelect: onUpdate }] : []),
              {
                label: t("plug.remove"),
                onSelect: () => setConfirming(true),
                disabled: !managed,
                hint: !managed
                  ? t(p.origin === "claudeCode" ? "plug.managed_claude" : "plug.managed_folder")
                  : undefined,
              },
            ]}
          />
        </div>
      </div>

      {p.description && <p className="plugin-card-desc">{p.description}</p>}

      {hasComponents && (
        <div className="plugin-comp-row" aria-label={t("plug.contents")}>
          {p.contents.skills.map((skill) => (
            <button
              key={`skill:${skill}`}
              type="button"
              className="plugin-comp-chip"
              title={`${t("plug.skills")}: ${skill}`}
              onClick={() => onInspectSkill(skill)}
            >
              <BookOpen size={12} aria-hidden="true" />
              <span>{skill}</span>
            </button>
          ))}
          {p.contents.mcpServers.map((server) => (
            <button
              key={`mcp:${server.name}`}
              type="button"
              className="plugin-comp-chip"
              title={`MCP: ${server.name}`}
              onClick={onInspectDetails}
            >
              <Plugs size={12} aria-hidden="true" />
              <span>{server.name}</span>
            </button>
          ))}
          {p.contents.commands.map((cmd) => (
            <button
              key={`cmd:${cmd.name}`}
              type="button"
              className="plugin-comp-chip"
              title={`${t("plug.commands")}: /${cmd.name}`}
              onClick={onInspectDetails}
            >
              <Terminal size={12} aria-hidden="true" />
              <span>/{cmd.name}</span>
            </button>
          ))}
          {p.contents.agents.map((agent) => (
            <button
              key={`agent:${agent.name}`}
              type="button"
              className="plugin-comp-chip"
              title={`${t("plug.agents")}: ${agent.name}`}
              onClick={onInspectDetails}
            >
              <Robot size={12} aria-hidden="true" />
              <span>{agent.name}</span>
            </button>
          ))}
          {p.contents.lspServers.map((lsp) => (
            <button
              key={`lsp:${lsp.name}`}
              type="button"
              className="plugin-comp-chip"
              title={`LSP: ${lsp.name}`}
              onClick={onInspectDetails}
            >
              <Code size={12} aria-hidden="true" />
              <span>{lsp.name}</span>
            </button>
          ))}
          {p.contents.hooks.length > 0 && (
            <button
              type="button"
              className="plugin-comp-chip"
              title={t("plug.hooks")}
              onClick={onInspectDetails}
            >
              <Lightning size={12} aria-hidden="true" />
              <span>
                {t("plug.hooks")} · {p.contents.hooks.length}
              </span>
            </button>
          )}
        </div>
      )}

      {confirming && (
        <PluginConfirm
          text={t("plug.remove_question", { name: p.name })}
          busy={busy}
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            onRemove();
          }}
        />
      )}
    </article>
  );
}
