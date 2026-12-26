//! macOS Computer Use shell runtime:
//! - resolves Yaca's main `NSWindow.windowNumber` (`CGWindowID`) as `host_window`
//! - excludes Yaca's main window from screenshots via `NSWindow.setSharingType:`
//! - hosts native non-activating `NSPanel` approval card and floating Stop pill
//! - preserves and restores frontmost macOS application focus (`NSWorkspace` +
//!   `NSRunningApplication` / `NSApp.hide(nil)` fallback) if Yaca becomes active
//!
//! Deliberately avoids installing a global keyboard event tap so macOS never
//! requests an extra Input Monitoring TCC permission; physical `Esc` checks run
//! via `yaca-core`'s macOS backend instead.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager};
use yaca_core::computer::{Point, WindowId};

use super::glow::OverlayPhase;
use super::macos_model::{FocusRestoreAction, FocusTracker};
use super::macos_objc::{
    class, msg_bool_0, msg_bool_1_sel, msg_bool_1_usize, msg_i32_0, msg_id_0, msg_id_1_i32,
    msg_isize_0, msg_void_1_id, msg_void_1_usize, run_on_main_async, run_on_main_sync, sel, NIL,
    NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS, NS_WINDOW_SHARING_NONE,
    NS_WINDOW_SHARING_READ_ONLY,
};
use super::macos_panel;
use super::{OverlayCallbacks, OverlayCommand};

/// Full animated window-glow & click-ripple settings controls remain Windows-only
/// for now; keep `SUPPORTED = false` so Settings does not display dead glow/ripple
/// toggles on macOS while the native floating approval panel and Stop pill still
/// run automatically during Computer Use.
pub const SUPPORTED: bool = false;

/// macOS presents `PermissionKind::ComputerUse` prompts via a native
/// non-activating floating `NSPanel`.
pub const HAS_APPROVAL_PANEL: bool = true;

static CACHED_MAIN_WINDOW_ID: AtomicU64 = AtomicU64::new(0);

pub struct PlatformRuntime {
    app: AppHandle,
    focus: Arc<Mutex<FocusTracker>>,
}

impl PlatformRuntime {
    pub fn start(
        app: AppHandle,
        callbacks: OverlayCallbacks,
        kb_hook_active: Arc<AtomicBool>,
    ) -> Self {
        kb_hook_active.store(false, Ordering::Release);
        let focus = Arc::new(Mutex::new(FocusTracker::new(std::process::id() as i32)));

        // Prime cached CGWindowID and initialize panels on the main thread.
        let _ = main_window_id(&app);
        run_on_main_async(&app, move || {
            macos_panel::init_panels(callbacks);
        });

        PlatformRuntime { app, focus }
    }

    pub fn send(&self, cmd: OverlayCommand) {
        match cmd {
            OverlayCommand::Update(snap) => {
                if snap.phase == OverlayPhase::Idle {
                    self.focus
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .reset();
                }
                run_on_main_async(&self.app, move || {
                    macos_panel::apply_snapshot(*snap);
                });
            }
            OverlayCommand::Ripple(_pt) => {}
        }
    }

    pub fn avoid_input_sync(&self, point: Point) {
        let _ = run_on_main_sync(&self.app, move || {
            macos_panel::avoid_input_point(point);
        });
    }

    pub fn capture_excluded_sync(&self, _excluded: bool) {
        // Both macOS floating `NSPanel`s permanently set
        // `NSWindowSharingNone` at creation time.
    }

    /// Snapshots `NSWorkspace.sharedWorkspace.frontmostApplication` (ignoring
    /// Yaca's own PID) so focus can be returned if Yaca ever becomes active.
    pub fn snapshot_frontmost_focus(&self) {
        let focus = self.focus.clone();
        let _ = run_on_main_sync(&self.app, move || {
            let pid = unsafe { frontmost_app_pid_on_main() };
            focus
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_frontmost(pid);
        });
    }

    /// Restores focus to the previously active external application if Yaca is
    /// currently frontmost (for example, when the user approved a Computer Use
    /// prompt from Yaca's main window instead of the non-activating `NSPanel`).
    pub fn restore_focus_if_active(&self) {
        let focus = self.focus.clone();
        let _ = run_on_main_sync(&self.app, move || unsafe {
            let ns_app = msg_id_0(class("NSApplication"), sel("sharedApplication"));
            let yaca_active = msg_bool_0(ns_app, sel("isActive"));
            let action = focus
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .decide_restore(yaca_active);
            match action {
                FocusRestoreAction::None => {}
                FocusRestoreAction::ActivatePid(pid) => {
                    if !activate_pid_on_main(ns_app, pid) {
                        msg_void_1_id(ns_app, sel("hide:"), NIL);
                    }
                }
                FocusRestoreAction::HideSelf => {
                    msg_void_1_id(ns_app, sel("hide:"), NIL);
                }
            }
        });
    }

