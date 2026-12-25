//! Kernel-level `.env` auditing, secret scrubbing, env shadowing, and Tier B
//! ephemeral `git worktree` isolation for Yaca Verify.
//!
//! Never modifies any `.env*` file on disk. All extracted secrets of length 8
//! or more stay strictly in memory inside [`SecretScrubber`] and are masked as
//! `[REDACTED]` before any output reaches logs, the UI, or the LLM context.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use regex::Regex;

use crate::error::CoreError;

use super::types::RemoteDbFinding;

const SAFE_ENV_FILES: &[&str] = &[
    ".env.example",
    ".env.sample",
    ".env.template",
    ".env.dist",
    ".env.schema",
    ".env.defaults",
    ".env.verify",
];

const DB_SCHEMES: &[&str] = &[
    "postgresql://",
    "postgres://",
    "mysql://",
    "mongodb+srv://",
    "mongodb://",
    "rediss://",
    "redis://",
];

const SECRET_VALUE_PREFIXES: &[&str] = &[
    "sk_live_",
    "pk_live_",
    "rk_live_",
    "whsec_",
    "ghp_",
    "gho_",
    "AIza",
    "AKIA",
    "xoxb-",
    "SG.",
];

const SECRET_KEY_EXACT: &[&str] = &["SMTP_PASS", "AWS_SECRET_ACCESS_KEY"];

const SECRET_KEY_SUFFIXES: &[&str] = &["_SECRET_KEY", "_PRIVATE_KEY", "_API_KEY", "_TOKEN", "_PASSWORD"];

const DUMMY_VALUES: &[&str] = &[
    "test",
    "testing",
    "example",
    "changeme",
    "placeholder",
    "dummy",
    "localhost",
    "your-key-here",
    "your_api_key",
    "replace_me",
];

/// In-memory dictionary that replaces live secret values with `[REDACTED]`.
#[derive(Debug, Clone, Default)]
pub struct SecretScrubber {
    /// Deduplicated secret values sorted longest-first so substrings never
    /// leak partial suffixes of longer tokens.
    secrets: Vec<String>,
}

impl SecretScrubber {
    pub fn new(raw_secrets: impl IntoIterator<Item = String>) -> Self {
        let mut uniq = HashSet::new();
        for secret in raw_secrets {
            if secret.len() >= 8 {
                uniq.insert(secret);
            }
        }
        let mut secrets: Vec<String> = uniq.into_iter().collect();
        secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        SecretScrubber { secrets }
    }

    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    pub fn scrub(&self, text: &str) -> String {
        if self.secrets.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let mut out = text.to_string();
        for secret in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), "[REDACTED]");
            }
        }
        out
    }
}

/// Result of scanning `.env*` files before starting any verification process.
#[derive(Debug, Clone, Default)]
pub struct EnvAuditResult {
    /// Variables to inject into child process `env` to shadow live secrets
    /// (Tier A) or supply `.env.verify` overrides.
    pub shadowed_env: BTreeMap<String, String>,
    /// Keys flagged as remote database URIs; caller prompts user once before
    /// proceeding with `Allow`, `Shadow`, or `Abort`.
    pub remote_dbs: Vec<RemoteDbFinding>,
    /// Placeholder values for detected remote DB keys if user picks `Shadow`.
    pub remote_db_shadows: BTreeMap<String, String>,
    /// Real secret keys that were automatically shadowed with placeholders.
    pub shadowed_keys: Vec<String>,
    /// Scrubber populated with all real secret values (len >= 8).
    pub scrubber: SecretScrubber,
    /// Optional `.env.verify` overrides loaded from the project root.
    pub verify_overrides: BTreeMap<String, String>,
}

impl EnvAuditResult {
    /// Applies the user's decision for detected remote DB URIs and returns the
    /// final child environment override map.
    pub fn build_child_env(&self, shadow_remote_dbs: bool) -> BTreeMap<String, String> {
        let mut env = self.shadowed_env.clone();
        if shadow_remote_dbs {
            for (k, v) in &self.remote_db_shadows {
                env.insert(k.clone(), v.clone());
            }
        }
        // User-maintained `.env.verify` takes precedence over auto-shadowing
        // so projects can provide explicit safe test URLs.
        for (k, v) in &self.verify_overrides {
            env.insert(k.clone(), v.clone());
        }
        env
    }
}

