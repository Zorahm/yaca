//! End-to-end tests for deferred tool loading (`ToolSearch`), external paths
//! in `Profile::Code`, optional checkpoints, and headless resilience.

mod common;

use std::sync::Arc;

use serde_json::json;
use yaca_core::event::{AgentEvent, StopReason};
use yaca_core::message::ContentBlock;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::provider::{BlockKind, ProviderEvent};
use yaca_core::{Command, Mode, SessionConfig};

use common::{ask, calls, is_turn_over, until, TempProject};

fn thinking_only(stop: StopReason) -> Vec<ProviderEvent> {
    vec![
        ProviderEvent::BlockStart {
            index: 0,
            kind: BlockKind::Thinking,
        },
        ProviderEvent::ThinkingDelta {
            index: 0,
            text: "thinking through next step".into(),
        },
        ProviderEvent::BlockStop { index: 0 },
        ProviderEvent::MessageDelta {
            stop_reason: Some(stop),
            usage: Default::default(),
        },
        ProviderEvent::MessageStop,
    ]
}

#[tokio::test]
async fn deferred_tools_load_on_demand_and_append_without_reordering_core_prefix() {
    let dir = TempProject::new();
    dir.write("junk.txt", "bye\n");

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "s1",
            "ToolSearch",
            json!({ "query": "select:Delete" }),
        )])),
        Turn::Events(calls(&[("d1", "Delete", json!({ "path": "junk.txt" }))])),
        Turn::Events(script_text("Deleted.")),
    ]));
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.journal = None;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    ask(&handle, "delete junk.txt").await;
    until(&mut rx, is_turn_over).await;

    let (seen0, seen1, seen_len) = {
        let seen = provider.seen.lock().unwrap();
        (seen[0].clone(), seen[1].clone(), seen.len())
    };
    assert_eq!(seen_len, 3);

    let names0: Vec<&str> = seen0.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names0,
        vec!["Bash", "Edit", "Glob", "Grep", "Read", "Write", "ToolSearch"]
    );
    assert!(seen0.tools.last().unwrap().description.contains("- Delete:"));

    // After ToolSearch loads `Delete`, it is appended after the unchanged core prefix.
    let names1: Vec<&str> = seen1.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names1,
        vec![
            "Bash",
            "Edit",
            "Glob",
            "Grep",
            "Read",
            "Write",
            "ToolSearch",
            "Delete",
        ]
    );
    assert_eq!(
        seen0.tools,
        seen1.tools[..seen0.tools.len()],
        "core prefix + ToolSearch schema must remain byte-identical for prefix caching"
    );

    let (search_text, search_err) = seen1
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|b| match b {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } if tool_use_id == "s1" => Some((content.clone(), *is_error)),
            _ => None,
        })
        .expect("missing s1 result");
    assert!(!search_err, "{search_text}");
    assert!(search_text.contains("### Delete"), "{search_text}");
    assert!(!dir.path().join("junk.txt").exists());
}

#[tokio::test]
async fn eager_mode_sends_all_tools_without_tool_search() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::text("ok"));
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.defer_tools = false;
    cfg.journal = None;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    ask(&handle, "hello").await;
    until(&mut rx, is_turn_over).await;

    let names: Vec<String> = provider.seen.lock().unwrap()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert!(!names.contains(&"ToolSearch".to_string()));
    assert!(names.contains(&"Delete".to_string()));
    assert!(names.contains(&"WebFetch".to_string()));
}

