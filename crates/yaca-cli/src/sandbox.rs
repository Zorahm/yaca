//! `yaca sandbox` — inspect, approve, audit, and manage the OS sandbox.

use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{bail, Context, Result};
use clap::Subcommand;
use yaca_sandbox::tofu::{self, ManifestStatus};
use yaca_sandbox::{paths, GlobalPolicy};

#[derive(Subcommand, Debug)]
pub enum Action {
    /// Show sandbox backend, shell, slot pool, policy path, and WFP broker status.
    Status,
    /// Print effective trusted grants and pending `.yaca/sandbox.toml` diff for the project.
    Grants,
    /// Approve `.yaca/sandbox.toml` via TOFU SHA-256 and persist its grants.
    Approve,
    /// Print recent entries from the sandbox JSONL audit log.
    Audit {
        /// Specific session ID (defaults to the most recently modified audit log).
        #[arg(long, value_name = "SESSION_ID")]
        session: Option<String>,
        /// Number of trailing entries to print.
        #[arg(long, default_value_t = 50)]
        tail: usize,
    },
    /// Install and start the `YacaNetBroker` Windows service (requires elevation).
    InstallBroker,
    /// Stop and uninstall the `YacaNetBroker` Windows service (requires elevation).
    UninstallBroker,
}

pub fn run(project: &Path, action: Action) -> Result<()> {
    match action {
        Action::Status => cmd_status(),
        Action::Grants => cmd_grants(project),
        Action::Approve => cmd_approve(project),
        Action::Audit { session, tail } => cmd_audit(session.as_deref(), tail),
        Action::InstallBroker => run_broker_command("install"),
        Action::UninstallBroker => run_broker_command("uninstall"),
    }
}

fn cmd_status() -> Result<()> {
    let status = yaca_sandbox::status(None)?;
    let home = paths::sandbox_home(None)?;
    let policy = GlobalPolicy::load_or_init(&home)?;
    println!("Sandbox home:    {}", status.home);
    println!("Policy file:     {}", status.policy_path);
    println!("Backend:         {}", status.backend);
    println!("Shell:           {}", status.shell);
    println!("Pool size:       {}", status.pool_size);
    println!("Network mode:    {}", policy.network.mode.as_str());
    println!(
        "WFP net broker:  {}",
        if status.network_broker_ready {
            "ready"
        } else {
            "not running / unavailable"
        }
    );
    Ok(())
}

fn cmd_grants(project: &Path) -> Result<()> {
    let home = paths::sandbox_home(None)?;
    let root = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    match tofu::check_manifest(&home, &root)? {
        ManifestStatus::NoManifest(grants) => {
            println!("No .yaca/sandbox.toml in {}", root.display());
            print_grants(&grants);
        }
        ManifestStatus::Trusted(grants) => {
            println!("Manifest status: trusted");
            print_grants(&grants);
        }
        ManifestStatus::NeedsApproval {
            diff,
            current_grants,
            ..
        } => {
            println!("Manifest status: pending approval (SHA-256: {})", diff.manifest_hash);
            if !diff.added_domains.is_empty() {
                println!("  + domains:       {}", diff.added_domains.join(", "));
            }
            if !diff.removed_domains.is_empty() {
                println!("  - domains:       {}", diff.removed_domains.join(", "));
            }
            if !diff.added_push_branches.is_empty() {
                println!(
                    "  + push branches: {}",
                    diff.added_push_branches.join(", ")
                );
            }
            if !diff.added_write_paths.is_empty() {
                println!("  + write paths:   {}", diff.added_write_paths.join(", "));
            }
            println!("\nCurrently active grants:");
            print_grants(&current_grants);
        }
    }
    Ok(())
}

fn print_grants(grants: &yaca_sandbox::WorkspaceGrants) {
    println!(
        "  allow_domains:       {}",
        if grants.network.allow_domains.is_empty() {
            "(none)".to_string()
        } else {
            grants.network.allow_domains.join(", ")
        }
    );
    println!(
        "  allow_push_branches: {}",
        if grants.git.allow_push_branches.is_empty() {
            "(none)".to_string()
        } else {
            grants.git.allow_push_branches.join(", ")
        }
    );
    println!(
        "  extra_write_paths:   {}",
        if grants.filesystem.extra_write_paths.is_empty() {
            "(none)".to_string()
        } else {
            grants.filesystem.extra_write_paths.join(", ")
        }
    );
}

fn cmd_approve(project: &Path) -> Result<()> {
    let home = paths::sandbox_home(None)?;
    let root = std::fs::canonicalize(project)
        .with_context(|| format!("project path not found: {}", project.display()))?;
    let grants = tofu::approve_manifest(&home, &root)?;
    let hash_path = paths::manifest_hash_path(&home, &root);
    let hash = std::fs::read_to_string(&hash_path).unwrap_or_default();
    println!("Approved .yaca/sandbox.toml for {}", root.display());
    if !hash.trim().is_empty() {
        println!("SHA-256: {}", hash.trim());
    }
    print_grants(&grants);
    Ok(())
}

fn cmd_audit(session: Option<&str>, tail: usize) -> Result<()> {
    let home = paths::sandbox_home(None)?;
    let log_path = match session {
        Some(id) => paths::audit_log_path(&home, id),
        None => {
            let audit_dir = home.join("audit");
            if !audit_dir.is_dir() {
                println!("No audit logs found in {}", audit_dir.display());
                return Ok(());
            }
            let mut entries: Vec<_> = std::fs::read_dir(&audit_dir)?
                .filter_map(|e| e.ok())
                .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("jsonl"))
                .collect();
            entries.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
            match entries.pop() {
                Some(entry) => entry.path(),
                None => {
                    println!("No audit logs found in {}", audit_dir.display());
                    return Ok(());
                }
            }
        }
    };
    if !log_path.is_file() {
        println!("Audit log not found: {}", log_path.display());
        return Ok(());
    }
    let file = std::fs::File::open(&log_path)
        .with_context(|| format!("failed to open audit log {}", log_path.display()))?;
    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .collect::<std::io::Result<Vec<_>>>()?;
    let start = lines.len().saturating_sub(tail);
    for line in &lines[start..] {
        println!("{line}");
    }
    Ok(())
}

fn run_broker_command(arg: &str) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = arg;
        bail!("YacaNetBroker is only supported on Windows.");
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().context("cannot locate current executable")?;
        let dir = exe.parent().context("cannot locate executable directory")?;
        let broker = dir.join("yaca-net-broker.exe");
        if !broker.is_file() {
            bail!(
                "yaca-net-broker.exe not found next to {} (expected {})",
                exe.display(),
                broker.display()
            );
        }
        let status = std::process::Command::new(&broker)
            .arg(arg)
            .status()
            .with_context(|| format!("failed to run {} {arg}", broker.display()))?;
        if !status.success() {
            bail!(
                "yaca-net-broker {arg} failed with exit code {:?} (make sure you are running as Administrator)",
                status.code()
            );
        }
        println!("yaca-net-broker {arg} completed.");
        Ok(())
    }
}
