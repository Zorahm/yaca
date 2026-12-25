//! Session-scoped OS sandbox runtime bridging `yaca-core` and `yaca-sandbox`.
//!
//! Guarantees:
//! - Fail-closed: if the sandbox backend, policy, proxy, or WFP broker fails,
//!   commands do NOT run.
//! - Zero-LLM security decisions: Green/Yellow/Red classification and proxy/cred
//!   escalations are 100% deterministic.
//! - Lazy slot preparation on first command (or immediate status check), with
//!   guaranteed `kill_tree()` on `Cancel` and `cleanup_slot()` on session drop.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

pub use yaca_sandbox::{NetworkMode, SandboxStatus};

/// Probes host sandbox status without mutating ACLs or leasing a slot.
pub fn sandbox_status(override_home: Option<&Path>) -> Result<SandboxStatus, String> {
    yaca_sandbox::status(override_home).map_err(|e| e.to_string())
}
use yaca_sandbox::{
    AuditEvent, AuditLog, CommandSpec, EscalationAnswer, EscalationHandler, EscalationKind,
    GlobalPolicy, ManifestDiff, ManifestStatus, PolicyEngine, SandboxBackend, SandboxConfig,
    SandboxShell, SandboxedProcess, SlotHandle, TokenBroker, WorkspaceGrants,
};

use crate::error::CoreError;
use crate::event::{AgentEvent, EventSink};
use crate::id::{CallId, RequestId};
use crate::permission::broker::Broker;
use crate::permission::{PermissionAnswer, PermissionKind, PermissionRequest, ScopeKey};

/// Pending TOFU approval summary for `.yaca/sandbox.toml`, surfaced on `SessionState`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SandboxTrustPending {
    pub manifest_hash: String,
    pub is_new: bool,
    pub added_domains: Vec<String>,
    pub removed_domains: Vec<String>,
    pub added_paths: std::collections::BTreeMap<String, Vec<String>>,
    pub added_push_branches: Vec<String>,
    pub added_write_paths: Vec<String>,
}

impl From<ManifestDiff> for SandboxTrustPending {
    fn from(diff: ManifestDiff) -> Self {
        SandboxTrustPending {
            manifest_hash: diff.manifest_hash,
            is_new: diff.is_new,
            added_domains: diff.added_domains,
            removed_domains: diff.removed_domains,
            added_paths: diff.added_paths,
            added_push_branches: diff.added_push_branches,
            added_write_paths: diff.added_write_paths,
        }
    }
}

/// Legacy configuration helper retained for `spawn_with_sandbox` call sites.
#[derive(Debug, Clone, Default)]
pub struct Sandbox {
    pub enabled: bool,
    pub writable_roots: Vec<PathBuf>,
}

impl Sandbox {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn enabled(writable_roots: Vec<PathBuf>) -> Self {
        Sandbox {
            enabled: true,
            writable_roots,
        }
    }
}

/// Core-facing sandbox runtime held on `Shared` when `SessionConfig::sandbox` is `true`.
pub struct SessionSandbox {
    home: PathBuf,
    session_id: String,
    project_root: PathBuf,
    extra_roots: Vec<PathBuf>,
    policy: GlobalPolicy,
    network_mode: NetworkMode,
    shell: SandboxShell,
    backend: Arc<dyn SandboxBackend>,
    engine: Arc<PolicyEngine>,
    audit: Arc<AuditLog>,
    token_broker: Arc<TokenBroker>,
    escalations: Arc<dyn EscalationHandler>,
    slot: Mutex<Option<SlotHandle>>,
    active_call: Arc<Mutex<Option<CallId>>>,
    pending_trust: Mutex<Option<SandboxTrustPending>>,
}

struct CoreEscalationBridge {
    broker: Broker,
    events: EventSink,
    active_call: Arc<Mutex<Option<CallId>>>,
    project_root: PathBuf,
}

#[async_trait]
impl EscalationHandler for CoreEscalationBridge {
    async fn ask(&self, kind: EscalationKind, cancel: &CancellationToken) -> EscalationAnswer {
        let call_id = self
            .active_call
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| CallId::from("sandbox"));

