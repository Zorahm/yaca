//! Unix parity backend implementing [`SandboxBackend`] using Bubblewrap (Linux)
//! or Seatbelt `sandbox-exec` (macOS).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;

use super::{CommandSpec, SandboxBackend, SandboxConfig, SandboxedProcess, SandboxedWait, SlotHandle};
use crate::config::{BackendKind, NetworkMode};
use crate::error::{Result, SandboxError};
use crate::paths;
use crate::pool::SlotPool;
use crate::shell::{self, EnvSpec};

pub struct UnixBackend {
    kind: BackendKind,
    launcher: PathBuf,
}

impl UnixBackend {
    pub fn bwrap() -> Result<Self> {
        let path = std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .map(|d| d.join("bwrap"))
            .find(|p| p.is_file())
            .ok_or_else(|| {
                SandboxError::FailClosed(
                    "OS sandbox requires `bwrap` (bubblewrap) on Linux".into(),
                )
            })?;
        Ok(UnixBackend {
            kind: BackendKind::UnixBwrap,
            launcher: path,
        })
    }

    pub fn seatbelt() -> Result<Self> {
        let path = PathBuf::from("/usr/bin/sandbox-exec");
        if !path.is_file() {
            return Err(SandboxError::FailClosed(
                "OS sandbox requires `/usr/bin/sandbox-exec` on macOS".into(),
            ));
        }
        Ok(UnixBackend {
            kind: BackendKind::MacosSeatbelt,
            launcher: path,
        })
    }
}

impl SandboxBackend for UnixBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }

    fn prepare_slot(&self, cfg: &SandboxConfig) -> Result<SlotHandle> {
        let pool = SlotPool::new(cfg.home.clone(), cfg.policy.backend.pool_size);
        let lease = pool.acquire(&cfg.session_id, &cfg.project_root)?;
        let slot_index = lease.index();
        let slot_dir = paths::slot_dir(&cfg.home, slot_index);
        let slot_temp = paths::slot_temp_dir(&cfg.home, slot_index);
        let slot_caches = paths::slot_caches_dir(&cfg.home, slot_index);
        let slot_home = paths::slot_home_dir(&cfg.home, slot_index);
        if slot_temp.exists() {
            let _ = std::fs::remove_dir_all(&slot_temp);
        }
        std::fs::create_dir_all(&slot_temp)?;
        std::fs::create_dir_all(&slot_caches)?;
        std::fs::create_dir_all(&slot_home)?;

        Ok(SlotHandle {
            session_id: cfg.session_id.clone(),
            slot_index,
            sid: format!("unix-slot-{slot_index}"),
            backend: self.kind,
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
            active_pids: Default::default(),
            cleaned: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn spawn(&self, slot: &SlotHandle, cmd: &CommandSpec) -> Result<SandboxedProcess> {
        let grants = slot.engine.grants_snapshot();
        let env = shell::build_sanitized_env(&EnvSpec {
            slot_home: &slot.slot_home,
            slot_temp: &slot.slot_temp,
            slot_caches: &slot.slot_caches,
            network_mode: slot.network_mode,
            proxy_port: slot.proxy_port,
            grants: &grants,
            cred_pipe: None,
            cred_helper_exe: None,
            session_id: &slot.session_id,
            registry_placeholders: &slot.registry_placeholders,
            toolchain_dirs: &slot.toolchain_dirs,
            extra: &cmd.extra_env,
        });

        let mut command = match self.kind {
            BackendKind::UnixBwrap => {
                let mut c = tokio::process::Command::new(&self.launcher);
                c.args(["--die-with-parent", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
                if slot.network_mode == NetworkMode::Offline {
                    c.arg("--unshare-net");
                }
                c.arg("--bind").arg(&slot.project_root).arg(&slot.project_root);
                c.arg("--bind").arg(&slot.slot_temp).arg(&slot.slot_temp);
                c.arg("--bind").arg(&slot.slot_caches).arg(&slot.slot_caches);
                c.arg("--bind").arg(&slot.slot_home).arg(&slot.slot_home);
                for rel in [".yaca", ".git/hooks", ".git/config"] {
                    let p = slot.project_root.join(rel);
                    if p.exists() {
                        c.arg("--ro-bind").arg(&p).arg(&p);
                    }
                }
                if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                    for rel in [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".config/gh"] {
                        let dir = home.join(rel);
                        if dir.is_dir() {
                            c.arg("--tmpfs").arg(&dir);
                        }
                    }
                }
                c.arg("--chdir").arg(&cmd.cwd).args(["--", slot.shell.exe_path().to_str().unwrap_or("/bin/sh"), "-c", &cmd.command]);
                c
            }
            BackendKind::MacosSeatbelt => {
                let profile = seatbelt_profile(&slot.project_root, &slot.slot_temp, slot.network_mode);
                let mut c = tokio::process::Command::new(&self.launcher);
                c.args(["-p", &profile, slot.shell.exe_path().to_str().unwrap_or("/bin/sh"), "-c", &cmd.command]);
                c.current_dir(&cmd.cwd);
                c
            }
            _ => {
                return Err(SandboxError::UnsupportedBackend(
                    "invalid Unix backend kind".into(),
                ));
            }
        };

        command
            .env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        unsafe {
            command.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }

        let mut child = command.spawn()?;
        let pid = child.id();
        if let Some(p) = pid {
            slot.active_pids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(p);
        }
        let stdout = child.stdout.take().ok_or_else(|| SandboxError::FailClosed("stdout missing".into()))?;
        let stderr = child.stderr.take().ok_or_else(|| SandboxError::FailClosed("stderr missing".into()))?;
        let stdin = child.stdin.take();

        Ok(SandboxedProcess {
            pid,
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            stdin: stdin.map(|s| Box::new(s) as _),
            waiter: Box::new(UnixWaiter(tokio::sync::Mutex::new(child), pid)),
        })
    }

    fn kill_tree(&self, slot: &SlotHandle) -> Result<()> {
        slot.cancel.cancel();
        let pids = std::mem::take(
            &mut *slot
                .active_pids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for pid in pids {
            if let Ok(pgid) = i32::try_from(pid) {
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
        Ok(())
    }

    fn cleanup_slot(&self, slot: &SlotHandle) -> Result<()> {
        if slot.cleaned.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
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

struct UnixWaiter(tokio::sync::Mutex<tokio::process::Child>, Option<u32>);

#[async_trait::async_trait]
impl SandboxedWait for UnixWaiter {
    async fn wait(&self) -> Result<Option<i32>> {
        let status = self.0.lock().await.wait().await?;
        Ok(status.code())
    }

    fn pid(&self) -> Option<u32> {
        self.1
    }
}

fn seatbelt_profile(project_root: &Path, slot_temp: &Path, network_mode: NetworkMode) -> String {
    let mut lines = vec![
        "(version 1)".to_string(),
        "(allow default)".to_string(),
        "(deny file-write*)".to_string(),
        format!(
            "(allow file-write* (subpath \"{}\") (subpath \"{}\") (subpath \"/dev\"))",
            project_root.to_string_lossy().replace('"', "\\\""),
            slot_temp.to_string_lossy().replace('"', "\\\""),
        ),
    ];
    if network_mode == NetworkMode::Offline {
        lines.push("(deny network*)".to_string());
    }
    for rel in [".yaca", ".git/hooks", ".git/config"] {
        let p = project_root.join(rel);
        lines.push(format!(
            "(deny file-write* (subpath \"{}\"))",
            p.to_string_lossy().replace('"', "\\\"")
        ));
    }
    lines.join("\n")
}
