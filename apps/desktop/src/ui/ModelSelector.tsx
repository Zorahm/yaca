/**
 * Unified searchable model selector used in the composer bottom row and in
 * Settings (Models, Fallback, Decision, Routing).
 *
 * The list can hold over a hundred models once presets answer, so it opens in
 * a Radix Popover with an auto-focused search field, a group per provider,
 * recently picked models first, and keyboard navigation (`./modelSearch`).
 *
 * When `onEffortChange` is passed (in the composer), reasoning-capable models
 * expose a cascading Thinking effort submenu beside the model list so model
 * and effort live in a single compact chip.
 *
 * Local servers that have not loaded a model into memory are marked so the
 * cost of picking one is visible (`./residency`).
 */

import { CaretDown, CaretRight, CaretUpDown, Check } from "@phosphor-icons/react";
import { Popover } from "radix-ui";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { createPortal } from "react-dom";

import {
  modelResidency,
  providers as registry,
  ROUTER_PROVIDER_ID,
  routingStatus,
  type Effort,
  type ModelInfo,
  type Protocol,
} from "../core/client";
import { EFFORT_KEY, effectiveEffort, effortLevels } from "../core/reasoning";
import { t } from "../i18n";
import { isDecisionModel } from "../core/provider";
import { DecisionMark, ModelColorMark, ProtocolMark, ProviderMark } from "./brand";
import {
  groupsOf,
  matches,
  modelKey,
  modelLabel,
  parseRecent,
  RECENT_KEY,
  recentOf,
  withRecent,
  type ModelGroup,
} from "./modelSearch";
import { createResidency, residencyKey, type Residency } from "./residency";

/** One per window: which providers stay quiet is worth remembering all run. */
const residencyOf = createResidency(modelResidency);

export type ModelSelection = {
  model: string;
  provider?: string | null;
};

type ListRow =
  | { kind: "none"; label: string }
  | { kind: "model"; model: ModelInfo; groupProvider: string }
  | { kind: "disabled"; model: ModelInfo };

type EffortSubmenuState = {
  model: ModelInfo;
  levels: Effort[];
  left: number;
  top: number;
};

const SUBMENU_WIDTH = 188;
const SUBMENU_GAP = 6;

