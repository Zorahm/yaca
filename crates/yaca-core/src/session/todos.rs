//! Session task list (§5.6) shared between `TodoWrite` and human edits.
//!
//! State lives here in the core (`Shared::todos`) and is emitted whole as
//! [`AgentEvent::TodosUpdated`]. When the human changes task states from the UI,
//! `pending_model_note` is raised so the worker injects a concise context note
//! into the next model request without mutating the cached system prompt.

use std::sync::Mutex;

use serde::Deserialize;

use crate::error::ToolError;
use crate::event::{AgentEvent, EventSink, TodoItem, TodoStatus};
use crate::message::ContentBlock;

/// Incremental update to an existing task or addition of a new one via `TodoWrite`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoPatch {
    /// 0-based index of the task to update.
    pub index: Option<usize>,
    /// Case-insensitive content match (exact first, then unique substring) when `index` is omitted.
    #[serde(rename = "match")]
    pub matcher: Option<String>,
    /// Replacement text for the task (or text of a newly added task).
    pub content: Option<String>,
    /// New status (`pending`, `inProgress`, `completed`).
    pub status: Option<TodoStatus>,
    /// Remove the matched task when true.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Default)]
struct State {
    items: Vec<TodoItem>,
    pending_model_note: bool,
}

pub struct TodoStore {
    events: EventSink,
    state: Mutex<State>,
}

impl TodoStore {
    pub fn new(events: EventSink) -> Self {
        TodoStore {
            events,
            state: Mutex::default(),
        }
    }

    pub fn snapshot(&self) -> Vec<TodoItem> {
        self.state.lock().unwrap().items.clone()
    }

    /// Restores the latest task list when reopening a recorded session.
    pub fn seed(&self, items: Vec<TodoItem>) {
        let mut state = self.state.lock().unwrap();
        state.items = items;
        state.pending_model_note = false;
    }

    /// Replaces the task list whole from `TodoWrite`.
    pub fn apply_tool_replace(&self, raw: Vec<TodoItem>) -> Result<Vec<TodoItem>, ToolError> {
        let items = normalize_tool_items(raw)?;
        self.commit_from_tool(items)
    }

