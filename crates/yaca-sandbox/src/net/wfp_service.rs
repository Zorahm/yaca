//! Privileged WFP loopback broker implementation used by `yaca-net-broker.exe`.
//!
//! Responsibilities are intentionally minimal:
//! - Refuse requests from AppContainer clients (`TokenIsAppContainer != 0`)
//! - Validate `app_container_sid` (`S-1-15-2-...`) and `port >= 1024`
//! - Register AppContainer loopback exemption without clobbering existing entries
//! - Install dynamic WFP filters (auto-removed by Windows if the service stops):
//!   1. PERMIT TCP `127.0.0.1:<port>` for `FWPM_CONDITION_ALE_PACKAGE_ID == slot_sid`
//!   2. BLOCK all other IPv4 outbound for `slot_sid`
//!   3. BLOCK all IPv6 outbound for `slot_sid`
//! - Track leases by client PID so crashed host processes get cleaned up automatically.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_SUCCESS, FALSE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::{
    FwpmEngineClose0, FwpmEngineOpen0, FwpmFilterAdd0, FwpmFilterDeleteById0,
    FwpmSubLayerAdd0, FWP_ACTION_BLOCK, FWP_ACTION_PERMIT, FWP_MATCH_EQUAL, FWP_SID,
    FWP_UINT16, FWP_UINT32, FWP_UINT8, FWPM_CONDITION_ALE_PACKAGE_ID,
    FWPM_CONDITION_IP_PROTOCOL, FWPM_CONDITION_IP_REMOTE_ADDRESS,
    FWPM_CONDITION_IP_REMOTE_PORT, FWPM_FILTER0, FWPM_FILTER_CONDITION0,
    FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6, FWPM_SESSION0,
    FWPM_SESSION_FLAG_DYNAMIC, FWPM_SUBLAYER0,
};
use windows_sys::Win32::NetworkManagement::WindowsFirewall::{
    NetworkIsolationGetAppContainerConfig, NetworkIsolationSetAppContainerConfig,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TokenIsAppContainer, PSECURITY_DESCRIPTOR,
    SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::backend::win32_acl::{to_wide_null, OwnedSid};
use crate::error::{Result, SandboxError};
use crate::net::broker_proto::{BrokerRequest, BrokerResponse, NET_BROKER_PIPE};

/// Dedicated WFP sublayer GUID for Yaca sandbox filters.
const YACA_SUBLAYER_GUID: GUID = GUID::from_u128(0x9a4b7d2e_6c1f_4e8a_b3d5_2f1c8e7a0419);

const IPPROTO_TCP: u8 = 6;
const LOOPBACK_V4_HOST_ORDER: u32 = 0x7F00_0001;
const RPC_C_AUTHN_WINNT: u32 = 10;

struct WfpLeaseEntry {
    filter_ids: Vec<u64>,
    client_pid: u32,
}

struct WfpEngine {
    handle: HANDLE,
    next_id: AtomicU64,
    leases: Mutex<HashMap<u64, WfpLeaseEntry>>,
}

// SAFETY: WFP engine handle is thread-safe per Windows SDK documentation.
unsafe impl Send for WfpEngine {}
unsafe impl Sync for WfpEngine {}

impl WfpEngine {
    fn open_dynamic() -> Result<Self> {
        unsafe {
            let mut session: FWPM_SESSION0 = std::mem::zeroed();
            session.flags = FWPM_SESSION_FLAG_DYNAMIC;
            let name_w = to_wide_null("YacaNetBroker Dynamic Session");
            session.displayData.name = name_w.as_ptr() as *mut u16;

            let mut handle: HANDLE = ptr::null_mut();
            let rc = FwpmEngineOpen0(ptr::null(), RPC_C_AUTHN_WINNT, ptr::null(), &session, &mut handle);
            if rc != 0 || handle.is_null() {
                return Err(SandboxError::win32("FwpmEngineOpen0", rc, "open WFP session"));
            }

            let mut sublayer: FWPM_SUBLAYER0 = std::mem::zeroed();
            sublayer.subLayerKey = YACA_SUBLAYER_GUID;
            let sl_name = to_wide_null("Yaca Sandbox Sublayer");
            let sl_desc = to_wide_null("Dynamic loopback allow / egress block filters for Yaca AppContainer slots");
            sublayer.displayData.name = sl_name.as_ptr() as *mut u16;
            sublayer.displayData.description = sl_desc.as_ptr() as *mut u16;
            sublayer.weight = 0xFFFF;
            let rc_sl = FwpmSubLayerAdd0(handle, &sublayer, ptr::null_mut());
            // FWP_E_ALREADY_EXISTS = 0x80320009
            if rc_sl != 0 && rc_sl != 0x8032_0009 {
                FwpmEngineClose0(handle);
                return Err(SandboxError::win32("FwpmSubLayerAdd0", rc_sl, "add sublayer"));
            }

            Ok(WfpEngine {
                handle,
                next_id: AtomicU64::new(1),
                leases: Mutex::new(HashMap::new()),
            })
        }
    }

    fn open_loopback(&self, client_pid: u32, sid_str: &str, port: u16) -> Result<u64> {
        if !sid_str.starts_with("S-1-15-2-") {
            return Err(SandboxError::WfpBroker(format!(
                "SID is not an AppContainer SID: {sid_str}"
            )));
        }
        if port < 1024 {
            return Err(SandboxError::WfpBroker(format!(
                "port {port} is below 1024"
            )));
        }
        let sid = OwnedSid::parse(sid_str)?;
        ensure_loopback_exemption(&sid)?;

        let mut filter_ids = Vec::new();
        let cleanup = |ids: &[u64]| {
            for &id in ids {
                unsafe {
                    let _ = FwpmFilterDeleteById0(self.handle, id);
                }
            }
        };

        // 1. PERMIT TCP 127.0.0.1:<port> for this AppContainer SID (highest weight).
        let permit_id = self.add_permit_loopback_v4(&sid, port)?;
        filter_ids.push(permit_id);

        // 2. BLOCK all other IPv4 outbound for this AppContainer SID.
        match self.add_block_layer(&sid, FWPM_LAYER_ALE_AUTH_CONNECT_V4, "Yaca Block V4") {
            Ok(id) => filter_ids.push(id),
            Err(e) => {
                cleanup(&filter_ids);
                return Err(e);
            }
        }

        // 3. BLOCK all IPv6 outbound for this AppContainer SID.
        match self.add_block_layer(&sid, FWPM_LAYER_ALE_AUTH_CONNECT_V6, "Yaca Block V6") {
            Ok(id) => filter_ids.push(id),
            Err(e) => {
                cleanup(&filter_ids);
                return Err(e);
            }
        }

        let lease_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.leases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                lease_id,
                WfpLeaseEntry {
                    filter_ids,
                    client_pid,
                },
            );
        Ok(lease_id)
    }

    fn close_lease(&self, lease_id: u64) {
        let entry = self
            .leases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&lease_id);
        if let Some(entry) = entry {
            for id in entry.filter_ids {
                unsafe {
                    let _ = FwpmFilterDeleteById0(self.handle, id);
                }
            }
        }
    }

    fn sweep_dead_clients(&self) {
        let dead_ids: Vec<u64> = {
            let guard = self
                .leases
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .iter()
                .filter(|(_, entry)| !is_pid_alive(entry.client_pid))
                .map(|(&id, _)| id)
                .collect()
        };
        for id in dead_ids {
            self.close_lease(id);
        }
    }

    fn add_permit_loopback_v4(&self, sid: &OwnedSid, port: u16) -> Result<u64> {
        unsafe {
            let mut conds: [FWPM_FILTER_CONDITION0; 4] = std::mem::zeroed();
            conds[0].fieldKey = FWPM_CONDITION_ALE_PACKAGE_ID;
            conds[0].matchType = FWP_MATCH_EQUAL;
            conds[0].conditionValue.r#type = FWP_SID;
            conds[0].conditionValue.Anonymous.sid = sid.as_psid().cast();

            conds[1].fieldKey = FWPM_CONDITION_IP_REMOTE_ADDRESS;
            conds[1].matchType = FWP_MATCH_EQUAL;
            conds[1].conditionValue.r#type = FWP_UINT32;
            conds[1].conditionValue.Anonymous.uint32 = LOOPBACK_V4_HOST_ORDER;

            conds[2].fieldKey = FWPM_CONDITION_IP_REMOTE_PORT;
            conds[2].matchType = FWP_MATCH_EQUAL;
            conds[2].conditionValue.r#type = FWP_UINT16;
            conds[2].conditionValue.Anonymous.uint16 = port;

            conds[3].fieldKey = FWPM_CONDITION_IP_PROTOCOL;
            conds[3].matchType = FWP_MATCH_EQUAL;
            conds[3].conditionValue.r#type = FWP_UINT8;
            conds[3].conditionValue.Anonymous.uint8 = IPPROTO_TCP;

            let name_w = to_wide_null(&format!("Yaca Permit Loopback TCP {port}"));
            let mut weight = u64::MAX;
            let mut filter: FWPM_FILTER0 = std::mem::zeroed();
            filter.layerKey = FWPM_LAYER_ALE_AUTH_CONNECT_V4;
            filter.subLayerKey = YACA_SUBLAYER_GUID;
            filter.displayData.name = name_w.as_ptr() as *mut u16;
            filter.weight.r#type = windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::FWP_UINT64;
            filter.weight.Anonymous.uint64 = &mut weight;
            filter.action.r#type = FWP_ACTION_PERMIT;
            filter.numFilterConditions = conds.len() as u32;
            filter.filterCondition = conds.as_mut_ptr();

            let mut id: u64 = 0;
            let rc = FwpmFilterAdd0(self.handle, &filter, ptr::null_mut(), &mut id);
            if rc != 0 {
                return Err(SandboxError::win32("FwpmFilterAdd0", rc, "permit loopback"));
            }
            Ok(id)
        }
    }

    fn add_block_layer(&self, sid: &OwnedSid, layer: GUID, label: &str) -> Result<u64> {
        unsafe {
            let mut cond: FWPM_FILTER_CONDITION0 = std::mem::zeroed();
            cond.fieldKey = FWPM_CONDITION_ALE_PACKAGE_ID;
            cond.matchType = FWP_MATCH_EQUAL;
            cond.conditionValue.r#type = FWP_SID;
            cond.conditionValue.Anonymous.sid = sid.as_psid().cast();

            let name_w = to_wide_null(label);
            let mut weight = 1u64;
            let mut filter: FWPM_FILTER0 = std::mem::zeroed();
            filter.layerKey = layer;
            filter.subLayerKey = YACA_SUBLAYER_GUID;
            filter.displayData.name = name_w.as_ptr() as *mut u16;
            filter.weight.r#type = windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::FWP_UINT64;
            filter.weight.Anonymous.uint64 = &mut weight;
            filter.action.r#type = FWP_ACTION_BLOCK;
            filter.numFilterConditions = 1;
            filter.filterCondition = &mut cond;

            let mut id: u64 = 0;
            let rc = FwpmFilterAdd0(self.handle, &filter, ptr::null_mut(), &mut id);
            if rc != 0 {
                return Err(SandboxError::win32("FwpmFilterAdd0", rc, label));
            }
            Ok(id)
        }
    }
}

