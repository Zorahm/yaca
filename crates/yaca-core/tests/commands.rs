//! Commands end to end (§5.7, §6.5).
//!
//! Real processes, not a mock shell. A tool that lies about the operating
//! system is only caught by the operating system.

mod common;

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::broadcast::Receiver;
use yaca_core::event::AgentEvent;
use yaca_core::process::{ProcessId, ProcessState};
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{Command, Mode, PermissionAnswer, ScopeKey};

use common::{ask, calls, is_turn_over, session, until, until_within, TempProject};

/// The shell differs by platform, so the scripts the tests run do too. The same
/// two live in `tool/bash.rs`: a unit test and an integration test are separate
/// binaries, and Rust gives them no shared place below `tests/`.
fn two_bursts() -> &'static str {
    if cfg!(windows) {
        "echo one; Start-Sleep -Milliseconds 400; echo two"
    } else {
        "echo one; sleep 0.4; echo two"
    }
}

fn sleeps() -> &'static str {
    if cfg!(windows) {
        "Start-Sleep -Seconds 30"
    } else {
        "sleep 30"
    }
}

fn runs(id: &str, command: &str) -> Vec<yaca_core::provider::ProviderEvent> {
    calls(&[(
        id,
        "Bash",
        json!({ "command": command, "description": "Ran command" }),
    )])
}

fn background(id: &str, command: &str) -> Vec<yaca_core::provider::ProviderEvent> {
    calls(&[(
        id,
        "Bash",
        json!({
            "command": command,
            "background": true,
            "description": "Started process",
        }),
    )])
}

/// Answers the first permission request with `answer`, then collects the rest
/// of the turn. Every test here goes through §5.7: commands are asked about in
/// every trust mode.
async fn answer_and_finish(
    handle: &yaca_core::SessionHandle,
    rx: &mut Receiver<AgentEvent>,
    answer: PermissionAnswer,
) -> Vec<AgentEvent> {
    let asked = until(rx, |e| matches!(e, AgentEvent::PermissionRequested { .. })).await;
    let AgentEvent::PermissionRequested { request } = asked.last().unwrap() else {
        unreachable!("until() only returns on a match");
    };
    handle
        .send(Command::AnswerPermission {
            request_id: request.id.clone(),
            answer,
        })
        .await
        .unwrap();

    let mut all = asked;
    all.extend(until_within(rx, Duration::from_secs(30), is_turn_over).await);
    all
}

fn progress_chunks(events: &[AgentEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolCallProgress { chunk, .. } => Some(chunk.clone()),
            _ => None,
        })
        .collect()
}

fn panel(events: &[AgentEvent]) -> Vec<yaca_core::ProcessSummary> {
    events
        .iter()
        .rev()
        .find_map(|e| match e {
            AgentEvent::ProcessesUpdated { processes } => Some(processes.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn output_reaches_the_feed_before_the_command_ends() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(runs("c1", two_bursts())),
        Turn::Events(script_text("done")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "run command").await;
    let events = answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;

    let chunks = progress_chunks(&events);
    let first = chunks
        .iter()
        .position(|c| c.contains("one"))
        .unwrap_or_else(|| panic!("'one' did not arrive in feed: {chunks:?}"));
    let second = chunks
        .iter()
        .position(|c| c.contains("two"))
        .unwrap_or_else(|| panic!("'two' did not arrive in feed: {chunks:?}"));

    // The whole point of the design. Handed over in one piece after the command
    // finished, `one` and `two` would sit in the same chunk — which is exactly
    // what this forbids.
    assert!(first < second, "output arrived in one chunk: {chunks:?}");

    let names: Vec<_> = events.iter().map(AgentEvent::kind).collect();
    let finished = names
        .iter()
        .position(|n| *n == "toolCallFinished")
        .expect("tool did not finish");
    let last_progress = names
        .iter()
        .rposition(|n| *n == "toolCallProgress")
        .expect("no output");
    assert!(last_progress < finished, "{names:?}");
}

#[tokio::test]
async fn a_command_is_asked_about_even_in_auto() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(runs("c1", "echo hi > hi.txt")),
        Turn::Events(script_text("done")),
    ]));
    // §8: the Command row of the trust matrix says "ask" in every column.
    let handle = session(&dir, provider, Mode::Auto);
    let mut rx = handle.subscribe();

    ask(&handle, "say hello").await;
    let events = answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;

    let names: Vec<_> = events.iter().map(AgentEvent::kind).collect();
    assert!(names.contains(&"permissionRequested"), "{names:?}");
}

#[tokio::test]
async fn a_refused_command_never_runs() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(runs("c1", "echo x > marker.txt")),
        Turn::Events(script_text("understood")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "create file with command").await;
    let events = answer_and_finish(
        &handle,
        &mut rx,
        PermissionAnswer::Deny {
            reason: Some("no need".into()),
        },
    )
    .await;

    let names: Vec<_> = events.iter().map(AgentEvent::kind).collect();
    assert!(names.contains(&"toolCallDenied"), "{names:?}");
    // The question is asked before anything happens (§5.7), so nothing did.
    assert!(
        !dir.path().join("marker.txt").exists(),
        "denied command still ran"
    );
}

