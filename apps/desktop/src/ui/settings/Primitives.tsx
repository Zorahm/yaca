/**
 * Shared settings UI primitives: headers, grouped sections, option cards,
 * accessible tab strips, search inputs, filter pills, badges, disclosures,
 * and safe inline delete confirmations.
 */

import { CaretRight, MagnifyingGlass, X } from "@phosphor-icons/react";
import { useId, useRef, useState, type KeyboardEvent, type ReactNode, type Ref } from "react";

export function SettingsHeader({
  title,
  lede,
  actions,
}: {
  title: ReactNode;
  lede?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header className="set-head">
      <div className="set-head-text">
        <h1 className="set-title">{title}</h1>
        {lede !== undefined && lede !== null && <p className="set-lede">{lede}</p>}
      </div>
      {actions !== undefined && actions !== null && (
        <div className="set-head-actions">{actions}</div>
      )}
    </header>
  );
}

export function SettingsSection({
  title,
  hint,
  action,
  className,
  children,
}: {
  title: ReactNode;
  hint?: ReactNode;
  action?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  const cls = className ? `set-section ${className}` : "set-section";
  return (
    <section className={cls}>
      <div className="set-section-head">
        <div className="set-section-text">
          <h2 className="set-section-title">{title}</h2>
          {hint !== undefined && hint !== null && <p className="set-section-desc">{hint}</p>}
        </div>
        {action !== undefined && action !== null && (
          <div className="set-section-action">{action}</div>
        )}
      </div>
      {children}
    </section>
  );
}

export function RowDisclosure({
  label,
  hint,
  trailing,
  defaultOpen = false,
  open: controlledOpen,
  onOpenChange,
  children,
}: {
  label: ReactNode;
  hint?: ReactNode;
  trailing?: ReactNode;
  defaultOpen?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  children: ReactNode;
}) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(defaultOpen);
  const open = controlledOpen ?? uncontrolledOpen;
  const toggle = () => {
    const next = !open;
    if (controlledOpen === undefined) setUncontrolledOpen(next);
    onOpenChange?.(next);
  };
  const panelId = useId();
  return (
    <div className="set-disclosure">
      <button
        type="button"
        className="set-disclosure-trigger"
        aria-expanded={open}
        aria-controls={panelId}
        onClick={toggle}
      >
        <span className="set-disclosure-label">{label}</span>
        <span className="set-disclosure-trail">
          {trailing}
          <CaretRight
            size={14}
            className={`set-disclosure-caret${open ? " open" : ""}`}
            aria-hidden="true"
          />
        </span>
      </button>
      {open && (
        <div id={panelId} className="set-disclosure-body">
          {hint !== undefined && hint !== null && <p className="set-disclosure-hint">{hint}</p>}
          {children}
        </div>
      )}
    </div>
  );
}

export type OptionCardItem<T extends string> = {
  value: T;
  title: ReactNode;
  hint?: ReactNode;
  icon?: ReactNode;
  preview?: ReactNode;
};

export function OptionCards<T extends string>({
  label,
  value,
  columns = 2,
  options,
  onChange,
}: {
  label: string;
  value: T;
  columns?: 2 | 3;
  options: OptionCardItem<T>[];
  onChange: (value: T) => void;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let next = -1;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") {
      next = (index + 1) % options.length;
    } else if (e.key === "ArrowLeft" || e.key === "ArrowUp") {
      next = (index - 1 + options.length) % options.length;
    } else if (e.key === "Home") {
      next = 0;
    } else if (e.key === "End") {
      next = options.length - 1;
    }
    if (next === -1) return;
    e.preventDefault();
    onChange(options[next].value);
    refs.current[next]?.focus();
  };

  return (
    <div
      className={`set-option-cards set-option-cards-${columns}`}
      role="radiogroup"
      aria-label={label}
    >
      {options.map((option, index) => {
        const active = option.value === value;
        return (
          <button
            key={option.value}
            ref={(el) => {
              refs.current[index] = el;
            }}
            type="button"
            role="radio"
            aria-checked={active}
            tabIndex={active ? 0 : -1}
            className={`set-option-card${active ? " set-option-card-on" : ""}`}
            onClick={() => onChange(option.value)}
            onKeyDown={(e) => handleKeyDown(e, index)}
          >
            {option.preview}
            <div className="set-option-card-meta">
              {option.icon !== undefined && (
                <span className="set-option-card-icon" aria-hidden="true">
                  {option.icon}
                </span>
              )}
              <div className="set-option-card-text">
                <span className="set-option-card-title">{option.title}</span>
                {option.hint !== undefined && (
                  <span className="set-option-card-hint">{option.hint}</span>
                )}
              </div>
            </div>
          </button>
        );
      })}
    </div>
  );
}

