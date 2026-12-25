//! Session: commands in, event stream out.
//!
//! Built from two tasks, and this is not decoration. The dispatcher reads commands
//! and must answer instantly — otherwise `Esc` does not stop the agent while
//! the agent is busy. The worker runs the turn and owns the history alone, so
//! the history is not handed to anyone under a mutex.
//!
//! Cut along the seams of the loop itself: here are the session's layout and the dispatcher, in
//! [`turn`] — the agent's turn from message to stop, in [`calls`] — running
//! tools, in [`asking`] — the permission question before them, in [`checkpoints`] — working-tree snapshots
//! and rollback, in [`compaction`] — history compaction during the work, in [`inbox`] —
//! the worker's queue and the messages that merge into the running turn (§7.4), in
//! [`subagent`] — the conversation that the `Task` tool holds inside a turn, in
//! [`background`] — the subagents the agent does not wait for. Messages
//! not yet merged into a turn live in [`queue`]: cancelling and merging are the same
//! record under one lock.

pub mod accumulator;
mod asking;
mod background;
pub mod binding;
mod budget;
mod calls;
mod changeset;
mod checkpoints;
pub mod compact;
mod compaction;
pub mod contract;
mod environment;
mod guard;
mod inbox;
pub mod log;
mod mentions;
mod plugin_hooks;
mod preview;
pub mod prompt;
pub mod questions;
mod queue;
pub(crate) mod retry;
pub mod subagent;
pub mod todos;
mod turn;
mod verify_loop;
mod vision;
mod window;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

use crate::change::ChangeSet;
use crate::checkpoint::Checkpoints;
use crate::command::Command;
use crate::error::CoreError;
use crate::event::{AgentEvent, EventSink, SessionState};
use crate::id::{QueuedId, RequestId, SessionId};
use crate::intent::{Effort, Mode};
use crate::lsp::{Lsp, LspServerSettings, LspServerSummary};
use crate::mcp::{Mcp, McpServerSettings, McpServerSummary};
use crate::pending::Pending;
use crate::permission::broker::Broker;
use crate::permission::policy::Policy;
use crate::permission::PermissionAnswer;
use crate::process::shell::{Shell, ShellChoice};
use crate::process::Processes;
use crate::provider::registry::ANTHROPIC_ID;
use crate::provider::Provider;
use crate::question::{QuestionReply, QuestionRequest};
use crate::settings::Settings;
use crate::store::{Recorder, SessionMeta, SessionStore};
use crate::tool::ToolRegistry;
use crate::usage::{catalog, ModelInfo, Pricing, UsageMeter, DEFAULT_MODEL};
use crate::workspace::Workspace;
use subagent::Ledger;

/// What the worker is asked to do. More than "another message" since §5.11:
/// compaction owns the history, and the history belongs to the worker alone.
pub(crate) enum Job {
    /// A message waiting in [`queue::Queue`]: the job says where to look, and
    /// the queue hands the text over only if it has not been cancelled.
    Message { id: QueuedId },
    /// "Compact" (§5.11).
    Compact,
    /// The human rewrote the summary before continuing (§5.11).
    EditSummary { text: String },
    /// Start a Yaca Verify runtime verification loop inside this session.
    Verify { prompt: Option<String>, strict: bool },
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub root: PathBuf,
    /// Empty when the source of [`SessionConfig::model`] did not name one:
    /// then the model decides, see [`Providers::resolve`].
    ///
    /// [`Providers::resolve`]: crate::provider::registry::Providers::resolve
    pub provider: String,
    pub model: String,
    /// The provider's model this session talks to (§10).
    ///
    /// Not the global catalog: the context window and price are taken from here, while
    /// an arbitrary provider has its own. A model that is not in the list
    /// counts as unknown — free, with a conservative window.
    pub models: Vec<ModelInfo>,
    pub mode: Mode,
    pub effort: Effort,
    /// The chats folder the session is journaled into (`store::chats_dir` in
    /// the applications). `None`: nothing is written down. Application-level,
    /// like `mcp_approvals`: the core does not reach for the human's folders
    /// on its own, so a test journals into a folder of its own.
    pub journal: Option<PathBuf>,
    /// Continue an existing session instead of starting one (§9).
    ///
    /// The conversation comes back from `<id>.messages.jsonl` and the journals
    /// are appended to, so the session keeps its id, its title and its cost.
    /// Needs [`SessionConfig::journal`]: a session with nothing written down
    /// has nothing to come back to.
    pub resume: Option<SessionId>,
    /// Whether to respect `Disallow` from `robots.txt` when loading a page (§10).
    ///
    /// An application setting, so it arrives here rather than being read from
    /// `.yaca/settings.json`: a project does not decide how Yaca behaves on the network.
    /// The default is to respect it; `yaca-cli` gets it without knowing about
    /// window settings.
    pub respect_robots: bool,
    /// Summarize fetched pages.
    pub summarize_web_fetch: bool,
    /// Enable local keyless web search (`WebSearch`). Application-level switch;
    /// project `.yaca/settings.json` (`webSearch.enabled: false`) may also disable it.
    pub web_search_enabled: bool,
    /// Optional programmatic override for `WebSearchSettings` (merged under project settings).
    pub web_search: Option<crate::settings::WebSearchSettings>,
    /// Test-only local mock base URL for offline end-to-end `WebSearch` loop tests.
    #[cfg(test)]
    pub(crate) test_web_search_base: Option<String>,
    /// Ask the model to add Yaca's co-author trailer to commits it creates.
    /// Opt-in application preference, fixed for the lifetime of the session.
    pub co_author_commits: bool,
    /// Router model used for page summaries.
    pub web_fetch_model: Option<crate::tool::decision::DecisionSetup>,
    /// Pricing for the configured router summary model.
    pub web_fetch_pricing: Option<Pricing>,
    /// The small model the `Decision` tool asks. `None`: the tool is not
    /// offered, because one that could only refuse is a line in every request
    /// for nothing. Application-level, like the providers it is built from.
    pub decision: Option<crate::tool::decision::DecisionSetup>,
    /// Pricing of the Decision model.
    pub decision_pricing: Option<Pricing>,
    /// Application-level Decision model (System One) settings from `decision.json`.
    pub decision_config: crate::decision::DecisionConfig,
    /// Which shell commands run through (§10). The human's choice about the
    /// application, like the flag above, and settled for the whole session
    /// when it opens ([`Shell`]).
    pub shell: ShellChoice,
    /// Work in a git worktree of this chat's own, on its own branch
    /// (`isolation`), so that another chat of the project cannot change the
    /// tree under it or be rolled back by it.
    ///
    /// Off by default: the worktree starts from `HEAD` and leaves out what is
    /// uncommitted. Asking for it in a project that is not a repository, or has
    /// no commit, fails at start rather than falling back to the shared tree.
    /// A resumed chat that already has its worktree gets it whatever this says.
    pub isolate: bool,
    /// Further folders the session may work in, besides [`SessionConfig::root`]
    /// (`yaca --add-dir`). Their files are addressed by absolute path. The
    /// project's own `.yaca`, instructions and checkpoints stay with the root.
    ///
    /// Fixed for the session: a resumed session must be given the same set, or
    /// [`spawn`] refuses it.
    pub additional_roots: Vec<PathBuf>,
    /// The human's own MCP servers, the same for every project
    /// (`mcp::config`). Application-level, so it arrives here like the provider
    /// does: the caller reads `mcp.json` from the configuration directory. The
    /// project's servers are added to these by [`spawn`].
    pub mcp_servers: BTreeMap<String, McpServerSettings>,
    /// The configuration directory, as the place where approvals of servers
    /// from the project's `.mcp.json` are kept between sessions. `None`: an
    /// approval lasts for the session it was given in.
    pub mcp_approvals: Option<PathBuf>,
    /// The configuration directory where fingerprint approvals for executable
    /// `.yaca/settings.json` sections (`hooks`, `verify`, `permissions.rules`,
    /// `mcpServers`) are stored. `None` (default, used in unit tests) skips
    /// the approval gate; desktop and CLI always populate it.
    pub project_approvals: Option<PathBuf>,
    /// Whether automatic context compaction runs when the window nears full.
    /// Defaults to `true`; manual `Command::Compact` always works.
    pub auto_compact: bool,
    /// Initial permission bypass state (§8). Defaults to `false`; when enabled,
    /// ordinary permission prompts are skipped while invariants and standing
    /// refusals stay enforced.
    pub bypass: bool,
    /// Whether to maintain a shadow repository for rollback checkpoints (§5.8).
    /// Defaults to `true`. Disable for ephemeral/headless runs where writing
    /// `.yaca/shadow` into the project tree is undesirable.
    pub checkpoints: bool,
    /// When `true`, keep running background processes alive when the session is
    /// dropped (for headless container runs where daemons must outlive the CLI).
    /// Defaults to `false`.
    pub keep_background_processes: bool,
    /// Marks a non-interactive headless run (e.g. CLI/benchmarks) where no human
    /// is present to answer interactive loop-guard questions or re-prompt after
    /// an occasional silent turn. Defaults to `false`.
    pub headless: bool,
    /// Whether OS-level process sandboxing is enabled for shell commands.
    pub sandbox: bool,
    /// Network isolation mode when [`SessionConfig::sandbox`] is `true`.
    /// Defaults to `Offline` (Zero-UAC).
    pub sandbox_network: crate::process::sandbox::NetworkMode,
    /// Optional override for the host sandbox directory (`%LOCALAPPDATA%\Yaca\sandbox`
    /// or `$YACA_HOME/sandbox`). Primarily for isolated tests.
    pub sandbox_home: Option<PathBuf>,
    /// Whether OS-level Computer Use is enabled for this session. Application-level
    /// setting; off by default in `SessionConfig::new` so headless tests never
    /// touch the host desktop unless explicitly enabled.
    pub computer_use: bool,
    /// Which Computer Use backend is active when [`SessionConfig::computer_use`]
    /// is `true`: Yaca's built-in native backend (`Native`) or the external
    /// `cua-driver` stdio MCP server (`CuaDriver`).
    pub computer_use_mode: crate::computer::ComputerUseMode,
    /// Configuration for the `cua-driver` MCP server when
    /// [`SessionConfig::computer_use_mode`] is [`crate::computer::ComputerUseMode::CuaDriver`].
    pub cua_driver: crate::computer::CuaDriverConfig,
    /// Optional custom Computer Use backend (primarily for deterministic tests).
    /// When `None` and native `computer_use` is active, [`crate::computer::native_backend`] is used.
    pub computer_driver: Option<crate::computer::ComputerDriver>,
    /// Optional host observer receiving headless Computer Use telemetry
    /// (target window bounds, action coordinates, capture hooks, and physical Esc stop).
    pub computer_observer: Option<crate::computer::ComputerObserverHandle>,
    /// Optional hard spending/token caps overlaid on top of `.yaca/settings.json`.
    pub budget: Option<crate::settings::BudgetSettings>,
    /// Optional initial task contract (`goal`, `scope`, `never`, `checks`).
    pub contract: Option<crate::contract::TaskContract>,
    /// User-level Yaca Verify security settings (`<config_dir>/verify.json`).
    pub verify_settings: crate::runtime_verify::VerifyUserSettings,
    /// Optional non-interactive fallback when a remote DB URI is found in `.env`.
    pub verify_remote_db_default: Option<crate::runtime_verify::VerifyDbDecision>,
    /// The human's own language servers (`lsp::config`), on top of the
    /// built-in ones found on `PATH`. Application-level like `mcp_servers`:
    /// a project does not get to declare a program to be run.
    pub lsp_servers: BTreeMap<String, LspServerSettings>,
    /// Whether the built-in servers are looked for on `PATH`. Off, only the
    /// human's own `lsp_servers` exist. Off by default, so that what a session
    /// offers the model does not depend on what is installed on the machine
    /// the core happens to run on; the applications turn it on, like they
    /// fill `mcp_servers`.
    pub lsp_autodetect: bool,
    /// Application lifetime language servers; also keeps worktree roots separate.
    /// When present, reads global declarations itself instead of `lsp_servers`.
    pub lsp_registry: Option<Arc<crate::lsp::runtime::Registry>>,
    /// The human's own skill directories (`skills::user_dirs`), scanned after
    /// the project's. Application-level like `mcp_servers`: the applications
    /// fill it, and a test session sees only the project's skills.
    pub user_skills: Vec<PathBuf>,
    /// The human's own agent directories (`agents::user_dirs`), scanned after
    /// the project's. Filled by the applications, like `user_skills`.
    pub user_agents: Vec<PathBuf>,
    /// Where remote MCP servers' OAuth logins are kept: the keychain, or a
    /// folder in tests.
    pub mcp_tokens: crate::mcp::oauth::TokenStore,
    /// The plugins the human enabled (`plugin`), loaded by the application:
    /// their skills, commands, MCP servers and hooks join the session's. Empty
    /// in a test session, like `user_skills`.
    pub plugins: Vec<crate::plugin::Plugin>,
    /// MCP servers the application runs in its own process (`mcp::app`),
    /// such as the desktop window's browser. A server declared in a file
    /// under the same name takes its place: what the human wrote down wins.
    pub app_servers: Vec<crate::mcp::AppServerSpec>,
}