    /// Applies incremental patches (or additions) from `TodoWrite` onto the current list.
    pub fn apply_tool_updates(&self, patches: Vec<TodoPatch>) -> Result<Vec<TodoItem>, ToolError> {
        if patches.is_empty() {
            return Err(ToolError::failed_with(
                "updates array is empty",
                "Provide at least one item in `updates` or pass `todos` to replace the list.",
            ));
        }

        let updated = {
            let mut state = self.state.lock().unwrap();
            let mut next = state.items.clone();
            // Track deletions separately so explicit indices in the same batch remain stable.
            let mut removed = vec![false; next.len()];

            for patch in patches {
                let target = resolve_patch_target(&next, &removed, &patch)?;
                match target {
                    Some(idx) => {
                        if patch.remove {
                            removed[idx] = true;
                            continue;
                        }
                        if let Some(content) = patch.content {
                            let trimmed = content.trim();
                            if trimmed.is_empty() {
                                return Err(ToolError::failed_with(
                                    "task content cannot be empty",
                                    "Every task needs non-empty `content`.",
                                ));
                            }
                            next[idx].content = trimmed.to_string();
                        }
                        if let Some(status) = patch.status {
                            next[idx].status = status;
                        }
                    }
                    None => {
                        if patch.remove {
                            return Err(ToolError::failed_with(
                                "cannot remove without `index` or `match`",
                                "Provide `index` or `match` to remove an existing task.",
                            ));
                        }
                        let content = patch
                            .content
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| {
                                ToolError::failed_with(
                                    "new task requires non-empty `content`",
                                    "When adding a new task via `updates`, provide `content`.",
                                )
                            })?;
                        next.push(TodoItem {
                            content: content.to_string(),
                            status: patch.status.unwrap_or(TodoStatus::Pending),
                        });
                        removed.push(false);
                    }
                }
            }

            let final_items: Vec<TodoItem> = next
                .into_iter()
                .zip(removed)
                .filter_map(|(item, drop)| (!drop).then_some(item))
                .collect();

            let items = normalize_tool_items(final_items)?;
            state.items = items.clone();
            // Preserve `pending_model_note` if the human edited todos concurrently
            // so the model still learns about the human's changes.
            items
        };
        self.events.emit(AgentEvent::TodosUpdated {
            items: updated.clone(),
        });
        Ok(updated)
    }

    fn commit_from_tool(&self, items: Vec<TodoItem>) -> Result<Vec<TodoItem>, ToolError> {
        {
            let mut state = self.state.lock().unwrap();
            if state.pending_model_note {
                let summary = format_summary(&state.items);
                state.pending_model_note = false;
                return Err(ToolError::failed_with(
                    "the user edited the task list while this call was running",
                    format!(
                        "The user modified the task list concurrently. Reconcile with their latest list before replacing it:\n{summary}"
                    ),
                ));
            }
            state.items = items.clone();
        }
        self.events.emit(AgentEvent::TodosUpdated {
            items: items.clone(),
        });
        Ok(items)
    }

    /// Applies an interactive task list edit from the human UI and marks the
    /// change to be synced into the model context on the next request.
    pub fn apply_human_update(&self, raw: Vec<TodoItem>) -> Result<Vec<TodoItem>, &'static str> {
        let mut items = Vec::with_capacity(raw.len());
        for item in raw {
            let trimmed = item.content.trim();
            if trimmed.is_empty() {
                return Err("task content cannot be empty");
            }
            items.push(TodoItem {
                content: trimmed.to_string(),
                status: item.status,
            });
        }

        let in_progress = items
            .iter()
            .filter(|i| i.status == TodoStatus::InProgress)
            .count();
        if in_progress > 1 {
            return Err("at most one task may be in status inProgress");
        }

        {
            let mut state = self.state.lock().unwrap();
            if state.items == items {
                return Ok(items);
            }
            state.items = items.clone();
            state.pending_model_note = true;
        }
        self.events.emit(AgentEvent::TodosUpdated {
            items: items.clone(),
        });
        Ok(items)
    }

    pub fn clear_pending_note(&self) {
        self.state.lock().unwrap().pending_model_note = false;
    }

    /// Produces a user-message note when the human changed task states since
    /// the model last saw them. Delivered into the model's next message.
    pub fn take_model_note(&self) -> Option<ContentBlock> {
        let items = {
            let mut state = self.state.lock().unwrap();
            if !state.pending_model_note {
                return None;
            }
            state.pending_model_note = false;
            state.items.clone()
        };

        let text = if items.is_empty() {
            "[Task list updated by the user]\nThe task list was cleared.".to_string()
        } else {
            format!(
                "[Task list updated by the user]\n{}\nRespect these updated task states going forward.",
                format_summary(&items)
            )
        };
        Some(ContentBlock::Text { text })
    }
}

/// Renders the task list in a compact, deterministic plain-text format for model context.
pub fn format_summary(items: &[TodoItem]) -> String {
    let done = items
        .iter()
        .filter(|i| i.status == TodoStatus::Completed)
        .count();
    let mut out = format!("Current tasks ({done} of {} completed):", items.len());
    for (idx, item) in items.iter().enumerate() {
        let status = match item.status {
            TodoStatus::Pending => "pending",
            TodoStatus::InProgress => "inProgress",
            TodoStatus::Completed => "completed",
        };
        out.push_str(&format!("\n{}. [{}] {}", idx + 1, status, item.content));
    }
    out
}

fn normalize_tool_items(raw: Vec<TodoItem>) -> Result<Vec<TodoItem>, ToolError> {
    let mut items = Vec::with_capacity(raw.len());
    for item in raw {
        let trimmed = item.content.trim();
        if trimmed.is_empty() {
            return Err(ToolError::failed_with(
                "task content cannot be empty",
                "Every task in `todos` needs non-empty `content`.",
            ));
        }
        items.push(TodoItem {
            content: trimmed.to_string(),
            status: item.status,
        });
    }

    let in_progress = items
        .iter()
        .filter(|i| i.status == TodoStatus::InProgress)
        .count();
    if in_progress > 1 {
        return Err(ToolError::failed(
            "at most one task may be in status inProgress",
        ));
    }
    Ok(items)
}

