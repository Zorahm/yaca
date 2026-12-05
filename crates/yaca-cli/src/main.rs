//! The core without an interface.
//!
//! Not here for decoration: if something in the core cannot be exercised from
//! here, the webview has leaked where it does not belong. It is also the
//! cheapest way to watch the raw event stream — the very one the interface
//! renders the feed from.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use yaca_core::event::{AgentEvent, StopReason};
use yaca_core::id::SessionId;
use yaca_core::mcp::McpStatus;
use yaca_core::process::ProcessState;
use yaca_core::{Command, Effort, Mode, PermissionAnswer, Profile};

use session_config::{session_config, Choice};

mod lsp;
mod mcp;
mod plugins;
mod serve;
mod session_config;
mod sessions;
mod skills;

#[derive(Subcommand, Debug)]
enum Cmd {
    /// List language servers, install one, or change its remembered project switch.
    Lsp {
        #[command(subcommand)]
        action: Option<lsp::Action>,
    },
    #[command(flatten)]
    Session(sessions::Cmd),

    /// Connect to the project's MCP servers and list them with their tools.
    Mcp {
        /// Approve a server declared in the project's `.mcp.json`. Such a
        /// server is not started until it is approved, and is asked about
        /// again when its declaration changes.
        #[arg(long, value_name = "NAME")]
        approve: Option<String>,
        /// Log in to a remote server that asks for it (OAuth): the browser
        /// opens the server's login page, and the login is kept in the
        /// system keychain.
        #[arg(long, value_name = "NAME")]
        login: Option<String>,
        /// Forget the login to a remote server.
        #[arg(long, value_name = "NAME")]
        logout: Option<String>,
    },

    /// List the skills the project and you have, and what is wrong with the
    /// ones that did not load.
    Skills,

    /// List your plugins — Yaca's own and those Claude Code installed — and
    /// turn one on or off for the chats opened after this.
    Plugins {
        #[command(subcommand)]
        action: Option<plugins::Action>,
        #[arg(long, value_name = "ID")]
        enable: Option<String>,
        #[arg(long, value_name = "ID")]
        disable: Option<String>,
    },

    /// Serve this machine's projects to a phone, with no window open, until
    /// Ctrl+C. The phone pairs with the QR code the command prints.
    Serve(serve::Options),
}

#[derive(Parser, Debug)]
#[command(
    name = "yaca",
    about = "Run one turn of the Yaca core and print its events",
    args_conflicts_with_subcommands = true
)]
struct Args {
    /// Sessions, search, export, key (§9, §10), and the MCP servers.
    #[command(subcommand)]
    command: Option<Cmd>,

    /// What to ask or have done.
    prompt: Option<String>,

    /// Project root. Global: the §9 subcommands work on the same project.
    #[arg(short, long, global = true, default_value = ".")]
    project: PathBuf,

    /// Model id. Without it, the project's `.yaca/settings.json` decides, then
    /// the built-in default.
    ///
    /// No clap default on purpose: a default here would always be "given" and
    /// would override the project's model and provider on every run.
    #[arg(short, long)]
    model: Option<String>,

    /// plan | manual | auto | edits — session mode (§8).
    ///
    /// The default is the same as the window's: the CLI cannot have its own,
    /// or it would test a different core than the one running under the
    /// interface.
    #[arg(long, default_value = "auto")]
    mode: String,

    /// What to do with permission requests: deny | allow.
    ///
    /// Nobody can be asked in a single run, and the request has no timeout
    /// (§5.7) — without this the CLI would hang on the very first question.
    #[arg(long, default_value = "deny")]
    permissions: String,

    /// low | medium | high | extra | max
    #[arg(short, long, default_value = "extra")]
    effort: String,

    /// code | chat — what the run is for (§7.1).
    ///
    /// `code` is the default, as in the window. `chat` is a chat about the
    /// person's documents: the same tools, without the language server and the
    /// notebook, and a prompt about Word, Excel and PowerPoint instead of source.
    #[arg(long, default_value = "code")]
    profile: String,

    /// Work in a git worktree of this run's own, on branch `yaca/<session>`.
    ///
    /// Needs a repository with a commit; what is uncommitted is not in it.
    #[arg(long)]
    isolate: bool,

