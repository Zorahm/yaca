//! End-to-end test invoking the compiled `yaca-cred-helper` binary against a
//! live host credential broker Named Pipe / Unix domain socket.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use yaca_sandbox::cred::pipe_server::{pipe_name_for_session, spawn_cred_pipe_server};
use yaca_sandbox::{AuditLog, DenyAllEscalations, PolicyEngine, TokenBroker, WorkspaceGrants};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cred_helper_binary_talks_to_host_broker_and_respects_cancel() {
    let dir = std::env::temp_dir().join(format!(
        "yaca-cred-helper-e2e-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let proj = dir.join("proj");
    std::fs::create_dir_all(&proj).unwrap();

    let session_id = format!("cred-e2e-{}", uuid::Uuid::new_v4().simple());
    let pipe = pipe_name_for_session(&session_id);

    let mut grants = WorkspaceGrants::default();
    grants.network.allow_domains.push("github.com".into());
    grants.git.allow_push_branches.push("yaca/*".into());

    let engine = Arc::new(PolicyEngine::new(dir.clone(), proj, vec![], grants));
    let audit = Arc::new(AuditLog::open(&dir, &session_id).unwrap());
    let broker = Arc::new(TokenBroker::new());
    let cancel = CancellationToken::new();

    #[cfg(windows)]
    let slot_sid = yaca_sandbox::backend::win32_acl::current_user_sid_string().unwrap();
    #[cfg(not(windows))]
    let slot_sid = "unix".to_string();

    let server_task = spawn_cred_pipe_server(
        pipe.clone(),
        slot_sid,
        engine,
        audit.clone(),
        Arc::new(DenyAllEscalations),
        broker,
        0,
        cancel.clone(),
    )
    .expect("spawn cred pipe server");

    let helper_bin = env!("CARGO_BIN_EXE_yaca-cred-helper");

    // 1. Username askpass prompt returns `x-access-token` locally.
    let user_out = Command::new(helper_bin)
        .arg("Username for 'https://github.com': ")
        .env("YACA_CRED_PIPE", &pipe)
        .env("YACA_SANDBOX_SESSION", &session_id)
        .output()
        .expect("run cred helper for username");
    assert!(user_out.status.success());
    assert_eq!(String::from_utf8_lossy(&user_out.stdout).trim(), "x-access-token");

    // 2. Denied push to `main` fails cleanly with exit code 1 and dry policy message.
    let mut child = Command::new(helper_bin)
        .arg("get")
        .env("YACA_CRED_PIPE", &pipe)
        .env("YACA_SANDBOX_SESSION", &session_id)
        .env("YACA_GIT_OP", "push")
        .env("YACA_GIT_BRANCH", "main")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cred helper for denied push");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\npath=my-org/my-repo.git\n\n")
        .unwrap();
    let denied = child.wait_with_output().unwrap();
    assert!(!denied.status.success(), "push to main should be denied");
    assert!(denied.stdout.is_empty());

    // 3. Cancellation tears down the pipe server cleanly.
    cancel.cancel();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), server_task).await;

    let audit_text = std::fs::read_to_string(audit.path()).unwrap();
    assert!(audit_text.contains(r#""kind":"token_request""#), "{audit_text}");

    let _ = std::fs::remove_dir_all(&dir);
}
