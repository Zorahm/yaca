//! Deterministic policy engine (100% OS/rule-based, zero LLM or Decision model).
//!
//! Maps every command, network request, and credential request to one of three zones:
//! - **Green (Auto-Allow):** silently permitted inside the OS sandbox boundary.
//! - **Yellow (Human Prompt):** escalated for "Once for task" or "Save to grants.toml".
//! - **Red (Hard Deny):** silently blocked (`ACCESS_DENIED` / `403`) and audited.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use globset::Glob;
use tokio_util::sync::CancellationToken;

use crate::config::{normalize_domain, WorkspaceGrants};
use crate::net::ssrf;
use crate::paths;

/// Three-zone deterministic decision outcome (§9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    Green,
    Yellow(EscalationKind),
    Red(DenyReason),
}

/// Human escalation reasons (Yellow zone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscalationKind {
    NewDomain {
        host: String,
        path: Option<String>,
    },
    ProtectedGitPush {
        host: Option<String>,
        path: Option<String>,
        branch: String,
    },
    WriteOutsideProject {
        path: PathBuf,
    },
    ModifySandboxManifest {
        path: PathBuf,
    },
}

/// Hard-deny reasons (Red zone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyReason {
    SecretAccess(String),
    ProtectedRepoPath(String),
    ProxyBypassAttempt(String),
    PrivateIpOrMetadata(String),
    DomainNotAllowed(String),
    PathNotAllowed { host: String, path: String },
}

/// Human decision returned by an [`EscalationHandler`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscalationAnswer {
    AllowOnce,
    AllowPersist,
    Deny,
}

/// Git credential broker operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitOp {
    Fetch,
    Push,
}

impl GitOp {
    pub fn as_str(self) -> &'static str {
        match self {
            GitOp::Fetch => "fetch",
            GitOp::Push => "push",
        }
    }
}

/// Async callback used by the Egress Proxy and Credential Broker to ask the
/// human on Yellow-zone boundary crossings.
#[async_trait]
pub trait EscalationHandler: Send + Sync {
    async fn ask(&self, kind: EscalationKind, cancel: &CancellationToken) -> EscalationAnswer;
}

/// Default fail-closed escalation handler used when no interactive UI is wired.
pub struct DenyAllEscalations;

#[async_trait]
impl EscalationHandler for DenyAllEscalations {
    async fn ask(&self, _kind: EscalationKind, _cancel: &CancellationToken) -> EscalationAnswer {
        EscalationAnswer::Deny
    }
}

#[derive(Default)]
struct SessionGrants {
    domains: BTreeSet<String>,
    branches: BTreeSet<String>,
    write_paths: BTreeSet<String>,
}

/// Deterministic policy evaluator shared by command gate, egress proxy, and cred broker.
pub struct PolicyEngine {
    home: PathBuf,
    project_root: PathBuf,
    extra_roots: Vec<PathBuf>,
    grants: Arc<RwLock<WorkspaceGrants>>,
    session: Arc<RwLock<SessionGrants>>,
}

