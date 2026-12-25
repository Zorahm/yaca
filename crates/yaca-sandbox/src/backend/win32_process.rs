//! AppContainer profile creation and `CreateProcessW` launcher with
//! `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` and explicit handle list.

use std::collections::BTreeMap;
use std::fs::File;
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::ptr;
use std::sync::Arc;

use windows_sys::Win32::Foundation::{
    CloseHandle, SetHandleInformation, FALSE, HANDLE, HANDLE_FLAG_INHERIT, TRUE,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    CreateWellKnownSid, WinCapabilityPrivateNetworkClientServerSid, PSID,
    SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
};
/// `SE_GROUP_ENABLED` from `winnt.h` (not exported by `windows-sys` 0.61 `Win32::Security`).
const SE_GROUP_ENABLED: u32 = 0x0000_0004;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use super::win32_acl::{path_to_wide_null, to_wide_null, OwnedSid};
use super::win32_job::JobObjectHandle;
use super::{SandboxedProcess, SandboxedWait};
use crate::error::{Result, SandboxError};
use crate::shell::{encode_win32_env_block, SandboxShell};

/// `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)`.
const HRESULT_ALREADY_EXISTS: i32 = 0x8007_00B7u32 as i32;
/// `E_UNEXPECTED`, returned by Windows under concurrent `CreateAppContainerProfile` calls.
const HRESULT_UNEXPECTED: i32 = 0x8000_FFFFu32 as i32;

/// Serializes AppContainer profile creation inside this process to avoid
/// Windows returning `E_UNEXPECTED` on simultaneous first-time creation.
static PROFILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Ensures the named AppContainer profile exists and returns its SID.
pub fn ensure_profile(profile_name: &str) -> Result<OwnedSid> {
    let _guard = PROFILE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let name_w = to_wide_null(profile_name);
    let display_w = to_wide_null(profile_name);
    let desc_w = to_wide_null("Yaca sandbox reusable AppContainer slot");
    let mut sid: PSID = ptr::null_mut();

    let mut last_hr = 0i32;
    for attempt in 0..2 {
        let hr = unsafe {
            CreateAppContainerProfile(
                name_w.as_ptr(),
                display_w.as_ptr(),
                desc_w.as_ptr(),
                ptr::null(),
                0,
                &mut sid,
            )
        };
        if hr == 0 && !sid.is_null() {
            return Ok(unsafe { OwnedSid::from_free_sid(sid) });
        }
        if hr == HRESULT_ALREADY_EXISTS {
            let hr2 = unsafe { DeriveAppContainerSidFromAppContainerName(name_w.as_ptr(), &mut sid) };
            if hr2 == 0 && !sid.is_null() {
                return Ok(unsafe { OwnedSid::from_free_sid(sid) });
            }
            return Err(SandboxError::win32(
                "DeriveAppContainerSidFromAppContainerName",
                hr2 as u32,
                profile_name,
            ));
        }
        last_hr = hr;
        if hr == HRESULT_UNEXPECTED && attempt == 0 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        break;
    }
    Err(SandboxError::win32(
        "CreateAppContainerProfile",
        last_hr as u32,
        profile_name,
    ))
}

/// Owned Windows process handle waited on via `spawn_blocking`.
struct Win32WaitHandle {
    process: HANDLE,
    pid: u32,
    job: Arc<JobObjectHandle>,
}

// SAFETY: Windows process handles are opaque kernel handles safe to send/share.
unsafe impl Send for Win32WaitHandle {}
unsafe impl Sync for Win32WaitHandle {}

impl Drop for Win32WaitHandle {
    fn drop(&mut self) {
        if !self.process.is_null() {
            unsafe {
                CloseHandle(self.process);
            }
        }
        // Job Object stays alive in SlotHandle::active_jobs until kill_tree/cleanup_slot.
        let _ = &self.job;
    }
}

struct Win32Waiter(Arc<Win32WaitHandle>);

#[async_trait::async_trait]
impl SandboxedWait for Win32Waiter {
    async fn wait(&self) -> Result<Option<i32>> {
        let handle = self.0.clone();
        tokio::task::spawn_blocking(move || unsafe {
            WaitForSingleObject(handle.process, INFINITE);
            let mut code: u32 = 0;
            if GetExitCodeProcess(handle.process, &mut code) == FALSE {
                return Err(SandboxError::last_win32("GetExitCodeProcess", "wait"));
            }
            Ok(Some(code as i32))
        })
        .await
        .map_err(|e| SandboxError::FailClosed(format!("wait task panicked: {e}")))?
    }

