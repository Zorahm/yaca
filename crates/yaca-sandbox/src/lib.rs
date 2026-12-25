//! `yaca-sandbox`: deterministic OS-level sandboxing (Windows-first).
//!
//! Core guarantees:
//! 1. **100% deterministic**: zero LLMs or Decision models in security decisions.
//! 2. **Fail-closed**: if the sandbox, WFP rule, or proxy cannot start, commands do not run.
//! 3. **Zero-trust repository**: `.yaca/sandbox.toml` is validated by TOFU SHA-256 against
//!    host-trusted `workspaces/<hash>/manifest.sha256`.
//! 4. **No secrets in sandbox**: strictly allowlisted env + host-only Credential Broker.
//! 5. **Instant start**: reusable fixed pool (`Yaca.Sandbox.Slot0`..`Slot3`).

pub mod audit;
pub mod backend;
pub mod config;
pub mod cred;
pub mod error;
pub mod net;
pub mod paths;
pub mod policy;
pub mod pool;
pub mod shell;
pub mod tofu;

pub use audit::{AuditEvent, AuditLog, AuditRecord};
pub use backend::{
    select_backend, CommandSpec, SandboxBackend, SandboxConfig, SandboxedProcess, SandboxedWait,
    SlotHandle,
};
pub use config::{
    BackendConfig, BackendKind, GlobalPolicy, LimitsConfig, NetworkConfig, NetworkMode,
    ProjectManifest, ToolchainsConfig, WorkspaceGrants,
};
pub use cred::TokenBroker;
pub use error::{Result, SandboxError};
pub use policy::{
    DenyAllEscalations, DenyReason, EscalationAnswer, EscalationHandler, EscalationKind, GitOp,
    PolicyEngine, Zone,
};
pub use pool::{PoolLease, SlotPool, SlotRecord};
pub use shell::{resolve_sandbox_shell, SandboxShell};
pub use tofu::{ManifestDiff, ManifestStatus};

/// Runtime status snapshot exposed to CLI and Desktop Settings UI.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SandboxStatus {
    pub home: String,
    pub policy_path: String,
    pub backend: String,
    pub shell: String,
    pub pool_size: u32,
    pub network_broker_ready: bool,
}

/// Probes host sandbox status without mutating ACLs or leasing a slot.
pub fn status(override_home: Option<&std::path::Path>) -> Result<SandboxStatus> {
    let home = paths::sandbox_home(override_home)?;
    let policy = GlobalPolicy::load_or_init(&home)?;
    let shell_name = resolve_sandbox_shell(true)
        .map(|s| s.display_name().to_string())
        .unwrap_or_else(|e| format!("unavailable: {e}"));
    Ok(SandboxStatus {
        home: home.to_string_lossy().into_owned(),
        policy_path: paths::policy_path(&home).to_string_lossy().into_owned(),
        backend: policy.backend.preferred.as_str().to_string(),
        shell: shell_name,
        pool_size: policy.backend.pool_size,
        network_broker_ready: net::wfp_client::is_available(),
    })
}
