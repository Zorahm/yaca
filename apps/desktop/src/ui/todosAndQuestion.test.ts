import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { QuestionRequest, TodoItem } from "../core/client";
import { t } from "../i18n";
import { Question } from "./Question";
import { setTodoStatus, Todos } from "./Todos";

describe("Todos", () => {
  const sample: TodoItem[] = [
    { content: "Read spec", status: "completed" },
    { content: "Implement core", status: "inProgress" },
    { content: "Verify UI", status: "pending" },
  ];

  it("demotes an existing inProgress task when activating another", () => {
    const next = setTodoStatus(sample, 2, "inProgress");
    expect(next.map((item) => item.status)).toEqual(["completed", "pending", "inProgress"]);
  });

  it("renders minimal read-only checklist without progress bar, counter, or add input", () => {
    const html = renderToStaticMarkup(createElement(Todos, { items: sample }));
    expect(html).not.toContain("1/3");
    expect(html).not.toContain('role="progressbar"');
    expect(html).not.toContain(t("todo.add_placeholder"));
    expect(html).not.toContain("todo-controls");
    expect(html).toContain("Read spec");
    expect(html).toContain("Implement core");
    expect(html).toContain("Verify UI");
  });

  it("animates the active task only while the turn is live", () => {
    const live = renderToStaticMarkup(createElement(Todos, { items: sample, live: true }));
    const idle = renderToStaticMarkup(createElement(Todos, { items: sample }));
    expect(live).toContain("todo-dots-live");
    expect(idle).not.toContain("todo-dots-live");
  });

  it("renders editing controls and add input when onUpdate is enabled", () => {
    const html = renderToStaticMarkup(createElement(Todos, { items: sample, onUpdate: () => {} }));
    expect(html).not.toContain("1/3");
    expect(html).not.toContain('role="progressbar"');
    expect(html).toContain(t("todo.status.in_progress"));
    expect(html).toContain(t("todo.add_placeholder"));
    expect(html).toContain("todo-controls");
  });
});

describe("Question", () => {
  const request: QuestionRequest = {
    id: "q_1",
    callId: "c_1",
    question: "Which storage engine should we use?",
    options: [
      { label: "PostgreSQL", description: "Best for concurrent writes", recommended: true },
      { label: "SQLite", description: null, recommended: false },
    ],
    allowOther: true,
    multiSelect: false,
    otherPlaceholder: "e.g., DuckDB",
  };

  it("renders the redesigned open question card with recommended badge, numbered rows, and custom field", () => {
    const html = renderToStaticMarkup(
      createElement(Question, {
        request,
        status: "open",
        reply: null,
        onAnswer: () => {},
      }),
    );
    expect(html).toContain(t("question.recommended"));
    expect(html).toContain("e.g., DuckDB");
    expect(html).toContain("question-num");
    expect(html).toContain(">3<");
  });

  it("renders the summary card for answered questions", () => {
    const html = renderToStaticMarkup(
      createElement(Question, {
        request,
        status: "answered",
        reply: { type: "answered", selected: [0], other: null },
        onAnswer: () => {},
      }),
    );
    expect(html).toContain("question-summary");
    expect(html).toContain("Which storage engine should we use?");
    expect(html).toContain("PostgreSQL");
  });
});
