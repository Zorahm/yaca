//! Yaca Verify agent tools (`verify_process`, `verify_browser`, `verify_http`,
//! `verify_exec`), exposed exclusively while a verification session is active.

mod browser;
mod exec;
mod http;
mod process;

use std::sync::Arc;

use crate::runtime_verify::security::{extract_host, is_loopback_host};
use crate::runtime_verify::VerifyOrchestrator;
use crate::tool::Tool;

pub const VERIFY_TOOL_NAMES: &[&str] = &[
    "verify_process",
    "verify_browser",
    "verify_http",
    "verify_exec",
];

/// Builds the four Verify tools bound to `orch`.
pub fn tools(orch: Arc<VerifyOrchestrator>) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(process::VerifyProcess::new(orch.clone())),
        Arc::new(browser::VerifyBrowser::new(orch.clone())),
        Arc::new(http::VerifyHttp::new(orch.clone())),
        Arc::new(exec::VerifyExec::new(orch)),
    ]
}

/// Validates that `url` uses HTTP/HTTPS and targets a loopback host only.
/// Returns `Err(blocked_host)` for non-loopback targets.
pub fn ensure_loopback_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| trimmed.to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = extract_host(host_port);
    if host.is_empty() || !is_loopback_host(&host) {
        return Err(if host.is_empty() {
            trimmed.to_string()
        } else {
            host
        });
    }
    Ok(())
}
