//! Optional heavy tier backend executing commands inside WSL2 (`preferred = "wsl2"`).
//!
//! Uses `wsl.exe` with `unshare -rn` when in Offline mode and wraps `wsl.exe`
//! in a Windows Job Object for clean `kill_tree()` termination.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::win32_job::JobObjectHandle;
use super::{CommandSpec, SandboxBackend, SandboxConfig, SandboxedProcess, SandboxedWait, SlotHandle};
use crate::config::{BackendKind, NetworkMode};
use crate::error::{Result, SandboxError};

pub struct Wsl2HeavyBackend {
    wsl_exe: PathBuf,
}

impl Wsl2HeavyBackend {
    pub fn probe() -> Result<Self> {
        let wsl_exe = std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join("System32").join("wsl.exe"))
            .filter(|p| p.is_file())
            .or_else(|| {
                let path = std::env::var_os("PATH")?;
                std::env::split_paths(&path)
                    .map(|d| d.join("wsl.exe"))
                    .find(|p| p.is_file())
            })
            .ok_or_else(|| {
                SandboxError::UnsupportedBackend(
                    "wsl2 backend requested, but `wsl.exe` was not found".into(),
                )
            })?;

        let status = Command::new(&wsl_exe)
            .args(["--list", "--quiet"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| SandboxError::UnsupportedBackend(format!("wsl.exe failed: {e}")))?;
        if !status.status.success() || status.stdout.is_empty() {
            return Err(SandboxError::UnsupportedBackend(
                "wsl2 backend requested, but no WSL2 distribution is installed".into(),
            ));
        }
        Ok(Wsl2HeavyBackend { wsl_exe })
    }
}

impl SandboxBackend for Wsl2HeavyBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Wsl2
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
            sid: format!("wsl2-slot-{slot_index}"),
            backend: BackendKind::Wsl2,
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
        let wsl_cwd = windows_to_wsl_path(&cmd.cwd);
        let mut command = tokio::process::Command::new(&self.wsl_exe);
        command.args(["--cd", &wsl_cwd, "--"]);
        if slot.network_mode == NetworkMode::Offline {
            command.args(["unshare", "-rn", "sh", "-c", &cmd.command]);
        } else {
            command.args(["sh", "-c", &cmd.command]);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let pid = child.id();

        if let Some(raw_pid) = pid {
            if let Ok(job) =
                JobObjectHandle::create(&slot.policy.limits, slot.slot_index, slot.audit.clone())
            {
                unsafe {
                    use windows_sys::Win32::Foundation::CloseHandle;
                    use windows_sys::Win32::System::Threading::{
                        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
                    };
                    let handle = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, raw_pid);
                    if !handle.is_null() {
                        let _ = job.assign_process(handle);
                        CloseHandle(handle);
                    }
                }
                slot.active_jobs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(job);
            }
        }

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| SandboxError::FailClosed("wsl stdout pipe missing".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| SandboxError::FailClosed("wsl stderr pipe missing".into()))?;
        let stdin = child.stdin.take();
        Ok(SandboxedProcess {
            pid,
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            stdin: stdin.map(|s| Box::new(s) as _),
            waiter: Box::new(WslWaiter(tokio::sync::Mutex::new(child), pid)),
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

struct WslWaiter(tokio::sync::Mutex<tokio::process::Child>, Option<u32>);

#[async_trait::async_trait]
impl SandboxedWait for WslWaiter {
    async fn wait(&self) -> Result<Option<i32>> {
        let status = self.0.lock().await.wait().await?;
        Ok(status.code())
    }

    fn pid(&self) -> Option<u32> {
        self.1
    }
}

/// Converts `C:\foo\bar` -> `/mnt/c/foo/bar`.
pub fn windows_to_wsl_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let raw = raw.strip_prefix("//?/").unwrap_or(&raw);
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        let drive = (raw.as_bytes()[0] as char).to_ascii_lowercase();
        let rest = &raw[2..];
        format!("/mnt/{drive}{rest}")
    } else {
        raw.to_string()
    }
}
