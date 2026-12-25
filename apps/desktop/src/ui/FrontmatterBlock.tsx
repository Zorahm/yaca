/**
 * Renders a Markdown document's YAML frontmatter as a compact metadata card.
 *
 * Short flat frontmatter renders open; larger or nested blocks collapse to a
 * quiet header with a preview of top-level `name`/`title` and `description`.
 * Unparseable YAML falls back to a syntax-highlighted code block.
 */

import { CaretDown, CaretRight } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";

import { t } from "../i18n";
import { CodeBlock } from "./CodeBlock";
import type { FrontmatterObject, YamlValue } from "./frontmatter";

const COLLAPSE_LINE_THRESHOLD = 7;
const HEX_COLOR = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;

function isObject(value: YamlValue): value is FrontmatterObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isSimpleScalar(value: YamlValue): boolean {
  return value === null || typeof value !== "object";
}

function hasNestedStructure(data: FrontmatterObject): boolean {
  return Object.values(data).some((value) => Array.isArray(value) || isObject(value));
}

function stringField(data: FrontmatterObject, keys: string[]): string | null {
  for (const key of keys) {
    const val = data[key];
    if (typeof val === "string" && val.trim() !== "") return val.trim();
  }
  return null;
}

export function FrontmatterBlock({
  raw,
  data,
}: {
  raw: string;
  data: FrontmatterObject | null;
}) {
  const nonEmptyLines = raw.split("\n").filter((line) => line.trim() !== "").length;
  const collapsible = data !== null && (nonEmptyLines > COLLAPSE_LINE_THRESHOLD || hasNestedStructure(data));
  const [open, setOpen] = useState(!collapsible);

  if (data === null) {
    return (
      <div className="md-frontmatter md-frontmatter-fallback">
        <CodeBlock text={raw} info="yaml" />
      </div>
    );
  }

  const entries = Object.entries(data);
  const title = stringField(data, ["name", "title"]);
  const description = stringField(data, ["description", "summary"]);

  return (
    <section
      className={open ? "md-frontmatter md-frontmatter-open" : "md-frontmatter"}
      aria-label={t("md.frontmatter")}
    >
      {collapsible ? (
        <button
          type="button"
          className="md-fm-head"
          aria-expanded={open}
          onClick={() => setOpen((now) => !now)}
        >
          <span className="md-fm-caret" aria-hidden="true">
            {open ? <CaretDown size={12} /> : <CaretRight size={12} />}
          </span>
          <span className="md-fm-badge">{t("md.frontmatter")}</span>
          {title && <span className="md-fm-title">{title}</span>}
          {!open && description && <span className="md-fm-preview">{description}</span>}
          <span className="md-fm-count" aria-hidden="true">{entries.length}</span>
        </button>
      ) : null}

      {open && (
        <div className="md-fm-body">
          <FrontmatterEntries entries={entries} depth={0} />
        </div>
      )}
    </section>
  );
}

function FrontmatterEntries({
  entries,
  depth,
}: {
  entries: [string, YamlValue][];
  depth: number;
}) {
  return (
    <dl className={depth === 0 ? "md-fm-list" : "md-fm-list md-fm-nested"}>
      {entries.map(([key, value]) => {
        if (isObject(value)) {
          const nested = Object.entries(value);
          return (
            <div key={key} className="md-fm-group">
              <dt className="md-fm-key md-fm-group-key">{key}</dt>
              <dd className="md-fm-group-val">
                {nested.length === 0 ? (
                  <span className="md-fm-null">{"{}"}</span>
                ) : (
                  <FrontmatterEntries entries={nested} depth={depth + 1} />
                )}
              </dd>
            </div>
          );
        }
        return (
          <div key={key} className="md-fm-row">
            <dt className="md-fm-key">{key}</dt>
            <dd className="md-fm-val">{renderValue(value, depth)}</dd>
          </div>
        );
      })}
    </dl>
  );
}

function renderValue(value: YamlValue, depth: number): ReactNode {
  if (value === null) {
    return <span className="md-fm-null">null</span>;
  }
  if (typeof value === "boolean") {
    return <span className="md-fm-bool">{String(value)}</span>;
  }
  if (typeof value === "number") {
    return <span className="md-fm-num">{String(value)}</span>;
  }
  if (typeof value === "string") {
    if (HEX_COLOR.test(value)) {
      return (
        <span className="md-fm-color">
          <span className="md-fm-swatch" style={{ backgroundColor: value }} aria-hidden="true" />
          <code>{value}</code>
        </span>
      );
    }
    return <span className="md-fm-str">{value}</span>;
  }
  if (Array.isArray(value)) {
    if (value.length === 0) {
      return <span className="md-fm-null">[]</span>;
    }
    if (value.every(isSimpleScalar) && value.every((item) => String(item ?? "").length <= 36)) {
      return (
        <span className="md-fm-tags">
          {value.map((item, idx) => (
            <span key={idx} className="md-fm-tag">{renderValue(item, depth + 1)}</span>
          ))}
        </span>
      );
    }
    return (
      <ul className="md-fm-array">
        {value.map((item, idx) => (
          <li key={idx} className="md-fm-array-item">
            {isObject(item) ? (
              <FrontmatterEntries entries={Object.entries(item)} depth={depth + 1} />
            ) : (
              renderValue(item, depth + 1)
            )}
          </li>
        ))}
      </ul>
    );
  }
  return <FrontmatterEntries entries={Object.entries(value)} depth={depth + 1} />;
}
