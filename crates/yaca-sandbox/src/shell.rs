//! Sandbox shell resolution and strict allowlist environment sanitization.
//!
//! Security rules:
//! - Rejects `pwsh.exe` from Microsoft Store (`WindowsApps`) due to AppContainer ACLs.
//! - Builds the child environment strictly from a non-secret allowlist so NO host
//!   API keys, tokens, or credentials ever leak into the sandbox.
//! - Routes temp/cache/profile directories strictly into the leased slot folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::config::{NetworkMode, WorkspaceGrants};
use crate::error::{Result, SandboxError};
use crate::paths;

/// Resolved shell executable guaranteed safe from `WindowsApps` ACL blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxShell {
    /// MSI-installed PowerShell 7 (`pwsh.exe`).
    PwshMsi(PathBuf),
    /// Git for Windows Bash (`bash.exe`).
    GitBash(PathBuf),
    /// Windows Command Processor (`cmd.exe`).
    Cmd(PathBuf),
    /// Unix POSIX shell (`/bin/bash`, `/usr/bin/bash`, `/bin/sh`).
    UnixShell(PathBuf),
}

impl SandboxShell {
    pub fn exe_path(&self) -> &Path {
        match self {
            SandboxShell::PwshMsi(p)
            | SandboxShell::GitBash(p)
            | SandboxShell::Cmd(p)
            | SandboxShell::UnixShell(p) => p,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            SandboxShell::PwshMsi(_) => "pwsh.exe (MSI)",
            SandboxShell::GitBash(_) => "git-bash",
            SandboxShell::Cmd(_) => "cmd.exe",
            SandboxShell::UnixShell(_) => "sh",
        }
    }

    /// Builds argv for running `command` non-interactively through this shell.
    pub fn command_args(&self, command: &str) -> Vec<String> {
        match self {
            SandboxShell::PwshMsi(_) => vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-Command".into(),
                format!(
                    "$ProgressPreference='SilentlyContinue';\
                     if($PSStyle){{$PSStyle.OutputRendering='PlainText'}};\
                     [Console]::OutputEncoding=[System.Text.UTF8Encoding]::new($false);\
                     $OutputEncoding=[Console]::OutputEncoding;\
                     {command}\n\
                     if (-not $?) {{ if ($LASTEXITCODE) {{ exit $LASTEXITCODE }}; exit 1 }}\n\
                     exit 0"
                ),
            ],
            SandboxShell::GitBash(_) | SandboxShell::UnixShell(_) => {
                vec!["-c".into(), command.to_string()]
            }
            SandboxShell::Cmd(_) => vec!["/D".into(), "/S".into(), "/C".into(), command.to_string()],
        }
    }
}

/// Returns true if `path` resides inside a Microsoft Store `WindowsApps` folder
/// (either directly or after resolving its reparse target).
pub fn is_windows_apps_path(path: &Path) -> bool {
    let raw = path.to_string_lossy().to_ascii_lowercase();
    if raw.contains(r"\windowsapps\") || raw.contains("/windowsapps/") || raw.ends_with(r"\windowsapps") {
        return true;
    }
    if let Ok(canon) = std::fs::canonicalize(path) {
        let lower = canon.to_string_lossy().to_ascii_lowercase();
        if lower.contains(r"\windowsapps\") || lower.contains("/windowsapps/") {
            return true;
        }
    }
    false
}

/// Resolves the best non-Store shell executable safe inside AppContainer.
///
/// On Windows, MSYS2 `git-bash` fails inside AppContainer with
/// `NtCreateDirectoryObject(\BaseNamedObjects\msys-2.0...): 0xC0000022` because
/// AppContainer isolates the object namespace, so AppContainer resolution falls
/// back directly from MSI `pwsh.exe` to `cmd.exe`.
pub fn resolve_sandbox_shell(prefer_pwsh: bool) -> Result<SandboxShell> {
    #[cfg(windows)]
    {
        if prefer_pwsh {
            if let Some(pwsh) = find_msi_pwsh() {
                return Ok(SandboxShell::PwshMsi(pwsh));
            }
        }
        if let Some(cmd) = find_cmd_exe() {
            return Ok(SandboxShell::Cmd(cmd));
        }
        Err(SandboxError::FailClosed(
            "no usable Windows AppContainer shell found (MSI pwsh.exe or cmd.exe)".into(),
        ))
    }
    #[cfg(unix)]
    {
        let _ = prefer_pwsh;
        for candidate in ["/bin/bash", "/usr/bin/bash", "/bin/sh"] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Ok(SandboxShell::UnixShell(path));
            }
        }
        Err(SandboxError::FailClosed(
            "no usable Unix shell found (/bin/bash, /usr/bin/bash, /bin/sh)".into(),
        ))
    }
}

