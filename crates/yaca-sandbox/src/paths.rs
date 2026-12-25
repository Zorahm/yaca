//! Trusted host storage layout vs untrusted project `.yaca/sandbox.toml`.
//!
//! Nothing security-critical or auditable is stored inside `<project_root>`.
//! All policies, approved grants, slot directories, pool state, and append-only
//! JSONL audit logs live under `%LOCALAPPDATA%\Yaca\sandbox\` on Windows (or
//! `$YACA_HOME/sandbox`).

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{Result, SandboxError};

/// Subdirectory under the Yaca application directory holding sandbox state.
pub const SANDBOX_DIR: &str = "sandbox";

/// Filename of the global host policy TOML.
pub const POLICY_FILE: &str = "policy.toml";

/// Filename of the fixed slot pool state JSON.
pub const POOL_FILE: &str = "pool.json";

/// Lockfile coordinating concurrent slot pool acquisitions across processes.
pub const POOL_LOCK_FILE: &str = "pool.lock";

/// Filename of approved project grants inside `workspaces/<hash>/`.
pub const GRANTS_FILE: &str = "grants.toml";

/// Filename holding the SHA-256 hex digest of the last approved `.yaca/sandbox.toml`.
pub const MANIFEST_HASH_FILE: &str = "manifest.sha256";

/// Relative path of the untrusted declarative project manifest.
pub const PROJECT_MANIFEST_REL: &str = ".yaca/sandbox.toml";

/// Resolves the trusted host sandbox root directory.
///
/// Priority:
/// 1. Explicit `override_home` (used by tests and callers passing a custom root)
/// 2. `YACA_HOME` environment variable (`<YACA_HOME>/sandbox`)
/// 3. Platform default (`%LOCALAPPDATA%\Yaca\sandbox` on Windows,
///    `$HOME/Library/Application Support/Yaca/sandbox` on macOS,
///    `$XDG_CONFIG_HOME/Yaca/sandbox` or `$HOME/.config/Yaca/sandbox` on Linux)
pub fn sandbox_home(override_home: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = override_home {
        return Ok(dir.to_path_buf());
    }
    if let Some(custom) = std::env::var_os("YACA_HOME") {
        if !custom.is_empty() {
            return Ok(PathBuf::from(custom).join(SANDBOX_DIR));
        }
    }
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
    };
    let base = base.ok_or_else(|| {
        SandboxError::Config("could not resolve platform Yaca data directory".into())
    })?;
    Ok(base.join("Yaca").join(SANDBOX_DIR))
}

/// Canonicalizes a path for stable display and hashing, stripping Windows `\\?\`
/// verbatim prefixes.
pub fn normalize_path(path: &Path) -> PathBuf {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = canon.to_string_lossy();
    let stripped = match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    };
    PathBuf::from(stripped)
}

/// Computes the canonical comparison key of a project path (lowercase on Windows).
pub fn path_key(path: &Path) -> String {
    let normalized = normalize_path(path);
    let trimmed = normalized
        .to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string();
    if cfg!(windows) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed
    }
}

/// Lowercase SHA-256 hex digest of the canonical project root path (64 hex chars).
pub fn workspace_hash(project_root: &Path) -> String {
    let key = path_key(project_root);
    let digest = Sha256::digest(key.as_bytes());
    hex_lower(&digest)
}

/// Lowercase SHA-256 hex digest of arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_lower(&digest)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn policy_path(home: &Path) -> PathBuf {
    home.join(POLICY_FILE)
}

pub fn pool_path(home: &Path) -> PathBuf {
    home.join(POOL_FILE)
}

pub fn pool_lock_path(home: &Path) -> PathBuf {
    home.join(POOL_LOCK_FILE)
}

pub fn workspace_dir(home: &Path, project_root: &Path) -> PathBuf {
    home.join("workspaces").join(workspace_hash(project_root))
}

pub fn grants_path(home: &Path, project_root: &Path) -> PathBuf {
    workspace_dir(home, project_root).join(GRANTS_FILE)
}

pub fn manifest_hash_path(home: &Path, project_root: &Path) -> PathBuf {
    workspace_dir(home, project_root).join(MANIFEST_HASH_FILE)
}

pub fn slot_dir(home: &Path, slot_index: u32) -> PathBuf {
    home.join("slots").join(format!("slot-{slot_index}"))
}

pub fn slot_temp_dir(home: &Path, slot_index: u32) -> PathBuf {
    slot_dir(home, slot_index).join("temp")
}