impl Drop for WfpEngine {
    fn drop(&mut self) {
        let all_ids: Vec<u64> = {
            let guard = self
                .leases
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.values().flat_map(|e| e.filter_ids.iter().copied()).collect()
        };
        for id in all_ids {
            unsafe {
                let _ = FwpmFilterDeleteById0(self.handle, id);
            }
        }
        unsafe {
            let _ = FwpmEngineClose0(self.handle);
        }
    }
}

/// Adds `sid` to the system AppContainer loopback exemption list without removing
/// existing exemptions.
fn ensure_loopback_exemption(sid: &OwnedSid) -> Result<()> {
    unsafe {
        let mut count: u32 = 0;
        let mut list: *mut SID_AND_ATTRIBUTES = ptr::null_mut();
        let rc = NetworkIsolationGetAppContainerConfig(&mut count, &mut list);
        if rc != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "NetworkIsolationGetAppContainerConfig",
                rc,
                "get loopback exemptions",
            ));
        }

        let mut updated: Vec<SID_AND_ATTRIBUTES> = if !list.is_null() && count > 0 {
            std::slice::from_raw_parts(list, count as usize).to_vec()
        } else {
            Vec::new()
        };

        let already_present = updated
            .iter()
            .any(|entry| !entry.Sid.is_null() && EqualSid(entry.Sid, sid.as_psid()) != FALSE);
        if !already_present {
            updated.push(SID_AND_ATTRIBUTES {
                Sid: sid.as_psid(),
                Attributes: 0,
            });
            let rc_set = NetworkIsolationSetAppContainerConfig(
                updated.len() as u32,
                updated.as_ptr(),
            );
            if !list.is_null() {
                windows_sys::Win32::Security::FreeSid(list as _);
            }
            if rc_set != ERROR_SUCCESS {
                return Err(SandboxError::win32(
                    "NetworkIsolationSetAppContainerConfig",
                    rc_set,
                    "set loopback exemption",
                ));
            }
        } else if !list.is_null() {
            windows_sys::Win32::Security::FreeSid(list as _);
        }
    }
    Ok(())
}