    fn pid(&self) -> Option<u32> {
        Some(self.0.pid)
    }
}

/// Spawns `shell` with `command` inside the AppContainer identified by `slot_sid`,
/// assigns it to `job` while suspended, then resumes it.
pub fn spawn_in_appcontainer(
    slot_sid: PSID,
    grant_private_net_cap: bool,
    shell: &SandboxShell,
    command: &str,
    cwd: &Path,
    env: &BTreeMap<String, String>,
    job: Arc<JobObjectHandle>,
) -> Result<SandboxedProcess> {
    unsafe {
        // Optional `privateNetworkClientServer` capability — ONLY enabled in Online
        // mode AFTER `yaca-net-broker` confirms dynamic WFP filters block everything
        // except `127.0.0.1:<proxy_port>`.
        let mut cap_sid_buf = [0u8; 68];
        let mut cap_size = cap_sid_buf.len() as u32;
        let cap_entry = if grant_private_net_cap {
            if CreateWellKnownSid(
                WinCapabilityPrivateNetworkClientServerSid,
                ptr::null_mut(),
                cap_sid_buf.as_mut_ptr().cast(),
                &mut cap_size,
            ) == FALSE
            {
                return Err(SandboxError::last_win32(
                    "CreateWellKnownSid",
                    "privateNetworkClientServer",
                ));
            }
            Some(SID_AND_ATTRIBUTES {
                Sid: cap_sid_buf.as_mut_ptr().cast(),
                Attributes: SE_GROUP_ENABLED,
            })
        } else {
            None
        };

        // Inheritable anonymous pipes for stdin/stdout/stderr.
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: ptr::null_mut(),
            bInheritHandle: TRUE,
        };
        let (mut stdin_r, mut stdin_w) = (ptr::null_mut(), ptr::null_mut());
        let (mut stdout_r, mut stdout_w) = (ptr::null_mut(), ptr::null_mut());
        let (mut stderr_r, mut stderr_w) = (ptr::null_mut(), ptr::null_mut());

        if CreatePipe(&mut stdin_r, &mut stdin_w, &sa, 0) == FALSE {
            return Err(SandboxError::last_win32("CreatePipe", "stdin"));
        }
        if CreatePipe(&mut stdout_r, &mut stdout_w, &sa, 0) == FALSE {
            CloseHandle(stdin_r);
            CloseHandle(stdin_w);
            return Err(SandboxError::last_win32("CreatePipe", "stdout"));
        }
        if CreatePipe(&mut stderr_r, &mut stderr_w, &sa, 0) == FALSE {
            CloseHandle(stdin_r);
            CloseHandle(stdin_w);
            CloseHandle(stdout_r);
            CloseHandle(stdout_w);
            return Err(SandboxError::last_win32("CreatePipe", "stderr"));
        }

        // Prevent host ends from being inherited into the AppContainer.
        for h in [stdin_w, stdout_r, stderr_r] {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
        }

        let sec_caps = SECURITY_CAPABILITIES {
            AppContainerSid: slot_sid,
            Capabilities: match &cap_entry {
                Some(entry) => (entry as *const SID_AND_ATTRIBUTES).cast_mut(),
                None => ptr::null_mut(),
            },
            CapabilityCount: if cap_entry.is_some() { 1 } else { 0 },
            Reserved: 0,
        };

        let mut inherit_list: [HANDLE; 3] = [stdin_r, stdout_w, stderr_w];

        // Build extended attribute list (2 attributes: security caps + handle list).
        let mut attr_size: usize = 0;
        InitializeProcThreadAttributeList(ptr::null_mut(), 2, 0, &mut attr_size);
        let mut attr_buf = vec![0u8; attr_size];
        let attr_list = attr_buf.as_mut_ptr().cast::<std::ffi::c_void>() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(attr_list, 2, 0, &mut attr_size) == FALSE {
            close_handles(&[stdin_r, stdin_w, stdout_r, stdout_w, stderr_r, stderr_w]);
            return Err(SandboxError::last_win32(
                "InitializeProcThreadAttributeList",
                "init",
            ));
        }

        if UpdateProcThreadAttribute(
            attr_list,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            (&sec_caps as *const SECURITY_CAPABILITIES).cast(),
            std::mem::size_of::<SECURITY_CAPABILITIES>(),
            ptr::null_mut(),
            ptr::null(),
        ) == FALSE
        {
            DeleteProcThreadAttributeList(attr_list);
            close_handles(&[stdin_r, stdin_w, stdout_r, stdout_w, stderr_r, stderr_w]);
            return Err(SandboxError::last_win32(
                "UpdateProcThreadAttribute",
                "SECURITY_CAPABILITIES",
            ));
        }

        if UpdateProcThreadAttribute(
            attr_list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            inherit_list.as_mut_ptr().cast(),
            std::mem::size_of_val(&inherit_list),
            ptr::null_mut(),
            ptr::null(),
        ) == FALSE
        {
            DeleteProcThreadAttributeList(attr_list);
            close_handles(&[stdin_r, stdin_w, stdout_r, stdout_w, stderr_r, stderr_w]);
            return Err(SandboxError::last_win32(
                "UpdateProcThreadAttribute",
                "HANDLE_LIST",
            ));
        }

        let mut si_ex: STARTUPINFOEXW = std::mem::zeroed();
        si_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si_ex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si_ex.StartupInfo.hStdInput = stdin_r;
        si_ex.StartupInfo.hStdOutput = stdout_w;
        si_ex.StartupInfo.hStdError = stderr_w;
        si_ex.lpAttributeList = attr_list;

        let exe_w = path_to_wide_null(shell.exe_path());
        let cmdline = build_win32_command_line(shell, command);
        let mut cmdline_w = to_wide_null(&cmdline);
        let cwd_w = path_to_wide_null(cwd);
        let env_block = encode_win32_env_block(env);

        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let flags = EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT
            | CREATE_NO_WINDOW
            | CREATE_SUSPENDED;

        let created = CreateProcessW(
            exe_w.as_ptr(),
            cmdline_w.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            TRUE,
            flags,
            env_block.as_ptr().cast(),
            cwd_w.as_ptr(),
            &si_ex.StartupInfo as *const _,
            &mut pi,
        );

        DeleteProcThreadAttributeList(attr_list);
        // Always close parent copies of child pipe ends so EOF arrives properly.
        close_handles(&[stdin_r, stdout_w, stderr_w]);

        if created == FALSE {
            let err = SandboxError::last_win32(
                "CreateProcessW",
                format!(
                    "failed to launch `{}` in AppContainer (cwd: {})",
                    shell.exe_path().display(),
                    cwd.display()
                ),
            );
            close_handles(&[stdin_w, stdout_r, stderr_r]);
            return Err(err);
        }

        // Bind to Job Object BEFORE resuming the main thread (prevents escape race).
        if let Err(err) = job.assign_process(pi.hProcess) {
            TerminateProcess(pi.hProcess, 1);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            close_handles(&[stdin_w, stdout_r, stderr_r]);
            return Err(err);
        }

        ResumeThread(pi.hThread);
        CloseHandle(pi.hThread);

        let stdout = tokio::fs::File::from_std(File::from_raw_handle(stdout_r));
        let stderr = tokio::fs::File::from_std(File::from_raw_handle(stderr_r));
        let stdin = tokio::fs::File::from_std(File::from_raw_handle(stdin_w));

        let wait_handle = Arc::new(Win32WaitHandle {
            process: pi.hProcess,
            pid: pi.dwProcessId,
            job,
        });

        Ok(SandboxedProcess {
            pid: Some(pi.dwProcessId),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
            stdin: Some(Box::new(stdin)),
            waiter: Box::new(Win32Waiter(wait_handle)),
        })
    }
}

fn close_handles(handles: &[HANDLE]) {
    for &h in handles {
        if !h.is_null() {
            unsafe {
                CloseHandle(h);
            }
        }
    }
}

/// Builds a properly quoted Windows command line for `shell`.
fn build_win32_command_line(shell: &SandboxShell, command: &str) -> String {
    let exe = quote_win_arg(&shell.exe_path().to_string_lossy());
    match shell {
        SandboxShell::Cmd(_) => {
            // `cmd.exe /D /S /C "<command>"` strips the outer quote pair verbatim.
            format!("{exe} /D /S /C \"{command}\"")
        }
        _ => {
            let args = shell
                .command_args(command)
                .into_iter()
                .map(|a| quote_win_arg(&a))
                .collect::<Vec<_>>()
                .join(" ");
            format!("{exe} {args}")
        }
    }
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '"')) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => {
                backslashes += 1;
                out.push('\\');
            }
            '"' => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push_str("\\\"");
            }
            _ => {
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..backslashes {
        out.push('\\');
    }
    out.push('"');
    out
}
