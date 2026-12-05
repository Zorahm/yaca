/**
 * Mode and project rules (§5.7, §8, §10).
 */

import { Plus, X } from "@phosphor-icons/react";
import { useState } from "react";

import { refusal, type Mode, type Profile, type ScopeKey, type Settings } from "../../core/client";
import { t, type Key } from "../../i18n";
import { Badge, SettingsHeader, SettingsSection } from "./Primitives";
import { Row, Segments, Select } from "./Row";

const KINDS = ["tool", "directory", "commandPrefix", "domain", "mcpServer"] as const;
type Kind = (typeof KINDS)[number];

const KIND_NAMES: Record<Kind, Key> = {
  tool: "rules.kind_tool",
  directory: "rules.kind_directory",
  commandPrefix: "rules.kind_command",
  domain: "rules.kind_domain",
  mcpServer: "rules.kind_mcp",
};

const KIND_HINTS: Record<Kind, Key> = {
  tool: "rules.hint_tool",
  directory: "rules.hint_directory",
  commandPrefix: "rules.hint_command",
  domain: "rules.hint_domain",
  mcpServer: "rules.hint_mcp",
};

const KIND_PLACEHOLDERS: Record<Kind, Key> = {
  tool: "rules.placeholder_tool",
  directory: "rules.placeholder_directory",
  commandPrefix: "rules.placeholder_command",
  domain: "rules.placeholder_domain",
  mcpServer: "rules.placeholder_mcp",
};

function valueOf(scope: ScopeKey): string {
  switch (scope.type) {
    case "tool":
      return scope.name;
    case "directory":
      return scope.path;
    case "commandPrefix":
      return scope.prefix;
    case "domain":
      return scope.host;
    case "mcpServer":
      return scope.server;
  }
}

function scopeOf(kind: Kind, value: string): ScopeKey {
  switch (kind) {
    case "tool":
      return { type: "tool", name: value };
    case "directory":
      return { type: "directory", path: value };
    case "commandPrefix":
      return { type: "commandPrefix", prefix: value };
    case "domain":
      return { type: "domain", host: value };
    case "mcpServer":
      return { type: "mcpServer", server: value };
  }
}

function same(a: ScopeKey, b: ScopeKey): boolean {
  return a.type === b.type && valueOf(a) === valueOf(b);
}

