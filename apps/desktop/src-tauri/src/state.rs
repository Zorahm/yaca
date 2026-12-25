//! What the shell holds: the chats that are open right now.
//!
//! Several at once, in one project or in many. The core never held one at a
//! time — `spawn` hands back an independent session with its own id, its own
//! event channel and its own store — so all that stood in the way was this
//! table having room for a single entry.
//!
//! Nothing here is the «current» chat. Which one the window is showing is a
//! question about the window, and the window answers it; commands name the
//! session they are for. A shell that also had an opinion would be a second
//! source of truth, and the two would part ways on the first switch.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use yaca_core::event::AgentEvent;
use yaca_core::id::SessionId;
use yaca_core::{Attach, Replay, SessionHandle};

use crate::prefs::Preferences;

/// A live chat: the core session and the bridge pumping its events out.
struct Chat {
    handle: Arc<SessionHandle>,
    /// The project as the window named it when it opened the chat. A window that
    /// was reloaded asks for it back, and the session's own spelling of the path
    /// is not necessarily the one the window files its chats under.
    project: String,
    /// Which bridge of this chat is current. Counted up each time the window
    /// attaches again; see [`crate::bridge`].
    epoch: u32,
    /// When it was opened, counting from the first. A table keyed by id has no
    /// order of its own, and a window that attaches again should list its chats
    /// the way it did before.
    seq: u64,
    /// Stops this chat's webview-scoped jobs (`bridge::pump` and `notify::watch`),
    /// rotated on webview reload in [`AppState::rebind_all`].
    bridge: CancellationToken,
    /// Stops this chat's session-scoped jobs (`computer_overlay::watch` and
    /// `watch_chat_meta`), kept alive across webview reloads until `close`.
    session_stop: CancellationToken,
}

pub struct AppState {
    lsps: Mutex<Option<Arc<yaca_core::lsp::runtime::Registry>>>,
    chats: Mutex<HashMap<SessionId, Chat>>,
    opened: AtomicU64,
    /// Counts every chat put in or taken out of `chats`. A watch and not a
    /// broadcast: a receiver that falls behind sees the latest count and nothing
    /// is queued up for it, and the list itself is always read from `chats`.
    changed: watch::Sender<u64>,
    /// Preferences as they are right now (§10).
    ///
    /// A copy of what is on disk, kept because the toast watcher asks about
    /// notifications on every event and reading a file there would put the
    /// disk in the path of a permission request. The file stays the truth;
    /// this is refreshed by the same command that writes it.
    prefs: Mutex<Preferences>,
    /// The last answer of the update check, so a window opened later (the
    /// settings one) sees what the first window was told.
    update: Mutex<Option<yaca_core::update::UpdateCheck>>,
    /// How far the install of a newer release has got. Here for the same reason:
    /// the window that asked is not the one that stays open, and a reload in
    /// the middle of a download must not lose it.
    install: Mutex<crate::update::UpdateInstall>,
    /// Canonical paths explicitly delivered by `Send` in live or replayed
    /// sessions, normalized via [`crate::presented::normalize_key`].
    presented: Mutex<HashSet<String>>,
}

impl AppState {
    pub fn new() -> Self {
        AppState {
            lsps: Mutex::default(),
            chats: Mutex::default(),
            opened: AtomicU64::new(0),
            changed: watch::channel(0).0,
            prefs: Mutex::default(),
            update: Mutex::default(),
            install: Mutex::default(),
            presented: Mutex::default(),
        }
    }

    /// Records every `FileSent` canonical path present in `events` so the shell
    /// allows reveal/open/save/status actions only for workspace files or files
    /// actually delivered by the tool.
    pub fn record_presented_events(&self, events: &[AgentEvent]) {
        let mut keys = Vec::new();
        for event in events {
            if let AgentEvent::FileSent { file } = event {
                if let Some(path) = file.canonical_path.as_deref() {
                    if let Some(key) = crate::presented::normalize_key_str(path) {
                        keys.push(key);
                    }
                }
            }
        }
        if !keys.is_empty() {
            let mut set = self.presented.lock().unwrap_or_else(|e| e.into_inner());
            set.extend(keys);
        }
    }

