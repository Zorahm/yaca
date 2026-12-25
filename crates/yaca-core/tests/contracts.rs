//! End-to-end tests for task contracts: write-scope & `never` enforcement,
//! mechanical `done_when` verification gates, retry-cap escalation, and
//! session resume persistence.

mod common;

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use yaca_core::contract::{ContractCheck, ContractCheckStatus, TaskContract};
use yaca_core::event::{AgentEvent, StopReason};
use yaca_core::message::ContentBlock;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{Command, Mode, SessionConfig};

use common::{ask, calls, is_turn_over, session, until, until_within, TempProject};

fn file_exists_cmd(name: &str) -> String {
    if cfg!(windows) {
        format!(
            "if (Test-Path '{name}') {{ exit 0 }} else {{ Write-Output 'missing {name}'; exit 1 }}"
        )
    } else {
        format!("test -f '{name}' || {{ echo 'missing {name}'; exit 1; }}")
    }
}

fn always_fail_cmd() -> String {
    if cfg!(windows) {
        "Write-Output 'check still red'; exit 1".to_string()
    } else {
        "echo 'check still red'; exit 1".to_string()
    }
}

#[tokio::test]
async fn scope_and_never_block_writes_even_under_bypass_and_allow_in_scope() {
    let dir = TempProject::new();
    std::fs::create_dir_all(dir.path().join("src/api")).unwrap();
    std::fs::create_dir_all(dir.path().join("src/auth")).unwrap();

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[
            (
                "c_never",
                "Write",
                json!({ "path": "src/auth/token.rs", "content": "hacked" }),
            ),
            (
                "c_outside",
                "Write",
                json!({ "path": "README.md", "content": "touched" }),
            ),
            (
                "c_ok",
                "Write",
                json!({ "path": "src/api/v2.rs", "content": "pub fn v2() {}\n" }),
            ),
        ])),
        Turn::Events(script_text("Done within scope.")),
    ]));

    let handle = session(&dir, provider.clone(), Mode::Auto);
    let mut rx = handle.subscribe();

    // Even bypass must never circumvent contract walls.
    handle.send(Command::SetBypass { on: true }).await.unwrap();
    handle
        .send(Command::SetContract {
            contract: Some(TaskContract {
                goal: "Add v2 route".into(),
                scope: vec!["src/api/**".into()],
                never: vec!["src/auth/**".into()],
                ..Default::default()
            }),
        })
        .await
        .unwrap();
    until(&mut rx, |e| matches!(e, AgentEvent::ContractUpdated { .. })).await;

    ask(&handle, "implement v2").await;
    let events = until(&mut rx, is_turn_over).await;

    let rejected: Vec<(&str, &str)> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolCallRejected { call_id, reason } => {
                Some((call_id.0.as_str(), reason.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(rejected.len(), 2, "expected 2 rejected calls: {rejected:?}");
    assert!(rejected
        .iter()
        .any(|(id, r)| *id == "c_never" && r.contains("never")));
    assert!(rejected
        .iter()
        .any(|(id, r)| *id == "c_outside" && r.contains("scope")));

    assert!(!dir.path().join("src/auth/token.rs").exists());
    assert!(!dir.path().join("README.md").exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/api/v2.rs")).unwrap(),
        "pub fn v2() {}\n"
    );

    // The contract note must have been delivered to the model.
    let requests = provider.seen.lock().unwrap();
    let first_texts: Vec<&str> = requests[0]
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        first_texts
            .iter()
            .any(|t| t.contains("[Task contract set by the user]") && t.contains("src/api/**")),
        "missing contract note in model request: {first_texts:?}"
    );
}

#[tokio::test]
async fn done_when_gate_returns_model_until_check_passes() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        // First attempt: model claims done without creating `done.txt`.
        Turn::Events(script_text("All done!")),
        // Gate rejects -> model creates `done.txt`.
        Turn::Events(calls(&[(
            "c_write",
            "Write",
            json!({ "path": "done.txt", "content": "ok\n" }),
        )])),
        // Second finish: gate now passes.
        Turn::Events(script_text("Created done.txt and verified.")),
    ]));

    let handle = session(&dir, provider.clone(), Mode::Auto);
    let mut rx = handle.subscribe();

    handle
        .send(Command::SetContract {
            contract: Some(TaskContract {
                goal: "Produce done.txt".into(),
                checks: vec![ContractCheck {
                    command: file_exists_cmd("done.txt"),
                    cwd: None,
                    timeout_secs: Some(30),
                }],
                ..Default::default()
            }),
        })
        .await
        .unwrap();
    until(&mut rx, |e| matches!(e, AgentEvent::ContractUpdated { .. })).await;

    ask(&handle, "create done.txt").await;
    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;

    // Last ContractUpdated snapshot must show Passed.
    let last_contract = events
        .iter()
        .rev()
        .find_map(|e| match e {
            AgentEvent::ContractUpdated { contract } => contract.as_ref(),
            _ => None,
        })
        .expect("expected ContractUpdated from gate");
    assert_eq!(last_contract.results.len(), 1);
    assert_eq!(last_contract.results[0].status, ContractCheckStatus::Passed);

    let finish = events.iter().find_map(|e| match e {
        AgentEvent::TurnFinished { stop_reason, .. } => Some(*stop_reason),
        _ => None,
    });
    assert_eq!(finish, Some(StopReason::EndTurn));
    assert!(dir.path().join("done.txt").exists());

    // Confirm the model received the failing gate feedback before its second step.
    let requests = provider.seen.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let second_texts: Vec<&str> = requests[1]
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        second_texts
            .iter()
            .any(|t| t.contains("[Contract done_when gate]") && t.contains("missing done.txt")),
        "expected failing gate message in second request: {second_texts:?}"
    );
}

