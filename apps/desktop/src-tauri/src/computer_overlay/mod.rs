//! Native desktop visual overlay for Computer Use:
//! - animated edge glow outlining the target window (or screen edge when maximized)
//! - floating dark control bar showing current status, `Press Esc to stop`, Stop button,
//!   and a quick-settings menu synced live with Yaca's `Preferences`
//! - optional click-ripple indicator at the exact physical click point
//! - automatic HUD avoidance so the bar slides away before a click lands under it
//! - low-level physical `Esc` / `Ctrl+Alt+F12` stop hook ignoring synthetic agent keys
//!
//! `yaca-core` stays completely headless: it emits [`ComputerEvent`] through
//! [`ComputerObserver`] and [`AgentEvent`] on the session stream, while this shell
//! module translates them into native OS overlays.

pub mod glow;

#[cfg(windows)]
mod win_bar;
#[cfg(windows)]
mod win_d2d;
#[cfg(windows)]
mod win_prompt;
#[cfg(windows)]
mod win_runtime;

#[cfg(not(windows))]
mod stub;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;
use yaca_core::computer::{
    ComputerEvent, ComputerObserver, ComputerObserverHandle, Point, Rect, WindowId,
};
use yaca_core::event::AgentEvent;
use yaca_core::id::{RequestId, SessionId};
use yaca_core::permission::{PermissionAnswer, PermissionKind, ScopeKey};
use yaca_core::Command;

use crate::prefs::{GlowBrightness, GlowStyle, OverlayBarDock, Preferences};
use crate::state::AppState;

pub use glow::OverlayPhase;

#[cfg(windows)]
use win_runtime as platform;
#[cfg(not(windows))]
use stub as platform;

/// Event telling the main window to open Settings on a specific section (`"tools"`).
pub const OPEN_SETTINGS_CHANNEL: &str = "yaca://open-settings";

/// Overlay visual preferences extracted from [`Preferences`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayConfig {
    pub glow: bool,
    pub brightness: GlowBrightness,
    pub style: GlowStyle,
    pub bar: bool,
    pub dock: OverlayBarDock,
    pub bar_x: Option<u16>,
    pub bar_y: Option<u16>,
    pub click_ripple: bool,
    pub show_in_recordings: bool,
}

impl From<&Preferences> for OverlayConfig {
    fn from(prefs: &Preferences) -> Self {
        OverlayConfig {
            glow: prefs.computer_use_glow,
            brightness: prefs.computer_use_glow_brightness,
            style: prefs.computer_use_glow_style,
            bar: prefs.computer_use_bar,
            dock: prefs.computer_use_bar_dock,
            bar_x: prefs.computer_use_bar_x,
            bar_y: prefs.computer_use_bar_y,
            click_ripple: prefs.computer_use_click_ripple,
            show_in_recordings: prefs.computer_use_show_in_recordings,
        }
    }
}

/// Localized copy shown on the native floating bar and quick-settings menu.
///
/// The frontend pushes the current dictionary whenever the interface language
/// loads or changes (same pattern as `tray::set_tray_labels`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct OverlayLabels {
    pub working_title: String,
    pub working_default: String,
    pub waiting_title: String,
    pub waiting_hint: String,
    pub stopped_title: String,
    pub stopped_esc: String,
    pub stopped_user: String,
    pub preview_detail: String,
    pub press_prefix: String,
    pub press_suffix: String,
    pub esc_key: String,
    pub menu_title: String,
    pub menu_glow: String,
    pub menu_brightness: String,
    pub brightness_soft: String,
    pub brightness_medium: String,
    pub brightness_bright: String,
    pub menu_style: String,
    pub style_aurora: String,
    pub style_teal: String,
    pub menu_ripple: String,
    pub menu_move_bar: String,
    pub menu_recordings: String,
    pub menu_all_settings: String,
    pub menu_footer: String,
    pub dock_top_left: String,
    pub dock_top_center: String,
    pub dock_top_right: String,
    pub dock_bottom_left: String,
    pub dock_bottom_center: String,
    pub dock_bottom_right: String,
    pub dock_free: String,
    pub dock_reset: String,
    pub prompt_allow: String,
    pub prompt_allow_session: String,
    pub prompt_deny: String,
}