    pub fn presented_keys(&self) -> HashSet<String> {
        self.presented
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn lsps(&self, config: &std::path::Path) -> Arc<yaca_core::lsp::runtime::Registry> {
        self.lsps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(|| {
                Arc::new(yaca_core::lsp::runtime::Registry::new(config.to_path_buf()))
            })
            .clone()
    }

    /// Wakes whenever a chat is opened or closed, by the window or by the remote
    /// host. The value is only a counter; the list is [`AppState::live`].
    pub fn chats_changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// The chats running right now, in the order they were opened, with the
    /// project each was opened in as the window named it.
    pub fn live(&self) -> Vec<(Arc<SessionHandle>, String)> {
        let chats = self.chats.lock().unwrap_or_else(|e| e.into_inner());
        let mut in_order: Vec<&Chat> = chats.values().collect();
        in_order.sort_by_key(|chat| chat.seq);
        in_order
            .into_iter()
            .map(|chat| (chat.handle.clone(), chat.project.clone()))
            .collect()
    }

    pub fn prefs(&self) -> Preferences {
        self.prefs.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_prefs(&self, prefs: Preferences) {
        *self.prefs.lock().unwrap_or_else(|e| e.into_inner()) = prefs;
    }

    pub fn update(&self) -> Option<yaca_core::update::UpdateCheck> {
        self.update.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_update(&self, check: yaca_core::update::UpdateCheck) {
        *self.update.lock().unwrap_or_else(|e| e.into_inner()) = Some(check);
    }

    pub fn install(&self) -> crate::update::UpdateInstall {
        self.install.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_install(&self, install: crate::update::UpdateInstall) {
        *self.install.lock().unwrap_or_else(|e| e.into_inner()) = install;
    }

    /// Puts the install back to idle if `stale` says so of its current state,
    /// and hands back the idle state to broadcast. One step under the lock, so
    /// a progress message that lands in between is not wiped.
    pub fn reset_install_if(
        &self,
        stale: impl FnOnce(&crate::update::UpdateInstall) -> bool,
    ) -> Option<crate::update::UpdateInstall> {
        let mut install = self.install.lock().unwrap_or_else(|e| e.into_inner());
        if !stale(&install) {
            return None;
        }
        *install = crate::update::UpdateInstall::default();
        Some(install.clone())
    }

    pub fn chat(&self, id: &SessionId) -> Option<Arc<SessionHandle>> {
        self.chats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(|c| c.handle.clone())
    }

    /// Puts a chat in the table and raises its bridge.
    ///
    /// The same id twice means the same session was opened again; the previous
    /// bridge and watchers are cancelled as the entry is replaced, and a
    /// distinct replaced handle receives `Command::Cancel` so it stops cleanly.
    pub fn open(&self, handle: Arc<SessionHandle>, project: String, app: &tauri::AppHandle) {
        let stop = CancellationToken::new();
        let session_stop = CancellationToken::new();
        let id = handle.id().clone();
        tokio::spawn(crate::bridge::pump(
            app.clone(),
            handle.subscribe(),
            stop.clone(),
            crate::EVENT_CHANNEL,
            id.clone(),
            0,
        ));
        // The toast of §15 listens to the same stream separately: the bridge is about transport,
        // the watcher is about notifications, and folding them into one file would mean
        // mixing two responsibilities.
        tokio::spawn(crate::notify::watch(
            app.clone(),
            handle.subscribe(),
            stop.clone(),
        ));
        tokio::spawn(crate::computer_overlay::watch(
            app.clone(),
            id.clone(),
            handle.subscribe(),
            session_stop.clone(),
        ));
        let initial_busy = handle.state().busy;
        tokio::spawn(watch_chat_meta(
            handle.clone(),
            handle.subscribe(),
            session_stop.clone(),
            self.changed.clone(),
            initial_busy,
        ));

        let chat = Chat {
            handle: handle.clone(),
            project,
            epoch: 0,
            seq: self.opened.fetch_add(1, Ordering::Relaxed),
            bridge: stop,
            session_stop,
        };
        if let Some(old) = self
            .chats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, chat)
        {
            old.bridge.cancel();
            old.session_stop.cancel();
            if !Arc::ptr_eq(&old.handle, &handle) {
                tauri::async_runtime::spawn(async move {
                    let _ = old.handle.send(yaca_core::Command::Cancel).await;
                });
            }
        }
        self.changed.send_modify(|count| *count += 1);
    }

    /// Takes the chat out of the table. The handle comes back so the caller
    /// can stop the turn before letting go of it — dropping is what ends the
    /// session, and with it the background commands it started (§6.5).
    pub fn close(&self, id: &SessionId) -> Option<Arc<SessionHandle>> {
        let chat = self
            .chats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)?;
        chat.bridge.cancel();
        chat.session_stop.cancel();
        self.changed.send_modify(|count| *count += 1);
        Some(chat.handle)
    }

    /// Puts a new bridge in place of the old one for every chat that is open.
    ///
    /// The webview reloads and the sessions do not: they go on with their turns,
    /// their commands and their questions, and the window that comes back has
    /// lost only its feed. This is what hands it a way to get the feed back: each
    /// chat is stood at a point in its stream, and the bridge carries everything
    /// after that point while [`Rebound::replay`] is everything before.
    ///
    /// The old bridge is cancelled first and the epoch moves on, so a frame of
    /// the old one that is still on its way is told apart from the new ones and
    /// not folded twice.
    pub fn rebind_all(&self, app: &tauri::AppHandle) -> Vec<Rebound> {
        let mut chats = self.chats.lock().unwrap_or_else(|e| e.into_inner());
        let mut in_order: Vec<(&SessionId, &mut Chat)> = chats.iter_mut().collect();
        in_order.sort_by_key(|(_, chat)| chat.seq);
        in_order
            .into_iter()
            .map(|(id, chat)| {
                chat.bridge.cancel();
                let stop = CancellationToken::new();
                chat.bridge = stop.clone();
                chat.epoch += 1;

                let Attach { events, replay } = chat.handle.attach();
                tokio::spawn(crate::bridge::pump(
                    app.clone(),
                    events,
                    stop.clone(),
                    crate::EVENT_CHANNEL,
                    id.clone(),
                    chat.epoch,
                ));
                // Watching the toasts starts over with the bridge: the one that
                // was cancelled took its own stop token with it. `computer_overlay::watch`
                // and `watch_chat_meta` stay on `chat.session_stop` so reloads never disarm Esc.
                tokio::spawn(crate::notify::watch(
                    app.clone(),
                    chat.handle.subscribe(),
                    stop,
                ));

                Rebound {
                    handle: chat.handle.clone(),
                    project: chat.project.clone(),
                    epoch: chat.epoch,
                    replay,
                }
            })
            .collect()
    }
}

/// A chat that has a new bridge and has not yet told the window what came before it.
pub struct Rebound {
    pub handle: Arc<SessionHandle>,
    pub project: String,
    pub epoch: u32,
    pub replay: Replay,
}

/// Bumps `changed` whenever a chat's title or busy status changes so remote
/// clients learn about live updates without polling.
async fn watch_chat_meta(
    handle: Arc<SessionHandle>,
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
                    let busy = handle.state().busy;
                    let title_set = matches!(event, AgentEvent::TitleSet { .. });
                    if title_set || busy != last_busy {
                        last_busy = busy;
                        changed.send_modify(|count| *count = count.wrapping_add(1));
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    last_busy = handle.state().busy;
                    changed.send_modify(|count| *count = count.wrapping_add(1));
                }
                Err(RecvError::Closed) => break,
            }
        }
    }
}
