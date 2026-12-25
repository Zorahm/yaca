//! Windows Job Object guard for spawned shell process trees.
//!
//! Every shell command spawned by Yaca on Windows is placed in a dedicated Job
//! Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and a bounded active
//! process limit. When the [`JobGuard`] is dropped (or if Yaca exits
//! unexpectedly), the Windows kernel terminates the shell and every descendant
//! process it created, preventing orphaned process trees.
//!
//! When OS sandboxing is enabled (`strict_ui = true`), the job additionally
//! applies `JOB_OBJECT_UILIMIT_ALL` to block clipboard, desktop, and window
//! message access from child processes.

#[cfg(windows)]
use std::mem::size_of;
#[cfg(windows)]
use std::ptr;

/// Active process ceiling per shell job to prevent fork bombs from exhausting
/// the host while still allowing large parallel builds (`cargo`, `npm`, etc.).
#[cfg(windows)]
const ACTIVE_PROCESS_LIMIT: u32 = 256;

/// Owning wrapper around a Windows Job Object handle (no-op on non-Windows).
#[cfg(windows)]
pub struct JobGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(not(windows))]
pub struct JobGuard;

#[cfg(not(windows))]
impl Drop for JobGuard {
    fn drop(&mut self) {}
}

// SAFETY: A Windows Job Object HANDLE is an opaque kernel handle safe to move
// across threads and share references to; it is closed once in `Drop`.
#[cfg(windows)]
unsafe impl Send for JobGuard {}
#[cfg(windows)]
unsafe impl Sync for JobGuard {}

#[cfg(windows)]
impl JobGuard {
    /// Creates a Job Object and assigns process `pid` to it.
    ///
    /// Returns `None` if the process already exited or if the host environment
    /// disallows nested job assignment; callers still retain `kill::tree` as
    /// fallback.
    pub fn attach(pid: u32, strict_ui: bool) -> Option<Self> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicUIRestrictions,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
            JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS,
            JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
            JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
        };
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };

        unsafe {
            let job = CreateJobObjectW(ptr::null(), ptr::null());
            if job.is_null() {
                return None;
            }

            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = ACTIVE_PROCESS_LIMIT;

            let configured = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if configured == 0 {
                CloseHandle(job);
                return None;
            }

            if strict_ui {
                let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                    UIRestrictionsClass: JOB_OBJECT_UILIMIT_HANDLES
                        | JOB_OBJECT_UILIMIT_READCLIPBOARD
                        | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                        | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                        | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                        | JOB_OBJECT_UILIMIT_GLOBALATOMS
                        | JOB_OBJECT_UILIMIT_DESKTOP
                        | JOB_OBJECT_UILIMIT_EXITWINDOWS,
                };
                // Best-effort UI isolation: do not fail the job if the host
                // already restricts UI capabilities.
                let _ = SetInformationJobObject(
                    job,
                    JobObjectBasicUIRestrictions,
                    (&ui as *const JOBOBJECT_BASIC_UI_RESTRICTIONS).cast(),
                    size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
                );
            }

            let proc = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if proc.is_null() {
                CloseHandle(job);
                return None;
            }

            let assigned = AssignProcessToJobObject(job, proc);
            CloseHandle(proc);
            if assigned == 0 {
                CloseHandle(job);
                return None;
            }

            Some(JobGuard { handle: job })
        }
    }
}

#[cfg(windows)]
impl Drop for JobGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn job_guard_attaches_and_terminates_process_on_drop() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let mut child = Command::new("powershell.exe")
            .args(["-NoLogo", "-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
            .creation_flags(super::super::shell::CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn child");

        let guard = JobGuard::attach(child.id(), true).expect("attach to job object");
        drop(guard);

        // The kernel terminates the process as soon as the job handle closes.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "process survived job handle close"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
}
