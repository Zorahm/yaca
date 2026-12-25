//! End-to-end tests for Yaca Verify driven through the public surface
//! (`spawn`, `Command`, `AgentEvent`, `MockProvider`, and real local sockets /
//! Chromium CDP when available).

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use yaca_core::event::AgentEvent;
use yaca_core::provider::mock::{script_text, MockProvider, Turn};
use yaca_core::runtime_verify::cdp::discovery::discover_browser;
use yaca_core::runtime_verify::{
    VerifyDbDecision, VerifyPromptKind, VerifyPromptReply, VerifyStatus,
};
use yaca_core::{Command, Mode, SessionConfig};

use common::{calls, is_turn_over, until, until_within, TempProject};

async fn spawn_flaky_http_server(first_status: u16, second_status: u16, secret: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let hits = hits.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let n = hits.fetch_add(1, Ordering::Relaxed);
                let status = if n == 0 { first_status } else { second_status };
                let body = format!("{{\"ok\":{},\"leaked\":\"{secret}\"}}", status < 500);
                let resp = format!(
                    "HTTP/1.1 {status} Status\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

async fn spawn_always_status_server(status: u16) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let body = "{\"error\":\"boom\"}";
                let resp = format!(
                    "HTTP/1.1 {status} Err\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

async fn spawn_html_test_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let html = r#"<!doctype html>
<html>
<head><title>Verify Test App</title></head>
<body>
  <button id="btn" onclick="const el=document.createElement('div');el.setAttribute('role','alert');el.textContent='Clicked OK';document.body.appendChild(el);">Save</button>
  <img src="/missing-image.png" alt="broken" />
  <img src="https://example.invalid/tracker.png" alt="external" />
</body>
</html>"#;
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let html = html.to_string();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first = req.lines().next().unwrap_or("");
                let (status, ctype, body) = if first.contains("/missing-image.png") {
                    ("404 Not Found", "text/plain", "missing".to_string())
                } else {
                    ("200 OK", "text/html; charset=utf-8", html)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn multi_round_verify_and_fix_loop_passes_and_emits_report_before_turn_finished() {
    let dir = TempProject::new();
    let url = spawn_flaky_http_server(500, 200, "sk_live_none").await;
    dir.write(
        ".yaca/verify.toml",
        &format!("[verify]\nurl = \"{url}\"\nmax_rounds = 3\n"),
    );

    let provider = Arc::new(MockProvider::new(vec![
        // Round 1: probe endpoint -> 500
        Turn::Events(calls(&[(
            "v1",
            "verify_http",
            serde_json::json!({ "method": "GET", "url": format!("{url}/health") }),
        )])),
        Turn::Events(script_text("Initial check saw 500.")),
        // Round 2: re-probe endpoint -> 200
        Turn::Events(calls(&[(
            "v2",
            "verify_http",
            serde_json::json!({ "method": "GET", "url": format!("{url}/health") }),
        )])),
        Turn::Events(script_text("Fixed and verified.")),
        // Next normal turn should no longer expose verify_* tools
        Turn::Events(script_text("Normal turn.")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: Some("check health".into()),
            strict: false,
        })
        .await
        .unwrap();

    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    let report_pos = events
        .iter()
        .position(|e| matches!(e, AgentEvent::VerifyReportReady { .. }))
        .expect("expected VerifyReportReady");
    let finished_pos = events
        .iter()
        .position(|e| matches!(e, AgentEvent::TurnFinished { .. }))
        .expect("expected TurnFinished");
    assert!(
        report_pos < finished_pos,
        "VerifyReportReady must precede TurnFinished"
    );

    let report = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyReportReady { report } => Some(report.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(report.status, VerifyStatus::Passed);
    assert_eq!(report.rounds_used, 2);
    assert!(report.pr_markdown_summary.contains("**PASSED**"));

    // Subsequent normal turn must NOT advertise verify_* tools.
    handle
        .send(Command::SendMessage {
            text: "hi".into(),
            attachments: Vec::new(),
        })
        .await
        .unwrap();
    let _ = until(&mut rx, is_turn_over).await;
    let reqs = provider.seen.lock().unwrap();
    let last_req = reqs.last().unwrap();
    assert!(
        !last_req.tools.iter().any(|t| t.name == "verify_http"),
        "verify_http should be removed after Verify teardown"
    );
}

#[tokio::test]
async fn loop_breaker_returns_blocked_env_on_repeated_signature() {
    let dir = TempProject::new();
    let url = spawn_always_status_server(500).await;
    dir.write(
        ".yaca/verify.toml",
        &format!("[verify]\nurl = \"{url}\"\nmax_rounds = 4\n"),
    );

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[(
            "v1",
            "verify_http",
            serde_json::json!({ "method": "GET", "url": format!("{url}/boom") }),
        )])),
        Turn::Events(script_text("Round 1 failed.")),
        Turn::Events(calls(&[(
            "v2",
            "verify_http",
            serde_json::json!({ "method": "GET", "url": format!("{url}/boom") }),
        )])),
        Turn::Events(script_text("Round 2 failed identically.")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: None,
            strict: false,
        })
        .await
        .unwrap();
    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;

    let report = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyReportReady { report } => Some(report.clone()),
            _ => None,
        })
        .expect("expected report");
    assert_eq!(report.status, VerifyStatus::BlockedEnv);
    assert_eq!(report.rounds_used, 2);
}

#[tokio::test]
async fn remote_db_prompt_shadow_egress_blocking_and_secret_scrubbing() {
    let dir = TempProject::new();
    let secret = "sk_live_TopSecretVerifyValue99";
    dir.write(
        ".env",
        &format!(
            "DATABASE_URL=postgres://user:pw@prod.remote.example:5432/db\nSTRIPE_KEY={secret}\n"
        ),
    );
    let url = spawn_flaky_http_server(200, 200, secret).await;
    dir.write(
        ".yaca/verify.toml",
        &format!("[verify]\nurl = \"{url}\"\nmax_rounds = 1\n"),
    );

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[
            (
                "e1",
                "verify_http",
                serde_json::json!({ "method": "GET", "url": "https://api.stripe.com/v1/charges" }),
            ),
            (
                "e2",
                "verify_http",
                serde_json::json!({ "method": "GET", "url": format!("{url}/secret") }),
            ),
        ])),
        Turn::Events(script_text("Probed.")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: None,
            strict: false,
        })
        .await
        .unwrap();

    let prompt_events = until(&mut rx, |e| {
        matches!(e, AgentEvent::VerifyPromptRequested { .. })
    })
    .await;
    let req = prompt_events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyPromptRequested { request } => Some(request.clone()),
            _ => None,
        })
        .unwrap();
    assert!(matches!(req.kind, VerifyPromptKind::RemoteDbUri { .. }));

    handle
        .send(Command::ResolveVerifyPrompt {
            request_id: req.id,
            reply: VerifyPromptReply::RemoteDb {
                decision: VerifyDbDecision::Shadow,
            },
        })
        .await
        .unwrap();

    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    let report = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyReportReady { report } => Some(report.clone()),
            _ => None,
        })
        .expect("expected report");
    assert!(
        report.egress_blocked.iter().any(|h| h == "api.stripe.com"),
        "{:?}",
        report.egress_blocked
    );

    // Ensure the secret NEVER reached the LLM request history.
    let reqs_dbg = format!("{:?}", *provider.seen.lock().unwrap());
    assert!(!reqs_dbg.contains(secret), "secret leaked to LLM history");
    assert!(reqs_dbg.contains("[REDACTED]"));
}