#[tokio::test]
async fn a_prefix_rule_covers_the_next_command_with_the_same_first_word() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(runs("c1", "mkdir first")),
        Turn::Events(runs("c2", "mkdir second")),
        Turn::Events(script_text("done")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "run both").await;
    let events = answer_and_finish(
        &handle,
        &mut rx,
        PermissionAnswer::AllowAlways {
            scope: ScopeKey::CommandPrefix {
                prefix: "mkdir".into(),
            },
        },
    )
    .await;

    let asked = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::PermissionRequested { .. }))
        .count();
    assert_eq!(asked, 1, "second `mkdir` should not ask again");
    // The second command ran under the rule, not just got past the question.
    assert!(dir.path().join("second").is_dir());
}

#[tokio::test]
async fn a_prefix_rule_does_not_cover_chained_or_redirected_commands() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(runs("c1", "mkdir first")),
        Turn::Events(runs("c2", "mkdir second; echo chained > chained.txt")),
        Turn::Events(script_text("done")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "run both").await;
    // Approve `mkdir` by prefix on the first call.
    let first = until(&mut rx, |e| {
        matches!(e, AgentEvent::PermissionRequested { .. })
    })
    .await;
    let AgentEvent::PermissionRequested { request } = first.last().unwrap() else {
        unreachable!();
    };
    handle
        .send(Command::AnswerPermission {
            request_id: request.id.clone(),
            answer: PermissionAnswer::AllowAlways {
                scope: ScopeKey::CommandPrefix {
                    prefix: "mkdir".into(),
                },
            },
        })
        .await
        .unwrap();

    // The second command chains a non-matching command and redirects output, so
    // the `mkdir` prefix rule must NOT silently allow it — a second prompt fires.
    let second = until(&mut rx, |e| {
        matches!(e, AgentEvent::PermissionRequested { .. })
    })
    .await;
    let AgentEvent::PermissionRequested { request: req2 } = second.last().unwrap() else {
        unreachable!();
    };
    handle
        .send(Command::AnswerPermission {
            request_id: req2.id.clone(),
            answer: PermissionAnswer::Deny {
                reason: Some("chained command refused".into()),
            },
        })
        .await
        .unwrap();

    let rest = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    let names: Vec<_> = rest.iter().map(AgentEvent::kind).collect();
    assert!(names.contains(&"toolCallDenied"), "{names:?}");
    assert!(!dir.path().join("chained.txt").exists());
}

#[tokio::test]
async fn a_non_zero_exit_is_a_failed_action() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(runs("c1", "echo broken; exit 3")),
        Turn::Events(script_text("I see")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "run tests").await;
    let events = answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;

    let failure = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::ToolCallFailed { message, .. } => Some(message.clone()),
            _ => None,
        })
        .expect("non-zero code should yield a failed action (§5.4)");
    // §5.5: the feed gets a line. The output already streamed into the row.
    assert!(failure.contains("code 3"), "{failure}");
    assert!(progress_chunks(&events)
        .iter()
        .any(|c| c.contains("broken")));
}

#[tokio::test]
async fn a_background_command_shows_up_in_the_panel_and_stops_from_it() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(background("c1", sleeps())),
        Turn::Events(script_text("started")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "start server").await;
    let events = answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;

    let rows = panel(&events);
    assert_eq!(rows.len(), 1, "process did not get into panel §6.5");
    assert_eq!(rows[0].state, ProcessState::Running);
    assert_eq!(rows[0].cwd, ".");
    assert!(rows[0].finished_at.is_none());
    let id = rows[0].id;

    handle.send(Command::StopProcess { id }).await.unwrap();
    let after = until_within(&mut rx, Duration::from_secs(20), |e| {
        matches!(e, AgentEvent::ProcessesUpdated { processes }
            if processes.iter().all(|p| p.state != ProcessState::Running))
    })
    .await;

    let rows = panel(&after);
    assert_eq!(rows[0].state, ProcessState::Stopped);
    assert!(rows[0].finished_at.is_some(), "runtime was not closed");
}

#[tokio::test]
async fn background_output_waits_for_the_row_to_be_selected() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(background("c1", two_bursts())),
        Turn::Events(script_text("started")),
    ]));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "start server").await;
    let events = answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;
    let id = panel(&events)[0].id;

    // Nobody is looking at the row yet, so nothing may reach the feed: a
    // chatty process would push real events out of the broadcast channel.
    let quiet = until_within(&mut rx, Duration::from_secs(20), |e| {
        matches!(e, AgentEvent::ProcessesUpdated { processes }
            if processes.iter().all(|p| p.state != ProcessState::Running))
    })
    .await;
    let leaked: Vec<_> = quiet
        .iter()
        .map(AgentEvent::kind)
        .filter(|n| n.starts_with("processOutput"))
        .collect();
    assert!(
        leaked.is_empty(),
        "output leaked without row selection: {leaked:?}"
    );

    // Selecting it hands over everything collected while nobody looked.
    handle
        .send(Command::WatchProcess { id: Some(id) })
        .await
        .unwrap();
    let shown = until(&mut rx, |e| {
        matches!(e, AgentEvent::ProcessOutputReset { .. })
    })
    .await;

    let AgentEvent::ProcessOutputReset {
        id: shown_id,
        text,
        dropped,
    } = shown.last().unwrap()
    else {
        unreachable!("until() only returns on a match");
    };
    assert_eq!(*shown_id, id);
    assert_eq!(*dropped, 0);
    assert!(text.contains("one") && text.contains("two"), "got: {text}");
}

