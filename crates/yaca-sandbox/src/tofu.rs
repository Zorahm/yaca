//! Trust On First Use (TOFU) verification for untrusted `.yaca/sandbox.toml`.
//!
//! Computes SHA-256 of the raw project manifest bytes and compares against the
//! host-trusted digest in `workspaces/<sha256>/manifest.sha256`. A new or edited
//! manifest is NEVER applied silently: it yields a `ManifestDiff` for explicit
//! human confirmation, after which rules are written to `grants.toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::config::{normalize_domain, ProjectManifest, WorkspaceGrants};
use crate::error::Result;
use crate::paths;

/// Summary of permissions requested by a new or modified `.yaca/sandbox.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ManifestDiff {
    pub manifest_hash: String,
    pub is_new: bool,
    pub added_domains: Vec<String>,
    pub removed_domains: Vec<String>,
    pub added_paths: BTreeMap<String, Vec<String>>,
    pub added_push_branches: Vec<String>,
    pub added_write_paths: Vec<String>,
}

/// Outcome of checking `<project_root>/.yaca/sandbox.toml` against host trust.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ManifestStatus {
    /// No `.yaca/sandbox.toml` exists in the project; load existing `grants.toml`.
    NoManifest(WorkspaceGrants),
    /// Manifest SHA-256 matches `workspaces/<hash>/manifest.sha256`.
    Trusted(WorkspaceGrants),
    /// Manifest is new or modified since last approval; untrusted rules NOT applied.
    NeedsApproval {
        manifest: ProjectManifest,
        diff: ManifestDiff,
        current_grants: WorkspaceGrants,
    },
}

/// Computes the diff between currently approved `grants` and a candidate `manifest`.
pub fn compute_diff(
    manifest_hash: String,
    is_new: bool,
    current: &WorkspaceGrants,
    candidate: &ProjectManifest,
) -> ManifestDiff {
    let cur_domains: BTreeSet<String> = current
        .network
        .allow_domains
        .iter()
        .map(|d| normalize_domain(d))
        .collect();
    let cand_domains: BTreeSet<String> = candidate
        .network
        .allow_domains
        .iter()
        .map(|d| normalize_domain(d))
        .collect();

    let added_domains: Vec<String> = cand_domains.difference(&cur_domains).cloned().collect();
    let removed_domains: Vec<String> = cur_domains.difference(&cand_domains).cloned().collect();

    let mut added_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (host, patterns) in &candidate.network.paths {
        let norm_host = normalize_domain(host);
        let existing: BTreeSet<&str> = current
            .network
            .paths
            .get(&norm_host)
            .map(|list| list.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let added: Vec<String> = patterns
            .iter()
            .map(|p| p.trim().trim_start_matches('/').to_string())
            .filter(|p| !p.is_empty() && !existing.contains(p.as_str()))
            .collect();
        if !added.is_empty() {
            added_paths.insert(norm_host, added);
        }
    }

    let cur_branches: BTreeSet<&str> = current
        .git
        .allow_push_branches
        .iter()
        .map(String::as_str)
        .collect();
    let added_push_branches: Vec<String> = candidate
        .git
        .allow_push_branches
        .iter()
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty() && !cur_branches.contains(b.as_str()))
        .collect();

    let cur_write: BTreeSet<&str> = current
        .filesystem
        .extra_write_paths
        .iter()
        .map(String::as_str)
        .collect();
    let added_write_paths: Vec<String> = candidate
        .filesystem
        .extra_write_paths
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && !cur_write.contains(p.as_str()))
        .collect();

    ManifestDiff {
        manifest_hash,
        is_new,
        added_domains,
        removed_domains,
        added_paths,
        added_push_branches,
        added_write_paths,
    }
}

/// Inspects `<project_root>/.yaca/sandbox.toml` without mutating host trust state.
pub fn check_manifest(home: &Path, project_root: &Path) -> Result<ManifestStatus> {
    let manifest_path = paths::project_manifest_path(project_root);
    let current_grants = WorkspaceGrants::load(home, project_root)?;
    let bytes = match std::fs::read(&manifest_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ManifestStatus::NoManifest(current_grants));
        }
        Err(e) => return Err(e.into()),
    };

    let current_hash = paths::sha256_hex(&bytes);
    let hash_path = paths::manifest_hash_path(home, project_root);
    let saved_hash = std::fs::read_to_string(&hash_path)
        .ok()
        .map(|s| s.trim().to_ascii_lowercase());

    if saved_hash.as_deref() == Some(current_hash.as_str()) {
        return Ok(ManifestStatus::Trusted(current_grants));
    }

    let text = String::from_utf8_lossy(&bytes);
    let manifest = ProjectManifest::parse(&text, &manifest_path)?;
    let diff = compute_diff(current_hash, saved_hash.is_none(), &current_grants, &manifest);
    Ok(ManifestStatus::NeedsApproval {
        manifest,
        diff,
        current_grants,
    })
}

