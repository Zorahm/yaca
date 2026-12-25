//! Task contract: explicit goal, write scope, forbidden paths (`never`), and
//! mechanical `done_when` verification checks for a session.
//!
//! Unlike project-wide rules in `.yaca/settings.json`, a contract scopes a
//! single task. It is set or approved only by the human (`Command::SetContract`
//! or CLI flags), survives context compaction and session reopen, blocks
//! out-of-scope file mutations before tool execution, and runs `done_when`
//! shell checks as a completion gate before a turn in Agent mode may finish.

use std::path::Path;

use globset::{GlobBuilder, GlobMatcher};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::settings::VerifySettings;
use crate::verify;
use crate::workspace::Workspace;

/// A shell command that must exit 0 before the session may finish a turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct ContractCheck {
    /// Command line run through the session's shell (same runner as `verify`).
    pub command: String,
    /// Optional project-relative working directory. Defaults to `.`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Optional timeout in seconds (`1..=600`). Defaults to 120 s.
    #[ts(type = "number | null")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl ContractCheck {
    pub fn to_verify_settings(&self) -> VerifySettings {
        VerifySettings {
            command: self.command.clone(),
            timeout_secs: self.timeout_secs,
            cwd: self.cwd.clone(),
        }
    }
}

/// The human-approved contract governing the current task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskContract {
    /// Concise statement of what the task must accomplish.
    pub goal: String,
    /// Project-relative path/glob patterns where file writes are permitted.
    /// Empty means no write-scope allowlist is enforced.
    pub scope: Vec<String>,
    /// Project-relative path/glob patterns that must never be modified.
    /// Takes precedence over `scope` and over permission bypass.
    pub never: Vec<String>,
    /// Non-path rules the agent must respect (e.g. "keep public response shapes").
    pub constraints: Vec<String>,
    /// Mechanical `done_when` commands verified by the core before ending a turn.
    pub checks: Vec<ContractCheck>,
    /// Additional human-readable `done_when` criteria shown to model and human.
    pub criteria: Vec<String>,
}

/// Outcome status of one `done_when` check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum ContractCheckStatus {
    Pending,
    Running,
    Passed,
    Failed,
    TimedOut,
    Broken,
}

/// Live result of one `done_when` check, emitted inside [`ContractState`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ContractCheckResult {
    pub command: String,
    pub status: ContractCheckStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

/// Whole snapshot of the active contract and its latest check outcomes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ContractState {
    pub contract: TaskContract,
    pub results: Vec<ContractCheckResult>,
}

impl ContractState {
    pub fn pending(contract: TaskContract) -> Self {
        let results = contract
            .checks
            .iter()
            .map(|c| ContractCheckResult {
                command: c.command.clone(),
                status: ContractCheckStatus::Pending,
                exit_code: None,
                output: None,
            })
            .collect();
        ContractState { contract, results }
    }
}

#[derive(Debug, Clone)]
struct CompiledRule {
    raw: String,
    normalized: String,
    matcher: GlobMatcher,
    /// Exact directory/file prefix when the pattern has no glob wildcards.
    plain_prefix: Option<String>,
}

impl CompiledRule {
    fn compile(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let norm = normalize_pattern(trimmed)?;
        let fold_glob = if norm.is_empty() {
            "**".to_string()
        } else if norm.ends_with('/') {
            format!("{norm}**")
        } else {
            norm.clone()
        };
        let has_meta = norm.chars().any(|c| matches!(c, '*' | '?' | '[' | '{'));
        let glob_pat = fold_pattern_for_platform(&fold_glob);
        let mut builder = GlobBuilder::new(&glob_pat);
        builder.literal_separator(true);
        #[cfg(any(windows, target_os = "macos"))]
        builder.case_insensitive(true);
        let matcher = builder
            .build()
            .map_err(|e| format!("invalid glob pattern \"{trimmed}\": {e}"))?
            .compile_matcher();
        let plain_prefix = if !has_meta {
            Some(fold_path_for_platform(norm.trim_end_matches('/')))
        } else {
            None
        };
        Ok(CompiledRule {
            raw: trimmed.to_string(),
            normalized: norm,
            matcher,
            plain_prefix,
        })
    }

