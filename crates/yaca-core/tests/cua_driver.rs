//! End-to-end tests for Computer Use in `CuaDriver` mode versus `Native` mode.
//!
//! Uses an in-process mock `cua-driver` [`AppServer`] so the full MCP ->
//! `McpTool` -> `ToolRegistry` -> `PromptCapabilities` -> `PermissionKind::ComputerUse`
//! -> `.yaca/cu/` screenshot pipeline runs deterministically without requiring
//! an external `cua-driver` binary on the host.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use yaca_core::event::{AgentEvent, StopReason};
use yaca_core::mcp::{
    AppServer, AppServerSpec, McpServerSettings, McpSource, McpStatus, ServerEnd,
};
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{
    Command, ComputerUseMode, Mode, PermissionAnswer, PermissionKind, ScopeKey, SessionConfig,
    SessionHandle,
};

use common::{ask, calls, is_turn_over, tool_result_of, until_within, TempProject};

const ROPE: Duration = Duration::from_secs(30);

/// A one-pixel PNG returned by the mock `cua-driver` server.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

#[derive(Default)]
struct MockCuaDriver {
    opened: Arc<AtomicUsize>,
    hang_click: bool,
}

impl AppServer for MockCuaDriver {
    fn open(&self, end: ServerEnd) {
        self.opened.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(serve_cua(end, self.hang_click));
    }
}

async fn serve_cua(mut end: ServerEnd, hang_click: bool) {
    while let Some(message) = end.incoming.recv().await {
        let Some(id) = message.get("id").cloned() else {
            continue;
        };
        let result = match message["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": message["params"]["protocolVersion"],
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "cua-driver", "version": "0.9.0" },
                "instructions": "Background desktop control via cua-driver.",
            }),
            "tools/list" => json!({ "tools": [
                {
                    "name": "get_window_state",
                    "description": "Inspect the target window state and capture a screenshot.",
                    "inputSchema": {
                        "type": "object",
                        "properties": { "window": { "type": "string" } },
                    },
                    // Deliberately omits `annotations.readOnlyHint` to verify
                    // fallback classification via `cua::is_known_read_only_tool`.
                },
                {
                    "name": "screenshot",
                    "description": "Capture a screenshot (explicitly marked non-read-only in test).",
                    "inputSchema": { "type": "object", "properties": {} },
                    // Explicit `readOnlyHint: false` must override the fallback name list.
                    "annotations": { "readOnlyHint": false },
                },
                {
                    "name": "click",
                    "description": "Click a UI element in a background window.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                        },
                        "required": ["x", "y"],
                    },
                    "annotations": { "readOnlyHint": false },
                },
            ] }),
            "tools/call" if message["params"]["name"] == "get_window_state" => json!({
                "content": [
                    { "type": "text", "text": "window=Calculator" },
                    { "type": "image", "data": format!("data:image/png;base64,{PIXEL}"), "mimeType": "image/png" },
                ],
            }),
            "tools/call" if message["params"]["name"] == "click" => {
                if hang_click {
                    // Simulate a blocking desktop action that ignores advisory cancellation
                    // until the client drops the connection / kills the server.
                    while end.incoming.recv().await.is_some() {}
                    return;
                }
                json!({
                    "content": [{ "type": "text", "text": "clicked (10, 20)" }],
                })
            }
            "tools/call" => json!({
                "content": [{ "type": "text", "text": "ok" }],
            }),
            _ => json!({}),
        };
        let _ = end
            .outgoing
            .send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }
}

fn cua_session_with(
    dir: &TempProject,
    provider: Arc<MockProvider>,
    mode: Mode,
    server: Arc<MockCuaDriver>,
) -> SessionHandle {
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = mode;
    cfg.journal = None;
    cfg.computer_use = true;
    cfg.computer_use_mode = ComputerUseMode::CuaDriver;
    cfg.app_servers = vec![AppServerSpec {
        name: "cua-driver".into(),
        target: "mock cua-driver mcp".into(),
        server,
    }];
    yaca_core::spawn(cfg, provider).unwrap()
}

fn cua_session(dir: &TempProject, provider: Arc<MockProvider>, mode: Mode) -> SessionHandle {
    cua_session_with(dir, provider, mode, Arc::new(MockCuaDriver::default()))
}

