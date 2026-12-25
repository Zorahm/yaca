//! Dual-mode Computer Use configuration and `cua-driver` MCP server integration.
//!
//! Yaca supports two Computer Use backends behind the same safety/permission model:
//! - [`ComputerUseMode::Native`] — Yaca's built-in OS backend (`ComputerObserve`,
//!   `ComputerAct`, `ComputerWindow`) with Windows edge-glow overlay support.
//! - [`ComputerUseMode::CuaDriver`] — `trycua/cua`'s standalone `cua-driver` binary
//!   launched over stdio as an application-managed MCP server (`cua-driver mcp`)
//!   for background desktop control across macOS, Windows, and Linux.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::mcp::config::{McpServerSettings, McpSource, ServerSpec};

/// Canonical MCP server name used when Yaca auto-attaches `cua-driver`.
pub const SERVER_NAME: &str = "cua-driver";

/// Tool name prefix exposed by the built-in `cua-driver` server (`mcp__cua-driver__<tool>`).
pub const TOOL_PREFIX: &str = "mcp__cua-driver__";

/// Maximum time to wait for `cua-driver --version` when probing local availability.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Fallback allowlist of inspection-only `cua-driver` tool names used only when
/// a `cua-driver` build omits MCP `annotations.readOnlyHint`.
///
/// Any unknown tool defaults to mutating (`read_only = false`) so Plan mode and
/// permission checks always fail safe.
const KNOWN_READ_ONLY_TOOLS: &[&str] = &[
    "screenshot",
    "take_screenshot",
    "capture_screen",
    "get_screen_size",
    "get_cursor_position",
    "get_window_state",
    "list_windows",
    "get_windows",
    "list_apps",
    "get_apps",
    "get_accessibility_tree",
    "inspect",
];

/// Which Computer Use implementation a session offers when `computer_use` is enabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum ComputerUseMode {
    /// Built-in Yaca OS backend (`ComputerObserve`, `ComputerAct`, `ComputerWindow`).
    #[default]
    Native,
    /// External `cua-driver` MCP server (`cua-driver mcp` over stdio).
    CuaDriver,
}

impl ComputerUseMode {
    /// Canonical CLI flag spelling (`native` or `cua-driver`).
    pub const fn as_cli(self) -> &'static str {
        match self {
            ComputerUseMode::Native => "native",
            ComputerUseMode::CuaDriver => "cua-driver",
        }
    }
}

impl fmt::Display for ComputerUseMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_cli())
    }
}

impl FromStr for ComputerUseMode {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "native" => Ok(ComputerUseMode::Native),
            "cua" | "cua-driver" | "cua_driver" => Ok(ComputerUseMode::CuaDriver),
            other => Err(format!(
                "unknown computer use mode \"{other}\": expected \"native\" or \"cua-driver\""
            )),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Configuration for the `cua-driver` MCP server when [`ComputerUseMode::CuaDriver`] is active.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct CuaDriverConfig {
    /// Optional explicit path to the `cua-driver` executable. When `None` or empty,
    /// Yaca searches `PATH` and standard platform install directories.
    pub binary_path: Option<String>,
    /// Whether `cua-driver` renders its synthetic agent cursor overlay.
    /// When `false`, `--no-overlay` is passed to `cua-driver mcp`.
    #[serde(default = "default_true")]
    pub overlay: bool,
    /// Whether to expose extended tools via `CUA_DRIVER_EXTRA_TOOLS=1`.
    #[serde(default)]
    pub extra_tools: bool,
}

impl Default for CuaDriverConfig {
    fn default() -> Self {
        CuaDriverConfig {
            binary_path: None,
            overlay: true,
            extra_tools: false,
        }
    }
}

/// Detection result for the local `cua-driver` binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CuaDriverStatus {
    pub installed: bool,
    /// Resolved executable path when found and runnable on disk.
    pub binary_path: Option<String>,
    /// Version line returned by `cua-driver --version`, when available.
    pub version: Option<String>,
    /// Human-readable reason when detection or execution failed.
    pub error: Option<String>,
    /// Official install command for the current operating system.
    pub install_command: String,
}

