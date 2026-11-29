/** The effort chip of the bottom row and its list (§7.1). */

import { CaretDown, Check } from "@phosphor-icons/react";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";

import type { Effort } from "../core/client";
import { t } from "../i18n";
import { EFFORT_KEY } from "../core/reasoning";

export function EffortMenu({
  effort,
  levels,
  open,
  onToggle,
  onPick,
}: {
  effort: Effort;
  levels: Effort[];
  open: boolean;
  onToggle: () => void;
  onPick: (effort: Effort) => void;
}) {
  const options = ["auto", ...levels] as Effort[];
  const [at, setAt] = useState(0);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const listId = useId();

  useEffect(() => {
    if (!open) return;
    const current = options.indexOf(effort);
    setAt(current >= 0 ? current : 0);
    listRef.current?.focus();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const row = listRef.current?.children[at];
    if (row instanceof HTMLElement) row.scrollIntoView({ block: "nearest" });
  }, [at, open]);

  function pick(level: Effort) {
    onPick(level);
    triggerRef.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    switch (event.key) {
      case "ArrowDown":
        setAt((now) => (now + 1) % options.length);
        break;
      case "ArrowUp":
        setAt((now) => (now - 1 + options.length) % options.length);
        break;
      case "Enter":
        if (options[at] !== undefined) pick(options[at]);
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

  return (
    <div className="menu-anchor">
      <button
        ref={triggerRef}
        type="button"
        className="chip"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        onClick={onToggle}
      >
        <span>{t(EFFORT_KEY[effort])}</span>
        <CaretDown size={10} aria-hidden="true" />
      </button>
      {open && (
        <div
          ref={listRef}
          id={listId}
          className="menu"
          role="listbox"
          tabIndex={-1}
          aria-activedescendant={options[at] ? `${listId}-${at}` : undefined}
          onKeyDown={onKeyDown}
        >
          {options.map((level, index) => (
            <button
              type="button"
              className="menu-item"
              key={level}
              id={`${listId}-${index}`}
              role="option"
              tabIndex={-1}
              aria-selected={index === at}
              onMouseEnter={() => setAt(index)}
              onClick={() => pick(level)}
            >
              <span>{t(EFFORT_KEY[level])}</span>
              <span className="menu-note" />
              {level === effort && (
                <span className="menu-mark">
                  <Check size={13} weight="bold" />
                </span>
              )}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