export function RulesSection({
  settings,
  onPatch,
}: {
  settings: Settings;
  onPatch: (change: (settings: Settings) => Settings) => void;
}) {
  const { rules, denies } = settings.permissions;
  const [action, setAction] = useState<"allow" | "deny">("allow");
  const [kind, setKind] = useState<Kind>("commandPrefix");
  const [value, setValue] = useState("");
  const [reason, setReason] = useState("");

  const addRule = () => {
    const trimmed = value.trim();
    if (trimmed === "") return;
    const scope = scopeOf(kind, trimmed);
    if (action === "allow") {
      onPatch((now) => ({
        ...now,
        permissions: {
          ...now.permissions,
          rules: [...now.permissions.rules.filter((other) => !same(other, scope)), scope],
          denies: now.permissions.denies.filter((other) => !same(other.scope, scope)),
        },
      }));
    } else {
      onPatch((now) => ({
        ...now,
        permissions: {
          ...now.permissions,
          rules: now.permissions.rules.filter((other) => !same(other, scope)),
          denies: [
            ...now.permissions.denies.filter((other) => !same(other.scope, scope)),
            refusal(scope, reason),
          ],
        },
      }));
    }
    setValue("");
    setReason("");
  };

  return (
    <>
      <SettingsHeader title={t("settings.permissions")} lede={t("rules.lede")} />

      <SettingsSection title={t("rules.title")}>
        <div className="set-rows">
          <Row name={t("rules.profile")} hint={t("rules.profile_hint")}>
            <Segments<Profile>
              label={t("rules.profile")}
              value={settings.profile ?? "code"}
              options={[
                { value: "code", label: t("profile.code") },
                { value: "chat", label: t("profile.chat") },
              ]}
              onChange={(profile) => onPatch((now) => ({ ...now, profile }))}
            />
            {settings.profile !== null && (
              <button
                type="button"
                className="btn btn-small"
                onClick={() => onPatch((now) => ({ ...now, profile: null }))}
              >
                {t("rules.reset")}
              </button>
            )}
          </Row>

          <Row name={t("rules.mode")} hint={t("rules.mode_hint")}>
            <Select<Mode>
              label={t("rules.mode")}
              value={settings.mode ?? "manual"}
              options={[
                { value: "auto", label: t("mode.auto") },
                { value: "manual", label: t("mode.manual") },
                { value: "edits", label: t("mode.edits") },
                { value: "plan", label: t("mode.plan") },
              ]}
              onChange={(mode) => onPatch((now) => ({ ...now, mode }))}
            />
            {settings.mode !== null && (
              <button
                type="button"
                className="btn btn-small"
                onClick={() => onPatch((now) => ({ ...now, mode: null }))}
              >
                {t("rules.reset")}
              </button>
            )}
          </Row>
        </div>
      </SettingsSection>

      <SettingsSection title={`${t("rules.allowed")} · ${t("rules.denied")}`} hint={t("rules.denied_hint")}>
        <div className="set-rows">
          <form
            className="set-rule-form"
            onSubmit={(e) => {
              e.preventDefault();
              addRule();
            }}
          >
            <Select<Kind>
              align="start"
              label={t("rules.kind")}
              value={kind}
              options={KINDS.map((k) => ({ value: k, label: t(KIND_NAMES[k]) }))}
              onChange={setKind}
            />
            <Segments<"allow" | "deny">
              label={t("rules.kind")}
              value={action}
              options={[
                { value: "allow", label: t("rules.allow") },
                { value: "deny", label: t("rules.deny") },
              ]}
              onChange={setAction}
            />
            <input
              className="prov-input prov-input-mono"
              value={value}
              spellCheck={false}
              aria-label={t("rules.value")}
              placeholder={t(KIND_PLACEHOLDERS[kind])}
              onChange={(e) => setValue(e.target.value)}
            />
            {action === "deny" && (
              <input
                className="prov-input"
                value={reason}
                aria-label={t("rules.reason")}
                placeholder={t("rules.reason_placeholder")}
                onChange={(e) => setReason(e.target.value)}
              />
            )}
            <button
              type="submit"
              className="btn btn-small btn-accent"
              disabled={value.trim() === ""}
            >
              <Plus size={13} aria-hidden="true" />
              {action === "allow" ? t("rules.allow") : t("rules.deny")}
            </button>
          </form>

          {rules.length === 0 && denies.length === 0 ? (
            <div className="set-row">
              <span className="set-row-hint">{t("rules.allowed_empty")}</span>
            </div>
          ) : (
            <>
              {rules.map((scope) => {
                const k = scope.type as Kind;
                const val = valueOf(scope);
                return (
                  <div className="set-row" key={`allow:${k}:${val}`}>
                    <div className="set-row-text">
                      <div className="set-rule-row-main">
                        <Badge tone="accent">{t("rules.allow")}</Badge>
                        <Badge tone="neutral">{t(KIND_NAMES[k])}</Badge>
                        <span className="rule-value">{val}</span>
                      </div>
                      <span className="set-row-hint">{t(KIND_HINTS[k])}</span>
                    </div>
                    <div className="set-row-control">
                      <button
                        type="button"
                        className="btn btn-row"
                        aria-label={t("rules.remove_item", { value: val })}
                        title={t("rules.remove")}
                        onClick={() =>
                          onPatch((now) => ({
                            ...now,
                            permissions: {
                              ...now.permissions,
                              rules: now.permissions.rules.filter((other) => !same(other, scope)),
                            },
                          }))
                        }
                      >
                        <X size={12} aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                );
              })}

              {denies.map((deny) => {
                const k = deny.scope.type as Kind;
                const val = valueOf(deny.scope);
                return (
                  <div className="set-row" key={`deny:${k}:${val}`}>
                    <div className="set-row-text">
                      <div className="set-rule-row-main">
                        <Badge tone="err">{t("rules.deny")}</Badge>
                        <Badge tone="neutral">{t(KIND_NAMES[k])}</Badge>
                        <span className="rule-value">{val}</span>
                      </div>
                      <span className="set-row-hint">
                        {deny.reason ? deny.reason : t("rules.no_reason")}
                      </span>
                    </div>
                    <div className="set-row-control">
                      <button
                        type="button"
                        className="btn btn-row"
                        aria-label={t("rules.remove_item", { value: val })}
                        title={t("rules.remove")}
                        onClick={() =>
                          onPatch((now) => ({
                            ...now,
                            permissions: {
                              ...now.permissions,
                              denies: now.permissions.denies.filter(
                                (other) => !same(other.scope, deny.scope),
                              ),
                            },
                          }))
                        }
                      >
                        <X size={12} aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                );
              })}
            </>
          )}
        </div>
      </SettingsSection>
    </>
  );
}