        let (perm_kind, target, detail, scopes) = match kind {
            EscalationKind::NewDomain { host, path } => {
                let detail = match path {
                    Some(p) => format!("{host}{p}"),
                    None => host.clone(),
                };
                (
                    PermissionKind::SandboxNetwork,
                    host.clone(),
                    detail,
                    vec![ScopeKey::Domain { host }],
                )
            }
            EscalationKind::ProtectedGitPush { host, path, branch } => {
                let detail = match (host, path) {
                    (Some(h), Some(p)) => format!("git push {h}/{p} {branch}"),
                    (Some(h), None) => format!("git push {h} {branch}"),
                    _ => format!("git push {branch}"),
                };
                (
                    PermissionKind::SandboxGitPush,
                    branch.clone(),
                    detail,
                    vec![ScopeKey::SandboxGitBranch { branch }],
                )
            }
            EscalationKind::WriteOutsideProject { path } => (
                PermissionKind::RunCommand,
                path.to_string_lossy().into_owned(),
                path.to_string_lossy().into_owned(),
                vec![ScopeKey::Directory {
                    path: path.to_string_lossy().into_owned(),
                }],
            ),
            EscalationKind::ModifySandboxManifest { path } => (
                PermissionKind::EditFile,
                path.to_string_lossy().into_owned(),
                path.to_string_lossy().into_owned(),
                Vec::new(),
            ),
        };
        let _ = &self.project_root;

        let req_id = RequestId::new();
        let rx = self.broker.open(req_id.clone());
        self.events.emit(AgentEvent::PermissionRequested {
            request: PermissionRequest {
                id: req_id.clone(),
                call_id,
                kind: perm_kind,
                target,
                detail,
                note: None,
                size_bytes: None,
                files: None,
                invariant: None,
                unsaved: None,
                server: None,
                scopes,
                position: 1,
                total: 1,
            },
        });

        let answer = tokio::select! {
            _ = cancel.cancelled() => {
                self.broker.forget(&req_id);
                self.events.emit(AgentEvent::PermissionResolved { request_id: req_id });
                return EscalationAnswer::Deny;
            }
            received = rx => received,
        };
        self.events
            .emit(AgentEvent::PermissionResolved { request_id: req_id });

        match answer {
            Ok(PermissionAnswer::Allow) => EscalationAnswer::AllowOnce,
            Ok(PermissionAnswer::AllowAlways { .. }) => EscalationAnswer::AllowPersist,
            Ok(PermissionAnswer::Deny { .. })
            | Ok(PermissionAnswer::DenyAlways { .. })
            | Err(_) => EscalationAnswer::Deny,
        }
    }
}

