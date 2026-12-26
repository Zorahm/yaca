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

#![cfg_attr(not(windows), allow(dead_code))]

pub mod glow;
pub mod macos_model;

#[cfg(windows)]
mod win_bar;
#[cfg(windows)]
mod win_d2d;
#[cfg(windows)]
mod win_prompt;
#[cfg(windows)]
mod win_runtime;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_objc;
#[cfg(target_os = "macos")]
mod macos_panel;

#[cfg(not(any(windows, target_os = "macos")))]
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
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(windows, target_os = "macos")))]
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
    /// True when the active session uses the background `cua-driver` MCP server
    /// rather than Yaca's native OS driver. Keeps `config` intact while telling
    /// the overlay runtime to skip foreground glow, WinEvent tracking, and
    /// native-only quick-settings menu items.
    pub background_driver: bool,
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
    /// True when the active session is controlled via the background `cua-driver`
    /// MCP server rather than Yaca's native OS driver. Suppresses the foreground
    /// window edge glow because `cua-driver` targets background windows without
    /// reporting HWNDs to Yaca.
    background_driver: bool,
    escaped: Option<Arc<AtomicBool>>,
    overlay_capture_active: bool,
    host_capture_active: bool,
}

struct Inner {
    config: OverlayConfig,
    labels: OverlayLabels,
    sessions: HashMap<SessionId, SessionOverlay>,
    pending_observers: Vec<(Arc<OnceLock<SessionId>>, Arc<AtomicBool>)>,
    preview: bool,
    preview_window: Option<WindowId>,
    stopped_notice: Option<String>,
    stop_gen: u64,
    overlay_capture_depth: usize,
    host_capture_depth: usize,
    focus_restore_gen: u64,
    pending_focus_restore: Option<u64>,
}

