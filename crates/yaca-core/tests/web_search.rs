//! End-to-end session tests for WebSearch integration:
//! - disabling `WebSearch` via config / `.yaca/settings.json` removes tool & prompt guidance;
//! - context budget protection trims older bulky tool outputs and gracefully switches
//!   to a final tool-less synthesis step with `AgentEvent::ContextBudgetReached`;
//! - mid-turn uncompactable context overflow recovers via emergency trim + synthesis;
//! - `maxToolIterations` settings alias and `webSearch` config validation.

mod common;

use std::sync::Arc;

use serde_json::json;
use yaca_core::error::ProviderError;
use yaca_core::event::{AgentEvent, StopReason};
use yaca_core::message::ContentBlock;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::provider::ProviderEvent;
use yaca_core::settings::{Settings, WebSearchSettings};
use yaca_core::usage::{ModelInfo, Pricing};
use yaca_core::{Mode, SessionConfig, SessionHandle};

use common::{ask, calls, is_turn_over, until, TempProject};

fn tiny_model(context_max: u32, max_output: u32) -> ModelInfo {
    ModelInfo {
        id: "tiny".into(),
        provider_id: String::new(),
        display_name: "tiny".into(),
        context_max,
        max_output,
        pricing: Pricing::default(),
        supports_effort: false,
        supports_thinking: false,
        context_source: yaca_core::usage::ContextSource::ProviderReported,
        supports_images: true,
        pricing_by_hand: false,
        by_hand: false,
        fetched: None,
        overrides: None,
        enabled: true,
        ..yaca_core::usage::unknown_model("tiny")
    }
}

fn spawn_tiny(
    dir: &TempProject,
    provider: Arc<MockProvider>,
    context_max: u32,
    max_output: u32,
    auto_compact: bool,
) -> SessionHandle {
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Manual;
    cfg.journal = None;
    cfg.auto_compact = auto_compact;
    cfg.model = "tiny".into();
    cfg.models = vec![tiny_model(context_max, max_output)];
    yaca_core::spawn(cfg, provider).unwrap()
}

#[tokio::test]
async fn disabling_web_search_removes_tool_and_prompt_guidance() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![Turn::Events(script_text("ok"))]));
    let mut cfg = SessionConfig::new(dir.path());
    cfg.journal = None;
    cfg.web_search_enabled = false;

    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();
    ask(&handle, "hello").await;
    until(&mut rx, is_turn_over).await;

    let seen = provider.seen.lock().unwrap();
    let names: Vec<&str> = seen[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(!names.contains(&"WebSearch"), "WebSearch should be disabled");
    assert!(names.contains(&"WebFetch"), "WebFetch should remain available");
    assert!(
        !seen[0].system.contains("WebSearch"),
        "prompt must not mention disabled WebSearch"
    );
}

#[tokio::test]
async fn enabled_web_search_includes_search_fetch_cite_guidance_in_system_prompt() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![Turn::Events(script_text("ok"))]));
    let mut cfg = SessionConfig::new(dir.path());
    cfg.journal = None;
    cfg.web_search_enabled = true;

    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();
    ask(&handle, "hello").await;
    until(&mut rx, is_turn_over).await;

    let seen = provider.seen.lock().unwrap();
    let names: Vec<&str> = seen[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"WebSearch"));
    assert!(names.contains(&"WebFetch"));
    assert!(seen[0].system.contains("first search with WebSearch"));
    assert!(seen[0].system.contains("WebFetch"));
    assert!(seen[0].system.contains("cite source URLs"));
}

