//! Error types for `yaca-sandbox`.

use std::path::PathBuf;

use thiserror::Error;

/// Unified error type for the sandbox subsystem.
#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("sandbox configuration error: {0}")]
    Config(String),

    #[error("sandbox I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("sandbox failed closed: {0}")]
    FailClosed(String),

    #[error("all sandbox slots in pool are currently leased")]
    PoolExhausted,

    #[error("Win32 API `{api}` failed with code {code} (0x{code:08x}): {detail}")]
    Win32 {
        api: &'static str,
        code: u32,
        detail: String,
    },

    #[error("egress proxy error: {0}")]
    Proxy(String),

    #[error("WFP network broker error: {0}")]
    WfpBroker(String),

    #[error("credential broker error: {0}")]
    CredBroker(String),

    #[error("unsupported sandbox backend: {0}")]
    UnsupportedBackend(String),

    #[error("denied by sandbox policy: {0}")]
    PolicyDenied(String),

    #[error("failed to parse TOML file {}: {reason}", path.display())]
    Toml { path: PathBuf, reason: String },
}

pub type Result<T> = std::result::Result<T, SandboxError>;

impl SandboxError {
    /// Builds a `Win32` error from a raw error code or HRESULT.
    #[cfg(windows)]
    pub fn win32(api: &'static str, code: u32, detail: impl Into<String>) -> Self {
        SandboxError::Win32 {
            api,
            code,
            detail: detail.into(),
        }
    }

    /// Captures the current thread's `GetLastError()` code.
    #[cfg(windows)]
    pub fn last_win32(api: &'static str, detail: impl Into<String>) -> Self {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        Self::win32(api, code, detail)
    }
}
