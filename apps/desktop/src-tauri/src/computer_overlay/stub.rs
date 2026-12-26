//! Non-Windows / non-macOS stub for the Computer Use visual overlay (e.g. Linux).
//!
//! Known gap: the animated window glow, floating HUD bar, and low-level
//! physical `Esc` hook currently render natively on Windows only, while macOS
//! provides a non-activating floating approval panel and Stop pill. Platforms
//! using this stub hide overlay customization controls via
//! `computer_overlay_supported() -> false` so no dead controls are shown.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tauri::AppHandle;
use yaca_core::computer::Point;

use super::{OverlayCallbacks, OverlayCommand};

pub const SUPPORTED: bool = false;
pub const HAS_APPROVAL_PANEL: bool = false;

pub struct PlatformRuntime;

impl PlatformRuntime {
    pub fn start(
        _app: AppHandle,
        _callbacks: OverlayCallbacks,
        _kb_hook_active: Arc<AtomicBool>,
    ) -> Self {
        PlatformRuntime
    }

    pub fn send(&self, _cmd: OverlayCommand) {}

    pub fn avoid_input_sync(&self, _point: Point) {}

    pub fn capture_excluded_sync(&self, _excluded: bool) {}

    pub fn snapshot_frontmost_focus(&self) {}

    pub fn restore_focus_if_active(&self) {}

    pub fn shutdown(&self) {}
}