/// Approves the current `<project_root>/.yaca/sandbox.toml`, persists its rules
/// into `grants.toml`, and records its SHA-256 in `manifest.sha256`.
pub fn approve_manifest(home: &Path, project_root: &Path) -> Result<WorkspaceGrants> {
    let manifest_path = paths::project_manifest_path(project_root);
    let bytes = std::fs::read(&manifest_path)?;
    let hash = paths::sha256_hex(&bytes);
    let text = String::from_utf8_lossy(&bytes);
    let manifest = ProjectManifest::parse(&text, &manifest_path)?;

    let mut grants = WorkspaceGrants::load(home, project_root)?;
    grants.merge_manifest(&manifest);
    grants.save_atomic(home, project_root)?;
    paths::write_atomic(&paths::manifest_hash_path(home, project_root), hash.as_bytes())?;
    Ok(grants)
}

/// Persists a single approved domain into `workspaces/<sha256>/grants.toml`.
pub fn persist_domain_grant(
    home: &Path,
    project_root: &Path,
    host: &str,
) -> Result<WorkspaceGrants> {
    let mut grants = WorkspaceGrants::load(home, project_root)?;
    let norm = normalize_domain(host);
    if !norm.is_empty() && !grants.network.allow_domains.contains(&norm) {
        grants.network.allow_domains.push(norm);
    }
    grants.save_atomic(home, project_root)?;
    Ok(grants)
}

/// Persists a single approved git push branch glob into `grants.toml`.
pub fn persist_git_branch_grant(
    home: &Path,
    project_root: &Path,
    branch: &str,
) -> Result<WorkspaceGrants> {
    let mut grants = WorkspaceGrants::load(home, project_root)?;
    let clean = branch.trim().to_string();
    if !clean.is_empty() && !grants.git.allow_push_branches.contains(&clean) {
        grants.git.allow_push_branches.push(clean);
    }
    grants.save_atomic(home, project_root)?;
    Ok(grants)
}

/// Persists a single approved external write path into `grants.toml`.
pub fn persist_write_path_grant(
    home: &Path,
    project_root: &Path,
    path: &Path,
) -> Result<WorkspaceGrants> {
    let mut grants = WorkspaceGrants::load(home, project_root)?;
    let clean = paths::normalize_path(path).to_string_lossy().into_owned();
    if !clean.is_empty() && !grants.filesystem.extra_write_paths.contains(&clean) {
        grants.filesystem.extra_write_paths.push(clean);
    }
    grants.save_atomic(home, project_root)?;
    Ok(grants)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yaca-sandbox-tofu-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn tofu_requires_approval_on_new_and_tampered_manifests() {
        let home = temp_dir("home");
        let proj = temp_dir("proj");

        assert!(matches!(
            check_manifest(&home, &proj).unwrap(),
            ManifestStatus::NoManifest(_)
        ));

        let manifest_dir = proj.join(".yaca");
        std::fs::create_dir_all(&manifest_dir).unwrap();
        std::fs::write(
            manifest_dir.join("sandbox.toml"),
            "[network]\nallow_domains = [\"crates.io\"]\n[git]\nallow_push_branches = [\"yaca/*\"]\n",
        )
        .unwrap();

        match check_manifest(&home, &proj).unwrap() {
            ManifestStatus::NeedsApproval { diff, .. } => {
                assert!(diff.is_new);
                assert_eq!(diff.added_domains, vec!["crates.io"]);
                assert_eq!(diff.added_push_branches, vec!["yaca/*"]);
            }
            other => panic!("expected NeedsApproval, got {other:?}"),
        }

        // Untrusted manifest must NOT have populated grants.toml.
        assert!(WorkspaceGrants::load(&home, &proj)
            .unwrap()
            .network
            .allow_domains
            .is_empty());

        let approved = approve_manifest(&home, &proj).unwrap();
        assert_eq!(approved.network.allow_domains, vec!["crates.io"]);
        assert!(matches!(
            check_manifest(&home, &proj).unwrap(),
            ManifestStatus::Trusted(_)
        ));

        // Modifying the manifest invalidates the SHA-256 and prompts again.
        std::fs::write(
            manifest_dir.join("sandbox.toml"),
            "[network]\nallow_domains = [\"crates.io\", \"evil.example\"]\n",
        )
        .unwrap();
        match check_manifest(&home, &proj).unwrap() {
            ManifestStatus::NeedsApproval { diff, .. } => {
                assert!(!diff.is_new);
                assert_eq!(diff.added_domains, vec!["evil.example"]);
            }
            other => panic!("expected NeedsApproval after tamper, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&proj);
    }
}
