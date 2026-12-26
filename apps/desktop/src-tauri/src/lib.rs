//! Shell. Deliberately thin: all the work is in `yaca-core`, here there is only the bridge
//! between the event stream and the webview.
//!
//! The only substantive thing here is merging deltas per frame (§12).
//! It lives in `yaca_remote::frame`, shared by the bridge and the remote server, not in the
//! core: it is the transport's concern, and the CLI must receive the raw stream.

mod bridge;
mod browser;
mod chats;
mod computer_overlay;
mod decision;
mod files;
#[cfg(target_os = "windows")]
mod keymenu;
mod macos_input;
mod mcp;
mod notify;
mod prefs;
mod plugins;
mod presented;
mod preview;
mod profile;
mod project;
mod project_entries;
mod providers;
mod remote;
mod routing;
mod sandbox;
mod sent;
mod settings;
mod startup;
mod state;
mod tray;
mod update;
mod verify;

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{Manager, State};
use yaca_core::event::{AgentEvent, SessionState};
use yaca_core::id::{SessionId, TurnId};
use yaca_core::provider::registry;
use yaca_core::slash::{self, SlashCommand};
use yaca_core::store::{SearchHit, SessionMeta, SessionStore};
use yaca_core::{Command, SessionHandle};

use settings::AppSettings;
use startup::Startup;
use state::AppState;

/// Channel that event batches travel through. One name for everything: the interface is
/// a pure function of a single stream, and splitting channels by event type
/// would spread that function across several subscribers.
pub const EVENT_CHANNEL: &str = "yaca://events";

/// What of a window is remembered between runs. Shared with the update, which
/// on Windows ends the process without the exit hooks that save it.
pub(crate) const WINDOW_STATE: tauri_plugin_window_state::StateFlags =
    tauri_plugin_window_state::StateFlags::SIZE
        .union(tauri_plugin_window_state::StateFlags::POSITION)
        .union(tauri_plugin_window_state::StateFlags::MAXIMIZED);

/// Directory of global settings.
///
/// The core computes it, not Tauri: `yaca-cli` reads the same `providers.json`,
/// and two different notions of where it lies would mean that a gateway
/// configured in the window does not answer from the CLI.
pub(crate) fn config_dir() -> Result<PathBuf, String> {
    registry::config_dir().map_err(|e| e.to_string())
}

/// The only spelling of a project path.
///
/// Everything that comes from outside — from the folder dialog, from the settings
/// list, from the window — is brought to the same form that `Workspace::open`
/// brings a session's root to. Otherwise `D:\Kod` and `\\?\D:\Kod` would be two
/// different projects: one with the chats, the other with the journals.
fn project_path(path: &str) -> Result<PathBuf, String> {
    let canon = std::fs::canonicalize(path).map_err(|e| format!("could not open {path}: {e}"))?;
    if !canon.is_dir() {
        return Err(format!("{} — not a directory", canon.display()));
    }
    Ok(canon)
}

pub(crate) fn allowed_project(app: &tauri::AppHandle, project: &str) -> Result<PathBuf, String> {
    let target = project_path(project)?;
    let state = app.state::<AppState>();
    allowed_project_for_state(&state, &target)
}

pub(crate) fn allowed_project_for_state(
    state: &AppState,
    target: &std::path::Path,
) -> Result<PathBuf, String> {
    let dir = config_dir()?;
    if chats::is_service_root(&dir, target) {
        return Ok(target.to_path_buf());
    }
    if state.live().into_iter().any(|(handle, proj)| {
        handle.workspace_root() == target || project_path(&proj).is_ok_and(|p| p == target)
    }) {
        return Ok(target.to_path_buf());
    }
    let settings = AppSettings::load_strict(&dir)
        .map_err(|e| format!("could not read application settings: {e}"))?;
    for root in settings.projects() {
        if project_path(&root.to_string_lossy()).is_ok_and(|p| p == target) {
            return Ok(target.to_path_buf());
        }
        for extra in &settings.project_details(root).additional_folders {
            if project_path(&extra.to_string_lossy()).is_ok_and(|p| p == target) {
                return Ok(target.to_path_buf());
            }
        }
    }
    Err(format!("project is not registered: {}", target.display()))
}

fn listed(settings: &AppSettings) -> Vec<String> {
    settings
        .projects()
        .into_iter()
        .map(|path| path.display().to_string())
        .collect()
}

/// The projects the window knows (§9.1), most recent first.
///
/// The list survives a start, open chats do not: the window comes up with an
/// empty conversation sidebar, not with an attempt to revive yesterday's.
#[tauri::command]
fn projects() -> Result<Vec<String>, String> {
    Ok(listed(&AppSettings::load(&config_dir()?)))
}

