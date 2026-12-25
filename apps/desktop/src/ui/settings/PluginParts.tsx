import {
  BookOpen,
  Cloud,
  Code,
  Copy,
  Database,
  DotsThree,
  FileText,
  Flask,
  FolderSimple,
  GitBranch,
  GithubLogo,
  Globe,
  Lightning,
  Palette,
  Plugs,
  Robot,
  ShieldCheck,
  Sparkle,
  Terminal,
  TerminalWindow,
} from "@phosphor-icons/react";
import { DropdownMenu } from "radix-ui";
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { PluginContents } from "../../core/bindings/PluginContents";
import { t, type Key } from "../../i18n";
import { useCopy } from "../useCopy";
import {
  categoryIconKind,
  pluginMonogram,
  type InstallSourceKind,
  type PluginCategoryIcon,
} from "./pluginPresentation";
import { Badge } from "./Primitives";

export function PluginChip({
  children,
  tone,
}: {
  children: ReactNode;
  tone?: "warn" | "err" | "error" | "accent" | "neutral";
}) {
  const mapped = tone === "error" ? "err" : (tone ?? "neutral");
  return <Badge tone={mapped}>{children}</Badge>;
}

export function PluginMenu({
  label,
  disabled,
  items,
}: {
  label: string;
  disabled?: boolean;
  items: { label: string; onSelect?: () => void; disabled?: boolean; hint?: string }[];
}) {
  return (
    <DropdownMenu.Root>
      <DropdownMenu.Trigger asChild>
        <button
          type="button"
          className="btn btn-row plugin-menu-trigger"
          aria-label={label}
          title={label}
          disabled={disabled}
        >
          <DotsThree size={20} weight="bold" aria-hidden="true" />
        </button>
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content className="pop plugin-menu" align="end" sideOffset={5}>
          {items.map((item) => (
            <DropdownMenu.Item
              key={item.label}
              className="pop-item"
              disabled={item.disabled}
              onSelect={item.onSelect}
            >
              <span>
                {item.label}
                {item.hint && <small>{item.hint}</small>}
              </span>
            </DropdownMenu.Item>
          ))}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function PluginDescription({ text }: { text: string | null }) {
  const [expanded, setExpanded] = useState(false);
  const [long, setLong] = useState(false);
  const ref = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el || expanded) return;
    const measure = () => setLong(el.scrollHeight > el.clientHeight + 1);
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    measure();
    return () => observer.disconnect();
  }, [text, expanded]);
  if (!text) return null;
  return (
    <div className="plugin-description">
      <p ref={ref} data-expanded={expanded}>
        {text}
      </p>
      {(long || expanded) && (
        <button
          type="button"
          className="set-link"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {t(expanded ? "plug.less" : "plug.more")}
        </button>
      )}
    </div>
  );
}

const COUNTS: { field: keyof PluginContents; label: Key }[] = [
  { field: "skills", label: "plug.skills" },
  { field: "agents", label: "plug.agents" },
  { field: "commands", label: "plug.commands" },
  { field: "mcpServers", label: "plug.mcp" },
  { field: "lspServers", label: "plug.lsp" },
  { field: "hooks", label: "plug.hooks" },
];

export function PluginCounts({ contents }: { contents: PluginContents }) {
  const counts = COUNTS.filter(({ field }) => contents[field].length > 0);
  return (
    <span className="plugin-counts">
      {counts.map(({ field, label }) => `${t(label)}: ${contents[field].length}`).join(" · ")}
    </span>
  );
}

const CATEGORY_ICON: Record<Exclude<PluginCategoryIcon, "monogram">, typeof Code> = {
  code: Code,
  testing: Flask,
  security: ShieldCheck,
  design: Palette,
  productivity: Sparkle,
  data: Database,
  ai: Robot,
  cloud: Cloud,
  git: GitBranch,
  docs: FileText,
  terminal: TerminalWindow,
};

export function PluginAvatar({
  name,
  category,
}: {
  name: string;
  category?: string | null;
}) {
  const kind = categoryIconKind(category ?? null);
  if (kind === "monogram") {
    return (
      <span className="plugin-avatar" aria-hidden="true">
        <span className="plugin-avatar-monogram">{pluginMonogram(name)}</span>
      </span>
    );
  }
  const Icon = CATEGORY_ICON[kind];
  return (
    <span className="plugin-avatar" aria-hidden="true">
      <Icon size={17} />
    </span>
  );
}

const SOURCE_META: Record<InstallSourceKind, { label: Key; icon: typeof GithubLogo }> = {
  github: { label: "plug.src_github", icon: GithubLogo },
  skills: { label: "plug.src_skills", icon: Sparkle },
  cli: { label: "plug.src_cli", icon: Terminal },
  local: { label: "plug.src_local", icon: FolderSimple },
  url: { label: "plug.src_url", icon: Globe },
};

export function InstallSourceChip({ kind }: { kind: InstallSourceKind }) {
  const meta = SOURCE_META[kind];
  const Icon = meta.icon;
  return (
    <span className="plugin-omni-chip" data-kind={kind}>
      <Icon size={12} aria-hidden="true" />
      <span>{t(meta.label)}</span>
    </span>
  );
}

