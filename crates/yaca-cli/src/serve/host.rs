//! The host `yaca serve` gives the remote server: the projects it was started
//! with, and the chats it runs for a phone.
//!
//! Live chats are kept here in the order they were opened, as the window keeps
//! them. Recorded chats are not kept at all: they are read from the chats folder
//! the window reads too, so a chat a phone starts shows up in the window's list.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use yaca_core::event::AgentEvent;
use yaca_core::id::SessionId;
use yaca_core::provider::registry::{self, Providers};
use yaca_core::router::attach::{self, Status};
use yaca_core::store::{self, SessionStore};
use yaca_core::usage::ModelInfo;
use yaca_core::{Command, SessionHandle, SessionMeta};
use yaca_remote::protocol::Startup;
use yaca_remote::{Host, LiveChat};

use crate::session_config::{session_config, Choice, ComputerUseChoice};

/// The folders the server is started with, canonical, in the order given, with
/// repeats dropped. A folder that is not there is an error at start, rather than
/// a phone's list that quietly lacks it.
pub fn canonical_projects(requested: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut projects: Vec<PathBuf> = Vec::new();
    for path in requested {
        let canon = std::fs::canonicalize(path).with_context(|| {
            format!(
                "project {} does not exist or cannot be opened",
                path.display()
            )
        })?;
        if !canon.is_dir() {
            bail!("project {} is not a folder", path.display());
        }
        if !projects.contains(&canon) {
            projects.push(canon);
        }
    }
    Ok(projects)
}

/// A served folder as the phone lists it. `canonicalize` gives Windows paths a
/// verbatim prefix, `\\?\C:\Kod`, which the core's store takes off as well; the
/// phone is shown the path a person writes.
pub fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    }
}

struct RunningChat {
    chat: LiveChat,
    stop: CancellationToken,
}

pub struct CliHost {
    /// Canonical, as [`canonical_projects`] makes them.
    projects: Vec<PathBuf>,
    computer_use: ComputerUseChoice,
    sandbox: bool,
    sandbox_network: yaca_core::NetworkMode,
    lsps: Mutex<Option<Arc<yaca_core::lsp::runtime::Registry>>>,
    /// Serializes concurrent chat starts so two phones opening the same
    /// recorded chat get one live chat without holding `live` across startup.
    opening: tokio::sync::Mutex<()>,
    live: Mutex<Vec<RunningChat>>,
    changed: watch::Sender<u64>,
}

impl Drop for CliHost {
    fn drop(&mut self) {
        for running in lock(&self.live).iter() {
            running.stop.cancel();
        }
    }
}

impl CliHost {
    pub fn new(
        projects: Vec<PathBuf>,
        computer_use: ComputerUseChoice,
        sandbox: bool,
        sandbox_network: yaca_core::NetworkMode,
    ) -> Self {
        let (changed, _) = watch::channel(0);
        Self {
            projects,
            computer_use,
            sandbox,
            sandbox_network,
            lsps: Mutex::new(None),
            opening: tokio::sync::Mutex::new(()),
            live: Mutex::new(Vec::new()),
            changed,
        }
    }

    fn lsps(&self) -> Result<Arc<yaca_core::lsp::runtime::Registry>, String> {
        let mut slot = lock(&self.lsps);
        if let Some(registry) = slot.as_ref() {
            return Ok(registry.clone());
        }
        let dir = registry::config_dir().map_err(|e| e.to_string())?;
        let registry = Arc::new(yaca_core::lsp::runtime::Registry::new(dir));
        *slot = Some(registry.clone());
        Ok(registry)
    }

    /// The served folder that `project` names, however it is spelled: a trailing
    /// separator or a `.` segment names the same folder. Anything else is refused
    /// with the same words, so a phone cannot tell an unserved folder from a
    /// folder that is not there.
    fn served(&self, project: &str) -> Result<&Path, String> {
        let not_served = || format!("this host does not serve {project}");
        let wanted = std::fs::canonicalize(project).map_err(|_| not_served())?;
        self.projects
            .iter()
            .find(|served| **served == wanted)
            .map(PathBuf::as_path)
            .ok_or_else(not_served)
    }

