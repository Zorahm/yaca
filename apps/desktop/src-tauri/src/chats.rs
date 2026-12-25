//! Opening and closing chats: the one way a chat enters the shell's table, whether
//! the window asked for it or the phone did, and the notice that the table changed.
//!
//! The window's commands and the remote host both call these functions, so a chat
//! started from either is set up the same way: same config, same browser, same
//! bridge to the window.

use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager};
use yaca_core::id::SessionId;
use yaca_core::provider::registry::Providers;
use yaca_core::router::ROUTER_ID;
use yaca_core::{Command, SessionConfig, SessionHandle};

use crate::browser;
use crate::config_dir;
use crate::project_path;
use crate::settings::AppSettings;
use crate::startup::Startup;
use crate::state::AppState;

/// Event the window hears when a chat is opened or closed. Its payload is nothing:
/// the window reads the list again with the commands it already has.
pub const CHATS_CHANGED: &str = "chats-changed";

/// Opens a chat in the project: a new one or a recorded one (§9), and puts it in
/// the table so the window's bridge carries its events.
///
/// A `resume` of a chat that is already running is not checked here. The window
/// keeps its own list of the chats it opened and checks that first, and the
/// remote host checks the table before it calls this (`remote::host`); a check
/// here would change what the window gets back.
pub(crate) async fn open_chat(
    app: &AppHandle,
    path: String,
    resume: Option<String>,
    startup: Option<Startup>,
) -> Result<Arc<SessionHandle>, String> {
    let state = app.state::<AppState>();
    let root = project_path(&path)?;
    let providers = Providers::load(&config_dir()?).map_err(|e| e.to_string())?;

    // The project's settings are the base; what is chosen in the window goes on top of them (§10).
    let mut config = SessionConfig::open(root.as_path()).map_err(|e| e.to_string())?;
    // This one is an application-level setting and is not in the project's
    // file: it reaches the core as a config field, like the mode and the effort.
    let prefs = state.prefs();
    config.respect_robots = prefs.respect_robots;
    config.summarize_web_fetch = prefs.summarize_web_fetch;
    config.web_search_enabled = prefs.web_search;
    config.co_author_commits = prefs.co_author_commits;
    config.auto_compact = prefs.auto_compact;
    config.bypass = prefs.bypass_permissions;
    config.sandbox = prefs.sandbox;
    config.sandbox_network = prefs.sandbox_network;
    config.computer_use = prefs.computer_use;
    config.computer_use_mode = prefs.computer_use_mode;
    config.cua_driver = prefs.cua_driver.clone();
    config.web_fetch_model = yaca_core::router::attach::web_fetch_setup(&config_dir()?, &providers);
    config.web_fetch_pricing = config
        .web_fetch_model
        .as_ref()
        .and_then(|setup| yaca_core::router::attach::setup_pricing(&providers, setup));
    config.shell = prefs.shell;
    // The human's own MCP servers and their approvals of a project's: both
    // live in the configuration directory, like the providers.
    let config_home = config_dir()?;
    config.mcp_servers =
        yaca_core::mcp::config::load_global(&config_home).map_err(|e| e.to_string())?;
    // The human's own language servers, from the same directory.
    config.lsp_registry = Some(state.lsps(&config_home));
    config.user_skills = yaca_core::skills::user_dirs(&config_home);
    config.user_agents = yaca_core::agents::user_dirs(&config_home);
    config.plugins = yaca_core::plugin::PluginSources::standard(&config_home)
        .with_project(Some(root.clone()))
        .load()
        .enabled();
    config.mcp_approvals = Some(config_home.clone());
    config.project_approvals = Some(config_home);
    config.journal = Some(yaca_core::store::chats_dir().map_err(|e| e.to_string())?);
    let settings = AppSettings::load(&config_dir()?);
    config.additional_roots = crate::project_entries::session_folders(
        &settings,
        &root,
        resume.as_deref(),
        &crate::store(&path)?,
    );
    if let Some(id) = resume {
        config.resume_session(SessionId::from(id));
    }

    if let Some(startup) = startup {
        config.mode = startup.mode;
        config.choose_model(startup.provider, startup.model);
        config.effort = startup.effort;
    }

    // The small model the `Decision` tool and Auto reviewer ask, if configured.
    config.decision_config =
        yaca_core::decision::load(&config_dir()?).map_err(|e| e.to_string())?;
    config.decision = yaca_core::router::attach::decision_setup(&config_dir()?, &providers);
    config.decision_pricing = config
        .decision
        .as_ref()
        .and_then(|setup| yaca_core::router::attach::setup_pricing(&providers, setup));
    config.verify_settings =
        yaca_core::runtime_verify::settings::load(&config_dir()?).map_err(|e| e.to_string())?;

    // The chat's browser, offered to its session as an MCP server of the
    // window's own. The page itself is made on first use.
    let browser = app.state::<browser::Browsers>().prepare(app);
    if let Some((_, server)) = &browser {
        config.app_servers.push(server.clone());
    }

    // Attach the desktop overlay observer for native Computer Use so Yaca lights
    // up the target window, moves the HUD bar out of the way of clicks, and
    // honours physical Esc. In `CuaDriver` mode, `OverlayManager::watch` still
    // receives `AgentEvent`s for the floating bar, approvals, and Esc stop.
    let computer_slot = if config.computer_use
        && config.computer_use_mode == yaca_core::ComputerUseMode::Native
    {
        let (slot, observer) = app
            .state::<crate::computer_overlay::OverlayManager>()
            .prepare_observer(app.clone());
        config.computer_observer = Some(observer);
        Some(slot)
    } else {
        None
    };

    let provider = if config.provider == ROUTER_ID {
        // The same code the CLI runs: the session gets the router and a model
        // list that prices each request by the model that answered.
        yaca_core::router::attach::attach(&config_dir()?, &providers, &mut config)
            .map_err(|e| e.to_string())?
    } else {
        let (spec, model) = providers
            .resolve(&config.provider, &config.model)
            .map_err(|e| e.to_string())?;
        let spec = spec.clone();

        // No key check here: a missing key is not a reason to refuse the chat.
        // The request goes without it, and a provider that wants one answers with
        // an error naming the key (§10).

        config.provider = spec.id.clone();
        config.model = model;
        // The context window and the prices of §7.1 are counted from the
        // provider's own models, not from the built-in catalogue: a foreign
        // provider has its own.
        config.models = spec.models.clone();

        yaca_core::provider::build(spec)
    };
    let provider =
        yaca_core::provider::fallback::attach(&config_dir()?, &providers, &mut config, provider);
    let handle = Arc::new(yaca_core::spawn(config, provider).map_err(|e| e.to_string())?);

    // The project the chat was opened in moves to the top of the list: the
    // sidebar is read from the top down, and today's work is at the top.
    let dir = config_dir()?;
    let (settings, _) = AppSettings::update(&dir, |settings| {
        if !is_service_root(&dir, &root) {
            settings.remember_project(root);
        }
    })
    .map_err(|e| {
        let handle = handle.clone();
        tauri::async_runtime::spawn(async move {
            let _ = handle.send(Command::Cancel).await;
        });
        e.to_string()
    })?;
    let _ = settings;

    let id = handle.id().clone();
    if let Some(slot) = computer_slot {
        let _ = slot.set(id.clone());
    }
    if let Some((browser, _)) = browser {
        app.state::<browser::Browsers>().bind(id.clone(), browser);
    }
    state.open(handle.clone(), path, app);
    Ok(handle)
}

