//! Headless `yaca verify` subcommand: exercises Yaca Verify from the terminal
//! with Ctrl+C teardown parity.

use std::io::Write;
use std::path::Path;

use anyhow::{bail, Result};
use clap::Args;
use tokio::sync::broadcast::error::RecvError;
use yaca_core::event::AgentEvent;
use yaca_core::runtime_verify::{VerifyDbDecision, VerifyEnvPolicy, VerifyStatus};
use yaca_core::Command;

use crate::session_config::{session_config, Choice, ComputerUseChoice};

#[derive(Args, Debug)]
pub struct Options {
    /// Optional verification focus prompt.
    pub prompt: Option<String>,

    /// Run a fresh-context read-only Verifier subagent after deterministic checks pass.
    #[arg(long)]
    pub strict: bool,

    /// Policy when a remote database URI is found in `.env*`: abort | shadow | allow.
    #[arg(long, default_value = "abort")]
    pub remote_db: String,

    /// Explicit path to a Chromium-family browser executable.
    #[arg(long, value_name = "PATH")]
    pub browser_path: Option<String>,

    /// Disable egress blocking for this run (user-level override).
    #[arg(long)]
    pub no_egress_block: bool,

    /// Run inside a detached ephemeral `git worktree` excluding `.env*` files.
    #[arg(long)]
    pub strict_worktree: bool,

    /// Read-only GET/HEAD host allowed through the egress guard (repeatable).
    #[arg(long = "allow-egress", value_name = "HOST")]
    pub allow_egress: Vec<String>,

    /// Print raw JSONL events instead of formatted output.
    #[arg(long)]
    pub jsonl: bool,

    #[arg(short, long)]
    pub model: Option<String>,

    #[arg(long)]
    pub provider: Option<String>,
}

pub async fn run(project: &Path, opts: Options) -> Result<()> {
    let remote_db_default = match opts.remote_db.to_ascii_lowercase().as_str() {
        "abort" => VerifyDbDecision::Abort,
        "shadow" => VerifyDbDecision::Shadow,
        "allow" => VerifyDbDecision::Allow,
        other => bail!("invalid --remote-db value `{other}` (expected abort | shadow | allow)"),
    };

    let (mut config, provider) = session_config(
        project,
        Choice {
            provider: opts.provider.unwrap_or_default(),
            model: opts.model.unwrap_or_default(),
            mode: Some(yaca_core::Mode::Auto),
            effort: None,
            resume: None,
            journal: false,
            isolate: false,
            additional_roots: Vec::new(),
            lsp_registry: None,
            auto_compact: true,
            sandbox: false,
            sandbox_network: yaca_core::NetworkMode::Offline,
            computer_use: ComputerUseChoice::default(),
            budget: None,
            contract: None,
            checkpoints: true,
            keep_background_processes: false,
            headless: true,
            no_lsp: true,
            no_bundled_skills: true,
            web_search: false,
        },
    )?;

    if let Some(bp) = opts.browser_path {
        config.verify_settings.browser_path = Some(bp);
    }
    if opts.no_egress_block {
        config.verify_settings.block_egress = false;
    }
    if opts.strict_worktree {
        config.verify_settings.env_policy = VerifyEnvPolicy::StrictWorktree;
    }
    if !opts.allow_egress.is_empty() {
        config.verify_settings.egress_allowlist.extend(opts.allow_egress);
    }
    config.verify_remote_db_default = Some(remote_db_default);

    let handle = yaca_core::spawn(config, provider)?;
    let mut events = handle.subscribe();
    let (_, mut stream_rx) = handle.subscribe_verify();

    handle
        .send(Command::StartVerify {
            prompt: opts.prompt,
            strict: opts.strict,
        })
        .await?;

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);
    let mut final_status: Option<VerifyStatus> = None;

    loop {
        tokio::select! {
            biased;
            _ = &mut ctrl_c => {
                eprintln!("Interrupt received — aborting verification and cleaning up...");
                let _ = handle.send(Command::AbortVerify).await;
            }
            ev = events.recv() => match ev {
                Ok(event) => {
                    if opts.jsonl {
                        if let Ok(line) = serde_json::to_string(&event) {
                            println!("{line}");
                        }
                    } else if let AgentEvent::TextDelta { text, .. } = &event {
                        print!("{text}");
                        let _ = std::io::stdout().flush();
                    } else if let AgentEvent::Error { code, message, .. } = &event {
                        eprintln!("[error:{code}] {message}");
                    }
                    if let AgentEvent::VerifyReportReady { report } = event {
                        if !opts.jsonl {
                            println!("\n\n{}", report.pr_markdown_summary);
                        }
                        final_status = Some(report.status);
                        break;
                    }
                    if matches!(event, AgentEvent::TurnFinished { .. } | AgentEvent::TurnCancelled { .. }) {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            sev = stream_rx.recv() => match sev {
                Ok(ev) if opts.jsonl => {
                    if let Ok(line) = serde_json::to_string(&ev) {
                        println!("{line}");
                    }
                }
                Ok(yaca_core::VerifyStreamEvent::EgressBlocked { host, source, .. }) => {
                    eprintln!("[BLOCKED EGRESS ({source}): {host}]");
                }
                Ok(yaca_core::VerifyStreamEvent::ProcessLog { stream, line, is_error: true, .. }) => {
                    eprintln!("[watchdog:{stream}] {line}");
                }
                _ => {}
            }
        }
    }

    handle.abort_verify_now();
    match final_status {
        Some(VerifyStatus::Passed) => Ok(()),
        Some(status) => {
            eprintln!("Verification finished with status: {status}");
            std::process::exit(1);
        }
        None => std::process::exit(1),
    }
}