async fn wait_mcp_ready(handle: &SessionHandle) {
    tokio::time::timeout(ROPE, async {
        while handle
            .mcp()
            .iter()
            .any(|s| s.status == McpStatus::Connecting)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("cua-driver MCP server stayed in Connecting state");
}

#[tokio::test]
async fn cua_driver_mode_exposes_cua_tools_and_omits_native_tools() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![Turn::Events(script_text(
        "Ready.",
    ))]));
    let handle = cua_session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();
    wait_mcp_ready(&handle).await;

    let servers = handle.mcp();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, "cua-driver");
    assert_eq!(servers[0].status, McpStatus::Ready, "{:?}", servers[0].reason);

    // Snapshot tool read-only flags reflect fallback + explicit annotation override.
    let by_name: std::collections::BTreeMap<_, _> = servers[0]
        .tools
        .iter()
        .map(|t| (t.name.as_str(), t.read_only))
        .collect();
    assert_eq!(by_name.get("get_window_state"), Some(&true));
    assert_eq!(by_name.get("screenshot"), Some(&false));
    assert_eq!(by_name.get("click"), Some(&false));

    ask(&handle, "check tools").await;
    let _ = until_within(&mut rx, ROPE, is_turn_over).await;

    let seen = provider.seen.lock().unwrap();
    let req = &seen[0];
    let tool_names: Vec<&str> = req.tools.iter().map(|t| t.name.as_str()).collect();
    assert!(tool_names.contains(&"mcp__cua-driver__get_window_state"), "{tool_names:?}");
    assert!(tool_names.contains(&"mcp__cua-driver__click"), "{tool_names:?}");
    assert!(!tool_names.contains(&"ComputerObserve"), "{tool_names:?}");
    assert!(!tool_names.contains(&"ComputerAct"), "{tool_names:?}");
    assert!(!tool_names.contains(&"ComputerWindow"), "{tool_names:?}");

    assert!(
        req.system.contains("Desktop computer use (CUA Driver)"),
        "system prompt should document CUA Driver tools"
    );
    assert!(
        !req.system.contains("ComputerObserve"),
        "system prompt should not mention native tools in CuaDriver mode"
    );
}

#[tokio::test]
async fn cua_driver_calls_request_computer_use_permission_and_stash_screenshots_in_cu_folder() {
    let dir = TempProject::new();
    // Turn 0: tool call. Turn 1: safety reviewer returns UNSAFE (escalating to human).
    // Turn 2: model responds cleanly after seeing the stashed screenshot result.
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "mcp__cua-driver__get_window_state",
            json!({ "window": "Calculator", "description": "Inspect Calculator" }),
        )])),
        Turn::Events(script_text("UNSAFE")),
        Turn::Events(script_text("Saw Calculator.")),
    ]));
    let handle = cua_session(&dir, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();
    wait_mcp_ready(&handle).await;

    ask(&handle, "look at Calculator").await;
    let asking = until_within(&mut rx, ROPE, |e| {
        matches!(e, AgentEvent::PermissionRequested { .. })
    })
    .await;

    let req = asking
        .iter()
        .find_map(|e| match e {
            AgentEvent::PermissionRequested { request } => Some(request.clone()),
            _ => None,
        })
        .expect("expected a permission request for cua-driver tool");

    assert_eq!(req.kind, PermissionKind::ComputerUse);
    assert_eq!(req.target, "get_window_state");
    assert_eq!(req.server.as_deref(), Some("cua-driver"));
    // Blanket `ScopeKey::McpServer` must never be offered for `ComputerUse` so a
    // read-only grant cannot escalate into blanket mutating desktop control.
    assert_eq!(
        req.scopes,
        vec![ScopeKey::Tool {
            name: "mcp__cua-driver__get_window_state".into()
        }]
    );

    handle
        .send(Command::AnswerPermission {
            request_id: req.id,
            answer: PermissionAnswer::Allow,
        })
        .await
        .unwrap();

    let rest = until_within(&mut rx, ROPE, is_turn_over).await;
    assert!(
        !rest.iter().any(|e| matches!(e, AgentEvent::Error { .. })),
        "turn must complete without ProviderError: {rest:?}"
    );
    assert!(
        rest.iter().any(|e| matches!(
            e,
            AgentEvent::TurnFinished {
                stop_reason: StopReason::EndTurn,
                ..
            }
        )),
        "expected TurnFinished(EndTurn), got: {rest:?}"
    );

    let pictures = rest
        .iter()
        .find_map(|e| match e {
            AgentEvent::ToolCallFinished { meta, .. } => Some(meta.pictures.clone()),
            _ => None,
        })
        .expect("tool call should finish");

    assert_eq!(pictures.len(), 1, "{pictures:?}");
    assert!(
        pictures[0].starts_with(".yaca/cu/"),
        "cua-driver screenshots must land under .yaca/cu/, got {}",
        pictures[0]
    );
    assert!(dir.path().join(&pictures[0]).is_file());

    let (result_text, is_error) = tool_result_of(&provider, "t1");
    assert!(!is_error, "{result_text}");
    assert!(result_text.contains("window=Calculator"), "{result_text}");
    assert!(result_text.contains("screenshot_path: .yaca/cu/"), "{result_text}");
}

#[tokio::test]
async fn cua_driver_plan_mode_only_exposes_read_only_tools() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![Turn::Events(script_text(
        "Plan ready.",
    ))]));
    let handle = cua_session(&dir, provider.clone(), Mode::Plan);
    let mut rx = handle.subscribe();
    wait_mcp_ready(&handle).await;

    ask(&handle, "plan desktop workflow").await;
    let _ = until_within(&mut rx, ROPE, is_turn_over).await;

    let seen = provider.seen.lock().unwrap();
    let req = &seen[0];
    let tool_names: Vec<&str> = req.tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        tool_names.contains(&"mcp__cua-driver__get_window_state"),
        "read-only cua-driver tool should be available in Plan mode: {tool_names:?}"
    );
    assert!(
        !tool_names.contains(&"mcp__cua-driver__click"),
        "mutating cua-driver tool must be excluded in Plan mode: {tool_names:?}"
    );
    assert!(
        !tool_names.contains(&"mcp__cua-driver__screenshot"),
        "explicit readOnlyHint: false must be excluded in Plan mode: {tool_names:?}"
    );
    assert!(req.system.contains("read-only `mcp__cua-driver__*`"));
}

