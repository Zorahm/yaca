//! Default Windows backend: `Win32AppContainerBackend`.
//!
//! Combines:
//! - Reusable AppContainer slot pool (`Yaca.Sandbox.Slot0`..`Slot3`)
//! - Strict default-deny NTFS DACLs with explicit `DENY Write` on `.yaca` / `.git`
//! - Job Object + IOCP auditing and atomic `kill_tree()` kill-switch
//! - Optional host Egress Proxy + WFP loopback broker (`AllowlistProxy` mode)
//! - Host Named Pipe Credential Broker (`PIPE_REJECT_REMOTE_CLIENTS`, no impersonation)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use tokio_util::sync::CancellationToken;

use super::win32_acl;
use super::win32_job::JobObjectHandle;
use super::win32_process;
use super::{CommandSpec, SandboxBackend, SandboxConfig, SandboxedProcess, SlotHandle};
use crate::audit::AuditEvent;
use crate::config::{BackendKind, NetworkMode};
use crate::cred::pipe_server;
use crate::error::{Result, SandboxError};
use crate::net::proxy::EgressProxy;
use crate::net::wfp_client;
use crate::paths;
use crate::pool::SlotPool;
use crate::shell::{self, EnvSpec};

pub struct Win32AppContainerBackend;

impl SandboxBackend for Win32AppContainerBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Win32AppContainer
    }

    fn prepare_slot(&self, cfg: &SandboxConfig) -> Result<SlotHandle> {
        cfg.policy.validate()?;

        let pool = SlotPool::new(cfg.home.clone(), cfg.policy.backend.pool_size);
        let mut lease = pool.acquire(&cfg.session_id, &cfg.project_root)?;
        let slot_index = lease.index();
        let profile_name = lease.profile_name().to_string();

        let owned_sid = win32_process::ensure_profile(&profile_name)?;
        let sid_str = owned_sid.to_string_sid()?;
        let _ = pool.record_sid(slot_index, &sid_str);

        let slot_dir = paths::slot_dir(&cfg.home, slot_index);
        let slot_temp = paths::slot_temp_dir(&cfg.home, slot_index);
        let slot_caches = paths::slot_caches_dir(&cfg.home, slot_index);
        let slot_home = paths::slot_home_dir(&cfg.home, slot_index);

        // Clean per-slot temp on every acquisition; keep caches for build speed.
        if slot_temp.exists() {
            let _ = std::fs::remove_dir_all(&slot_temp);
        }
        std::fs::create_dir_all(&slot_temp)?;
        std::fs::create_dir_all(slot_caches.join("cargo-target"))?;
        std::fs::create_dir_all(slot_caches.join("npm"))?;
        std::fs::create_dir_all(slot_caches.join("pip"))?;
        std::fs::create_dir_all(slot_home.join("AppData").join("Local"))?;
        std::fs::create_dir_all(slot_home.join("AppData").join("Roaming"))?;

        // Restrict RWX solely to this slot's own folder (never parent `%LOCALAPPDATA%\Yaca`).
        win32_acl::configure_slot_dir_dacl(&slot_dir, owned_sid.as_psid())?;

        let mut applied_acls: Vec<(PathBuf, bool)> = Vec::new();
        let rollback_acls = |acls: &[(PathBuf, bool)]| {
            for (p, was_protected) in acls.iter().rev() {
                let _ = if *was_protected {
                    win32_acl::revoke_protected_sid(p, owned_sid.as_psid())
                } else {
                    win32_acl::revoke_sid(p, owned_sid.as_psid())
                };
            }
        };

        // Toolchains RX.
        let mut toolchain_dirs = Vec::new();
        for raw in &cfg.policy.toolchains.read_execute {
            let dir = paths::expand_env_path(raw);
            if dir.exists() {
                if let Ok(added) = win32_acl::ensure_read_execute(&dir, owned_sid.as_psid()) {
                    if added {
                        applied_acls.push((dir.clone(), false));
                    }
                }
                toolchain_dirs.push(dir);
            }
        }

        // Locate companion `yaca-cred-helper.exe` beside the host executable if present.
        let cred_helper_exe = find_cred_helper_exe();
        if let Some(helper) = &cred_helper_exe {
            if let Some(parent) = helper.parent() {
                if let Ok(added) = win32_acl::ensure_read_execute(parent, owned_sid.as_psid()) {
                    if added {
                        applied_acls.push((parent.to_path_buf(), false));
                    }
                }
            }
        }

        // Project root and extra approved write roots: RWX (Modify without DELETE_CHILD).
        if let Err(err) = win32_acl::grant_modify(&cfg.project_root, owned_sid.as_psid()) {
            rollback_acls(&applied_acls);
            lease.release();
            return Err(err);
        }
        applied_acls.push((cfg.project_root.clone(), false));

        for extra in &cfg.extra_roots {
            if extra.exists() {
                if let Err(err) = win32_acl::grant_modify(extra, owned_sid.as_psid()) {
                    rollback_acls(&applied_acls);
                    lease.release();
                    return Err(err);
                }
                applied_acls.push((extra.clone(), false));
            }
        }

        for approved in &cfg.engine.grants_snapshot().filesystem.extra_write_paths {
            let dir = paths::expand_env_path(approved);
            if dir.exists() {
                if let Ok(()) = win32_acl::grant_modify(&dir, owned_sid.as_psid()) {
                    applied_acls.push((dir, false));
                }
            }
        }

        // Explicit DENY Write/Delete + protected read-only DACL on repo control paths (§4.2).
        for protected in protected_repo_paths(&cfg.project_root) {
            if protected.exists() {
                if let Err(err) =
                    win32_acl::deny_write_and_delete(&protected, owned_sid.as_psid())
                {
                    rollback_acls(&applied_acls);
                    lease.release();
                    return Err(err);
                }
                applied_acls.push((protected, true));
            }
        }

        let cancel = CancellationToken::new();

        // Issue session placeholder tokens for package-manager reverse proxies.
        let mut registry_placeholders = BTreeMap::new();
        for kind in ["npm", "crates", "pypi"] {
            let placeholder = cfg
                .token_broker
                .issue_registry_placeholder(&cfg.session_id, kind);
            registry_placeholders.insert(kind.to_string(), placeholder);
        }

        // Online mode: start Egress Proxy + WFP loopback rule (FAIL-CLOSED!).
        let mut proxy_opt = None;
        let mut proxy_port = None;
        let mut wfp_lease_opt = None;

        if cfg.network_mode == NetworkMode::AllowlistProxy {
            let started = start_proxy_sync(
                cfg.engine.clone(),
                cfg.audit.clone(),
                cfg.escalations.clone(),
                cfg.token_broker.clone(),
                slot_index,
                cancel.clone(),
            );
            let proxy = match started {
                Ok(p) => p,
                Err(err) => {
                    rollback_acls(&applied_acls);
                    lease.release();
                    return Err(SandboxError::FailClosed(format!(
                        "egress proxy failed to start: {err}"
                    )));
                }
            };
            let port = proxy.port();
            let wfp = match wfp_client::open_loopback(&sid_str, port) {
                Ok(w) => w,
                Err(err) => {
                    proxy.shutdown();
                    rollback_acls(&applied_acls);
                    lease.release();
                    return Err(SandboxError::FailClosed(format!(
                        "WFP loopback broker unavailable (install/start yaca-net-broker or switch to Offline mode): {err}"
                    )));
                }
            };
            proxy_port = Some(port);
            proxy_opt = Some(proxy);
            wfp_lease_opt = Some(wfp);
        }

        // Start host Credential Broker Named Pipe restricted to host user + SlotN SID.
        let cred_pipe_name = pipe_server::pipe_name_for_session(&cfg.session_id);
        let cred_server_task = match pipe_server::spawn_cred_pipe_server(
            cred_pipe_name.clone(),
            sid_str.clone(),
            cfg.engine.clone(),
            cfg.audit.clone(),
            cfg.escalations.clone(),
            cfg.token_broker.clone(),
            slot_index,
            cancel.clone(),
        ) {
            Ok(task) => Some(task),
            Err(err) => {
                tracing::warn!(%err, "credential broker pipe failed to start; git askpass disabled");
                None
            }
        };

        cfg.audit.record(
            Some(slot_index),
            AuditEvent::SlotPrepared {
                project_root: cfg.project_root.to_string_lossy().into_owned(),
                sid: sid_str.clone(),
                network_mode: cfg.network_mode.as_str().to_string(),
                backend: self.kind().as_str().to_string(),
            },
        );

        Ok(SlotHandle {
            session_id: cfg.session_id.clone(),
            slot_index,
            sid: sid_str,
            backend: self.kind(),
            network_mode: cfg.network_mode,
            shell: cfg.shell.clone(),
            project_root: cfg.project_root.clone(),
            slot_dir,
            slot_temp,
            slot_caches,
            slot_home,
            proxy_port,
            cred_pipe: cred_server_task.as_ref().map(|_| cred_pipe_name),
            cred_helper_exe,
            toolchain_dirs,
            policy: cfg.policy.clone(),
            engine: cfg.engine.clone(),
            audit: cfg.audit.clone(),
            token_broker: cfg.token_broker.clone(),
            cancel,
            registry_placeholders,
            applied_acls: Mutex::new(applied_acls),
            proxy: Mutex::new(proxy_opt),
            wfp_lease: Mutex::new(wfp_lease_opt),
            cred_server_task: Mutex::new(cred_server_task),
            pool_lease: Mutex::new(Some(lease)),
            active_jobs: Mutex::new(Vec::new()),
            cleaned: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn spawn(&self, slot: &SlotHandle, cmd: &CommandSpec) -> Result<SandboxedProcess> {
        if slot.is_cancelled() {
            return Err(SandboxError::FailClosed(
                "sandbox slot has been terminated".into(),
            ));
        }

        let owned_sid = win32_acl::OwnedSid::parse(&slot.sid)?;
        let grants = slot.engine.grants_snapshot();
        let env = shell::build_sanitized_env(&EnvSpec {
            slot_home: &slot.slot_home,
            slot_temp: &slot.slot_temp,
            slot_caches: &slot.slot_caches,
            network_mode: slot.network_mode,
            proxy_port: slot.proxy_port,
            grants: &grants,
            cred_pipe: slot.cred_pipe.as_deref(),
            cred_helper_exe: slot.cred_helper_exe.as_deref(),
            session_id: &slot.session_id,
            registry_placeholders: &slot.registry_placeholders,
            toolchain_dirs: &slot.toolchain_dirs,
            extra: &cmd.extra_env,
        });

        let job = JobObjectHandle::create(&slot.policy.limits, slot.slot_index, slot.audit.clone())?;
        let grant_private_net = slot.network_mode == NetworkMode::AllowlistProxy
            && slot.proxy_port.is_some();

        let spawned = win32_process::spawn_in_appcontainer(
            owned_sid.as_psid(),
            grant_private_net,
            &slot.shell,
            &cmd.command,
            &cmd.cwd,
            &env,
            job.clone(),
        )?;

        slot.active_jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(job);

        if let Some(pid) = spawned.pid {
            slot.audit.record(
                Some(slot.slot_index),
                AuditEvent::ProcessSpawned {
                    pid,
                    image_path: slot.shell.exe_path().to_string_lossy().into_owned(),
                    command_line: Some(crate::audit::truncate_preview(&cmd.command, 512)),
                },
            );
        }

        Ok(spawned)
    }

    fn kill_tree(&self, slot: &SlotHandle) -> Result<()> {
        // 1. Synchronously cancel proxy, cred pipe, and session tokens (§8).
        slot.cancel.cancel();
        slot.token_broker.invalidate_session(&slot.session_id);

        if let Some(proxy) = slot
            .proxy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            proxy.shutdown();
        }
        if let Some(task) = slot
            .cred_server_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            task.abort();
        }
        // Drop WFP lease immediately so the loopback pinhole closes.
        let _ = slot
            .wfp_lease
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();

        // 2. Terminate every Job Object atomically.
        let jobs = std::mem::take(
            &mut *slot
                .active_jobs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let count = jobs.len();
        for job in jobs {
            let _ = job.terminate();
            job.shutdown_monitor();
        }

        slot.audit.record(
            Some(slot.slot_index),
            AuditEvent::KillSwitchTriggered {
                reason: "kill_tree".into(),
                jobs_terminated: count,
            },
        );
        Ok(())
    }

    fn cleanup_slot(&self, slot: &SlotHandle) -> Result<()> {
        if slot.cleaned.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let _ = self.kill_tree(slot);

        // Revoke SlotN SID ACEs in reverse order (protected subpaths before project root).
        if let Ok(owned_sid) = win32_acl::OwnedSid::parse(&slot.sid) {
            let acls = std::mem::take(
                &mut *slot
                    .applied_acls
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            for (path, was_protected) in acls.iter().rev() {
                let res = if *was_protected {
                    win32_acl::revoke_protected_sid(path, owned_sid.as_psid())
                } else {
                    win32_acl::revoke_sid(path, owned_sid.as_psid())
                };
                if let Err(err) = res {
                    tracing::warn!(%err, path = %path.display(), "failed to revoke sandbox ACE");
                }
            }
        }

        slot.audit.record(
            Some(slot.slot_index),
            AuditEvent::SlotCleaned {
                project_root: slot.project_root.to_string_lossy().into_owned(),
                sid: slot.sid.clone(),
            },
        );

        if let Some(mut lease) = slot
            .pool_lease
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            lease.release();
        }
        Ok(())
    }
}

fn protected_repo_paths(project_root: &Path) -> Vec<PathBuf> {
    let mut paths_out = vec![
        project_root.join(".yaca"),
        project_root.join(".git").join("hooks"),
        project_root.join(".git").join("config"),
        project_root.join(".gitattributes"),
        project_root.join(".gitmodules"),
    ];
    // Linked worktrees / submodules use a `.git` pointer file.
    let dot_git = project_root.join(".git");
    if dot_git.is_file() {
        paths_out.push(dot_git);
    }
    paths_out
}

fn find_cred_helper_exe() -> Option<PathBuf> {
    let current = std::env::current_exe().ok()?;
    let candidate = current.parent()?.join("yaca-cred-helper.exe");
    candidate.is_file().then_some(candidate)
}

fn start_proxy_sync(
    engine: std::sync::Arc<crate::policy::PolicyEngine>,
    audit: std::sync::Arc<crate::audit::AuditLog>,
    escalations: std::sync::Arc<dyn crate::policy::EscalationHandler>,
    token_broker: std::sync::Arc<crate::cred::TokenBroker>,
    slot_index: u32,
    cancel: CancellationToken,
) -> Result<EgressProxy> {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        tokio::task::block_in_place(|| {
            handle.block_on(EgressProxy::start(
                engine,
                audit,
                escalations,
                token_broker,
                slot_index,
                cancel,
            ))
        })
    } else {
        let rt = tokio::runtime::Runtime::new()?;
        rt.block_on(EgressProxy::start(
            engine,
            audit,
            escalations,
            token_broker,
            slot_index,
            cancel,
        ))
    }
}