fn service_root(name: &str) -> Result<String, String> {
    let path = config_dir()?.join(name);
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    Ok(project_path(&path.to_string_lossy())?
        .to_string_lossy()
        .into_owned())
}

/// The application-owned parent for conversations started without a project.
#[tauri::command]
fn scratch_root() -> Result<String, String> {
    service_root("scratch")
}

/// Adds a project to the list without starting a chat (§9.1).
///
/// The home screen is shown before the first message, and `spawn` writes the
/// session's journal at once — otherwise the §9 list would pile up an empty
/// entry for every project in which nothing was asked.
#[tauri::command]
fn add_project(app: tauri::AppHandle, path: String) -> Result<Vec<String>, String> {
    let path = project_path(&path)?;
    let dir = config_dir()?;
    let (settings, ()) = AppSettings::update(&dir, |settings| {
        settings.remember_project(path.clone());
    })
    .map_err(|e| e.to_string())?;
    let lsps = app.state::<AppState>().lsps(&dir);
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(why) = lsps.project(&path) {
            eprintln!("warning: {why}");
        }
    });
    Ok(listed(&settings))
}

/// Removes a project from the list. It does not touch the folder: forgetting a
/// project is an action of the window, not an edit of the disk, and the §9
/// journals stay in the app's chats folder.
#[tauri::command]
fn forget_project(app: tauri::AppHandle, path: String) -> Result<Vec<String>, String> {
    // Without `project_path`: a project whose folder is gone must be forgotten
    // too, or the vanished folder would stay in the list forever.
    let dir = config_dir()?;
    let path = PathBuf::from(path);
    let (settings, ()) = AppSettings::update(&dir, |settings| {
        settings.forget_project(&path);
    })
    .map_err(|e| e.to_string())?;
    app.state::<AppState>().lsps(&dir).forget(&path);
    Ok(listed(&settings))
}

/// An open chat: its identifier and its state at the moment it was opened.
///
/// The identifier comes back at once, because the window addresses everything
/// by it from then on: there are many chats, and a command without the
/// session's name does not know who it is for.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OpenedChat {
    pub id: SessionId,
    pub additional_folders: Vec<String>,
    pub state: SessionState,
    /// The chat's MCP servers, for the same reason as the state: they start
    /// connecting when the session does, before the window listens.
    pub mcp: Vec<yaca_core::McpServerSummary>,
    /// The chat's language servers, listed when the session opens for the
    /// same reason.
    pub lsp: Vec<yaca_core::LspServerSummary>,
}

/// A chat that kept running while the window was gone, as the reloaded window
/// picks it up again.
///
/// `events` is what the chat's feed is the fold of: the journal as written, then
/// the state that is never written down (mode and model, servers, background
/// commands, the queue, the checkpoint list). Folded, it is the feed the window
/// had before the reload, with a turn that is still running still running and a
/// question that is still open still open.
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct AttachedChat {
    pub id: SessionId,
    pub additional_folders: Vec<String>,
    /// The project the window opened the chat in.
    pub project: String,
    /// The bridge this snapshot belongs to; frames of any other are not folded.
    pub epoch: u32,
    pub events: Vec<AgentEvent>,
}

/// Opens a chat in the project: a new one or a recorded one (§9).
///
/// The chat becomes one more live chat rather than replacing the previous one:
/// there are as many conversations in the window as were opened, and a turn
/// started in one goes on while the person looks at another.
#[tauri::command]
async fn open_project(
    app: tauri::AppHandle,
    path: String,
    resume: Option<String>,
    startup: Option<Startup>,
) -> Result<OpenedChat, String> {
    let handle = chats::open_chat(&app, path, resume, startup).await?;
    // Read after the bridge is listening, so a server that becomes ready in
    // between is in one of the two: this list or the next frame.
    Ok(OpenedChat {
        id: handle.id().clone(),
        additional_folders: handle
            .meta()
            .map(|meta| meta.additional_roots)
            .unwrap_or_default(),
        state: handle.state(),
        mcp: handle.mcp(),
        lsp: handle.lsp(),
    })
}

/// Closes a chat (§9, §6.5); see [`chats::close`].
#[tauri::command]
async fn close_chat(
    state: State<'_, AppState>,
    browsers: State<'_, browser::Browsers>,
    session: String,
) -> Result<(), String> {
    chats::close(&state, &browsers, &SessionId::from(session)).await;
    Ok(())
}