    fn bump(&self) {
        self.changed
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    fn register_chat(&self, handle: Arc<SessionHandle>, project: String) -> LiveChat {
        let stop = CancellationToken::new();
        let initial_busy = handle.state().busy;
        let events = handle.subscribe();
        tokio::spawn(watch_chat_meta(
            Arc::downgrade(&handle),
            events,
            stop.clone(),
            self.changed.clone(),
            initial_busy,
        ));
        let chat = LiveChat { handle, project };
        {
            let mut live = lock(&self.live);
            if let Some(pos) = live
                .iter()
                .position(|running| running.chat.handle.id() == chat.handle.id())
            {
                let replaced = live.remove(pos);
                replaced.stop.cancel();
            }
            live.push(RunningChat {
                chat: chat.clone(),
                stop,
            });
        }
        self.bump();
        chat
    }
    pub(crate) async fn shutdown(&self) {
        let chats: Vec<RunningChat> = std::mem::take(&mut *lock(&self.live));
        for running in chats {
            running.stop.cancel();
            let _ = running.chat.handle.send(Command::Cancel).await;
        }
        self.bump();
    }
}

#[async_trait]
impl Host for CliHost {
    fn name(&self) -> String {
        yaca_remote::host::machine_name()
    }

    fn projects(&self) -> Result<Vec<String>, String> {
        Ok(self.projects.iter().map(|p| shown(p)).collect())
    }

    fn sessions(&self, project: &str) -> Result<Vec<SessionMeta>, String> {
        Ok(recorded(self.served(project)?)?.list())
    }

    fn feed(&self, project: &str, session: &SessionId) -> Result<Vec<AgentEvent>, String> {
        Ok(recorded(self.served(project)?)?.feed(session))
    }

    fn models(&self) -> Result<Vec<ModelInfo>, String> {
        let dir = registry::config_dir().map_err(|e| e.to_string())?;
        let providers = Providers::load(&dir).map_err(|e| e.to_string())?;
        let mut models: Vec<ModelInfo> = providers
            .all_models()
            .into_iter()
            .filter(|m| !m.decision && m.provider_id != registry::DECISION_ID)
            .collect();
        // The router is listed beside the providers' models when its file is
        // usable, as the window's switcher lists it (`routing::offered` there).
        if let Status::Ready(router) = attach::status(&dir, &providers) {
            models.push(*router);
        }
        Ok(models)
    }

    async fn open_chat(
        &self,
        project: &str,
        resume: Option<SessionId>,
        startup: Option<Startup>,
    ) -> Result<LiveChat, String> {
        let root = self.served(project)?.to_path_buf();
        let name = shown(&root);
        let _opening = self.opening.lock().await;
        if let Some(id) = &resume {
            if let Some(running) = self.chat(id) {
                if running.project != name {
                    return Err(format!("there is no recorded chat {id} in {name}"));
                }
                return Ok(running);
            }
            if recorded(&root)?.meta(id).is_none() {
                return Err(format!("there is no recorded chat {id} in {name}"));
            }
        }
        let lsp_registry = self.lsps()?;
        let (config, provider) = session_config(
            &root,
            choice_for(
                startup,
                resume,
                Some(lsp_registry),
                self.computer_use.clone(),
                self.sandbox,
                self.sandbox_network,
            ),
        )
        .map_err(|e| format!("{e:#}"))?;
        let handle = yaca_core::spawn(config, provider).map_err(|e| e.to_string())?;
        Ok(self.register_chat(Arc::new(handle), name))
    }

    fn live_chats(&self) -> Vec<LiveChat> {
        lock(&self.live)
            .iter()
            .map(|running| running.chat.clone())
            .collect()
    }

    fn chat(&self, session: &SessionId) -> Option<LiveChat> {
        lock(&self.live)
            .iter()
            .find(|running| running.chat.handle.id() == session)
            .map(|running| running.chat.clone())
    }

    async fn close_chat(&self, session: &SessionId) -> Result<(), String> {
        let closed = {
            let mut live = lock(&self.live);
            let index = live
                .iter()
                .position(|running| running.chat.handle.id() == session);
            index.map(|i| live.remove(i))
        };
        if let Some(running) = closed {
            running.stop.cancel();
            // Cancel before the handle goes: otherwise the started turn would
            // finish its work and only then notice that nobody is waiting for
            // it. The window does the same.
            let _ = running.chat.handle.send(Command::Cancel).await;
            self.bump();
        }
        Ok(())
    }

