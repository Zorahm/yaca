//! `yaca-net-broker`: compact Windows Service that manages dynamic WFP loopback
//! permit rules exclusively for valid Yaca AppContainer SIDs (`S-1-15-2-...`).
//!
//! Modes:
//! - (no args): Windows Service entrypoint (SCM)
//! - `--foreground`: run interactively in console (development/diagnostics)
//! - `install`: register & start the `YacaNetBroker` Windows Service (admin)
//! - `uninstall`: stop & delete the `YacaNetBroker` Windows Service (admin)

fn main() {
    #[cfg(windows)]
    {
        if let Err(err) = win_main() {
            eprintln!("yaca-net-broker: {err}");
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("yaca-net-broker is only supported on Windows.");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn win_main() -> Result<(), String> {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--foreground") => {
            let stop = Arc::new(AtomicBool::new(false));
            yaca_sandbox::net::wfp_service::run_broker_loop(stop).map_err(|e| e.to_string())
        }
        Some("install") => install_service(),
        Some("uninstall") => uninstall_service(),
        None => run_as_service(),
        Some(other) => Err(format!("unknown argument: {other}")),
    }
}

#[cfg(windows)]
static SERVICE_STOP: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicBool>> =
    std::sync::OnceLock::new();
#[cfg(windows)]
static SERVICE_STATUS_HANDLE_VAL: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

#[cfg(windows)]
fn run_as_service() -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::System::Services::{StartServiceCtrlDispatcherW, SERVICE_TABLE_ENTRYW};
    use yaca_sandbox::backend::win32_acl::to_wide_null;
    use yaca_sandbox::net::broker_proto::NET_BROKER_SERVICE_NAME;

    let name_w = to_wide_null(NET_BROKER_SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name_w.as_ptr() as *mut u16,
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    let ok = unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
    if ok == 0 {
        return Err("StartServiceCtrlDispatcherW failed (pass --foreground for console mode)".into());
    }
    Ok(())
}

#[cfg(windows)]
unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use windows_sys::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SERVICE_RUNNING, SERVICE_STOPPED,
    };
    use yaca_sandbox::backend::win32_acl::to_wide_null;
    use yaca_sandbox::net::broker_proto::NET_BROKER_SERVICE_NAME;

    let name_w = to_wide_null(NET_BROKER_SERVICE_NAME);
    let status_handle =
        RegisterServiceCtrlHandlerExW(name_w.as_ptr(), Some(service_ctrl_handler), std::ptr::null());
    if status_handle.is_null() {
        return;
    }
    SERVICE_STATUS_HANDLE_VAL.store(status_handle as isize, Ordering::SeqCst);
    set_service_state(status_handle, SERVICE_RUNNING, 0);

    let stop = Arc::new(AtomicBool::new(false));
    let _ = SERVICE_STOP.set(stop.clone());
    let exit_code = match yaca_sandbox::net::wfp_service::run_broker_loop(stop) {
        Ok(()) => 0,
        Err(_) => 1,
    };
    set_service_state(status_handle, SERVICE_STOPPED, exit_code);
}

#[cfg(windows)]
unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Services::{
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_STOP_PENDING,
    };
    if control == SERVICE_CONTROL_STOP || control == SERVICE_CONTROL_SHUTDOWN {
        if let Some(stop) = SERVICE_STOP.get() {
            stop.store(true, Ordering::Release);
        }
        let handle = SERVICE_STATUS_HANDLE_VAL.load(Ordering::SeqCst) as _;
        set_service_state(handle, SERVICE_STOP_PENDING, 0);
    }
    0
}

#[cfg(windows)]
unsafe fn set_service_state(
    handle: windows_sys::Win32::System::Services::SERVICE_STATUS_HANDLE,
    state: u32,
    exit_code: u32,
) {
    use windows_sys::Win32::System::Services::{
        SetServiceStatus, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_RUNNING,
        SERVICE_STATUS, SERVICE_WIN32_OWN_PROCESS,
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: exit_code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 0,
    };
    SetServiceStatus(handle, &status);
}

#[cfg(windows)]
fn install_service() -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, CreateServiceW, OpenSCManagerW, StartServiceW,
        SC_MANAGER_CREATE_SERVICE, SERVICE_ALL_ACCESS, SERVICE_AUTO_START,
        SERVICE_ERROR_NORMAL, SERVICE_WIN32_OWN_PROCESS,
    };
    use yaca_sandbox::backend::win32_acl::to_wide_null;
    use yaca_sandbox::net::broker_proto::NET_BROKER_SERVICE_NAME;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_w = to_wide_null(&format!("\"{}\"", exe.display()));
    let name_w = to_wide_null(NET_BROKER_SERVICE_NAME);
    let display_w = to_wide_null("Yaca Sandbox Network Broker");

    unsafe {
        let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CREATE_SERVICE);
        if scm.is_null() {
            return Err("OpenSCManagerW failed (run as Administrator)".into());
        }
        let svc = CreateServiceW(
            scm,
            name_w.as_ptr(),
            display_w.as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            exe_w.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
        );
        if svc.is_null() {
            CloseServiceHandle(scm);
            return Err("CreateServiceW failed".into());
        }
        let _ = StartServiceW(svc, 0, ptr::null());
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
    }
    Ok(())
}

#[cfg(windows)]
fn uninstall_service() -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, ControlService, DeleteService, OpenSCManagerW, OpenServiceW,
        SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_STOP, SERVICE_STATUS,
    };
    use yaca_sandbox::backend::win32_acl::to_wide_null;
    use yaca_sandbox::net::broker_proto::NET_BROKER_SERVICE_NAME;

    let name_w = to_wide_null(NET_BROKER_SERVICE_NAME);
    const DELETE_RIGHT: u32 = 0x0001_0000;

    unsafe {
        let scm = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return Err("OpenSCManagerW failed (run as Administrator)".into());
        }
        let svc = OpenServiceW(scm, name_w.as_ptr(), SERVICE_STOP | DELETE_RIGHT);
        if svc.is_null() {
            CloseServiceHandle(scm);
            return Ok(());
        }
        let mut status: SERVICE_STATUS = std::mem::zeroed();
        let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
        let ok = DeleteService(svc);
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
        if ok == 0 {
            return Err("DeleteService failed".into());
        }
    }
    Ok(())
}