    pub fn shutdown(&self) {
        let _ = run_on_main_sync(&self.app, || {
            macos_panel::shutdown_panels();
        });
    }
}

/// Returns Yaca's main `NSWindow.windowNumber` (`CGWindowID`) as [`WindowId`].
///
/// Uses a lock-free cache once resolved so background `yaca-core` calls avoid
/// main-thread round trips while still guaranteeing AppKit is only touched on
/// the macOS main thread.
pub fn main_window_id(app: &AppHandle) -> Option<WindowId> {
    let cached = CACHED_MAIN_WINDOW_ID.load(Ordering::Acquire);
    if cached > 0 {
        return Some(WindowId(cached));
    }
    let app_clone = app.clone();
    let id = run_on_main_sync(app, move || query_main_window_id_on_main(&app_clone)).flatten();
    if let Some(WindowId(raw)) = id {
        CACHED_MAIN_WINDOW_ID.store(raw, Ordering::Release);
    }
    id
}

/// Excludes or restores Yaca's main `NSWindow` from desktop screenshots via
/// `NSWindow.setSharingType:`.
///
/// Caveat: `NSWindowSharingNone` hides the window from legacy CoreGraphics
/// window-server capture and `screencapture` on macOS <= 14; on macOS 15+,
/// ScreenCaptureKit capture paths may still include `NSWindowSharingNone`
/// windows unless filtered by `CGWindowID` (`host_window`). Keeping both
/// `setSharingType:` and `main_window_id` active gives defense in depth across
/// macOS versions.
pub fn set_host_capture_excluded(app: &AppHandle, excluded: bool) {
    let app_clone = app.clone();
    let _ = run_on_main_sync(app, move || {
        let Some(win) = app_clone.get_webview_window("main") else {
            return;
        };
        let Ok(ns_win) = win.ns_window() else {
            return;
        };
        if ns_win.is_null() {
            return;
        }
        unsafe {
            let num = msg_isize_0(ns_win, sel("windowNumber"));
            if num > 0 {
                CACHED_MAIN_WINDOW_ID.store(num as u64, Ordering::Release);
            }
            let sharing = if excluded {
                NS_WINDOW_SHARING_NONE
            } else {
                NS_WINDOW_SHARING_READ_ONLY
            };
            msg_void_1_usize(ns_win, sel("setSharingType:"), sharing);
        }
    });
}

/// Lowers Yaca's main `NSWindow` behind other windows via `[nsWindow orderBack:nil]`
/// without minimizing Yaca or hiding the floating `NSPanel` overlays.
pub fn lower_host_window(app: &AppHandle) -> bool {
    let app_clone = app.clone();
    run_on_main_sync(app, move || {
        let Some(win) = app_clone.get_webview_window("main") else {
            return false;
        };
        let Ok(ns_win) = win.ns_window() else {
            return false;
        };
        if ns_win.is_null() {
            return false;
        }
        unsafe {
            msg_void_1_id(ns_win, sel("orderBack:"), NIL);
        }
        true
    })
    .unwrap_or(false)
}

fn query_main_window_id_on_main(app: &AppHandle) -> Option<WindowId> {
    let win = app.get_webview_window("main")?;
    let ns_win = win.ns_window().ok()?;
    if ns_win.is_null() {
        return None;
    }
    let num = unsafe { msg_isize_0(ns_win, sel("windowNumber")) };
    if num > 0 {
        Some(WindowId(num as u64))
    } else {
        None
    }
}

unsafe fn frontmost_app_pid_on_main() -> Option<i32> {
    let workspace = msg_id_0(class("NSWorkspace"), sel("sharedWorkspace"));
    let front = msg_id_0(workspace, sel("frontmostApplication"));
    if front.is_null() {
        return None;
    }
    let pid = msg_i32_0(front, sel("processIdentifier"));
    (pid > 0).then_some(pid)
}

unsafe fn activate_pid_on_main(ns_app: *mut std::ffi::c_void, pid: i32) -> bool {
    let target = msg_id_1_i32(
        class("NSRunningApplication"),
        sel("runningApplicationWithProcessIdentifier:"),
        pid,
    );
    if target.is_null() {
        return false;
    }
    if msg_bool_0(target, sel("isTerminated")) {
        return false;
    }
    // On macOS 14+ cooperative activation lets the active app explicitly hand
    // focus to `target` before calling `activateWithOptions:`.
    let yield_sel = sel("yieldActivationToApplication:");
    if msg_bool_1_sel(ns_app, sel("respondsToSelector:"), yield_sel) {
        msg_void_1_id(ns_app, yield_sel, target);
    }
    msg_bool_1_usize(
        target,
        sel("activateWithOptions:"),
        NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS,
    )
}