    fn chats_changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
}

/// The choice a phone's start makes. With a `startup`, the four the desktop's
/// home screen makes; without one, the project's settings decide. Every chat
/// `yaca serve` starts is journaled, so it can be resumed and is listed by the
/// window.
fn choice_for(
    startup: Option<Startup>,
    resume: Option<SessionId>,
    lsp_registry: Option<Arc<yaca_core::lsp::runtime::Registry>>,
    computer_use: ComputerUseChoice,
    sandbox: bool,
    sandbox_network: yaca_core::NetworkMode,
) -> Choice {
    let (provider, model, mode, effort) = match startup {
        Some(s) => (s.provider, s.model, Some(s.mode), Some(s.effort)),
        None => (String::new(), String::new(), None, None),
    };
    Choice {
        provider,
        model,
        mode,
        effort,
        resume,
        journal: true,
        isolate: false,
        additional_roots: Vec::new(),
        lsp_registry,
        auto_compact: true,
        sandbox,
        sandbox_network,
        computer_use,
        budget: None,
        contract: None,
        checkpoints: true,
        keep_background_processes: false,
        headless: false,
        no_lsp: false,
        no_bundled_skills: false,
        web_search: true,
    }
}

fn recorded(root: &Path) -> Result<SessionStore, String> {
    let chats = store::chats_dir().map_err(|e| e.to_string())?;
    Ok(SessionStore::open(&chats, root))
}

/// The lock guards a list that is only ever swapped whole, so a poisoned one
/// still holds a consistent list.
fn lock<T>(list: &Mutex<T>) -> MutexGuard<'_, T> {
    list.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bumps `changed` whenever a chat's title or busy status changes so remote
/// clients learn about live updates without polling.
async fn watch_chat_meta(
    weak: Weak<SessionHandle>,
    mut events: Receiver<AgentEvent>,
    stop: CancellationToken,
    changed: watch::Sender<u64>,
    mut last_busy: bool,
) {
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            received = events.recv() => match received {
                Ok(event) => {
                    let Some(handle) = weak.upgrade() else { break };
                    let busy = handle.state().busy;
                    let title_set = matches!(event, AgentEvent::TitleSet { .. });
                    if title_set || busy != last_busy {
                        last_busy = busy;
                        changed.send_modify(|count| *count = count.wrapping_add(1));
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    let Some(handle) = weak.upgrade() else { break };
                    last_busy = handle.state().busy;
                    changed.send_modify(|count| *count = count.wrapping_add(1));
                }
                Err(RecvError::Closed) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::MAIN_SEPARATOR;

    use super::*;

    fn temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temporary folder")
    }

    fn host_serving(folder: &Path) -> CliHost {
        CliHost::new(
            canonical_projects(&[folder.to_path_buf()]).unwrap(),
            ComputerUseChoice::default(),
            false,
            yaca_core::NetworkMode::Offline,
        )
    }

    #[test]
    fn a_served_folder_matches_with_a_trailing_separator_or_a_dot_segment() {
        let dir = temp_dir();
        let host = host_serving(dir.path());
        let trailing = format!("{}{MAIN_SEPARATOR}", dir.path().display());
        let dotted = dir.path().join(".");
        assert!(host.served(&trailing).is_ok());
        assert!(host.served(&dotted.display().to_string()).is_ok());
        assert!(host.served(&dir.path().display().to_string()).is_ok());
    }

    #[test]
    fn an_unserved_folder_is_refused_in_the_same_words_as_a_missing_one() {
        let served = temp_dir();
        let other = temp_dir();
        let host = host_serving(served.path());
        let unserved = other.path().display().to_string();
        assert_eq!(
            host.served(&unserved).unwrap_err(),
            format!("this host does not serve {unserved}")
        );
        let missing = served.path().join("not-there").display().to_string();
        assert_eq!(
            host.served(&missing).unwrap_err(),
            format!("this host does not serve {missing}")
        );
    }

    #[test]
    fn a_parent_of_a_served_folder_is_not_served() {
        let dir = temp_dir();
        let child = dir.path().join("child");
        std::fs::create_dir(&child).unwrap();
        let host = host_serving(&child);
        assert!(host.served(&dir.path().display().to_string()).is_err());
    }

    #[test]
    fn the_projects_are_listed_in_the_order_given_without_repeats() {
        let a = temp_dir();
        let b = temp_dir();
        let projects = canonical_projects(&[
            b.path().to_path_buf(),
            a.path().to_path_buf(),
            b.path().join("."),
        ])
        .unwrap();
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0], std::fs::canonicalize(b.path()).unwrap());
        assert_eq!(projects[1], std::fs::canonicalize(a.path()).unwrap());
    }