impl SessionSandbox {
    /// Initializes the session sandbox runtime (fail-closed on bad policy or missing backend).
    pub fn init(
        session_id: String,
        project_root: PathBuf,
        extra_roots: Vec<PathBuf>,
        override_home: Option<&Path>,
        network_override: NetworkMode,
        broker: Broker,
        events: EventSink,
    ) -> Result<Self, CoreError> {
        let home = yaca_sandbox::paths::sandbox_home(override_home)
            .map_err(|e| CoreError::Config(e.to_string()))?;
        let policy = GlobalPolicy::load_or_init(&home)
            .map_err(|e| CoreError::Config(e.to_string()))?;
        let backend = yaca_sandbox::select_backend(&policy)
            .map_err(|e| CoreError::Config(e.to_string()))?;
        let shell = yaca_sandbox::resolve_sandbox_shell(true)
            .map_err(|e| CoreError::Config(e.to_string()))?;
        let audit = Arc::new(
            AuditLog::open(&home, &session_id).map_err(|e| CoreError::Config(e.to_string()))?,
        );

        let (grants, pending_trust) = match yaca_sandbox::tofu::check_manifest(&home, &project_root)
            .map_err(|e| CoreError::Config(e.to_string()))?
        {
            ManifestStatus::NoManifest(g) | ManifestStatus::Trusted(g) => (g, None),
            ManifestStatus::NeedsApproval {
                diff,
                current_grants,
                ..
            } => {
                audit.record(
                    None,
                    AuditEvent::ManifestTrust {
                        manifest_hash: diff.manifest_hash.clone(),
                        decision: "pending".into(),
                    },
                );
                (current_grants, Some(SandboxTrustPending::from(diff)))
            }
        };

        let effective_net = match network_override {
            NetworkMode::AllowlistProxy => NetworkMode::AllowlistProxy,
            NetworkMode::Offline => policy.network.mode,
        };
        let engine = Arc::new(PolicyEngine::new(
            home.clone(),
            project_root.clone(),
            extra_roots.clone(),
            grants,
        ));
        let active_call = Arc::new(Mutex::new(None));
        let escalations: Arc<dyn EscalationHandler> = Arc::new(CoreEscalationBridge {
            broker,
            events,
            active_call: active_call.clone(),
            project_root: project_root.clone(),
        });

        Ok(SessionSandbox {
            home,
            session_id,
            project_root,
            extra_roots,
            policy,
            network_mode: effective_net,
            shell,
            backend,
            engine,
            audit,
            token_broker: Arc::new(TokenBroker::new()),
            escalations,
            slot: Mutex::new(None),
            active_call,
            pending_trust: Mutex::new(pending_trust),
        })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn shell(&self) -> &SandboxShell {
        &self.shell
    }

    pub fn network_mode(&self) -> NetworkMode {
        self.network_mode
    }

    pub fn engine(&self) -> &Arc<PolicyEngine> {
        &self.engine
    }

    pub fn audit(&self) -> &Arc<AuditLog> {
        &self.audit
    }

    pub fn pending_trust(&self) -> Option<SandboxTrustPending> {
        self.pending_trust
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Approves `.yaca/sandbox.toml` via TOFU and activates its rules in memory.
    pub fn approve_manifest(&self) -> Result<(), CoreError> {
        let grants: WorkspaceGrants =
            yaca_sandbox::tofu::approve_manifest(&self.home, &self.project_root)
                .map_err(|e| CoreError::Config(e.to_string()))?;
        self.engine.replace_grants(grants);
        if let Some(pending) = self
            .pending_trust
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            self.audit.record(
                None,
                AuditEvent::ManifestTrust {
                    manifest_hash: pending.manifest_hash,
                    decision: "approved".into(),
                },
            );
        }
        Ok(())
    }

    /// Dismisses a pending `.yaca/sandbox.toml` prompt without applying its rules.
    pub fn reject_manifest(&self) {
        if let Some(pending) = self
            .pending_trust
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            self.audit.record(
                None,
                AuditEvent::ManifestTrust {
                    manifest_hash: pending.manifest_hash,
                    decision: "rejected".into(),
                },
            );
        }
    }

    /// Persists an approved domain or Git branch grant into host `grants.toml`.
    pub fn persist_scope(&self, scope: &ScopeKey) {
        match scope {
            ScopeKey::Domain { host } => {
                self.engine.allow_session_domain(host);
                if let Ok(updated) =
                    yaca_sandbox::tofu::persist_domain_grant(&self.home, &self.project_root, host)
                {
                    self.engine.replace_grants(updated);
                }
            }
            ScopeKey::SandboxGitBranch { branch } => {
                self.engine.allow_session_branch(branch);
                if let Ok(updated) = yaca_sandbox::tofu::persist_git_branch_grant(
                    &self.home,
                    &self.project_root,
                    branch,
                ) {
                    self.engine.replace_grants(updated);
                }
            }
            _ => {}
        }
    }

    pub fn set_active_call(&self, call_id: Option<CallId>) {
        *self
            .active_call
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = call_id;
    }

    /// Lazily prepares the reusable AppContainer slot and spawns `command`.
    /// Fails closed if slot preparation or spawn fails.
    pub fn spawn_command(&self, command: &str, cwd: &Path) -> std::io::Result<SandboxedProcess> {
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            let cfg = SandboxConfig {
                home: self.home.clone(),
                session_id: self.session_id.clone(),
                project_root: self.project_root.clone(),
                extra_roots: self.extra_roots.clone(),
                policy: self.policy.clone(),
                network_mode: self.network_mode,
                engine: self.engine.clone(),
                audit: self.audit.clone(),
                escalations: self.escalations.clone(),
                token_broker: self.token_broker.clone(),
                shell: self.shell.clone(),
            };
            let prepared = self
                .backend
                .prepare_slot(&cfg)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?;
            *guard = Some(prepared);
        }
        let slot = guard.as_ref().expect("slot initialized above");
        let spec = CommandSpec::new(command, cwd);
        self.backend
            .spawn(slot, &spec)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))
    }

    /// Atomically kills the active sandbox process tree and tears down proxy/pipe.
    pub fn kill_active(&self) {
        let guard = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slot) = guard.as_ref() {
            let _ = self.backend.kill_tree(slot);
        }
    }

    /// Slot index if prepared (for audit entries).
    pub fn slot_index(&self) -> Option<u32> {
        self.slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|s| s.slot_index)
    }
}