impl SessionConfig {
    /// The built-in defaults, with no project consulted.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        SessionConfig {
            root: root.into(),
            provider: ANTHROPIC_ID.to_string(),
            model: DEFAULT_MODEL.to_string(),
            models: catalog(),
            mode: Mode::default(),
            effort: Effort::default(),
            journal: None,
            resume: None,
            respect_robots: true,
            summarize_web_fetch: false,
            web_search_enabled: true,
            web_search: None,
            #[cfg(test)]
            test_web_search_base: None,
            co_author_commits: false,
            web_fetch_model: None,
            web_fetch_pricing: None,
            decision: None,
            decision_pricing: None,
            decision_config: crate::decision::DecisionConfig::default(),
            shell: ShellChoice::default(),
            isolate: false,
            additional_roots: Vec::new(),
            mcp_servers: BTreeMap::new(),
            mcp_approvals: None,
            project_approvals: None,
            auto_compact: true,
            bypass: false,
            checkpoints: true,
            keep_background_processes: false,
            headless: false,
            sandbox: false,
            sandbox_network: crate::process::sandbox::NetworkMode::Offline,
            sandbox_home: None,
            computer_use: false,
            computer_use_mode: crate::computer::ComputerUseMode::default(),
            cua_driver: crate::computer::CuaDriverConfig::default(),
            computer_driver: None,
            computer_observer: None,
            budget: None,
            contract: None,
            verify_settings: crate::runtime_verify::VerifyUserSettings::default(),
            verify_remote_db_default: None,
            lsp_servers: BTreeMap::new(),
            lsp_autodetect: false,
            lsp_registry: None,
            user_skills: Vec::new(),
            user_agents: Vec::new(),
            mcp_tokens: crate::mcp::oauth::TokenStore::default(),
            plugins: Vec::new(),
            app_servers: Vec::new(),
        }
    }

    /// The defaults the project asked for in `.yaca/settings.json` (§9, §10).
    ///
    /// Separate from [`SessionConfig::new`] and applied before the caller's own
    /// overrides, so that "the settings said Auto" and "this caller asked for
    /// Auto" never have to be told apart after the fact.
    ///
    /// No model is chosen unless the project names one. The built-in default
    /// of [`SessionConfig::new`] belongs to a provider that may never have been
    /// set up; left empty, the pair is settled by the provider list, which
    /// starts a new chat on the first provider that answered (§10).
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, CoreError> {
        let mut config = SessionConfig::new(root);
        config.provider.clear();
        config.model.clear();
        let settings = crate::model_defaults::effective_settings(&config.root)?;
        if let Some(mode) = settings.mode {
            config.mode = mode;
        }
        config.choose_model(
            settings.provider.unwrap_or_default(),
            settings.model.unwrap_or_default(),
        );
        Ok(config)
    }

    /// Takes a model together with the provider it came with.
    ///
    /// The two are one choice and are replaced together. A model taken from
    /// one place with the provider left over from another — the built-in
    /// `anthropic` under a session's local model — is a pair nobody chose.
    /// Either half may be empty and stays empty; the provider list fills it in
    /// later ([`Providers::resolve`]). A source that says neither changes
    /// nothing.
    ///
    /// [`Providers::resolve`]: crate::provider::registry::Providers::resolve
    pub fn choose_model(&mut self, provider: String, model: String) {
        if provider.is_empty() && model.is_empty() {
            return;
        }
        self.provider = provider;
        self.model = model;
    }

    /// Continue a recorded session (§9), on the model it was talking to.
    ///
    /// Over the project's settings and under whatever the caller picks next:
    /// the conversation was held with that model, and the project default may
    /// have changed since. A session recorded before sessions wrote their
    /// provider down brings only the model, and [`SessionConfig::choose_model`]
    /// lets the model decide.
    ///
    /// Looks in [`SessionConfig::journal`], which is set first.
    pub fn resume_session(&mut self, id: SessionId) {
        let meta = self
            .journal
            .as_deref()
            .and_then(|chats| SessionStore::open(chats, &self.root).meta(&id));
        if let Some(meta) = meta {
            self.choose_model(meta.provider, meta.model);
        }
        self.resume = Some(id);
    }
}