#[tokio::test]
async fn external_files_and_secrets_work_under_bypass_without_checkpoints() {
    let project = TempProject::new();
    let external = TempProject::new();
    external.write("config.conf", "port=8080\n");
    external.write("server.key", "PRIVATE_KEY_DATA\n");
    let ext_root = external.path().to_string_lossy().replace('\\', "/");
    let ext_conf = format!("{ext_root}/config.conf");

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "g1",
            "Glob",
            json!({ "path": ext_root, "pattern": "**/*" }),
        )])),
        Turn::Events(calls(&[(
            "r1",
            "Read",
            json!({ "path": ext_conf }),
        )])),
        Turn::Events(calls(&[(
            "e1",
            "Edit",
            json!({ "path": ext_conf, "old_string": "8080", "new_string": "9090" }),
        )])),
        Turn::Events(script_text("Updated external config.")),
    ]));

    let mut cfg = SessionConfig::new(project.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    cfg.headless = true;
    cfg.journal = None;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    handle.send(Command::SetBypass { on: true }).await.unwrap();
    until(
        &mut rx,
        |e| matches!(e, AgentEvent::StateChanged { state } if state.bypass),
    )
    .await;

    ask(&handle, "update external config").await;
    let events = until(&mut rx, is_turn_over).await;

    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::PermissionRequested { .. })),
        "bypass skips non-invariant external path prompts"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::CheckpointCreated { .. })),
        "disabled checkpoints emit no snapshot events"
    );
    assert!(
        !project.path().join(".yaca/shadow").exists(),
        "disabled checkpoints must not create .yaca/shadow"
    );

    let (glob_text, glob_err) = {
        let seen = provider.seen.lock().unwrap();
        seen[1]
            .messages
            .iter()
            .flat_map(|m| &m.content)
            .find_map(|b| match b {
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } if tool_use_id == "g1" => Some((content.clone(), *is_error)),
                _ => None,
            })
            .expect("missing g1 result")
    };
    assert!(!glob_err, "{glob_text}");
    assert!(glob_text.contains("config.conf"), "{glob_text}");
    assert!(
        glob_text.contains("server.key"),
        "bypass Glob must not silently hide secret files: {glob_text}"
    );
    assert_eq!(
        std::fs::read_to_string(external.path().join("config.conf")).unwrap(),
        "port=9090\n"
    );
}

#[tokio::test]
async fn headless_mode_warns_on_repeat_and_nudges_silent_turns_and_resets_max_tokens() {
    let dir = TempProject::new();
    dir.write("a.rs", "fn main() {}\n");

    let provider = Arc::new(MockProvider::new(vec![
        // 3 identical reads trigger headless RepeatGuard warning (not cancel).
        Turn::Events(calls(&[("r1", "Read", json!({ "path": "a.rs" }))])),
        Turn::Events(calls(&[("r2", "Read", json!({ "path": "a.rs" }))])),
        Turn::Events(calls(&[("r3", "Read", json!({ "path": "a.rs" }))])),
        // Step hits MaxTokens without answer -> retried once.
        Turn::Events(thinking_only(StopReason::MaxTokens)),
        // Forward progress via a tool call resets the MaxTokens retry budget.
        Turn::Events(calls(&[("g1", "Glob", json!({ "pattern": "*.rs" }))])),
        // A second MaxTokens later in the same turn ALSO recovers!
        Turn::Events(thinking_only(StopReason::MaxTokens)),
        // A silent EndTurn in headless mode gets nudged once.
        Turn::Events(thinking_only(StopReason::EndTurn)),
        Turn::Events(script_text("Finished cleanly.")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    cfg.headless = true;
    cfg.journal = None;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    ask(&handle, "complete the task").await;
    let events = until(&mut rx, is_turn_over).await;

    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::QuestionAsked { .. })),
        "headless RepeatGuard must warn directly instead of emitting QuestionAsked"
    );
    assert!(matches!(
        events.last(),
        Some(AgentEvent::TurnFinished {
            stop_reason: StopReason::EndTurn,
            ..
        })
    ));

    let seen = provider.seen.lock().unwrap();
    assert_eq!(seen.len(), 8);
    let saw_loop_note = seen[3].messages.iter().any(|m| {
        m.content.iter().any(|b| {
            matches!(b, ContentBlock::Text { text } if text.contains("[loop check]"))
        })
    });
    assert!(saw_loop_note, "expected headless [loop check] note");
}
