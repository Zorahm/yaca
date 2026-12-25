//! Host Named Pipe credential broker (`\\.\pipe\yaca-broker-<session_id>`).
//!
//! Security properties (§6.2):
//! - Security Descriptor grants access ONLY to host user SID and current `SlotN SID`.
//! - `PIPE_REJECT_REMOTE_CLIENTS` enabled.
//! - Impersonation is NEVER called on the server side.
//! - One-shot tokens are capped at TTL <= 5 minutes and invalidated on `cancel`.

use std::sync::Arc;

use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::audit::{AuditEvent, AuditLog};
use crate::cred::pipe_proto::{CredRequest, CredResponse};
use crate::cred::{TokenBroker, MAX_GIT_TOKEN_TTL};
use crate::error::Result;
use crate::policy::{EscalationAnswer, EscalationHandler, GitOp, PolicyEngine, Zone};
use crate::tofu;

pub fn pipe_name_for_session(session_id: &str) -> String {
    if cfg!(windows) {
        format!(r"\\.\pipe\yaca-broker-{session_id}")
    } else {
        format!("/tmp/yaca-broker-{session_id}.sock")
    }
}

/// Evaluates a single credential request against the deterministic policy engine.
pub async fn process_cred_request(
    req: CredRequest,
    engine: &PolicyEngine,
    audit: &AuditLog,
    escalations: &dyn EscalationHandler,
    token_broker: &TokenBroker,
    slot_index: u32,
    cancel: &CancellationToken,
) -> CredResponse {
    if cancel.is_cancelled() {
        return CredResponse::Denied {
            reason: "session cancelled".into(),
        };
    }

    let op = if req.operation.eq_ignore_ascii_case("push") {
        GitOp::Push
    } else {
        GitOp::Fetch
    };

    let zone = engine.evaluate_git_cred(
        &req.host,
        req.repo_path.as_deref(),
        op,
        req.branch.as_deref(),
    );

    let allowed = match zone {
        Zone::Green => true,
        Zone::Red(reason) => {
            audit.record(
                Some(slot_index),
                AuditEvent::TokenRequest {
                    host: req.host,
                    repo_path: req.repo_path,
                    operation: op.as_str().into(),
                    branch: req.branch,
                    decision: "deny".into(),
                    token_id: None,
                    ttl_secs: None,
                },
            );
            return CredResponse::Denied {
                reason: format!("blocked by sandbox policy: {reason:?}"),
            };
        }
        Zone::Yellow(esc) => {
            let answer = escalations.ask(esc.clone(), cancel).await;
            match answer {
                EscalationAnswer::AllowOnce => {
                    match &esc {
                        crate::policy::EscalationKind::NewDomain { host, .. } => {
                            engine.allow_session_domain(host);
                        }
                        crate::policy::EscalationKind::ProtectedGitPush { branch, .. } => {
                            engine.allow_session_branch(branch);
                        }
                        _ => {}
                    }
                    true
                }
                EscalationAnswer::AllowPersist => {
                    match &esc {
                        crate::policy::EscalationKind::NewDomain { host, .. } => {
                            engine.allow_session_domain(host);
                            if let Ok(updated) = tofu::persist_domain_grant(
                                engine.home(),
                                engine.project_root(),
                                host,
                            ) {
                                engine.replace_grants(updated);
                            }
                        }
                        crate::policy::EscalationKind::ProtectedGitPush { branch, .. } => {
                            engine.allow_session_branch(branch);
                            if let Ok(updated) = tofu::persist_git_branch_grant(
                                engine.home(),
                                engine.project_root(),
                                branch,
                            ) {
                                engine.replace_grants(updated);
                            }
                        }
                        _ => {}
                    }
                    true
                }
                EscalationAnswer::Deny => false,
            }
        }
    };

    if !allowed {
        audit.record(
            Some(slot_index),
            AuditEvent::TokenRequest {
                host: req.host,
                repo_path: req.repo_path,
                operation: op.as_str().into(),
                branch: req.branch,
                decision: "deny".into(),
                token_id: None,
                ttl_secs: None,
            },
        );
        return CredResponse::Denied {
            reason: "denied by user".into(),
        };
    }

    match token_broker.issue_git_token(&req.session_id, &req.host, MAX_GIT_TOKEN_TTL) {
        Some((token_id, secret, ttl_secs)) => {
            audit.record(
                Some(slot_index),
                AuditEvent::TokenRequest {
                    host: req.host,
                    repo_path: req.repo_path,
                    operation: op.as_str().into(),
                    branch: req.branch,
                    decision: "allow".into(),
                    token_id: Some(token_id.clone()),
                    ttl_secs: Some(ttl_secs),
                },
            );
            CredResponse::Granted {
                username: "x-access-token".into(),
                token: secret,
                token_id,
                ttl_secs,
            }
        }
        None => {
            let denied_host = req.host.clone();
            audit.record(
                Some(slot_index),
                AuditEvent::TokenRequest {
                    host: req.host,
                    repo_path: req.repo_path,
                    operation: op.as_str().into(),
                    branch: req.branch,
                    decision: "no_secret".into(),
                    token_id: None,
                    ttl_secs: None,
                },
            );
            CredResponse::Denied {
                reason: format!("no credential stored for host `{denied_host}`"),
            }
        }
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn spawn_cred_pipe_server(
    pipe_name: String,
    slot_sid: String,
    engine: Arc<PolicyEngine>,
    audit: Arc<AuditLog>,
    escalations: Arc<dyn EscalationHandler>,
    token_broker: Arc<TokenBroker>,
    slot_index: u32,
    cancel: CancellationToken,
) -> Result<JoinHandle<()>> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Foundation::{LocalFree, FALSE};
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

    let host_sid = crate::backend::win32_acl::current_user_sid_string()?;
    let sddl = format!("D:(A;;GRGW;;;{host_sid})(A;;GRGW;;;{slot_sid})");
    let sddl_w = crate::backend::win32_acl::to_wide_null(&sddl);

    // Create the first instance synchronously to verify permissions and fail fast.
    let create_instance = move |first: bool| -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == FALSE || sd.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: FALSE,
        };
        let res = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .pipe_mode(tokio::net::windows::named_pipe::PipeMode::Message)
                .create_with_security_attributes_raw(
                    &pipe_name,
                    (&mut sa as *mut SECURITY_ATTRIBUTES).cast(),
                )
        };
        unsafe { LocalFree(sd as _) };
        res
    };

    let mut server = create_instance(true)?;
    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                res = server.connect() => {
                    if res.is_err() {
                        break;
                    }
                    let connected = server;
                    server = match create_instance(false) {
                        Ok(next) => next,
                        Err(_) => break,
                    };
                    let engine = engine.clone();
                    let audit = audit.clone();
                    let escalations = escalations.clone();
                    let token_broker = token_broker.clone();
                    let conn_cancel = cancel.clone();
                    tokio::spawn(async move {
                        let mut reader = BufReader::new(connected);
                        let mut line = String::new();
                        let read_res = tokio::select! {
                            _ = conn_cancel.cancelled() => return,
                            r = reader.read_line(&mut line) => r,
                        };
                        if read_res.unwrap_or(0) == 0 {
                            return;
                        }
                        let resp = match serde_json::from_str::<CredRequest>(&line) {
                            Ok(req) => {
                                process_cred_request(
                                    req,
                                    &engine,
                                    &audit,
                                    escalations.as_ref(),
                                    &token_broker,
                                    slot_index,
                                    &conn_cancel,
                                )
                                .await
                            }
                            Err(e) => CredResponse::Denied {
                                reason: format!("invalid credential request: {e}"),
                            },
                        };
                        if let Ok(mut out) = serde_json::to_string(&resp) {
                            out.push('\n');
                            let mut pipe = reader.into_inner();
                            let _ = pipe.write_all(out.as_bytes()).await;
                            let _ = pipe.flush().await;
                        }
                    });
                }
            }
        }
    });

    Ok(handle)
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
pub fn spawn_cred_pipe_server(
    socket_path: String,
    _slot_sid: String,
    engine: Arc<PolicyEngine>,
    audit: Arc<AuditLog>,
    escalations: Arc<dyn EscalationHandler>,
    token_broker: Arc<TokenBroker>,
    slot_index: u32,
    cancel: CancellationToken,
) -> Result<JoinHandle<()>> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    let _ = std::fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path)?;
    let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));

    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break };
                    let engine = engine.clone();
                    let audit = audit.clone();
                    let escalations = escalations.clone();
                    let token_broker = token_broker.clone();
                    let conn_cancel = cancel.clone();
                    tokio::spawn(async move {
                        let mut reader = BufReader::new(stream);
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let resp = match serde_json::from_str::<CredRequest>(&line) {
                            Ok(req) => {
                                process_cred_request(
                                    req,
                                    &engine,
                                    &audit,
                                    escalations.as_ref(),
                                    &token_broker,
                                    slot_index,
                                    &conn_cancel,
                                )
                                .await
                            }
                            Err(e) => CredResponse::Denied {
                                reason: format!("invalid credential request: {e}"),
                            },
                        };
                        if let Ok(mut out) = serde_json::to_string(&resp) {
                            out.push('\n');
                            let mut stream = reader.into_inner();
                            let _ = stream.write_all(out.as_bytes()).await;
                            let _ = stream.flush().await;
                        }
                    });
                }
            }
        }
        let _ = std::fs::remove_file(&socket_path);
    });
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkspaceGrants;
    use crate::policy::DenyAllEscalations;

    #[tokio::test]
    async fn cred_broker_allows_yaca_branch_push_and_escalates_main() {
        let dir = std::env::temp_dir().join(format!(
            "yaca-sandbox-cred-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let proj = dir.join("proj");
        std::fs::create_dir_all(&proj).unwrap();

        let mut grants = WorkspaceGrants::default();
        grants.network.allow_domains.push("github.com".into());
        grants.git.allow_push_branches.push("yaca/*".into());

        let engine = PolicyEngine::new(dir.clone(), proj, vec![], grants);
        let audit = AuditLog::open(&dir, "cred-test").unwrap();
        let broker = TokenBroker::new();
        broker.set_test_git_secret("github.com", "ghp_ephemeral");
        let cancel = CancellationToken::new();

        let ok = process_cred_request(
            CredRequest {
                session_id: "cred-test".into(),
                host: "github.com".into(),
                repo_path: Some("my-org/my-repo".into()),
                operation: "push".into(),
                branch: Some("yaca/fix-1".into()),
            },
            &engine,
            &audit,
            &DenyAllEscalations,
            &broker,
            0,
            &cancel,
        )
        .await;
        match ok {
            CredResponse::Granted {
                token, ttl_secs, ..
            } => {
                assert_eq!(token, "ghp_ephemeral");
                assert!(ttl_secs <= 300);
            }
            other => panic!("expected Granted, got {other:?}"),
        }

        let denied = process_cred_request(
            CredRequest {
                session_id: "cred-test".into(),
                host: "github.com".into(),
                repo_path: Some("my-org/my-repo".into()),
                operation: "push".into(),
                branch: Some("main".into()),
            },
            &engine,
            &audit,
            &DenyAllEscalations,
            &broker,
            0,
            &cancel,
        )
        .await;
        assert!(matches!(denied, CredResponse::Denied { .. }));

        // Verify audit log never leaked the raw secret value.
        let log_text = std::fs::read_to_string(audit.path()).unwrap();
        assert!(!log_text.contains("ghp_ephemeral"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