const MANIFEST_TILES: {
  field: keyof PluginContents;
  label: Key;
  icon: typeof BookOpen;
}[] = [
  { field: "skills", label: "plug.skills", icon: BookOpen },
  { field: "mcpServers", label: "plug.mcp", icon: Plugs },
  { field: "commands", label: "plug.commands", icon: Terminal },
  { field: "hooks", label: "plug.hooks", icon: Lightning },
  { field: "agents", label: "plug.agents", icon: Robot },
  { field: "lspServers", label: "plug.lsp", icon: Code },
];

/** Structured manifest counter tiles shown in the dry-run install card and inspector. */
export function PluginManifestStats({ contents }: { contents: PluginContents }) {
  const items = MANIFEST_TILES.filter(
    (tile, index) => index < 4 || contents[tile.field].length > 0,
  );
  return (
    <div className="plugin-manifest-grid" aria-label={t("plug.contents")}>
      {items.map(({ field, label, icon: Icon }) => {
        const count = contents[field].length;
        return (
          <div className="plugin-manifest-tile" data-empty={count === 0 || undefined} key={field}>
            <span className="plugin-manifest-icon" aria-hidden="true">
              <Icon size={15} />
            </span>
            <div className="plugin-manifest-text">
              <span className="plugin-manifest-count">{count}</span>
              <span className="plugin-manifest-label">{t(label)}</span>
            </div>
          </div>
        );
      })}
    </div>
  );
}

export function PluginScopePicker<S extends "user" | "project">({
  value,
  onChange,
  hasProject,
  disabled,
}: {
  value: S;
  onChange: (scope: S) => void;
  hasProject: boolean;
  disabled?: boolean;
}) {
  return (
    <div className="plugin-scope-row">
      <span className="plugin-scope-label">{t("plug.scope_label")}</span>
      <div className="segments plugin-scope-seg" role="radiogroup" aria-label={t("plug.scope_label")}>
        <button
          type="button"
          role="radio"
          aria-checked={value === "user"}
          aria-pressed={value === "user"}
          className="segment"
          disabled={disabled}
          onClick={() => onChange("user" as S)}
        >
          {t("plug.scope_user")}
        </button>
        <button
          type="button"
          role="radio"
          aria-checked={value === "project"}
          aria-pressed={value === "project"}
          className="segment"
          disabled={disabled || !hasProject}
          title={!hasProject ? t("plug.scope_project_none") : undefined}
          onClick={() => onChange("project" as S)}
        >
          {t("plug.scope_project_current")}
        </button>
      </div>
    </div>
  );
}

export function PluginContentsView({ contents }: { contents: PluginContents }) {
  return (
    <div className="plugin-contents">
      {contents.skills.length > 0 && (
        <section>
          <h4>{t("plug.skills")}</h4>
          <div className="plugin-skill-list">
            {contents.skills.map((s) => (
              <code key={s}>{s}</code>
            ))}
          </div>
        </section>
      )}
      {contents.agents.length > 0 && (
        <section>
          <h4>{t("plug.agents")}</h4>
          {contents.agents.map((a) => (
            <p key={a.name}>
              <code>{a.name}</code> {a.description}
            </p>
          ))}
        </section>
      )}
      {contents.commands.length > 0 && (
        <section>
          <h4>{t("plug.commands")}</h4>
          {contents.commands.map((c) => (
            <p key={c.name}>
              <code>/{c.name}</code> {c.description}
            </p>
          ))}
        </section>
      )}
      {contents.hooks.length > 0 && (
        <section>
          <h4>{t("plug.hooks")}</h4>
          {contents.hooks.map((h, i) => (
            <div className="plugin-launch" key={i}>
              <span>
                {h.event} <small>{h.runner}</small>
              </span>
              <pre>{h.command}</pre>
            </div>
          ))}
        </section>
      )}
      {contents.mcpServers.length > 0 && (
        <section>
          <h4>{t("plug.mcp")}</h4>
          {contents.mcpServers.map((s) => (
            <div className="plugin-launch" key={s.name}>
              <span>{s.name}</span>
              <pre>{s.command}</pre>
            </div>
          ))}
        </section>
      )}
      {contents.lspServers.length > 0 && (
        <section>
          <h4>{t("plug.lsp")}</h4>
          {contents.lspServers.map((s) => (
            <div className="plugin-launch" key={s.name}>
              <span>{s.name}</span>
              <pre>{s.command}</pre>
            </div>
          ))}
        </section>
      )}
      {COUNTS.every(({ field }) => contents[field].length === 0) && (
        <p className="plugin-muted">{t("plug.no_components")}</p>
      )}
    </div>
  );
}

export function PluginOriginal({ text }: { text: string }) {
  const { copied, copy } = useCopy();
  return (
    <details className="plugin-original">
      <summary>{t("plug.details")}</summary>
      <pre>{text}</pre>
      <button type="button" className="btn btn-small" onClick={() => copy(text)}>
        <Copy size={13} aria-hidden="true" />
        {t(copied ? "plug.copied" : "plug.copy")}
      </button>
    </details>
  );
}

export function PluginConfirm({
  text,
  label,
  busy,
  onConfirm,
  onCancel,
}: {
  text: string;
  label?: string;
  busy?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="plugin-warning plugin-confirm" role="alert">
      <p>{text}</p>
      <div className="plugin-actions">
        <button
          type="button"
          className="btn btn-small btn-danger-fill"
          disabled={busy}
          onClick={onConfirm}
        >
          {label ?? t("plug.remove")}
        </button>
        <button type="button" className="btn btn-small" disabled={busy} onClick={onCancel}>
          {t("plug.cancel")}
        </button>
      </div>
    </div>
  );
}
