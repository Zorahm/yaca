//! Optional OS-level process sandboxing for shell commands.
//!
//! - **Linux**: wraps `/bin/sh -c` in Bubblewrap (`bwrap`) with a read-only
//!   root filesystem, writable mounts only for the session's workspace roots
//!   and `/tmp`, and empty `tmpfs` overlays hiding sensitive home credential
//!   directories (`~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube`, `~/.docker`,
//!   `~/.config/gh`). Fails closed if `sandbox` is enabled and `bwrap` is not
//!   installed.
//! - **macOS**: wraps `/bin/sh -c` in `/usr/bin/sandbox-exec` with a Seatbelt
//!   profile that denies reads to sensitive credential directories and restricts
//!   writes to workspace roots and temporary directories. Fails closed if
//!   `sandbox-exec` is missing.
//! - **Windows**: relies on `JobGuard` with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`,
//!   active process cap, and `JOB_OBJECT_UILIMIT_ALL` (clipboard/desktop
//!   isolation).

#[cfg(any(unix, test))]
use std::path::Path;
use std::path::PathBuf;

/// Sandbox configuration passed to shell spawning.
#[derive(Debug, Clone, Default)]
pub struct Sandbox {
    pub enabled: bool,
    pub writable_roots: Vec<PathBuf>,
}

impl Sandbox {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn enabled(writable_roots: Vec<PathBuf>) -> Self {
        Sandbox {
            enabled: true,
            writable_roots,
        }
    }
}

/// Builds a sandboxed `std::process::Command` on Linux using `bwrap`.
#[cfg(target_os = "linux")]
pub fn linux_bwrap_command(
    shell: &str,
    command: &str,
    cwd: &Path,
    writable_roots: &[PathBuf],
) -> std::io::Result<std::process::Command> {
    use std::os::unix::process::CommandExt;

    if !on_path("bwrap") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "OS sandbox is enabled, but `bwrap` (bubblewrap) was not found on PATH. \
             Install bubblewrap or disable the OS sandbox setting.",
        ));
    }

    let mut cmd = std::process::Command::new("bwrap");
    cmd.args([
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]);

    for root in writable_roots {
        if root.exists() {
            cmd.arg("--bind").arg(root).arg(root);
        }
    }

    // Mask sensitive user credential directories if present.
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for rel in [
            ".ssh",
            ".aws",
            ".gnupg",
            ".kube",
            ".docker",
            ".config/gh",
        ] {
            let dir = home.join(rel);
            if dir.is_dir() {
                cmd.arg("--tmpfs").arg(&dir);
            }
        }
    }

    cmd.arg("--chdir")
        .arg(cwd)
        .args(["--", shell, "-c", command]);
    cmd.process_group(0);
    Ok(cmd)
}

/// Builds a sandboxed `std::process::Command` on macOS using `sandbox-exec`.
#[cfg(target_os = "macos")]
pub fn macos_seatbelt_command(
    shell: &str,
    command: &str,
    writable_roots: &[PathBuf],
) -> std::io::Result<std::process::Command> {
    use std::os::unix::process::CommandExt;

    let binary = Path::new("/usr/bin/sandbox-exec");
    if !binary.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "OS sandbox is enabled, but `/usr/bin/sandbox-exec` is unavailable.",
        ));
    }

    let profile = build_seatbelt_profile(
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        writable_roots,
    );
    let mut cmd = std::process::Command::new(binary);
    cmd.args(["-p", &profile, shell, "-c", command]);
    cmd.process_group(0);
    Ok(cmd)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn build_seatbelt_profile(home: Option<&Path>, writable_roots: &[PathBuf]) -> String {
    let mut lines = vec![
        "(version 1)".to_string(),
        "(allow default)".to_string(),
        "(deny file-write*)".to_string(),
        "(allow file-write* (subpath \"/tmp\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (subpath \"/dev\"))".to_string(),
    ];
    for root in writable_roots {
        let escaped = escape_sbpl(&root.to_string_lossy());
        lines.push(format!("(allow file-write* (subpath \"{escaped}\"))"));
    }
    if let Some(home) = home {
        let base = home.to_string_lossy().replace('\\', "/");
        let base = base.trim_end_matches('/');
        for rel in [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".config/gh"] {
            let escaped = escape_sbpl(&format!("{base}/{rel}"));
            lines.push(format!("(deny file-read* (subpath \"{escaped}\"))"));
        }
    }
    lines.join("\n")
}

#[cfg(any(target_os = "macos", test))]
fn escape_sbpl(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "linux")]
fn on_path(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seatbelt_profile_restricts_writes_and_blocks_secret_reads() {
        let profile = build_seatbelt_profile(
            Some(Path::new("/Users/dev")),
            &[PathBuf::from("/Users/dev/work")],
        );
        assert!(profile.contains("(deny file-write*)"));
        assert!(profile.contains("(allow file-write* (subpath \"/Users/dev/work\"))"));
        assert!(profile.contains("(deny file-read* (subpath \"/Users/dev/.ssh\"))"));
        assert!(profile.contains("(deny file-read* (subpath \"/Users/dev/.aws\"))"));
    }
}
