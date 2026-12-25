//! TOML configuration schemas matching §10 of the `yaca-sandbox` specification:
//! - Host global policy: `%LOCALAPPDATA%\Yaca\sandbox\policy.toml`
//! - Untrusted project manifest: `<project_root>\.yaca\sandbox.toml`
//! - Host approved workspace grants: `workspaces\<sha256>\grants.toml`

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{Result, SandboxError};
use crate::paths;

/// Supported sandbox execution backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub enum BackendKind {
    /// Default on Windows: pure Win32 AppContainer + Job Object + IOCP.
    #[serde(rename = "win32-appcontainer")]
    Win32AppContainer,
    /// Optional opt-in Windows 11 24H2+ backend wrapping `mxc.exe`.
    #[serde(rename = "win-mxc")]
    WinMxc,
    /// Optional heavy tier running inside WSL2.
    #[serde(rename = "wsl2")]
    Wsl2,
    /// Linux Bubblewrap backend.
    #[serde(rename = "linux-bwrap")]
    UnixBwrap,
    /// macOS Seatbelt backend.
    #[serde(rename = "macos-seatbelt")]
    MacosSeatbelt,
}

#[allow(clippy::derivable_impls)]
impl Default for BackendKind {
    fn default() -> Self {
        #[cfg(windows)]
        {
            BackendKind::Win32AppContainer
        }
        #[cfg(target_os = "macos")]
        {
            BackendKind::MacosSeatbelt
        }
        #[cfg(all(not(windows), not(target_os = "macos")))]
        {
            BackendKind::UnixBwrap
        }
    }
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BackendKind::Win32AppContainer => "win32-appcontainer",
            BackendKind::WinMxc => "win-mxc",
            BackendKind::Wsl2 => "wsl2",
            BackendKind::UnixBwrap => "linux-bwrap",
            BackendKind::MacosSeatbelt => "macos-seatbelt",
        }
    }
}

/// Network isolation mode for sandboxed commands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkMode {
    /// Zero-UAC default: all network traffic (TCP/UDP/ICMP/DNS) is blocked by the OS.
    #[default]
    Offline,
    /// Host Rust egress proxy + WFP loopback exemption restricted to the proxy port.
    AllowlistProxy,
}

impl NetworkMode {
    pub fn as_str(self) -> &'static str {
        match self {
            NetworkMode::Offline => "offline",
            NetworkMode::AllowlistProxy => "allowlist-proxy",
        }
    }
}

/// Host global policy stored at `%LOCALAPPDATA%\Yaca\sandbox\policy.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalPolicy {
    pub backend: BackendConfig,
    pub network: NetworkConfig,
    pub limits: LimitsConfig,
    pub toolchains: ToolchainsConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackendConfig {
    pub preferred: BackendKind,
    /// Fail-closed invariant: `false` is rejected at load time so commands can
    /// never silently fall back to the bare host.
    pub fail_closed: bool,
    pub pool_size: u32,
}

