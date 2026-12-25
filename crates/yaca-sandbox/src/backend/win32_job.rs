//! Windows Job Object + IOCP process-tree auditor and hard kill-switch (§7.3, §8).
//!
//! Limits enforced by the Windows kernel:
//! - `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
//! - `JOB_OBJECT_LIMIT_ACTIVE_PROCESS` (default 64)
//! - `JOB_OBJECT_LIMIT_JOB_MEMORY` (default 4096 MB)
//! - `JOBOBJECT_CPU_RATE_CONTROL_INFORMATION` hard cap (default 70%)
//! - `JOB_OBJECT_UILIMIT_*` isolating clipboard, desktop, atoms, handles
//!
//! IOCP monitors `JOB_OBJECT_MSG_NEW_PROCESS` and `EXIT_PROCESS` in real time
//! without administrator privileges and writes every PID + executable path to
//! the host-only JSONL `AuditLog`.

use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{
    CloseHandle, FALSE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::IO::{
    CreateIoCompletionPort, GetQueuedCompletionStatus, PostQueuedCompletionStatus,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectAssociateCompletionPortInformation,
    JobObjectBasicUIRestrictions, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT, JOBOBJECT_BASIC_UI_RESTRICTIONS,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_UILIMIT_DESKTOP,
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
    JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
    JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::audit::{AuditEvent, AuditLog};
use crate::config::LimitsConfig;
use crate::error::{Result, SandboxError};

const JOB_MSG_ACTIVE_PROCESS_ZERO: u32 = 4;
const JOB_MSG_NEW_PROCESS: u32 = 6;
const JOB_MSG_EXIT_PROCESS: u32 = 7;
const JOB_MSG_ABNORMAL_EXIT_PROCESS: u32 = 8;

const KEY_SHUTDOWN: usize = 0;
const KEY_JOB_EVENT: usize = 1;

/// Owned Windows Job Object paired with an IOCP audit thread.
pub struct JobObjectHandle {
    job: HANDLE,
    iocp: HANDLE,
    closed: AtomicBool,
    monitor: Mutex<Option<JoinHandle<()>>>,
}

// SAFETY: Windows Job Object and IOCP handles are kernel handles safe to share across threads.
unsafe impl Send for JobObjectHandle {}
unsafe impl Sync for JobObjectHandle {}

impl JobObjectHandle {
    pub fn create(
        limits: &LimitsConfig,
        slot_index: u32,
        audit: Arc<AuditLog>,
    ) -> Result<Arc<Self>> {
        unsafe {
            let job = CreateJobObjectW(ptr::null(), ptr::null());
            if job.is_null() {
                return Err(SandboxError::last_win32("CreateJobObjectW", "create job"));
            }

            let mut ext: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            ext.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_JOB_MEMORY;
            ext.BasicLimitInformation.ActiveProcessLimit = limits.max_processes;
            ext.JobMemoryLimit = (limits.max_memory_mb as usize).saturating_mul(1024 * 1024);

            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&ext as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == FALSE
            {
                let err = SandboxError::last_win32(
                    "SetInformationJobObject",
                    "JobObjectExtendedLimitInformation",
                );
                CloseHandle(job);
                return Err(err);
            }

            // Hard CPU rate cap (e.g. 70% -> 7000).
            let mut cpu: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION = std::mem::zeroed();
            cpu.ControlFlags =
                JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP;
            cpu.Anonymous.CpuRate = limits.max_cpu_percent.clamp(1, 100) * 100;
            if SetInformationJobObject(
                job,
                JobObjectCpuRateControlInformation,
                (&cpu as *const JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
                size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            ) == FALSE
            {
                tracing::warn!(
                    err = %SandboxError::last_win32("SetInformationJobObject", "CPU rate cap"),
                    "failed to apply CPU hard cap; continuing with memory/process/UI limits"
                );
            }

            // UI restrictions (clipboard, desktop, atoms, handles).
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
            let _ = SetInformationJobObject(
                job,
                JobObjectBasicUIRestrictions,
                (&ui as *const JOBOBJECT_BASIC_UI_RESTRICTIONS).cast(),
                size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
            );

            // Attach IOCP for real-time process-tree audit without admin rights.
            let iocp = CreateIoCompletionPort(INVALID_HANDLE_VALUE, ptr::null_mut(), 0, 1);
            if iocp.is_null() {
                let err = SandboxError::last_win32("CreateIoCompletionPort", "create IOCP");
                CloseHandle(job);
                return Err(err);
            }

            let assoc = JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
                CompletionKey: KEY_JOB_EVENT as *mut _,
                CompletionPort: iocp,
            };
            if SetInformationJobObject(
                job,
                JobObjectAssociateCompletionPortInformation,
                (&assoc as *const JOBOBJECT_ASSOCIATE_COMPLETION_PORT).cast(),
                size_of::<JOBOBJECT_ASSOCIATE_COMPLETION_PORT>() as u32,
            ) == FALSE
            {
                let err = SandboxError::last_win32(
                    "SetInformationJobObject",
                    "JobObjectAssociateCompletionPortInformation",
                );
                CloseHandle(iocp);
                CloseHandle(job);
                return Err(err);
            }

            let iocp_num = iocp as usize;
            let monitor = std::thread::Builder::new()
                .name(format!("yaca-sandbox-iocp-{slot_index}"))
                .spawn(move || run_iocp_loop(iocp_num as HANDLE, slot_index, audit))
                .ok();

            Ok(Arc::new(JobObjectHandle {
                job,
                iocp,
                closed: AtomicBool::new(false),
                monitor: Mutex::new(monitor),
            }))
        }
    }

    /// Assigns a suspended process handle to this Job Object. Fail-closed on error.
    pub(crate) fn assign_process(&self, process_handle: HANDLE) -> Result<()> {
        let ok = unsafe { AssignProcessToJobObject(self.job, process_handle) };
        if ok == FALSE {
            return Err(SandboxError::last_win32(
                "AssignProcessToJobObject",
                "failed to bind process to sandbox Job Object",
            ));
        }
        Ok(())
    }

    /// Atomically terminates the entire process tree inside this job.
    pub fn terminate(&self) -> Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(());
        }
        let ok = unsafe { TerminateJobObject(self.job, 1) };
        if ok == FALSE {
            let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            // ERROR_ACCESS_DENIED or already terminated is harmless if the job has no live procs.
            if err != 0 && err != 5 {
                return Err(SandboxError::win32("TerminateJobObject", err, "kill tree"));
            }
        }
        Ok(())
    }

    /// Signals IOCP thread to stop and waits briefly so audit entries are flushed.
    pub fn shutdown_monitor(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        unsafe {
            PostQueuedCompletionStatus(self.iocp, 0, KEY_SHUTDOWN, ptr::null());
        }
        if let Some(handle) = self
            .monitor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for JobObjectHandle {
    fn drop(&mut self) {
        self.shutdown_monitor();
        unsafe {
            if !self.job.is_null() {
                CloseHandle(self.job);
            }
            if !self.iocp.is_null() {
                CloseHandle(self.iocp);
            }
        }
    }
}

fn run_iocp_loop(iocp: HANDLE, slot_index: u32, audit: Arc<AuditLog>) {
    unsafe {
        loop {
            let mut msg_id: u32 = 0;
            let mut key: usize = 0;
            let mut overlapped = ptr::null_mut();
            let ok = GetQueuedCompletionStatus(
                iocp,
                &mut msg_id,
                &mut key,
                &mut overlapped,
                INFINITE,
            );
            if ok == FALSE || key == KEY_SHUTDOWN {
                break;
            }
            if key != KEY_JOB_EVENT {
                continue;
            }
            let pid = overlapped as usize as u32;
            match msg_id {
                JOB_MSG_NEW_PROCESS => {
                    let image_path = query_process_image(pid).unwrap_or_default();
                    audit.record(
                        Some(slot_index),
                        AuditEvent::ProcessSpawned {
                            pid,
                            image_path,
                            command_line: None,
                        },
                    );
                }
                JOB_MSG_EXIT_PROCESS => {
                    let exit_code = query_process_exit_code(pid);
                    audit.record(
                        Some(slot_index),
                        AuditEvent::ProcessExited {
                            pid,
                            exit_code,
                            abnormal: false,
                        },
                    );
                }
                JOB_MSG_ABNORMAL_EXIT_PROCESS => {
                    let exit_code = query_process_exit_code(pid);
                    audit.record(
                        Some(slot_index),
                        AuditEvent::ProcessExited {
                            pid,
                            exit_code,
                            abnormal: true,
                        },
                    );
                }
                JOB_MSG_ACTIVE_PROCESS_ZERO => {
                    // Drain finished naturally. Keep looping only until shutdown sentinel.
                }
                _ => {}
            }
        }
    }
}

fn query_process_image(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == FALSE || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn query_process_exit_code(pid: u32) -> Option<u32> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if handle.is_null() {
            return None;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        (ok != FALSE).then_some(code)
    }
}