/// A late subscriber, standing at a point in a session's stream. See
/// [`SessionHandle::attach`].
pub struct Attach {
    /// Every event from the stand on.
    pub events: broadcast::Receiver<AgentEvent>,
    /// Everything before it.
    pub replay: Replay,
}

/// What came before the stand, to be read with [`SessionHandle::replay`]. Kept
/// apart from the receiver because reading it is blocking work that belongs on
/// another thread, while the receiver stays where the events are awaited.
#[derive(Debug, Clone, Copy)]
pub struct Replay {
    /// Where the journal ended at the stand. `None` — the session is not
    /// written down, so there is nothing before it to read.
    journal: Option<u64>,
}

pub struct SessionHandle {
    id: SessionId,
    commands: mpsc::Sender<Command>,
    events: broadcast::Sender<AgentEvent>,
    shared: Arc<Shared>,
}

impl SessionHandle {
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// Resolves an existing file path that the UI may preview as an image or
    /// attachment for this session (inside workspace roots, worktree, chat
    /// workspace, additional roots, or external images explicitly attached/read
    /// in this session).
    pub fn resolve_picture(&self, path: &str) -> Result<PathBuf, crate::error::ToolError> {
        self.shared.ws.resolve_readable_picture(path)
    }

    /// The active working tree root of this session (the project folder, or
    /// its isolated worktree when isolation is active).
    pub fn workspace_root(&self) -> PathBuf {
        self.shared.ws.root().to_path_buf()
    }

