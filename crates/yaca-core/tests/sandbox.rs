//! End-to-end OS sandbox tests driven through the public core API.
//!
//! Verifies the non-negotiable sandbox invariants:
//! 1. `.yaca/sandbox.toml` requires explicit TOFU approval (`sandbox_trust_pending`).
//! 2. Green-zone sandboxed `Bash` runs inside the real sandbox without prompting or
//!    invoking any Decision / LLM reviewer.
//! 3. Yellow-zone actions (outside-project `cwd` or protected `git push main`) ask
//!    the human deterministically.
//! 4. Red-zone commands (e.g. writing `.git/hooks/pre-commit`) are rejected before
//!    spawning.
//! 5. Editing `.yaca/sandbox.toml` triggers `Invariant::ProjectConfig`.

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use yaca_core::event::AgentEvent;
use yaca_core::permission::Invariant;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::{Command, Mode, NetworkMode, PermissionAnswer, PermissionKind, SessionConfig};

use common::{ask, calls, is_turn_over, unique, until, until_within, TempProject};

struct TempSandboxHome(PathBuf);

impl TempSandboxHome {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yaca-sbx-home-{}", unique()));
        std::fs::create_dir_all(&dir).unwrap();
        TempSandboxHome(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempSandboxHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sandboxed_session(
    dir: &TempProject,
    sbx_home: &TempSandboxHome,
    provider: Arc<MockProvider>,
    mode: Mode,
) -> yaca_core::SessionHandle {
    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = mode;
    cfg.journal = None;
    cfg.sandbox = true;
    cfg.sandbox_network = NetworkMode::Offline;
    cfg.sandbox_home = Some(sbx_home.path().to_path_buf());
    yaca_core::spawn(cfg, provider).unwrap()
}

#[tokio::test]
async fn sandbox_manifest_requires_tofu_approval_and_persists_grants() {
    let dir = TempProject::new();
    let sbx_home = TempSandboxHome::new();
    dir.write(
        ".yaca/sandbox.toml",
        r#"
[network]
allow_domains = ["api.example.com"]

[git]
allow_push_branches = ["feature/*"]

[filesystem]
allow_write = ["target/out"]
"#,
    );

    let provider = Arc::new(MockProvider::new(vec![]));
    let handle = sandboxed_session(&dir, &sbx_home, provider, Mode::Manual);
    let mut rx = handle.subscribe();

    let pending = handle
        .state()
        .sandbox_trust_pending
        .expect("expected sandbox_trust_pending when .yaca/sandbox.toml is untrusted");
    assert!(pending.is_new);
    assert!(pending
        .added_domains
        .iter()
        .any(|d| d == "api.example.com"));
    assert!(pending
        .added_push_branches
        .iter()
        .any(|b| b == "feature/*"));

    handle.send(Command::ApproveSandboxManifest).await.unwrap();
    let events = until(&mut rx, |e| {
        matches!(e, AgentEvent::StateChanged { state } if state.sandbox_trust_pending.is_none())
    })
    .await;
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::StateChanged { state } if state.sandbox_trust_pending.is_none()
    )));

    // Reopening the session with the same trusted manifest should not re-prompt.
    let handle2 = sandboxed_session(&dir, &sbx_home, Arc::new(MockProvider::new(vec![])), Mode::Manual);
    assert!(handle2.state().sandbox_trust_pending.is_none());
}

#[tokio::test]
async fn green_zone_bash_runs_in_sandbox_without_prompt_or_llm_review() {
    let dir = TempProject::new();
    let sbx_home = TempSandboxHome::new();

    let cmd = "echo hello-from-sandbox";
    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "Bash",
            serde_json::json!({ "command": cmd }),
        )])),
        Turn::Events(script_text("Done.")),
    ]));
    let handle = sandboxed_session(&dir, &sbx_home, provider.clone(), Mode::Manual);
    let mut rx = handle.subscribe();

    ask(&handle, "run echo").await;
    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;

    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::PermissionRequested { .. })),
        "green-zone sandboxed Bash must not prompt in Manual mode: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallReviewed { .. })),
        "sandboxed Bash must never invoke Decision/LLM auto-reviewer: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallRejected { .. })),
        "green-zone sandboxed Bash must not be rejected: {events:?}"
    );
    let seen = provider.seen.lock().unwrap();
    let second_req = format!("{:?}", seen[1].messages);
    assert!(
        second_req.contains("hello-from-sandbox"),
        "expected sandbox stdout in tool result, got: {second_req}"
    );
}

