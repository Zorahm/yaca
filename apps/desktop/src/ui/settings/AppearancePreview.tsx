import { Rows, TextAlignLeft } from "@phosphor-icons/react";
import type { Preferences } from "../../core/client";
import { t } from "../../i18n";
import { OptionCards } from "./Primitives";

const SAMPLE_LINES = [
  { kind: "ctx", text: "export function greet(name: string) {" },
  { kind: "del", text: '-  return "Hello";' },
  { kind: "add", text: '+  return `Hello, ${name}!`;' },
  { kind: "ctx", text: "}" },
] as const;

type DiffDensity = "compact" | "full";

export function AppearancePreview({
  prefs,
  onSelectCompact,
}: {
  prefs: Preferences;
  onSelectCompact: (compact: boolean) => void;
}) {
  return (
    <OptionCards<DiffDensity>
      label={t("look.diff_layout")}
      value={prefs.compact ? "compact" : "full"}
      columns={2}
      onChange={(next) => onSelectCompact(next === "compact")}
      options={[
        {
          value: "compact",
          title: t("look.compact"),
          hint: t("look.compact_hint"),
          icon: <Rows size={16} />,
          preview: <DiffPreview compact lineNumbers={prefs.lineNumbers} />,
        },
        {
          value: "full",
          title: t("look.full"),
          hint: t("look.full_hint"),
          icon: <TextAlignLeft size={16} />,
          preview: <DiffPreview compact={false} lineNumbers={prefs.lineNumbers} />,
        },
      ]}
    />
  );
}

function DiffPreview({
  compact,
  lineNumbers,
}: {
  compact: boolean;
  lineNumbers: boolean;
}) {
  return (
    <div className="set-diff-preview" aria-hidden="true">
      <div className="set-preview-bar">
        <span>{t("settings.preview_chat")}</span>
        <span>example.ts</span>
      </div>
      <div
        className={
          compact
            ? "set-preview-diff set-preview-diff-compact"
            : "set-preview-diff set-preview-diff-full"
        }
      >
        {SAMPLE_LINES.map((line, index) => (
          <div
            key={line.text}
            data-change={line.kind === "add" ? "add" : line.kind === "del" ? "del" : undefined}
          >
            {lineNumbers && <span className="set-preview-number">{index + 1}</span>}
            <code>{line.text}</code>
          </div>
        ))}
      </div>
    </div>
  );
}