    /// Print events verbatim, not in the human-readable form.
    #[arg(long)]
    jsonl: bool,

    /// Write a journal to the chats folder, beside the window's chats.
    #[arg(long)]
    journal: bool,

    /// Provider from `providers.json`. Without it, whoever serves the model.
    #[arg(long)]
    provider: Option<String>,

    /// Resume a recorded session (§9). Implies `--journal`: a session that
    /// is not recorded cannot be resumed.
    #[arg(long)]
    resume: Option<String>,

    /// Another folder the session may work in, besides the project. Repeatable.
    /// Its files are addressed by absolute path. Fixed for the session: a
    /// resume must repeat the same `--add-dir` flags.
    #[arg(long = "add-dir", value_name = "PATH")]
    add_dir: Vec<PathBuf>,

    /// Approve executable sections (`hooks`, `verify`, `permissions.rules`,
    /// `mcpServers`) in `.yaca/settings.json` for this project.
    #[arg(long)]
    trust_project: bool,

    /// Run shell commands inside an OS sandbox (`bwrap` on Linux,
    /// `sandbox-exec` on macOS, strict Job Object UI limits on Windows).
    #[arg(long)]
    sandbox: bool,

    /// Enable OS-level Computer Use tools (screenshots, accessibility tree,
    /// mouse/keyboard emulation, and window management).
    #[arg(long)]
    computer_use: bool,

    /// Disable automatic context compaction when the context window fills up.
    #[arg(long)]
    no_auto_compact: bool,

    /// Disable shadow repository checkpoints (avoids writing `.yaca/shadow`
    /// and scanning the project tree before turns and shell commands).
    #[arg(long)]
    no_checkpoints: bool,

    /// Disable language server discovery and startup.
    #[arg(long)]
    no_lsp: bool,

    /// Skip installing bundled document skills (`docx`, `xlsx`, `pptx`, `pdf`).
    #[arg(long)]
    no_bundled_skills: bool,

    /// Send all tool schemas up front instead of deferring secondary and MCP
    /// tools behind `ToolSearch`.
    #[arg(long)]
    no_defer_tools: bool,

    /// Keep running background commands alive when `yaca` exits (for servers
    /// or daemons started during a headless task).
    #[arg(long)]
    keep_background: bool,

    /// Hard USD spending cap for this session/run.
    #[arg(long, value_name = "USD")]
    max_cost: Option<f64>,

    /// Hard total token cap for this session/run.
    #[arg(long, value_name = "TOKENS")]
    max_tokens: Option<u64>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let args = Args::parse();

    match args.command {
        Some(Cmd::Lsp { action }) => return lsp::run(&args.project, action).await,
        Some(Cmd::Session(cmd)) => return sessions::run(&args.project, cmd),
        Some(Cmd::Mcp {
            approve,
            login,
            logout,
        }) => return mcp::run(&args.project, approve, login, logout).await,
        Some(Cmd::Skills) => return skills::run(&args.project),
        Some(Cmd::Plugins {
            action,
            enable,
            disable,
        }) => return plugins::run(action, enable, disable),
        Some(Cmd::Serve(options)) => return serve::run(&args.project, options).await,
        None => {}
    }
    let prompt = args
        .prompt
        .context("nothing to ask: give a text or a subcommand")?;

    // `yaca -p dir sessions` parses the subcommand name as the prompt: clap
    // takes the positional once a flag has been seen. Silently sending the
    // word "sessions" to a model is a worse answer than saying so.
    if sessions::is_command_name(&prompt) {
        anyhow::bail!(
            "`{prompt}` is a subcommand, and flags go after it: yaca {prompt} -p <project>"
        );
    }

    // Flags over the project's settings and the resumed session. The one-shot
    // run always takes its mode and effort from the flags (the defaults included),
    // which is why both are given here rather than left to the project.
    let budget = (args.max_cost.is_some() || args.max_tokens.is_some()).then_some(
        yaca_core::settings::BudgetSettings {
            max_turn_usd: None,
            max_session_usd: args.max_cost,
            max_turn_tokens: None,
            max_session_tokens: args.max_tokens,
        },
    );
    if let Some(b) = &budget {
        b.validate().map_err(|why| anyhow::anyhow!("{why}"))?;
    }