/// Audits `.env` and `.env.*` files in `root` without modifying disk.
pub fn audit_env(root: &Path) -> EnvAuditResult {
    let mut result = EnvAuditResult::default();
    let mut secrets = Vec::new();
    let mut seen_db_keys = HashSet::new();

    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return result,
    };

    let mut env_files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            let lower = name.to_ascii_lowercase();
            (lower == ".env" || lower.starts_with(".env."))
                && !SAFE_ENV_FILES.contains(&lower.as_str())
        })
        .collect();
    env_files.sort();

    for path in env_files {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(".env")
            .to_string();
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (key, value) in parse_dotenv(&content) {
            if value.is_empty() {
                continue;
            }
            if let Some((scheme, host)) = detect_remote_db(&value) {
                if seen_db_keys.insert((file_name.clone(), key.clone())) {
                    result.remote_dbs.push(RemoteDbFinding {
                        key: key.clone(),
                        scheme: scheme.to_string(),
                        host,
                        file: file_name.clone(),
                    });
                }
                result
                    .remote_db_shadows
                    .insert(key.clone(), placeholder_for(&key));
                if value.len() >= 8 {
                    secrets.push(value);
                }
                continue;
            }
            if is_live_secret(&key, &value) {
                let placeholder = placeholder_for(&key);
                if !result.shadowed_env.contains_key(&key) {
                    result.shadowed_keys.push(key.clone());
                }
                result.shadowed_env.insert(key, placeholder);
                if value.len() >= 8 {
                    secrets.push(value);
                }
            }
        }
    }

    // Load optional `.env.verify` overrides.
    let verify_env = root.join(".env.verify");
    if let Ok(content) = std::fs::read_to_string(&verify_env) {
        for (key, value) in parse_dotenv(&content) {
            result.verify_overrides.insert(key, value);
        }
    }

    result.shadowed_keys.sort();
    result.shadowed_keys.dedup();
    result.scrubber = SecretScrubber::new(secrets);
    result
}

/// Deterministic placeholder `YACA_BLOCKED_SECRET_<8-hex>` for a shadowed key.
pub fn placeholder_for(key: &str) -> String {
    let hash = blake3::hash(key.as_bytes());
    let hex = hash.to_hex();
    format!("YACA_BLOCKED_SECRET_{}", &hex[..8].to_ascii_uppercase())
}

/// Parses standard `.env` syntax (`KEY=VALUE`, `export KEY=VALUE`, quotes, comments).
pub fn parse_dotenv(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            continue;
        }
        let val = unquote_env_value(raw_val.trim());
        out.push((key.to_string(), val));
    }
    out
}

fn unquote_env_value(raw: &str) -> String {
    if raw.len() >= 2 {
        if let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            return inner.to_string();
        }
        if let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            return inner.to_string();
        }
    }
    // Strip trailing inline comments for unquoted values (`FOO=bar # note`).
    match raw.find(" #") {
        Some(idx) => raw[..idx].trim_end().to_string(),
        None => raw.to_string(),
    }
}

/// Detects non-loopback database URIs, returning `(scheme, host)` without any
/// userinfo/password.
pub fn detect_remote_db(value: &str) -> Option<(&'static str, String)> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    let scheme = DB_SCHEMES.iter().copied().find(|s| lower.starts_with(s))?;
    let rest = &trimmed[scheme.len()..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = extract_host(host_port);
    if host.is_empty() || is_loopback_host(&host) {
        return None;
    }
    Some((scheme.trim_end_matches("://"), host))
}

/// Extracts the bare hostname from `host`, `host:port`, `[::1]`, or `[::1]:5432`.
pub fn extract_host(host_port: &str) -> String {
    let s = host_port.trim();
    if let Some(after_bracket) = s.strip_prefix('[') {
        return after_bracket
            .split(']')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
    }
    // Multiple hosts in a connection string (`host1:27017,host2:27017`): inspect the first.
    let first = s.split(',').next().unwrap_or(s);
    match first.split_once(':') {
        Some((h, _)) => h.trim().to_ascii_lowercase(),
        None => first.trim().to_ascii_lowercase(),
    }
}

/// Returns `true` for loopback hosts (`localhost`, `127.0.0.1`, `::1`, `127.*`, `0.0.0.0`).
pub fn is_loopback_host(host: &str) -> bool {
    let clean = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    clean == "localhost"
        || clean == "127.0.0.1"
        || clean == "::1"
        || clean == "0.0.0.0"
        || clean.ends_with(".localhost")
        || clean
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
        || clean
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn telegram_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b\d{8,10}:[A-Za-z0-9_-]{35}\b").expect("valid telegram token regex")
    })
}

