/**
 * Project selector chip in the composer toolbar and its searchable popover menu.
 */

import {
  CaretDown,
  Check,
  FolderSimple,
  FolderSimpleDashed,
  FolderSimplePlus,
  MagnifyingGlass,
} from "@phosphor-icons/react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";

import { hasFileDialogs, type ProjectEntry } from "../../core/client";
import { t } from "../../i18n";
import { plainPath } from "../format";
import { filterProjects } from "./projectSearch";
import "./projects.css";

type ActionRow =
  | { kind: "project"; entry: ProjectEntry }
  | { kind: "create" }
  | { kind: "none" };

export function ProjectMenu({
  selected,
  entry,
  projects,
  open,
  onToggle,
  onSelect,
  onCreate,
}: {
  selected: string | null;
  entry: ProjectEntry | null;
  projects: ProjectEntry[];
  open: boolean;
  onToggle: () => void;
  onSelect: (path: string | null) => void;
  onCreate: () => void;
}) {
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listId = useId();

  const filtered = useMemo(() => filterProjects(projects, query), [projects, query]);

  const rows: ActionRow[] = useMemo(() => {
    const items: ActionRow[] = filtered.map((item) => ({ kind: "project", entry: item }));
    if (hasFileDialogs) items.push({ kind: "create" });
    items.push({ kind: "none" });
    return items;
  }, [filtered]);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    if (selected === null) {
      setAt(projects.length + (hasFileDialogs ? 1 : 0));
    } else {
      const index = projects.findIndex((item) => item.path === selected);
      setAt(index >= 0 ? index : 0);
    }
  }, [open, projects, selected]);

  useEffect(() => {
    if (!open) return;
    listRef.current
      ?.querySelector('[aria-selected="true"]')
      ?.scrollIntoView({ block: "nearest" });
  }, [at, query, open]);

  function activate(row: ActionRow) {
    if (row.kind === "project") {
      onSelect(row.entry.path);
    } else if (row.kind === "create") {
      onCreate();
    } else {
      onSelect(null);
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    switch (event.key) {
      case "ArrowDown":
        if (rows.length > 0) setAt((now) => (now + 1) % rows.length);
        break;
      case "ArrowUp":
        if (rows.length > 0) setAt((now) => (now - 1 + rows.length) % rows.length);
        break;
      case "Enter":
        if (rows[at]) activate(rows[at]);
        break;
      case "Escape":
        onToggle();
        triggerRef.current?.focus();
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  const label = entry?.name ?? (selected === null ? t("project.none") : plainPath(selected));
  const tooltip = entry ? entry.folders.map(plainPath).join("\n") : label;
  const createIndex = hasFileDialogs ? filtered.length : -1;
  const noneIndex = filtered.length + (hasFileDialogs ? 1 : 0);

  return (
    <div className="menu-anchor">
      <button
        ref={triggerRef}
        type="button"
        className={selected === null ? "chip chip-project" : "chip chip-strong chip-project"}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-label={t("home.pick_project")}
        title={tooltip}
        onClick={onToggle}
      >
        {selected === null ? (
          <FolderSimpleDashed size={13} aria-hidden="true" />
        ) : (
          <FolderSimple size={13} aria-hidden="true" />
        )}
        <span className="chip-project-label">{label}</span>
        <CaretDown size={10} aria-hidden="true" />
      </button>

      {open && (
        <div
          className="menu menu-projects"
          onClick={(event) => event.stopPropagation()}
        >
          <div className="menu-project-search">
            <MagnifyingGlass size={14} className="menu-project-search-icon" aria-hidden="true" />
            <input
              className="menu-search"
              role="combobox"
              aria-expanded="true"
              aria-controls={listId}
              aria-activedescendant={rows[at] ? `${listId}-${at}` : undefined}
              aria-label={t("project.search")}
              placeholder={t("project.search")}
              autoFocus
              spellCheck={false}
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                setAt(0);
              }}
              onKeyDown={onKeyDown}
            />
          </div>

          <div className="menu-project-list" id={listId} role="listbox" ref={listRef}>
            {filtered.map((item, index) => {
              const active = item.path === selected;
              return (
                <button
                  key={item.path}
                  type="button"
                  role="option"
                  id={`${listId}-${index}`}
                  tabIndex={-1}
                  aria-selected={index === at}
                  className="menu-item menu-project-item"
                  title={item.folders.map(plainPath).join("\n")}
                  onMouseEnter={() => setAt(index)}
                  onClick={() => onSelect(item.path)}
                >
                  <FolderSimple size={16} className="menu-project-icon" aria-hidden="true" />
                  <span className="menu-project-name">{item.name}</span>
                  {active && (
                    <span className="menu-mark">
                      <Check size={13} weight="bold" />
                    </span>
                  )}
                </button>
              );
            })}

            {filtered.length === 0 && (
              <div className="menu-empty menu-project-empty">
                {t(projects.length === 0 ? "side.no_projects" : "project.search_empty")}
              </div>
            )}
          </div>

          <div className="menu-project-foot">
            <button
              type="button"
              role="option"
              id={createIndex >= 0 ? `${listId}-${createIndex}` : undefined}
              tabIndex={-1}
              aria-selected={createIndex >= 0 && at === createIndex}
              className="menu-item menu-project-item"
              disabled={!hasFileDialogs}
              onMouseEnter={() => createIndex >= 0 && setAt(createIndex)}
              onClick={onCreate}
            >
              <FolderSimplePlus size={16} className="menu-project-icon" aria-hidden="true" />
              <span className="menu-project-name">{t("project.create")}</span>
            </button>
          </div>

          <div className="menu-project-foot">
            <button
              type="button"
              role="option"
              id={`${listId}-${noneIndex}`}
              tabIndex={-1}
              aria-selected={at === noneIndex}
              className="menu-item menu-project-item"
              onMouseEnter={() => setAt(noneIndex)}
              onClick={() => onSelect(null)}
            >
              <FolderSimpleDashed size={16} className="menu-project-icon" aria-hidden="true" />
              <span className="menu-project-name">{t("project.none")}</span>
              {selected === null && (
                <span className="menu-mark">
                  <Check size={13} weight="bold" />
                </span>
              )}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}