#[tokio::test]
async fn watching_a_process_that_never_existed_says_nothing() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::text("doing nothing"));
    let handle = session(&dir, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    // Nothing to show and nothing to crash: an id from a stale panel is a
    // plausible thing for the interface to send after a restart.
    handle
        .send(Command::WatchProcess {
            id: Some(ProcessId(42)),
        })
        .await
        .unwrap();

    ask(&handle, "hello").await;
    let events = until(&mut rx, is_turn_over).await;
    let names: Vec<_> = events.iter().map(AgentEvent::kind).collect();
    assert!(
        !names.iter().any(|n| n.starts_with("processOutput")),
        "{names:?}"
    );
}

fn last_user_text(provider: &MockProvider, request: usize) -> String {
    let seen = provider.seen.lock().unwrap();
    let message = seen[request].messages.last().unwrap();
    message
        .content
        .iter()
        .filter_map(|b| match b {
            yaca_core::message::ContentBlock::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn a_background_command_wakes_an_idle_model_with_output() {
    let dir = TempProject::new();
    let command = if cfg!(windows) {
        "while (!(Test-Path release)) { Start-Sleep -Milliseconds 25 }; echo wake_output; exit 3"
    } else {
        "while [ ! -f release ]; do sleep 0.05; done; echo wake_output; exit 3"
    };
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(background("c1", command)),
        Turn::Events(script_text("started")),
        Turn::Events(script_text("I see the command result")),
    ]));
    let handle = session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();
    ask(&handle, "start server").await;
    answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;
    assert_eq!(provider.seen.lock().unwrap().len(), 2);
    dir.write("release", "ready");
    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnStarted { .. })));
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::UserMessage { .. } | AgentEvent::CheckpointCreating { .. }
    )));
    assert_eq!(provider.seen.lock().unwrap().len(), 3);
    let note = last_user_text(&provider, 2);
    assert!(note.contains("exit code 3"), "{note}");
    assert!(note.contains("wake_output"), "{note}");
}

#[tokio::test]
async fn the_model_stops_and_restarts_a_background_command_itself() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(background("c1", sleeps())),
        Turn::Events(calls(&[(
            "c2",
            "BashRestart",
            json!({ "id": 1, "description": "Restarted server" }),
        )])),
        Turn::Events(calls(&[(
            "c3",
            "BashKill",
            json!({ "id": 1, "description": "Stopped server" }),
        )])),
        Turn::Events(script_text("done")),
    ]));
    let handle = session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "start and restart").await;
    // One question, for the command that was started: neither BashRestart nor
    // BashKill asks anything.
    let events = answer_and_finish(&handle, &mut rx, PermissionAnswer::Allow).await;

    let asked = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::PermissionRequested { .. }))
        .count();
    assert_eq!(asked, 1);
    let failed = events
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolCallFailed { .. }));
    assert!(!failed, "{events:?}");

    let rows = panel(&events);
    assert_eq!(rows.len(), 1, "restart should not produce extra rows");
    assert_eq!(rows[0].state, ProcessState::Stopped);
    // Stopped by the model itself, so the turn ran to its end.
    assert!(matches!(
        events.last(),
        Some(AgentEvent::TurnFinished { .. })
    ));
}

fn pause() -> &'static str {
    if cfg!(windows) {
        "Start-Sleep -Milliseconds 1500"
    } else {
        "sleep 1.5"
    }
}

#[tokio::test]
async fn a_background_command_that_ends_mid_turn_is_reported_with_the_next_step() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(background("c1", "echo up& exit 3")),
        // The model goes on working while the command ends, in the same turn.
        Turn::Events(runs("c2", pause())),
        Turn::Events(script_text("I see")),
    ]));
    let handle = session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "start server and check").await;
    // Every command is asked about (§5.7): the two of this turn are allowed.
    loop {
        let seen = until_within(&mut rx, Duration::from_secs(60), |e| {
            matches!(e, AgentEvent::PermissionRequested { .. }) || is_turn_over(e)
        })
        .await;
        let Some(AgentEvent::PermissionRequested { request }) = seen.last() else {
            break;
        };
        handle
            .send(Command::AnswerPermission {
                request_id: request.id.clone(),
                answer: PermissionAnswer::Allow,
            })
            .await
            .unwrap();
    }

    // Three requests, and the third is the model's next step after the pause:
    // it is where it has to hear that the command it started has ended.
    assert_eq!(provider.seen.lock().unwrap().len(), 3);
    let note = last_user_text(&provider, 2);
    let dump = format!("{:#?}", provider.seen.lock().unwrap()[2].messages);
    assert!(note.contains("exit code 3"), "{dump}");
}