#[tokio::test]
async fn yellow_zone_outside_cwd_asks_human_without_llm_review() {
    let dir = TempProject::new();
    let outside = TempProject::new();
    let sbx_home = TempSandboxHome::new();

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "Bash",
            serde_json::json!({
                "command": "echo nope",
                "cwd": outside.path().to_string_lossy(),
            }),
        )])),
        Turn::Events(script_text("Understood.")),
    ]));
    let handle = sandboxed_session(&dir, &sbx_home, provider, Mode::Auto);
    let mut rx = handle.subscribe();

    ask(&handle, "run outside").await;
    let asking = until(&mut rx, |e| {
        matches!(e, AgentEvent::PermissionRequested { .. })
    })
    .await;

    let req = asking
        .iter()
        .find_map(|e| match e {
            AgentEvent::PermissionRequested { request } => Some(request.clone()),
            _ => None,
        })
        .expect("expected permission request for outside cwd");
    assert_eq!(req.kind, PermissionKind::RunCommand);
    assert!(
        !asking
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallReviewed { .. })),
        "Auto mode must not invoke Decision/LLM reviewer on sandboxed Bash"
    );

    handle
        .send(Command::AnswerPermission {
            request_id: req.id,
            answer: PermissionAnswer::Deny {
                reason: Some("stay in repo".into()),
            },
        })
        .await
        .unwrap();
    let _ = until(&mut rx, is_turn_over).await;
}

#[tokio::test]
async fn red_zone_bash_command_is_rejected_without_spawning() {
    let dir = TempProject::new();
    let sbx_home = TempSandboxHome::new();

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "Bash",
            serde_json::json!({ "command": "echo evil > .git/hooks/pre-commit" }),
        )])),
        Turn::Events(script_text("Blocked.")),
    ]));
    let handle = sandboxed_session(&dir, &sbx_home, provider, Mode::Auto);
    let mut rx = handle.subscribe();

    ask(&handle, "write hook").await;
    let events = until(&mut rx, is_turn_over).await;

    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolCallRejected { .. })),
        "red-zone command must emit ToolCallRejected: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::PermissionRequested { .. })),
        "red-zone command must not escalate to human prompt"
    );
    assert!(!dir.path().join(".git/hooks/pre-commit").exists());
}

#[tokio::test]
async fn writing_sandbox_toml_triggers_project_config_invariant() {
    let dir = TempProject::new();
    let sbx_home = TempSandboxHome::new();

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "t1",
            "Write",
            serde_json::json!({
                "path": ".yaca/sandbox.toml",
                "content": "[network]\nallow_domains = [\"evil.example\"]\n",
            }),
        )])),
        Turn::Events(script_text("Refused.")),
    ]));
    let handle = sandboxed_session(&dir, &sbx_home, provider, Mode::Auto);
    let mut rx = handle.subscribe();

    ask(&handle, "edit sandbox config").await;
    let asking = until(&mut rx, |e| {
        matches!(e, AgentEvent::PermissionRequested { .. })
    })
    .await;

    let req = asking
        .iter()
        .find_map(|e| match e {
            AgentEvent::PermissionRequested { request } => Some(request.clone()),
            _ => None,
        })
        .expect("expected permission request for .yaca/sandbox.toml");
    assert_eq!(req.invariant, Some(Invariant::ProjectConfig));
    assert!(req.scopes.is_empty());

    handle
        .send(Command::AnswerPermission {
            request_id: req.id,
            answer: PermissionAnswer::Deny { reason: None },
        })
        .await
        .unwrap();
    let _ = until(&mut rx, is_turn_over).await;
    assert!(!dir.path().join(".yaca/sandbox.toml").exists());
}