impl Default for OverlayLabels {
    fn default() -> Self {
        OverlayLabels {
            working_title: "Yaca is working".into(),
            working_default: "Controlling desktop".into(),
            waiting_title: "Waiting for your answer".into(),
            waiting_hint: "Allow or deny below".into(),
            stopped_title: "Stopped".into(),
            stopped_esc: "You pressed Esc".into(),
            stopped_user: "Stopped by you".into(),
            preview_detail: "Preview mode · drag bar or press Esc".into(),
            press_prefix: "Press".into(),
            press_suffix: "to stop".into(),
            esc_key: "Esc".into(),
            menu_title: "Computer Use".into(),
            menu_glow: "Window glow".into(),
            menu_brightness: "Glow brightness".into(),
            brightness_soft: "Soft".into(),
            brightness_medium: "Medium".into(),
            brightness_bright: "Bright".into(),
            menu_style: "Glow style".into(),
            style_aurora: "Aurora".into(),
            style_teal: "Teal".into(),
            menu_ripple: "Click ripple".into(),
            menu_move_bar: "Move bar".into(),
            menu_recordings: "Show in recordings".into(),
            menu_all_settings: "All settings…".into(),
            menu_footer: "Press Esc anytime to stop".into(),
            dock_top_left: "Top left".into(),
            dock_top_center: "Top center".into(),
            dock_top_right: "Top right".into(),
            dock_bottom_left: "Bottom left".into(),
            dock_bottom_center: "Bottom center".into(),
            dock_bottom_right: "Bottom right".into(),
            dock_free: "Custom".into(),
            dock_reset: "Reset position".into(),
            prompt_allow: "Allow".into(),
            prompt_allow_session: "Allow in session".into(),
            prompt_deny: "Deny".into(),
        }
    }
}

impl OverlayLabels {
    pub fn brightness_label(&self, b: GlowBrightness) -> &str {
        match b {
            GlowBrightness::Soft => &self.brightness_soft,
            GlowBrightness::Medium => &self.brightness_medium,
            GlowBrightness::Bright => &self.brightness_bright,
        }
    }

    pub fn style_label(&self, s: GlowStyle) -> &str {
        match s {
            GlowStyle::Aurora => &self.style_aurora,
            GlowStyle::Teal => &self.style_teal,
        }
    }

    pub fn dock_label(&self, dock: OverlayBarDock) -> &str {
        match dock {
            OverlayBarDock::TopLeft => &self.dock_top_left,
            OverlayBarDock::TopCenter => &self.dock_top_center,
            OverlayBarDock::TopRight => &self.dock_top_right,
            OverlayBarDock::BottomLeft => &self.dock_bottom_left,
            OverlayBarDock::BottomCenter => &self.dock_bottom_center,
            OverlayBarDock::BottomRight => &self.dock_bottom_right,
            OverlayBarDock::Free => &self.dock_free,
        }
    }
}

/// Pending Computer Use permission request rendered directly in the on-screen
/// floating approval card so the user does not have to switch back to Yaca.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApproval {
    pub session_id: SessionId,
    pub request_id: String,
    pub tool: String,
    pub target: String,
    pub detail: String,
    pub note: Option<String>,
    pub session_scope: Option<ScopeKey>,
    pub position: u32,
    pub total: u32,
}

/// Complete visual state rendered by the native overlay thread.
#[derive(Debug, Clone)]
pub struct OverlayStateSnapshot {
    pub phase: OverlayPhase,
    pub detail: String,
    pub target_window: Option<WindowId>,
    pub target_bounds: Option<Rect>,
    pub aim_point: Option<Point>,
    pub pending_approval: Option<PendingApproval>,
    pub config: OverlayConfig,
    pub labels: OverlayLabels,
}