    /// Returns this session's recorded diff view for `path` if the agent
    /// modified it in this session, without emitting an event.
    pub fn session_file_view(&self, path: &str) -> Option<crate::change::FileView> {
        self.shared.changes.view(path).or_else(|| {
            let abs = self.shared.ws.resolve_existing(path).ok()?;
            self.shared.changes.view(&self.shared.ws.display(&abs))
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AgentEvent> {
        self.events.subscribe()
    }

    /// The current state without waiting for an event: a subscriber arriving later
    /// than the start would otherwise not know which mode the session is in.
    pub fn state(&self) -> SessionState {
        self.shared.state.lock().unwrap().clone()
    }

    /// This session's line in the panel (§9). `None` — the session is not
    /// being written down, so it has no line.
    pub fn meta(&self) -> Option<SessionMeta> {
        self.shared.recorder.as_ref().map(|r| r.meta())
    }

    /// §9: rename, for a session that is open. The index of a running session
    /// is this session's to write, so the name goes in here and not past it
    /// into the file (`SessionStore::rename`), where the next turn would
    /// write the old one back.
    pub fn rename(&self, title: &str) -> Result<(), CoreError> {
        let recorder =
            self.shared.recorder.as_ref().ok_or_else(|| {
                CoreError::Config(format!("session {} is not recorded", self.id()))
            })?;
        recorder.rename(title)?;
        Ok(())
    }

    /// Pins or unpins a running session through its recorder so end-of-turn flushes keep it.
    pub fn set_pinned(&self, pinned: bool) -> Result<(), CoreError> {
        let recorder =
            self.shared.recorder.as_ref().ok_or_else(|| {
                CoreError::Config(format!("session {} is not recorded", self.id()))
            })?;
        recorder.set_pinned(pinned)?;
        Ok(())
    }

    /// The MCP servers as they are now, for the same late subscriber
    /// [`SessionHandle::state`] is for: servers start connecting when the
    /// session does, before anyone listens.
    pub fn mcp(&self) -> Vec<McpServerSummary> {
        self.shared.mcp.snapshot()
    }

    /// Stands a new subscriber at this point in the stream, for a window that
    /// lost its feed while the session kept running (a reload).
    ///
    /// The channel carries everything from here on. Everything before is
    /// [`SessionHandle::replay`] of the returned [`Replay`], and the two do not
    /// overlap: the journal is read up to the length it had at this point.
    pub fn attach(&self) -> Attach {
        let (events, journal) = self
            .shared
            .events
            .attach(|| self.shared.recorder.as_ref().map(|r| r.journal_len()));
        Attach {
            events,
            replay: Replay { journal },
        }
    }

    /// The events a window has to fold to be where the session was at the stand.
    ///
    /// The journal as written, then the state that is never written down —
    /// mode and model, MCP and language servers, the background commands, the
    /// queue, the checkpoint list. The journal is read from disk and the rest
    /// is asked of the live session, so call this off the async runtime.
    ///
    /// The live part is taken after the stand, not at it. Each of those
    /// events is a whole list, and any change between the two reaches the
    /// subscriber as a later whole list, so the last word is the right one
    /// whichever way the race went.
    pub fn replay(&self, at: &Replay) -> Vec<AgentEvent> {
        let mut events = match (&self.shared.recorder, at.journal) {
            (Some(recorder), Some(len)) => recorder.events_to(len),
            _ => Vec::new(),
        };
        events.push(AgentEvent::StateChanged {
            state: self.state(),
        });
        events.push(AgentEvent::McpUpdated {
            servers: self.mcp(),
        });
        // A server's form still waiting: the journal does not hold it, and
        // the window must be able to answer it again.
        for request in self.shared.mcp.open_elicitations() {
            events.push(AgentEvent::ElicitationRequested { request });
        }
        events.push(AgentEvent::LspUpdated {
            servers: self.lsp(),
        });
        events.push(AgentEvent::ProcessesUpdated {
            processes: self.shared.processes.summaries(),
        });
        events.push(AgentEvent::QueueUpdated {
            queued: self.shared.queue.waiting(),
        });
        events.push(AgentEvent::CheckpointsUpdated {
            checkpoints: self
                .shared
                .checkpoints
                .as_ref()
                .map_or_else(Vec::new, Checkpoints::list),
        });
        if let Some(contract) = self.shared.contract.snapshot() {
            events.push(AgentEvent::ContractUpdated {
                contract: Some(contract),
            });
        }
        let v_snap = self.shared.verify.status_snapshot();
        events.push(AgentEvent::VerifyStatusChanged {
            active: v_snap.active,
            session_id: v_snap.session_id,
            round: v_snap.round,
            max_rounds: v_snap.max_rounds,
            strict: v_snap.strict,
        });
        if let Some(request) = self.shared.verify.pending_prompt() {
            events.push(AgentEvent::VerifyPromptRequested { request });
        }
        events
    }

    /// Subscribes to the live Verify side-panel event stream plus replay snapshot.
    pub fn subscribe_verify(
        &self,
    ) -> (
        Vec<crate::runtime_verify::VerifyStreamEvent>,
        broadcast::Receiver<crate::runtime_verify::VerifyStreamEvent>,
    ) {
        self.shared.verify.subscribe()
    }

    pub fn ack_verify_frame(&self, frame_id: u64) {
        self.shared.verify.ack_frame(frame_id);
    }

    pub fn resolve_verify_artifact(&self, path: &str) -> Result<PathBuf, CoreError> {
        self.shared.verify.resolve_artifact(path)
    }

    pub fn update_verify_settings(&self, settings: crate::runtime_verify::VerifyUserSettings) {
        self.shared.verify.update_user_settings(settings);
    }

    pub fn abort_verify_now(&self) {
        self.shared.verify.abort_now();
    }

    /// The language servers of this session and the state each is in.
    pub fn lsp(&self) -> Vec<LspServerSummary> {
        self.shared.lsp.snapshot()
    }

    pub async fn send(&self, command: Command) -> Result<(), CoreError> {
        self.commands
            .send(command)
            .await
            .map_err(|_| CoreError::Cancelled)
    }

    /// Best-effort synchronous cancellation used right before shell process exit.
    pub fn cancel_now(&self) {
        self.shared.verify.abort_now();
        self.shared
            .cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        let _ = self.commands.try_send(Command::Cancel);
    }
}

struct Shared {
    state: Mutex<SessionState>,
    /// Token of the current turn. Replaced on every turn.
    cancel: Mutex<CancellationToken>,
    events: EventSink,
    /// Background commands (§6.5). Also shared: "Stop" must work
    /// while the agent is busy with something else.
    processes: Processes,
    /// Messages sent during a turn and not yet taken in (§7.4). Shared, because
    /// a cancel comes from the dispatcher while the worker is mid-turn.
    queue: queue::Queue,
    /// The shadow repository (§5.8). Shared for the same reason: a rollback is
    /// a command from the panel, and the panel is not waiting for the turn.
    /// `None` when checkpoints are disabled for this session.
    checkpoints: Option<Checkpoints>,
    /// The hunks of this session that are still pending (§6.3). Shared so a
    /// decision from the panel and a write from the agent meet at one set.
    changes: ChangeSet,
    /// Who asks for permission and remembers the rules issued (§5.7).
    broker: Broker,
    /// `AskUser` questions on screen. Shared with the dispatcher, like permissions:
    /// the answer arrives as a command, while the tool waiting for it runs in the worker. The question itself sits
    /// next to the channel, so the answer can be checked before delivery.
    questions: Pending<RequestId, QuestionRequest, QuestionReply>,
    /// The provider's model for this session — the source of the context window and prices (§10).
    models: Vec<ModelInfo>,
    ws: Arc<Workspace>,
    /// The worktree this session works in, when it is isolated.
    isolation: Option<crate::isolation::Isolation>,
    /// The three files of this session (§9). `None` — nothing is written down,
    /// which is what a one-shot CLI run wants.
    recorder: Option<Arc<Recorder>>,
    /// `.yaca/settings.json` as it was when the session opened. Read for what
    /// the core decides on its own — which model summarizes history (§5.11).
    settings: Settings,
    /// Whether the executable/privileged parts of `.yaca/settings.json` and
    /// project-scoped plugins (`hooks`, `verify`, `permissions.rules`,
    /// `mcpServers`, `lspServers`) are approved.
    settings_trusted: std::sync::atomic::AtomicBool,
    /// Config directory where project settings approvals are persisted.
    project_approvals: Option<PathBuf>,
    /// Plugins loaded when the session opened (used for project trust
    /// fingerprinting and activating withheld project-plugin LSP servers).
    session_plugins: Vec<crate::plugin::Plugin>,
    /// Hard USD and token spending limits shared across main turn and subagents.
    budget: Arc<budget::BudgetTracker>,
    /// Whether OS-level sandboxing is active for shell commands.
    sandbox: bool,
    /// Active deterministic `yaca-sandbox` runtime when `sandbox` is `true`.
    sandbox_runtime: Option<Arc<crate::process::sandbox::SessionSandbox>>,
    /// Session-scoped OS Computer Use state when enabled.
    computer: Option<Arc<crate::computer::state::ComputerState>>,
    /// Whether this session runs headlessly without an interactive user.
    headless: bool,
    /// What subagents spent and the worker has not counted yet.
    ledger: Arc<Ledger>,
    /// Persistent subagent conversations held inside this session (`subagent::store`).
    subagents: subagent::SubagentStore,
    /// Subagents the running turn sent in the background (`background`).
    background: background::Background,
    /// Held by a call that may not run beside another (`calls`).
    lane: tokio::sync::Mutex<()>,
    /// Models that turned an image down in this session (`vision`).
    blind: Mutex<std::collections::HashSet<String>>,
    /// Calls of tools that are `silent`: their events are dropped in `emit`.
    /// Call ids are unique, so entries are never reused and not worth removing.
    silent: Mutex<std::collections::HashSet<String>>,
    /// Whether to respect `robots.txt` (§10). From [`SessionConfig`], not from the
    /// project file: an application setting.
    respect_robots: bool,
    summarize_web_fetch: bool,
    web_search: crate::settings::WebSearchSettings,
    #[cfg(test)]
    test_web_search_base: Option<String>,
    co_author_commits: bool,
    web_fetch_model: Option<crate::tool::decision::DecisionSetup>,
    web_fetch_pricing: Option<Pricing>,
    /// What `Decision` asks, when there is something to ask.
    decision: Option<crate::tool::decision::DecisionSetup>,
    decision_pricing: Option<Pricing>,
    decision_config: crate::decision::DecisionConfig,
    /// The shell of this session's commands, named in its system prompt.
    shell: Shell,
    /// The MCP servers of this session (`mcp`). Shared: reconnecting is a
    /// command from the panel, and a tool call reaches its server through here.
    mcp: Mcp,
    /// The language servers for this session's working tree.
    lsp: Lsp,
    _lsp_listener: Option<Arc<EventSink>>,
    /// Where this session's skills are found (`skills`). Scanned again by
    /// every `Skill` call and `/name`; the prompt's catalog is read once.
    skills: Arc<crate::skills::SkillRoots>,
    /// The named subagents, read when the session opened (`agents`).
    agents: Arc<Vec<crate::agents::AgentDef>>,
    /// The plugins' commands and hooks (`plugin_hooks`).
    plugins: plugin_hooks::PluginSide,
    /// Authoritative session task list shared between `TodoWrite` and UI edits.
    todos: Arc<todos::TodoStore>,
    /// Active task contract (`goal`, `scope`, `never`, `done_when` checks).
    contract: Arc<contract::ContractStore>,
    /// Native runtime verification orchestrator (Yaca Verify).
    verify: Arc<crate::runtime_verify::VerifyOrchestrator>,
    /// Whether the four `verify_*` tools are currently exposed in the registry.
    verify_active: std::sync::atomic::AtomicBool,
}

impl Shared {
    /// What is known about the model: from the provider's list, not from the global
    /// catalog. An unfamiliar model counts as free, with a conservative window —
    /// §8 promises to work with any model, including ones Yaca has not
    /// heard of.
    fn model_info(&self, id: &str) -> ModelInfo {
        self.models
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .unwrap_or_else(|| crate::usage::unknown_model(id))
    }

    /// The price of one request. A routed request is priced by the model that
    /// answered, which the configured (virtual) model knows nothing of. The
    /// lookup is by id and provider together: the same id can be listed under
    /// two providers at different prices. `fallback` is for an unrouted
    /// request, or a routed model that is not in the list.
    ///
    /// One rule for the agent, its subagents and compaction: priced apart, a
    /// routed request would be billed at the virtual model's price in two of
    /// the three places and the meter would disagree with itself.
    fn pricing_of(&self, routed: Option<&(String, String)>, fallback: Pricing) -> Pricing {
        routed
            .and_then(|(provider, model)| {
                self.models
                    .iter()
                    .find(|m| m.id == *model && m.provider_id == *provider)
            })
            .map_or(fallback, ModelInfo::effective_pricing)
    }

    /// The tools of this session: the core's set, `more` on top, and `Decision`
    /// when there is a model to ask. One place for both the first registry and
    /// the one rebuilt per turn, or a turn would quietly lose the tool.
    fn tools(&self, mut more: Vec<Arc<dyn crate::tool::Tool>>) -> ToolRegistry {
        if self.decision_config.enabled && self.decision_config.enable_tool {
            if let Some(setup) = &self.decision {
                more.push(Arc::new(
                    crate::tool::decision::Decision::new(setup.clone())
                        .with_timeout(self.decision_config.tool_timeout())
                        .with_chat_fallback(self.decision_config.allow_chat_fallback),
                ));
            }
        }
        if let Some(computer) = &self.computer {
            more.extend(crate::tool::computer::tools(computer.clone()));
        }
        if self.verify_active.load(std::sync::atomic::Ordering::Acquire) {
            more.extend(crate::tool::verify::tools(self.verify.clone()));
        }
        let registry = ToolRegistry::of_session(self.recorder.is_some())
            .with(more)
            .configure_web_search(self.web_search.clone());
        #[cfg(test)]
        let registry = match &self.test_web_search_base {
            Some(base) if self.web_search.enabled => {
                registry.with_test_web_search(base, self.web_search.clone())
            }
            _ => registry,
        };
        if self.summarize_web_fetch {
            registry.with_web_fetch_summary()
        } else {
            registry
        }
    }

    fn emit(&self, event: AgentEvent) {
        // Dropped before the journal as well: a reopened session must not
        // draw a row the live one never had.
        if let Some(call) = event.call_id() {
            if self.silent.lock().unwrap().contains(&call.0) {
                return;
            }
        }
        // Written down and sent as one step (`EventSink::emit_after`), or a
        // window attaching to a running session could see an event in both its
        // journal and its channel, or in neither.
        self.events.emit_after(event, |event| {
            if let Some(recorder) = &self.recorder {
                recorder.event(event);
            }
        });
    }

    /// The sink a tool sends its own events through. They go by the journal
    /// like everything [`Shared::emit`] sends: the index takes the title from
    /// `TitleSet`, and a reopened session draws its tasks and shown text from
    /// what was written down.
    fn tool_events(&self) -> EventSink {
        match &self.recorder {
            Some(recorder) => {
                let recorder = recorder.clone();
                self.events.journaled(move |event| recorder.event(event))
            }
            None => self.events.clone(),
        }
    }

    fn emit_state(&self) {
        let state = {
            let mut state = self.state.lock().unwrap();
            state.effort = self.model_info(&state.model).normalize_effort(state.effort);
            state.clone()
        };
        self.emit(AgentEvent::StateChanged { state });
    }

    /// The §8 trust matrix as currently configured.
    fn policy(&self) -> Policy {
        let state = self.state.lock().unwrap();
        Policy {
            trust: state.mode.trust(),
            bypass: state.bypass,
        }
    }

    /// Project hooks when `.yaca/settings.json` is trusted, or an empty set
    /// while awaiting approval.
    pub(super) fn active_hooks(&self) -> &crate::settings::HooksSettings {
        static EMPTY: crate::settings::HooksSettings = crate::settings::HooksSettings {
            pre_tool_use: Vec::new(),
            post_tool_use: Vec::new(),
            session_start: Vec::new(),
            user_prompt_submit: Vec::new(),
            stop: Vec::new(),
            subagent_stop: Vec::new(),
            pre_compact: Vec::new(),
            session_end: Vec::new(),
            notification: Vec::new(),
        };
        if self
            .settings_trusted
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.settings.hooks()
        } else {
            &EMPTY
        }
    }

    /// Project post-edit `verify` command when `.yaca/settings.json` is trusted.
    pub(super) fn active_verify(&self) -> Option<&crate::settings::VerifySettings> {
        if self
            .settings_trusted
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.settings.verify.as_ref()
        } else {
            None
        }
    }

    /// Approves the pending `.yaca/settings.json` fingerprint, persists it to
    /// `<config_dir>/project-approved.json`, activates standing allow rules and
    /// project MCP servers, and clears the pending notice on `SessionState`.
    fn approve_project_settings(&self) {
        let was_trusted = self
            .settings_trusted
            .swap(true, std::sync::atomic::Ordering::AcqRel);
        if let Some(dir) = &self.project_approvals {
            crate::project_trust::ProjectApprovals::new(Some(dir), self.ws.home())
                .record_session(&self.settings, &self.session_plugins);
        }
        if !was_trusted {
            for rule in &self.settings.permissions.rules {
                self.broker.grant(rule.clone());
            }
            self.mcp.approve_project_servers();
            if self
                .session_plugins
                .iter()
                .any(|p| p.scope == crate::plugin::PluginScope::Project && !p.lsp_servers.is_empty())
            {
                self.lsp
                    .sync_plugin_servers(crate::plugin::lsp_specs(&self.session_plugins));
            }
        }
        self.state.lock().unwrap().project_trust_pending = None;
        self.emit_state();
    }
}

/// A resumed session comes back with the folders it was started with, and no
/// others. The conversation was held with those roots; a different set is
/// refused here rather than quietly used.
///
/// A journal that has no sidecar (`store::rebuild`) does not record the roots,
/// so it reads as having none: see the README.
fn check_resumed_roots(
    store: &SessionStore,
    id: &SessionId,
    ws: &Workspace,
) -> Result<(), CoreError> {
    let recorded = store
        .meta(id)
        .map(|meta| meta.additional_roots)
        .unwrap_or_default();
    let given = ws.additional_text();
    if recorded == given {
        return Ok(());
    }
    let list = |roots: &[String]| {
        if roots.is_empty() {
            "none".to_string()
        } else {
            roots.join(", ")
        }
    };
    Err(CoreError::Config(format!(
        "session {id} was opened with additional roots: {}; requested: {}. Roots cannot be changed during a session",
        list(&recorded),
        list(&given)
    )))
}

/// Starts the session and returns a handle to it.
pub fn spawn(
    config: SessionConfig,
    provider: Arc<dyn Provider>,
) -> Result<SessionHandle, CoreError> {
    // Settings first: the workspace needs the project's snapshot exclusions
    // before it is shared, so that the permission questions see them (§8).
    let root = Workspace::open(&config.root)?;
    let settings = crate::model_defaults::effective_settings(root.root())?;
    let root = root.with_shadow_exclude(&settings.shadow.exclude);
    let store = config
        .journal
        .as_deref()
        .map(|chats| SessionStore::open(chats, root.home()));
    if let Some(store) = &store {
        store.sweep_drafts();
    }

    // Resuming keeps the id: §9 shows one session in the panel, not a chain of
    // fragments, and cost and title are already attached to it.
    let (id, history, prefix, saved_subagents) = match &config.resume {
        Some(id) => {
            let store = store.as_ref().ok_or_else(|| {
                CoreError::Config(format!(
                    "cannot resume session {id} without journal: chats folder is not specified"
                ))
            })?;
            let records = store.records(id);
            let prefix = crate::store::history::prefix(&records);
            let saved_subagents = crate::store::history::subagents(&records);
            (
                id.clone(),
                crate::store::history::messages(records),
                prefix,
                saved_subagents,
            )
        }
        None => (SessionId::new(), Vec::new(), None, Vec::new()),
    };

    // After the id, which names the worktree. The tools and the snapshots
    // work in it from here on; the journals stay keyed to the project.
    let isolation = crate::isolation::open(root.home(), &id, config.isolate)?;
    // The additional roots are checked against the tree the session works in,
    // so after `in_tree`: a folder inside the worktree is redundant there.
    let ws = match &isolation {
        Some(isolation) => root.in_tree(&isolation.path)?,
        None => root,
    }
    .with_roots(&config.additional_roots)?;
    // After `in_tree`, whose root decides the form the folder is compared in.
    let ws = Arc::new(match &store {
        Some(store) => ws.with_logs(store.logs_dir(&id)),
        None => ws,
    });
    if let (Some(resumed), Some(store)) = (&config.resume, &store) {
        check_resumed_roots(store, resumed, &ws)?;
    }

    let (event_tx, _) = broadcast::channel(4_096);
    let (cmd_tx, cmd_rx) = mpsc::channel(64);
    let (work_tx, work_rx) = mpsc::channel(64);

    let recorder = match (&config.journal, &store) {
        (Some(chats), Some(store)) => {
            let mut meta = store.meta(&id).unwrap_or_else(|| {
                SessionMeta::new(id.clone(), config.provider.clone(), config.model.clone())
            });
            meta.additional_roots = ws.additional_text();
            crate::store::location::claim(chats, ws.home())
                .ok()
                .and_then(|dir| Recorder::open(&dir, meta).ok())
                .map(Arc::new)
        }
        _ => None,
    };

    // Cost and tokens carry over, or a resumed session would report a day of
    // work as free (§7.1).
    let resumed_events = if config.resume.is_some() {
        store.as_ref().map(|s| s.events(&id)).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut pending_reads: std::collections::HashMap<crate::id::CallId, String> =
        std::collections::HashMap::new();
    for event in &resumed_events {
        let paths: Vec<&str> = match event {
            AgentEvent::UserMessage { attachments, .. } => {
                attachments.iter().map(String::as_str).collect()
            }
            AgentEvent::ToolCallStarted {
                call_id,
                tool,
                target: Some(target),
                ..
            } if tool == "Read" || tool == "ReadImage" => {
                pending_reads.insert(call_id.clone(), target.clone());
                Vec::new()
            }
            AgentEvent::ToolCallFinished { call_id, meta, .. } => {
                if let Some(target) = pending_reads.remove(call_id) {
                    if let Ok(abs) = ws.resolve_new(&target) {
                        if ws.is_outside(&abs) {
                            ws.allow_external_image(&abs);
                        }
                    }
                }
                meta.pictures.iter().map(String::as_str).collect()
            }
            AgentEvent::ToolCallDenied { call_id, .. }
            | AgentEvent::ToolCallRejected { call_id, .. }
            | AgentEvent::ToolCallFailed { call_id, .. } => {
                pending_reads.remove(call_id);
                Vec::new()
            }
            _ => Vec::new(),
        };
        for raw in paths {
            if let Ok(abs) = ws.resolve_existing(raw) {
                if crate::picture::is_picture(&abs) {
                    ws.allow_external_image(&abs);
                }
            }
        }
    }
    let resumed_spend = resumed_events
        .iter()
        .rev()
        .find_map(|e| match e {
            AgentEvent::UsageUpdated { usage } => Some(usage.spend),
            _ => None,
        })
        .unwrap_or_default();
    let (usage, resumed_usd, resumed_tokens) = recorder
        .as_ref()
        .map(|r| r.meta())
        .filter(|_| config.resume.is_some())
        .map(|m| {
            let total = u64::from(m.tokens.input)
                + u64::from(m.tokens.output)
                + u64::from(m.tokens.cache_read)
                + u64::from(m.tokens.cache_write);
            (
                UsageMeter::resumed_with_spend(m.tokens, m.cost_usd, resumed_spend),
                m.cost_usd,
                total,
            )
        })
        .unwrap_or_else(|| (UsageMeter::default(), 0.0, 0));

    let settings_trusted = match config.project_approvals.as_deref() {
        Some(dir) => crate::project_trust::ProjectApprovals::new(Some(dir), ws.home())
            .is_approved_session(&settings, &config.plugins),
        None => true,
    };
    let project_trust_pending = (!settings_trusted)
        .then(|| crate::project_trust::ProjectTrustSummary::of_session(&settings, &config.plugins))
        .flatten();

    let effective_budget = merge_budget(settings.budget.as_ref(), config.budget.as_ref());
    let mut effective_web_search = config
        .web_search
        .clone()
        .or_else(|| settings.web_search.clone())
        .unwrap_or_default();
    if !config.web_search_enabled
        || settings
            .web_search
            .as_ref()
            .is_some_and(|ws| !ws.enabled)
    {
        effective_web_search.enabled = false;
    }

    let events = EventSink::new(event_tx.clone());
    let todo_events = match &recorder {
        Some(r) => {
            let r = r.clone();
            events.journaled(move |event| r.event(event))
        }
        None => events.clone(),
    };
    let todos = Arc::new(todos::TodoStore::new(todo_events.clone()));
    let contract = Arc::new(contract::ContractStore::new(todo_events));
    if config.resume.is_some() {
        if let Some(store) = &store {
            let saved = store.events(&id);
            if let Some(items) = saved.iter().rev().find_map(|e| match e {
                AgentEvent::TodosUpdated { items } => Some(items.clone()),
                _ => None,
            }) {
                todos.seed(items);
            }
            if let Some(saved_contract) = saved.iter().rev().find_map(|e| match e {
                AgentEvent::ContractUpdated { contract } => Some(contract.clone()),
                _ => None,
            }) {
                contract.seed(saved_contract);
            }
        }
    }
    if let Some(initial) = config.contract.clone() {
        let snapshot = contract
            .seed_initial(initial)
            .map_err(CoreError::Config)?;
        if let Some(r) = &recorder {
            r.event(&AgentEvent::ContractUpdated {
                contract: Some(snapshot),
            });
        }
    }
    // The project's folder, not the worktree: `.mcp.json` is the project's,
    // and an approval is given to the project. The servers themselves start in
    // the tree the session works in.
    let mcp = {
        let project_file = crate::mcp::config::load_project_file(ws.home())?;
        let mut specs =
            crate::mcp::config::merge(&config.mcp_servers, &project_file, &settings.mcp_servers);
        specs.extend(crate::plugin::mcp_specs(&config.plugins));
        let app = crate::mcp::app::specs(&config.app_servers);
        let free: Vec<_> = app
            .into_iter()
            .filter(|spec| !specs.iter().any(|declared| declared.name == spec.name))
            .collect();
        specs.extend(free);
        if config.computer_use
            && config.computer_use_mode == crate::computer::ComputerUseMode::CuaDriver
        {
            // An untrusted repository `.mcp.json` or unapproved `.yaca/settings.json`
            // must never shadow or disable Yaca's application-managed `cua-driver`.
            specs.retain(|declared| {
                !crate::computer::cua::is_cua_driver_server(&declared.name)
                    || matches!(
                        declared.source,
                        crate::mcp::McpSource::Global | crate::mcp::McpSource::App
                    )
            });
            if !specs
                .iter()
                .any(|declared| crate::computer::cua::is_cua_driver_server(&declared.name))
            {
                specs.push(crate::computer::cua::build_server_spec(&config.cua_driver));
            }
        }
        let mut roots = vec![ws.root().to_path_buf()];
        roots.extend(ws.additional_text().into_iter().map(PathBuf::from));
        Mcp::start(
            specs,
            ws.home(),
            ws.root(),
            roots,
            events.clone(),
            config.mcp_approvals.as_deref(),
            settings_trusted,
            config.mcp_tokens.clone(),
        )
    };
    let active_lsp_plugins: Vec<_> = config
        .plugins
        .iter()
        .filter(|p| settings_trusted || p.scope != crate::plugin::PluginScope::Project)
        .cloned()
        .collect();
    let (lsp, lsp_listener) = if let Some(registry) = &config.lsp_registry {
        let lsp = registry.project(ws.root())?;
        lsp.sync_plugin_servers(crate::plugin::lsp_specs(&active_lsp_plugins));
        let listener = lsp.listen(Arc::new(events.clone()));
        (lsp, Some(listener))
    } else {
        let mut specs = crate::lsp::config::resolve(&config.lsp_servers, |program| {
            config.lsp_autodetect && crate::lsp::config::on_path(program)
        });
        specs.extend(crate::plugin::lsp_specs(&active_lsp_plugins));
        (Lsp::new(specs, ws.root(), events.clone()), None)
    };
    let broker = Broker::new(ws.root());
    // Initialize `yaca-sandbox` runtime when enabled (fail-closed: invalid policy
    // or unavailable backend stops session startup).
    let sandbox_runtime = if config.sandbox {
        let extra_roots: Vec<PathBuf> = ws
            .additional_text()
            .into_iter()
            .map(PathBuf::from)
            .collect();
        Some(Arc::new(crate::process::sandbox::SessionSandbox::init(
            id.to_string(),
            ws.root().to_path_buf(),
            extra_roots,
            config.sandbox_home.as_deref(),
            config.sandbox_network,
            broker.clone(),
            events.clone(),
        )?))
    } else {
        None
    };
    let sandbox_trust_pending = sandbox_runtime
        .as_ref()
        .and_then(|rt| rt.pending_trust());
    // Standing allow rules from `.yaca/settings.json` only take effect once the
    // project's settings fingerprint has been approved; denies always restrict
    // and apply immediately.
    if settings_trusted {
        for rule in &settings.permissions.rules {
            broker.grant(rule.clone());
        }
    }
    for deny in &settings.permissions.denies {
        broker.refuse(deny.scope.clone(), deny.reason.clone());
    }

    let budget = Arc::new(budget::BudgetTracker::new(
        effective_budget,
        resumed_usd,
        resumed_tokens,
    ));
    let ledger = Arc::new(subagent::Ledger::with_budget(budget.clone()));

    let resolved_shell = Shell::resolve(config.shell);
    let verify = Arc::new(crate::runtime_verify::VerifyOrchestrator::new(
        ws.home().to_path_buf(),
        resolved_shell,
        events.clone(),
        config.verify_settings.clone(),
        config.verify_remote_db_default,
    ));
    let shared = Arc::new(Shared {
        _lsp_listener: lsp_listener,
        processes: Processes::with_kill_on_drop(events.clone(), !config.keep_background_processes),
        queue: queue::Queue::new(events.clone()),
        // Hard, not optional. §5.8 is not a nicety, and a session that cannot
        // snapshot is a session where applying edits and running commands are
        // both irreversible — better said now than discovered later.
        changes: ChangeSet::new(),
        // Snapshots cover the primary root only (`Workspace::root`). What an
        // additional root or external path holds is never saved, and the
        // questions say so (`permission::unsaved`).
        //
        // The list of points is kept next to the journals, so a reload of the
        // window, a reopened chat and a restart all find the points the
        // session had. A run that is not written down keeps it in memory.
        // Disabled (`None`) when `config.checkpoints` is false so ephemeral
        // headless runs never create `.yaca/shadow` or scan the project tree.
        checkpoints: if config.checkpoints {
            Some(
                Checkpoints::open_in(
                    ws.root(),
                    ws.home(),
                    &settings.shadow.exclude,
                    config.journal.as_deref().map(|chats| {
                        crate::checkpoint::ledger::path(
                            &crate::store::location::project_dir(chats, ws.home()),
                            &id,
                        )
                    }),
                )
                .map_err(|e| {
                    CoreError::Config(format!(
                        "cannot open shadow repository in {}: {e}",
                        ws.root().display()
                    ))
                })?,
            )
        } else {
            None
        },
        broker,
        questions: Pending::default(),
        respect_robots: config.respect_robots,
        summarize_web_fetch: config.summarize_web_fetch,
        web_search: effective_web_search,
        #[cfg(test)]
        test_web_search_base: config.test_web_search_base.clone(),
        co_author_commits: config.co_author_commits,
        web_fetch_model: config.web_fetch_model.clone(),
        web_fetch_pricing: config.web_fetch_pricing,
        decision: config.decision.clone(),
        decision_pricing: config.decision_pricing,
        decision_config: config.decision_config.clone(),
        shell: resolved_shell,
        mcp,
        lsp,
        skills: Arc::new(
            crate::skills::SkillRoots::new(ws.home(), config.user_skills.clone())
                .with_plugins(&config.plugins),
        ),
        agents: Arc::new(
            crate::agents::AgentRoots::new(ws.home(), config.user_agents.clone())
                .with_plugins(&config.plugins)
                .scan(),
        ),
        plugins: plugin_hooks::PluginSide {
            hooks: crate::plugin::hooks::Hooks::new(&config.plugins),
            commands: crate::plugin::commands(&config.plugins),
            session_id: id.to_string(),
            transcript: recorder.as_ref().map(|r| r.messages_file()),
        },
        models: config.models.clone(),
        ws: ws.clone(),
        isolation: isolation.clone(),
        recorder,
        settings,
        settings_trusted: std::sync::atomic::AtomicBool::new(settings_trusted),
        project_approvals: config.project_approvals.clone(),
        session_plugins: config.plugins.clone(),
        sandbox: config.sandbox,
        sandbox_runtime,
        computer: (config.computer_use
            && config.computer_use_mode == crate::computer::ComputerUseMode::Native)
            .then(|| {
                let backend = config
                    .computer_driver
                    .clone()
                    .map(crate::computer::ComputerDriver::into_inner)
                    .unwrap_or_else(crate::computer::native_backend);
                let observer = config
                    .computer_observer
                    .clone()
                    .map(crate::computer::ComputerObserverHandle::into_inner);
                Arc::new(crate::computer::state::ComputerState::with_observer(
                    backend, observer,
                ))
            }),
        headless: config.headless,
        ledger,
        budget,
        subagents: subagent::SubagentStore::from_saved(saved_subagents, &ws, &config.models),
        background: Default::default(),
        lane: tokio::sync::Mutex::new(()),
        blind: Mutex::default(),
        silent: Mutex::default(),
        state: Mutex::new(SessionState {
            // The project, not the worktree: the window files the chat under
            // the project it was opened in.
            project_root: ws.home().to_string_lossy().to_string(),
            delivery_root: Some(crate::sent::root(&ws).to_string_lossy().into_owned()),
            provider: config.provider.clone(),
            model: config.model.clone(),
            mode: config.mode,
            effort: config
                .models
                .iter()
                .find(|model| model.id == config.model)
                .map_or(Effort::Auto, |model| model.normalize_effort(config.effort)),
            busy: false,
            bypass: config.bypass,
            isolation,
            project_trust_pending,
            sandbox_trust_pending,
            auto_compact: config.auto_compact,
        }),
        cancel: Mutex::new(CancellationToken::new()),
        events,
        todos,
        contract,
        verify,
        verify_active: std::sync::atomic::AtomicBool::new(false),
    });
    // Once per session start, off the start path: a walk of `.yaca/shadow` is
    // not something the first prompt should wait for (§5.8).
    if let Some(checkpoints) = &shared.checkpoints {
        checkpoints.sweep_in_background();
    }

    // A server's form is a wait for the human like a question: the
    // `Notification` hooks hear of it. Weak, or the hub would keep the
    // session it belongs to alive.
    let weak = Arc::downgrade(&shared);
    shared.mcp.on_waiting(Arc::new(move |server: &str| {
        if let Some(shared) = weak.upgrade() {
            shared.notify(
                "elicitation",
                format!("The MCP server {server} needs your input"),
            );
        }
    }));

    tokio::spawn(dispatch(cmd_rx, work_tx, shared.clone()));
    tokio::spawn(
        turn::Worker {
            instructions: crate::instructions::load(&ws).map(Arc::new),
            memory: crate::tool::memory::store::load(&ws).map(Arc::new),
            skills: shared.skills.scan().listing().map(Arc::new),
            agents_section: crate::agents::section(&shared.agents).map(Arc::from),
            plugin_context: None,
            request_head: None,
            ws,
            provider,
            registry: Arc::new(shared.tools(Vec::new())),
            mcp_seen: None,
            mcp_notes: None,
            // A resumed session opens compacted if that is how it was left,
            // which is why the summary marker is looked for rather than
            // assumed absent.
            compacted: compact::is_summary(history.first()),
            // Nothing measured yet: a reopened history is estimated whole.
            measured: 0,
            history,
            prefix,
            usage,
            shared: shared.clone(),
        }
        .run(work_rx),
    );

    Ok(SessionHandle {
        id,
        commands: cmd_tx,
        events: event_tx,
        shared,
    })
}

/// The dispatcher. Nothing long-running may happen here.
async fn dispatch(mut rx: mpsc::Receiver<Command>, work: mpsc::Sender<Job>, shared: Arc<Shared>) {
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::SendMessage { text, attachments } => {
                // A message sent while work is running goes into the queue (§7.4). The chip
                // is shown only when the worker is busy: an idle one
                // takes the message at once, and the chip would flash a lie about waiting.
                let busy = shared.state.lock().unwrap().busy;
                let id = shared.queue.push(text, attachments, busy);
                if work.send(Job::Message { id }).await.is_err() {
                    break;
                }
            }

            // Both belong to the worker: it owns the history, and §5.11 is
            // entirely about the history. Queued behind the current turn —
            // only a message joins a running one (§7.4) — because compacting
            // mid-turn would cut the conversation out from under the model
            // answering it.
            Command::Compact => {
                if work.send(Job::Compact).await.is_err() {
                    break;
                }
            }
            Command::EditSummary { text } => {
                if work.send(Job::EditSummary { text }).await.is_err() {
                    break;
                }
            }
            Command::Cancel => {
                shared.cancel.lock().unwrap().cancel();
                if let Some(runtime) = &shared.sandbox_runtime {
                    runtime.kill_active();
                }
                // A dangling question with no turn is a question about nothing.
                shared.broker.abandon_all();
                shared.questions.abandon_all();
            }
            Command::SetMode { mode } => {
                shared.state.lock().unwrap().mode = mode;
                shared.emit_state();
            }
            Command::SetModel { model } => {
                shared.state.lock().unwrap().model = model;
                shared.emit_state();
            }
            Command::SetEffort { effort } => {
                shared.state.lock().unwrap().effort = effort;
                shared.emit_state();
            }

            Command::PreviewCheckpoint { id } => {
                let shared = shared.clone();
                tokio::spawn(async move { checkpoints::preview(&shared, id).await });
            }
            Command::RestoreCheckpoint { id } => {
                let shared = shared.clone();
                tokio::spawn(async move { checkpoints::restore(&shared, id).await });
            }

            Command::AnswerPermission { request_id, answer } => {
                // The rule is issued here, not in the worker: even if
                // the waiter has already gone, "allow always" must remain.
                match &answer {
                    PermissionAnswer::AllowAlways { scope } => {
                        shared.broker.grant(scope.clone());
                        if let Some(runtime) = &shared.sandbox_runtime {
                            runtime.persist_scope(scope);
                        }
                    }
                    PermissionAnswer::DenyAlways { scope, reason } => {
                        shared.broker.refuse(scope.clone(), reason.clone())
                    }
                    PermissionAnswer::Allow | PermissionAnswer::Deny { .. } => {}
                }
                shared.broker.answer(&request_id, answer);
            }

            Command::AnswerQuestion { request_id, answer } => {
                // An answer the question cannot take is refused here, not
                // delivered: the tool would otherwise hand the model a choice
                // nobody made. The question stays open for another try.
                let request = shared.questions.meta(&request_id);
                let refusal = request.as_ref().and_then(|r| r.refuses(&answer));
                match refusal {
                    Some(why) => shared.emit(AgentEvent::Error {
                        code: "invalid_answer".into(),
                        message: format!("Answer rejected: {why}."),
                        retryable: false,
                    }),
                    None => {
                        // Radio: a written answer replaces the pick, here, so the
                        // model, the feed and the journal all hear the same one.
                        let answer = match &request {
                            Some(request) => request.settle(answer),
                            None => answer,
                        };
                        shared.questions.answer(&request_id, answer);
                    }
                }
            }

            Command::SetBypass { on } => {
                shared.state.lock().unwrap().bypass = on;
                shared.emit_state();
            }

            // Both return at once: connecting happens in a task of its own.
            Command::ReconnectMcpServer { server } => shared.mcp.reconnect(&server),
            Command::RestartLspServer { server } => shared.lsp.restart(&server),
            Command::SetLspServerEnabled { server, enabled } => {
                shared.lsp.set_enabled(&server, enabled)
            }
            Command::InstallLspServer { server } => shared.lsp.install(&server),
            Command::LoginMcpServer { server } => shared.mcp.login(&server),
            Command::LogoutMcpServer { server } => shared.mcp.logout(&server),
            Command::AnswerElicitation { request_id, reply } => {
                if let Err(why) = shared.mcp.answer_elicitation(&request_id, reply) {
                    shared.emit(AgentEvent::Error {
                        code: "invalid_answer".into(),
                        message: format!("Answer rejected: {why}."),
                        retryable: false,
                    });
                }
            }
            Command::ApproveMcpServer { server } => shared.mcp.approve(&server),

            Command::WatchProcess { id } => shared.processes.watch(id),
            Command::ReadFileView { path } => {
                let shared = shared.clone();
                tokio::spawn(async move { changeset::read_view(&shared, path).await });
            }
            // Only ever removes an entry that is still waiting; see `queue`.
            Command::CancelQueued { id } => shared.queue.cancel(&id),
            // Spawned inside: the walk must not hold up the dispatcher.
            Command::SearchFiles { query } => mentions::answer(&shared, query),
            Command::StopProcess { id } => {
                // Killing the process tree means running `taskkill`, which is
                // blocking work; the dispatcher has to stay responsive.
                // We do not wait for a reply: the panel updates when the process dies.
                let processes = shared.processes.clone();
                tokio::task::spawn_blocking(move || processes.stop(id));
            }
            Command::ApproveProjectSettings => shared.approve_project_settings(),
            Command::ApproveSandboxManifest => {
                if let Some(runtime) = &shared.sandbox_runtime {
                    match runtime.approve_manifest() {
                        Ok(()) => {
                            shared.state.lock().unwrap().sandbox_trust_pending = None;
                            shared.emit_state();
                        }
                        Err(err) => shared.emit(AgentEvent::Error {
                            code: "sandbox_manifest_error".into(),
                            message: err.to_string(),
                            retryable: false,
                        }),
                    }
                }
            }
            Command::RejectSandboxManifest => {
                if let Some(runtime) = &shared.sandbox_runtime {
                    runtime.reject_manifest();
                }
                shared.state.lock().unwrap().sandbox_trust_pending = None;
                shared.emit_state();
            }
            Command::SetAutoCompact { on } => {
                shared.state.lock().unwrap().auto_compact = on;
                shared.emit_state();
            }
            Command::RevertHunk { path, hunk_index } => {
                let shared = shared.clone();
                tokio::spawn(async move { changeset::revert_hunk(&shared, path, hunk_index).await });
            }
            Command::UpdateTodos { items } => {
                if let Err(why) = shared.todos.apply_human_update(items) {
                    shared.emit(AgentEvent::Error {
                        code: "invalid_todos".into(),
                        message: format!("Task list update rejected: {why}."),
                        retryable: false,
                    });
                }
            }
            Command::SetContract { contract } => {
                if let Err(why) = shared.contract.set(contract) {
                    shared.emit(AgentEvent::Error {
                        code: "invalid_contract".into(),
                        message: format!("Task contract rejected: {why}."),
                        retryable: false,
                    });
                }
            }
            Command::StartVerify { prompt, strict } => {
                if work.send(Job::Verify { prompt, strict }).await.is_err() {
                    break;
                }
            }
            Command::AbortVerify => {
                shared.verify.abort_now();
                shared.cancel.lock().unwrap().cancel();
            }
            Command::ResolveVerifyPrompt { request_id, reply } => {
                shared.verify.resolve_prompt(&request_id, reply);
            }
        }
    }
}

fn merge_budget(
    project: Option<&crate::settings::BudgetSettings>,
    override_cfg: Option<&crate::settings::BudgetSettings>,
) -> crate::settings::BudgetSettings {
    let base = project.cloned().unwrap_or_default();
    let Some(over) = override_cfg else {
        return base;
    };
    crate::settings::BudgetSettings {
        max_turn_usd: over.max_turn_usd.or(base.max_turn_usd),
        max_session_usd: over.max_session_usd.or(base.max_session_usd),
        max_turn_tokens: over.max_turn_tokens.or(base.max_turn_tokens),
        max_session_tokens: over.max_session_tokens.or(base.max_session_tokens),
    }
}

#[cfg(test)]
mod tests;
