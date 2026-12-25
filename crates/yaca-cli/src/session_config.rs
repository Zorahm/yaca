//! The configuration a chat starts with, as the CLI builds it.
//!
//! A one-shot run and `yaca serve` both start chats here, so a chat started from
//! a phone and one started from a terminal get the same project settings, the
//! same servers and skills, and the same provider rules. The window builds its
//! own in `apps/desktop/src-tauri`, in the same order. The order below matters: a recorded
//! chat's model is taken before the caller's choice is laid over it, and the
//! journal has to exist before a chat can be resumed from it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use yaca_core::id::SessionId;
use yaca_core::provider::registry::{self, Providers};
use yaca_core::provider::{self, Provider};
use yaca_core::router::{self, ROUTER_ID};
use yaca_core::secrets;
use yaca_core::{ComputerUseMode, CuaDriverConfig, Effort, Mode, SessionConfig};

/// Resolved Computer Use flags shared between one-shot `yaca` and `yaca serve`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComputerUseChoice {
    pub enabled: bool,
    pub mode: ComputerUseMode,
    pub cua_driver: CuaDriverConfig,
}

/// CLI flags configuring Computer Use mode and `cua-driver` options.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct ComputerUseFlags {
    /// Enable OS-level Computer Use tools (screenshots, accessibility tree,
    /// mouse/keyboard emulation, and window management).
    #[arg(long)]
    pub computer_use: bool,

    /// Computer Use backend: `native` (built-in) or `cua-driver` (CUA Driver MCP server).
    /// Implies `--computer-use`.
    #[arg(long, value_name = "MODE")]
    pub computer_use_mode: Option<ComputerUseMode>,

    /// Explicit path to the `cua-driver` executable when using `--computer-use-mode cua-driver`.
    #[arg(long, value_name = "PATH")]
    pub cua_driver_path: Option<String>,

    /// Disable `cua-driver`'s synthetic agent cursor overlay (`--no-overlay`).
    #[arg(long)]
    pub cua_no_overlay: bool,

    /// Enable extended `cua-driver` MCP tools (`CUA_DRIVER_EXTRA_TOOLS=1`).
    #[arg(long)]
    pub cua_extra_tools: bool,
}

impl ComputerUseFlags {
    pub fn resolve(&self) -> Result<ComputerUseChoice> {
        let binary_path = self
            .cua_driver_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        let has_cua_flags = binary_path.is_some() || self.cua_no_overlay || self.cua_extra_tools;
        if has_cua_flags && self.computer_use_mode == Some(ComputerUseMode::Native) {
            anyhow::bail!(
                "--cua-driver-path, --cua-no-overlay, and --cua-extra-tools require --computer-use-mode cua-driver"
            );
        }
        let mode = match self.computer_use_mode {
            Some(mode) => mode,
            None if has_cua_flags => ComputerUseMode::CuaDriver,
            None => ComputerUseMode::Native,
        };
        let enabled = self.computer_use || self.computer_use_mode.is_some() || has_cua_flags;
        Ok(ComputerUseChoice {
            enabled,
            mode,
            cua_driver: CuaDriverConfig {
                binary_path,
                overlay: !self.cua_no_overlay,
                extra_tools: self.cua_extra_tools,
            },
        })
    }
}

/// What the caller chooses on top of the project's settings. A field left at its
/// empty value leaves the project, or the recorded chat, in charge.
pub struct Choice {
    /// Provider and model, replaced together. Both empty: the project's
    /// settings decide, or the model of a recorded chat when `resume` is set.
    pub provider: String,
    pub model: String,
    /// `None` keeps the project's mode.
    pub mode: Option<Mode>,
    /// `None` keeps the project's effort.
    pub effort: Option<Effort>,
    /// A recorded chat to continue. Needs `journal`, which is set for it.
    pub resume: Option<SessionId>,
    /// Record the chat in the chats folder the window reads. Off, nothing is kept.
    pub journal: bool,
    pub isolate: bool,
    pub additional_roots: Vec<PathBuf>,
    /// Shared LSP registry across chats in long-lived hosts (`yaca serve`);
    /// `None` creates a fresh one for a one-shot run.
    pub lsp_registry: Option<Arc<yaca_core::lsp::runtime::Registry>>,
    /// Disable automatic context compaction when `false`.
    pub auto_compact: bool,
    /// Enable OS-level process sandboxing for shell commands.
    pub sandbox: bool,
    /// Network mode for sandboxed shell commands.
    pub sandbox_network: yaca_core::NetworkMode,
    /// Computer Use enablement, backend mode, and `cua-driver` configuration.
    pub computer_use: ComputerUseChoice,
    /// Optional CLI budget override (`--max-cost`, `--max-tokens`).
    pub budget: Option<yaca_core::settings::BudgetSettings>,
    /// Optional initial task contract (`--contract`, `--scope`, `--never`, `--done-when`).
    pub contract: Option<yaca_core::TaskContract>,
    /// Whether shadow checkpoints are enabled for this session.
    pub checkpoints: bool,
    /// Whether running background processes should outlive session drop.
    pub keep_background_processes: bool,
    /// Whether the session is a non-interactive one-shot CLI run.
    pub headless: bool,
    /// Skip language server discovery and startup when `true`.
    pub no_lsp: bool,
    /// Skip installing bundled document skills into the user skills directory.
    pub no_bundled_skills: bool,
    /// Enable local keyless web search (`WebSearch`).
    pub web_search: bool,
}

