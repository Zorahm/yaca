//! Client talking to `yaca-net-broker` over `\\.\pipe\yaca-net-broker`.
//!
//! Strictly fail-closed: if the service is missing or rejects the request,
//! Online (`AllowlistProxy`) mode refuses to start.

use crate::error::{Result, SandboxError};
use crate::net::broker_proto::{BrokerRequest, BrokerResponse};

/// Active WFP loopback pinhole lease; automatically closes on `Drop`.
pub struct WfpLease {
    lease_id: u64,
    closed: bool,
}

impl WfpLease {
    pub fn lease_id(&self) -> u64 {
        self.lease_id
    }

    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        let _ = send_request(&BrokerRequest::CloseFilter {
            lease_id: self.lease_id,
        });
    }
}

impl Drop for WfpLease {
    fn drop(&mut self) {
        self.close();
    }
}

/// Returns `true` if `yaca-net-broker` is running and responds to `Ping`.
pub fn is_available() -> bool {
    matches!(send_request(&BrokerRequest::Ping), Ok(BrokerResponse::Pong { .. }))
}

/// Requests a dynamic WFP loopback permit exclusively for `(app_container_sid, 127.0.0.1:port)`.
pub fn open_loopback(app_container_sid: &str, port: u16) -> Result<WfpLease> {
    if !app_container_sid.starts_with("S-1-15-2-") {
        return Err(SandboxError::WfpBroker(format!(
            "invalid AppContainer SID: {app_container_sid}"
        )));
    }
    if port < 1024 {
        return Err(SandboxError::WfpBroker(format!(
            "refusing to open privileged loopback port {port}"
        )));
    }
    match send_request(&BrokerRequest::OpenLoopback {
        app_container_sid: app_container_sid.to_string(),
        port,
    })? {
        BrokerResponse::Opened { lease_id } => Ok(WfpLease {
            lease_id,
            closed: false,
        }),
        BrokerResponse::Error { message } => Err(SandboxError::WfpBroker(message)),
        other => Err(SandboxError::WfpBroker(format!(
            "unexpected broker response: {other:?}"
        ))),
    }
}

#[cfg(windows)]
fn send_request(req: &BrokerRequest) -> Result<BrokerResponse> {
    use crate::net::broker_proto::NET_BROKER_PIPE;
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::ptr;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, OPEN_EXISTING,
        SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
    };

    let wide: Vec<u16> = std::ffi::OsStr::new(NET_BROKER_PIPE)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_GENERIC_READ | FILE_GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(SandboxError::WfpBroker(
            "could not connect to \\\\.\\pipe\\yaca-net-broker (service not running)".into(),
        ));
    }

    let mut file = unsafe { std::fs::File::from_raw_handle(handle) };
    let mut line = serde_json::to_string(req)
        .map_err(|e| SandboxError::WfpBroker(e.to_string()))?;
    line.push('\n');
    file.write_all(line.as_bytes())
        .and_then(|_| file.flush())
        .map_err(|e| SandboxError::WfpBroker(format!("write failed: {e}")))?;

    let mut reader = BufReader::new(file);
    let mut resp_line = String::new();
    reader
        .read_line(&mut resp_line)
        .map_err(|e| SandboxError::WfpBroker(format!("read failed: {e}")))?;
    serde_json::from_str(&resp_line)
        .map_err(|e| SandboxError::WfpBroker(format!("invalid broker reply: {e}")))
}

#[cfg(not(windows))]
fn send_request(_req: &BrokerRequest) -> Result<BrokerResponse> {
    Err(SandboxError::WfpBroker(
        "yaca-net-broker is Windows-only".into(),
    ))
}
