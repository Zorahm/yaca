//! Fixed slot pool (`Yaca.Sandbox.Slot0`..`SlotN-1`) preventing Windows DWM
//! leaks caused by creating a unique AppContainer SID per command.
//!
//! Coordinates concurrent processes via `<sandbox_home>/pool.lock` and persists
//! ownership in `<sandbox_home>/pool.json`, automatically reclaiming leases
//! whose `owner_pid` is no longer alive.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{Result, SandboxError};
use crate::paths;

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(25);

/// Persisted state of one AppContainer slot inside `pool.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotRecord {
    pub index: u32,
    pub profile_name: String,
    #[serde(default)]
    pub sid: Option<String>,
    #[serde(default)]
    pub owner_pid: Option<u32>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_root: Option<String>,
    #[serde(default)]
    pub leased_at_ms: Option<u64>,
}

impl SlotRecord {
    pub fn profile_name_for(index: u32) -> String {
        format!("Yaca.Sandbox.Slot{index}")
    }
}

/// Manages the fixed pool of reusable sandbox slots.
pub struct SlotPool {
    home: PathBuf,
    pool_size: u32,
}

impl SlotPool {
    pub fn new(home: PathBuf, pool_size: u32) -> Self {
        SlotPool {
            home,
            pool_size: pool_size.clamp(1, 16),
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Reads the current snapshot of `pool.json` (initializing empty records if absent).
    pub fn snapshot(&self) -> Result<Vec<SlotRecord>> {
        std::fs::create_dir_all(&self.home)?;
        let _lock = PoolFileLock::acquire(&paths::pool_lock_path(&self.home))?;
        self.load_records()
    }

    /// Leases a free slot (reclaiming stale leases from dead PIDs) and returns
    /// an RAII [`PoolLease`] that releases it on drop.
    pub fn acquire(&self, session_id: &str, project_root: &Path) -> Result<PoolLease> {
        std::fs::create_dir_all(&self.home)?;
        let _lock = PoolFileLock::acquire(&paths::pool_lock_path(&self.home))?;
        let mut records = self.load_records()?;

        // Ensure records cover `0..self.pool_size`.
        for idx in 0..self.pool_size {
            if !records.iter().any(|r| r.index == idx) {
                records.push(SlotRecord {
                    index: idx,
                    profile_name: SlotRecord::profile_name_for(idx),
                    sid: None,
                    owner_pid: None,
                    session_id: None,
                    project_root: None,
                    leased_at_ms: None,
                });
            }
        }
        records.sort_by_key(|r| r.index);

        // Reclaim any slot whose owning process has exited.
        for rec in &mut records {
            if let Some(pid) = rec.owner_pid {
                if !is_pid_alive(pid) {
                    rec.owner_pid = None;
                    rec.session_id = None;
                    rec.project_root = None;
                    rec.leased_at_ms = None;
                }
            }
        }

        let Some(chosen) = records
            .iter_mut()
            .find(|r| r.index < self.pool_size && r.owner_pid.is_none())
        else {
            return Err(SandboxError::PoolExhausted);
        };

        let index = chosen.index;
        let profile_name = chosen.profile_name.clone();
        chosen.owner_pid = Some(std::process::id());
        chosen.session_id = Some(session_id.to_string());
        chosen.project_root = Some(paths::normalize_path(project_root).to_string_lossy().into_owned());
        chosen.leased_at_ms = Some(paths::now_ms());
        self.save_records(&records)?;

        Ok(PoolLease {
            home: self.home.clone(),
            index,
            profile_name,
            session_id: session_id.to_string(),
            released: false,
        })
    }

    /// Updates the stored SID string for a leased slot.
    pub fn record_sid(&self, index: u32, sid: &str) -> Result<()> {
        let _lock = PoolFileLock::acquire(&paths::pool_lock_path(&self.home))?;
        let mut records = self.load_records()?;
        if let Some(rec) = records.iter_mut().find(|r| r.index == index) {
            rec.sid = Some(sid.to_string());
            self.save_records(&records)?;
        }
        Ok(())
    }

    fn load_records(&self) -> Result<Vec<SlotRecord>> {
        let path = paths::pool_path(&self.home);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| SandboxError::Config(format!("failed to parse pool.json: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn save_records(&self, records: &[SlotRecord]) -> Result<()> {
        let path = paths::pool_path(&self.home);
        let text = serde_json::to_string_pretty(records)
            .map_err(|e| SandboxError::Config(e.to_string()))?;
        paths::write_atomic(&path, text.as_bytes())
    }
}

/// RAII lease over one reusable slot in `pool.json`.
pub struct PoolLease {
    home: PathBuf,
    index: u32,
    profile_name: String,
    session_id: String,
    released: bool,
}

impl PoolLease {
    pub fn index(&self) -> u32 {
        self.index
    }

    pub fn profile_name(&self) -> &str {
        &self.profile_name
    }

    pub fn release(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let Ok(_lock) = PoolFileLock::acquire(&paths::pool_lock_path(&self.home)) else {
            return;
        };
        let path = paths::pool_path(&self.home);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let Ok(mut records) = serde_json::from_str::<Vec<SlotRecord>>(&text) else {
            return;
        };
        if let Some(rec) = records.iter_mut().find(|r| {
            r.index == self.index
                && r.owner_pid == Some(std::process::id())
                && r.session_id.as_deref() == Some(self.session_id.as_str())
        }) {
            rec.owner_pid = None;
            rec.session_id = None;
            rec.project_root = None;
            rec.leased_at_ms = None;
            if let Ok(json) = serde_json::to_string_pretty(&records) {
                let _ = paths::write_atomic(&path, json.as_bytes());
            }
        }
    }
}

impl Drop for PoolLease {
    fn drop(&mut self) {
        self.release();
    }
}

struct PoolFileLock {
    path: PathBuf,
    _file: File,
}

impl PoolFileLock {
    fn acquire(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let deadline = Instant::now() + LOCK_TIMEOUT;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(file) => {
                    return Ok(PoolFileLock {
                        path: path.to_path_buf(),
                        _file: file,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Break stale lock files left by a crashed process.
                    if let Ok(meta) = std::fs::metadata(path) {
                        if let Ok(modified) = meta.modified() {
                            if modified.elapsed().unwrap_or_default() > LOCK_TIMEOUT {
                                let _ = std::fs::remove_file(path);
                                continue;
                            }
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err(SandboxError::Config(
                            "timed out waiting for sandbox pool.lock".into(),
                        ));
                    }
                    std::thread::sleep(LOCK_POLL);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for PoolFileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(windows)]
fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code == STILL_ACTIVE as u32
    }
}

#[cfg(unix)]
fn is_pid_alive(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    if raw <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks whether the process exists.
    let rc = unsafe { libc::kill(raw, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_leases_reuses_and_reclaims_dead_pid_slots() {
        let home = std::env::temp_dir().join(format!(
            "yaca-sandbox-pool-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let proj = home.join("proj");
        std::fs::create_dir_all(&proj).unwrap();

        let pool = SlotPool::new(home.clone(), 2);
        let mut s0 = pool.acquire("s-0", &proj).unwrap();
        let s1 = pool.acquire("s-1", &proj).unwrap();
        assert_eq!(s0.index(), 0);
        assert_eq!(s1.index(), 1);
        assert!(matches!(
            pool.acquire("s-2", &proj),
            Err(SandboxError::PoolExhausted)
        ));

        s0.release();
        let s0_again = pool.acquire("s-2", &proj).unwrap();
        assert_eq!(s0_again.index(), 0);
        drop(s0_again);
        drop(s1);

        // Simulate a crashed owner with an impossible PID.
        let fake = vec![
            SlotRecord {
                index: 0,
                profile_name: SlotRecord::profile_name_for(0),
                sid: None,
                owner_pid: Some(999_999_991),
                session_id: Some("dead".into()),
                project_root: None,
                leased_at_ms: Some(1),
            },
            SlotRecord {
                index: 1,
                profile_name: SlotRecord::profile_name_for(1),
                sid: None,
                owner_pid: None,
                session_id: None,
                project_root: None,
                leased_at_ms: None,
            },
        ];
        std::fs::write(
            paths::pool_path(&home),
            serde_json::to_string_pretty(&fake).unwrap(),
        )
        .unwrap();

        let reclaimed = pool.acquire("live", &proj).unwrap();
        assert_eq!(reclaimed.index(), 0);

        drop(reclaimed);
        let _ = std::fs::remove_dir_all(&home);
    }
}