/// Returns `cmd.exe` directly on Windows (used as fallback when Git Bash/MSYS2
/// cannot initialize inside a restricted AppContainer).
#[cfg(windows)]
pub fn cmd_fallback() -> Result<SandboxShell> {
    find_cmd_exe()
        .map(SandboxShell::Cmd)
        .ok_or_else(|| SandboxError::FailClosed("System32\\cmd.exe not found".into()))
}

#[cfg(windows)]
pub fn find_msi_pwsh() -> Option<PathBuf> {
    let candidates = [
        r"C:\Program Files\PowerShell\7\pwsh.exe",
        r"C:\Program Files\PowerShell\7-preview\pwsh.exe",
    ];
    for raw in candidates {
        let p = PathBuf::from(raw);
        if p.is_file() && !is_windows_apps_path(&p) {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("pwsh.exe");
            if p.is_file() && !is_windows_apps_path(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(windows)]
pub fn find_git_bash() -> Option<PathBuf> {
    let fixed = [
        r"C:\Program Files\Git\bin\bash.exe",
        r"C:\Program Files\Git\usr\bin\bash.exe",
        r"C:\Program Files (x86)\Git\bin\bash.exe",
    ];
    for raw in fixed {
        let p = PathBuf::from(raw);
        if p.is_file() && !is_windows_apps_path(&p) {
            return Some(p);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let git = dir.join("git.exe");
            if git.is_file() && !is_windows_apps_path(&git) {
                if let Some(root) = dir.parent() {
                    for rel in [r"bin\bash.exe", r"usr\bin\bash.exe"] {
                        let bash = root.join(rel);
                        if bash.is_file() && !is_windows_apps_path(&bash) {
                            return Some(bash);
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn find_cmd_exe() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")) {
        let p = PathBuf::from(root).join("System32").join("cmd.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    let fallback = PathBuf::from(r"C:\Windows\System32\cmd.exe");
    fallback.is_file().then_some(fallback)
}

/// Filters `WindowsApps` entries out of a `PATH` string.
pub fn sanitize_path_var(raw: &str) -> String {
    let sep = if cfg!(windows) { ';' } else { ':' };
    raw.split(sep)
        .filter(|entry| {
            let trimmed = entry.trim();
            if trimmed.is_empty() {
                return false;
            }
            !is_windows_apps_path(Path::new(trimmed))
        })
        .collect::<Vec<_>>()
        .join(&sep.to_string())
}

/// Parameters for constructing the sanitized child environment.
pub struct EnvSpec<'a> {
    pub slot_home: &'a Path,
    pub slot_temp: &'a Path,
    pub slot_caches: &'a Path,
    pub network_mode: NetworkMode,
    pub proxy_port: Option<u16>,
    pub grants: &'a WorkspaceGrants,
    pub cred_pipe: Option<&'a str>,
    pub cred_helper_exe: Option<&'a Path>,
    pub session_id: &'a str,
    pub registry_placeholders: &'a BTreeMap<String, String>,
    pub toolchain_dirs: &'a [PathBuf],
    pub extra: &'a BTreeMap<String, String>,
}

/// Builds a strictly allowlisted child environment guaranteed to omit host secrets.
pub fn build_sanitized_env(spec: &EnvSpec<'_>) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();

    // Non-secret OS allowlist.
    const ALLOW_KEYS: &[&str] = &[
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "OS",
        "PATHEXT",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_IDENTIFIER",
        "PROCESSOR_LEVEL",
        "PROCESSOR_REVISION",
        "NUMBER_OF_PROCESSORS",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "PROGRAMW6432",
        "COMMONPROGRAMFILES",
        "COMMONPROGRAMFILES(X86)",
        "COMMONPROGRAMW6432",
        "PROGRAMDATA",
        "SYSTEMDRIVE",
        "LANG",
        "LC_ALL",
        "TERM",
    ];

    for (k, v) in std::env::vars() {
        let upper = k.to_ascii_uppercase();
        if upper == "PATH" {
            env.insert(if cfg!(windows) { "Path".into() } else { "PATH".into() }, sanitize_path_var(&v));
        } else if ALLOW_KEYS.contains(&upper.as_str()) {
            env.insert(k, v);
        }
    }

    // Isolated slot directories.
    let temp = spec.slot_temp.to_string_lossy().into_owned();
    let home = spec.slot_home.to_string_lossy().into_owned();
    let cargo_target = spec.slot_caches.join("cargo-target").to_string_lossy().into_owned();
    let npm_cache = spec.slot_caches.join("npm").to_string_lossy().into_owned();
    let pip_cache = spec.slot_caches.join("pip").to_string_lossy().into_owned();

    env.insert("TEMP".into(), temp.clone());
    env.insert("TMP".into(), temp.clone());
    env.insert("YACA_TEMP".into(), temp);
    env.insert("USERPROFILE".into(), home.clone());
    env.insert("HOME".into(), home.clone());
    env.insert("APPDATA".into(), spec.slot_home.join("AppData").join("Roaming").to_string_lossy().into_owned());
    env.insert("LOCALAPPDATA".into(), spec.slot_home.join("AppData").join("Local").to_string_lossy().into_owned());
    env.insert("CARGO_TARGET_DIR".into(), cargo_target);
    env.insert("npm_config_cache".into(), npm_cache);
    env.insert("PIP_CACHE_DIR".into(), pip_cache);

    // Expose host Rust toolchains only if explicitly listed in RX toolchains.
    if let Some(rustup) = std::env::var_os("RUSTUP_HOME").map(PathBuf::from).or_else(|| {
        std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".rustup"))
    }) {
        if dir_allowed_in_toolchains(&rustup, spec.toolchain_dirs) {
            env.insert("RUSTUP_HOME".into(), rustup.to_string_lossy().into_owned());
        }
    }
    if let Some(cargo) = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| {
        std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".cargo"))
    }) {
        let bin = cargo.join("bin");
        if dir_allowed_in_toolchains(&cargo, spec.toolchain_dirs)
            || dir_allowed_in_toolchains(&bin, spec.toolchain_dirs)
        {
            env.insert("CARGO_HOME".into(), cargo.to_string_lossy().into_owned());
        }
    }

    // Plain output without ANSI noise.
    env.insert("NO_COLOR".into(), "1".into());
    env.insert("FORCE_COLOR".into(), "0".into());
    env.insert("CLICOLOR".into(), "0".into());
    env.insert("YACA_SANDBOX".into(), "1".into());
    env.insert("YACA_SANDBOX_SESSION".into(), spec.session_id.to_string());

    // Network proxy wiring (Allowlist-Proxy mode).
    if spec.network_mode == NetworkMode::AllowlistProxy {
        if let Some(port) = spec.proxy_port {
            let proxy_url = format!("http://127.0.0.1:{port}");
            env.insert("HTTP_PROXY".into(), proxy_url.clone());
            env.insert("HTTPS_PROXY".into(), proxy_url.clone());
            env.insert("http_proxy".into(), proxy_url.clone());
            env.insert("https_proxy".into(), proxy_url.clone());
            env.insert("NO_PROXY".into(), String::new());
            env.insert("NPM_CONFIG_REGISTRY".into(), format!("{proxy_url}/npm/"));
            env.insert("PIP_INDEX_URL".into(), format!("{proxy_url}/pypi/simple/"));
            env.insert("CARGO_REGISTRIES_CRATES_IO_INDEX".into(), format!("{proxy_url}/crates/"));

            if let Some(tok) = spec.registry_placeholders.get("npm") {
                env.insert("NPM_CONFIG__AUTHTOKEN".into(), tok.clone());
            }
            if let Some(tok) = spec.registry_placeholders.get("crates") {
                env.insert("CARGO_REGISTRY_TOKEN".into(), tok.clone());
            }
            if let Some(tok) = spec.registry_placeholders.get("pypi") {
                env.insert("PIP_TRUSTED_HOST".into(), "127.0.0.1".into());
                env.insert("YACA_PYPI_TOKEN".into(), tok.clone());
            }

            // Route hosts with L7 path rules through the host reverse-proxy gateway so
            // git enforces org/repo restrictions without requiring a Schannel CA.
            let mut count = 0usize;
            for host in spec.grants.network.paths.keys() {
                env.insert(
                    format!("GIT_CONFIG_KEY_{count}"),
                    format!("url.{proxy_url}/https/{host}/.insteadOf"),
                );
                env.insert(format!("GIT_CONFIG_VALUE_{count}"), format!("https://{host}/"));
                count += 1;
            }
            if count > 0 {
                env.insert("GIT_CONFIG_COUNT".into(), count.to_string());
            }
        }
    }

    // Credential broker wiring (Named Pipe, zero host secrets inside env).
    if let Some(pipe) = spec.cred_pipe {
        env.insert("YACA_CRED_PIPE".into(), pipe.to_string());
        env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        if let Some(helper) = spec.cred_helper_exe {
            env.insert("GIT_ASKPASS".into(), helper.to_string_lossy().into_owned());
        }
    }

    // Caller extras may NOT inject secret env keys matching known patterns.
    for (k, v) in spec.extra {
        if !is_secret_env_name(k) {
            env.insert(k.clone(), v.clone());
        }
    }

    env
}

fn dir_allowed_in_toolchains(candidate: &Path, toolchains: &[PathBuf]) -> bool {
    let ck = paths::path_key(candidate);
    toolchains.iter().any(|t| {
        let tk = paths::path_key(t);
        ck == tk || ck.starts_with(&tk)
    })
}

fn is_secret_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.ends_with("_API_KEY")
        || upper.ends_with("_SECRET")
        || upper.ends_with("_PASSWORD")
        || upper.starts_with("AWS_")
        || upper.starts_with("ANTHROPIC_")
        || upper.starts_with("OPENAI_")
        || upper.starts_with("GH_TOKEN")
        || upper.starts_with("GITHUB_TOKEN")
}

/// Encodes an environment map as a Windows double-NUL-terminated UTF-16 block.
#[cfg(windows)]
pub fn encode_win32_env_block(env: &BTreeMap<String, String>) -> Vec<u16> {
    let mut out = Vec::new();
    for (k, v) in env {
        for ch in format!("{k}={v}").encode_utf16() {
            out.push(ch);
        }
        out.push(0);
    }
    if out.is_empty() {
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_windows_apps_paths_and_strips_from_path() {
        let store = Path::new(r"C:\Users\dev\AppData\Local\Microsoft\WindowsApps\pwsh.exe");
        assert!(is_windows_apps_path(store));
        assert!(!is_windows_apps_path(Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe")));

        let raw = r"C:\Windows\System32;C:\Users\dev\AppData\Local\Microsoft\WindowsApps;C:\Program Files\Git\cmd";
        let clean = sanitize_path_var(raw);
        if cfg!(windows) {
            assert!(!clean.to_ascii_lowercase().contains("windowsapps"), "{clean}");
            assert!(clean.contains(r"C:\Program Files\Git\cmd"));
        }
    }

    #[test]
    fn sanitized_env_drops_host_secrets() {
        std::env::set_var("ANTHROPIC_API_KEY", "sk-secret-do-not-leak");
        std::env::set_var("OPENAI_API_KEY", "sk-openai-do-not-leak");
        std::env::set_var("AWS_SECRET_ACCESS_KEY", "aws-secret");
        let grants = WorkspaceGrants::default();
        let placeholders = BTreeMap::new();
        let extra = BTreeMap::from([("MY_SAFE_VAR".into(), "ok".into()), ("ANTHROPIC_API_KEY".into(), "nope".into())]);
        let env = build_sanitized_env(&EnvSpec {
            slot_home: Path::new(r"C:\slot\home"),
            slot_temp: Path::new(r"C:\slot\temp"),
            slot_caches: Path::new(r"C:\slot\caches"),
            network_mode: NetworkMode::Offline,
            proxy_port: None,
            grants: &grants,
            cred_pipe: None,
            cred_helper_exe: None,
            session_id: "test",
            registry_placeholders: &placeholders,
            toolchain_dirs: &[],
            extra: &extra,
        });
        assert!(!env.contains_key("ANTHROPIC_API_KEY"));
        assert!(!env.contains_key("OPENAI_API_KEY"));
        assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"));
        assert_eq!(env.get("MY_SAFE_VAR").map(String::as_str), Some("ok"));
        assert_eq!(env.get("TEMP").map(String::as_str), Some(r"C:\slot\temp"));
        std::env::remove_var("ANTHROPIC_API_KEY");
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("AWS_SECRET_ACCESS_KEY");
    }
}