#[tokio::test]
async fn remote_db_prompt_abort_stops_before_starting() {
    let dir = TempProject::new();
    dir.write(
        ".env",
        "DATABASE_URL=postgres://user:pw@prod.remote.example:5432/db\n",
    );
    let provider = Arc::new(MockProvider::new(vec![Turn::Events(script_text(
        "should never run",
    ))]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: None,
            strict: false,
        })
        .await
        .unwrap();

    let prompt_events = until(&mut rx, |e| {
        matches!(e, AgentEvent::VerifyPromptRequested { .. })
    })
    .await;
    let req = prompt_events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyPromptRequested { request } => Some(request.clone()),
            _ => None,
        })
        .unwrap();

    handle
        .send(Command::ResolveVerifyPrompt {
            request_id: req.id,
            reply: VerifyPromptReply::RemoteDb {
                decision: VerifyDbDecision::Abort,
            },
        })
        .await
        .unwrap();

    let events = until(&mut rx, |e| {
        matches!(e, AgentEvent::Error { code, .. } if code == "verify_start_failed")
    })
    .await;
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::Error { code, .. } if code == "verify_start_failed")));
    assert!(provider.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn abort_verify_tears_down_immediately() {
    let dir = TempProject::new();
    let (tx_gate, rx_gate) = tokio::sync::oneshot::channel::<()>();
    let _ = tx_gate; // dropped only after test
    drop(rx_gate);

    let provider = Arc::new(MockProvider::new(vec![Turn::Events(calls(&[(
        "w1",
        "verify_process",
        serde_json::json!({ "action": "status" }),
    )]))]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: None,
            strict: false,
        })
        .await
        .unwrap();
    let _ = until(&mut rx, |e| {
        matches!(e, AgentEvent::VerifyStatusChanged { active: true, .. })
    })
    .await;
    handle.send(Command::AbortVerify).await.unwrap();
    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    let report = events.iter().find_map(|e| match e {
        AgentEvent::VerifyReportReady { report } => Some(report.clone()),
        _ => None,
    });
    if let Some(r) = report {
        assert_eq!(r.status, VerifyStatus::Aborted);
    }
}

#[tokio::test]
async fn strict_mode_runs_readonly_verifier_subagent() {
    let dir = TempProject::new();
    let url = spawn_flaky_http_server(200, 200, "unused").await;
    dir.write(
        ".yaca/verify.toml",
        &format!("[verify]\nurl = \"{url}\"\nmax_rounds = 2\n"),
    );

    let provider = Arc::new(MockProvider::new(vec![
        // Lead agent completes round 1 with no failures
        Turn::Events(script_text("Lead finished checks.")),
        // Strict verifier subagent (fresh context)
        Turn::Events(script_text("VERDICT: PASS")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: None,
            strict: true,
        })
        .await
        .unwrap();

    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    let report = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyReportReady { report } => Some(report.clone()),
            _ => None,
        })
        .expect("expected report");
    assert_eq!(report.status, VerifyStatus::Passed);

    let reqs = provider.seen.lock().unwrap();
    assert!(reqs.len() >= 2, "expected lead + strict verifier requests");
    let verifier_tools: Vec<&str> = reqs[1].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(verifier_tools.contains(&"verify_http"), "{verifier_tools:?}");
    assert!(verifier_tools.contains(&"verify_browser"), "{verifier_tools:?}");
    for forbidden in ["Write", "Edit", "Delete", "Bash"] {
        assert!(
            !verifier_tools.contains(&forbidden),
            "strict verifier must not have `{forbidden}`: {verifier_tools:?}"
        );
    }
}

#[tokio::test]
async fn real_cdp_browser_smoke_test() {
    if discover_browser(None, None).is_none() {
        eprintln!("skipped: no system Chromium/Edge browser found");
        return;
    }

    let dir = TempProject::new();
    let url = spawn_html_test_server().await;
    dir.write(
        ".yaca/verify.toml",
        &format!("[verify]\nurl = \"{url}\"\nmax_rounds = 1\n"),
    );

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(calls(&[
            (
                "b1",
                "verify_browser",
                serde_json::json!({ "action": "open", "url": url }),
            ),
            (
                "b2",
                "verify_browser",
                serde_json::json!({ "action": "snapshot" }),
            ),
            (
                "b3",
                "verify_browser",
                serde_json::json!({ "action": "click", "ref": "e1" }),
            ),
            (
                "b4",
                "verify_browser",
                serde_json::json!({ "action": "screenshot", "screenshot_mode": "som" }),
            ),
            (
                "b5",
                "verify_browser",
                serde_json::json!({ "action": "audit" }),
            ),
        ])),
        Turn::Events(script_text("Browser checks completed.")),
    ]));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    let handle = yaca_core::spawn(cfg, provider.clone()).unwrap();
    let mut rx = handle.subscribe();

    handle
        .send(Command::StartVerify {
            prompt: Some("run browser smoke".into()),
            strict: false,
        })
        .await
        .unwrap();

    let events = until_within(&mut rx, Duration::from_secs(30), is_turn_over).await;
    let report = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::VerifyReportReady { report } => Some(report.clone()),
            _ => None,
        })
        .expect("expected VerifyReportReady");

    assert!(
        report.checks.iter().any(|c| c.name == "broken_images" && !c.passed),
        "expected broken_images failure: {:?}",
        report.checks
    );
    assert!(
        report.egress_blocked.iter().any(|h| h.contains("example.invalid")),
        "expected external image egress block: {:?}",
        report.egress_blocked
    );
    assert_eq!(report.artifacts.len(), 1, "{:?}", report.artifacts);
    let art_path = dir.path().join(&report.artifacts[0].path);
    assert!(art_path.is_file(), "missing artifact {}", art_path.display());

    // Confirm click produced DOM delta alert in tool telemetry.
    let reqs_dbg = format!("{:?}", *provider.seen.lock().unwrap());
    assert!(
        reqs_dbg.contains("Clicked OK") || reqs_dbg.contains("+alert"),
        "missing click DOM delta:\n{reqs_dbg}"
    );
}