#[tokio::test]
async fn context_budget_guard_trims_older_tool_results_and_runs_toolless_synthesis() {
    let dir = TempProject::new();
    // Each page is ~12k chars (~4k tokens): step 1 stays under 82% (7_380),
    // then step 2 pushes past 82% with fewer than 4 steps (so normal compaction
    // cannot run). The guard trims older tool output first and, because context
    // still exceeds 82%, emits `ContextBudgetReached` and runs final synthesis
    // without tools.
    let page1 = "Documentation paragraph about Rust async channels and Tokio.\n".repeat(200);
    let page2 = "Deep reference section explaining select! cancellation rules.\n".repeat(260);
    dir.write("page1.txt", &page1);
    dir.write("page2.txt", &page2);

    let mut step1 = calls(&[("r1", "Read", json!({ "path": "page1.txt" }))]);
    if let Some(ProviderEvent::MessageStart { usage, .. }) = step1.first_mut() {
        usage.input = 500;
    }
    let mut step2 = calls(&[("r2", "Read", json!({ "path": "page2.txt" }))]);
    if let Some(ProviderEvent::MessageStart { usage, .. }) = step2.first_mut() {
        usage.input = 6_500;
    }

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(step1),
        Turn::Events(step2),
        Turn::Events(script_text(
            "Synthesized final answer citing https://tokio.rs.",
        )),
    ]));

    let handle = spawn_tiny(&dir, provider.clone(), 10_000, 1_000, false);
    let mut rx = handle.subscribe();

    ask(&handle, "research rust async").await;
    let events = until(&mut rx, is_turn_over).await;

    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::ContextBudgetReached { .. })),
        "expected ContextBudgetReached event: {events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(e, AgentEvent::Error { .. })),
        "turn should finish cleanly without error: {events:?}"
    );
    assert!(matches!(
        events.last(),
        Some(AgentEvent::TurnFinished {
            stop_reason: StopReason::EndTurn,
            ..
        })
    ));

    let requests = provider.seen.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(
        !requests[1].tools.is_empty(),
        "step 2 should still run with tools enabled"
    );
    // Final synthesis request must have tools stripped and carry the synthesis note.
    assert!(
        requests[2].tools.is_empty(),
        "final synthesis request must disable tools"
    );
    let all_text: String = requests[2]
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            ContentBlock::ToolResult { content, .. } => Some(content.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("[Context budget reached]"),
        "missing synthesis note in final request"
    );
    assert!(
        all_text.contains("trimmed earlier tool result"),
        "older bulky tool output should have been trimmed"
    );
}

#[tokio::test]
async fn mid_turn_uncompactable_overflow_recovers_with_toolless_synthesis() {
    let dir = TempProject::new();
    let big = "Line of fetched page content.\n".repeat(120);
    dir.write("page.txt", &big);

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[("r1", "Read", json!({ "path": "page.txt" }))])),
        // Provider rejects step 2 as too long even though only 1 step has run.
        Turn::Fail(ProviderError::Http {
            status: 400,
            message: "prompt is too long: 11000 tokens > 10000 maximum".into(),
            retry_after_s: None,
        }),
        Turn::Events(script_text("Recovered answer with sources.")),
    ]));

    let handle = spawn_tiny(&dir, provider.clone(), 10_000, 1_000, true);
    let mut rx = handle.subscribe();

    ask(&handle, "summarize page").await;
    let events = until(&mut rx, is_turn_over).await;

    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::ContextBudgetReached { .. })));
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
    assert!(matches!(
        events.last(),
        Some(AgentEvent::TurnFinished {
            stop_reason: StopReason::EndTurn,
            ..
        })
    ));

    let requests = provider.seen.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].tools.is_empty());
}

#[test]
fn settings_parse_web_search_and_max_tool_iterations_alias() {
    let dir = TempProject::new();
    dir.write(
        ".yaca/settings.json",
        r#"{
            "maxToolIterations": 25,
            "webSearch": {
                "enabled": true,
                "timeoutSecs": 15,
                "engines": ["duckduckgo", "startpage", "wikipedia"],
                "maxPerHost": 3,
                "maxOutputChars": 8000
            }
        }"#,
    );

    let settings = Settings::load(dir.path()).unwrap();
    assert_eq!(settings.max_steps(), 25);
    assert_eq!(
        settings.web_search,
        Some(WebSearchSettings {
            enabled: true,
            timeout_secs: 15,
            engines: vec![
                "duckduckgo".into(),
                "startpage".into(),
                "wikipedia".into()
            ],
            max_per_host: 3,
            max_output_chars: 8000,
        })
    );
}