#[tokio::test]
async fn done_when_gate_escalates_after_retry_cap() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(script_text("Try 1")),
        Turn::Events(script_text("Try 2")),
        Turn::Events(script_text("Try 3")),
        Turn::Events(script_text("Try 4")),
    ]));

    let handle = session(&dir, provider.clone(), Mode::Auto);
    let mut rx = handle.subscribe();

    handle
        .send(Command::SetContract {
            contract: Some(TaskContract {
                goal: "Impossible check".into(),
                checks: vec![ContractCheck {
                    command: always_fail_cmd(),
                    cwd: None,
                    timeout_secs: Some(30),
                }],
                ..Default::default()
            }),
        })
        .await
        .unwrap();
    until(&mut rx, |e| matches!(e, AgentEvent::ContractUpdated { .. })).await;

    ask(&handle, "do it").await;
    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;

    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentEvent::Error { code, .. } if code == "contract_gate_failed"
        )),
        "expected contract_gate_failed error: {events:?}"
    );
    let finish = events.iter().find_map(|e| match e {
        AgentEvent::TurnFinished { stop_reason, .. } => Some(*stop_reason),
        _ => None,
    });
    assert_eq!(finish, Some(StopReason::Failed));
}

#[tokio::test]
async fn contract_survives_session_resume_and_can_be_cleared() {
    let dir = TempProject::new();
    let provider1 = Arc::new(MockProvider::new(vec![Turn::Events(script_text(
        "Acknowledged.",
    ))]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.journal = Some(dir.chats());
    let handle1 = yaca_core::spawn(cfg, provider1).unwrap();
    let session_id = handle1.id().clone();
    let mut rx1 = handle1.subscribe();

    handle1
        .send(Command::SetContract {
            contract: Some(TaskContract {
                goal: "Only edit src/**".into(),
                scope: vec!["src/**".into()],
                ..Default::default()
            }),
        })
        .await
        .unwrap();
    until(&mut rx1, |e| matches!(e, AgentEvent::ContractUpdated { .. })).await;
    ask(&handle1, "hello").await;
    until(&mut rx1, is_turn_over).await;
    drop(handle1);

    // Resume the session: the contract must still reject out-of-scope writes.
    let provider2 = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "c_blocked",
            "Write",
            json!({ "path": "outside.txt", "content": "nope" }),
        )])),
        Turn::Events(script_text("Blocked as expected.")),
        Turn::Events(calls(&[(
            "c_allowed",
            "Write",
            json!({ "path": "outside.txt", "content": "now ok" }),
        )])),
        Turn::Events(script_text("Written after clearing contract.")),
    ]));
    let mut cfg2 = SessionConfig::new(dir.path());
    cfg2.mode = Mode::Auto;
    cfg2.journal = Some(dir.chats());
    cfg2.resume = Some(session_id);
    let handle2 = yaca_core::spawn(cfg2, provider2).unwrap();
    let mut rx2 = handle2.subscribe();

    ask(&handle2, "try outside").await;
    let events = until(&mut rx2, is_turn_over).await;
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolCallRejected { call_id, .. } if call_id.0 == "c_blocked")));
    assert!(!dir.path().join("outside.txt").exists());

    // Clear the contract -> now outside.txt succeeds.
    handle2
        .send(Command::SetContract { contract: None })
        .await
        .unwrap();
    until(&mut rx2, |e| {
        matches!(e, AgentEvent::ContractUpdated { contract: None })
    })
    .await;

    ask(&handle2, "try outside again").await;
    until(&mut rx2, is_turn_over).await;
    assert_eq!(
        std::fs::read_to_string(dir.path().join("outside.txt")).unwrap(),
        "now ok"
    );
}
