/**
 * §5.6 task list: quiet checklist in the feed, with optional inline editing and
 * status switching when enabled in Settings.
 */

import { CheckCircle, Circle, Plus, X } from "@phosphor-icons/react";
import { useState } from "react";

import type { TodoItem, TodoStatus } from "../core/client";
import { t, type Key } from "../i18n";

const NEXT_STATUS: Record<TodoStatus, TodoStatus> = {
  pending: "inProgress",
  inProgress: "completed",
  completed: "pending",
};

const STATUS_LABEL: Record<TodoStatus, Key> = {
  pending: "todo.status.pending",
  inProgress: "todo.status.in_progress",
  completed: "todo.status.completed",
};

/** Returns a new list with `index` switched to `next`, keeping at most one `inProgress`. */
export function setTodoStatus(items: TodoItem[], index: number, next: TodoStatus): TodoItem[] {
  return items.map((item, idx) => {
    if (idx === index) return { ...item, status: next };
    if (next === "inProgress" && item.status === "inProgress") {
      return { ...item, status: "pending" };
    }
    return item;
  });
}

function StatusIcon({ status, live = false }: { status: TodoStatus; live?: boolean }) {
  if (status === "completed") return <CheckCircle size={16} />;
  if (status === "inProgress") {
    return (
      <svg
        className={`todo-dots${live ? " todo-dots-live" : ""}`}
        width="16"
        height="16"
        viewBox="0 0 16 16"
        fill="currentColor"
        aria-hidden="true"
      >
        <circle cx="5.25" cy="5.25" r="1.65" />
        <circle cx="10.75" cy="5.25" r="1.65" />
        <circle cx="5.25" cy="10.75" r="1.65" />
        <circle cx="10.75" cy="10.75" r="1.65" />
      </svg>
    );
  }
  return <Circle size={16} />;
}

export function Todos({
  items,
  onUpdate,
  live = false,
}: {
  items: TodoItem[];
  onUpdate?: (items: TodoItem[]) => void;
  /** The turn is still running; only then may the active task animate. */
  live?: boolean;
}) {
  const [draft, setDraft] = useState("");
  const editable = Boolean(onUpdate);

  const applyStatus = (index: number, status: TodoStatus) => {
    if (!onUpdate || items[index]?.status === status) return;
    onUpdate(setTodoStatus(items, index, status));
  };

  const cycleStatus = (index: number) => {
    const current = items[index]?.status;
    if (!current) return;
    applyStatus(index, NEXT_STATUS[current]);
  };

  const removeItem = (index: number) => {
    if (!onUpdate) return;
    onUpdate(items.filter((_, idx) => idx !== index));
  };

  const addItem = () => {
    const content = draft.trim();
    if (!onUpdate || !content) return;
    onUpdate([...items, { content, status: "pending" }]);
    setDraft("");
  };

  return (
    <div className="todos">
      {items.length > 0 ? (
        <div className="todos-list" role="list" aria-label={t("todo.title")}>
          {items.map((item, index) => {
            const cls =
              item.status === "completed"
                ? "todo todo-done"
                : item.status === "inProgress"
                  ? "todo todo-now"
                  : "todo todo-next";
            const statusLabel = t(STATUS_LABEL[item.status]);

            return (
              <div className={cls} role="listitem" key={index}>
                {editable ? (
                  <button
                    type="button"
                    className="todo-mark"
                    aria-label={`${item.content}: ${statusLabel}`}
                    title={t("todo.cycle_hint")}
                    onClick={() => cycleStatus(index)}
                  >
                    <StatusIcon status={item.status} live={live} />
                  </button>
                ) : (
                  <span className="todo-mark" aria-hidden="true">
                    <StatusIcon status={item.status} live={live} />
                  </span>
                )}

                <span className="todo-text">{item.content}</span>

                {editable && (
                  <div className="todo-controls">
                    <div className="todo-state-group" role="group" aria-label={statusLabel}>
                      <StateButton
                        status="pending"
                        active={item.status === "pending"}
                        onPick={() => applyStatus(index, "pending")}
                      />
                      <StateButton
                        status="inProgress"
                        active={item.status === "inProgress"}
                        onPick={() => applyStatus(index, "inProgress")}
                      />
                      <StateButton
                        status="completed"
                        active={item.status === "completed"}
                        onPick={() => applyStatus(index, "completed")}
                      />
                    </div>
                    <button
                      type="button"
                      className="todo-remove"
                      aria-label={t("todo.remove")}
                      title={t("todo.remove")}
                      onClick={() => removeItem(index)}
                    >
                      <X size={12} weight="bold" />
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      ) : (
        <div className="todos-empty">{t("todo.empty")}</div>
      )}

      {editable && (
        <div className="todo-add-row">
          <input
            type="text"
            className="todo-add-input"
            value={draft}
            placeholder={t("todo.add_placeholder")}
            aria-label={t("todo.add_placeholder")}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                e.preventDefault();
                addItem();
              }
            }}
          />
          <button
            type="button"
            className="btn btn-row todo-add-btn"
            disabled={draft.trim() === ""}
            aria-label={t("todo.add")}
            title={t("todo.add")}
            onClick={addItem}
          >
            <Plus size={12} weight="bold" />
          </button>
        </div>
      )}
    </div>
  );
}

function StateButton({
  status,
  active,
  onPick,
}: {
  status: TodoStatus;
  active: boolean;
  onPick: () => void;
}) {
  const label = t(STATUS_LABEL[status]);
  return (
    <button
      type="button"
      className={`todo-state-btn is-${status}${active ? " is-active" : ""}`}
      aria-pressed={active}
      aria-label={label}
      title={label}
      onClick={onPick}
    >
      <StatusIcon status={status} />
    </button>
  );
}