/// Hands the chats that are still running back to a window that lost them.
///
/// The webview reloads — Ctrl+R, a hot reload on every edit of the frontend —
/// and the sessions do not: the turn goes on, the commands go on, a question
/// waits for its answer. Stopping them because nobody could see them was the
/// wrong trade: it threw away work to avoid showing it. The window calls this
/// on start, before it opens anything, and gets each chat as a snapshot plus a
/// bridge that carries everything after it (`AppState::rebind_all`).
#[tauri::command]
async fn attach_chats(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<AttachedChat>, String> {
    let mut attached = Vec::new();
    for chat in state.rebind_all(&app) {
        // What the window was watching went with it. Left set, the core would go
        // on sending the output of a row nobody has open.
        let _ = chat.handle.send(Command::WatchProcess { id: None }).await;

        // The journal is read from disk, and a long chat is a long file.
        let handle = chat.handle.clone();
        let replay = chat.replay;
        let events = tokio::task::spawn_blocking(move || handle.replay(&replay))
            .await
            .map_err(|e| e.to_string())?;

        let events = yaca_remote::frame::coalesce(events);
        state.record_presented_events(&events);
        attached.push(AttachedChat {
            id: chat.handle.id().clone(),
            additional_folders: chat
                .handle
                .meta()
                .map(|meta| meta.additional_roots)
                .unwrap_or_default(),
            project: chat.project,
            epoch: chat.epoch,
            events,
        });
    }
    Ok(attached)
}

/// The project's session store (§9). It works with the project, not with an
/// open chat: the journals also live with a project in which nobody is talking
/// at the moment.
fn store(project: &str) -> Result<SessionStore, String> {
    let chats = yaca_core::store::chats_dir().map_err(|e| e.to_string())?;
    Ok(SessionStore::open(&chats, &project_path(project)?))
}

fn store_allowed(app: &tauri::AppHandle, project: &str) -> Result<SessionStore, String> {
    let root = allowed_project(app, project)?;
    let chats = yaca_core::store::chats_dir().map_err(|e| e.to_string())?;
    Ok(SessionStore::open(&chats, &root))
}

/// The chat a command is addressed to.
fn chat(state: &State<'_, AppState>, session: &str) -> Result<Arc<SessionHandle>, String> {
    state
        .chat(&SessionId::from(session.to_owned()))
        .ok_or_else(|| format!("chat {session} is not open"))
}

#[tauri::command]
fn list_sessions(app: tauri::AppHandle, project: String) -> Result<Vec<SessionMeta>, String> {
    Ok(store_allowed(&app, &project)?.list())
}

#[tauri::command]
fn search_sessions(
    app: tauri::AppHandle,
    project: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchHit>, String> {
    Ok(store_allowed(&app, &project)?.search(&query, limit.unwrap_or(50)))
}

#[tauri::command]
fn rename_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project: String,
    id: String,
    title: String,
) -> Result<(), String> {
    allowed_project(&app, &project)?;
    let id = SessionId::from(id);
    // An open chat owns its index and writes it whole when a turn ends: a
    // name put into the file behind its back lasts until then.
    match state.chat(&id) {
        Some(chat) => chat.rename(&title),
        None => store_allowed(&app, &project)?.rename(&id, &title),
    }
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_session_pinned(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project: String,
    id: String,
    pinned: bool,
) -> Result<(), String> {
    allowed_project(&app, &project)?;
    let id = SessionId::from(id);
    match state.chat(&id) {
        Some(chat) => chat.set_pinned(pinned),
        None => store_allowed(&app, &project)?.set_pinned(&id, pinned),
    }
    .map_err(|e| e.to_string())
}

/// An open chat is closed first: a deleted session that kept running would go
/// on editing files with nobody watching it.
#[tauri::command]
async fn delete_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    browsers: State<'_, browser::Browsers>,
    project: String,
    id: String,
) -> Result<(), String> {
    let s = store_allowed(&app, &project)?;
    let id = SessionId::from(id);
    chats::close(&state, &browsers, &id).await;
    s.delete(&id).map_err(|e| e.to_string())
}

#[tauri::command]
fn duplicate_session(
    app: tauri::AppHandle,
    project: String,
    id: String,
    through: Option<String>,
) -> Result<SessionMeta, String> {
    store_allowed(&app, &project)?
        .duplicate(&SessionId::from(id), through.map(TurnId::from).as_ref())
        .map_err(|e| e.to_string())
}

/// Export to Markdown (§9). The window requests an export and the shell owns the
/// native save dialog and disk write so webview IPC never chooses raw paths.
#[tauri::command]
async fn export_session(
    app: tauri::AppHandle,
    project: String,
    id: String,
    default_name: String,
    title: String,
) -> Result<bool, String> {
    let text = store_allowed(&app, &project)?
        .export_markdown(&SessionId::from(id))
        .map_err(|e| e.to_string())?;
    let Some(destination) = pick_save_path(&app, &default_name, Some(&title), Some(("MD", &["md"]))).await? else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::write(&destination, text)
            .map_err(|e| format!("could not write {}: {e}", destination.display()))
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(true)
}

/// The feed of a recorded session (§9) — the journal as an open window can
/// replay it again. What falls out of it, and why — `yaca_core::store::replay`.
#[tauri::command]
fn session_feed(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project: String,
    id: String,
) -> Result<Vec<AgentEvent>, String> {
    let events = store_allowed(&app, &project)?.feed(&SessionId::from(id));
    state.record_presented_events(&events);
    Ok(events)
}

/// The project's slash commands (§7.3) — what the composer's menu completes the
/// input with.
///
/// They are read per project, not per chat: the files live in `.yaca/commands`,
/// and several chats in one project may be open. The core expands them at the
/// moment of sending, not the window: what goes to the model is the core's
/// decision.
#[tauri::command]
fn project_commands(app: tauri::AppHandle, project: String) -> Result<Vec<SlashCommand>, String> {
    let root = allowed_project(&app, &project)?;
    let mut commands = slash::load(&root);
    // After the project's: the core looks a typed name up in the same order.
    let plugins = yaca_core::plugin::PluginSources::standard(&config_dir()?)
        .with_project(Some(root))
        .load()
        .enabled();
    let taken: std::collections::HashSet<String> =
        commands.iter().map(|c| c.name.clone()).collect();
    commands.extend(
        yaca_core::plugin::commands(&plugins)
            .into_iter()
            .filter(|c| !taken.contains(&c.name)),
    );
    Ok(commands)
}

/// The skills a chat in this project sees, with what is wrong with those that
/// did not load: for the slash menu and the settings window. Scanned on every
/// call, like the commands, so a skill written a moment ago is there.
#[tauri::command]
fn project_skills(
    app: tauri::AppHandle,
    project: String,
) -> Result<yaca_core::skills::SkillReport, String> {
    let config = config_dir()?;
    let root = allowed_project(&app, &project)?;
    let plugins = yaca_core::plugin::PluginSources::standard(&config)
        .with_project(Some(root.clone()))
        .load()
        .enabled();
    Ok(yaca_core::skills::SkillRoots::new(
        &root,
        yaca_core::skills::user_dirs(&config),
    )
    .with_plugins(&plugins)
    .scan()
    .report())
}

/// Every plugin found — Yaca's own, project-scoped, and Claude Code's — with
/// its switch and what did not load. Read on every call, like the skills.
#[tauri::command]
fn list_plugins(
    app: tauri::AppHandle,
    project: Option<String>,
) -> Result<yaca_core::plugin::PluginReport, String> {
    let proj = match project {
        Some(p) if !p.trim().is_empty() => Some(allowed_project(&app, &p)?),
        _ => None,
    };
    Ok(yaca_core::plugin::PluginSources::standard(&config_dir()?)
        .with_project(proj)
        .load()
        .report())
}

/// Turns a plugin on or off for the chats opened after this; an open chat
/// keeps the plugins it started with, as it keeps its MCP servers.
#[tauri::command]
fn set_plugin_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
    project: Option<String>,
) -> Result<yaca_core::plugin::PluginReport, String> {
    let config = config_dir()?;
    let proj = match project {
        Some(p) if !p.trim().is_empty() => Some(allowed_project(&app, &p)?),
        _ => None,
    };
    yaca_core::plugin::set_enabled_in(&config, proj.as_deref(), &id, enabled)
        .map_err(|e| e.to_string())?;
    Ok(yaca_core::plugin::PluginSources::standard(&config)
        .with_project(proj)
        .load()
        .report())
}