    #[test]
    fn a_folder_that_is_not_there_is_an_error_at_start() {
        let dir = temp_dir();
        let missing = dir.path().join("gone");
        let error = canonical_projects(&[missing]).unwrap_err();
        assert!(error.to_string().contains("does not exist"), "{error}");
    }

    #[test]
    fn a_file_is_not_a_project() {
        let dir = temp_dir();
        let file = dir.path().join("note.txt");
        std::fs::write(&file, b"x").unwrap();
        let error = canonical_projects(&[file]).unwrap_err();
        assert!(error.to_string().contains("is not a folder"), "{error}");
    }

    #[test]
    fn the_listed_name_drops_the_verbatim_prefix_windows_adds() {
        assert_eq!(shown(Path::new(r"\\?\C:\Kod")), r"C:\Kod");
        assert_eq!(
            shown(Path::new(r"\\?\UNC\server\share\dir")),
            r"\\server\share\dir"
        );
        assert_eq!(shown(Path::new("/home/me/project")), "/home/me/project");
    }

    #[test]
    fn a_chat_without_a_startup_leaves_the_project_in_charge() {
        let choice = choice_for(
            None,
            None,
            None,
            ComputerUseChoice::default(),
            false,
            yaca_core::NetworkMode::Offline,
        );
        assert!(choice.provider.is_empty() && choice.model.is_empty());
        assert!(choice.mode.is_none() && choice.effort.is_none());
        assert!(choice.journal);
    }

    #[test]
    fn chats_share_one_lsp_registry() {
        let dir = temp_dir();
        let host = host_serving(dir.path());
        let first = host.lsps().unwrap();
        let second = host.lsps().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[tokio::test]
    async fn chats_changed_ticks_on_busy_and_title_set() {
        use std::time::Duration;
        use yaca_core::provider::mock::{script_text, script_tool_call, MockProvider, Turn};
        use yaca_core::SessionConfig;

        let project = temp_dir();
        let journal = temp_dir();
        let host = host_serving(project.path());
        let mut changed = host.chats_changed();

        let provider = Arc::new(
            MockProvider::new(vec![
                Turn::Events(script_tool_call(
                    "call_title",
                    "SetTitle",
                    serde_json::json!({ "title": "Parsing dates" }),
                )),
                Turn::Events(script_text("Done.")),
            ])
            .with_gap(Duration::from_millis(25)),
        );
        let mut config = SessionConfig::new(project.path());
        config.journal = Some(journal.path().to_path_buf());
        let handle = Arc::new(yaca_core::spawn(config, provider).unwrap());
        let session_id = handle.id().clone();

        host.register_chat(Arc::clone(&handle), shown(project.path()));
        tokio::time::timeout(Duration::from_secs(2), changed.changed())
            .await
            .unwrap()
            .unwrap();

        handle
            .send(Command::SendMessage {
                text: "hello".into(),
                attachments: Vec::new(),
            })
            .await
            .unwrap();

        let mut saw_busy = false;
        let mut saw_title = false;
        let mut saw_idle_after_title = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !(saw_busy && saw_title && saw_idle_after_title) {
            tokio::time::timeout_at(deadline, changed.changed())
                .await
                .expect("timed out waiting for chats_changed notification")
                .unwrap();
            let busy = handle.state().busy;
            let title = handle.meta().map(|m| m.title).unwrap_or_default();
            if busy {
                saw_busy = true;
            }
            if title == "Parsing dates" {
                saw_title = true;
                if !busy {
                    saw_idle_after_title = true;
                }
            }
        }

        host.close_chat(&session_id).await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), changed.changed())
            .await
            .unwrap()
            .unwrap();
        assert!(host.live_chats().is_empty());
    }
}