fn is_live_secret(key: &str, value: &str) -> bool {
    if value.len() < 8 {
        return false;
    }
    let val_lower = value.to_ascii_lowercase();
    if DUMMY_VALUES.contains(&val_lower.as_str()) {
        return false;
    }
    if SECRET_VALUE_PREFIXES.iter().any(|p| value.starts_with(p)) {
        return true;
    }
    if value.contains("-----BEGIN ") && value.contains("PRIVATE KEY-----") {
        return true;
    }
    if telegram_regex().is_match(value) {
        return true;
    }
    let key_upper = key.to_ascii_uppercase();
    if SECRET_KEY_EXACT.contains(&key_upper.as_str()) || key_upper.starts_with("STRIPE_") {
        return true;
    }
    SECRET_KEY_SUFFIXES
        .iter()
        .any(|suffix| key_upper.ends_with(suffix))
}

/// Tier B ephemeral `git worktree` excluding gitignored `.env*` files.
///
/// Always cleans up the worktree and its directory on [`Drop`].
pub struct VerifyWorktree {
    repo_root: PathBuf,
    path: PathBuf,
    rel_target: String,
}

impl VerifyWorktree {
    pub fn create(repo_root: &Path, session_id: &str) -> Result<Self, CoreError> {
        let base = crate::project::dir(repo_root).join("verify-worktrees");
        std::fs::create_dir_all(&base)
            .map_err(|e| CoreError::Config(format!("failed to create verify worktree dir: {e}")))?;
        let target = base.join(session_id);
        let rel_target = format!("{}/verify-worktrees/{session_id}", crate::project::DIR);
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
            let _ = git_cmd(repo_root, &["worktree", "prune"]);
        }

        let out = git_cmd(
            repo_root,
            &["worktree", "add", "--detach", "--quiet", &rel_target, "HEAD"],
        )?;
        if !out.status.success() {
            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(CoreError::Config(format!(
                "cannot create strict verify worktree: {msg}"
            )));
        }

        let wt = VerifyWorktree {
            repo_root: repo_root.to_path_buf(),
            path: target,
            rel_target,
        };
        wt.overlay_dirty_files()?;
        Ok(wt)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Mirrors modified and untracked non-ignored files from `repo_root` into
    /// the detached worktree, strictly skipping `.env` / `.env.*` (except
    /// `.env.verify`), `.git`, and `.yaca/verify-worktrees`.
    fn overlay_dirty_files(&self) -> Result<(), CoreError> {
        let out = git_cmd(self.repo_root.as_path(), &["status", "--porcelain", "-z"])?;
        if !out.status.success() {
            return Ok(());
        }
        let entries: Vec<&[u8]> = out.stdout.split(|&b| b == 0).collect();
        let mut i = 0;
        while i < entries.len() {
            let entry = entries[i];
            i += 1;
            if entry.len() < 4 {
                continue;
            }
            let status_x = entry[0] as char;
            let status_y = entry[1] as char;
            let rel_raw = String::from_utf8_lossy(&entry[3..]).into_owned();
            // Rename entries carry the old path in the next NUL-separated record.
            if status_x == 'R' || status_x == 'C' {
                i += 1;
            }
            if is_excluded_from_worktree(&rel_raw) {
                continue;
            }
            let src = self.repo_root.join(&rel_raw);
            let dst = self.path.join(&rel_raw);
            if status_x == 'D' || status_y == 'D' || !src.exists() {
                if dst.is_file() {
                    let _ = std::fs::remove_file(&dst);
                }
                continue;
            }
            if src.is_file() {
                if let Some(parent) = dst.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::copy(&src, &dst);
            }
        }
        Ok(())
    }
}

fn is_excluded_from_worktree(rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    if norm == ".git"
        || norm.starts_with(".git/")
        || norm.starts_with(".yaca/verify-worktrees")
        || norm.starts_with(".yaca/verify-artifacts")
    {
        return true;
    }
    let file_name = Path::new(&norm)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if (file_name == ".env" || file_name.starts_with(".env."))
        && !SAFE_ENV_FILES.contains(&file_name.as_str())
    {
        return true;
    }
    false
}

