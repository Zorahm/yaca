//! Host secret storage backed by Windows Credential Manager / OS keychain.
//! Secrets never enter the sandbox environment or filesystem.

use crate::error::{Result, SandboxError};

pub const SANDBOX_KEYRING_SERVICE: &str = "Yaca.Sandbox";

pub fn read_sandbox_secret(account: &str) -> Option<String> {
    keyring::Entry::new(SANDBOX_KEYRING_SERVICE, account)
        .ok()?
        .get_password()
        .ok()
        .filter(|s| !s.trim().is_empty())
}

pub fn read_git_secret(host: &str) -> Option<String> {
    read_sandbox_secret(&format!("git:{}", host.to_ascii_lowercase()))
        .or_else(|| read_sandbox_secret("git:default"))
}

pub fn store_sandbox_secret(account: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(SandboxError::Config("empty secret cannot be stored".into()));
    }
    keyring::Entry::new(SANDBOX_KEYRING_SERVICE, account)
        .and_then(|e| e.set_password(value))
        .map_err(|e| SandboxError::CredBroker(format!("keychain write failed: {e}")))
}

pub fn forget_sandbox_secret(account: &str) -> Result<()> {
    match keyring::Entry::new(SANDBOX_KEYRING_SERVICE, account)
        .and_then(|e| e.delete_credential())
    {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(SandboxError::CredBroker(format!("keychain delete failed: {e}"))),
    }
}