    let allow_everything = match args.permissions.as_str() {
        "allow" => true,
        "deny" => false,
        other => anyhow::bail!("unknown permissions mode: {other}"),
    };

    let journal = args.journal || args.resume.is_some();
    let (config, provider) = session_config(
        &args.project,
        Choice {
            provider: args.provider.unwrap_or_default(),
            model: args.model.unwrap_or_default(),
            mode: Some(parse_mode(&args.mode)?),
            profile: Some(parse_profile(&args.profile)?),
            effort: Some(parse_effort(&args.effort)?),
            resume: args.resume.map(SessionId::from),
            journal,
            isolate: args.isolate,
            additional_roots: args.add_dir,
            lsp_registry: None,
            auto_compact: !args.no_auto_compact,
            sandbox: args.sandbox,
            computer_use: args.computer_use,
            budget,
            checkpoints: !args.no_checkpoints,
            defer_tools: !args.no_defer_tools,
            keep_background_processes: args.keep_background,
            headless: true,
            no_lsp: args.no_lsp,
            no_bundled_skills: args.no_bundled_skills,
        },
    )?;

    let handle = yaca_core::spawn(config, provider)?;
    if handle.state().project_trust_pending.is_some() {
        if args.trust_project {
            handle.send(Command::ApproveProjectSettings).await?;
        } else {
            eprintln!(
                "warning: .yaca/settings.json has unapproved hooks, verify, allow rules, or MCP servers; \
                 they are disabled for this run (pass --trust-project to approve)"
            );
        }
    }
    let mut events = handle.subscribe();

    if allow_everything {
        // Turn on bypass before the first turn so Auto mode does not burn an
        // extra safety-reviewer LLM call on every non-readonly shell command.
        handle.send(Command::SetBypass { on: true }).await?;
    }

    handle
        .send(Command::SendMessage {
            text: prompt,
            attachments: vec![],
        })
        .await?;

    let mut out = std::io::stdout().lock();
    loop {
        let event = events
            .recv()
            .await
            .context("cannot read the turn's event stream")?;
        if args.jsonl {
            serde_json::to_writer(&mut out, &event)?;
            out.write_all(b"\n")?;
            out.flush()?;
        } else if let Some(line) = human(&event) {
            writeln!(out, "{line}")?;
            out.flush()?;
        }

        if let AgentEvent::PermissionRequested { request } = &event {
            let answer = if allow_everything {
                PermissionAnswer::Allow
            } else {
                PermissionAnswer::Deny { reason: None }
            };
            handle
                .send(Command::AnswerPermission {
                    request_id: request.id.clone(),
                    answer,
                })
                .await?;
        }

        // Nobody sits at the other end of a headless run to pick an option.
        // The question is dismissed rather than left open, which would hang
        // the turn: the model is told there is no answer and carries on.
        if let AgentEvent::QuestionAsked { request } = &event {
            handle
                .send(Command::AnswerQuestion {
                    request_id: request.id.clone(),
                    answer: yaca_core::question::QuestionReply::Dismissed,
                })
                .await?;
        }

        // A server's form has no one to fill it in here: the server is told
        // the person declined, rather than left waiting.
        if let AgentEvent::ElicitationRequested { request } = &event {
            handle
                .send(Command::AnswerElicitation {
                    request_id: request.id.clone(),
                    reply: yaca_core::mcp::ElicitationReply::Decline,
                })
                .await?;
        }

        match event {
            AgentEvent::TurnFinished {
                stop_reason: StopReason::EndTurn | StopReason::StopSequence,
                ..
            } => return Ok(()),
            AgentEvent::TurnFinished { stop_reason, .. } => {
                bail!("turn ended with {stop_reason:?}")
            }
            AgentEvent::TurnCancelled { .. } => bail!("turn cancelled"),
            _ => {}
        }
    }
}

fn parse_profile(s: &str) -> Result<Profile> {
    Ok(match s {
        "code" => Profile::Code,
        "chat" => Profile::Chat,
        other => anyhow::bail!("unknown profile: {other}"),
    })
}

