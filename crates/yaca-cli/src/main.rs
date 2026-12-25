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
use tokio::sync::broadcast::error::RecvError;
use yaca_core::event::{AgentEvent, StopReason};
use yaca_core::id::SessionId;
use yaca_core::mcp::McpStatus;
use yaca_core::process::ProcessState;
use yaca_core::{Command, Effort, Mode, PermissionAnswer};

use session_config::{session_config, Choice, ComputerUseFlags};

mod chatgpt;
mod lsp;
mod mcp;
mod plugins;
mod sandbox;
mod serve;
mod session_config;
mod sessions;
mod skills;
mod update;
mod verify;

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Sign in with a ChatGPT subscription (OAuth 2.0 + PKCE) and manage profiles.
    Chatgpt {
        #[command(subcommand)]
        action: chatgpt::Action,
    },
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

    /// List, install (`npx skills add`-style), update, remove, or search skills.
    Skills {
        #[command(subcommand)]
        action: Option<skills::Action>,
    },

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

    /// Ask GitHub whether a newer Yaca release exists for this build's
    /// channel, and print it with its changelog. Nothing is installed.
    CheckUpdate,

    /// Inspect, approve, audit, or manage the OS sandbox and WFP network broker.
    Sandbox {
        #[command(subcommand)]
        action: sandbox::Action,
    },

    /// Launch Yaca Verify runtime verification against the project.
    Verify(verify::Options),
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
    /// Without it, the project's `.yaca/settings.json` decides, then the core's default.
    #[arg(long)]
    mode: Option<String>,

    /// What to do with permission requests: deny | allow.
    ///
    /// Nobody can be asked in a single run, and the request has no timeout
    /// (§5.7) — without this the CLI would hang on the very first question.
    #[arg(long, default_value = "deny")]
    permissions: String,

    /// auto | none | minimal | low | medium | high | extra | max
    #[arg(short, long)]
    effort: Option<String>,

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

    /// Run shell commands inside an OS sandbox (Windows AppContainer + Job
    /// Objects, `bwrap` on Linux, `sandbox-exec` on macOS).
    #[arg(long)]
    sandbox: bool,

    /// Network mode for sandboxed commands: `offline` (zero-UAC default) or
    /// `allowlist-proxy` (requires `yaca-net-broker` on Windows).
    #[arg(long, value_name = "MODE", default_value = "offline")]
    sandbox_network: String,

    /// Approve `.yaca/sandbox.toml` via TOFU SHA-256 for this project.
    #[arg(long)]
    trust_sandbox: bool,

    #[command(flatten)]
    computer_use: ComputerUseFlags,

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

    /// Disable local keyless web search (`WebSearch`).
    #[arg(long)]
    no_web_search: bool,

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

    /// Path to a JSON task contract file (`goal`, `scope`, `never`, `checks`, `criteria`).
    #[arg(long, value_name = "FILE")]
    contract: Option<PathBuf>,

    /// Task contract goal (combines with or overrides `--contract`).
    #[arg(long, value_name = "TEXT")]
    goal: Option<String>,

    /// Allowed write-scope glob pattern for this task (repeatable, e.g. `src/api/**`).
    #[arg(long = "scope", value_name = "GLOB")]
    scope: Vec<String>,

    /// Forbidden write glob pattern for this task (repeatable, e.g. `db/**`).
    #[arg(long = "never", value_name = "GLOB")]
    never: Vec<String>,

    /// Shell verification command (`done_when`) that must exit 0 before the turn finishes (repeatable).
    #[arg(long = "done-when", value_name = "CMD")]
    done_when: Vec<String>,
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
        Some(Cmd::Chatgpt { action }) => return chatgpt::run(action).await,
        Some(Cmd::Lsp { action }) => return lsp::run(&args.project, action).await,
        Some(Cmd::Session(cmd)) => return sessions::run(&args.project, cmd),
        Some(Cmd::Mcp {
            approve,
            login,
            logout,
        }) => return mcp::run(&args.project, approve, login, logout).await,
        Some(Cmd::Skills { action }) => return skills::run(&args.project, action),
        Some(Cmd::Plugins {
            action,
            enable,
            disable,
        }) => return plugins::run(&args.project, action, enable, disable),
        Some(Cmd::Serve(options)) => return serve::run(&args.project, options).await,
        Some(Cmd::CheckUpdate) => return update::run().await,
        Some(Cmd::Sandbox { action }) => return sandbox::run(&args.project, action),
        Some(Cmd::Verify(options)) => return verify::run(&args.project, options).await,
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

    let mut contract: Option<yaca_core::TaskContract> = match &args.contract {
        Some(path) => {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read contract file {}", path.display()))?;
            let parsed: yaca_core::TaskContract = serde_json::from_str(&raw)
                .with_context(|| format!("invalid contract JSON in {}", path.display()))?;
            Some(parsed)
        }
        None => None,
    };
    if args.goal.is_some()
        || !args.scope.is_empty()
        || !args.never.is_empty()
        || !args.done_when.is_empty()
    {
        let c = contract.get_or_insert_with(Default::default);
        if let Some(goal) = args.goal {
            c.goal = goal;
        }
        c.scope.extend(args.scope);
        c.never.extend(args.never);
        c.checks
            .extend(args.done_when.into_iter().map(|command| yaca_core::ContractCheck {
                command,
                cwd: None,
                timeout_secs: None,
            }));
    }
    if let Some(c) = contract.take() {
        let compiled = c.compile().map_err(|why| anyhow::anyhow!("{why}"))?;
        contract = Some(compiled.contract().clone());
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
            mode: args.mode.as_deref().map(parse_mode).transpose()?,
            effort: args.effort.as_deref().map(parse_effort).transpose()?,
            resume: args.resume.map(SessionId::from),
            journal,
            isolate: args.isolate,
            additional_roots: args.add_dir,
            lsp_registry: None,
            auto_compact: !args.no_auto_compact,
            sandbox: args.sandbox,
            sandbox_network: parse_sandbox_network(&args.sandbox_network)?,
            computer_use: args.computer_use.resolve()?,
            budget,
            contract,
            checkpoints: !args.no_checkpoints,
            keep_background_processes: args.keep_background,
            headless: true,
            no_lsp: args.no_lsp,
            no_bundled_skills: args.no_bundled_skills,
            web_search: !args.no_web_search,
        },
    )?;

    let handle = yaca_core::spawn(config, provider)?;
    let mut events = handle.subscribe();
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
    if handle.state().sandbox_trust_pending.is_some() {
        if args.trust_sandbox {
            handle.send(Command::ApproveSandboxManifest).await?;
        } else {
            eprintln!(
                "warning: .yaca/sandbox.toml is untrusted; pass --trust-sandbox or run 'yaca sandbox approve'"
            );
        }
    }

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
    let mut in_inline = false;
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(RecvError::Lagged(n)) => {
                tracing::warn!(dropped = n, "CLI event stream lagged");
                if !handle.state().busy {
                    if in_inline {
                        writeln!(out)?;
                        out.flush()?;
                    }
                    return Ok(());
                }
                continue;
            }
            Err(RecvError::Closed) => bail!("event stream closed before the turn finished"),
        };
        if args.jsonl {
            serde_json::to_writer(&mut out, &event)?;
            out.write_all(b"\n")?;
            out.flush()?;
        } else if let Some(rendered) = human(&event) {
            match rendered {
                HumanOutput::Inline(text) => {
                    write!(out, "{text}")?;
                    in_inline = true;
                }
                HumanOutput::Line(line) => {
                    if in_inline {
                        writeln!(out)?;
                        in_inline = false;
                    }
                    writeln!(out, "{line}")?;
                }
            }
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
        "auto" => Effort::Auto,
        "none" => Effort::None,
        "minimal" => Effort::Minimal,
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

enum HumanOutput {
    Inline(String),
    Line(String),
}

/// The human-readable form. Deliberately rough: this is not the feed, just a
/// window on the stream.
fn human(event: &AgentEvent) -> Option<HumanOutput> {
    Some(match event {
        AgentEvent::TextDelta { text, .. } => return Some(HumanOutput::Inline(text.clone())),
        AgentEvent::RouteDecided {
            route,
            provider,
            model,
            ..
        } => HumanOutput::Line(format!(
            "\x1b[2mRoute: {} → {provider}/{model}\x1b[0m",
            route.as_deref().unwrap_or("default")
        )),
        AgentEvent::ThinkingDelta { text, .. } => {
            return Some(HumanOutput::Inline(format!("\x1b[2m{text}\x1b[0m")));
        }
        AgentEvent::ToolCallStarted {
            tool,
            description,
            target,
            ..
        } => HumanOutput::Line(if tool == "WebSearch" && description.is_none() {
            let q = target.as_deref().unwrap_or("");
            format!("\n\x1b[33m● Searching web:\x1b[0m \x1b[2m\"{q}\"...\x1b[0m")
        } else if tool == "WebFetch" && description.is_none() {
            let url = target.as_deref().unwrap_or("");
            format!("\n\x1b[33m● Reading URL:\x1b[0m \x1b[2m{url}\x1b[0m")
        } else {
            let label = description.clone().unwrap_or_else(|| tool.clone());
            let target_text = target.as_deref().unwrap_or("");
            format!("\n\x1b[33m● {label}\x1b[0m \x1b[2m{target_text}\x1b[0m")
        }),
        // Tool output as it arrives — the very point of command streaming:
        // without this branch the CLI would show the agent's work after the
        // tool finished, turning a progress stream into a dump.
        AgentEvent::ToolCallProgress { chunk, .. } => {
            return Some(HumanOutput::Inline(format!("\x1b[2m{chunk}\x1b[0m")));
        }
        AgentEvent::ToolCallFinished { meta, .. } => HumanOutput::Line(if let Some(items) = meta.items {
            format!(
                "\x1b[2m  {items} items · {} lines · {} ms\x1b[0m",
                meta.lines, meta.duration_ms
            )
        } else {
            format!(
                "\x1b[2m  {} lines · {} ms\x1b[0m",
                meta.lines, meta.duration_ms
            )
        }),
        AgentEvent::ToolCallFailed { message, .. } => {
            HumanOutput::Line(format!("\x1b[31m  ✕ {message}\x1b[0m"))
        }
        AgentEvent::ToolCallRejected { reason, .. } => {
            HumanOutput::Line(format!("\x1b[33m  ⊘ {reason}\x1b[0m"))
        }
        AgentEvent::ToolCallDenied {
            reason, stopped, ..
        } => {
            if *stopped {
                HumanOutput::Line("\x1b[2m  ⊘ Stopped\x1b[0m".into())
            } else {
                let why = reason.as_deref().unwrap_or("no reason");
                HumanOutput::Line(format!("\x1b[31m  ⊘ Denied by you: {why}\x1b[0m"))
            }
        }
        AgentEvent::PermissionRequested { request } => HumanOutput::Line(format!(
            "\n\x1b[33m? {:?} · {} ({} of {})\x1b[0m\n  \x1b[2m{}\x1b[0m",
            request.kind, request.target, request.position, request.total, request.detail
        )),
        AgentEvent::QuestionAsked { request } => {
            let options: Vec<String> = request
                .options
                .iter()
                .enumerate()
                .map(|(i, o)| format!("  {}. {}", i + 1, o.label))
                .collect();
            HumanOutput::Line(format!(
                "\n\x1b[33m? {}\x1b[0m\n\x1b[2m{}\x1b[0m",
                request.question,
                options.join("\n")
            ))
        }
        AgentEvent::ElicitationRequested { request } => HumanOutput::Line(format!(
            "\n\x1b[33m? MCP {} elicitation: {}\x1b[0m",
            request.server, request.message
        )),
        AgentEvent::RetryScheduled {
            attempt,
            of,
            delay_ms,
            ..
        } => HumanOutput::Line(format!(
            "\x1b[2mRetry in {} s · attempt {attempt} of {of}\x1b[0m",
            delay_ms / 1000
        )),
        AgentEvent::Error { code, message, .. } => {
            HumanOutput::Line(format!("\x1b[31mError {code}: {message}\x1b[0m"))
        }
        AgentEvent::HookReported {
            plugin,
            event,
            text,
            ..
        } => HumanOutput::Line(format!("\x1b[2mHook {plugin} ({event}): {text}\x1b[0m")),
        AgentEvent::TitleSet { title } => {
            HumanOutput::Line(format!("\x1b[2mTitle: {title}\x1b[0m"))
        }
        AgentEvent::TodosUpdated { items } => {
            HumanOutput::Line(format!("\x1b[2mTodos: {} item(s)\x1b[0m", items.len()))
        }
        AgentEvent::SubagentTextDelta { text, .. } => {
            return Some(HumanOutput::Inline(format!("\x1b[2m{text}\x1b[0m")));
        }
        AgentEvent::SubagentThinkingDelta { text, .. } => {
            return Some(HumanOutput::Inline(format!("\x1b[2m{text}\x1b[0m")));
        }
        AgentEvent::SubagentMessage { text, .. } => {
            HumanOutput::Line(format!("\n\x1b[2m[subagent] {text}\x1b[0m"))
        }
        AgentEvent::PlanProposed { plan, contract } => {
            let mut out = format!("\n--- plan ---\n{plan}\n");
            if let Some(c) = contract {
                out.push_str(&format!(
                    "\n--- proposed contract ---\n{}\n",
                    yaca_core::contract::format_summary(c)
                ));
            }
            HumanOutput::Line(out)
        }
        AgentEvent::ContractUpdated { contract } => HumanOutput::Line(match contract {
            None => "\x1b[2mContract cleared\x1b[0m".to_string(),
            Some(state) => {
                let mut lines = vec![format!(
                    "\x1b[2mContract: {}\x1b[0m",
                    if state.contract.goal.is_empty() {
                        "active"
                    } else {
                        state.contract.goal.as_str()
                    }
                )];
                for r in &state.results {
                    let mark = match r.status {
                        yaca_core::ContractCheckStatus::Pending => "○",
                        yaca_core::ContractCheckStatus::Running => "●",
                        yaca_core::ContractCheckStatus::Passed => "✓",
                        yaca_core::ContractCheckStatus::Failed
                        | yaca_core::ContractCheckStatus::TimedOut
                        | yaca_core::ContractCheckStatus::Broken => "✕",
                    };
                    lines.push(format!("  {mark} {}", r.command));
                }
                lines.join("\n")
            }
        }),
        AgentEvent::TextShown { path, text, .. } => {
            HumanOutput::Line(format!("\n--- {path} ---\n{text}\n"))
        }
        AgentEvent::FileSent { file } => {
            let path = file.display_path.as_deref().unwrap_or(&file.name);
            let origin = match file.origin {
                Some(yaca_core::sent::FileOrigin::Temp) => " · temp",
                Some(yaca_core::sent::FileOrigin::External) => " · external",
                _ => "",
            };
            let exec = if file.is_executable == Some(true) {
                " · executable"
            } else {
                ""
            };
            HumanOutput::Line(format!(
                "\n[file] {} · {} · {} bytes{origin}{exec}\n",
                file.title, path, file.size
            ))
        }
        AgentEvent::FileChanged { fact, .. } => HumanOutput::Line(format!(
            "\x1b[2m  {} +{} −{}\x1b[0m",
            fact.path, fact.added, fact.removed
        )),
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
            HumanOutput::Line(format!("\n\x1b[2mMCP:\n{}\x1b[0m", lines.join("\n")))
        }
        AgentEvent::ProcessesUpdated { processes } => {
            let lines: Vec<String> = processes
                .iter()
                .map(|p| format!("  {} {} · {}", p.id, p.command, state_text(&p.state)))
                .collect();
            HumanOutput::Line(format!("\n\x1b[2mProcesses:\n{}\x1b[0m", lines.join("\n")))
        }
        // §5.8. The id is printed because the CLI has no panel to click: it is
        // the only way to name a point when driving the core by hand.
        AgentEvent::CheckpointCreating { reason, .. } => HumanOutput::Line(format!(
            "\n\x1b[2mCreating checkpoint · {}\x1b[0m",
            checkpoint_reason(reason)
        )),
        AgentEvent::CheckpointCreationFinished { .. } => {
            HumanOutput::Line("\n\x1b[2mCheckpoint creation finished\x1b[0m".into())
        }
        AgentEvent::CheckpointCreated { checkpoint } => HumanOutput::Line(format!(
            "\n\x1b[2m── ● {} · {}\x1b[0m",
            checkpoint.id,
            checkpoint_reason(&checkpoint.reason)
        )),
        AgentEvent::CheckpointRestored { files, .. } => {
            HumanOutput::Line(format!("\n\x1b[32mRolled back · {files} file(s)\x1b[0m"))
        }
        // §5.11. The summary is printed whole: this is the one place it can be
        // read before the next turn, and reading it is the point.
        AgentEvent::ContextCompacted { summary, freed } => HumanOutput::Line(format!(
            "\n\x1b[2m── history compacted · freed ~{}k tokens ──\x1b[0m\n{summary}\n",
            freed / 1000
        )),
        AgentEvent::SummaryEdited { summary } => {
            HumanOutput::Line(format!("\n\x1b[2m── summary rewritten ──\x1b[0m\n{summary}\n"))
        }
        AgentEvent::ContextBudgetReached {
            used_tokens,
            limit_tokens,
        } => HumanOutput::Line(format!(
            "\n\x1b[2m── context budget reached ({used_tokens}/{limit_tokens} tokens) · generating final answer ──\x1b[0m"
        )),
        AgentEvent::ProcessOutputReset { text, .. } => {
            HumanOutput::Line(format!("\x1b[2m{text}\x1b[0m"))
        }
        AgentEvent::ProcessOutput { chunk, .. } => {
            return Some(HumanOutput::Inline(format!("\x1b[2m{chunk}\x1b[0m")));
        }
        AgentEvent::UsageUpdated { usage } => HumanOutput::Line(format!(
            "\n\x1b[2m{}k/{}k · ${:.4}\x1b[0m",
            usage.context_used / 1000,
            usage.context_max / 1000,
            usage.cost_usd
        )),
        AgentEvent::TurnCancelled { .. } => HumanOutput::Line("\n\x1b[2mStopped\x1b[0m".into()),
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

fn parse_sandbox_network(s: &str) -> Result<yaca_core::NetworkMode> {
    match s {
        "offline" => Ok(yaca_core::NetworkMode::Offline),
        "allowlist-proxy" => Ok(yaca_core::NetworkMode::AllowlistProxy),
        other => bail!("unknown sandbox network mode: {other} (expected offline or allowlist-proxy)"),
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

    #[test]
    fn computer_use_mode_flags_parse_and_resolve() {
        let parsed = Args::try_parse_from([
            "yaca",
            "--computer-use-mode",
            "cua-driver",
            "--cua-driver-path",
            "/opt/bin/cua-driver",
            "--cua-no-overlay",
            "--cua-extra-tools",
            "open calculator",
        ])
        .unwrap();
        let choice = parsed.computer_use.resolve().unwrap();
        assert!(choice.enabled);
        assert_eq!(choice.mode, yaca_core::ComputerUseMode::CuaDriver);
        assert_eq!(
            choice.cua_driver.binary_path.as_deref(),
            Some("/opt/bin/cua-driver")
        );
        assert!(!choice.cua_driver.overlay);
        assert!(choice.cua_driver.extra_tools);

        // Passing a `--cua-*` flag implies `cua-driver` mode instead of silently no-oping.
        let implied = Args::try_parse_from(["yaca", "--cua-no-overlay", "hello"]).unwrap();
        let implied_choice = implied.computer_use.resolve().unwrap();
        assert!(implied_choice.enabled);
        assert_eq!(implied_choice.mode, yaca_core::ComputerUseMode::CuaDriver);
        assert!(!implied_choice.cua_driver.overlay);

        // Combining `--computer-use-mode native` with `--cua-*` flags is rejected.
        let conflict = Args::try_parse_from([
            "yaca",
            "--computer-use-mode",
            "native",
            "--cua-extra-tools",
            "hello",
        ])
        .unwrap();
        assert!(conflict.computer_use.resolve().is_err());

        // Whitespace-only `--cua-driver-path` normalizes to `None`.
        let blank_path = Args::try_parse_from([
            "yaca",
            "--computer-use-mode",
            "cua-driver",
            "--cua-driver-path",
            "   ",
            "hello",
        ])
        .unwrap();
        assert!(blank_path.computer_use.resolve().unwrap().cua_driver.binary_path.is_none());

        // Plain `--computer-use` enables Native mode; invalid mode is rejected at parse time.
        let native_only = Args::try_parse_from(["yaca", "--computer-use", "hello"]).unwrap();
        let native_choice = native_only.computer_use.resolve().unwrap();
        assert!(native_choice.enabled);
        assert_eq!(native_choice.mode, yaca_core::ComputerUseMode::Native);
        assert!(Args::try_parse_from(["yaca", "--computer-use-mode", "bogus", "hello"]).is_err());

        let default_parsed = Args::try_parse_from(["yaca", "hello"]).unwrap();
        let default_choice = default_parsed.computer_use.resolve().unwrap();
        assert!(!default_choice.enabled);
        assert_eq!(default_choice.mode, yaca_core::ComputerUseMode::Native);
        assert!(default_choice.cua_driver.overlay);
        assert!(!default_choice.cua_driver.extra_tools);
    }
}
