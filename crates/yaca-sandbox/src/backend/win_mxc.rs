//! Optional Windows 11 24H2+ backend wrapping Microsoft Execution Containers (`mxc.exe`).
//!
//! Opt-in only (`preferred = "win-mxc"` in `policy.toml`) due to Microsoft
//! telemetry in MXC components. Fails closed if the host OS build is older than
//! 24H2 (26100) or `mxc.exe` is not installed.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::{CommandSpec, SandboxBackend, SandboxConfig, SandboxedProcess, SandboxedWait, SlotHandle};
use crate::config::{BackendKind, NetworkMode};
use crate::error::{Result, SandboxError};

const WIN11_24H2_BUILD: u32 = 26100;

pub struct WinMxcBackend {
    mxc_exe: PathBuf,
}

impl WinMxcBackend {
    pub fn probe() -> Result<Self> {
        let build = windows_build_number().unwrap_or(0);
        if build < WIN11_24H2_BUILD {
            return Err(SandboxError::UnsupportedBackend(format!(
                "win-mxc requires Windows 11 24H2+ (build >= {WIN11_24H2_BUILD}), detected build {build}; \
                 use `win32-appcontainer`"
            )));
        }
        let mxc_exe = find_on_path("mxc.exe").ok_or_else(|| {
            SandboxError::UnsupportedBackend(
                "win-mxc was selected in policy.toml, but `mxc.exe` was not found on PATH; \
                 install MXC or switch to `win32-appcontainer`"
                    .into(),
            )
        })?;
        Ok(WinMxcBackend { mxc_exe })
    }
}

impl SandboxBackend for WinMxcBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::WinMxc
    }

    fn prepare_slot(&self, cfg: &SandboxConfig) -> Result<SlotHandle> {
        let pool = crate::pool::SlotPool::new(cfg.home.clone(), cfg.policy.backend.pool_size);
        let lease = pool.acquire(&cfg.session_id, &cfg.project_root)?;
        let slot_index = lease.index();
        let slot_dir = crate::paths::slot_dir(&cfg.home, slot_index);
        let slot_temp = crate::paths::slot_temp_dir(&cfg.home, slot_index);
        let slot_caches = crate::paths::slot_caches_dir(&cfg.home, slot_index);
        let slot_home = crate::paths::slot_home_dir(&cfg.home, slot_index);
        std::fs::create_dir_all(&slot_temp)?;
        std::fs::create_dir_all(&slot_caches)?;
        std::fs::create_dir_all(&slot_home)?;

        Ok(SlotHandle {
            session_id: cfg.session_id.clone(),
            slot_index,
            sid: format!("mxc-slot-{slot_index}"),
            backend: BackendKind::WinMxc,
            network_mode: cfg.network_mode,
            shell: cfg.shell.clone(),
            project_root: cfg.project_root.clone(),
            slot_dir,
            slot_temp,
            slot_caches,
            slot_home,
            proxy_port: None,
            cred_pipe: None,
            cred_helper_exe: None,
            toolchain_dirs: Vec::new(),
            policy: cfg.policy.clone(),
            engine: cfg.engine.clone(),
            audit: cfg.audit.clone(),
            token_broker: cfg.token_broker.clone(),
            cancel: tokio_util::sync::CancellationToken::new(),
            registry_placeholders: Default::default(),
            applied_acls: Default::default(),
            proxy: Default::default(),
            wfp_lease: Default::default(),
            cred_server_task: Default::default(),
            pool_lease: std::sync::Mutex::new(Some(lease)),
            active_jobs: Default::default(),
            cleaned: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn spawn(&self, slot: &SlotHandle, cmd: &CommandSpec) -> Result<SandboxedProcess> {
        let mut command = tokio::process::Command::new(&self.mxc_exe);
        command.arg("run").arg("--cwd").arg(&cmd.cwd);
        command.arg("--rw").arg(&slot.project_root);
        command.arg("--rw").arg(&slot.slot_temp);
        if slot.network_mode == NetworkMode::Offline {
            command.arg("--no-network");
        }
        command.arg("--").arg(&cmd.command);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command.kill_on_drop(true);
        let mut child = command.spawn()?;
        let pid = child.id();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| SandboxError::FailClosed("mxc stdout pipe missing".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| SandboxError::FailClosed("mxc stderr pipe missing".into()))?;
        let stdin = child.stdin.take();
        Ok(SandboxedProcess {
            pid,
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            stdin: stdin.map(|s| Box::new(s) as _),
            waiter: Box::new(TokioWaiter(tokio::sync::Mutex::new(child), pid)),
        })
    }

    fn kill_tree(&self, slot: &SlotHandle) -> Result<()> {
        slot.cancel.cancel();
        let jobs = std::mem::take(
            &mut *slot
                .active_jobs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for job in jobs {
            let _ = job.terminate();
            job.shutdown_monitor();
        }
        Ok(())
    }

    fn cleanup_slot(&self, slot: &SlotHandle) -> Result<()> {
        let _ = self.kill_tree(slot);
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

struct TokioWaiter(tokio::sync::Mutex<tokio::process::Child>, Option<u32>);

#[async_trait::async_trait]
impl SandboxedWait for TokioWaiter {
    async fn wait(&self) -> Result<Option<i32>> {
        let status = self.0.lock().await.wait().await?;
        Ok(status.code())
    }

    fn pid(&self) -> Option<u32> {
        self.1
    }
}

fn find_on_path(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

fn windows_build_number() -> Option<u32> {
    let out = Command::new("cmd.exe")
        .args(["/C", "ver"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // Format: `Microsoft Windows [Version 10.0.26200.xxxx]`
    let version = text.split("Version ").nth(1)?;
    let build_str = version.split('.').nth(2)?;
    build_str.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok()
}