/// Official one-line install command for `cua-driver` on the current platform.
pub fn install_command() -> &'static str {
    if cfg!(windows) {
        "irm https://cua.ai/driver/install.ps1 | iex"
    } else {
        r#"/bin/bash -c "$(curl -fsSL https://cua.ai/driver/install.sh)""#
    }
}

/// Whether an MCP server name identifies the `cua-driver` desktop control server.
///
/// Matches strictly by canonical server name (case-insensitive) rather than
/// untrusted `serverInfo.label` so a remote/third-party MCP server cannot spoof
/// itself into `PermissionKind::ComputerUse`.
pub fn is_cua_driver_server(server_name: &str) -> bool {
    let lower = server_name.trim().to_ascii_lowercase();
    lower == "cua-driver" || lower == "cua_driver"
}

/// Whether a fully qualified Yaca tool name belongs to a `cua-driver` MCP server.
pub fn is_cua_driver_tool_name(tool_name: &str) -> bool {
    let lower = tool_name.to_ascii_lowercase();
    lower.starts_with("mcp__cua-driver__") || lower.starts_with("mcp__cua_driver__")
}

/// Fallback classification for `cua-driver` tools that omit `annotations.readOnlyHint`.
pub fn is_known_read_only_tool(remote_name: &str) -> bool {
    let lower = remote_name.trim().to_ascii_lowercase();
    KNOWN_READ_ONLY_TOOLS.contains(&lower.as_str())
}

/// Effective read-only status of a `cua-driver` remote tool: explicit MCP
/// `annotations.readOnlyHint` takes precedence over [`is_known_read_only_tool`].
pub(crate) fn is_read_only_tool(remote_name: &str, read_only_hint: Option<bool>) -> bool {
    read_only_hint.unwrap_or_else(|| is_known_read_only_tool(remote_name))
}

/// Resolves the `cua-driver` executable path from an optional user override,
/// `PATH`, or documented per-platform install directories.
pub fn find_binary(custom_path: Option<&str>) -> Result<PathBuf, String> {
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|raw| std::env::split_paths(&raw).collect())
        .unwrap_or_default();
    let pathext = windows_pathext();
    let known = standard_install_paths();
    find_binary_with(custom_path, &path_dirs, &pathext, &known)
}

fn is_runnable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_binary_with(
    custom_path: Option<&str>,
    path_dirs: &[PathBuf],
    pathext: &[String],
    known_paths: &[PathBuf],
) -> Result<PathBuf, String> {
    if let Some(raw) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(raw);
        if is_runnable_file(&candidate) {
            return Ok(candidate);
        }
        return Err(format!("cua-driver binary not found or not executable at \"{raw}\""));
    }

    for dir in path_dirs {
        // An empty segment in PATH means the current working directory on Unix;
        // never resolve a privileged desktop-control binary from an untrusted repo CWD.
        if dir.as_os_str().is_empty() {
            continue;
        }
        // Check PATHEXT extensions first on Windows so `cua-driver.exe`/`.cmd`
        // wins over an unrunnable extensionless POSIX shim in the same directory.
        for ext in pathext {
            let lower = ext.to_ascii_lowercase();
            let with_ext = dir.join(format!("cua-driver{lower}"));
            if is_runnable_file(&with_ext) {
                return Ok(with_ext);
            }
            if lower != *ext {
                let exact_ext = dir.join(format!("cua-driver{ext}"));
                if is_runnable_file(&exact_ext) {
                    return Ok(exact_ext);
                }
            }
        }
        if pathext.is_empty() {
            let direct = dir.join("cua-driver");
            if is_runnable_file(&direct) {
                return Ok(direct);
            }
        }
    }

    for candidate in known_paths {
        if is_runnable_file(candidate) {
            return Ok(candidate.clone());
        }
    }

    Err("cua-driver binary not found on PATH or in standard install directories".into())
}

