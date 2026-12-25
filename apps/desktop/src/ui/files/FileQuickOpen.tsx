/**
 * Quick file opener popover (`+` button in the Files tab strip or `Ctrl+P`).
 * Searches workspace files via `workspaceFiles.search` and opens the chosen one.
 */

import { MagnifyingGlass, X } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";

import { workspaceFiles } from "../../core/client";
import { t } from "../../i18n";
import { baseName } from "../format";
import { FileTypeIcon } from "./fileIcons";
import { parentDir } from "./filesState";

export function FileQuickOpen({
  project,
  session,
  onPick,
  onClose,
}: {
  project: string;
  session: string | null;
  onPick: (path: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<string[]>([]);
  const [loading, setLoading] = useState(true);
  const [selected, setSelected] = useState(0);
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    const timer = window.setTimeout(() => {
      void workspaceFiles
        .search(project, query, 60, session)
        .then((results) => {
          if (!alive) return;
          setItems(results);
          setSelected(0);
          setLoading(false);
        })
        .catch(() => {
          if (!alive) return;
          setItems([]);
          setLoading(false);
        });
    }, query ? 90 : 0);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [project, session, query]);

  useEffect(() => {
    const onPointerDown = (event: PointerEvent) => {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        onClose();
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => document.removeEventListener("pointerdown", onPointerDown, true);
  }, [onClose]);

  return (
    <div className="files-quick" ref={containerRef} role="dialog" aria-label={t("files.quick_open")}>
      <div className="files-quick-head">
        <MagnifyingGlass size={14} className="files-quick-icon" aria-hidden="true" />
        <input
          type="text"
          className="files-quick-input"
          autoFocus
          value={query}
          placeholder={t("files.quick_open_placeholder")}
          aria-label={t("files.quick_open")}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              onClose();
            } else if (event.key === "ArrowDown") {
              event.preventDefault();
              setSelected((now) => (items.length === 0 ? 0 : (now + 1) % items.length));
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setSelected((now) => (items.length === 0 ? 0 : (now - 1 + items.length) % items.length));
            } else if (event.key === "Enter" && items[selected]) {
              event.preventDefault();
              onPick(items[selected]);
              onClose();
            }
          }}
        />
        <button
          type="button"
          className="top-icon files-icon-xs"
          aria-label={t("common.close")}
          onClick={onClose}
        >
          <X size={13} />
        </button>
      </div>
      <div className="files-quick-list" role="listbox">
        {loading && items.length === 0 ? (
          <div className="files-quick-empty">{t("files.loading")}</div>
        ) : items.length === 0 ? (
          <div className="files-quick-empty">{t("files.no_matches")}</div>
        ) : (
          items.map((path, index) => {
            const dir = parentDir(path);
            return (
              <button
                key={path}
                type="button"
                role="option"
                aria-selected={index === selected}
                className={index === selected ? "files-quick-row files-quick-row-on" : "files-quick-row"}
                onMouseEnter={() => setSelected(index)}
                onClick={() => {
                  onPick(path);
                  onClose();
                }}
              >
                <span className="files-quick-row-icon">
                  <FileTypeIcon path={path} size={14} />
                </span>
                <span className="files-quick-name">{baseName(path)}</span>
                {dir && <span className="files-quick-dir">{dir}</span>}
              </button>
            );
          })
        )}
      </div>
    </div>
  );
}
