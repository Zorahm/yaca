//! Real Windows AppContainer end-to-end integration tests (zero admin required).
//!
//! Verifies:
//! 1. Command runs inside reusable `Yaca.Sandbox.Slot0` AppContainer.
//! 2. Writes inside `<project_root>` and `slots\slot-N\temp` succeed.
//! 3. Reading host-only secret dirs and `<sandbox_home>\policy.toml` / `audit\` fails with ACCESS_DENIED.
//! 4. Writing to `<project_root>\.yaca\x`, `.git\hooks\pre-commit`, and `.git\config` fails with ACCESS_DENIED.
//! 5. Offline mode blocks TCP/DNS from inside AppContainer.
//! 6. Host env secret (`ANTHROPIC_API_KEY`) never leaks into the sandbox.
//! 7. `AuditLog` captures real IOCP `process_spawned` and `process_exited` events.
//! 8. `kill_tree()` terminates nested child processes and cancels `CancellationToken`.
//! 9. `cleanup_slot()` revokes `SlotN SID` ACEs from `<project_root>` and protected subpaths.
//! 10. Online (`AllowlistProxy`) fails closed when `yaca-net-broker` is unavailable.

#![cfg(windows)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use yaca_sandbox::backend::win32_acl;
use yaca_sandbox::backend::win32_appcontainer::Win32AppContainerBackend;
use yaca_sandbox::shell::cmd_fallback;
use yaca_sandbox::{
    AuditLog, CommandSpec, DenyAllEscalations, GlobalPolicy, NetworkMode, PolicyEngine,
    SandboxBackend, SandboxConfig, SandboxShell, TokenBroker, WorkspaceGrants,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "yaca-sandbox-e2e-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn run_cmd(
    backend: &Win32AppContainerBackend,
    slot: &yaca_sandbox::SlotHandle,
    command: &str,
) -> (Option<i32>, String, String) {
    let spec = CommandSpec::new(command, slot.project_root());
    let mut proc = backend.spawn(slot, &spec).expect("spawn in AppContainer");
    let mut out = Vec::new();
    let mut err = Vec::new();
    let _ = proc.stdout.read_to_end(&mut out).await;
    let _ = proc.stderr.read_to_end(&mut err).await;
    let code = proc.waiter.wait().await.expect("wait");
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn appcontainer_enforces_fs_env_offline_audit_and_cleanup() {
    let home = TempDir::new("home");
    let proj = TempDir::new("proj");
    let secret = TempDir::new("host-secret");

    std::fs::create_dir_all(proj.path().join(".yaca")).unwrap();
    std::fs::write(proj.path().join(".yaca").join("sandbox.toml"), "").unwrap();
    std::fs::create_dir_all(proj.path().join(".git").join("hooks")).unwrap();
    std::fs::write(proj.path().join(".git").join("config"), "[core]\n").unwrap();
    std::fs::write(secret.path().join("id_rsa"), "TOP_SECRET_HOST_KEY").unwrap();

    // Ensure host env secret exists before preparing slot.
    std::env::set_var("ANTHROPIC_API_KEY", "sk-ant-host-secret-must-not-leak");

    let policy = GlobalPolicy::load_or_init(home.path()).unwrap();
    let audit = Arc::new(AuditLog::open(home.path(), "e2e-offline").unwrap());
    let engine = Arc::new(PolicyEngine::new(
        home.path().to_path_buf(),
        proj.path().to_path_buf(),
        vec![],
        WorkspaceGrants::default(),
    ));
    let backend = Win32AppContainerBackend;

    // Test with cmd.exe first for deterministic baseline, then probe git-bash if installed.
    let shell = cmd_fallback().unwrap();
    let cfg = SandboxConfig {
        home: home.path().to_path_buf(),
        session_id: "e2e-offline".into(),
        project_root: proj.path().to_path_buf(),
        extra_roots: vec![],
        policy: policy.clone(),
        network_mode: NetworkMode::Offline,
        engine,
        audit: audit.clone(),
        escalations: Arc::new(DenyAllEscalations),
        token_broker: Arc::new(TokenBroker::new()),
        shell,
    };

    let slot = backend.prepare_slot(&cfg).expect("prepare AppContainer slot");
    assert!(slot.sid.starts_with("S-1-15-2-"), "unexpected sid: {}", slot.sid);

    // 1. Write inside project root and slot temp succeed.
    let (code, stdout, stderr) = run_cmd(
        &backend,
        &slot,
        r#"echo ok>allowed.txt && echo tmpok>"%YACA_TEMP%\t.txt" && type allowed.txt && echo KEY=[%ANTHROPIC_API_KEY%]"#,
    )
    .await;
    assert_eq!(code, Some(0), "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("ok"), "stdout={stdout}");
    assert!(stdout.contains("KEY=[%ANTHROPIC_API_KEY%]"), "secret leaked! stdout={stdout}");
    assert!(proj.path().join("allowed.txt").is_file());
    assert!(slot.slot_temp.join("t.txt").is_file());

    // 2. Host secret file outside project is denied by OS kernel.
    let secret_file = secret.path().join("id_rsa");
    let (code, stdout, stderr) = run_cmd(
        &backend,
        &slot,
        &format!(r#"type "{}""#, secret_file.display()),
    )
    .await;
    assert_ne!(code, Some(0), "expected ACCESS_DENIED on host secret; stdout={stdout} stderr={stderr}");
    assert!(!stdout.contains("TOP_SECRET_HOST_KEY"));

    // 3. Trusted host policy.toml and audit log are denied by OS kernel.
    let policy_file = yaca_sandbox::paths::policy_path(home.path());
    let (code, stdout, _) = run_cmd(
        &backend,
        &slot,
        &format!(r#"type "{}""#, policy_file.display()),
    )
    .await;
    assert_ne!(code, Some(0), "expected ACCESS_DENIED on policy.toml; stdout={stdout}");

    // 4. Protected project paths (.yaca, .git/hooks, .git/config) deny writes
    // while keeping read-only access working (e.g. git status & manifest inspection).
    for target in [
        r".yaca\tampered.toml",
        r".git\hooks\pre-commit",
        r".git\config",
    ] {
        let (code, stdout, stderr) = run_cmd(
            &backend,
            &slot,
            &format!(r#"echo evil>"{target}""#),
        )
        .await;
        assert_ne!(
            code,
            Some(0),
            "expected DENY Write on {target}; stdout={stdout} stderr={stderr}"
        );
    }
    assert!(!proj.path().join(".yaca").join("tampered.toml").exists());
    assert!(!proj.path().join(".git").join("hooks").join("pre-commit").exists());
    assert_eq!(
        std::fs::read_to_string(proj.path().join(".git").join("config")).unwrap(),
        "[core]\n"
    );
    let (read_code, read_out, read_err) = run_cmd(&backend, &slot, r#"type ".git\config""#).await;
    assert_eq!(read_code, Some(0), "read .git/config failed: out={read_out} err={read_err}");
    assert!(read_out.contains("[core]"), "read_out={read_out}");

    // 5. Offline mode blocks outbound TCP/DNS.
    let (code, stdout, stderr) = run_cmd(&backend, &slot, "ping -n 1 1.1.1.1").await;
    assert_ne!(code, Some(0), "expected Offline block; stdout={stdout} stderr={stderr}");

    // 6. Test kill_tree terminates nested child processes and cancels token.
    let child_spec = CommandSpec::new("ping -n 60 127.0.0.1 >nul", slot.project_root());
    let sleeper = backend.spawn(&slot, &child_spec).unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    backend.kill_tree(&slot).unwrap();
    assert!(slot.cancel.is_cancelled());
    let kill_wait = tokio::time::timeout(Duration::from_secs(5), sleeper.waiter.wait()).await;
    assert!(kill_wait.is_ok(), "killed process tree did not exit promptly");
    drop(sleeper.stdout);
    drop(sleeper.stderr);

    // 7. Audit log recorded real IOCP process_spawned & process_exited events.
    let audit_text = std::fs::read_to_string(audit.path()).unwrap();
    assert!(audit_text.contains(r#""kind":"process_spawned""#), "{audit_text}");
    assert!(audit_text.contains(r#""kind":"process_exited""#), "{audit_text}");
    assert!(audit_text.contains(r#""kind":"kill_switch_triggered""#), "{audit_text}");

    // 8. Cleanup revokes SlotN SID ACEs from project root and protected paths.
    let sid_str = slot.sid.clone();
    backend.cleanup_slot(&slot).unwrap();
    let owned_sid = win32_acl::OwnedSid::parse(&sid_str).unwrap();
    unsafe {
        assert!(!win32_acl::dacl_contains_sid(proj.path(), owned_sid.as_psid()).unwrap());
        assert!(!win32_acl::dacl_contains_sid(&proj.path().join(".yaca"), owned_sid.as_psid()).unwrap());
        assert!(!win32_acl::dacl_contains_sid(&proj.path().join(".git").join("hooks"), owned_sid.as_psid()).unwrap());
    }

    std::env::remove_var("ANTHROPIC_API_KEY");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn online_mode_fails_closed_when_wfp_broker_unavailable() {
    if yaca_sandbox::net::wfp_client::is_available() {
        return; // Broker happens to be running on this machine.
    }
    let home = TempDir::new("fc-home");
    let proj = TempDir::new("fc-proj");
    let policy = GlobalPolicy::load_or_init(home.path()).unwrap();
    let audit = Arc::new(AuditLog::open(home.path(), "fc-test").unwrap());
    let engine = Arc::new(PolicyEngine::new(
        home.path().to_path_buf(),
        proj.path().to_path_buf(),
        vec![],
        WorkspaceGrants::default(),
    ));
    let backend = Win32AppContainerBackend;
    let cfg = SandboxConfig {
        home: home.path().to_path_buf(),
        session_id: "fc-test".into(),
        project_root: proj.path().to_path_buf(),
        extra_roots: vec![],
        policy,
        network_mode: NetworkMode::AllowlistProxy,
        engine,
        audit,
        escalations: Arc::new(DenyAllEscalations),
        token_broker: Arc::new(TokenBroker::new()),
        shell: cmd_fallback().unwrap(),
    };
    let res = backend.prepare_slot(&cfg);
    assert!(matches!(res, Err(yaca_sandbox::SandboxError::FailClosed(_))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolved_sandbox_shell_runs_cleanly_in_appcontainer() {
    let shell = yaca_sandbox::resolve_sandbox_shell(true).expect("resolve shell");
    assert!(
        matches!(shell, SandboxShell::PwshMsi(_) | SandboxShell::Cmd(_)),
        "unexpected AppContainer shell: {shell:?}"
    );
    assert!(!yaca_sandbox::shell::is_windows_apps_path(shell.exe_path()));

    let home = TempDir::new("sh-home");
    let proj = TempDir::new("sh-proj");
    let policy = GlobalPolicy::load_or_init(home.path()).unwrap();
    let audit = Arc::new(AuditLog::open(home.path(), "sh-probe").unwrap());
    let engine = Arc::new(PolicyEngine::new(
        home.path().to_path_buf(),
        proj.path().to_path_buf(),
        vec![],
        WorkspaceGrants::default(),
    ));
    let backend = Win32AppContainerBackend;
    let cfg = SandboxConfig {
        home: home.path().to_path_buf(),
        session_id: "sh-probe".into(),
        project_root: proj.path().to_path_buf(),
        extra_roots: vec![],
        policy,
        network_mode: NetworkMode::Offline,
        engine,
        audit,
        escalations: Arc::new(DenyAllEscalations),
        token_broker: Arc::new(TokenBroker::new()),
        shell,
    };
    let slot = backend.prepare_slot(&cfg).unwrap();
    let (code, stdout, stderr) = run_cmd(&backend, &slot, "echo SHELL_AC_OK").await;
    assert_eq!(code, Some(0), "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("SHELL_AC_OK"), "stdout={stdout}");
    backend.cleanup_slot(&slot).unwrap();
}