/// Shell-owned manager for the Computer Use native desktop overlay.
pub struct OverlayManager {
    inner: Mutex<Inner>,
    kb_hook_active: Arc<AtomicBool>,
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
                pending_observers: Vec::new(),
                preview: false,
                preview_window: None,
                stopped_notice: None,
                stop_gen: 0,
                overlay_capture_depth: 0,
                host_capture_depth: 0,
                focus_restore_gen: 0,
                pending_focus_restore: None,
            }),
            kb_hook_active: Arc::new(AtomicBool::new(false)),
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
        let app_answer = app.clone();
        let app_runtime = app;

        let callbacks = OverlayCallbacks {
            on_stop: Arc::new(move |via_esc| {
                app_stop.state::<OverlayManager>().trigger_stop(&app_stop, via_esc);
            }),
            on_dismiss: Arc::new(move || {
                app_dismiss
                    .state::<OverlayManager>()
                    .dismiss_stopped(None);
            }),
            on_focus_yaca: Arc::new(move || {
                let app_handle = app_focus.clone();
                tauri::async_runtime::spawn(async move {
                    crate::notify::raise(&app_handle);
                });
            }),
            on_open_settings: Arc::new(move || {
                let app_handle = app_settings.clone();
                tauri::async_runtime::spawn(async move {
                    crate::notify::raise(&app_handle);
                    let _ = app_handle.emit(OPEN_SETTINGS_CHANNEL, "tools");
                });
            }),
            on_update_config: Arc::new(move |mutate| {
                let app_handle = app_prefs.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let mut prefs = app_handle.state::<AppState>().prefs();
                    mutate(&mut prefs);
                    let _ = crate::prefs::apply_preferences(&app_handle, prefs);
                });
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

        let _ = self.runtime.set(platform::PlatformRuntime::start(
            app_runtime,
            callbacks,
            self.kb_hook_active.clone(),
        ));
    }

    pub fn shutdown(&self) {
        if let Some(rt) = self.runtime.get() {
            rt.shutdown();
        }
        self.kb_hook_active.store(false, Ordering::Release);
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
        let escaped = Arc::new(AtomicBool::new(false));
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            resolve_pending_observers(&mut inner);
            inner.pending_observers.push((slot.clone(), escaped.clone()));
        }
        let handle = ComputerObserverHandle::new(Arc::new(SessionComputerObserver {
            app,
            session_id: slot.clone(),
            escaped,
        }));
        (slot, handle)
    }

    /// Cancels all Computer Use work (or preview mode) and shows the Stopped state.
    pub fn trigger_stop(&self, app: &AppHandle, via_esc: bool) {
        let (active_sessions, was_preview, snap, stop_gen) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            resolve_pending_observers(&mut inner);
            let was_preview = inner.preview;
            inner.preview = false;
            inner.preview_window = None;

            let mut to_cancel = Vec::new();
            for (sid, s) in &mut inner.sessions {
                if s.engaged_this_turn || !s.active_calls.is_empty() || !s.pending_permissions.is_empty() {
                    if let Some(esc) = &s.escaped {
                        esc.store(true, Ordering::Release);
                    }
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
            inner.stop_gen = inner.stop_gen.wrapping_add(1);
            cancel_focus_restore(&mut inner);
            let gen = inner.stop_gen;
            let snap = build_snapshot(&inner);
            (to_cancel, was_preview, snap, gen)
        };

        self.push_snapshot(snap);

        // Cancel every active Computer Use session and notify frontend asynchronously.
        if !active_sessions.is_empty() || was_preview {
            let app_cancel = app.clone();
            tauri::async_runtime::spawn(async move {
                for sid in active_sessions {
                    if let Some(handle) = app_cancel.state::<AppState>().chat(&sid) {
                        let _ = handle.send(Command::Cancel).await;
                    }
                }
                if was_preview {
                    let _ = app_cancel.emit("yaca://computer-overlay-preview", false);
                }
            });
        }

        // Auto-dismiss the Stopped pill after 4 seconds if no newer stop superseded it.
        spawn_stop_dismiss_timer(app, stop_gen);
    }

    pub fn dismiss_stopped(&self, expected_gen: Option<u64>) {
        let snap = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if expected_gen.is_some_and(|g| g != inner.stop_gen) {
                return;
            }
            if inner.stopped_notice.is_none() {
                return;
            }
            inner.stopped_notice = None;
            build_snapshot(&inner)
        };
        self.push_snapshot(snap);
    }

    fn flush_pending_focus_restore(&self, expected_gen: Option<u64>) {
        let should_restore = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            take_focus_restore(&mut inner, expected_gen)
        };
        if should_restore {
            if let Some(rt) = self.runtime.get() {
                rt.restore_focus_if_active();
            }
        }
    }

    fn on_core_event(&self, session_id: &SessionId, event: ComputerEvent) {
        match event {
            ComputerEvent::BeforeCapture { hide_host } => {
                self.flush_pending_focus_restore(None);
                let wait_host_frame = {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    resolve_pending_observers(&mut inner);
                    let (inc_overlay, inc_host) = {
                        let sess = inner.sessions.entry(session_id.clone()).or_default();
                        let inc_overlay = !std::mem::replace(&mut sess.overlay_capture_active, true);
                        let inc_host =
                            hide_host && !std::mem::replace(&mut sess.host_capture_active, true);
                        (inc_overlay, inc_host)
                    };
                    if inc_overlay {
                        inner.overlay_capture_depth += 1;
                    }
                    if inc_host {
                        inner.host_capture_depth += 1;
                        inner.host_capture_depth == 1
                    } else {
                        false
                    }
                };
                if let Some(rt) = self.runtime.get() {
                    rt.snapshot_frontmost_focus();
                    rt.capture_excluded_sync(true);
                }
                if hide_host {
                    if let Some(app) = self.app.get() {
                        set_host_capture_excluded(app, true);
                        if wait_host_frame {
                            // Wait one DWM composition frame (~16 ms) so BitBlt sees
                            // the clean desktop behind Yaca without any visual flicker.
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                    }
                }
            }
            ComputerEvent::AfterCapture => {
                let (release_overlay, release_host) = {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    release_session_captures(&mut inner, session_id)
                };
                if release_host {
                    if let Some(app) = self.app.get() {
                        set_host_capture_excluded(app, false);
                    }
                }
                if release_overlay {
                    if let Some(rt) = self.runtime.get() {
                        rt.capture_excluded_sync(false);
                    }
                }
            }
            ComputerEvent::BeforeInput { point, click } => {
                self.flush_pending_focus_restore(None);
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
                self.flush_pending_focus_restore(None);
                if let Some(rt) = self.runtime.get() {
                    rt.snapshot_frontmost_focus();
                }
                let snap = {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    resolve_pending_observers(&mut inner);
                    inner.stopped_notice = None;
                    let entry = inner.sessions.entry(session_id.clone()).or_default();
                    entry.engaged_this_turn = true;
                    entry.background_driver = false;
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
        let outcome = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            reduce_agent_event(&mut inner, session_id, event)
        };

        if outcome.snapshot_frontmost {
            if let Some(rt) = self.runtime.get() {
                rt.snapshot_frontmost_focus();
            }
        }
        if outcome.release_host {
            if let Some(app) = self.app.get() {
                set_host_capture_excluded(app, false);
            }
        }
        if outcome.release_overlay {
            if let Some(rt) = self.runtime.get() {
                rt.capture_excluded_sync(false);
            }
        }
        if let Some(snap) = outcome.snap {
            self.push_snapshot(snap);
        }
        if let Some(restore_gen) = outcome.focus_restore_gen {
            if let Some(app) = self.app.get() {
                spawn_focus_restore_timer(app, restore_gen);
            }
        }
        if let Some(stop_gen) = outcome.stop_timer_gen {
            if let Some(app) = self.app.get() {
                spawn_stop_dismiss_timer(app, stop_gen);
            }
        }
    }

    fn clear_session(&self, session_id: &SessionId) {
        let (snap, release_overlay, release_host) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (ro, rh) = release_session_captures(&mut inner, session_id);
            let removed = inner.sessions.remove(session_id).is_some();
            if !inner.sessions.values().any(|s| s.engaged_this_turn) {
                cancel_focus_restore(&mut inner);
            }
            let snap = removed.then(|| build_snapshot(&inner));
            (snap, ro, rh)
        };
        if release_host {
            if let Some(app) = self.app.get() {
                set_host_capture_excluded(app, false);
            }
        }
        if release_overlay {
            if let Some(rt) = self.runtime.get() {
                rt.capture_excluded_sync(false);
            }
        }
        if let Some(snap) = snap {
            self.push_snapshot(snap);
        }
    }

    fn push_snapshot(&self, snap: OverlayStateSnapshot) {
        if let Some(rt) = self.runtime.get() {
            rt.send(OverlayCommand::Update(Box::new(snap)));
        }
    }
}

struct ReduceOutcome {
    snap: Option<OverlayStateSnapshot>,
    stop_timer_gen: Option<u64>,
    release_overlay: bool,
    release_host: bool,
    snapshot_frontmost: bool,
    focus_restore_gen: Option<u64>,
}

impl ReduceOutcome {
    fn none() -> Self {
        ReduceOutcome {
            snap: None,
            stop_timer_gen: None,
            release_overlay: false,
            release_host: false,
            snapshot_frontmost: false,
            focus_restore_gen: None,
        }
    }

    fn with_snap(snap: OverlayStateSnapshot) -> Self {
        ReduceOutcome {
            snap: Some(snap),
            ..Self::none()
        }
    }
}

fn schedule_focus_restore(inner: &mut Inner) -> u64 {
    inner.focus_restore_gen = inner.focus_restore_gen.wrapping_add(1);
    let gen = inner.focus_restore_gen;
    inner.pending_focus_restore = Some(gen);
    gen
}

fn cancel_focus_restore(inner: &mut Inner) {
    inner.pending_focus_restore = None;
}

fn take_focus_restore(inner: &mut Inner, expected_gen: Option<u64>) -> bool {
    let Some(pending) = inner.pending_focus_restore else {
        return false;
    };
    if expected_gen.is_some_and(|g| g != pending) {
        return false;
    }
    inner.pending_focus_restore = None;
    inner
        .sessions
        .values()
        .any(|s| s.engaged_this_turn && s.pending_permissions.is_empty())
}

fn spawn_focus_restore_timer(app: &AppHandle, restore_gen: u64) {
    let app_restore = app.clone();
    tauri::async_runtime::spawn(async move {
        // Defer briefly so an immediately following `ToolCallDenied` or
        // `TurnCancelled` cancels focus restoration instead of hiding Yaca
        // when the user clicks Deny or Stop in Yaca's main window.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        app_restore
            .state::<OverlayManager>()
            .flush_pending_focus_restore(Some(restore_gen));
    });
}

fn spawn_stop_dismiss_timer(app: &AppHandle, stop_gen: u64) {
    let app_clear = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        app_clear
            .state::<OverlayManager>()
            .dismiss_stopped(Some(stop_gen));
    });
}