impl Default for BackendConfig {
    fn default() -> Self {
        BackendConfig {
            preferred: BackendKind::default(),
            fail_closed: true,
            pool_size: 4,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    pub mode: NetworkMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitsConfig {
    pub max_memory_mb: u64,
    pub max_processes: u32,
    pub max_cpu_percent: u32,
    pub command_timeout_sec: u64,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        LimitsConfig {
            max_memory_mb: 4096,
            max_processes: 64,
            max_cpu_percent: 70,
            command_timeout_sec: 600,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolchainsConfig {
    pub read_execute: Vec<String>,
}

impl Default for ToolchainsConfig {
    fn default() -> Self {
        #[cfg(windows)]
        let read_execute = vec![
            r"C:\Program Files\Git".to_string(),
            r"C:\Program Files\nodejs".to_string(),
            r"%USERPROFILE%\.rustup".to_string(),
            r"%USERPROFILE%\.cargo\bin".to_string(),
        ];
        #[cfg(not(windows))]
        let read_execute = vec![
            "/usr".to_string(),
            "/bin".to_string(),
            "/lib".to_string(),
            "/lib64".to_string(),
        ];
        ToolchainsConfig { read_execute }
    }
}

impl GlobalPolicy {
    pub fn validate(&self) -> Result<()> {
        if !self.backend.fail_closed {
            return Err(SandboxError::FailClosed(
                "backend.fail_closed must be true; silent fallback to the host is forbidden"
                    .into(),
            ));
        }
        if !(1..=16).contains(&self.backend.pool_size) {
            return Err(SandboxError::Config(format!(
                "backend.pool_size must be between 1 and 16, got {}",
                self.backend.pool_size
            )));
        }
        if self.limits.max_processes == 0 {
            return Err(SandboxError::Config(
                "limits.max_processes must be at least 1".into(),
            ));
        }
        if self.limits.max_memory_mb < 64 {
            return Err(SandboxError::Config(format!(
                "limits.max_memory_mb must be at least 64 MB, got {}",
                self.limits.max_memory_mb
            )));
        }
        if !(1..=100).contains(&self.limits.max_cpu_percent) {
            return Err(SandboxError::Config(format!(
                "limits.max_cpu_percent must be between 1 and 100, got {}",
                self.limits.max_cpu_percent
            )));
        }
        if self.limits.command_timeout_sec == 0 {
            return Err(SandboxError::Config(
                "limits.command_timeout_sec must be at least 1 second".into(),
            ));
        }
        Ok(())
    }

    /// Loads `<home>/policy.toml` or initializes it with defaults if missing.
    /// Invalid or corrupt files fail closed immediately.
    pub fn load_or_init(home: &Path) -> Result<Self> {
        let path = paths::policy_path(home);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let policy: GlobalPolicy = toml::from_str(&text).map_err(|e| {
                    SandboxError::Toml {
                        path: path.clone(),
                        reason: e.to_string(),
                    }
                })?;
                policy.validate()?;
                Ok(policy)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let policy = GlobalPolicy::default();
                let text = toml::to_string_pretty(&policy)
                    .map_err(|err| SandboxError::Config(err.to_string()))?;
                paths::write_atomic(&path, text.as_bytes())?;
                Ok(policy)
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// Untrusted declarative manifest stored in `<project_root>/.yaca/sandbox.toml`.
/// Never applied until the human approves its SHA-256 fingerprint via TOFU.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectManifest {
    pub network: ManifestNetwork,
    pub git: ManifestGit,
    pub filesystem: ManifestFilesystem,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManifestNetwork {
    pub allow_domains: Vec<String>,
    pub paths: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManifestGit {
    pub allow_push_branches: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManifestFilesystem {
    pub extra_read_paths: Vec<String>,
    pub extra_write_paths: Vec<String>,
}

impl ProjectManifest {
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        let manifest: ProjectManifest = toml::from_str(text).map_err(|e| SandboxError::Toml {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
        Ok(manifest)
    }

    pub fn is_empty(&self) -> bool {
        self.network.allow_domains.is_empty()
            && self.network.paths.is_empty()
            && self.git.allow_push_branches.is_empty()
            && self.filesystem.extra_read_paths.is_empty()
            && self.filesystem.extra_write_paths.is_empty()
    }
}

/// Trusted host-stored grants for a project (`workspaces/<sha256>/grants.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceGrants {
    pub network: ManifestNetwork,
    pub git: ManifestGit,
    pub filesystem: ManifestFilesystem,
}

impl WorkspaceGrants {
    pub fn load(home: &Path, project_root: &Path) -> Result<Self> {
        let path = paths::grants_path(home, project_root);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|e| SandboxError::Toml {
                path,
                reason: e.to_string(),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WorkspaceGrants::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save_atomic(&self, home: &Path, project_root: &Path) -> Result<()> {
        let path = paths::grants_path(home, project_root);
        let text =
            toml::to_string_pretty(self).map_err(|e| SandboxError::Config(e.to_string()))?;
        paths::write_atomic(&path, text.as_bytes())
    }

    /// Merges an approved project manifest into these grants (deduplicating entries).
    pub fn merge_manifest(&mut self, manifest: &ProjectManifest) {
        for domain in &manifest.network.allow_domains {
            let norm = normalize_domain(domain);
            if !norm.is_empty() && !self.network.allow_domains.contains(&norm) {
                self.network.allow_domains.push(norm);
            }
        }
        for (host, patterns) in &manifest.network.paths {
            let norm_host = normalize_domain(host);
            let entry = self.network.paths.entry(norm_host).or_default();
            for pat in patterns {
                let clean = pat.trim().trim_start_matches('/').to_string();
                if !clean.is_empty() && !entry.contains(&clean) {
                    entry.push(clean);
                }
            }
        }
        for branch in &manifest.git.allow_push_branches {
            let clean = branch.trim().to_string();
            if !clean.is_empty() && !self.git.allow_push_branches.contains(&clean) {
                self.git.allow_push_branches.push(clean);
            }
        }
        for path in &manifest.filesystem.extra_read_paths {
            let clean = path.trim().to_string();
            if !clean.is_empty() && !self.filesystem.extra_read_paths.contains(&clean) {
                self.filesystem.extra_read_paths.push(clean);
            }
        }
        for path in &manifest.filesystem.extra_write_paths {
            let clean = path.trim().to_string();
            if !clean.is_empty() && !self.filesystem.extra_write_paths.contains(&clean) {
                self.filesystem.extra_write_paths.push(clean);
            }
        }
    }
}

/// Normalizes a hostname for consistent allowlist comparisons.
pub fn normalize_domain(raw: &str) -> String {
    raw.trim()
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_spec_section_10_project_manifest() {
        let raw = r#"
[network]
allow_domains = [
    "crates.io",
    "static.crates.io",
    "index.crates.io",
]

[network.paths]
"github.com" = ["my-org/my-repo/*"]

[git]
allow_push_branches = ["yaca/*", "fix/*"]
"#;
        let parsed = ProjectManifest::parse(raw, Path::new("sandbox.toml")).unwrap();
        assert_eq!(parsed.network.allow_domains.len(), 3);
        assert_eq!(
            parsed.network.paths.get("github.com").unwrap(),
            &vec!["my-org/my-repo/*".to_string()]
        );
        assert_eq!(parsed.git.allow_push_branches, vec!["yaca/*", "fix/*"]);
    }

    #[test]
    fn parses_spec_section_10_global_policy_and_rejects_fail_open() {
        let raw = r#"
[backend]
preferred = "win32-appcontainer"
fail_closed = true
pool_size = 4

[limits]
max_memory_mb = 4096
max_processes = 64
max_cpu_percent = 70
command_timeout_sec = 600

[toolchains]
read_execute = [
    "C:\\Program Files\\Git",
    "C:\\Program Files\\nodejs",
    "%USERPROFILE%\\.rustup",
    "%USERPROFILE%\\.cargo\\bin",
]
"#;
        let parsed: GlobalPolicy = toml::from_str(raw).unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed.backend.preferred, BackendKind::Win32AppContainer);
        assert_eq!(parsed.limits.max_cpu_percent, 70);

        let insecure = raw.replace("fail_closed = true", "fail_closed = false");
        let bad: GlobalPolicy = toml::from_str(&insecure).unwrap();
        assert!(matches!(bad.validate(), Err(SandboxError::FailClosed(_))));
    }
}