fn resolve_patch_target(
    items: &[TodoItem],
    removed: &[bool],
    patch: &TodoPatch,
) -> Result<Option<usize>, ToolError> {
    if let Some(index) = patch.index {
        if index >= items.len() || removed[index] {
            return Err(ToolError::failed_with(
                format!("task index {index} is out of range"),
                format!(
                    "Task index {index} does not exist (current list has {} tasks).",
                    items.len()
                ),
            ));
        }
        return Ok(Some(index));
    }

    let Some(matcher) = patch
        .matcher
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };

    let needle = matcher.to_lowercase();
    let exact: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(i, item)| !removed[*i] && item.content.trim().to_lowercase() == needle)
        .map(|(i, _)| i)
        .collect();
    if exact.len() == 1 {
        return Ok(Some(exact[0]));
    }

    let partial: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(i, item)| !removed[*i] && item.content.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    match partial.len() {
        1 => Ok(Some(partial[0])),
        0 => Err(ToolError::failed_with(
            format!("no task matching `{matcher}`"),
            format!("No task matched `{matcher}`. Check the current task list or pass `todos`."),
        )),
        _ => Err(ToolError::failed_with(
            format!("multiple tasks match `{matcher}`"),
            format!("Multiple tasks matched `{matcher}`; use `index` or a more specific `match`."),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast;

    fn store() -> (TodoStore, broadcast::Receiver<AgentEvent>) {
        let (tx, rx) = broadcast::channel(16);
        (TodoStore::new(EventSink::new(tx)), rx)
    }

    #[test]
    fn incremental_updates_patch_and_append_tasks() {
        let (store, mut rx) = store();
        store
            .apply_tool_replace(vec![
                TodoItem {
                    content: "Read spec".into(),
                    status: TodoStatus::InProgress,
                },
                TodoItem {
                    content: "Write tests".into(),
                    status: TodoStatus::Pending,
                },
            ])
            .unwrap();
        let _ = rx.try_recv().unwrap();

        let updated = store
            .apply_tool_updates(vec![
                TodoPatch {
                    index: Some(0),
                    matcher: None,
                    content: None,
                    status: Some(TodoStatus::Completed),
                    remove: false,
                },
                TodoPatch {
                    index: None,
                    matcher: Some("write tests".into()),
                    content: None,
                    status: Some(TodoStatus::InProgress),
                    remove: false,
                },
                TodoPatch {
                    index: None,
                    matcher: None,
                    content: Some("Verify build".into()),
                    status: None,
                    remove: false,
                },
            ])
            .unwrap();

        assert_eq!(updated.len(), 3);
        assert_eq!(updated[0].status, TodoStatus::Completed);
        assert_eq!(updated[1].status, TodoStatus::InProgress);
        assert_eq!(updated[2].content, "Verify build");
        assert_eq!(updated[2].status, TodoStatus::Pending);
        assert!(matches!(
            rx.try_recv().unwrap(),
            AgentEvent::TodosUpdated { .. }
        ));
    }

    #[test]
    fn human_update_produces_model_sync_note_once() {
        let (store, _rx) = store();
        store
            .apply_human_update(vec![
                TodoItem {
                    content: "Step one".into(),
                    status: TodoStatus::Completed,
                },
                TodoItem {
                    content: "Step two".into(),
                    status: TodoStatus::InProgress,
                },
            ])
            .unwrap();

        let note = store.take_model_note().expect("sync note expected");
        let ContentBlock::Text { text } = note else {
            panic!("expected text block");
        };
        assert!(text.contains("[Task list updated by the user]"));
        assert!(text.contains("1. [completed] Step one"));
        assert!(text.contains("2. [inProgress] Step two"));
        assert!(
            store.take_model_note().is_none(),
            "sync note should only be delivered once"
        );
    }

    #[test]
    fn human_update_rejects_two_in_progress_items() {
        let (store, _rx) = store();
        let err = store
            .apply_human_update(vec![
                TodoItem {
                    content: "A".into(),
                    status: TodoStatus::InProgress,
                },
                TodoItem {
                    content: "B".into(),
                    status: TodoStatus::InProgress,
                },
            ])
            .unwrap_err();
        assert!(err.contains("at most one"));
    }
}