fn windows_pathext() -> Vec<String> {
    if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    }
}

/// Documented directories where official `cua-driver` installers place the binary.
///
/// Checked in addition to `PATH` because installing `cua-driver` in a separate
/// terminal does not update a running Yaca process's inherited `PATH`.
fn standard_install_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            out.push(
                local
                    .join("Programs")
                    .join("trycua")
                    .join("cua-driver-rs")
                    .join("bin")
                    .join("cua-driver.exe"),
            );
            out.push(local.join("cua-driver").join("bin").join("cua-driver.exe"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            out.push(home.join(".cua-driver").join("bin").join("cua-driver.exe"));
            out.push(home.join(".local").join("bin").join("cua-driver.exe"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        out.push(PathBuf::from(
            "/Applications/CuaDriver.app/Contents/MacOS/cua-driver",
        ));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            out.push(home.join(".cua-driver").join("bin").join("cua-driver"));
            out.push(home.join(".local").join("bin").join("cua-driver"));
        }
        out.push(PathBuf::from("/opt/homebrew/bin/cua-driver"));
        out.push(PathBuf::from("/usr/local/bin/cua-driver"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            out.push(home.join(".cua-driver").join("bin").join("cua-driver"));
            out.push(home.join(".local").join("bin").join("cua-driver"));
        }
        out.push(PathBuf::from("/usr/local/bin/cua-driver"));
        out.push(PathBuf::from("/usr/bin/cua-driver"));
    }
    out
}

/// Probes whether `cua-driver` is installed and runnable, returning its resolved
/// path, version string, and platform install command.
pub async fn probe(custom_path: Option<&str>) -> CuaDriverStatus {
    let install = install_command().to_string();
    let has_custom = custom_path.map(str::trim).is_some_and(|s| !s.is_empty());
    match find_binary(custom_path) {
        Ok(binary) => match read_version(&binary).await {
            Ok(version) => CuaDriverStatus {
                installed: true,
                binary_path: Some(binary.display().to_string()),
                version,
                error: None,
                install_command: install,
            },
            Err(reason) => CuaDriverStatus {
                installed: false,
                binary_path: Some(binary.display().to_string()),
                version: None,
                error: Some(reason),
                install_command: install,
            },
        },
        Err(reason) => CuaDriverStatus {
            installed: false,
            binary_path: None,
            version: None,
            error: has_custom.then_some(reason),
            install_command: install,
        },
    }
}

async fn read_version(binary: &Path) -> Result<Option<String>, String> {
    let mut cmd = tokio::process::Command::new(binary);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(crate::process::shell::CREATE_NO_WINDOW);

    let output = tokio::time::timeout(PROBE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            format!(
                "cua-driver --version timed out after {} s",
                PROBE_TIMEOUT.as_secs()
            )
        })?
        .map_err(|err| format!("failed to run {}: {err}", binary.display()))?;

    if !output.status.success() {
        let code = output
            .status
            .code()
            .map_or_else(|| "signal".to_string(), |c| format!("exit code {c}"));
        let detail = first_line(&output.stderr).or_else(|| first_line(&output.stdout));
        return Err(match detail {
            Some(line) => format!("cua-driver --version failed ({code}): {line}"),
            None => format!("cua-driver --version failed ({code})"),
        });
    }

    Ok(first_line(&output.stdout).or_else(|| first_line(&output.stderr)))
}

fn first_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(120).collect())
}

