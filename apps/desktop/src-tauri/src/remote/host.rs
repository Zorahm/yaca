//! The window as a [`Host`] of the remote server: the projects, recorded chats and
//! live chats the window shows, so a turn started at the desk can be answered from
//! the phone and the other way round.
//!
//! Every method calls the code the window's commands call, so the phone and the
//! window never list different things. The one thing the window does not need is
//! the guard against opening a live chat twice: the window keeps its own list of
//! chats and checks it, the phone has no such list, so [`DesktopHost::open_chat`]
//! checks the table instead.

use std::path::Path;

use async_trait::async_trait;
use tauri::{AppHandle, Manager};
use tokio::sync::{watch, Mutex};
use yaca_core::event::AgentEvent;
use yaca_core::id::SessionId;
use yaca_core::usage::ModelInfo;
use yaca_core::SessionMeta;
use yaca_remote::host::{Host, LiveChat};
use yaca_remote::protocol::Startup as RemoteStartup;

use crate::browser::Browsers;
use crate::startup::Startup;
use crate::state::AppState;
use crate::{chats, store};

pub struct DesktopHost {
    app: AppHandle,
    /// Held across a resume check and the open that follows it. Two phones asking
    /// for the same recorded chat at once must end with one live chat: two
    /// sessions on one journal would write into it twice.
    opening: Mutex<()>,
}

impl DesktopHost {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            opening: Mutex::new(()),
        }
    }

    fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn allowed_project(&self, project: &str) -> Result<(), String> {
        let target = crate::project_path(project)?;
        let registered = crate::projects()?;
        if !is_registered_project(&target, &registered) {
            return Err(format!("unregistered project: {project}"));
        }
        Ok(())
    }
}

fn is_registered_project(target: &Path, projects: &[String]) -> bool {
    let Ok(target) = std::fs::canonicalize(target) else {
        return false;
    };
    projects
        .iter()
        .any(|project| crate::project_path(project).is_ok_and(|registered| registered == target))
}

#[async_trait]
impl Host for DesktopHost {
    fn name(&self) -> String {
        yaca_remote::host::machine_name()
    }

    fn projects(&self) -> Result<Vec<String>, String> {
        crate::projects()
    }

    fn sessions(&self, project: &str) -> Result<Vec<SessionMeta>, String> {
        self.allowed_project(project)?;
        Ok(store(project)?.list())
    }

    fn feed(&self, project: &str, session: &SessionId) -> Result<Vec<AgentEvent>, String> {
        self.allowed_project(project)?;
        Ok(store(project)?.feed(session))
    }

    fn models(&self) -> Result<Vec<ModelInfo>, String> {
        let mut all = crate::providers::models()?;
        all.retain(|m| !m.decision && m.provider_id != yaca_core::provider::registry::DECISION_ID);
        Ok(all)
    }

    async fn open_chat(
        &self,
        project: &str,
        resume: Option<SessionId>,
        startup: Option<RemoteStartup>,
    ) -> Result<LiveChat, String> {
        self.allowed_project(project)?;
        let _opening = self.opening.lock().await;
        if let Some(id) = &resume {
            // Already running: hand back the live one only when it belongs to `project`.
            if let Some(live) = self.chat(id) {
                let same_project = crate::project_path(&live.project)
                    .ok()
                    .zip(crate::project_path(project).ok())
                    .is_some_and(|(a, b)| a == b);
                if !same_project {
                    return Err(format!("session {id} does not belong to {project}"));
                }
                return Ok(live);
            }
        }
        let startup = startup.map(|s| Startup {
            mode: s.mode,
            provider: s.provider,
            model: s.model,
            effort: s.effort,
        });
        let handle = chats::open_chat(
            &self.app,
            project.to_owned(),
            resume.map(|id| id.as_str().to_owned()),
            startup,
        )
        .await?;
        Ok(LiveChat {
            handle,
            project: project.to_owned(),
        })
    }

    fn live_chats(&self) -> Vec<LiveChat> {
        self.state()
            .live()
            .into_iter()
            .map(|(handle, project)| LiveChat { handle, project })
            .collect()
    }

    fn chat(&self, session: &SessionId) -> Option<LiveChat> {
        self.live_chats()
            .into_iter()
            .find(|chat| chat.handle.id() == session)
    }

    async fn close_chat(&self, session: &SessionId) -> Result<(), String> {
        chats::close(&self.state(), &self.app.state::<Browsers>(), session).await;
        Ok(())
    }

    fn chats_changed(&self) -> watch::Receiver<u64> {
        self.state().chats_changed()
    }
}

#[cfg(test)]
mod tests {
    use super::is_registered_project;

    #[test]
    fn unregistered_directory_is_rejected() {
        let registered = tempfile::tempdir().unwrap();
        let unregistered = tempfile::tempdir().unwrap();
        let projects = vec![registered.path().to_string_lossy().into_owned()];

        assert!(is_registered_project(registered.path(), &projects));
        assert!(!is_registered_project(unregistered.path(), &projects));
        assert!(!is_registered_project(&unregistered.path().join("missing"), &projects));
    }
}