fn parse_mode(s: &str) -> Result<Mode> {
    Ok(match s {
        "plan" => Mode::Plan,
        "manual" => Mode::Manual,
        "auto" => Mode::Auto,
        "edits" => Mode::Edits,
        other => anyhow::bail!("unknown mode: {other}"),
    })
}

fn parse_effort(s: &str) -> Result<Effort> {
    Ok(match s {
        "low" => Effort::Low,
        "medium" => Effort::Medium,
        "high" => Effort::High,
        "extra" => Effort::Extra,
        "max" => Effort::Max,
        other => anyhow::bail!("unknown effort level: {other}"),
    })
}

/// The structured reason spelled out. Rough on purpose, like everything here:
/// §5.8's wording belongs to the feed, and this is a window on the stream.
fn checkpoint_reason(reason: &yaca_core::CheckpointReason) -> String {
    use yaca_core::CheckpointReason as R;
    match reason {
        R::Message => "before the message".into(),
        R::Command { command } => format!("before {command}"),
        R::Rollback => "before the rollback".into(),
    }
}

/// The human-readable form. Deliberately rough: this is not the feed, just a
/// window on the stream.
fn human(event: &AgentEvent) -> Option<String> {
    Some(match event {
        AgentEvent::TextDelta { text, .. } => text.clone(),
        AgentEvent::RouteDecided {
            route,
            provider,
            model,
            ..
        } => format!(
            "\x1b[2mRoute: {} → {provider}/{model}\x1b[0m",
            route.as_deref().unwrap_or("default")
        ),
        AgentEvent::ThinkingDelta { text, .. } => format!("\x1b[2m{text}\x1b[0m"),
        AgentEvent::ToolCallStarted {
            tool,
            description,
            target,
            ..
        } => {
            let label = description.clone().unwrap_or_else(|| tool.clone());
            let target_text = target.as_deref().unwrap_or("");
            format!("\n\x1b[33m● {label}\x1b[0m \x1b[2m{target_text}\x1b[0m")
        }
        // Tool output as it arrives — the very point of command streaming:
        // without this branch the CLI would show the agent's work after the
        // tool finished, turning a progress stream into a dump.
        AgentEvent::ToolCallProgress { chunk, .. } => format!("\x1b[2m{chunk}\x1b[0m"),
        AgentEvent::ToolCallFinished { meta, .. } => {
            format!(
                "\x1b[2m  {} lines · {} ms\x1b[0m",
                meta.lines, meta.duration_ms
            )
        }
        AgentEvent::ToolCallFailed { message, .. } => format!("\x1b[31m  ✕ {message}\x1b[0m"),
        AgentEvent::ToolCallRejected { reason, .. } => format!("\x1b[33m  ⊘ {reason}\x1b[0m"),
        AgentEvent::ToolCallDenied { reason, .. } => {
            let why = reason.as_deref().unwrap_or("no reason");
            format!("\x1b[31m  ⊘ Denied by you: {why}\x1b[0m")
        }
        AgentEvent::PermissionRequested { request } => format!(
            "\n\x1b[33m? {:?} · {} ({} of {})\x1b[0m\n  \x1b[2m{}\x1b[0m",
            request.kind, request.target, request.position, request.total, request.detail
        ),
        AgentEvent::QuestionAsked { request } => {
            let options: Vec<String> = request
                .options
                .iter()
                .enumerate()
                .map(|(i, o)| format!("  {}. {}", i + 1, o.label))
                .collect();
            format!(
                "\n\x1b[33m? {}\x1b[0m\n\x1b[2m{}\x1b[0m",
                request.question,
                options.join("\n")
            )
        }
        AgentEvent::RetryScheduled {
            attempt,
            of,
            delay_ms,
            ..
        } => format!(
            "\x1b[2mRetry in {} s · attempt {attempt} of {of}\x1b[0m",
            delay_ms / 1000
        ),
        AgentEvent::Error { code, message, .. } => {
            format!("\x1b[31mError {code}: {message}\x1b[0m")
        }
        AgentEvent::PlanProposed { plan } => format!("\n--- plan ---\n{plan}\n"),
        AgentEvent::TextShown { path, text, .. } => format!("\n--- {path} ---\n{text}\n"),
        AgentEvent::FileSent { file } => format!(
            "\n[file] {} · {} · {} bytes · SHA-256 {}\n",
            file.title, file.name, file.size, file.sha256
        ),
        AgentEvent::FileChanged { fact, .. } => format!(
            "\x1b[2m  {} +{} −{}\x1b[0m",
            fact.path, fact.added, fact.removed
        ),
        AgentEvent::McpUpdated { servers } => {
            let lines: Vec<String> = servers
                .iter()
                .map(|s| {
                    let status_text = match s.status {
                        McpStatus::Connecting => "connecting".to_string(),
                        McpStatus::Ready => format!("ready · {} tools", s.tools.len()),
                        McpStatus::Failed => {
                            format!(
                                "failed: {}",
                                s.reason.as_deref().unwrap_or("reason unknown")
                            )
                        }
                        McpStatus::Disabled => "disabled".to_string(),
                        McpStatus::NeedsApproval => {
                            format!("waiting for approval: yaca mcp --approve {}", s.name)
                        }
                        McpStatus::NeedsLogin => {
                            format!("login needed: yaca mcp --login {}", s.name)
                        }
                        McpStatus::LoggingIn => "logging in".to_string(),
                    };
                    format!("  {} · {status_text}", s.name)
                })
                .collect();
            format!("\n\x1b[2mMCP:\n{}\x1b[0m", lines.join("\n"))
        }
        AgentEvent::ProcessesUpdated { processes } => {
            let lines: Vec<String> = processes
                .iter()
                .map(|p| format!("  {} {} · {}", p.id, p.command, state_text(&p.state)))
                .collect();
            format!("\n\x1b[2mProcesses:\n{}\x1b[0m", lines.join("\n"))
        }
        // §5.8. The id is printed because the CLI has no panel to click: it is
        // the only way to name a point when driving the core by hand.
        AgentEvent::CheckpointCreating { reason, .. } => format!(
            "\n\x1b[2mCreating checkpoint · {}\x1b[0m",
            checkpoint_reason(reason)
        ),
        AgentEvent::CheckpointCreationFinished { .. } => {
            "\n\x1b[2mCheckpoint creation finished\x1b[0m".into()
        }
        AgentEvent::CheckpointCreated { checkpoint } => format!(
            "\n\x1b[2m── ● {} · {}\x1b[0m",
            checkpoint.id,
            checkpoint_reason(&checkpoint.reason)
        ),
        AgentEvent::CheckpointRestored { files, .. } => {
            format!("\n\x1b[32mRolled back · {files} file(s)\x1b[0m")
        }
        // §5.11. The summary is printed whole: this is the one place it can be
        // read before the next turn, and reading it is the point.
        AgentEvent::ContextCompacted { summary, freed } => format!(
            "\n\x1b[2m── history compacted · freed ~{}k tokens ──\x1b[0m\n{summary}\n",
            freed / 1000
        ),
        AgentEvent::SummaryEdited { summary } => {
            format!("\n\x1b[2m── summary rewritten ──\x1b[0m\n{summary}\n")
        }
        AgentEvent::ProcessOutputReset { text, .. } => format!("\x1b[2m{text}\x1b[0m"),
        AgentEvent::ProcessOutput { chunk, .. } => format!("\x1b[2m{chunk}\x1b[0m"),
        AgentEvent::UsageUpdated { usage } => format!(
            "\n\x1b[2m{}k/{}k · ${:.4}\x1b[0m",
            usage.context_used / 1000,
            usage.context_max / 1000,
            usage.cost_usd
        ),
        AgentEvent::TurnCancelled { .. } => "\n\x1b[2mStopped\x1b[0m".into(),
        _ => return None,
    })
}

fn state_text(state: &ProcessState) -> String {
    match state {
        ProcessState::Running => "running".into(),
        ProcessState::Exited { code: Some(code) } => format!("code {code}"),
        ProcessState::Exited { code: None } => "killed by signal".into(),
        ProcessState::Stopped => "stopped".into(),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn every_subcommand_is_guarded_against_being_sent_as_a_prompt() {
        for sub in Args::command().get_subcommands() {
            let name = sub.get_name();
            assert!(
                sessions::is_command_name(name),
                "subcommand `{name}` is missing from sessions::NAMES"
            );
        }
    }
}