/// Runs an installer operation off the event loop: it is git and the disk,
/// and a clone takes as long as the network does.
async fn installing<T: Send + 'static>(
    work: impl FnOnce(&yaca_core::plugin::install::Installer) -> Result<T, yaca_core::error::CoreError>
        + Send
        + 'static,
) -> Result<T, String> {
    let config = config_dir()?;
    tauri::async_runtime::spawn_blocking(move || {
        work(&yaca_core::plugin::install::Installer::standard(&config)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_marketplaces(
    app: tauri::AppHandle,
    project: Option<String>,
) -> Result<Vec<yaca_core::plugin::install::MarketplaceSummary>, String> {
    let proj = match project {
        Some(p) if !p.trim().is_empty() => Some(allowed_project(&app, &p)?),
        _ => None,
    };
    installing(move |i| Ok(i.marketplaces_for_project(proj.as_deref()))).await
}

#[tauri::command]
async fn add_marketplace(
    source: String,
) -> Result<yaca_core::plugin::install::MarketplaceSummary, String> {
    installing(move |i| i.add_marketplace(&source)).await
}

#[tauri::command]
async fn remove_marketplace(
    app: tauri::AppHandle,
    name: String,
    project: Option<String>,
) -> Result<(), String> {
    let proj = match project {
        Some(p) if !p.trim().is_empty() => Some(allowed_project(&app, &p)?),
        _ => None,
    };
    installing(move |i| i.remove_marketplace_for_project(&name, proj.as_deref())).await
}

#[tauri::command]
async fn refresh_marketplace(
    app: tauri::AppHandle,
    name: String,
    project: Option<String>,
) -> Result<yaca_core::plugin::install::MarketplaceSummary, String> {
    let proj = match project {
        Some(p) if !p.trim().is_empty() => Some(allowed_project(&app, &p)?),
        _ => None,
    };
    installing(move |i| i.refresh_marketplace_for_project(&name, proj.as_deref())).await
}

/// What a marketplace offers; fetches it the first time it is looked into.
#[tauri::command]
async fn marketplace_catalog(
    app: tauri::AppHandle,
    name: String,
    project: Option<String>,
) -> Result<Vec<yaca_core::plugin::install::CatalogEntry>, String> {
    let proj = match project {
        Some(p) if !p.trim().is_empty() => Some(allowed_project(&app, &p)?),
        _ => None,
    };
    installing(move |i| i.catalog_for_project(&name, proj.as_deref())).await
}

/// `plugin@marketplace` from the catalog. Installed plugins are on, and reach
/// the chats opened after this.
#[tauri::command]
async fn install_plugin(id: String) -> Result<yaca_core::plugin::PluginSummary, String> {
    installing(move |i| i.install(&id)).await
}

#[tauri::command]
async fn update_plugin(id: String) -> Result<yaca_core::plugin::install::UpdateOutcome, String> {
    installing(move |i| i.update(&id)).await
}

#[tauri::command]
async fn uninstall_plugin(id: String) -> Result<(), String> {
    installing(move |i| i.uninstall(&id)).await
}

/// The shells there are to choose from on this machine (§10).
///
/// Empty where there is no choice — everywhere but Windows — and the settings
/// window then draws no row for it.
#[tauri::command]
fn installed_shells() -> Vec<yaca_core::ShellChoice> {
    yaca_core::process::shell::installed()
}

fn resolve_project_file(root: &std::path::Path, path: &str) -> Result<PathBuf, String> {
    if path.trim().is_empty() {
        return Err("The path is empty".into());
    }
    let candidate = std::path::Path::new(path);
    if candidate.is_absolute()
        || candidate.has_root()
        || candidate
            .components()
            .any(|component| matches!(component, std::path::Component::Prefix(_)))
    {
        return Err("The path must stay inside the project".into());
    }
    let canon_root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let canon_target =
        std::fs::canonicalize(canon_root.join(candidate)).map_err(|e| e.to_string())?;
    if !canon_target.starts_with(&canon_root) {
        return Err("The path escapes the project".into());
    }
    Ok(canon_target)
}

fn resolve_picture_handle(
    state: &State<'_, AppState>,
    project: &str,
    session: Option<&str>,
) -> Result<(Option<Arc<yaca_core::SessionHandle>>, Option<PathBuf>), String> {
    if let Some(session_id) = session {
        if let Ok(handle) = chat(state, session_id) {
            return Ok((Some(handle), None));
        }
    }
    let root = allowed_project_for_state(state, &project_path(project)?)?;
    Ok((None, Some(root)))
}

fn resolve_picture_target(
    handle: Option<Arc<yaca_core::SessionHandle>>,
    root: Option<PathBuf>,
    path: &str,
) -> Result<PathBuf, String> {
    match handle {
        Some(handle) => handle.resolve_picture(path).map_err(|e| e.to_string()),
        // Invariant: `resolve_picture_handle` always returns `Some(root)` when `handle` is `None`.
        None => resolve_project_file(&root.expect("project root present without session"), path),
    }
}

/// What an attachment is, and its thumbnail if it is an image (§7.2).
///
/// The page gets pixels, not access: it cannot read the disk, and opening
/// the disk to it for thumbnails would open it to everything else on the
/// page. A path from the feed is written from the project root, so the root
/// (and live session, when one is open) comes along.
#[tauri::command]
async fn attachment_look(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<yaca_core::picture::AttachmentLook, String> {
    let (handle, root) = resolve_picture_handle(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        let target = resolve_picture_target(handle, root, &path)?;
        Ok(yaca_core::picture::look(&target))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The image whole, for the viewer: the preview is too small to look into.
#[tauri::command]
async fn image_full(
    state: State<'_, AppState>,
    project: String,
    path: String,
    session: Option<String>,
) -> Result<String, String> {
    let (handle, root) = resolve_picture_handle(&state, &project, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        let target = resolve_picture_target(handle, root, &path)?;
        preview::load_image_data(&target)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Keeps an image pasted into the composer and returns its path from the
/// project root — the form every other attachment has (§7.2).
#[tauri::command]
async fn stash_image(
    app: tauri::AppHandle,
    project: String,
    data: String,
) -> Result<String, String> {
    let root = allowed_project(&app, &project)?;
    tauri::async_runtime::spawn_blocking(move || {
        let path = yaca_core::picture::stash_encoded(&root, &data).map_err(|e| e.to_string())?;
        let shown = path.strip_prefix(&root).unwrap_or(&path);
        Ok(shown.to_string_lossy().replace('\\', "/"))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) async fn pick_save_path(
    app: &tauri::AppHandle,
    default_name: &str,
    title: Option<&str>,
    filter: Option<(&str, &[&str])>,
) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt;

    let mut builder = app.dialog().file().set_file_name(default_name);
    if let Some(title) = title.filter(|s| !s.is_empty()) {
        builder = builder.set_title(title);
    }
    if let Some((name, extensions)) = filter {
        builder = builder.add_filter(name, extensions);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    builder.save_file(move |picked| {
        let _ = tx.send(picked);
    });
    let Some(picked) = rx.await.map_err(|_| "save dialog cancelled".to_string())? else {
        return Ok(None);
    };
    picked.into_path().map(Some).map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_image(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project: String,
    path: String,
    title: String,
    session: Option<String>,
) -> Result<bool, String> {
    let (handle, root) = resolve_picture_handle(&state, &project, session.as_deref())?;
    let source = tauri::async_runtime::spawn_blocking(move || {
        let source = resolve_picture_target(handle, root, &path)?;
        if !source.is_file() || !preview::is_supported_image(&source) {
            return Err("The source is not an image".into());
        }
        Ok::<_, String>(source)
    })
    .await
    .map_err(|e| e.to_string())??;
    let default_name = source
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("image.png")
        .to_string();
    let Some(destination) = pick_save_path(&app, &default_name, Some(&title), None).await? else {
        return Ok(false);
    };
    tauri::async_runtime::spawn_blocking(move || {
        save_copy_to(&source, &destination).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(true)
}

pub(crate) fn save_copy_to(
    source: &std::path::Path,
    destination: &std::path::Path,
) -> std::io::Result<()> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| std::io::Error::other("The destination must have a parent folder"))?;
    if source
        .canonicalize()
        .is_ok_and(|path| destination.canonicalize().is_ok_and(|target| target == path))
    {
        return Ok(());
    }
    // A failed copy must leave any existing destination intact, even if it aliases the source.
    let temporary = tempfile::NamedTempFile::new_in(parent)?.into_temp_path();
    std::fs::copy(source, &temporary)?;
    temporary.persist(destination)?;
    Ok(())
}

#[tauri::command]
async fn send_command(
    state: State<'_, AppState>,
    session: String,
    command: Command,
) -> Result<(), String> {
    chat(&state, &session)?
        .send(command)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn session_state(state: State<'_, AppState>, session: String) -> Option<SessionState> {
    chat(&state, &session).ok().map(|chat| chat.state())
}

/// A chat's row in the §9 list — the title for the header (§3) and the cost.
#[tauri::command]
fn session_meta(state: State<'_, AppState>, session: String) -> Option<SessionMeta> {
    chat(&state, &session).ok().and_then(|chat| chat.meta())
}

/// The name for the §9.1 greeting, taken from the operating system.
///
/// Yaca has no accounts, and asking for a name for the sake of one line is a
/// poor price for it. If none is found, the greeting goes without a name.
#[tauri::command]
fn user_name() -> Option<String> {
    let var = if cfg!(windows) { "USERNAME" } else { "USER" };
    std::env::var(var)
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

/// The window's commands answer the window's own webview and nothing else.
///
/// The browser column's pages live in the same window, and Tauri lets the
/// application's commands answer any page it counts as local: a page of the
/// browser that got there must not be able to read chats or start one. The
/// capabilities file limits the plugins' commands the same way.
fn only_the_window(
    handler: impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        if invoke.message.webview_ref().label() != "main" {
            invoke
                .resolver
                .reject("commands are for the Yaca window only");
            return true;
        }
        handler(invoke)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    // Before the builder: the webview opens its profile as the window is made.
    profile::adopt(&context.config().identifier);

    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("sent", |ctx, request, responder| {
            if ctx.webview_label() != "main" {
                responder.respond(
                    tauri::http::Response::builder()
                        .status(403)
                        .body(Vec::<u8>::new())
                        .unwrap_or_default(),
                );
                return;
            }
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(sent::response(Some(&app), request))
            });
        })
        .register_asynchronous_uri_scheme_protocol("preview", |ctx, request, responder| {
            if ctx.webview_label() != "main" {
                responder.respond(
                    tauri::http::Response::builder()
                        .status(403)
                        .body(Vec::<u8>::new())
                        .unwrap_or_default(),
                );
                return;
            }
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(preview::response(&app, request))
            });
        })
        .plugin(tauri_plugin_opener::init())
        // The update itself: the check is the core's (`update`), the download,
        // the signature and the install are the plugin's.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        // Geometry only. Decorations and visibility come from the config of
        // the platform the app runs on, and a saved value from another build
        // must not take the frame off or keep the window hidden.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(WINDOW_STATE)
                .build(),
        )
        .manage(AppState::new())
        .manage(browser::Browsers::default())
        .manage(computer_overlay::OverlayManager::new())
        .manage(remote::RemoteState::default())
        // Preferences before the first window draws anything: the shell holds
        // them (§10) and the toast watcher asks about them on every event.
        .setup(|app| {
            let loaded_prefs = config_dir()
                .ok()
                .map(|dir| AppSettings::load(&dir).prefs().clone())
                .unwrap_or_default();
            // Native zoom before the window is shown, so it never paints at
            // 100% first. A failure leaves the window at 100%, which is usable.
            if let Some(window) = app.get_webview_window("main") {
                if let Err(why) = window.set_zoom(loaded_prefs.ui_zoom_scale()) {
                    eprintln!("warning: could not apply saved zoom: {why}");
                }
                #[cfg(target_os = "windows")]
                if let Err(why) = keymenu::install(&window) {
                    eprintln!("warning: could not suppress Windows keymenu: {why}");
                }
                #[cfg(target_os = "macos")]
                macos_input::ensure_webview_first_responder(&window);
            }
            #[cfg(target_os = "macos")]
            macos_input::prepare_edit_menu(app.handle());
            app.state::<AppState>().set_prefs(loaded_prefs.clone());
            app.state::<computer_overlay::OverlayManager>()
                .init(app.handle().clone(), &loaded_prefs);
            if let Ok(dir) = config_dir() {
                let lsps = app.state::<AppState>().lsps(&dir);
                let projects: Vec<_> = AppSettings::load(&dir)
                    .projects()
                    .into_iter()
                    .map(std::path::Path::to_path_buf)
                    .collect();
                tauri::async_runtime::spawn_blocking(move || {
                    for project in projects {
                        if let Err(why) = lsps.project(&project) {
                            eprintln!("warning: {why}");
                        }
                    }
                });
                // The office skills Yaca ships with, into the human's own
                // folder. A folder that cannot be written is not a reason to
                // refuse to start: the chats work, only without the guides.
                if let Some(skills) = yaca_core::skills::user_dirs(&dir).into_iter().next() {
                    if let Err(why) = yaca_core::skills::bundled::install(&skills) {
                        eprintln!("warning: {why}");
                    }
                }
            }
            if let Err(why) = tray::setup(app.handle()) {
                eprintln!("warning: system tray unavailable: {why}");
            }
            update::watch(app.handle().clone());
            chats::watch(app.handle().clone());
            remote::start_saved(app.handle().clone());
            Ok(())
        })
        .on_menu_event(|app, event| {
            macos_input::on_menu_event(app, event.id().as_ref());
        })
        .on_window_event(|window, event| {
            tray::on_window_event(window, event);
            #[cfg(target_os = "macos")]
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Focused(true)) {
                if let Some(webview) = window.app_handle().get_webview_window("main") {
                    macos_input::ensure_webview_first_responder(&webview);
                }
            }
        })
        .invoke_handler(only_the_window(tauri::generate_handler![
            projects,
            project_entries::project_entries,
            project_entries::save_project_entry,
            project_entries::set_project_pinned,
            scratch_root,
            add_project,
            forget_project,
            startup::project_startup,
            startup::remember_startup,
            open_project,
            close_chat,
            attach_chats,
            providers::providers,
            providers::save_provider,
            providers::delete_provider,
            providers::ask_provider,
            providers::pick_current_models,
            providers::enable_model,
            providers::openrouter_model_endpoints,
            user_name,
            send_command,
            session_state,
            session_meta,
            list_sessions,
            search_sessions,
            rename_session,
            set_session_pinned,
            delete_session,
            duplicate_session,
            export_session,
            session_feed,
            project_commands,
            project_skills,
            list_plugins,
            plugins::preview_plugin,
            plugins::install_reviewed_plugin,
            plugins::discard_plugin_preview,
            plugins::inspect_install_source,
            plugins::confirm_plugin_install,
            plugins::confirm_marketplace_install,
            plugins::confirm_skills_install,
            plugins::discover_catalog,
            plugins::search_remote_skills,
            plugins::list_installed_skills,
            plugins::update_installed_skill,
            plugins::remove_installed_skill,
            plugins::prefer_plugin_copy,
            plugins::ignore_plugin_duplicates,
            plugins::open_plugins_folder,
            plugins::reveal_marketplace_dir,
            plugins::read_skill_doc,
            set_plugin_enabled,
            list_marketplaces,
            add_marketplace,
            remove_marketplace,
            refresh_marketplace,
            marketplace_catalog,
            install_plugin,
            update_plugin,
            uninstall_plugin,
            attachment_look,
            installed_shells,
            image_full,
            save_image,
            preview::workspace_file_info,
            preview::save_workspace_file,
            files::fs_list_dir,
            files::fs_search_files,
            files::fs_read_file,
            files::fs_git_status,
            files::fs_git_diff,
            files::fs_session_diff,
            files::fs_create_file,
            files::fs_create_dir,
            files::fs_rename,
            files::fs_delete,
            files::fs_full_path,
            files::fs_reveal_in_explorer,
            sent::sent_image_data,
            sent::sent_preview,
            sent::save_sent_file,
            presented::reveal_presented_file,
            presented::open_presented_file,
            presented::save_presented_file_as,
            presented::check_presented_files_status,
            stash_image,
            providers::discover_models,
            providers::set_api_key,
            providers::forget_api_key,
            providers::api_key_source,
            providers::search_key_source,
            providers::models,
            providers::model_residency,
            providers::chatgpt_auth_status,
            providers::chatgpt_sign_in,
            providers::chatgpt_cancel_sign_in,
            providers::chatgpt_set_active_profile,
            providers::chatgpt_logout,
            routing::routing_status,
            routing::routing_text,
            routing::save_routing,
            routing::remove_routing,
            decision::decision_settings,
            decision::save_decision_settings,
            decision::probe_decision_model,
            prefs::preferences,
            prefs::set_preferences,
            computer_overlay::computer_overlay_supported,
            computer_overlay::set_computer_overlay_labels,
            computer_overlay::computer_overlay_preview,
            computer_overlay::computer_overlay_preview_active,
            computer_overlay::cua_driver_status,
            tray::set_tray_labels,
            macos_input::set_macos_help_menu,
            update::check_for_updates,
            update::update_status,
            update::install::install_app_update,
            update::install::install_status,
            project::project_settings,
            project::global_models,
            project::save_global_models,
            project::project_instructions_preview,
            project::open_project_instructions,
            project::save_project_settings,
            project::project_memory_list,
            project::project_memory_save,
            project::project_memory_delete,
            project::project_instructions,
            project::shadow_excluded_dirs,
            mcp::global_mcp_servers,
            mcp::save_global_mcp_servers,
            mcp::project_mcp_file,
            mcp::session_mcp,
            browser::browser_supported,
            browser::browser_states,
            browser::browser_place,
            browser::browser_open,
            browser::browser_go,
            browser::browser_external,
            browser::browser_devtools,
            browser::browser_viewport,
            browser::browser_tab,
            browser::browser_control,
            browser::browser_project_docs,
            browser::browser_zoom,
            browser::browser_screenshot,
            browser::browser_chat_context,
            remote::remote_status,
            remote::set_remote,
            remote::remote_pairing,
            remote::revoke_device,
            sandbox::sandbox_status,
            verify::verify_subscribe,
            verify::verify_abort,
            verify::verify_ack_frame,
            verify::verify_settings,
            verify::save_verify_settings,
            verify::verify_artifact_data,
        ]))
        .build(context)
        .expect("could not start the application")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if matches!(event, tauri::RunEvent::Ready) {
                macos_input::ensure_edit_menu_dictation(app);
            }
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                for (handle, _) in app.state::<AppState>().live() {
                    handle.abort_verify_now();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::resolve_project_file;

    #[test]
    fn project_file_resolution_rejects_traversal_absolute_and_escaping_symlinks() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("project");
        std::fs::create_dir_all(root.join("images")).unwrap();
        let inside = root.join("images/ok.png");
        std::fs::write(&inside, b"ok").unwrap();
        let outside = base.path().join("outside.png");
        std::fs::write(&outside, b"secret").unwrap();

        assert_eq!(
            resolve_project_file(&root, "images/ok.png").unwrap(),
            std::fs::canonicalize(&inside).unwrap()
        );
        assert!(resolve_project_file(&root, "").is_err());
        assert!(resolve_project_file(&root, "   ").is_err());
        assert!(resolve_project_file(&root, "../outside.png").is_err());
        assert!(resolve_project_file(&root, "images/../../outside.png").is_err());
        assert!(resolve_project_file(&root, outside.to_str().unwrap()).is_err());
        assert!(resolve_project_file(&root, inside.to_str().unwrap()).is_err());

        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&outside, root.join("escape.png"));
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&outside, root.join("escape.png"));
        if linked.is_ok() {
            assert!(resolve_project_file(&root, "escape.png").is_err());
        }
    }
}
