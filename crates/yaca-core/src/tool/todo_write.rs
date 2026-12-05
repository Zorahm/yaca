//! Task list (§5.6). Narrated by the interface: it renders items and their
//! statuses directly, so a model narration over them would repeat the same thing.

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{Narration, Tool, ToolCtx, ToolOutput};
use crate::error::ToolError;
use crate::event::{TodoItem, TodoStatus};
use crate::intent::Intent;
use crate::session::todos::TodoPatch;

pub struct TodoWrite;

#[async_trait]
impl Tool for TodoWrite {
    fn name(&self) -> &'static str {
        "TodoWrite"
    }

    fn description(&self) -> &'static str {
        "Write or update the task list shown to the human. Pass `todos` to replace the \
         list as a whole, or pass `updates` to patch/add/remove individual tasks without \
         resending the entire list. Allowed statuses: pending, inProgress, completed. \
         At most one task may be in status inProgress."
    }

    fn properties(&self) -> Value {
        json!({
            "todos": {
                "type": "array",
                "description": "Full replacement task list (replaces all current tasks).",
                "items": {
                    "type": "object",
                    "properties": {
                        "content": { "type": "string", "minLength": 1 },
                        "status": {
                            "type": "string",
                            "enum": ["pending", "inProgress", "completed"],
                        },
                    },
                    "required": ["content", "status"],
                    "additionalProperties": false,
                },
            },
            "updates": {
                "type": "array",
                "description": "Incremental updates to existing tasks (matched by 0-based `index` or `match`) or new tasks (provide `content` without `index`/`match`).",
                "items": {
                    "type": "object",
                    "properties": {
                        "index": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "0-based index of the task to update or remove.",
                        },
                        "match": {
                            "type": "string",
                            "description": "Text to match an existing task when `index` is omitted.",
                        },
                        "content": {
                            "type": "string",
                            "description": "New text for the matched task, or text of a new task.",
                        },
                        "status": {
                            "type": "string",
                            "enum": ["pending", "inProgress", "completed"],
                        },
                        "remove": {
                            "type": "boolean",
                            "default": false,
                            "description": "Remove the matched task when true.",
                        },
                    },
                    "additionalProperties": false,
                },
            },
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &[]
    }

    fn narration(&self) -> Narration {
        Narration::Interface
    }

    fn intents(&self) -> &'static [Intent] {
        &[Intent::Plan, Intent::Agent]
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let has_todos = !input["todos"].is_null();
        let has_updates = !input["updates"].is_null();
        if has_todos && has_updates {
            return Err(ToolError::failed_with(
                "pass either `todos` or `updates`, not both",
                "Call TodoWrite with either `todos` (full replace) or `updates` (incremental patch).",
            ));
        }

        let items = if has_todos {
            let parsed: Vec<TodoItem> = serde_json::from_value(input["todos"].clone())
                .map_err(|e| ToolError::failed(format!("failed to parse todos: {e}")))?;
            ctx.todos.apply_tool_replace(parsed)?
        } else if has_updates {
            let patches: Vec<TodoPatch> = serde_json::from_value(input["updates"].clone())
                .map_err(|e| ToolError::failed(format!("failed to parse updates: {e}")))?;
            ctx.todos.apply_tool_updates(patches)?
        } else {
            return Err(ToolError::failed_with(
                "todos or updates is required",
                "Pass `todos` to set the full task list or `updates` to update specific tasks.",
            ));
        };

        let done = items
            .iter()
            .filter(|i| i.status == TodoStatus::Completed)
            .count();
        let active = items
            .iter()
            .find(|i| i.status == TodoStatus::InProgress)
            .map(|i| i.content.as_str());
        let pending = items
            .iter()
            .filter(|i| i.status == TodoStatus::Pending)
            .count();

        let mut summary = format!(
            "Task list updated: {done} of {} completed\n",
            items.len()
        );
        if let Some(current) = active {
            summary.push_str(&format!("Current inProgress: \"{current}\"\n"));
        } else if pending > 0 {
            summary.push_str("No task is currently inProgress.\n");
        }

        Ok(ToolOutput::new(summary).items(items.len() as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::AgentEvent;
    use crate::testutil::TempDir;
    use crate::tool::tests_support::ctx_with_events;

    #[tokio::test]
    async fn update_emitted_as_event() {
        let dir = TempDir::new();
        let (ctx, mut rx) = ctx_with_events(&dir);

        TodoWrite
            .run(
                &ctx,
                json!({ "todos": [
                    { "content": "read spec",  "status": "completed" },
                    { "content": "write core", "status": "inProgress" },
                    { "content": "attach UI",  "status": "pending" },
                ]}),
            )
            .await
            .unwrap();

        match rx.try_recv().unwrap() {
            AgentEvent::TodosUpdated { items } => {
                assert_eq!(items.len(), 3);
                assert_eq!(items[1].status, TodoStatus::InProgress);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn incremental_updates_modify_existing_list() {
        let dir = TempDir::new();
        let (ctx, mut rx) = ctx_with_events(&dir);

        TodoWrite
            .run(
                &ctx,
                json!({ "todos": [
                    { "content": "read spec", "status": "inProgress" },
                    { "content": "write core", "status": "pending" },
                ]}),
            )
            .await
            .unwrap();
        let _ = rx.try_recv().unwrap();

        let out = TodoWrite
            .run(
                &ctx,
                json!({ "updates": [
                    { "index": 0, "status": "completed" },
                    { "match": "write core", "status": "inProgress" },
                    { "content": "verify UI" },
                ]}),
            )
            .await
            .unwrap();

        assert!(out.text.contains("1 of 3 completed"));
        assert!(out.text.contains("Current inProgress: \"write core\""));

        match rx.try_recv().unwrap() {
            AgentEvent::TodosUpdated { items } => {
                assert_eq!(items.len(), 3);
                assert_eq!(items[0].status, TodoStatus::Completed);
                assert_eq!(items[1].status, TodoStatus::InProgress);
                assert_eq!(items[2].content, "verify UI");
                assert_eq!(items[2].status, TodoStatus::Pending);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn two_current_tasks_is_an_error() {
        let dir = TempDir::new();
        let (ctx, _rx) = ctx_with_events(&dir);

        let err = TodoWrite
            .run(
                &ctx,
                json!({ "todos": [
                    { "content": "one", "status": "inProgress" },
                    { "content": "two", "status": "inProgress" },
                ]}),
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("at most one"));
        assert!(err.to_string().contains("inProgress"), "{err}");
    }

    #[test]
    fn the_description_names_the_statuses_the_schema_accepts() {
        // A model without constrained decoding trusts the prose over the enum:
        // told `in_progress`, it sends `in_progress`, and the list does not parse.
        let accepted =
            TodoWrite.properties()["todos"]["items"]["properties"]["status"]["enum"].clone();
        assert_eq!(accepted, json!(["pending", "inProgress", "completed"]));
        assert!(TodoWrite.description().contains("inProgress"));
        assert!(!TodoWrite.description().contains("in_progress"));
    }
}