pub fn slot_caches_dir(home: &Path, slot_index: u32) -> PathBuf {
    slot_dir(home, slot_index).join("caches")
}

pub fn slot_home_dir(home: &Path, slot_index: u32) -> PathBuf {
    slot_dir(home, slot_index).join("home")
}

pub fn audit_dir(home: &Path) -> PathBuf {
    home.join("audit")
}

pub fn audit_log_path(home: &Path, session_id: &str) -> PathBuf {
    audit_dir(home).join(format!("{session_id}.jsonl"))
}

pub fn project_manifest_path(project_root: &Path) -> PathBuf {
    project_root.join(".yaca").join("sandbox.toml")
}

/// Expands `%VAR%` (Windows), `$VAR`, `${VAR}`, and leading `~` in config paths.
/// Unknown variables are left untouched so callers can detect missing dirs cleanly.
pub fn expand_env_path(raw: &str) -> PathBuf {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;

    // Leading `~` or `~/` / `~\`
    if chars.first() == Some(&'~')
        && (chars.len() == 1 || matches!(chars.get(1), Some('/' | '\\')))
    {
        if let Some(home) = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
        {
            out.push_str(&home.to_string_lossy());
            i = 1;
        }
    }

    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '%') {
                let end = i + 1 + end_rel;
                let name: String = chars[i + 1..end].iter().collect();
                if !name.is_empty() {
                    if let Some(val) = lookup_env_ci(&name) {
                        out.push_str(&val);
                        i = end + 1;
                        continue;
                    }
                }
                out.push('%');
                out.push_str(&name);
                out.push('%');
                i = end + 1;
                continue;
            }
        } else if chars[i] == '$' {
            if chars.get(i + 1) == Some(&'{') {
                if let Some(end_rel) = chars[i + 2..].iter().position(|&c| c == '}') {
                    let end = i + 2 + end_rel;
                    let name: String = chars[i + 2..end].iter().collect();
                    if let Some(val) = lookup_env_ci(&name) {
                        out.push_str(&val);
                        i = end + 1;
                        continue;
                    }
                }
            } else {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_')
                {
                    end += 1;
                }
                if end > start {
                    let name: String = chars[start..end].iter().collect();
                    if let Some(val) = lookup_env_ci(&name) {
                        out.push_str(&val);
                        i = end;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    PathBuf::from(out)
}

fn lookup_env_ci(name: &str) -> Option<String> {
    if let Ok(val) = std::env::var(name) {
        return Some(val);
    }
    #[cfg(windows)]
    {
        for (k, v) in std::env::vars() {
            if k.eq_ignore_ascii_case(name) {
                return Some(v);
            }
        }
    }
    None
}

/// Writes `content` atomically to `dest` via a sibling temp file + rename.
pub fn write_atomic(dest: &Path, content: &[u8]) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.tmp-{}",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file"),
        uuid::Uuid::new_v4().simple()
    );
    let tmp = dest.with_file_name(tmp_name);
    std::fs::write(&tmp, content)?;
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

/// Current UNIX epoch timestamp in milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Returns true if `session_id` is safe to embed in filenames and Named Pipe names.
pub fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_hash_is_stable_sha256_and_case_insensitive_on_windows() {
        let a = Path::new(r"C:\Projects\Demo");
        let b = Path::new(r"c:\projects\demo\");
        let ha = workspace_hash(a);
        assert_eq!(ha.len(), 64);
        assert!(ha.chars().all(|c| c.is_ascii_hexdigit()));
        if cfg!(windows) {
            assert_eq!(ha, workspace_hash(b));
        }
    }

    #[test]
    fn expand_env_path_expands_percent_and_dollar_vars() {
        let key = "YACA_SANDBOX_TEST_DIR";
        std::env::set_var(key, r"C:\TestBase");
        assert_eq!(
            expand_env_path(&format!(r"%{key}%\sub")),
            PathBuf::from(r"C:\TestBase\sub")
        );
        assert_eq!(
            expand_env_path(&format!("${key}/sub")),
            PathBuf::from(r"C:\TestBase/sub")
        );
        std::env::remove_var(key);
    }

    #[test]
    fn valid_session_id_blocks_path_traversal() {
        assert!(is_valid_session_id("abc-123_DEF"));
        assert!(!is_valid_session_id(""));
        assert!(!is_valid_session_id("../escape"));
        assert!(!is_valid_session_id(r"a\b"));
    }
}