fn resolve_pending_observers(inner: &mut Inner) {
    let mut still_pending = Vec::with_capacity(inner.pending_observers.len());
    for (slot, esc) in inner.pending_observers.drain(..) {
        if let Some(sid) = slot.get() {
            inner.sessions.entry(sid.clone()).or_default().escaped = Some(esc);
        } else if Arc::strong_count(&slot) > 1 {
            still_pending.push((slot, esc));
        }
    }
    inner.pending_observers = still_pending;
}

fn release_session_captures(inner: &mut Inner, session_id: &SessionId) -> (bool, bool) {
    let Some(sess) = inner.sessions.get_mut(session_id) else {
        return (false, false);
    };
    let mut release_overlay = false;
    if std::mem::take(&mut sess.overlay_capture_active) {
        inner.overlay_capture_depth = inner.overlay_capture_depth.saturating_sub(1);
        release_overlay = inner.overlay_capture_depth == 0;
    }
    let mut release_host = false;
    if std::mem::take(&mut sess.host_capture_active) {
        inner.host_capture_depth = inner.host_capture_depth.saturating_sub(1);
        release_host = inner.host_capture_depth == 0;
    }
    (release_overlay, release_host)
}

fn reduce_agent_event(
    inner: &mut Inner,
    session_id: &SessionId,
    event: &AgentEvent,
) -> ReduceOutcome {
    resolve_pending_observers(inner);
    match event {
        AgentEvent::PermissionRequested { request }
            if request.kind == PermissionKind::ComputerUse =>
        {
            inner.stopped_notice = None;
            cancel_focus_restore(inner);
            let entry = inner.sessions.entry(session_id.clone()).or_default();
            if let Some(esc) = &entry.escaped {
                esc.store(false, Ordering::Release);
            }
            entry.engaged_this_turn = true;
            // Native `ComputerObserve`/`ComputerAct`/`ComputerWindow` never set
            // `request.server`, whereas any MCP-backed Computer Use server does.
            entry.background_driver = request.server.is_some();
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
            let mut out = ReduceOutcome::with_snap(build_snapshot(inner));
            out.snapshot_frontmost = true;
            out
        }
        AgentEvent::PermissionResolved { request_id, .. } => {
            let outcome = if let Some(entry) = inner.sessions.get_mut(session_id) {
                let before = entry.pending_permissions.len();
                entry
                    .pending_permissions
                    .retain(|p| p.request_id != request_id.0);
                if entry.pending_permissions.len() != before {
                    Some(entry.pending_permissions.is_empty() && entry.engaged_this_turn)
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(should_restore) = outcome {
                let focus_restore_gen = should_restore.then(|| schedule_focus_restore(inner));
                let mut out = ReduceOutcome::with_snap(build_snapshot(inner));
                out.focus_restore_gen = focus_restore_gen;
                out
            } else {
                ReduceOutcome::none()
            }
        }
        AgentEvent::ToolCallStarted {
            call_id,
            tool,
            target,
            ..
        } if is_computer_tool(tool) => {
            inner.stopped_notice = None;
            let entry = inner.sessions.entry(session_id.clone()).or_default();
            if let Some(esc) = &entry.escaped {
                esc.store(false, Ordering::Release);
            }
            entry.engaged_this_turn = true;
            entry.background_driver = yaca_core::computer::cua::is_cua_driver_tool_name(tool);
            entry.active_calls.insert(call_id.0.clone());
            if let Some(t) = target.as_deref().filter(|s| !s.is_empty()) {
                entry.detail = t.to_string();
            }
            let mut out = ReduceOutcome::with_snap(build_snapshot(inner));
            out.snapshot_frontmost = true;
            out
        }
        AgentEvent::ToolCallFinished { call_id, .. } => {
            if let Some(entry) = inner.sessions.get_mut(session_id) {
                if entry.active_calls.remove(&call_id.0) {
                    ReduceOutcome::with_snap(build_snapshot(inner))
                } else {
                    ReduceOutcome::none()
                }
            } else {
                ReduceOutcome::none()
            }
        }
        AgentEvent::ToolCallFailed { call_id, .. }
        | AgentEvent::ToolCallRejected { call_id, .. } => {
            let removed = inner
                .sessions
                .get_mut(session_id)
                .is_some_and(|entry| entry.active_calls.remove(&call_id.0));
            if removed {
                cancel_focus_restore(inner);
                ReduceOutcome::with_snap(build_snapshot(inner))
            } else {
                ReduceOutcome::none()
            }
        }
        AgentEvent::ToolCallDenied {
            call_id, stopped, ..
        } => {
            cancel_focus_restore(inner);
            if let Some(entry) = inner.sessions.get_mut(session_id) {
                let had = entry.active_calls.remove(&call_id.0) || entry.engaged_this_turn;
                if had {
                    let mut stop_timer_gen = None;
                    if *stopped {
                        if let Some(esc) = &entry.escaped {
                            esc.store(true, Ordering::Release);
                        }
                        entry.engaged_this_turn = false;
                        entry.active_calls.clear();
                        entry.pending_permissions.clear();
                        if inner.stopped_notice.is_none() {
                            inner.stopped_notice = Some(inner.labels.stopped_user.clone());
                        }
                        inner.stop_gen = inner.stop_gen.wrapping_add(1);
                        stop_timer_gen = Some(inner.stop_gen);
                    }
                    let mut out = ReduceOutcome::with_snap(build_snapshot(inner));
                    out.stop_timer_gen = stop_timer_gen;
                    out
                } else {
                    ReduceOutcome::none()
                }
            } else {
                ReduceOutcome::none()
            }
        }
        AgentEvent::TurnFinished { .. } | AgentEvent::TurnCancelled { .. } => {
            cancel_focus_restore(inner);
            let (release_overlay, release_host) = release_session_captures(inner, session_id);
            let snap = inner
                .sessions
                .remove(session_id)
                .map(|_| build_snapshot(inner));
            ReduceOutcome {
                snap,
                stop_timer_gen: None,
                release_overlay,
                release_host,
                snapshot_frontmost: false,
                focus_restore_gen: None,
            }
        }
        _ => ReduceOutcome::none(),
    }
}

fn is_computer_tool(name: &str) -> bool {
    matches!(name, "ComputerObserve" | "ComputerAct" | "ComputerWindow")
        || yaca_core::computer::cua::is_cua_driver_tool_name(name)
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
            background_driver: sess.background_driver,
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
            background_driver: sess.background_driver,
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
            background_driver: false,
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
            background_driver: false,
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
        background_driver: false,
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

    fn lower_host_window(&self) -> bool {
        lower_host_window(&self.app)
    }

    fn is_escaped(&self) -> bool {
        self.escaped.load(Ordering::Acquire)
    }

    fn handles_physical_escape(&self) -> bool {
        platform::SUPPORTED
            && self
                .app
                .state::<OverlayManager>()
                .kb_hook_active
                .load(Ordering::Acquire)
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

#[cfg(target_os = "macos")]
fn main_window_id(app: &AppHandle) -> Option<WindowId> {
    macos::main_window_id(app)
}

#[cfg(not(any(windows, target_os = "macos")))]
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

#[cfg(target_os = "macos")]
fn set_host_capture_excluded(app: &AppHandle, excluded: bool) {
    macos::set_host_capture_excluded(app, excluded);
}

#[cfg(not(any(windows, target_os = "macos")))]
fn set_host_capture_excluded(_app: &AppHandle, _excluded: bool) {}

#[cfg(target_os = "macos")]
fn lower_host_window(app: &AppHandle) -> bool {
    macos::lower_host_window(app)
}

#[cfg(not(target_os = "macos"))]
fn lower_host_window(_app: &AppHandle) -> bool {
    false
}

/// Whether this platform presents `PermissionKind::ComputerUse` prompts via a
/// native non-activating floating approval panel on screen.
pub(crate) fn has_native_approval_panel() -> bool {
    platform::HAS_APPROVAL_PANEL
}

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

/// Probes whether the `cua-driver` binary is installed and reports its path,
/// version, and platform install command.
#[tauri::command]
pub async fn cua_driver_status(
    binary_path: Option<String>,
) -> Result<yaca_core::CuaDriverStatus, String> {
    Ok(yaca_core::computer::cua::probe(binary_path.as_deref()).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yaca_core::id::{CallId, TurnId};
    use yaca_core::permission::PermissionRequest;

    #[test]
    fn recognizes_native_and_cua_driver_computer_tools() {
        assert!(is_computer_tool("ComputerObserve"));
        assert!(is_computer_tool("ComputerAct"));
        assert!(is_computer_tool("ComputerWindow"));
        assert!(is_computer_tool("mcp__cua-driver__click"));
        assert!(is_computer_tool("mcp__cua_driver__screenshot"));
        assert!(is_computer_tool("mcp__CUA_DRIVER__click"));
        assert!(!is_computer_tool("mcp__browser__click"));
        assert!(!is_computer_tool("Bash"));
    }

    #[test]
    fn agent_events_mark_background_driver_without_mutating_glow_pref() {
        let mut inner = Inner {
            config: OverlayConfig::from(&Preferences::default()),
            labels: OverlayLabels::default(),
            sessions: HashMap::new(),
            pending_observers: Vec::new(),
            preview: false,
            preview_window: None,
            stopped_notice: None,
            stop_gen: 0,
            overlay_capture_depth: 0,
            host_capture_depth: 0,
            focus_restore_gen: 0,
            pending_focus_restore: None,
        };
        let sid = SessionId::from("s1".to_string());

        let snap = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::PermissionRequested {
                request: PermissionRequest {
                    id: RequestId("r1".into()),
                    call_id: CallId("c1".into()),
                    kind: PermissionKind::ComputerUse,
                    target: "click".into(),
                    detail: "cua-driver: click".into(),
                    note: None,
                    size_bytes: None,
                    files: None,
                    invariant: None,
                    unsaved: None,
                    server: Some("cua-driver".into()),
                    scopes: vec![ScopeKey::Tool {
                        name: "mcp__cua-driver__click".into(),
                    }],
                    position: 1,
                    total: 1,
                },
            },
        )
        .snap
        .unwrap();
        assert_eq!(snap.phase, OverlayPhase::WaitingApproval);
        assert!(snap.background_driver);
        assert!(
            snap.config.glow,
            "snapshot must preserve saved glow preference instead of mutating it"
        );
        assert!(snap.config.bar);

        // Resolving permission and running a native tool resets `background_driver = false`.
        let _ = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::PermissionResolved {
                request_id: RequestId("r1".into()),
            },
        );
        let snap = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::ToolCallStarted {
                turn_id: TurnId("t1".into()),
                call_id: CallId("c2".into()),
                tool: "ComputerAct".into(),
                target: Some("click".into()),
                description: None,
                input: serde_json::json!({}),
                parent: None,
            },
        )
        .snap
        .unwrap();
        assert_eq!(snap.phase, OverlayPhase::Working);
        assert!(!snap.background_driver);

        // Rejected calls clear `active_calls` cleanly.
        let _ = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::ToolCallRejected {
                call_id: CallId("c2".into()),
                reason: "rejected".into(),
            },
        );
        assert!(inner.sessions.get(&sid).unwrap().active_calls.is_empty());
    }

    #[test]
    fn reduce_agent_event_tracks_focus_snapshot_and_restore_triggers() {
        let mut inner = Inner {
            config: OverlayConfig::from(&Preferences::default()),
            labels: OverlayLabels::default(),
            sessions: HashMap::new(),
            pending_observers: Vec::new(),
            preview: false,
            preview_window: None,
            stopped_notice: None,
            stop_gen: 0,
            overlay_capture_depth: 0,
            host_capture_depth: 0,
            focus_restore_gen: 0,
            pending_focus_restore: None,
        };
        let sid = SessionId::from("s_focus".to_string());

        let start = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::ToolCallStarted {
                turn_id: TurnId("t1".into()),
                call_id: CallId("c1".into()),
                tool: "ComputerAct".into(),
                target: Some("click".into()),
                description: None,
                input: serde_json::json!({}),
                parent: None,
            },
        );
        assert!(start.snapshot_frontmost);
        assert!(start.focus_restore_gen.is_none());

        let make_req = |id: &str, pos: u32, total: u32| AgentEvent::PermissionRequested {
            request: PermissionRequest {
                id: RequestId(id.into()),
                call_id: CallId("c1".into()),
                kind: PermissionKind::ComputerUse,
                target: "click".into(),
                detail: "ComputerAct: click".into(),
                note: None,
                size_bytes: None,
                files: None,
                invariant: None,
                unsaved: None,
                server: None,
                scopes: vec![ScopeKey::Tool {
                    name: "ComputerAct".into(),
                }],
                position: pos,
                total,
            },
        };

        let req1 = reduce_agent_event(&mut inner, &sid, &make_req("r1", 1, 2));
        assert!(req1.snapshot_frontmost);
        let req2 = reduce_agent_event(&mut inner, &sid, &make_req("r2", 2, 2));
        assert!(req2.snapshot_frontmost);

        // Resolving the first while a second is still pending must NOT schedule focus restore yet.
        let res1 = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::PermissionResolved {
                request_id: RequestId("r1".into()),
            },
        );
        assert!(res1.focus_restore_gen.is_none());

        // Resolving the last pending ComputerUse permission schedules deferred focus restore.
        let res2 = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::PermissionResolved {
                request_id: RequestId("r2".into()),
            },
        );
        let restore_gen = res2.focus_restore_gen.expect("expected scheduled focus restore");
        assert!(take_focus_restore(&mut inner, Some(restore_gen)));
        // Consuming once clears pending restore so a later timer tick is a no-op.
        assert!(!take_focus_restore(&mut inner, Some(restore_gen)));

        // Deny path: `PermissionResolved` followed by `ToolCallDenied` must cancel focus restore.
        let _ = reduce_agent_event(&mut inner, &sid, &make_req("r3", 1, 1));
        let res3 = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::PermissionResolved {
                request_id: RequestId("r3".into()),
            },
        );
        let deny_gen = res3.focus_restore_gen.expect("scheduled before ToolCallDenied");
        let _ = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::ToolCallDenied {
                call_id: CallId("c1".into()),
                reason: None,
                stopped: false,
            },
        );
        assert!(
            !take_focus_restore(&mut inner, Some(deny_gen)),
            "ToolCallDenied must cancel pending focus restore"
        );

        // Cancel path: `PermissionResolved` followed by `TurnCancelled` must cancel focus restore.
        let _ = reduce_agent_event(&mut inner, &sid, &make_req("r4", 1, 1));
        let res4 = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::PermissionResolved {
                request_id: RequestId("r4".into()),
            },
        );
        let cancel_gen = res4.focus_restore_gen.expect("scheduled before TurnCancelled");
        let _ = reduce_agent_event(
            &mut inner,
            &sid,
            &AgentEvent::TurnCancelled {
                turn_id: TurnId("t1".into()),
                at: yaca_core::event::TsMillis(0),
            },
        );
        assert!(
            !take_focus_restore(&mut inner, Some(cancel_gen)),
            "TurnCancelled must cancel pending focus restore"
        );
    }
}