/// Runs the `yaca-net-broker` Named Pipe accept loop until `stop` becomes `true`.
pub fn run_broker_loop(stop: Arc<AtomicBool>) -> Result<()> {
    let engine = Arc::new(WfpEngine::open_dynamic()?);
    let pipe_w = to_wide_null(NET_BROKER_PIPE);
    // Allow interactive/authenticated host users to connect; AppContainer SIDs are
    // explicitly rejected below via `TokenIsAppContainer`.
    let sddl_w = to_wide_null("D:(A;;GRGW;;;SY)(A;;GRGW;;;BA)(A;;GRGW;;;IU)");
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_w.as_ptr(),
            1,
            &mut sd,
            ptr::null_mut(),
        ) == FALSE
        {
            return Err(SandboxError::last_win32(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW",
                "net-broker pipe SD",
            ));
        }
    }

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: FALSE,
    };

    while !stop.load(Ordering::Acquire) {
        engine.sweep_dead_clients();
        let pipe = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                16,
                8192,
                8192,
                0,
                &sa,
            )
        };
        if pipe == INVALID_HANDLE_VALUE || pipe.is_null() {
            let err = SandboxError::last_win32("CreateNamedPipeW", NET_BROKER_PIPE);
            unsafe { LocalFree(sd as _) };
            return Err(err);
        }

        let connected = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
        if connected == FALSE {
            let last = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            // ERROR_PIPE_CONNECTED (535) means client connected between create & connect.
            if last != 535 {
                unsafe { CloseHandle(pipe) };
                continue;
            }
        }

        let engine_clone = engine.clone();
        let pipe_raw = pipe as usize;
        std::thread::spawn(move || handle_client(pipe_raw as HANDLE, engine_clone));
    }

    unsafe {
        LocalFree(sd as _);
    }
    Ok(())
}

