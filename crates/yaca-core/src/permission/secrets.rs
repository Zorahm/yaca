//! Secret and credential file protection.
//!
//! Sensitive files (`.env`, private keys, cloud credentials, SSH/GPG/Kubernetes
//! configs) must never be silently read, searched, modified, or leaked through
//! read-only shell shortcuts. File walks (`Grep`, `Glob`) skip them by default,
//! and direct access through file tools or `Bash` triggers
//! [`Invariant::SecretFile`](super::Invariant::SecretFile), requiring explicit
//! human confirmation in every mode.

use std::path::Path;

use super::cmdline::{parse, DIALECTS};

/// Template `.env` files that hold placeholders rather than live secrets.
const SAFE_ENV_TEMPLATES: [&str; 6] = [
    ".env.example",
    ".env.sample",
    ".env.template",
    ".env.dist",
    ".env.schema",
    ".env.defaults",
];

/// Exact file names that commonly hold credentials or private keys.
const SECRET_FILE_NAMES: [&str; 12] = [
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "id_xmss",
    ".npmrc",
    ".netrc",
    "_netrc",
    ".pypirc",
    ".htpasswd",
    "credentials.json",
    "service-account.json",
];

/// File extensions for cryptographic keys and keystores.
const SECRET_EXTENSIONS: [&str; 6] = ["pem", "key", "p12", "pfx", "jks", "keystore"];

/// Sensitive directories typically under a user's home directory (or copied
/// into a workspace).
const SECRET_DIRS: [&str; 4] = [".ssh", ".aws", ".gnupg", ".kube"];

/// Returns `true` when `path` points to a secret or credential file (or
/// resides inside a sensitive directory such as `.ssh`, `.aws`, `.gnupg`, or
/// `.kube`). Checks both the lexical path and the symlink-resolved target.
pub fn is_secret_path(path: &Path) -> bool {
    if check_path_components(path) {
        return true;
    }
    if let Ok(real) = std::fs::canonicalize(path) {
        if real != path && check_path_components(&real) {
            return true;
        }
    }
    false
}

/// Checks a single path's components without touching the filesystem.
pub(crate) fn check_path_components(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(fold_name)
        .collect();

    if parts.is_empty() {
        return false;
    }

    // Any ancestor or leaf inside `.ssh`, `.aws`, `.gnupg`, `.kube`.
    if parts.iter().any(|p| SECRET_DIRS.contains(&p.as_str())) {
        return true;
    }

    // `.docker/config.json` and `.config/gh/hosts.yml`.
    if has_consecutive(&parts, ".docker", "config.json")
        || has_consecutive(&parts, "gh", "hosts.yml")
    {
        return true;
    }

    let Some(file_name) = parts.last() else {
        return false;
    };

    is_secret_filename(file_name)
}

fn has_consecutive(parts: &[String], first: &str, second: &str) -> bool {
    parts
        .windows(2)
        .any(|w| w[0] == first && w[1] == second)
}

fn fold_name(name: &str) -> String {
    name.trim_end_matches(['.', ' ']).to_ascii_lowercase()
}

fn is_secret_filename(name: &str) -> bool {
    if SAFE_ENV_TEMPLATES.contains(&name) {
        return false;
    }
    if name == ".env" || name.starts_with(".env.") {
        return true;
    }
    if SECRET_FILE_NAMES.contains(&name) {
        return true;
    }
    if let Some((_, ext)) = name.rsplit_once('.') {
        if SECRET_EXTENSIONS.contains(&ext) {
            return true;
        }
    }
    false
}

/// Returns `true` when `command` (or its `cwd`) appears to reference a secret
/// file or sensitive credential directory.
///
/// Conservative across both POSIX and PowerShell command-line dialects: a false
/// positive only asks the human for confirmation instead of running silently.
pub fn command_touches_secret(command: &str, cwd: &Path) -> bool {
    if is_secret_path(cwd) {
        return true;
    }
    for dialect in DIALECTS {
        let line = parse(command, dialect);
        for simple in &line.commands {
            for word in &simple.words {
                if token_mentions_secret(&word.text) {
                    return true;
                }
            }
        }
    }
    false
}

/// Inspects one shell word (including `key=value` flags like `--env-file=.env`,
/// glued redirections like `cat<.env` / `echo>.env`, PowerShell `-Path:.env`,
/// or paths like `~/.ssh/id_rsa`, `$HOME/.aws/credentials`).
fn token_mentions_secret(raw: &str) -> bool {
    let mut candidates: Vec<&str> = Vec::new();
    candidates.push(raw);
    for seg in raw.split(['<', '>', '=']) {
        candidates.push(seg);
        if seg.starts_with('-') {
            if let Some((_, rhs)) = seg.split_once(':') {
                candidates.push(rhs);
            }
        }
    }
    for candidate in candidates {
        let trimmed =
            candidate.trim_matches(['"', '\'', '`', ',', ';', '(', ')', '{', '}', '[', ']']);
        if trimmed.is_empty() {
            continue;
        }
        // Normalize both `/` and `\` into path segments for cross-platform checks.
        let parts: Vec<String> = trimmed
            .split(['/', '\\'])
            .filter(|seg| !seg.is_empty())
            .map(fold_name)
            .collect();
        if parts.is_empty() {
            continue;
        }
        if parts.iter().any(|p| SECRET_DIRS.contains(&p.as_str())) {
            return true;
        }
        if has_consecutive(&parts, ".docker", "config.json")
            || has_consecutive(&parts, "gh", "hosts.yml")
        {
            return true;
        }
        if let Some(last) = parts.last() {
            if is_secret_filename(last) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn env_and_key_files_are_detected_while_templates_are_allowed() {
        for secret in [
            ".env",
            ".env.local",
            ".env.production",
            "config/.env.staging",
            "certs/server.pem",
            "certs/private.key",
            "keys/id_rsa",
            "keys/id_ed25519",
            ".npmrc",
            ".netrc",
            "secrets/service-account.json",
            "/home/user/.ssh/config",
            "/home/user/.aws/credentials",
            "/home/user/.kube/config",
            "/home/user/.gnupg/secring.gpg",
            "/home/user/.docker/config.json",
            "/home/user/.config/gh/hosts.yml",
        ] {
            assert!(is_secret_path(Path::new(secret)), "expected secret: {secret}");
        }

        for safe in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            "src/main.rs",
            "README.md",
            "docs/env.md",
            "src/keyboard.ts",
            "package.json",
        ] {
            assert!(!is_secret_path(Path::new(safe)), "expected safe: {safe}");
        }
    }

    #[test]
    fn bash_commands_touching_secrets_are_detected() {
        let cwd = PathBuf::from("/project");
        for cmd in [
            "cat .env",
            "cat .env.local",
            "rg SECRET .env",
            "cat ~/.ssh/id_rsa",
            "type C:\\Users\\me\\.aws\\credentials",
            "docker run --env-file=.env.production app",
            "head -n 20 certs/tls.key",
        ] {
            assert!(command_touches_secret(cmd, &cwd), "expected secret: {cmd}");
        }

        for safe in [
            "cargo test",
            "git status",
            "cat .env.example",
            "rg TODO src/",
        ] {
            assert!(!command_touches_secret(safe, &cwd), "expected safe: {safe}");
        }

        // Running inside ~/.ssh is itself sensitive.
        assert!(command_touches_secret("ls", Path::new("/home/u/.ssh")));
    }
}