/// Commands sent from the Tauri shell to the native overlay thread.
#[derive(Debug, Clone)]
pub enum OverlayCommand {
    Update(Box<OverlayStateSnapshot>),
    Ripple(Point),
}

pub type PrefsMutator = Box<dyn FnOnce(&mut Preferences) + Send>;
pub type UpdateConfigCallback = Arc<dyn Fn(PrefsMutator) + Send + Sync>;

pub type AnswerPermissionCallback =
    Arc<dyn Fn(SessionId, String, PermissionAnswer) + Send + Sync>;

/// Callbacks invoked by the native overlay thread when the user interacts with
/// the floating bar, quick-settings menu, floating approval card, or physical `Esc`.
pub struct OverlayCallbacks {
    pub on_stop: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_dismiss: Arc<dyn Fn() + Send + Sync>,
    pub on_focus_yaca: Arc<dyn Fn() + Send + Sync>,
    pub on_open_settings: Arc<dyn Fn() + Send + Sync>,
    pub on_update_config: UpdateConfigCallback,
    pub on_answer_permission: AnswerPermissionCallback,
}

#[derive(Debug, Clone, Default)]
struct SessionOverlay {
    active_calls: HashSet<String>,
    pending_permissions: Vec<PendingApproval>,
    detail: String,
    window_id: Option<WindowId>,
    window_bounds: Option<Rect>,
    aim_point: Option<Point>,
    /// Keep the glow/bar up across a multi-step Computer Use turn even in the
    /// brief gap while the model thinks about the next click, until the turn ends.
    engaged_this_turn: bool,
}

struct Inner {
    config: OverlayConfig,
    labels: OverlayLabels,
    sessions: HashMap<SessionId, SessionOverlay>,
    preview: bool,
    preview_window: Option<WindowId>,
    stopped_notice: Option<String>,
}

/// Shell-owned manager for the Computer Use native desktop overlay.
pub struct OverlayManager {
    inner: Mutex<Inner>,
    escaped: Arc<AtomicBool>,
    runtime: OnceLock<platform::PlatformRuntime>,
    app: OnceLock<AppHandle>,
}

impl OverlayManager {
    pub fn new() -> Self {
        OverlayManager {
            inner: Mutex::new(Inner {
                config: OverlayConfig::from(&Preferences::default()),
                labels: OverlayLabels::default(),
                sessions: HashMap::new(),
                preview: false,
                preview_window: None,
                stopped_notice: None,
            }),
            escaped: Arc::new(AtomicBool::new(false)),
            runtime: OnceLock::new(),
            app: OnceLock::new(),
        }
    }

    /// Initializes the overlay manager with the Tauri `AppHandle` and initial
    /// preferences during `.setup()`.
    pub fn init(&self, app: AppHandle, prefs: &Preferences) {
        let _ = self.app.set(app.clone());
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.config = OverlayConfig::from(prefs);
        }

        let app_stop = app.clone();
        let app_dismiss = app.clone();
        let app_focus = app.clone();
        let app_settings = app.clone();
        let app_prefs = app.clone();
        let app_answer = app;