    fn matches(&self, rel: &str) -> bool {
        let folded = fold_path_for_platform(rel);
        if self.matcher.is_match(&folded) {
            return true;
        }
        if let Some(prefix) = &self.plain_prefix {
            if prefix.is_empty() {
                return true;
            }
            if folded == *prefix
                || folded
                    .strip_prefix(prefix.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return true;
            }
        }
        false
    }

    /// Whether a directory deletion at `dir_rel` would delete paths covered by
    /// this `never` rule (e.g. `DeleteDir("db")` when `never` is `db/**`,
    /// `DeleteDir(".")` when any `never` rule exists, or wildcard `never`
    /// like `**/*.env`).
    fn overlaps_deleted_dir(&self, dir_rel: &str) -> bool {
        if self.matches(dir_rel) || dir_rel.is_empty() {
            return true;
        }
        let folded_dir = fold_path_for_platform(dir_rel);
        let folded_target = fold_path_for_platform(self.normalized.trim_end_matches('/'));
        let dir_prefix = format!("{folded_dir}/");
        if folded_target == folded_dir || folded_target.starts_with(&dir_prefix) {
            return true;
        }
        // Any wildcard pattern whose first segment can match across arbitrary
        // directories (e.g. `**/*.env`, `*.lock`, `*/db/**`) may match inside
        // the deleted subtree.
        let first_seg = folded_target.split('/').next().unwrap_or("");
        first_seg.contains(['*', '?', '[', '{'])
    }
}

/// Validated contract with pre-compiled glob matchers ready for enforcement.
#[derive(Debug, Clone)]
pub struct CompiledContract {
    contract: TaskContract,
    scope: Vec<CompiledRule>,
    never: Vec<CompiledRule>,
}