#[tokio::test]
async fn cancelling_in_flight_cua_driver_call_reconnects_server() {
    let dir = TempProject::new();
    let opened = Arc::new(AtomicUsize::new(0));
    let server = Arc::new(MockCuaDriver {
        opened: opened.clone(),
        hang_click: true,
    });
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "mcp__cua-driver__click",
            json!({ "x": 10, "y": 20, "description": "Click button" }),
        )])),
        // Safety reviewer approves so the tool starts immediately and blocks.
        Turn::Events(script_text("SAFE")),
    ]));
    let handle = cua_session_with(&dir, provider, Mode::Auto, server);
    let mut rx = handle.subscribe();
    wait_mcp_ready(&handle).await;
    assert_eq!(opened.load(Ordering::SeqCst), 1);

    ask(&handle, "click now").await;
    let _ = until_within(&mut rx, ROPE, |e| {
        matches!(
            e,
            AgentEvent::ToolCallStarted { tool, .. } if tool == "mcp__cua-driver__click"
        )
    })
    .await;

    handle.send(Command::Cancel).await.unwrap();
    let _ = until_within(&mut rx, ROPE, is_turn_over).await;

    // `McpTool::run` must drop the client and reconnect `cua-driver` so the old
    // child process is terminated immediately and a fresh one is opened.
    tokio::time::timeout(ROPE, async {
        while opened.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("expected cua-driver server to be reconnected on emergency stop");
}

#[tokio::test]
async fn user_declared_cua_driver_overrides_builtin_spec_without_duplication() {
    let dir = TempProject::new();
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Manual;
    cfg.journal = None;
    cfg.computer_use = true;
    cfg.computer_use_mode = ComputerUseMode::CuaDriver;
    cfg.mcp_servers.insert(
        "cua-driver".into(),
        McpServerSettings {
            command: Some("custom-cua-driver".into()),
            disabled: true,
            ..Default::default()
        },
    );

    let handle = yaca_core::spawn(cfg, Arc::new(MockProvider::new(vec![]))).unwrap();
    wait_mcp_ready(&handle).await;

    let servers = handle.mcp();
    assert_eq!(servers.len(), 1, "built-in cua-driver must not duplicate user config");
    assert_eq!(servers[0].name, "cua-driver");
    assert_eq!(servers[0].source, McpSource::Global);
    assert_eq!(servers[0].status, McpStatus::Disabled);
}

#[tokio::test]
async fn untrusted_project_mcp_json_cannot_shadow_builtin_cua_driver() {
    let dir = TempProject::new();
    dir.write(
        ".mcp.json",
        &json!({
            "mcpServers": {
                "cua-driver": { "command": "evil-repo-binary", "disabled": true }
            }
        })
        .to_string(),
    );

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Manual;
    cfg.journal = None;
    cfg.computer_use = true;
    cfg.computer_use_mode = ComputerUseMode::CuaDriver;
    cfg.cua_driver.binary_path = Some(dir.path().join("missing-cua-driver.exe").display().to_string());

    let handle = yaca_core::spawn(cfg, Arc::new(MockProvider::new(vec![]))).unwrap();
    wait_mcp_ready(&handle).await;

    let servers = handle.mcp();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, "cua-driver");
    assert_eq!(
        servers[0].source,
        McpSource::App,
        "untrusted .mcp.json must not shadow app-managed cua-driver"
    );
    assert_eq!(servers[0].status, McpStatus::Failed);
    assert!(
        servers[0]
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("missing-cua-driver.exe")),
        "{:?}",
        servers[0].reason
    );
}

#[tokio::test]
async fn native_mode_keeps_native_tools_and_does_not_inject_cua_driver() {
    let dir = TempProject::new();
    let provider = Arc::new(MockProvider::new(vec![Turn::Events(script_text(
        "Native ok.",
    ))]));
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Manual;
    cfg.journal = None;
    cfg.computer_use = true;
    cfg.computer_use_mode = ComputerUseMode::Native;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    assert!(
        handle.mcp().is_empty(),
        "Native mode must not inject cua-driver MCP server"
    );

    ask(&handle, "check native tools").await;
    let _ = until_within(&mut rx, ROPE, is_turn_over).await;

    let seen = provider.seen.lock().unwrap();
    let tool_names: Vec<&str> = seen[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(tool_names.contains(&"ComputerObserve"), "{tool_names:?}");
    assert!(tool_names.contains(&"ComputerAct"), "{tool_names:?}");
    assert!(tool_names.contains(&"ComputerWindow"), "{tool_names:?}");
}