fn handle_client(pipe: HANDLE, engine: Arc<WfpEngine>) {
    let mut client_pid: u32 = 0;
    let got_pid = unsafe { GetNamedPipeClientProcessId(pipe, &mut client_pid) };
    if got_pid == FALSE || client_pid == 0 {
        unsafe {
            DisconnectNamedPipe(pipe);
            CloseHandle(pipe);
        }
        return;
    }

    // Security invariant: NEVER allow an AppContainer process to call `yaca-net-broker`.
    if is_process_appcontainer(client_pid).unwrap_or(true) {
        let mut file = unsafe { std::fs::File::from_raw_handle(pipe) };
        let resp = BrokerResponse::Error {
            message: "AppContainer clients are forbidden from calling yaca-net-broker".into(),
        };
        if let Ok(line) = serde_json::to_string(&resp) {
            let _ = writeln!(file, "{line}");
        }
        return;
    }

    let mut reader = BufReader::new(unsafe { std::fs::File::from_raw_handle(pipe) });
    let mut req_line = String::new();
    let resp = match reader.read_line(&mut req_line) {
        Ok(n) if n > 0 => match serde_json::from_str::<BrokerRequest>(&req_line) {
            Ok(BrokerRequest::Ping) => BrokerResponse::Pong {
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
            Ok(BrokerRequest::OpenLoopback {
                app_container_sid,
                port,
            }) => match engine.open_loopback(client_pid, &app_container_sid, port) {
                Ok(lease_id) => BrokerResponse::Opened { lease_id },
                Err(e) => BrokerResponse::Error {
                    message: e.to_string(),
                },
            },
            Ok(BrokerRequest::CloseFilter { lease_id }) => {
                engine.close_lease(lease_id);
                BrokerResponse::Closed
            }
            Err(e) => BrokerResponse::Error {
                message: format!("invalid request: {e}"),
            },
        },
        _ => BrokerResponse::Error {
            message: "empty request".into(),
        },
    };
    let mut file = reader.into_inner();
    if let Ok(line) = serde_json::to_string(&resp) {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }
}

fn is_process_appcontainer(pid: u32) -> Result<bool> {
    unsafe {
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if proc.is_null() {
            return Err(SandboxError::last_win32("OpenProcess", "check client"));
        }
        let mut token: HANDLE = ptr::null_mut();
        let ok_tok = OpenProcessToken(proc, TOKEN_QUERY, &mut token);
        CloseHandle(proc);
        if ok_tok == FALSE {
            return Err(SandboxError::last_win32("OpenProcessToken", "check client"));
        }
        let mut is_ac: u32 = 0;
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenIsAppContainer,
            (&mut is_ac as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        if ok == FALSE {
            return Err(SandboxError::last_win32(
                "GetTokenInformation",
                "TokenIsAppContainer",
            ));
        }
        Ok(is_ac != 0)
    }
}

fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::STILL_ACTIVE;
    use windows_sys::Win32::System::Threading::GetExitCodeProcess;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != FALSE && code == STILL_ACTIVE as u32
    }
}