impl PolicyEngine {
    pub fn new(
        home: PathBuf,
        project_root: PathBuf,
        extra_roots: Vec<PathBuf>,
        grants: WorkspaceGrants,
    ) -> Self {
        PolicyEngine {
            home,
            project_root: paths::normalize_path(&project_root),
            extra_roots: extra_roots.into_iter().map(|p| paths::normalize_path(&p)).collect(),
            grants: Arc::new(RwLock::new(grants)),
            session: Arc::new(RwLock::new(SessionGrants::default())),
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn grants_snapshot(&self) -> WorkspaceGrants {
        self.grants
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn replace_grants(&self, grants: WorkspaceGrants) {
        *self
            .grants
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = grants;
    }

    pub fn allow_session_domain(&self, host: &str) {
        self.session
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .domains
            .insert(normalize_domain(host));
    }

    pub fn allow_session_branch(&self, branch: &str) {
        self.session
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .branches
            .insert(branch.trim().to_string());
    }

    pub fn allow_session_write_path(&self, path: &Path) {
        self.session
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .write_paths
            .insert(paths::path_key(path));
    }

    /// Evaluates a shell command deterministically before spawning it in the sandbox.
    pub fn evaluate_command(&self, command: &str, cwd: &Path) -> Zone {
        let lower = command.to_ascii_lowercase();

        // Red zone: direct tampering with protected host secrets or repo control files.
        if let Some(secret) = detect_host_secret_access(&lower) {
            return Zone::Red(DenyReason::SecretAccess(secret));
        }
        if let Some(protected) = detect_protected_write_attempt(&lower) {
            return Zone::Red(DenyReason::ProtectedRepoPath(protected));
        }

        // Yellow zone: working directory outside approved project roots.
        if !self.is_path_allowed(cwd) {
            return Zone::Yellow(EscalationKind::WriteOutsideProject {
                path: paths::normalize_path(cwd),
            });
        }

        // Yellow zone: `git push` to a branch outside approved globs.
        if let Some(branch) = detect_git_push_branch(command) {
            if !self.is_push_branch_allowed(&branch) {
                return Zone::Yellow(EscalationKind::ProtectedGitPush {
                    host: None,
                    path: None,
                    branch,
                });
            }
        }

        // Green zone: routine commands run silently inside the OS sandbox.
        Zone::Green
    }

    /// Evaluates an egress network request (HTTP forward, reverse-proxy gateway, or CONNECT).
    pub fn evaluate_network(&self, host: &str, path: Option<&str>, is_connect: bool) -> Zone {
        let norm = normalize_domain(host);
        if norm.is_empty() {
            return Zone::Red(DenyReason::DomainNotAllowed("empty host".into()));
        }

        // Direct IP literals targeting private/loopback/metadata ranges are Red immediately.
        if let Ok(ip) = norm.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>() {
            if ssrf::is_forbidden_ip(ip) {
                return Zone::Red(DenyReason::PrivateIpOrMetadata(norm));
            }
        }

        let grants = self
            .grants
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let session = self
            .session
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let domain_allowed = grants
            .network
            .allow_domains
            .iter()
            .any(|pattern| domain_matches(pattern, &norm))
            || session
                .domains
                .iter()
                .any(|pattern| domain_matches(pattern, &norm));

        // If L7 path restrictions exist for this host, enforce them strictly.
        if let Some(patterns) = grants.network.paths.get(&norm) {
            if is_connect {
                // Opaque TLS CONNECT cannot verify L7 request path; deny unless the whole
                // domain is explicitly allowlisted without path restriction.
                if !domain_allowed {
                    return Zone::Red(DenyReason::PathNotAllowed {
                        host: norm,
                        path: "<opaque-connect>".into(),
                    });
                }
            } else {
                let candidate = path.unwrap_or("").trim_start_matches('/');
                let matched = patterns.iter().any(|p| glob_matches(p, candidate));
                if matched {
                    return Zone::Green;
                }
                if !domain_allowed {
                    return Zone::Red(DenyReason::PathNotAllowed {
                        host: norm,
                        path: candidate.to_string(),
                    });
                }
            }
        }

        if domain_allowed {
            return Zone::Green;
        }

        Zone::Yellow(EscalationKind::NewDomain {
            host: norm,
            path: path.map(str::to_string),
        })
    }

    /// Evaluates a Git credential broker request.
    pub fn evaluate_git_cred(
        &self,
        host: &str,
        repo_path: Option<&str>,
        operation: GitOp,
        branch: Option<&str>,
    ) -> Zone {
        let net_zone = self.evaluate_network(host, repo_path, false);
        if let Zone::Red(reason) = net_zone {
            return Zone::Red(reason);
        }

        match operation {
            GitOp::Fetch => net_zone,
            GitOp::Push => {
                let target_branch = branch.unwrap_or("HEAD").trim();
                if self.is_push_branch_allowed(target_branch) {
                    if matches!(net_zone, Zone::Yellow(_)) {
                        net_zone
                    } else {
                        Zone::Green
                    }
                } else {
                    Zone::Yellow(EscalationKind::ProtectedGitPush {
                        host: Some(normalize_domain(host)),
                        path: repo_path.map(str::to_string),
                        branch: target_branch.to_string(),
                    })
                }
            }
        }
    }

    pub fn is_push_branch_allowed(&self, branch: &str) -> bool {
        let clean = branch
            .trim()
            .trim_start_matches("refs/heads/");
        if clean.is_empty() || clean == "HEAD" {
            return false;
        }
        let grants = self
            .grants
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let session = self
            .session
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        grants
            .git
            .allow_push_branches
            .iter()
            .chain(session.branches.iter())
            .any(|pat| glob_matches(pat, clean))
    }

    pub fn is_path_allowed(&self, path: &Path) -> bool {
        let key = paths::path_key(path);
        let under = |base: &Path| {
            let base_key = paths::path_key(base);
            if key == base_key {
                return true;
            }
            let sep = if cfg!(windows) { '\\' } else { '/' };
            key.starts_with(&base_key)
                && key.as_bytes().get(base_key.len()) == Some(&(sep as u8))
        };
        if under(&self.project_root) || self.extra_roots.iter().any(|r| under(r)) {
            return true;
        }
        let grants = self
            .grants
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if grants
            .filesystem
            .extra_write_paths
            .iter()
            .any(|p| under(&paths::expand_env_path(p)))
        {
            return true;
        }
        let session = self
            .session
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        session.write_paths.iter().any(|base_key| {
            let sep = if cfg!(windows) { '\\' } else { '/' };
            key == *base_key
                || (key.starts_with(base_key)
                    && key.as_bytes().get(base_key.len()) == Some(&(sep as u8)))
        })
    }
}

fn domain_matches(pattern: &str, host: &str) -> bool {
    let pat = normalize_domain(pattern);
    if pat == host {
        return true;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    false
}

fn glob_matches(pattern: &str, value: &str) -> bool {
    let pat = pattern.trim();
    if pat.is_empty() {
        return false;
    }
    Glob::new(pat)
        .ok()
        .map(|g| g.compile_matcher().is_match(value))
        .unwrap_or_else(|| pat == value)
}

fn detect_host_secret_access(lower_cmd: &str) -> Option<String> {
    const MARKERS: &[(&str, &str)] = &[
        (r"\.ssh", "SSH directory"),
        ("/.ssh", "SSH directory"),
        (r"\.aws", "AWS credentials"),
        ("/.aws", "AWS credentials"),
        ("cmdkey", "Windows Credential Manager"),
        (r"yaca\sandbox\audit", "sandbox audit log"),
        ("yaca/sandbox/audit", "sandbox audit log"),
        (r"yaca\sandbox\policy.toml", "sandbox policy"),
        ("yaca/sandbox/policy.toml", "sandbox policy"),
        (r"yaca\sandbox\workspaces", "sandbox grants"),
        ("yaca/sandbox/workspaces", "sandbox grants"),
    ];
    for (needle, label) in MARKERS {
        if lower_cmd.contains(needle) {
            return Some((*label).to_string());
        }
    }
    None
}

fn detect_protected_write_attempt(lower_cmd: &str) -> Option<String> {
    let mutates = [
        ">",
        ">>",
        "set-content",
        "add-content",
        "out-file",
        "remove-item",
        "new-item",
        "move-item",
        "copy-item",
        "echo ",
        "tee ",
        "rm ",
        "del ",
        "erase ",
        "sed -i",
        "write",
    ]
    .iter()
    .any(|kw| lower_cmd.contains(kw));
    if !mutates {
        return None;
    }
    for (needle, label) in [
        (r".git\hooks", ".git/hooks"),
        (".git/hooks", ".git/hooks"),
        (r".git\config", ".git/config"),
        (".git/config", ".git/config"),
        (r".yaca\sandbox.toml", ".yaca/sandbox.toml"),
        (".yaca/sandbox.toml", ".yaca/sandbox.toml"),
    ] {
        if lower_cmd.contains(needle) {
            return Some((*label).to_string());
        }
    }
    None
}

/// Extracts the target branch from a simple `git push ...` command, or returns
/// `Some("HEAD")` when `git push` omits an explicit branch name.
pub fn detect_git_push_branch(command: &str) -> Option<String> {
    for segment in command.split([';', '|', '&', '\n', '\r']) {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        let Some(git_pos) = tokens.iter().position(|t| {
            let base = t.rsplit(['/', '\\']).next().unwrap_or(t);
            let clean = base.trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase();
            clean == "git" || clean == "git.exe"
        }) else {
            continue;
        };

        let mut i = git_pos + 1;
        while i < tokens.len() {
            let tok = tokens[i];
            if matches!(tok, "-C" | "-c" | "--git-dir" | "--work-tree") {
                i += 2;
                continue;
            }
            if tok.starts_with('-') {
                i += 1;
                continue;
            }
            if tok.eq_ignore_ascii_case("push") {
                let positional: Vec<&str> = tokens[i + 1..]
                    .iter()
                    .copied()
                    .filter(|t| !t.starts_with('-'))
                    .collect();
                let raw_ref = positional.get(1).copied().unwrap_or("HEAD");
                let branch = raw_ref
                    .split(':')
                    .next_back()
                    .unwrap_or(raw_ref)
                    .trim_matches(|c| c == '"' || c == '\'')
                    .trim_start_matches("refs/heads/");
                return Some(if branch.is_empty() {
                    "HEAD".to_string()
                } else {
                    branch.to_string()
                });
            }
            break;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(grants: WorkspaceGrants) -> PolicyEngine {
        PolicyEngine::new(
            PathBuf::from(r"C:\YacaHome\sandbox"),
            PathBuf::from(r"C:\Work\proj"),
            Vec::new(),
            grants,
        )
    }

    #[test]
    fn green_yellow_red_zones_are_100_percent_deterministic() {
        let mut grants = WorkspaceGrants::default();
        grants.network.allow_domains.push("crates.io".into());
        grants
            .network
            .paths
            .insert("github.com".into(), vec!["my-org/my-repo/*".into()]);
        grants.git.allow_push_branches.push("yaca/*".into());

        let eng = engine(grants);

        // Green commands inside project.
        assert_eq!(
            eng.evaluate_command("cargo test", Path::new(r"C:\Work\proj")),
            Zone::Green
        );
        assert_eq!(
            eng.evaluate_command("git push origin yaca/feat", Path::new(r"C:\Work\proj")),
            Zone::Green
        );

        // Yellow: protected branch push & outside cwd.
        assert!(matches!(
            eng.evaluate_command("git push origin main", Path::new(r"C:\Work\proj")),
            Zone::Yellow(EscalationKind::ProtectedGitPush { .. })
        ));
        assert!(matches!(
            eng.evaluate_command("ls", Path::new(r"C:\Other\dir")),
            Zone::Yellow(EscalationKind::WriteOutsideProject { .. })
        ));

        // Red: secret access & protected repo file writes.
        assert!(matches!(
            eng.evaluate_command(r"cat %USERPROFILE%\.ssh\id_rsa", Path::new(r"C:\Work\proj")),
            Zone::Red(DenyReason::SecretAccess(_))
        ));
        assert!(matches!(
            eng.evaluate_command("echo x > .git/hooks/pre-commit", Path::new(r"C:\Work\proj")),
            Zone::Red(DenyReason::ProtectedRepoPath(_))
        ));
        assert!(matches!(
            eng.evaluate_command("echo x > .yaca/sandbox.toml", Path::new(r"C:\Work\proj")),
            Zone::Red(DenyReason::ProtectedRepoPath(_))
        ));

        // Network allowlist + L7 path checks + SSRF.
        assert_eq!(eng.evaluate_network("crates.io", Some("/api/v1/crates"), false), Zone::Green);
        assert_eq!(
            eng.evaluate_network("github.com", Some("my-org/my-repo/info/refs"), false),
            Zone::Green
        );
        assert!(matches!(
            eng.evaluate_network("github.com", Some("evil-org/steal/git-receive-pack"), false),
            Zone::Red(DenyReason::PathNotAllowed { .. })
        ));
        assert!(matches!(
            eng.evaluate_network("github.com", None, true),
            Zone::Red(DenyReason::PathNotAllowed { .. })
        ));
        assert!(matches!(
            eng.evaluate_network("169.254.169.254", Some("/latest/meta-data"), false),
            Zone::Red(DenyReason::PrivateIpOrMetadata(_))
        ));
        assert!(matches!(
            eng.evaluate_network("unknown.example.com", None, true),
            Zone::Yellow(EscalationKind::NewDomain { .. })
        ));
    }
}
