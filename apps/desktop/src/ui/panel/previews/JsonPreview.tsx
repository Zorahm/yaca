/**
 * Interactive collapsible JSON / JSONL tree previewer.
 *
 * Uses the existing `--syntax-*` tokens so colors match Code view in both light
 * and dark themes. Falls back cleanly with an error prompt to switch to Code.
 */

import { CaretDown, CaretRight, Check, Copy } from "@phosphor-icons/react";
import { useMemo, useState } from "react";

import { t, tp } from "../../../i18n";
import { useCopy } from "../../useCopy";

type ParsedJson =
  | { ok: true; value: unknown; records?: number }
  | { ok: false; error: string };

export function parseJsonDocument(text: string, linesMode: boolean): ParsedJson {
  try {
    if (!linesMode) {
      return { ok: true, value: JSON.parse(text) as unknown };
    }
    const items: unknown[] = [];
    for (const raw of text.split(/\r?\n/)) {
      const line = raw.trim();
      if (!line) continue;
      items.push(JSON.parse(line) as unknown);
    }
    return { ok: true, value: items, records: items.length };
  } catch (error) {
    return {
      ok: false,
      error: error instanceof Error ? error.message : String(error),
    };
  }
}

export function JsonPreview({
  text,
  linesMode = false,
  truncated = false,
  onSwitchToCode,
}: {
  text: string;
  /** Parses newline-delimited JSON (`.jsonl`, `.ndjson`). */
  linesMode?: boolean;
  truncated?: boolean;
  onSwitchToCode?: () => void;
}) {
  const [depthOverride, setDepthOverride] = useState<{ gen: number; expand: boolean } | null>(null);
  const parsed = useMemo(() => parseJsonDocument(text, linesMode), [text, linesMode]);

  if (!parsed.ok) {
    return (
      <div className="panel-empty preview-empty-stack">
        <span role="alert" className="sent-error">
          {parsed.error}
        </span>
        {onSwitchToCode && (
          <button type="button" className="btn btn-small" onClick={onSwitchToCode}>
            {t("file.view_code")}
          </button>
        )}
      </div>
    );
  }

  return (
    <div className="preview-json-wrap">
      {truncated && <div className="preview-notice">{t("file.truncated")}</div>}
      <div className="preview-subbar">
        <div className="preview-subbar-actions">
          <button
            type="button"
            className="btn btn-row"
            onClick={() => setDepthOverride((now) => ({ gen: (now?.gen ?? 0) + 1, expand: true }))}
          >
            {t("file.expand_all")}
          </button>
          <button
            type="button"
            className="btn btn-row"
            onClick={() => setDepthOverride((now) => ({ gen: (now?.gen ?? 0) + 1, expand: false }))}
          >
            {t("file.collapse_all")}
          </button>
        </div>
        {parsed.records !== undefined && (
          <span className="preview-meta-pill">
            {tp("file.json_items", parsed.records)}
          </span>
        )}
      </div>
      <div className="preview-json-scroll">
        <JsonTree value={parsed.value} depthOverride={depthOverride} />
      </div>
    </div>
  );
}

export function JsonTree({
  value,
  depthOverride = null,
}: {
  value: unknown;
  depthOverride?: { gen: number; expand: boolean } | null;
}) {
  return (
    <div className="json-tree" key={depthOverride ? `${depthOverride.gen}:${depthOverride.expand}` : "default"}>
      <JsonNode
        value={value}
        depth={0}
        defaultOpen={depthOverride ? depthOverride.expand : true}
        forceExpand={depthOverride}
      />
    </div>
  );
}

function JsonNode({
  name,
  value,
  depth,
  defaultOpen,
  forceExpand,
}: {
  name?: string;
  value: unknown;
  depth: number;
  defaultOpen: boolean;
  forceExpand: { gen: number; expand: boolean } | null;
}) {
  const [open, setOpen] = useState(() =>
    forceExpand ? forceExpand.expand : depth < 2 ? defaultOpen : false,
  );
  const { copied, copy } = useCopy();

  const isArr = Array.isArray(value);
  const isObj = !isArr && value !== null && typeof value === "object";

  if (!isArr && !isObj) {
    return (
      <div className="json-leaf">
        {name !== undefined && (
          <>
            <span className="json-key">{JSON.stringify(name)}</span>
            <span className="json-punct">: </span>
          </>
        )}
        <JsonPrimitive value={value} />
      </div>
    );
  }

  const entries: [string, unknown][] = isArr
    ? (value as unknown[]).map((item, idx) => [String(idx), item])
    : Object.entries(value as Record<string, unknown>);
  const [openBracket, closeBracket] = isArr ? ["[", "]"] : ["{", "}"];

  if (entries.length === 0) {
    return (
      <div className="json-leaf">
        {name !== undefined && (
          <>
            <span className="json-key">{JSON.stringify(name)}</span>
            <span className="json-punct">: </span>
          </>
        )}
        <span className="json-punct">
          {openBracket}
          {closeBracket}
        </span>
      </div>
    );
  }

  return (
    <div className="json-branch">
      <div className="json-row">
        <button
          type="button"
          className="json-toggle"
          aria-expanded={open}
          onClick={() => setOpen((now) => !now)}
        >
          {open ? <CaretDown size={11} /> : <CaretRight size={11} />}
          {name !== undefined && (
            <>
              <span className="json-key">{JSON.stringify(name)}</span>
              <span className="json-punct">: </span>
            </>
          )}
          <span className="json-punct">{openBracket}</span>
          {!open && (
            <>
              <span className="json-summary">
                {entries.length === 1 ? "1" : `${entries.length}`}
              </span>
              <span className="json-punct">{closeBracket}</span>
            </>
          )}
        </button>
        <button
          type="button"
          className="json-copy"
          aria-label={t("feed.copy")}
          title={t("feed.copy")}
          onClick={() => copy(JSON.stringify(value, null, 2))}
        >
          {copied ? <Check size={11} weight="bold" /> : <Copy size={11} />}
        </button>
      </div>
      {open && (
        <>
          <div className="json-children">
            {entries.map(([key, child]) => (
              <JsonNode
                key={key}
                name={isArr ? undefined : key}
                value={child}
                depth={depth + 1}
                defaultOpen={depth + 1 < 2}
                forceExpand={forceExpand}
              />
            ))}
          </div>
          <div className="json-close">
            <span className="json-punct">{closeBracket}</span>
          </div>
        </>
      )}
    </div>
  );
}

function JsonPrimitive({ value }: { value: unknown }) {
  if (typeof value === "string") {
    return <span className="sy-string">{JSON.stringify(value)}</span>;
  }
  if (typeof value === "number") {
    return <span className="sy-number">{String(value)}</span>;
  }
  if (typeof value === "boolean") {
    return <span className="sy-keyword">{String(value)}</span>;
  }
  return <span className="sy-comment">null</span>;
}