export type TabItem<T extends string> = {
  value: T;
  label: ReactNode;
  badge?: ReactNode;
  badgeTone?: "neutral" | "err";
};

export function SettingsTabs<T extends string>({
  label,
  value,
  tabs,
  onChange,
  className,
}: {
  label: string;
  value: T;
  tabs: TabItem<T>[];
  onChange: (value: T) => void;
  className?: string;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let next = -1;
    if (e.key === "ArrowRight") next = (index + 1) % tabs.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    if (next === -1) return;
    e.preventDefault();
    onChange(tabs[next].value);
    refs.current[next]?.focus();
  };

  return (
    <div
      className={className ? `segments set-tabs ${className}` : "segments set-tabs"}
      role="tablist"
      aria-label={label}
    >
      {tabs.map((tab, index) => {
        const active = tab.value === value;
        return (
          <button
            key={tab.value}
            ref={(el) => {
              refs.current[index] = el;
            }}
            type="button"
            role="tab"
            aria-selected={active}
            tabIndex={active ? 0 : -1}
            className="segment"
            onClick={() => onChange(tab.value)}
            onKeyDown={(e) => handleKeyDown(e, index)}
          >
            <span>{tab.label}</span>
            {tab.badge !== undefined && tab.badge !== null && (
              <span className={`set-tab-badge${tab.badgeTone === "err" ? " err" : ""}`}>
                {tab.badge}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}

export function SearchInput({
  value,
  placeholder,
  label,
  clearLabel,
  onChange,
  className,
  inputRef,
}: {
  value: string;
  placeholder: string;
  label: string;
  clearLabel: string;
  onChange: (value: string) => void;
  className?: string;
  inputRef?: Ref<HTMLInputElement>;
}) {
  return (
    <div className={className ? `set-search ${className}` : "set-search"}>
      <MagnifyingGlass size={14} className="set-search-icon" aria-hidden="true" />
      <input
        ref={inputRef}
        type="search"
        className="set-search-input"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        aria-label={label}
      />
      {value !== "" && (
        <button
          type="button"
          className="set-search-clear"
          onClick={() => onChange("")}
          aria-label={clearLabel}
        >
          <X size={12} aria-hidden="true" />
        </button>
      )}
    </div>
  );
}

export function FilterPills<T extends string>({
  label,
  value,
  options,
  onChange,
  className,
}: {
  label: string;
  value: T;
  options: { value: T; label: ReactNode }[];
  onChange: (value: T) => void;
  className?: string;
}) {
  return (
    <div className={className ? `set-pills ${className}` : "set-pills"} role="group" aria-label={label}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className="set-pill"
          aria-pressed={value === option.value}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function InlineConfirm({
  triggerLabel,
  confirmLabel,
  cancelLabel,
  onConfirm,
  disabled = false,
  triggerClassName = "btn btn-small btn-danger",
}: {
  triggerLabel: ReactNode;
  confirmLabel: ReactNode;
  cancelLabel: ReactNode;
  onConfirm: () => void;
  disabled?: boolean;
  triggerClassName?: string;
}) {
  const [confirming, setConfirming] = useState(false);

  if (confirming) {
    return (
      <span className="set-inline-confirm">
        <button
          type="button"
          className="btn btn-small btn-danger-fill"
          disabled={disabled}
          onClick={() => {
            setConfirming(false);
            onConfirm();
          }}
        >
          {confirmLabel}
        </button>
        <button
          type="button"
          className="btn btn-small"
          disabled={disabled}
          onClick={() => setConfirming(false)}
        >
          {cancelLabel}
        </button>
      </span>
    );
  }

  return (
    <button
      type="button"
      className={triggerClassName}
      disabled={disabled}
      onClick={() => setConfirming(true)}
    >
      {triggerLabel}
    </button>
  );
}

export function Badge({
  tone = "neutral",
  children,
  className,
}: {
  tone?: "neutral" | "accent" | "ok" | "warn" | "err";
  children: ReactNode;
  className?: string;
}) {
  const cls = className ? `set-badge ${className}` : "set-badge";
  return (
    <span className={cls} data-tone={tone}>
      {children}
    </span>
  );
}