impl TaskContract {
    /// Normalizes whitespace, drops blank items, validates patterns and check
    /// settings, and compiles the contract for fast path enforcement.
    pub fn compile(self) -> Result<CompiledContract, String> {
        let goal = self.goal.trim().to_string();
        let scope_raw = clean_list(self.scope);
        let never_raw = clean_list(self.never);
        let constraints = clean_list(self.constraints);
        let criteria = clean_list(self.criteria);

        let mut checks = Vec::with_capacity(self.checks.len());
        for (idx, mut check) in self.checks.into_iter().enumerate() {
            check.command = check.command.trim().to_string();
            if check.command.is_empty() {
                continue;
            }
            if let Some(secs) = check.timeout_secs {
                if !(1..=VerifySettings::MAX_TIMEOUT_SECS).contains(&secs) {
                    return Err(format!(
                        "contract.checks[{idx}].timeoutSecs must be between 1 and {} s, got {secs}",
                        VerifySettings::MAX_TIMEOUT_SECS
                    ));
                }
            }
            if let Some(cwd) = &mut check.cwd {
                let trimmed = cwd.trim().to_string();
                if trimmed.is_empty() {
                    check.cwd = None;
                } else {
                    if !is_project_relative(&trimmed) {
                        return Err(format!(
                            "contract.checks[{idx}].cwd must be a path inside the project, got \"{trimmed}\""
                        ));
                    }
                    *cwd = trimmed;
                }
            }
            checks.push(check);
        }

        if goal.is_empty()
            && scope_raw.is_empty()
            && never_raw.is_empty()
            && constraints.is_empty()
            && checks.is_empty()
            && criteria.is_empty()
        {
            return Err("contract is empty: specify a goal, scope, never, or done_when check".into());
        }

        let scope = scope_raw
            .iter()
            .map(|p| CompiledRule::compile(p))
            .collect::<Result<Vec<_>, _>>()?;
        let never = never_raw
            .iter()
            .map(|p| CompiledRule::compile(p))
            .collect::<Result<Vec<_>, _>>()?;

        let contract = TaskContract {
            goal,
            scope: scope_raw,
            never: never_raw,
            constraints,
            checks,
            criteria,
        };
        Ok(CompiledContract {
            contract,
            scope,
            never,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.goal.trim().is_empty()
            && self.scope.iter().all(|s| s.trim().is_empty())
            && self.never.iter().all(|s| s.trim().is_empty())
            && self.constraints.iter().all(|s| s.trim().is_empty())
            && self.checks.iter().all(|c| c.command.trim().is_empty())
            && self.criteria.iter().all(|s| s.trim().is_empty())
    }
}

impl CompiledContract {
    pub fn contract(&self) -> &TaskContract {
        &self.contract
    }

    pub fn has_path_walls(&self) -> bool {
        !self.scope.is_empty() || !self.never.is_empty()
    }

    /// Checks whether a file write/edit/delete to project-relative path `rel`
    /// is permitted by `never` and `scope`.
    pub fn check_write_path(&self, rel: &str) -> Result<(), String> {
        let norm = normalize_rel_path(rel);
        if let Some(rule) = self.never.iter().find(|r| r.matches(&norm)) {
            return Err(format!(
                "Contract violation: modifying `{norm}` is forbidden by `never` rule `{}`. \
                 Stay within the contract or ask the user to update it.",
                rule.raw
            ));
        }
        if !self.scope.is_empty() && !self.scope.iter().any(|r| r.matches(&norm)) {
            let allowed = self.contract.scope.join(", ");
            return Err(format!(
                "Contract violation: `{norm}` is outside allowed write `scope` ({allowed}). \
                 Stay within the contract or ask the user to widen it."
            ));
        }
        Ok(())
    }

    /// Checks whether deleting a directory at `dir_rel` violates `never` or `scope`.
    pub fn check_delete_dir(&self, dir_rel: &str) -> Result<(), String> {
        let norm = normalize_rel_path(dir_rel);
        if let Some(rule) = self.never.iter().find(|r| r.overlaps_deleted_dir(&norm)) {
            let display = if norm.is_empty() { "." } else { &norm };
            return Err(format!(
                "Contract violation: deleting directory `{display}` overlaps `never` rule `{}`. \
                 Stay within the contract or ask the user to update it.",
                rule.raw
            ));
        }
        if !self.scope.is_empty() && !self.scope.iter().any(|r| r.matches(&norm)) {
            let display = if norm.is_empty() { "." } else { &norm };
            let allowed = self.contract.scope.join(", ");
            return Err(format!(
                "Contract violation: deleting `{display}` is outside allowed write `scope` ({allowed}). \
                 Stay within the contract or ask the user to widen it."
            ));
        }
        Ok(())
    }

    /// Checks an already-resolved workspace path (including symlink target
    /// resolution for dangling links) against `never` and `scope`.
    pub fn check_abs_path(
        &self,
        ws: &Workspace,
        abs: &Path,
        raw_label: &str,
        as_dir: bool,
    ) -> Result<(), String> {
        if !self.has_path_walls() {
            return Ok(());
        }
        let real = crate::permission::invariant::real_path(abs, 8);
        for candidate in [abs, real.as_path()] {
            let root = ws.root_for(candidate);
            let rel = if ws.is_outside(candidate) && !(ws.root() != ws.home() && candidate.starts_with(ws.home())) {
                None
            } else {
                relative_to_root(root, candidate)
            };
            match rel {
                Some(rel) => {
                    if as_dir {
                        self.check_delete_dir(&rel)?;
                        if candidate.is_dir() {
                            self.check_existing_tree(ws, candidate)?;
                        }
                    } else {
                        self.check_write_path(&rel)?;
                    }
                }
                None => {
                    if !self.scope.is_empty() {
                        let allowed = self.contract.scope.join(", ");
                        return Err(format!(
                            "Contract violation: `{raw_label}` is outside the project root and outside allowed write `scope` ({allowed})."
                        ));
                    }
                    if !self.never.is_empty() {
                        let full = candidate.to_string_lossy().replace('\\', "/");
                        if let Some(rule) = self.never.iter().find(|r| {
                            r.matches(&full)
                                || candidate
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .is_some_and(|name| r.matches(name))
                        }) {
                            return Err(format!(
                                "Contract violation: modifying `{raw_label}` is forbidden by `never` rule `{}`.",
                                rule.raw
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn check_existing_tree(&self, ws: &Workspace, dir: &Path) -> Result<(), String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let root = ws.root_for(&path);
            if let Some(rel) = relative_to_root(root, &path) {
                self.check_write_path(&rel)?;
            }
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                self.check_existing_tree(ws, &path)?;
            }
        }
        Ok(())
    }

    /// Checks a tool call against the active contract before permissions and execution.
    pub fn check_tool_call(
        &self,
        ws: &Workspace,
        tool: &str,
        input: &Value,
    ) -> Result<(), String> {
        if !self.has_path_walls() {
            return Ok(());
        }
        if tool == "Bash" {
            if let Some(command) = input["command"].as_str() {
                let cwd = match input["cwd"].as_str().filter(|s| !s.trim().is_empty()) {
                    Some(raw) => ws
                        .resolve_new(raw)
                        .unwrap_or_else(|_| ws.root().to_path_buf()),
                    None => ws.root().to_path_buf(),
                };
                if !crate::permission::readonly::is_read_only_in_workspace(command, ws, &cwd) {
                    self.check_command_tokens(ws, &cwd, command)?;
                }
            }
            return Ok(());
        }
        if !verify::changes_files(tool) {
            return Ok(());
        }

        if tool == "ExtractImages" {
            if let Some(dir_raw) = input["dir"].as_str() {
                if let Ok(resolved) = ws.resolve_new(dir_raw) {
                    self.check_abs_path(ws, &resolved, dir_raw, true)?;
                }
            } else if let Some(path_raw) = input["path"].as_str() {
                if let Ok(abs) = ws.resolve_new(path_raw) {
                    let stem = abs
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "media".into());
                    let dir = abs
                        .parent()
                        .unwrap_or_else(|| ws.root())
                        .join(format!("{stem} media"));
                    let display = ws.display(&dir);
                    self.check_abs_path(ws, &dir, &display, true)?;
                }
            }
            return Ok(());
        }

        let mut paths: Vec<&str> = Vec::new();
        if tool == "Move" {
            if let Some(from) = input["from"].as_str() {
                paths.push(from);
            }
            if let Some(to) = input["to"].as_str() {
                paths.push(to);
            }
        } else if let Some(path) = input["path"].as_str() {
            paths.push(path);
        }

        for raw in paths {
            let resolved = match ws.resolve_new(raw) {
                Ok(p) => p,
                // Let the tool itself report invalid or escaping paths.
                Err(_) => continue,
            };
            let as_dir = tool == "DeleteDir" || (tool == "Move" && resolved.is_dir());
            self.check_abs_path(ws, &resolved, raw, as_dir)?;
        }
        Ok(())
    }

    fn check_command_tokens(
        &self,
        ws: &Workspace,
        cwd: &Path,
        command: &str,
    ) -> Result<(), String> {
        for dialect in crate::permission::cmdline::DIALECTS {
            let line = crate::permission::cmdline::parse(command, dialect);
            for simple in &line.commands {
                for word in &simple.words {
                    for part in word.text.split(['<', '>', '=']) {
                        let tok = part.trim_matches(|c: char| {
                            matches!(c, '"' | '\'' | '`' | ',' | ';' | '(' | ')' | '{' | '}')
                        });
                        if tok.is_empty() || tok.starts_with('-') {
                            continue;
                        }
                        if tok.contains(['/', '\\']) || self.never.iter().any(|r| r.matches(tok)) {
                            let candidate = cwd.join(tok);
                            if let Ok(resolved) = ws.resolve_new(&candidate.to_string_lossy()) {
                                let root = ws.root_for(&resolved);
                                if let Some(rel) = relative_to_root(root, &resolved) {
                                    if let Some(rule) = self.never.iter().find(|r| r.matches(&rel)) {
                                        return Err(format!(
                                            "Contract violation: command touches `{rel}`, which is forbidden by `never` rule `{}`.",
                                            rule.raw
                                        ));
                                    }
                                }
                            }
                            if let Some(rule) = self.never.iter().find(|r| r.matches(tok)) {
                                return Err(format!(
                                    "Contract violation: command touches `{tok}`, which is forbidden by `never` rule `{}`.",
                                    rule.raw
                                ));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Renders a contract in a compact, deterministic format for model context
/// (both on contract updates and after history compaction).
pub fn format_summary(contract: &TaskContract) -> String {
    let mut out = String::from("Active task contract:");
    if !contract.goal.is_empty() {
        out.push_str(&format!("\n- Goal: {}", contract.goal));
    }
    if !contract.scope.is_empty() {
        out.push_str(&format!(
            "\n- Allowed write scope (file edits outside this list are blocked): {}",
            contract.scope.join(", ")
        ));
    }
    if !contract.never.is_empty() {
        out.push_str(&format!(
            "\n- Never modify (blocked): {}",
            contract.never.join(", ")
        ));
    }
    if !contract.constraints.is_empty() {
        out.push_str("\n- Never / constraints:");
        for rule in &contract.constraints {
            out.push_str(&format!("\n  - {rule}"));
        }
    }
    if !contract.checks.is_empty() {
        out.push_str("\n- Required done_when checks (verified automatically before your turn finishes):");
        for check in &contract.checks {
            match &check.cwd {
                Some(cwd) if cwd != "." => {
                    out.push_str(&format!("\n  - `{}` (in `{cwd}`)", check.command));
                }
                _ => out.push_str(&format!("\n  - `{}`", check.command)),
            }
        }
    }
    if !contract.criteria.is_empty() {
        out.push_str("\n- Done_when criteria:");
        for item in &contract.criteria {
            out.push_str(&format!("\n  - {item}"));
        }
    }
    out
}

fn clean_list(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn normalize_pattern(raw: &str) -> Result<String, String> {
    let mut norm = raw.replace('\\', "/");
    while let Some(stripped) = norm.strip_prefix("./") {
        norm = stripped.to_string();
    }
    let bytes = norm.as_bytes();
    let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if norm.starts_with('/') || has_drive || norm.split('/').any(|seg| seg == "..") {
        return Err(format!(
            "contract path pattern must be project-relative without `..`, got \"{raw}\""
        ));
    }
    if norm.is_empty() {
        return Err("contract path pattern cannot be empty".into());
    }
    if norm == "." {
        return Ok(String::new());
    }
    Ok(norm)
}

fn fold_segment(seg: &str) -> String {
    if cfg!(windows) {
        seg.trim_end_matches(['.', ' ']).to_ascii_lowercase()
    } else if cfg!(target_os = "macos") {
        seg.to_ascii_lowercase()
    } else {
        seg.to_string()
    }
}

fn fold_path_for_platform(rel: &str) -> String {
    if !cfg!(any(windows, target_os = "macos")) {
        return rel.to_string();
    }
    rel.split('/')
        .map(fold_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn fold_pattern_for_platform(pat: &str) -> String {
    if !cfg!(windows) {
        return pat.to_string();
    }
    // Strip trailing dots/spaces on literal segments while preserving `**` / `*`.
    pat.split('/')
        .map(|seg| {
            if seg == "**" || seg.contains(['*', '?', '[', '{']) {
                seg.to_string()
            } else {
                seg.trim_end_matches(['.', ' ']).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn normalize_rel_path(rel: &str) -> String {
    let mut norm = rel.replace('\\', "/");
    while let Some(stripped) = norm.strip_prefix("./") {
        norm = stripped.to_string();
    }
    let trimmed = norm.trim_matches('/');
    if trimmed == "." {
        String::new()
    } else {
        trimmed.to_string()
    }
}

fn relative_to_root(root: &Path, path: &Path) -> Option<String> {
    let norm_root = crate::workspace::roots::in_root_form(root, root);
    let norm_path = crate::workspace::roots::in_root_form(path, &norm_root);
    let rel = norm_path.strip_prefix(&norm_root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    Some(parts.join("/"))
}

fn is_project_relative(raw: &str) -> bool {
    use std::path::Component;

    !raw.trim().is_empty()
        && Path::new(raw)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testutil::TempDir;

    fn sample_contract() -> TaskContract {
        TaskContract {
            goal: "Migrate API routes to v2".into(),
            scope: vec!["api/routes/**".into(), "tests/api/".into()],
            never: vec!["db/".into(), "auth/**".into(), "*.lock".into()],
            constraints: vec!["Keep public response shapes unchanged".into()],
            checks: vec![ContractCheck {
                command: "cargo test".into(),
                cwd: None,
                timeout_secs: Some(60),
            }],
            criteria: vec!["Every migrated route has a test".into()],
        }
    }

    #[test]
    fn scope_and_never_rules_match_expected_paths() {
        let compiled = sample_contract().compile().unwrap();

        assert!(compiled.check_write_path("api/routes/users.rs").is_ok());
        assert!(compiled.check_write_path("tests/api/users_test.rs").is_ok());

        // Outside scope
        let err = compiled.check_write_path("src/main.rs").unwrap_err();
        assert!(err.contains("outside allowed write `scope`"), "{err}");

        // Forbidden by never
        let err = compiled.check_write_path("db/schema.sql").unwrap_err();
        assert!(err.contains("forbidden by `never`"), "{err}");
        let err = compiled.check_write_path("auth/jwt.rs").unwrap_err();
        assert!(err.contains("forbidden by `never`"), "{err}");
        let err = compiled.check_write_path("Cargo.lock").unwrap_err();
        assert!(err.contains("forbidden by `never`"), "{err}");
    }

    #[test]
    fn never_overrides_scope_when_both_match() {
        let contract = TaskContract {
            scope: vec!["src/**".into()],
            never: vec!["src/auth/**".into()],
            ..Default::default()
        }
        .compile()
        .unwrap();

        assert!(contract.check_write_path("src/api.rs").is_ok());
        let err = contract.check_write_path("src/auth/login.rs").unwrap_err();
        assert!(err.contains("forbidden by `never`"), "{err}");
    }

    #[test]
    fn delete_dir_blocks_parent_of_never_path() {
        let contract = TaskContract {
            never: vec!["db/migrations/**".into()],
            ..Default::default()
        }
        .compile()
        .unwrap();

        assert!(contract.check_delete_dir("tmp").is_ok());
        assert!(contract.check_delete_dir("db").is_err());
        assert!(contract.check_delete_dir("db/migrations").is_err());
        assert!(contract.check_delete_dir(".").is_err());
    }

    #[test]
    fn tool_call_check_resolves_traversal_and_checks_move_both_ends() {
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path().join("api/routes")).unwrap();
        std::fs::create_dir_all(dir.path().join("auth")).unwrap();
        let ws = Workspace::open(dir.path()).unwrap();

        let contract = TaskContract {
            scope: vec!["api/routes/**".into()],
            never: vec!["auth/**".into()],
            ..Default::default()
        }
        .compile()
        .unwrap();

        // Sneaky traversal from api/routes into auth
        let err = contract
            .check_tool_call(&ws, "Write", &json!({ "path": "api/routes/../../auth/x.rs" }))
            .unwrap_err();
        assert!(err.contains("never"), "{err}");

        // Move from allowed into forbidden
        let err = contract
            .check_tool_call(
                &ws,
                "Move",
                &json!({ "from": "api/routes/a.rs", "to": "auth/a.rs" }),
            )
            .unwrap_err();
        assert!(err.contains("never"), "{err}");

        // Read-only tools are never blocked by write scope
        assert!(contract
            .check_tool_call(&ws, "Read", &json!({ "path": "auth/secret.rs" }))
            .is_ok());
    }

    #[test]
    fn empty_or_invalid_contract_is_rejected() {
        assert!(TaskContract::default().compile().is_err());
        assert!(TaskContract {
            scope: vec!["../outside/**".into()],
            ..Default::default()
        }
        .compile()
        .is_err());
        assert!(TaskContract {
            checks: vec![ContractCheck {
                command: "cargo test".into(),
                cwd: Some("../other".into()),
                timeout_secs: None,
            }],
            ..Default::default()
        }
        .compile()
        .is_err());
    }
}
