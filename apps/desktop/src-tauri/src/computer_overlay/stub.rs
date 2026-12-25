//! Non-Windows stub for the Computer Use visual overlay.
//!
//! Known gap: the animated window glow, floating HUD bar, and low-level
//! physical `Esc` hook currently render natively on Windows only. Non-Windows
//! desktop builds hide overlay customization controls via
//! `computer_overlay_supported() -> false` so no dead controls are shown.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use yaca_core::computer::Point;

use super::{OverlayCallbacks, OverlayCommand};

pub const SUPPORTED: bool = false;

pub struct PlatformRuntime;

impl PlatformRuntime {
    pub fn start(_callbacks: OverlayCallbacks, _kb_hook_active: Arc<AtomicBool>) -> Self {
        PlatformRuntime
    }

    pub fn send(&self, _cmd: OverlayCommand) {}

    pub fn avoid_input_sync(&self, _point: Point) {}

    pub fn capture_excluded_sync(&self, _excluded: bool) {}

    pub fn shutdown(&self) {}
}