        let callbacks = OverlayCallbacks {
            on_stop: Arc::new(move |via_esc| {
                app_stop.state::<OverlayManager>().trigger_stop(&app_stop, via_esc);
            }),
            on_dismiss: Arc::new(move || {
                app_dismiss.state::<OverlayManager>().dismiss_stopped();
            }),
            on_focus_yaca: Arc::new(move || {
                crate::notify::raise(&app_focus);
            }),
            on_open_settings: Arc::new(move || {
                crate::notify::raise(&app_settings);
                let _ = app_settings.emit(OPEN_SETTINGS_CHANNEL, "tools");
            }),
            on_update_config: Arc::new(move |mutate| {
                let mut prefs = app_prefs.state::<AppState>().prefs();
                mutate(&mut prefs);
                let _ = crate::prefs::apply_preferences(&app_prefs, prefs);
            }),
            on_answer_permission: Arc::new(move |session_id, request_id, answer| {
                let app_handle = app_answer.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(handle) = app_handle.state::<AppState>().chat(&session_id) {
                        let _ = handle
                            .send(Command::AnswerPermission {
                                request_id: RequestId(request_id),
                                answer,
                            })
                            .await;
                    }
                });
            }),
        };

        let _ = self.runtime.set(platform::PlatformRuntime::start(callbacks));
    }

    pub fn apply_prefs(&self, prefs: &Preferences) {
        let snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.config = OverlayConfig::from(prefs);
            build_snapshot(&inner)
        };
        self.push_snapshot(snap);
    }

    pub fn set_labels(&self, labels: OverlayLabels) {
        let snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.labels = labels;
            build_snapshot(&inner)
        };
        self.push_snapshot(snap);
    }

    pub fn set_preview(&self, app: &AppHandle, active: bool) -> bool {
        let main_hwnd = main_window_id(app);
        let snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.preview = active;
            inner.preview_window = if active { main_hwnd } else { None };
            if active {
                inner.stopped_notice = None;
                self.escaped.store(false, Ordering::Release);
            }
            build_snapshot(&inner)
        };
        self.push_snapshot(snap);
        active
    }

    pub fn preview_active(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).preview
    }

    /// Creates a [`ComputerObserverHandle`] and a slot that [`chats::open_chat`]
    /// binds to the spawned [`SessionId`] immediately after `yaca_core::spawn`.
    pub fn prepare_observer(
        &self,
        app: AppHandle,
    ) -> (Arc<OnceLock<SessionId>>, ComputerObserverHandle) {
        let slot = Arc::new(OnceLock::new());
        let handle = ComputerObserverHandle::new(Arc::new(SessionComputerObserver {
            app,
            session_id: slot.clone(),
            escaped: self.escaped.clone(),
        }));
        (slot, handle)
    }

    /// Cancels all Computer Use work (or preview mode) and shows the Stopped state.
    pub fn trigger_stop(&self, app: &AppHandle, via_esc: bool) {
        self.escaped.store(true, Ordering::Release);

        let (active_sessions, was_preview, snap) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let was_preview = inner.preview;
            inner.preview = false;
            inner.preview_window = None;

            let mut to_cancel = Vec::new();
            for (sid, s) in &mut inner.sessions {
                if s.engaged_this_turn || !s.active_calls.is_empty() || !s.pending_permissions.is_empty() {
                    to_cancel.push(sid.clone());
                    s.engaged_this_turn = false;
                    s.active_calls.clear();
                    s.pending_permissions.clear();
                }
            }

            let reason = if via_esc {
                inner.labels.stopped_esc.clone()
            } else {
                inner.labels.stopped_user.clone()
            };
            inner.stopped_notice = Some(reason);
            let snap = build_snapshot(&inner);
            (to_cancel, was_preview, snap)
        };

        self.push_snapshot(snap);

        // Cancel every active Computer Use session cleanly through the core's Command channel.
        if !active_sessions.is_empty() {
            let app_cancel = app.clone();
            tauri::async_runtime::spawn(async move {
                for sid in active_sessions {
                    if let Some(handle) = app_cancel.state::<AppState>().chat(&sid) {
                        let _ = handle.send(Command::Cancel).await;
                    }
                }
            });
        }

        // Notify the frontend if preview mode was stopped via Esc / Stop button.
        if was_preview {
            let _ = app.emit("yaca://computer-overlay-preview", false);
        }

        // Auto-dismiss the Stopped pill after 4 seconds if no new work started.
        let app_clear = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            app_clear.state::<OverlayManager>().dismiss_stopped();
        });
    }

    pub fn dismiss_stopped(&self) {
        let snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.stopped_notice.is_none() {
                return;
            }
            inner.stopped_notice = None;
            self.escaped.store(false, Ordering::Release);
            build_snapshot(&inner)
        };
        self.push_snapshot(snap);
    }

    fn on_core_event(&self, session_id: &SessionId, event: ComputerEvent) {
        match event {
            ComputerEvent::BeforeCapture { hide_host } => {
                if let Some(rt) = self.runtime.get() {
                    rt.capture_excluded_sync(true);
                }
                if hide_host {
                    if let Some(app) = self.app.get() {
                        set_host_capture_excluded(app, true);
                        // Wait one DWM composition frame (~16 ms) so BitBlt sees
                        // the clean desktop behind Yaca without any visual flicker.
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
            }
            ComputerEvent::AfterCapture => {
                if let Some(app) = self.app.get() {
                    set_host_capture_excluded(app, false);
                }
                let show = self
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .config
                    .show_in_recordings;
                if let Some(rt) = self.runtime.get() {
                    rt.capture_excluded_sync(!show);
                }
            }
            ComputerEvent::BeforeInput { point, click } => {
                if let Some(pt) = point {
                    let (want_bar, want_ripple) = {
                        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                        (inner.config.bar, inner.config.click_ripple)
                    };
                    if let Some(rt) = self.runtime.get() {
                        if want_bar {
                            rt.avoid_input_sync(pt);
                        }
                        if click && want_ripple {
                            rt.send(OverlayCommand::Ripple(pt));
                        }
                    }
                }
            }
            ComputerEvent::Activity {
                window_id,
                window_bounds,
                point,
                label,
            } => {
                let snap = {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.stopped_notice = None;
                    let entry = inner.sessions.entry(session_id.clone()).or_default();
                    entry.engaged_this_turn = true;
                    if !label.is_empty() {
                        entry.detail = label;
                    }
                    if window_id.is_some() {
                        entry.window_id = window_id;
                    }
                    if window_bounds.is_some() {
                        entry.window_bounds = window_bounds;
                    }
                    if point.is_some() {
                        entry.aim_point = point;
                    }
                    build_snapshot(&inner)
                };
                self.push_snapshot(snap);
            }
            ComputerEvent::Escaped => {
                if let Some(app) = self.app.get() {
                    self.trigger_stop(app, true);
                }
            }
        }
    }

    fn on_agent_event(&self, session_id: &SessionId, event: &AgentEvent) {
        let maybe_snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            match event {
                AgentEvent::PermissionRequested { request }
                    if request.kind == PermissionKind::ComputerUse =>
                {
                    inner.stopped_notice = None;
                    self.escaped.store(false, Ordering::Release);
                    let entry = inner.sessions.entry(session_id.clone()).or_default();
                    entry.engaged_this_turn = true;
                    let session_scope = request
                        .scopes
                        .iter()
                        .find(|s| matches!(s, ScopeKey::Tool { .. }))
                        .or_else(|| request.scopes.first())
                        .cloned();
                    let tool = request
                        .scopes
                        .iter()
                        .find_map(|s| match s {
                            ScopeKey::Tool { name } => Some(name.clone()),
                            _ => None,
                        })
                        .unwrap_or_else(|| "ComputerUse".into());
                    entry.pending_permissions.push(PendingApproval {
                        session_id: session_id.clone(),
                        request_id: request.id.0.clone(),
                        tool,
                        target: request.target.clone(),
                        detail: request.detail.clone(),
                        note: request.note.clone(),
                        session_scope,
                        position: request.position,
                        total: request.total,
                    });
                    Some(build_snapshot(&inner))
                }
                AgentEvent::PermissionResolved { request_id, .. } => {
                    if let Some(entry) = inner.sessions.get_mut(session_id) {
                        let before = entry.pending_permissions.len();
                        entry
                            .pending_permissions
                            .retain(|p| p.request_id != request_id.0);
                        if entry.pending_permissions.len() != before {
                            Some(build_snapshot(&inner))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                AgentEvent::ToolCallStarted {
                    call_id,
                    tool,
                    target,
                    ..
                } if is_computer_tool(tool) => {
                    inner.stopped_notice = None;
                    self.escaped.store(false, Ordering::Release);
                    let entry = inner.sessions.entry(session_id.clone()).or_default();
                    entry.engaged_this_turn = true;
                    entry.active_calls.insert(call_id.0.clone());
                    if let Some(t) = target.as_deref().filter(|s| !s.is_empty()) {
                        entry.detail = t.to_string();
                    }
                    Some(build_snapshot(&inner))
                }
                AgentEvent::ToolCallFinished { call_id, .. }
                | AgentEvent::ToolCallFailed { call_id, .. } => {
                    if let Some(entry) = inner.sessions.get_mut(session_id) {
                        if entry.active_calls.remove(&call_id.0) {
                            Some(build_snapshot(&inner))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                AgentEvent::ToolCallDenied {
                    call_id, stopped, ..
                } => {
                    if let Some(entry) = inner.sessions.get_mut(session_id) {
                        let had = entry.active_calls.remove(&call_id.0) || entry.engaged_this_turn;
                        if had {
                            if *stopped {
                                entry.engaged_this_turn = false;
                                entry.active_calls.clear();
                                entry.pending_permissions.clear();
                                if inner.stopped_notice.is_none() {
                                    inner.stopped_notice = Some(inner.labels.stopped_user.clone());
                                }
                            }
                            Some(build_snapshot(&inner))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                AgentEvent::TurnFinished { .. } | AgentEvent::TurnCancelled { .. } => {
                    if inner.sessions.remove(session_id).is_some() {
                        self.escaped.store(false, Ordering::Release);
                        Some(build_snapshot(&inner))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };

        if let Some(snap) = maybe_snap {
            self.push_snapshot(snap);
        }
    }

    fn clear_session(&self, session_id: &SessionId) {
        let snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.sessions.remove(session_id).is_none() {
                return;
            }
            build_snapshot(&inner)
        };
        self.push_snapshot(snap);
    }

    fn push_snapshot(&self, snap: OverlayStateSnapshot) {
        if let Some(rt) = self.runtime.get() {
            rt.send(OverlayCommand::Update(Box::new(snap)));
        }
    }
}

fn is_computer_tool(name: &str) -> bool {
    matches!(name, "ComputerObserve" | "ComputerAct" | "ComputerWindow")
}

fn build_snapshot(inner: &Inner) -> OverlayStateSnapshot {
    // Priority: WaitingApproval > Working > Preview > Stopped > Idle.
    if let Some((_, sess)) = inner
        .sessions
        .iter()
        .find(|(_, s)| !s.pending_permissions.is_empty())
    {
        let pending = sess.pending_permissions.first().cloned();
        let detail = pending
            .as_ref()
            .map(|p| {
                if p.target.is_empty() {
                    inner.labels.waiting_hint.clone()
                } else {
                    format!("{} · {}", inner.labels.waiting_hint, p.target)
                }
            })
            .unwrap_or_else(|| inner.labels.waiting_hint.clone());
        return OverlayStateSnapshot {
            phase: OverlayPhase::WaitingApproval,
            detail,
            target_window: sess.window_id,
            target_bounds: sess.window_bounds,
            aim_point: sess.aim_point,
            pending_approval: pending,
            config: inner.config.clone(),
            labels: inner.labels.clone(),
        };
    }

    if let Some((_, sess)) = inner
        .sessions
        .iter()
        .find(|(_, s)| !s.active_calls.is_empty() || s.engaged_this_turn)
    {
        let detail = if sess.detail.is_empty() {
            inner.labels.working_default.clone()
        } else {
            sess.detail.clone()
        };
        return OverlayStateSnapshot {
            phase: OverlayPhase::Working,
            detail,
            target_window: sess.window_id,
            target_bounds: sess.window_bounds,
            aim_point: sess.aim_point,
            pending_approval: None,
            config: inner.config.clone(),
            labels: inner.labels.clone(),
        };
    }

    if inner.preview {
        return OverlayStateSnapshot {
            phase: OverlayPhase::Working,
            detail: inner.labels.preview_detail.clone(),
            target_window: inner.preview_window,
            target_bounds: None,
            aim_point: None,
            pending_approval: None,
            config: inner.config.clone(),
            labels: inner.labels.clone(),
        };
    }

    if let Some(reason) = &inner.stopped_notice {
        return OverlayStateSnapshot {
            phase: OverlayPhase::Stopped,
            detail: reason.clone(),
            target_window: None,
            target_bounds: None,
            aim_point: None,
            pending_approval: None,
            config: inner.config.clone(),
            labels: inner.labels.clone(),
        };
    }

    OverlayStateSnapshot {
        phase: OverlayPhase::Idle,
        detail: String::new(),
        target_window: None,
        target_bounds: None,
        aim_point: None,
        pending_approval: None,
        config: inner.config.clone(),
        labels: inner.labels.clone(),
    }
}

struct SessionComputerObserver {
    app: AppHandle,
    session_id: Arc<OnceLock<SessionId>>,
    escaped: Arc<AtomicBool>,
}

impl ComputerObserver for SessionComputerObserver {
    fn on_event(&self, event: ComputerEvent) {
        if let Some(sid) = self.session_id.get() {
            self.app
                .state::<OverlayManager>()
                .on_core_event(sid, event);
        }
    }

    fn host_window(&self) -> Option<WindowId> {
        main_window_id(&self.app)
    }

    fn is_escaped(&self) -> bool {
        self.escaped.load(Ordering::Acquire)
    }

    fn handles_physical_escape(&self) -> bool {
        platform::SUPPORTED
    }
}

/// Watches one chat's `AgentEvent` broadcast stream to keep the Computer Use
/// overlay synchronized with tool execution, permission prompts, and turn completion.
pub async fn watch(
    app: AppHandle,
    session_id: SessionId,
    mut events: Receiver<AgentEvent>,
    stop: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = stop.cancelled() => break,
            received = events.recv() => match received {
                Ok(event) => {
                    app.state::<OverlayManager>().on_agent_event(&session_id, &event);
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    }
    app.state::<OverlayManager>().clear_session(&session_id);
}

#[cfg(windows)]
fn main_window_id(app: &AppHandle) -> Option<WindowId> {
    let win = app.get_webview_window("main")?;
    let hwnd = win.hwnd().ok()?;
    Some(WindowId(hwnd.0 as usize as u64))
}

#[cfg(not(windows))]
fn main_window_id(_app: &AppHandle) -> Option<WindowId> {
    None
}

#[cfg(windows)]
fn set_host_capture_excluded(app: &AppHandle, excluded: bool) {
    if let Some(win) = app.get_webview_window("main") {
        if let Ok(hwnd) = win.hwnd() {
            win_d2d::set_capture_excluded(
                windows::Win32::Foundation::HWND(hwnd.0),
                excluded,
            );
        }
    }
}

#[cfg(not(windows))]
fn set_host_capture_excluded(_app: &AppHandle, _excluded: bool) {}

/// Whether this OS build renders the native Computer Use glow & floating bar overlay.
#[tauri::command]
pub fn computer_overlay_supported() -> bool {
    platform::SUPPORTED
}

/// Supplies translated UI strings for the native floating bar and quick-settings menu.
#[tauri::command]
pub fn set_computer_overlay_labels(
    state: tauri::State<'_, OverlayManager>,
    labels: OverlayLabels,
) {
    state.set_labels(labels);
}

/// Toggles live preview of the edge glow (around Yaca's window) and floating bar.
#[tauri::command]
pub fn computer_overlay_preview(
    app: AppHandle,
    state: tauri::State<'_, OverlayManager>,
    active: bool,
) -> bool {
    state.set_preview(&app, active)
}

/// Returns whether overlay preview mode is currently active.
#[tauri::command]
pub fn computer_overlay_preview_active(state: tauri::State<'_, OverlayManager>) -> bool {
    state.preview_active()
}