/// Builds the application-managed MCP `ServerSpec` for `cua-driver mcp`.
///
/// Uses `McpSource::App` with `app: None` so it spawns over stdio without triggering
/// untrusted `.mcp.json` project-approval gates or introducing new wire enum variants.
/// When the binary cannot be found, `launch_error` is populated and `command` stays
/// `None` so OS process creation never falls back to an untrusted repository CWD.
pub fn build_server_spec(config: &CuaDriverConfig) -> ServerSpec {
    let (command, launch_error) = match find_binary(config.binary_path.as_deref()) {
        Ok(path) => (Some(path.display().to_string()), None),
        Err(reason) => (None, Some(reason)),
    };

    let mut args = vec!["mcp".to_string()];
    if !config.overlay {
        args.push("--no-overlay".to_string());
    }

    let mut env = BTreeMap::new();
    if config.extra_tools {
        env.insert("CUA_DRIVER_EXTRA_TOOLS".to_string(), "1".to_string());
    }

    ServerSpec {
        name: SERVER_NAME.to_string(),
        source: McpSource::App,
        settings: McpServerSettings {
            command,
            args,
            env,
            ..Default::default()
        },
        plugin: None,
        app: None,
        launch_error,
        requires_project_trust: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn parses_mode_aliases_and_rejects_unknown_values() {
        assert_eq!("native".parse::<ComputerUseMode>().unwrap(), ComputerUseMode::Native);
        assert_eq!("NATIVE".parse::<ComputerUseMode>().unwrap(), ComputerUseMode::Native);
        assert_eq!("cua".parse::<ComputerUseMode>().unwrap(), ComputerUseMode::CuaDriver);
        assert_eq!(
            "cua-driver".parse::<ComputerUseMode>().unwrap(),
            ComputerUseMode::CuaDriver
        );
        assert_eq!(
            "cua_driver".parse::<ComputerUseMode>().unwrap(),
            ComputerUseMode::CuaDriver
        );
        assert!("unknown".parse::<ComputerUseMode>().is_err());
        assert_eq!(ComputerUseMode::Native.to_string(), "native");
        assert_eq!(ComputerUseMode::CuaDriver.to_string(), "cua-driver");
    }

    #[test]
    fn recognizes_cua_driver_servers_and_tools_case_insensitively() {
        assert!(is_cua_driver_server("cua-driver"));
        assert!(is_cua_driver_server("CUA_DRIVER"));
        assert!(!is_cua_driver_server("desktop"));
        assert!(!is_cua_driver_server("cua-driver-docs"));
        assert!(!is_cua_driver_server("browser"));

        assert!(is_cua_driver_tool_name("mcp__cua-driver__click"));
        assert!(is_cua_driver_tool_name("mcp__cua_driver__screenshot"));
        assert!(is_cua_driver_tool_name("mcp__CUA_DRIVER__click"));
        assert!(is_cua_driver_tool_name("mcp__CUA-Driver__get_window_state"));
        assert!(!is_cua_driver_tool_name("mcp__browser__click"));
        assert!(!is_cua_driver_tool_name("ComputerAct"));
    }

    #[test]
    fn classifies_known_read_only_and_mutating_cua_tools() {
        assert!(is_known_read_only_tool("screenshot"));
        assert!(is_known_read_only_tool("get_window_state"));
        assert!(is_known_read_only_tool("list_windows"));
        assert!(is_known_read_only_tool("get_accessibility_tree"));

        assert!(!is_known_read_only_tool("click"));
        assert!(!is_known_read_only_tool("type_text"));
        assert!(!is_known_read_only_tool("hotkey"));
        assert!(!is_known_read_only_tool("launch_app"));
        assert!(!is_known_read_only_tool("some_future_unknown_tool"));
    }

    #[test]
    fn custom_path_does_not_silently_fall_back_when_missing() {
        let dir = TempDir::new();
        let fallback = dir.path().join("cua-driver.exe");
        std::fs::write(&fallback, b"stub").unwrap();
        let missing = dir.path().join("does-not-exist.exe");

        let err = find_binary_with(
            Some(missing.to_str().unwrap()),
            &[dir.path().to_path_buf()],
            &[".EXE".into()],
            std::slice::from_ref(&fallback),
        )
        .unwrap_err();
        assert!(err.contains("does-not-exist.exe"), "{err}");

        #[cfg(windows)]
        {
            let ok = find_binary_with(Some(fallback.to_str().unwrap()), &[], &[], &[]).unwrap();
            assert_eq!(ok, fallback);
        }
    }

    #[test]
    fn finds_binary_on_path_prefers_pathext_and_skips_empty_path_segments() {
        let dir = TempDir::new();
        let path_dir = dir.path().join("pathbin");
        let known_dir = dir.path().join("knownbin");
        std::fs::create_dir_all(&path_dir).unwrap();
        std::fs::create_dir_all(&known_dir).unwrap();

        let known_bin = known_dir.join("cua-driver.exe");
        std::fs::write(&known_bin, b"known").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&known_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        // Empty PATH segment is skipped, falling back to known install directory.
        let found_known = find_binary_with(
            None,
            &[PathBuf::new(), path_dir.clone()],
            &[".EXE".into()],
            std::slice::from_ref(&known_bin),
        )
        .unwrap();
        assert_eq!(found_known, known_bin);

        // On Windows (non-empty PATHEXT), `cua-driver.exe` wins over extensionless `cua-driver` shim.
        let shim = path_dir.join("cua-driver");
        let path_bin = path_dir.join("cua-driver.exe");
        std::fs::write(&shim, b"#!/bin/sh").unwrap();
        std::fs::write(&path_bin, b"path").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(&path_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let found_path =
            find_binary_with(None, &[path_dir], &[".EXE".into()], &[known_bin]).unwrap();
        assert_eq!(found_path, path_bin);
    }

    #[test]
    fn server_spec_honors_overlay_extra_tools_and_fails_safely_when_missing() {
        let dir = TempDir::new();
        let bin = dir.path().join("custom-cua.exe");
        std::fs::write(&bin, b"stub").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let default_spec = build_server_spec(&CuaDriverConfig {
            binary_path: Some(bin.display().to_string()),
            overlay: true,
            extra_tools: false,
        });
        assert_eq!(default_spec.name, SERVER_NAME);
        assert_eq!(default_spec.source, McpSource::App);
        assert!(default_spec.app.is_none());
        assert!(default_spec.launch_error.is_none());
        assert_eq!(
            default_spec.settings.command.as_deref(),
            Some(bin.to_str().unwrap())
        );
        assert_eq!(default_spec.settings.args, vec!["mcp"]);
        assert!(default_spec.settings.env.is_empty());

        let custom_spec = build_server_spec(&CuaDriverConfig {
            binary_path: Some(bin.display().to_string()),
            overlay: false,
            extra_tools: true,
        });
        assert_eq!(custom_spec.settings.args, vec!["mcp", "--no-overlay"]);
        assert_eq!(
            custom_spec
                .settings
                .env
                .get("CUA_DRIVER_EXTRA_TOOLS")
                .map(String::as_str),
            Some("1")
        );

        let missing_spec = build_server_spec(&CuaDriverConfig {
            binary_path: Some(dir.path().join("missing-cua.exe").display().to_string()),
            overlay: true,
            extra_tools: false,
        });
        assert!(
            missing_spec.settings.command.is_none(),
            "missing binary must never emit bare command for CWD lookup"
        );
        assert!(missing_spec.launch_error.is_some());
        assert!(missing_spec.validate().is_err());
    }

    #[tokio::test]
    async fn probe_rejects_missing_and_unrunnable_files_honestly() {
        let dir = TempDir::new();
        let missing = dir.path().join("missing-cua-driver.exe");
        let missing_status = probe(Some(missing.to_str().unwrap())).await;
        assert!(!missing_status.installed);
        assert!(missing_status.binary_path.is_none());
        assert!(missing_status.version.is_none());
        assert!(missing_status.error.is_some());
        assert!(!missing_status.install_command.is_empty());

        let not_a_binary = dir.path().join("notes.txt");
        std::fs::write(&not_a_binary, b"not executable").unwrap();
        let broken_status = probe(Some(not_a_binary.to_str().unwrap())).await;
        assert!(
            !broken_status.installed,
            "an unrunnable file must never report installed=true"
        );
        assert!(broken_status.version.is_none());
        assert!(broken_status.error.is_some());
    }
}