impl Drop for SessionSandbox {
    fn drop(&mut self) {
        if let Some(slot) = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = self.backend.cleanup_slot(&slot);
        }
    }
}

/// Legacy Linux Bubblewrap helper retained for unit tests & non-slot paths.
#[cfg(target_os = "linux")]
pub fn linux_bwrap_command(
    shell: &str,
    command: &str,
    cwd: &Path,
    writable_roots: &[PathBuf],
) -> std::io::Result<std::process::Command> {
    use std::os::unix::process::CommandExt;

    if !on_path("bwrap") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "OS sandbox is enabled, but `bwrap` (bubblewrap) was not found on PATH.",
        ));
    }
    let mut cmd = std::process::Command::new("bwrap");
    cmd.args([
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]);
    for root in writable_roots {
        if root.exists() {
            cmd.arg("--bind").arg(root).arg(root);
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for rel in [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".config/gh"] {
            let dir = home.join(rel);
            if dir.is_dir() {
                cmd.arg("--tmpfs").arg(&dir);
            }
        }
    }
    cmd.arg("--chdir")
        .arg(cwd)
        .args(["--", shell, "-c", command]);
    cmd.process_group(0);
    Ok(cmd)
}

#[cfg(target_os = "macos")]
pub fn macos_seatbelt_command(
    shell: &str,
    command: &str,
    writable_roots: &[PathBuf],
) -> std::io::Result<std::process::Command> {
    use std::os::unix::process::CommandExt;

    let binary = Path::new("/usr/bin/sandbox-exec");
    if !binary.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "OS sandbox is enabled, but `/usr/bin/sandbox-exec` is unavailable.",
        ));
    }
    let profile = build_seatbelt_profile(
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        writable_roots,
    );
    let mut cmd = std::process::Command::new(binary);
    cmd.args(["-p", &profile, shell, "-c", command]);
    cmd.process_group(0);
    Ok(cmd)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_seatbelt_profile(home: Option<&Path>, writable_roots: &[PathBuf]) -> String {
    let mut lines = vec![
        "(version 1)".to_string(),
        "(allow default)".to_string(),
        "(deny file-write*)".to_string(),
        "(allow file-write* (subpath \"/tmp\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (subpath \"/dev\"))".to_string(),
    ];
    for root in writable_roots {
        let escaped = escape_sbpl(&root.to_string_lossy());
        lines.push(format!("(allow file-write* (subpath \"{escaped}\"))"));
    }
    if let Some(home) = home {
        let base = home.to_string_lossy().replace('\\', "/");
        let base = base.trim_end_matches('/');
        for rel in [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".config/gh"] {
            let escaped = escape_sbpl(&format!("{base}/{rel}"));
            lines.push(format!("(deny file-read* (subpath \"{escaped}\"))"));
        }
    }
    lines.join("\n")
}

#[cfg(any(target_os = "macos", test))]
fn escape_sbpl(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "linux")]
fn on_path(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seatbelt_profile_restricts_writes_and_blocks_secret_reads() {
        let profile = build_seatbelt_profile(
            Some(Path::new("/Users/dev")),
            &[PathBuf::from("/Users/dev/work")],
        );
        assert!(profile.contains("(deny file-write*)"));
        assert!(profile.contains("(allow file-write* (subpath \"/Users/dev/work\"))"));
        assert!(profile.contains("(deny file-read* (subpath \"/Users/dev/.ssh\"))"));
        assert!(profile.contains("(deny file-read* (subpath \"/Users/dev/.aws\"))"));
    }
}
