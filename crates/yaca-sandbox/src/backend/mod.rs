//! `SandboxBackend` trait and platform-independent handle types (§3).

#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod win32_acl;
#[cfg(windows)]
pub mod win32_appcontainer;
#[cfg(windows)]
pub mod win32_job;
#[cfg(windows)]
pub mod win32_process;
#[cfg(windows)]
pub mod win_mxc;
#[cfg(windows)]
pub mod wsl2;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

use crate::audit::AuditLog;
use crate::config::{BackendKind, GlobalPolicy, NetworkMode};
use crate::cred::TokenBroker;
use crate::error::{Result, SandboxError};
use crate::net::proxy::EgressProxy;
use crate::net::wfp_client::WfpLease;
use crate::policy::{EscalationHandler, PolicyEngine};
use crate::pool::PoolLease;
use crate::shell::SandboxShell;

/// Configuration required to prepare a reusable sandbox slot.
pub struct SandboxConfig {
    pub home: PathBuf,
    pub session_id: String,
    pub project_root: PathBuf,
    pub extra_roots: Vec<PathBuf>,
    pub policy: GlobalPolicy,
    pub network_mode: NetworkMode,
    pub engine: Arc<PolicyEngine>,
    pub audit: Arc<AuditLog>,
    pub escalations: Arc<dyn EscalationHandler>,
    pub token_broker: Arc<TokenBroker>,
    pub shell: SandboxShell,
}

/// Specification for one command spawned inside a prepared slot.
#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub command: String,
    pub cwd: PathBuf,
    pub extra_env: BTreeMap<String, String>,
    pub stdin_data: Option<Vec<u8>>,
    /// Reserve ConPTY flag for interactive callers; non-interactive Bash uses pipes.
    pub use_conpty: bool,
}

impl CommandSpec {
    pub fn new(command: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        CommandSpec {
            command: command.into(),
            cwd: cwd.into(),
            extra_env: BTreeMap::new(),
            stdin_data: None,
            use_conpty: false,
        }
    }
}

/// Live handle to a prepared reusable slot.
pub struct SlotHandle {
    pub session_id: String,
    pub slot_index: u32,
    pub sid: String,
    pub backend: BackendKind,
    pub network_mode: NetworkMode,
    pub shell: SandboxShell,
    pub project_root: PathBuf,
    pub slot_dir: PathBuf,
    pub slot_temp: PathBuf,
    pub slot_caches: PathBuf,
    pub slot_home: PathBuf,
    pub proxy_port: Option<u16>,
    pub cred_pipe: Option<String>,
    pub cred_helper_exe: Option<PathBuf>,
    pub toolchain_dirs: Vec<PathBuf>,
    pub policy: GlobalPolicy,
    pub engine: Arc<PolicyEngine>,
    pub audit: Arc<AuditLog>,
    pub token_broker: Arc<TokenBroker>,
    pub cancel: CancellationToken,
    pub(crate) registry_placeholders: BTreeMap<String, String>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) applied_acls: Mutex<Vec<(PathBuf, bool)>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) proxy: Mutex<Option<EgressProxy>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) wfp_lease: Mutex<Option<WfpLease>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) cred_server_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub(crate) pool_lease: Mutex<Option<PoolLease>>,
    #[cfg(windows)]
    pub(crate) active_jobs: Mutex<Vec<Arc<win32_job::JobObjectHandle>>>,
    #[cfg(unix)]
    pub(crate) active_pids: Mutex<Vec<u32>>,
    pub(crate) cleaned: std::sync::atomic::AtomicBool,
}

impl SlotHandle {
    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// Async wait handle for a spawned sandboxed process.
#[async_trait::async_trait]
pub trait SandboxedWait: Send + Sync {
    async fn wait(&self) -> Result<Option<i32>>;
    fn pid(&self) -> Option<u32>;
}

/// Spawned sandboxed process with host-owned pipes.
pub struct SandboxedProcess {
    pub pid: Option<u32>,
    pub stdout: Box<dyn AsyncRead + Unpin + Send>,
    pub stderr: Box<dyn AsyncRead + Unpin + Send>,
    pub stdin: Option<Box<dyn AsyncWrite + Unpin + Send>>,
    pub waiter: Box<dyn SandboxedWait>,
}

/// Platform-agnostic sandbox backend trait (§3).
pub trait SandboxBackend: Send + Sync {
    fn kind(&self) -> BackendKind;
    fn prepare_slot(&self, cfg: &SandboxConfig) -> Result<SlotHandle>;
    fn spawn(&self, slot: &SlotHandle, cmd: &CommandSpec) -> Result<SandboxedProcess>;
    fn kill_tree(&self, slot: &SlotHandle) -> Result<()>;
    fn cleanup_slot(&self, slot: &SlotHandle) -> Result<()>;
}

/// Selects and constructs the configured backend. Fail-closed: never silently
/// substitutes an unsandboxed host runner or an unrequested backend.
pub fn select_backend(policy: &GlobalPolicy) -> Result<Arc<dyn SandboxBackend>> {
    policy.validate()?;
    match policy.backend.preferred {
        #[cfg(windows)]
        BackendKind::Win32AppContainer => Ok(Arc::new(win32_appcontainer::Win32AppContainerBackend)),
        #[cfg(windows)]
        BackendKind::WinMxc => {
            let backend = win_mxc::WinMxcBackend::probe()?;
            Ok(Arc::new(backend))
        }
        #[cfg(windows)]
        BackendKind::Wsl2 => {
            let backend = wsl2::Wsl2HeavyBackend::probe()?;
            Ok(Arc::new(backend))
        }
        #[cfg(unix)]
        BackendKind::UnixBwrap => Ok(Arc::new(unix::UnixBackend::bwrap()?)),
        #[cfg(unix)]
        BackendKind::MacosSeatbelt => Ok(Arc::new(unix::UnixBackend::seatbelt()?)),
        other => Err(SandboxError::UnsupportedBackend(format!(
            "backend `{}` is not supported on this operating system",
            other.as_str()
        ))),
    }
}