export function ModelSelector({
  models,
  value,
  label,
  variant = "select",
  mono = false,
  side = "bottom",
  align = "end",
  noneLabel,
  placeholder,
  unavailableLabel,
  open: controlledOpen,
  onOpenChange,
  onChange,
  onEnableModel,
  effort,
  onEffortChange,
  restoreFocus = true,
  showTriggerIcon = false,
  className,
}: {
  /** Eligible models to choose from, in display order. */
  models: ReadonlyArray<ModelInfo>;
  /** Currently selected model, or `null` when unset. */
  value: ModelSelection | null;
  /** Accessible name for the trigger and search field. */
  label?: string;
  /** `"chip"` in the composer bottom row; `"select"` in settings rows. */
  variant?: "chip" | "select";
  /** Use monospace font on the `"select"` trigger. */
  mono?: boolean;
  /** Preferred side of the trigger for the popover. */
  side?: "top" | "bottom";
  /** Horizontal alignment of the popover relative to the trigger. */
  align?: "start" | "end";
  /** Optional "unset / auto" option at the top of the list. */
  noneLabel?: string;
  /** Trigger text when `value` is `null` (defaults to `noneLabel` or `t("composer.no_model")`). */
  placeholder?: string;
  /** Trigger text when `value` is set but absent from `models`. */
  unavailableLabel?: string;
  /** Controlled open state (used by the composer to coordinate its menus). */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** Called with the picked model, or `null` when `noneLabel` is chosen. */
  onChange: (model: ModelInfo | null) => void;
  /** When provided (composer), search matches among disabled models are offered for one-click enable & pick. */
  onEnableModel?: (model: ModelInfo) => Promise<void> | void;
  /** Current thinking effort (composer only). */
  effort?: Effort;
  /** Enables the nested Thinking effort submenu for reasoning-capable models. */
  onEffortChange?: (effort: Effort) => void;
  /** Whether closing the popover returns focus to the trigger. */
  restoreFocus?: boolean;
  /** Show the original Devicons model mark in the `"chip"` trigger (composer only). */
  showTriggerIcon?: boolean;
  /** Extra class name on the trigger button. */
  className?: string;
}) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const isControlled = controlledOpen !== undefined;
  const open = isControlled ? controlledOpen : uncontrolledOpen;

  const setOpen = useCallback(
    (next: boolean) => {
      if (!isControlled) setUncontrolledOpen(next);
      onOpenChange?.(next);
    },
    [isControlled, onOpenChange],
  );

  const [residency, setResidency] = useState<Residency>(new Map());
  /** Provider names and protocols by id: a model knows only the id of who serves it. */
  const [names, setNames] = useState<Map<string, string>>(new Map());
  const [protocols, setProtocols] = useState<Map<string, Protocol>>(new Map());
  const [disabledModels, setDisabledModels] = useState<ModelInfo[]>([]);
  const [recent, setRecent] = useState<string[]>([]);
  /** Why the router is not in the list, when `routing.json` is there and unusable. */
  const [routerError, setRouterError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  /** The row `⏎` takes, as an index into `rows`. */
  const [at, setAt] = useState(0);
  const [submenu, setSubmenu] = useState<EffortSubmenuState | null>(null);
  const closeSubTimer = useRef<number | null>(null);

  const popRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const submenuRef = useRef<HTMLDivElement>(null);
  const listId = useId();

  const clearSubTimer = useCallback(() => {
    if (closeSubTimer.current !== null) {
      window.clearTimeout(closeSubTimer.current);
      closeSubTimer.current = null;
    }
  }, []);

  const scheduleCloseSubmenu = useCallback(() => {
    clearSubTimer();
    closeSubTimer.current = window.setTimeout(() => {
      closeSubTimer.current = null;
      setSubmenu(null);
    }, 150);
  }, [clearSubTimer]);

  useEffect(() => clearSubTimer, [clearSubTimer]);

  // A string, not the array: the list arrives as a fresh array on every render
  // of the window, and each one would ask the servers again.
  const providers = [...new Set(models.map((m) => m.providerId))].join("\n");

  useEffect(() => {
    if (!open) {
      clearSubTimer();
      setSubmenu(null);
      return;
    }
    let live = true;
    // Last open's marks may be stale already; none is better than wrong ones.
    setResidency(new Map());
    if (providers !== "") {
      void residencyOf(providers.split("\n")).then((marks) => {
        if (live) setResidency(marks);
      });
    }
    registry.list().then(
      (all) => {
        if (live) {
          setNames(new Map(all.list.map((p) => [p.id, p.displayName])));
          setProtocols(new Map(all.list.map((p) => [p.id, p.protocol])));
          const disabled: ModelInfo[] = [];
          for (const spec of all.list) {
            if (spec.protocol === "decision") continue;
            for (const m of spec.models) {
              if (!m.enabled && !isDecisionModel({ providerId: spec.id, decision: m.decision })) {
                disabled.push({ ...m, providerId: spec.id });
              }
            }
          }
          setDisabledModels(disabled);
        }
      },
      () => undefined,
    );
    routingStatus().then(
      (status) => {
        if (live) setRouterError(status.state === "broken" ? status.error : null);
      },
      () => undefined,
    );
    setRecent(parseRecent(localStorage.getItem(RECENT_KEY)));
    setQuery("");
    setAt(0);
    setSubmenu(null);
    return () => {
      live = false;
    };
  }, [open, providers, clearSubTimer]);

  const isActive = useCallback(
    (m: ModelInfo) =>
      value !== null &&
      m.id === value.model &&
      (!value.provider || !m.providerId || m.providerId === value.provider),
    [value],
  );

  const selectedModel = useMemo(
    () => (value === null ? undefined : models.find(isActive)),
    [models, value, isActive],
  );

  const trimmedQuery = query.trim();

  const showNone = useMemo(() => {
    if (!noneLabel) return false;
    if (trimmedQuery === "") return true;
    const text = noneLabel.toLowerCase();
    return trimmedQuery
      .toLowerCase()
      .split(/\s+/)
      .every((word) => text.includes(word));
  }, [noneLabel, trimmedQuery]);

  const sections = useMemo(() => {
    const nameOf = (id: string) =>
      id === ROUTER_PROVIDER_ID ? t("routing.title") : (names.get(id) ?? id);
    const found: ModelGroup[] = groupsOf(models, nameOf, trimmedQuery);
    const picked = trimmedQuery === "" ? recentOf(models, recent) : [];
    const all = picked.length > 0 ? [{ provider: "", models: picked }, ...found] : found;
    return all.map((group) => ({
      ...group,
      title: group.provider === "" ? t("composer.model_recent") : nameOf(group.provider),
    }));
  }, [models, names, trimmedQuery, recent]);

  const matchingDisabled = useMemo(() => {
    if (!onEnableModel || trimmedQuery === "") return [];
    const enabledKeys = new Set(models.map(modelKey));
    return disabledModels.filter((m) => {
      if (enabledKeys.has(modelKey(m))) return false;
      const providerName = names.get(m.providerId) ?? m.providerId;
      return matches(m, providerName, trimmedQuery);
    });
  }, [onEnableModel, trimmedQuery, models, disabledModels, names]);

  const rows: ListRow[] = useMemo(() => {
    const out: ListRow[] = [];
    if (showNone && noneLabel) {
      out.push({ kind: "none", label: noneLabel });
    }
    for (const section of sections) {
      for (const model of section.models) {
        out.push({ kind: "model", model, groupProvider: section.provider });
      }
    }
    for (const model of matchingDisabled) {
      out.push({ kind: "disabled", model });
    }
    return out;
  }, [showNone, noneLabel, sections, matchingDisabled]);

  // The highlighted row stays in sight as the arrows move it past the edge.
  useEffect(() => {
    list.current
      ?.querySelector('[aria-selected="true"]')
      ?.scrollIntoView({ block: "nearest" });
  }, [at, query, open]);

  const openSubmenuFor = useCallback(
    (model: ModelInfo, anchorEl: HTMLElement) => {
      if (!onEffortChange) return;
      const levels = effortLevels(model);
      if (levels.length === 0) {
        setSubmenu(null);
        return;
      }
      clearSubTimer();
      const popRect = popRef.current?.getBoundingClientRect();
      const rowRect = anchorEl.getBoundingClientRect();
      const estimatedHeight = (levels.length + 1) * 32 + 44;

      let left: number;
      if (popRect) {
        const rightCandidate = popRect.right + SUBMENU_GAP;
        const leftCandidate = popRect.left - SUBMENU_WIDTH - SUBMENU_GAP;
        if (rightCandidate + SUBMENU_WIDTH <= window.innerWidth - 8) {
          left = rightCandidate;
        } else if (leftCandidate >= 8) {
          left = leftCandidate;
        } else {
          left = Math.max(8, window.innerWidth - SUBMENU_WIDTH - 8);
        }
      } else {
        left = Math.min(rowRect.right + SUBMENU_GAP, window.innerWidth - SUBMENU_WIDTH - 8);
      }

      const top = Math.max(
        8,
        Math.min(rowRect.top - 6, window.innerHeight - estimatedHeight - 8),
      );
      setSubmenu({ model, levels, left, top });
    },
    [onEffortChange, clearSubTimer],
  );

  function pickModel(m: ModelInfo) {
    localStorage.setItem(RECENT_KEY, JSON.stringify(withRecent(recent, modelKey(m))));
    onChange(m);
    setSubmenu(null);
    setOpen(false);
  }

  function enableAndPickModel(m: ModelInfo) {
    void onEnableModel?.(m);
    pickModel({ ...m, enabled: true });
  }

  function pickModelWithEffort(m: ModelInfo, nextEffort: Effort) {
    localStorage.setItem(RECENT_KEY, JSON.stringify(withRecent(recent, modelKey(m))));
    if (!isActive(m)) {
      onChange(m);
    }
    onEffortChange?.(nextEffort);
    setSubmenu(null);
    setOpen(false);
  }

  function pickNone() {
    onChange(null);
    setSubmenu(null);
    setOpen(false);
  }

  function onKey(event: KeyboardEvent) {
    switch (event.key) {
      case "ArrowDown":
        setSubmenu(null);
        setAt((now) => Math.min(now + 1, Math.max(rows.length - 1, 0)));
        break;
      case "ArrowUp":
        setSubmenu(null);
        setAt((now) => Math.max(now - 1, 0));
        break;
      case "ArrowRight": {
        const row = rows[at];
        if (onEffortChange && row?.kind === "model" && effortLevels(row.model).length > 0) {
          const el = list.current?.querySelector<HTMLElement>(`[id="${CSS.escape(`${listId}-${at}`)}"]`);
          if (el) {
            openSubmenuFor(row.model, el);
            window.requestAnimationFrame(() => submenuRef.current?.focus());
          }
          break;
        }
        return;
      }
      case "Enter": {
        const row = rows[at];
        if (row?.kind === "none") pickNone();
        else if (row?.kind === "model") pickModel(row.model);
        else if (row?.kind === "disabled") enableAndPickModel(row.model);
        break;
      }
      case "Escape":
        if (submenu !== null) {
          setSubmenu(null);
        } else {
          setOpen(false);
        }
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  const triggerText = (() => {
    if (selectedModel) {
      return variant === "select"
        ? `${modelLabel(selectedModel)} · ${selectedModel.providerId}`
        : modelLabel(selectedModel);
    }
    if (value !== null) {
      return unavailableLabel ?? modelLabel({ displayName: value.model });
    }
    return placeholder ?? noneLabel ?? t("composer.no_model");
  })();

  const activeEffort =
    selectedModel && onEffortChange && effortLevels(selectedModel).length > 0
      ? effectiveEffort(selectedModel, effort ?? "auto")
      : null;

  const chipEffortLabel =
    activeEffort !== null && activeEffort !== "auto" ? t(EFFORT_KEY[activeEffort]) : null;

  const triggerClass =
    variant === "chip"
      ? `chip chip-strong chip-model${className ? ` ${className}` : ""}`
      : `select${mono ? " select-mono" : ""}${className ? ` ${className}` : ""}`;

  let index = -1;

  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button
          type="button"
          className={triggerClass}
          aria-label={label}
          title={chipEffortLabel ? `${triggerText} · ${chipEffortLabel}` : triggerText}
        >
          {variant === "chip" ? (
            <>
              {showTriggerIcon && value !== null && (
                <ModelColorMark
                  modelId={selectedModel?.id ?? value.model}
                  providerId={selectedModel?.providerId ?? value.provider}
                  size={13}
                  className="chip-model-icon"
                />
              )}
              <span className="chip-model-name">{triggerText}</span>
              {chipEffortLabel && <span className="chip-effort">{chipEffortLabel}</span>}
              <CaretDown size={10} className="chip-caret" aria-hidden="true" />
            </>
          ) : (
            <>
              <span className="select-value">{triggerText}</span>
              <span className="select-caret" aria-hidden="true">
                <CaretUpDown size={12} />
              </span>
            </>
          )}
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          ref={popRef}
          className="menu-models-pop"
          side={side}
          align={align}
          sideOffset={variant === "chip" ? 6 : 4}
          collisionPadding={8}
          onPointerDownOutside={(event) => {
            const target = event.target;
            if (target instanceof Element && target.closest(".menu-effort-sub")) {
              event.preventDefault();
            }
          }}
          onInteractOutside={(event) => {
            const target = event.target;
            if (target instanceof Element && target.closest(".menu-effort-sub")) {
              event.preventDefault();
            }
          }}
          onCloseAutoFocus={(event) => {
            if (!restoreFocus) event.preventDefault();
          }}
        >
          <input
            ref={searchRef}
            className="menu-search"
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-activedescendant={rows[at] ? `${listId}-${at}` : undefined}
            aria-label={label ?? t("composer.model_search")}
            placeholder={t("composer.model_search")}
            autoFocus
            spellCheck={false}
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setAt(0);
              setSubmenu(null);
            }}
            onKeyDown={onKey}
          />
          <div
            className="menu-scroll"
            id={listId}
            role="listbox"
            ref={list}
            onScroll={() => {
              if (submenu !== null) setSubmenu(null);
            }}
          >
            {showNone && noneLabel && (() => {
              index += 1;
              const row = index;
              return (
                <button
                  type="button"
                  className="menu-item menu-item-none"
                  role="option"
                  id={`${listId}-${row}`}
                  aria-selected={row === at}
                  tabIndex={-1}
                  onMouseEnter={() => scheduleCloseSubmenu()}
                  onClick={pickNone}
                >
                  <span className="menu-model">{noneLabel}</span>
                  {value === null && (
                    <span className="menu-mark">
                      <Check size={13} weight="bold" />
                    </span>
                  )}
                </button>
              );
            })()}
            {sections.map((section) => (
              <div role="group" aria-label={section.title} key={section.provider}>
                <div className="menu-group">
                  <ProviderMark id={section.provider} size={12} />
                  {section.provider !== "" &&
                    protocols.get(section.provider) === "decision" &&
                    section.provider !== "decision" && (
                      <ProtocolMark protocol="decision" size={12} />
                    )}
                  {section.title}
                </div>
                {section.models.map((m) => {
                  index += 1;
                  const row = index;
                  const unloaded =
                    residency.get(residencyKey(m.providerId, m.id)) === false;
                  const levels = onEffortChange ? effortLevels(m) : [];
                  const hasEffort = levels.length > 0;
                  const active = isActive(m);
                  const rowEffort =
                    active && hasEffort ? effectiveEffort(m, effort ?? "auto") : null;
                  const subOpen =
                    submenu !== null && modelKey(submenu.model) === modelKey(m);

                  return (
                    <div
                      key={modelKey(m)}
                      id={`${listId}-${row}`}
                      role="option"
                      aria-selected={row === at}
                      className={
                        subOpen
                          ? "menu-item menu-model-row menu-model-row-sub"
                          : "menu-item menu-model-row"
                      }
                      onMouseEnter={(event) => {
                        setAt(row);
                        if (hasEffort) {
                          openSubmenuFor(m, event.currentTarget);
                        } else {
                          scheduleCloseSubmenu();
                        }
                      }}
                      onMouseLeave={() => {
                        if (hasEffort) scheduleCloseSubmenu();
                      }}
                    >
                      <button
                        type="button"
                        className="menu-model-pick"
                        tabIndex={-1}
                        title={m.id}
                        onClick={() => pickModel(m)}
                      >
                        <span className="menu-model">{modelLabel(m)}</span>
                        {m.decision && protocols.get(m.providerId) !== "decision" && (
                          <span
                            className="menu-model-decision"
                            title={t("prov.protocol_decision")}
                            aria-label={t("prov.protocol_decision")}
                          >
                            <DecisionMark size={11} />
                          </span>
                        )}
                        {rowEffort !== null && (
                          <span className="menu-model-effort">
                            {t(EFFORT_KEY[rowEffort])}
                          </span>
                        )}
                        {(section.provider === "" || unloaded) && (
                          <span className="menu-note">
                            {section.provider === "" &&
                              (m.providerId === ROUTER_PROVIDER_ID
                                ? t("routing.title")
                                : (names.get(m.providerId) ?? m.providerId))}
                            {unloaded && section.provider === "" && " · "}
                            {unloaded && t("composer.model_unloaded")}
                          </span>
                        )}
                        {active && !hasEffort && (
                          <span className="menu-mark">
                            <Check size={13} weight="bold" />
                          </span>
                        )}
                      </button>
                      {hasEffort && (
                        <button
                          type="button"
                          className="menu-effort-trigger"
                          tabIndex={-1}
                          aria-label={t("effort.title")}
                          title={t("effort.title")}
                          aria-expanded={subOpen}
                          onClick={(event) => {
                            event.stopPropagation();
                            const parent = event.currentTarget.parentElement;
                            if (subOpen) {
                              setSubmenu(null);
                            } else if (parent) {
                              openSubmenuFor(m, parent);
                            }
                          }}
                        >
                          {active && (
                            <Check size={12} weight="bold" className="menu-effort-check" aria-hidden="true" />
                          )}
                          <CaretRight size={12} aria-hidden="true" />
                        </button>
                      )}
                    </div>
                  );
                })}
              </div>
            ))}
            {matchingDisabled.length > 0 && (
              <div role="group" aria-label={t("composer.disabled_models_hint")} className="menu-group-disabled">
                <div className="menu-group menu-group-disabled-head">
                  {t("composer.disabled_models_hint")}
                </div>
                {matchingDisabled.map((m) => {
                  index += 1;
                  const row = index;
                  return (
                    <div
                      key={`disabled-${modelKey(m)}`}
                      id={`${listId}-${row}`}
                      role="option"
                      aria-selected={row === at}
                      className="menu-item menu-model-row menu-model-disabled"
                      onMouseEnter={() => {
                        setAt(row);
                        scheduleCloseSubmenu();
                      }}
                    >
                      <button
                        type="button"
                        className="menu-model-pick"
                        tabIndex={-1}
                        title={m.id}
                        onClick={() => enableAndPickModel(m)}
                      >
                        <span className="menu-model">{modelLabel(m)}</span>
                        <span className="menu-note">
                          {names.get(m.providerId) ?? m.providerId}
                        </span>
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
            {rows.length === 0 && (
              <div className="menu-empty">{t("composer.model_none")}</div>
            )}
            {routerError !== null && (
              <div className="menu-empty">{t("routing.menu_broken", { error: routerError })}</div>
            )}
          </div>
        </Popover.Content>
      </Popover.Portal>

      {open &&
        submenu !== null &&
        onEffortChange &&
        createPortal(
          <div
            ref={submenuRef}
            className="menu-effort-sub"
            role="menu"
            tabIndex={-1}
            aria-label={t("effort.title")}
            style={{ position: "fixed", left: submenu.left, top: submenu.top, zIndex: 80 }}
            onMouseEnter={clearSubTimer}
            onMouseLeave={scheduleCloseSubmenu}
            onKeyDown={(event) => {
              if (event.key === "ArrowLeft" || event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                setSubmenu(null);
                searchRef.current?.focus();
              }
            }}
          >
            <div className="menu-effort-head">{t("effort.title")}</div>
            {(["auto", ...submenu.levels] as Effort[]).map((level) => {
              const chosen =
                isActive(submenu.model) &&
                effectiveEffort(submenu.model, effort ?? "auto") === level;
              return (
                <button
                  key={level}
                  type="button"
                  role="menuitemradio"
                  aria-checked={chosen}
                  className={chosen ? "menu-item menu-effort-item-on" : "menu-item"}
                  onClick={() => pickModelWithEffort(submenu.model, level)}
                >
                  <span className="menu-model">{t(EFFORT_KEY[level])}</span>
                  {chosen && (
                    <span className="menu-mark">
                      <Check size={13} weight="bold" />
                    </span>
                  )}
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </Popover.Root>
  );
}