/// Closes a chat: the turn stops, the session is released, and background
/// commands die with it (§6.5). The §9 journal stays — closing is not deleting,
/// and a closed chat opens again with its history.
pub(crate) async fn close(state: &AppState, browsers: &browser::Browsers, id: &SessionId) {
    browsers.forget(id);
    let Some(handle) = state.close(id) else {
        return;
    };
    handle.abort_verify_now();
    // Cancel before the handle is released: otherwise the started turn would
    // finish its work and only then notice that nobody is waiting for it.
    let _ = handle.send(Command::Cancel).await;
}

/// Tells the window whenever the table of chats changes, so a chat the phone
/// opened or closed shows up in the window without a reload.
///
/// Known gap: the window does not listen to [`CHATS_CHANGED`] yet, so a chat the
/// phone opened is not in its list. Resuming that chat from the sidebar then
/// opens a second session on the same journal, because the window's guard in
/// `src/ui/chats.ts` only knows the chats the window opened itself. Listening
/// here (re-reading the chats) closes it; until then the window also does not
/// show the chat as running.
pub fn watch(app: AppHandle) {
    let mut changes = app.state::<AppState>().chats_changed();
    tauri::async_runtime::spawn(async move {
        while changes.changed().await.is_ok() {
            let _ = app.emit(CHATS_CHANGED, ());
        }
    });
}

pub(crate) fn is_service_root(config_dir: &std::path::Path, root: &std::path::Path) -> bool {
    ["conversations", "scratch"]
        .into_iter()
        .any(|name| std::fs::canonicalize(config_dir.join(name)).ok().as_deref() == Some(root))
}

#[cfg(test)]
mod tests {
    use super::is_service_root;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn service_roots_are_recognized_and_user_projects_are_not() {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "yaca-chats-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let conversations = base.join("conversations");
        let scratch = base.join("scratch");
        let user_project = base.join("my-project");
        fs::create_dir_all(&conversations).unwrap();
        fs::create_dir_all(&scratch).unwrap();
        fs::create_dir_all(&user_project).unwrap();

        let canon_conv = fs::canonicalize(&conversations).unwrap();
        let canon_scratch = fs::canonicalize(&scratch).unwrap();
        let canon_proj = fs::canonicalize(&user_project).unwrap();

        assert!(is_service_root(&base, &canon_conv));
        assert!(is_service_root(&base, &canon_scratch));
        assert!(!is_service_root(&base, &canon_proj));

        let _ = fs::remove_dir_all(&base);
    }
}
