//! End-to-end tests of `TodoWrite`, interactive UI todo updates, and model
//! context synchronization (including session resume).

mod common;

use std::sync::Arc;

use serde_json::json;
use yaca_core::event::{AgentEvent, TodoItem, TodoStatus};
use yaca_core::message::ContentBlock;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{Command, Mode, SessionConfig};

use common::{ask, calls, is_turn_over, session, until, TempProject};

#[tokio::test]
async fn human_todo_update_emits_event_and_syncs_into_next_model_turn() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "TodoWrite",
            json!({ "todos": [
                { "content": "Read code", "status": "inProgress" },
                { "content": "Edit code", "status": "pending" },
            ]}),
        )])),
        Turn::Events(script_text("Initial list written.")),
        Turn::Events(script_text("Continuing with updated list.")),
    ]));
    let handle = session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "plan the steps").await;
    until(&mut rx, is_turn_over).await;

    handle
        .send(Command::UpdateTodos {
            items: vec![
                TodoItem {
                    content: "Read code".into(),
                    status: TodoStatus::Completed,
                },
                TodoItem {
                    content: "Edit code".into(),
                    status: TodoStatus::InProgress,
                },
            ],
        })
        .await
        .unwrap();

    let seen = until(&mut rx, |e| matches!(e, AgentEvent::TodosUpdated { .. })).await;
    let updated = seen
        .iter()
        .find_map(|e| match e {
            AgentEvent::TodosUpdated { items } => Some(items),
            _ => None,
        })
        .unwrap();
    assert_eq!(updated[0].status, TodoStatus::Completed);
    assert_eq!(updated[1].status, TodoStatus::InProgress);

    ask(&handle, "go ahead").await;
    until(&mut rx, is_turn_over).await;

    let requests = provider.seen.lock().unwrap();
    let last_request = requests.last().unwrap();
    let texts: Vec<&str> = last_request
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("[Task list updated by the user]") && t.contains("[inProgress] Edit code")),
        "model request did not include user todo sync note: {texts:?}"
    );
}

#[tokio::test]
async fn resumed_session_restores_todos_for_incremental_updates() {
    let dir = TempProject::new();
    let provider1 = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "TodoWrite",
            json!({ "todos": [
                { "content": "Step A", "status": "inProgress" },
                { "content": "Step B", "status": "pending" },
            ]}),
        )])),
        Turn::Events(script_text("Started.")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Manual;
    cfg.journal = Some(dir.chats());
    let handle1 = yaca_core::spawn(cfg, provider1).unwrap();
    let session_id = handle1.id().clone();
    let mut rx1 = handle1.subscribe();

    ask(&handle1, "start").await;
    until(&mut rx1, is_turn_over).await;
    drop(handle1);

    let provider2 = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t2",
            "TodoWrite",
            json!({ "updates": [
                { "index": 0, "status": "completed" },
                { "index": 1, "status": "inProgress" },
            ]}),
        )])),
        Turn::Events(script_text("Finished step A, moved to B.")),
    ]));
    let mut cfg2 = SessionConfig::new(dir.path());
    cfg2.mode = Mode::Manual;
    cfg2.journal = Some(dir.chats());
    cfg2.resume_session(session_id);
    let handle2 = yaca_core::spawn(cfg2, provider2).unwrap();
    let mut rx2 = handle2.subscribe();

    ask(&handle2, "continue").await;
    let events = until(&mut rx2, is_turn_over).await;
    let todos = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::TodosUpdated { items } => Some(items),
            _ => None,
        })
        .expect("resumed incremental TodoWrite should emit TodosUpdated");
    assert_eq!(todos[0].status, TodoStatus::Completed);
    assert_eq!(todos[1].status, TodoStatus::InProgress);
}
