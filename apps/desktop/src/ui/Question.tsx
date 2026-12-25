/**
 * Question with options, `AskUser` (a block like §5.7).
 *
 * Open questions use left-aligned numbered rows (`1`–`N`) with inline custom
 * answer input (`N+1` or `0`), optional `Recommended` badges, and minimal
 * right-aligned Skip / Submit actions. Once answered or dismissed, it settles
 * into a bordered Q&A summary card.
 */

import { Question as QuestionIcon, X } from "@phosphor-icons/react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type { QuestionReply, QuestionRequest } from "../core/client";
import type { QuestionStatus } from "../core/feed";
import { t } from "../i18n";
import { hasOpenModal, isEditableTarget } from "./keyboard";

export function Question({
  request,
  status,
  reply,
  active = true,
  onAnswer,
}: {
  request: QuestionRequest;
  status: QuestionStatus;
  reply: QuestionReply | null;
  active?: boolean;
  onAnswer: (reply: QuestionReply) => void;
}) {
  if (status !== "open") {
    return <Settled request={request} status={status} reply={reply} />;
  }
  return <Open request={request} active={active} onAnswer={onAnswer} />;
}

function Open({
  request,
  active,
  onAnswer,
}: {
  request: QuestionRequest;
  active: boolean;
  onAnswer: (reply: QuestionReply) => void;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const optionRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const customRef = useRef<HTMLTextAreaElement>(null);

  const [picked, setPicked] = useState<number[]>([]);
  const [customActive, setCustomActive] = useState(false);
  const [text, setText] = useState("");

  const own = text.trim();
  const useCustom = request.allowOther && (request.multiSelect ? own !== "" : customActive);
  const effectivePicked = request.multiSelect ? picked : useCustom ? [] : picked;
  const ready = effectivePicked.length > 0 || (useCustom && own !== "");
  const otherNumber = request.options.length + 1;

  // Auto-grow the custom answer textarea while staying bounded.
  useLayoutEffect(() => {
    const el = customRef.current;
    if (!el) return;
    const parent = el.parentElement;
    const prevHeight = el.offsetHeight;
    if (parent && prevHeight > 0) {
      parent.style.minHeight = `${prevHeight}px`;
    }
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 120)}px`;
    if (parent) {
      parent.style.minHeight = "";
    }
  }, [text]);

  const submit = () => {
    if (!ready) return;
    onAnswer({
      type: "answered",
      selected: [...effectivePicked].sort((a, b) => a - b),
      other: useCustom && own !== "" ? own : null,
    });
  };

  // Both single-select and multi-select mark the choice without auto-submitting,
  // so the person can inspect descriptions or press Enter right away.
  const pick = (index: number) => {
    if (!request.multiSelect) {
      setCustomActive(false);
      setPicked([index]);
      return;
    }
    setPicked((current) =>
      current.includes(index) ? current.filter((i) => i !== index) : [...current, index],
    );
  };

  const activateCustom = () => {
    if (!request.allowOther) return;
    if (!request.multiSelect) {
      setCustomActive(true);
    }
    customRef.current?.focus();
  };

  const clearCustom = () => {
    setText("");
    if (!request.multiSelect) {
      setCustomActive(false);
    }
  };

  useEffect(() => {
    if (!active) return;

    function focusStop(delta: 1 | -1) {
      const stops: (HTMLElement | null)[] = request.options.map((_, i) => optionRefs.current[i] ?? null);
      if (request.allowOther) stops.push(customRef.current);
      const valid = stops.filter((el): el is HTMLElement => el !== null);
      if (valid.length === 0) return;

      const currentIndex = valid.findIndex((el) => el === document.activeElement);
      const nextIndex =
        currentIndex === -1
          ? delta > 0
            ? 0
            : valid.length - 1
          : (currentIndex + delta + valid.length) % valid.length;
      const target = valid[nextIndex];
      target.focus();
      if (target === customRef.current && !request.multiSelect) {
        setCustomActive(true);
      }
    }

    function onKey(event: KeyboardEvent) {
      // The Russian keyboard's composition uses Enter to take a word.
      if (
        event.defaultPrevented ||
        event.isComposing ||
        event.keyCode === 229 ||
        event.altKey ||
        event.metaKey ||
        hasOpenModal()
      ) {
        return;
      }

      const inside = event.target instanceof Node && (containerRef.current?.contains(event.target) ?? false);
      const typing = isEditableTarget(event.target);
      if (typing && !inside) return;

      if (event.key === "Escape") {
        event.preventDefault();
        onAnswer({ type: "dismissed" });
        return;
      }

      if (event.key === "Enter" && !event.shiftKey) {
        if (event.target instanceof HTMLButtonElement && event.target.closest(".question-actions")) {
          return;
        }
        if (ready) {
          event.preventDefault();
          submit();
        }
        return;
      }

      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        if (typing && event.target === customRef.current && text.includes("\n")) return;
        event.preventDefault();
        focusStop(event.key === "ArrowDown" ? 1 : -1);
        return;
      }

      if (typing || event.ctrlKey) return;

      if (
        request.allowOther &&
        (event.key === "0" || (otherNumber <= 9 && event.key === String(otherNumber)))
      ) {
        event.preventDefault();
        activateCustom();
        return;
      }

      const at = Number(event.key) - 1;
      if (Number.isInteger(at) && at >= 0 && at < request.options.length) {
        event.preventDefault();
        pick(at);
        optionRefs.current[at]?.focus();
      }
    }

    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  return (
    <div className="ask ask-question-card question" ref={containerRef}>
      <div className="question-head">
        <span className="question-head-icon" aria-hidden="true">
          <QuestionIcon size={17} />
          <span className="question-head-dot" />
        </span>

        <div className="question-head-body">
          <div className="ask-question">{request.question}</div>
          {request.multiSelect && (
            <span className="question-multi-pill">{t("question.multi_hint")}</span>
          )}
        </div>

        <button
          type="button"
          className="question-dismiss"
          aria-label={t("question.skip")}
          title={`${t("question.skip")} (Esc)`}
          onClick={() => onAnswer({ type: "dismissed" })}
        >
          <X size={14} />
        </button>
      </div>

      <div
        className="question-options"
        role={request.multiSelect ? "group" : "radiogroup"}
        aria-label={request.question}
      >
        {request.options.map((option, index) => {
          const checked = effectivePicked.includes(index);
          return (
            <button
              key={index}
              ref={(el) => {
                optionRefs.current[index] = el;
              }}
              type="button"
              className="question-option"
              role={request.multiSelect ? "checkbox" : "radio"}
              aria-checked={checked}
              onClick={() => pick(index)}
            >
              <span className="question-num" aria-hidden="true">
                {index + 1}
              </span>
              <span className="question-option-text">
                <span className="question-option-head">
                  <span className="question-option-label">{option.label}</span>
                  {option.recommended && (
                    <span className="question-recommended">{t("question.recommended")}</span>
                  )}
                </span>
                {option.description && (
                  <span className="question-option-desc">{option.description}</span>
                )}
              </span>
            </button>
          );
        })}

        {request.allowOther && (
          <div
            className={`question-other${useCustom ? " is-active" : ""}`}
            onClick={() => activateCustom()}
          >
            <span className="question-num" aria-hidden="true">
              {otherNumber}
            </span>
            <textarea
              ref={customRef}
              className="question-other-input"
              rows={1}
              value={text}
              placeholder={request.otherPlaceholder ?? t("question.other_placeholder")}
              aria-label={request.otherPlaceholder ?? t("question.other_placeholder")}
              onFocus={() => {
                if (!request.multiSelect) setCustomActive(true);
              }}
              onChange={(e) => {
                const next = e.target.value;
                setText(next);
                if (!request.multiSelect) {
                  setCustomActive(next.trim() !== "" || document.activeElement === customRef.current);
                }
              }}
            />
            {text !== "" && (
              <button
                type="button"
                className="question-other-clear"
                aria-label={t("question.clear_custom")}
                title={t("question.clear_custom")}
                onClick={(e) => {
                  e.stopPropagation();
                  clearCustom();
                }}
              >
                <X size={12} weight="bold" />
              </button>
            )}
          </div>
        )}
      </div>

      <div className="question-actions">
        <button
          type="button"
          className="question-skip-btn"
          onClick={() => onAnswer({ type: "dismissed" })}
        >
          {t("question.skip")}
        </button>
        <button
          type="button"
          className="btn btn-accent question-submit-btn"
          disabled={!ready}
          onClick={submit}
        >
          <span>{t("question.send")}</span>
          <span className="question-submit-enter" aria-hidden="true">
            ⏎
          </span>
        </button>
      </div>
    </div>
  );
}

/** The settled summary card left in the conversation after answering or skipping. */
function Settled({
  request,
  status,
  reply,
}: {
  request: QuestionRequest;
  status: QuestionStatus;
  reply: QuestionReply | null;
}) {
  const answerText = formatAnswerText(request, status, reply);

  return (
    <div className="question-summary">
      <div className="question-summary-head">
        <QuestionIcon size={14} aria-hidden="true" />
        <span>{t("question.badge")}</span>
      </div>
      <div className="question-summary-body">
        <div className="question-summary-q">{request.question}</div>
        <div className="question-summary-a">{answerText}</div>
      </div>
    </div>
  );
}

function formatAnswerText(
  request: QuestionRequest,
  status: QuestionStatus,
  reply: QuestionReply | null,
): string {
  if (status === "dismissed") return t("question.dismissed");
  if (status === "unanswered" || reply === null || reply.type !== "answered") {
    return t("question.unanswered");
  }
  const parts: string[] = [];
  for (const i of reply.selected) {
    const label = request.options[i]?.label;
    if (label !== undefined) parts.push(label);
  }
  if (reply.other) parts.push(reply.other);
  return parts.join(", ");
}