impl Drop for VerifyWorktree {
    fn drop(&mut self) {
        let _ = git_cmd(&self.repo_root, &["worktree", "remove", "--force", &self.rel_target]);
        if self.path.exists() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
        let _ = git_cmd(&self.repo_root, &["worktree", "prune"]);
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
}

fn git_cmd(dir: &Path, args: &[&str]) -> Result<std::process::Output, CoreError> {
    let mut cmd = Command::new("git");
    cmd.args(["-c", "core.quotepath=false"])
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::process::shell::CREATE_NO_WINDOW);
    }
    cmd.output()
        .map_err(|e| CoreError::Config(format!("git {:?} failed: {e}", args)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn audits_env_files_shadows_secrets_flags_remote_db_and_skips_templates() {
        let dir = TempDir::new();
        dir.write(
            ".env",
            r#"
# Comment
DATABASE_URL=postgres://admin:supersecretpass@prod.db.example.com:5432/app
LOCAL_REDIS=redis://127.0.0.1:6379/0
STRIPE_SECRET_KEY=sk_live_1234567890abcdef
OPENAI_API_KEY=sk-proj-9876543210abcdef
SMTP_PASS=smtp_live_password_99
TELEGRAM_TOKEN=123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghi
SAFE_NAME=my-local-app
DUMMY_TOKEN=placeholder
"#,
        );
        dir.write(".env.example", "STRIPE_SECRET_KEY=sk_live_should_be_ignored\n");
        dir.write(".env.verify", "DATABASE_URL=postgres://localhost:5432/testdb\n");

        let audit = audit_env(dir.path());
        assert_eq!(audit.remote_dbs.len(), 1);
        assert_eq!(audit.remote_dbs[0].key, "DATABASE_URL");
        assert_eq!(audit.remote_dbs[0].host, "prod.db.example.com");
        assert_eq!(audit.remote_dbs[0].scheme, "postgres");

        assert!(audit.shadowed_env["STRIPE_SECRET_KEY"].starts_with("YACA_BLOCKED_SECRET_"));
        assert!(audit.shadowed_env.contains_key("OPENAI_API_KEY"));
        assert!(audit.shadowed_env.contains_key("SMTP_PASS"));
        assert!(audit.shadowed_env.contains_key("TELEGRAM_TOKEN"));
        assert!(!audit.shadowed_env.contains_key("SAFE_NAME"));
        assert!(!audit.shadowed_env.contains_key("DUMMY_TOKEN"));
        assert!(!audit.shadowed_env.contains_key("LOCAL_REDIS"));

        // Scrubber masks all real secrets including DB password URI.
        let scrubbed = audit.scrubber.scrub(
            "failed with sk_live_1234567890abcdef and smtp_live_password_99 and postgres://admin:supersecretpass@prod.db.example.com:5432/app",
        );
        assert!(!scrubbed.contains("sk_live_1234567890abcdef"));
        assert!(!scrubbed.contains("smtp_live_password_99"));
        assert!(!scrubbed.contains("supersecretpass"));
        assert!(scrubbed.contains("[REDACTED]"));

        // Real `.env` on disk must never be altered.
        let disk_env = std::fs::read_to_string(dir.path().join(".env")).unwrap();
        assert!(disk_env.contains("sk_live_1234567890abcdef"));

        // `.env.verify` overrides win when building child env.
        let child_env = audit.build_child_env(true);
        assert_eq!(
            child_env.get("DATABASE_URL").map(String::as_str),
            Some("postgres://localhost:5432/testdb")
        );
    }

    #[test]
    fn secret_scrubber_masks_longest_tokens_first() {
        let scrubber = SecretScrubber::new(["secret12345".into(), "secret1234567890".into()]);
        assert_eq!(scrubber.scrub("key=secret1234567890"), "key=[REDACTED]");
    }

    #[test]
    fn loopback_host_check_handles_ipv4_ipv6_and_names() {
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.0.42"));
        assert!(is_loopback_host("::1"));
        assert!(is_loopback_host("[::1]"));
        assert!(!is_loopback_host("api.stripe.com"));
        assert!(!is_loopback_host("10.0.0.1"));
    }

    #[test]
    fn strict_worktree_excludes_env_and_cleans_up_on_drop() {
        let dir = TempDir::new();
        dir.write("app.txt", "v1\n");
        dir.write(".gitignore", ".env\n.yaca/\n");
        for args in [
            vec!["init", "-q"],
            vec!["add", "-A"],
            vec![
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        ] {
            let ok = git_cmd(dir.path(), &args).unwrap().status.success();
            assert!(ok, "git {args:?}");
        }
        dir.write(".env", "STRIPE_KEY=sk_live_secret\n");
        dir.write("app.txt", "v2\n");
        dir.write("new.txt", "hello\n");

        let wt_path = {
            let wt = VerifyWorktree::create(dir.path(), "test-session-1").unwrap();
            assert!(!wt.path().join(".env").exists());
            assert_eq!(
                std::fs::read_to_string(wt.path().join("app.txt")).unwrap(),
                "v2\n"
            );
            assert_eq!(
                std::fs::read_to_string(wt.path().join("new.txt")).unwrap(),
                "hello\n"
            );
            wt.path().to_path_buf()
        };
        assert!(!wt_path.exists());
    }
}