/// The config and the provider a chat in `project` starts with. The error is
/// English text for the person: an unknown provider, a setting that cannot be read.
pub fn session_config(
    project: &Path,
    choose: Choice,
) -> Result<(SessionConfig, Arc<dyn Provider>)> {
    // The same `providers.json` the window reads: a gateway configured there
    // must answer from the CLI too, or the core cannot be run without the
    // interface.
    let config_dir = registry::config_dir()?;
    let providers = Providers::load(&config_dir)?;
    let mut config = SessionConfig::open(project)?;
    // The human's own MCP servers, from the same directory and for the same
    // reason as the providers: a server set up in the window must be there
    // from the CLI too.
    config.mcp_servers = yaca_core::mcp::config::load_global(&config_dir)?;
    if !choose.no_lsp {
        config.lsp_registry = Some(choose.lsp_registry.unwrap_or_else(|| {
            std::sync::Arc::new(yaca_core::lsp::runtime::Registry::new(config_dir.clone()))
        }));
    }
    config.user_skills = yaca_core::skills::user_dirs(&config_dir);
    // The office skills Yaca ships with, into the human's own folder. A
    // folder that cannot be written is not a reason to refuse the chat: the
    // session works, only without the Word, Excel and PowerPoint guides.
    if !choose.no_bundled_skills {
        if let Some(skills) = config.user_skills.first() {
            if let Err(why) = yaca_core::skills::bundled::install(skills) {
                eprintln!("warning: {why}");
            }
        }
    }
    config.user_agents = yaca_core::agents::user_dirs(&config_dir);
    config.plugins = yaca_core::plugin::PluginSources::standard(&config_dir)
        .with_project(Some(project.to_path_buf()))
        .load()
        .enabled();
    config.mcp_approvals = Some(config_dir.clone());
    config.project_approvals = Some(config_dir.clone());
    config.auto_compact = choose.auto_compact;
    config.checkpoints = choose.checkpoints;
    config.keep_background_processes = choose.keep_background_processes;
    config.headless = choose.headless;
    config.sandbox = choose.sandbox;
    config.sandbox_network = choose.sandbox_network;
    config.computer_use = choose.computer_use.enabled;
    config.computer_use_mode = choose.computer_use.mode;
    config.cua_driver = choose.computer_use.cua_driver;
    config.web_search_enabled = choose.web_search;
    config.budget = choose.budget;
    config.contract = choose.contract;
    // The window's chats folder, so that a session recorded here is listed
    // there, and one held there can be resumed here.
    if choose.journal || choose.resume.is_some() {
        config.journal = Some(yaca_core::store::chats_dir()?);
    }
    if let Some(id) = choose.resume {
        config.resume_session(id);
    }
    config.isolate = choose.isolate;
    config.additional_roots = choose.additional_roots;
    // Flags over the project's settings and the resumed session, the pair
    // replaced together — the same rule the window applies, from the same place.
    config.choose_model(choose.provider, choose.model);
    if let Some(mode) = choose.mode {
        config.mode = mode;
    }
    if let Some(effort) = choose.effort {
        config.effort = effort;
    }
    // The small model the `Decision` tool and Auto reviewer ask, configured
    // via `decision.json`, `routing.json`, or the Decision provider preset.
    config.decision_config = yaca_core::decision::load(&config_dir)?;
    config.decision = router::attach::decision_setup(&config_dir, &providers);
    config.decision_pricing = config
        .decision
        .as_ref()
        .and_then(|setup| router::attach::setup_pricing(&providers, setup));
    config.verify_settings = yaca_core::runtime_verify::settings::load(&config_dir)?;
    let provider = if config.provider == ROUTER_ID {
        router::attach::attach(&config_dir, &providers, &mut config)?
    } else {
        resolve_provider(&providers, &mut config)?
    };
    let provider = provider::fallback::attach(&config_dir, &providers, &mut config, provider);
    Ok((config, provider))
}

/// Chooses the provider from `providers.json` and sets the provider, model and
/// model list on `config` to match. The key is read here, because only the
/// provider knows whether it needs one.
fn resolve_provider(
    providers: &Providers,
    config: &mut SessionConfig,
) -> Result<Arc<dyn Provider>> {
    let (spec, model) = providers.resolve(&config.provider, &config.model)?;
    let spec = spec.clone();

    // Keychain first, environment second (§10). No key is not an error: the
    // request goes without it, and a server that wants one refuses with a
    // message naming the key. The source is reported on stderr, where it
    // cannot be mistaken for part of the `--jsonl` stream.
    let key = spec
        .needs_key()
        .then(|| secrets::api_key(&spec.id))
        .and_then(|(key, source)| {
            tracing::debug!(?source, provider = %spec.id, "provider key");
            key
        });

    config.provider = spec.id.clone();
    config.model = model;
    config.models = spec.models.clone();
    Ok(provider::build_with_key(spec, key))
}
