//! OS-level Computer Use backend: screen capture, UI accessibility trees,
//! mouse/keyboard emulation, window management, and hardware `Esc` override.
//!
//! Lives inside `yaca-core` so both the desktop shell and headless `yaca-cli`
//! exercise the exact same native OS capabilities.

pub mod cua;
pub mod keys;
pub(crate) mod macos_logic;
pub mod state;

pub use cua::{ComputerUseMode, CuaDriverConfig, CuaDriverStatus};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
mod windows_uia;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_ax;
#[cfg(target_os = "macos")]
mod macos_ffi;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(test)]
pub(crate) mod mock;

use std::fmt;
use std::sync::Arc;

use keys::{Key, KeyChord, Modifier};

/// Marker placed in `dwExtraInfo` on synthetic Win32 mouse/keyboard events
/// emitted by `WindowsBackend` so the desktop overlay hook can ignore Yaca's
/// own injected input without discarding remote-desktop or assistive events.
pub const YACA_INPUT_EXTRA_INFO: usize = 0x5941_4341;

/// Unique OS handle identifying a top-level window (Win32 `HWND`, X11 window ID,
/// macOS CGWindowID).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Physical point in virtual-screen coordinates. May be negative on displays
/// positioned left of or above the primary monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// Axis-aligned rectangle in screen or image coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn center(&self) -> Point {
        Point {
            x: self.x.saturating_add((self.width / 2) as i32),
            y: self.y.saturating_add((self.height / 2) as i32),
        }
    }

    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }

    pub fn contains_point(&self, pt: Point) -> bool {
        !self.is_empty()
            && pt.x >= self.x
            && pt.x < self.right()
            && pt.y >= self.y
            && pt.y < self.bottom()
    }

    pub fn union(&self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return *self;
        }
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Rect {
            x: left,
            y: top,
            width: (right - left).max(0) as u32,
            height: (bottom - top).max(0) as u32,
        }
    }

    pub fn intersect(&self, other: Rect) -> Option<Rect> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            return None;
        }
        Some(Rect {
            x: left,
            y: top,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        })
    }

    pub fn intersection_area(&self, other: Rect) -> u64 {
        self.intersect(other)
            .map(|r| u64::from(r.width) * u64::from(r.height))
            .unwrap_or(0)
    }
}

/// Connected display geometry in physical virtual-screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub bounds: Rect,
    pub work_area: Rect,
    /// Display scaling percentage (100 = 96 DPI, 150 = 144 DPI, 200 = 192 DPI).
    pub scale_percent: u32,
    pub primary: bool,
}

/// Visible top-level desktop window metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    pub class_name: String,
    pub process_name: String,
    pub pid: u32,
    pub bounds: Rect,
    pub focused: bool,
    pub minimized: bool,
    pub maximized: bool,
}

/// Semantic UI element extracted from the OS Accessibility / UI Automation tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNode {
    /// Short stable handle within one observation (`e1`, `e2`, ...).
    pub element_ref: String,
    pub role: String,
    pub name: String,
    /// Current text/value for editable/selectable controls; password fields are redacted.
    pub value: Option<String>,
    pub automation_id: Option<String>,
    /// Bounds in the observation's coordinate space (image space when a screenshot
    /// was captured, otherwise physical screen space).
    pub bounds: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub depth: u16,
    /// Child-index path from the target window root for re-finding the control natively.
    pub tree_path: Vec<usize>,
}

/// Unscaled PNG screenshot paired with the exact physical virtual-screen rect it covers.
#[derive(Debug, Clone)]
pub struct RawScreenshot {
    pub png: Vec<u8>,
    pub bounds: Rect,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" => Some(MouseButton::Left),
            "right" => Some(MouseButton::Right),
            "middle" => Some(MouseButton::Middle),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeMethod {
    Unicode,
    Clipboard,
}

impl TypeMethod {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unicode" | "keys" | "keystrokes" => Some(TypeMethod::Unicode),
            "clipboard" | "paste" => Some(TypeMethod::Clipboard),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    Focus,
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Debug, thiserror::Error)]
pub enum ComputerError {
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("stopped by user (Esc pressed)")]
    Escaped,
    #[error("{0}")]
    Failed(String),
}

/// Platform abstraction for native OS desktop inspection and control.
///
/// Methods are synchronous and invoked inside `tokio::task::spawn_blocking`
/// so OS/COM calls never stall the async runtime.
pub trait ComputerBackend: Send + Sync {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError>;
    fn cursor_position(&self) -> Result<Point, ComputerError>;
    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError>;
    fn foreground_window(&self) -> Result<Option<WindowInfo>, ComputerError>;

    fn capture_rect(&self, rect: Rect) -> Result<RawScreenshot, ComputerError>;
    fn capture_window(&self, id: WindowId) -> Result<RawScreenshot, ComputerError>;

    fn accessibility_tree(
        &self,
        window: Option<WindowId>,
        query: Option<&str>,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError>;

    /// Attempts a native semantic invoke/toggle/select on `node`.
    /// Returns `Ok(true)` if handled natively, `Ok(false)` if the caller should
    /// fall back to clicking the element's screen center.
    fn invoke_element(&self, window: WindowId, node: &UiNode) -> Result<bool, ComputerError>;

    /// Attempts to set an editable control's value natively (e.g. UIA `ValuePattern`).
    /// Returns `Ok(true)` if handled natively, `Ok(false)` to fall back to click + type.
    fn set_element_value(
        &self,
        window: WindowId,
        node: &UiNode,
        text: &str,
    ) -> Result<bool, ComputerError>;

    fn move_mouse(&self, x: i32, y: i32) -> Result<(), ComputerError>;
    fn mouse_down(&self, button: MouseButton) -> Result<(), ComputerError>;
    fn mouse_up(&self, button: MouseButton) -> Result<(), ComputerError>;
    fn mouse_click(
        &self,
        x: i32,
        y: i32,
        button: MouseButton,
        clicks: u8,
        modifiers: &[Modifier],
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError>;
    fn mouse_drag(
        &self,
        points: &[Point],
        button: MouseButton,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError>;
    fn mouse_scroll(
        &self,
        x: Option<i32>,
        y: Option<i32>,
        dx: i32,
        dy: i32,
    ) -> Result<(), ComputerError>;

    fn key_chord(
        &self,
        chord: &KeyChord,
        repeat: u8,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError>;
    fn key_down(&self, key: Key) -> Result<(), ComputerError>;
    fn key_up(&self, key: Key) -> Result<(), ComputerError>;
    fn type_text(
        &self,
        text: &str,
        method: TypeMethod,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError>;

    fn launch_app(&self, app: &str, args: &[String]) -> Result<Option<u32>, ComputerError>;
    fn window_action(&self, id: WindowId, action: WindowAction) -> Result<(), ComputerError>;
    fn move_resize_window(&self, id: WindowId, rect: Rect) -> Result<(), ComputerError>;

    /// Looks up one window by id, including minimized windows.
    fn window_by_id(&self, id: WindowId) -> Result<Option<WindowInfo>, ComputerError> {
        Ok(self.list_windows()?.into_iter().find(|w| w.id == id))
    }

    /// Returns visible dialog, warning, or popup windows belonging to `id`
    /// (owned modals such as Office save/confirm prompts, `#32770` dialogs,
    /// context menus, or active same-app popups stacked above `id`), topmost first.
    fn related_popup_windows(&self, _id: WindowId) -> Result<Vec<WindowInfo>, ComputerError> {
        Ok(Vec::new())
    }

    /// Returns the topmost visible top-level window covering `(x, y)` in Z-order,
    /// optionally skipping `exclude` (such as the host app's own window).
    fn window_at_point(
        &self,
        x: i32,
        y: i32,
        exclude: Option<WindowId>,
    ) -> Result<Option<WindowInfo>, ComputerError> {
        let windows = self.list_windows()?;
        // Fallback iterates focused windows first, then visible windows containing the point.
        let contains = |w: &WindowInfo| {
            !w.minimized
                && exclude != Some(w.id)
                && x >= w.bounds.x
                && x < w.bounds.right()
                && y >= w.bounds.y
                && y < w.bounds.bottom()
        };
        Ok(windows
            .iter()
            .find(|w| w.focused && contains(w))
            .or_else(|| windows.iter().find(|w| contains(w)))
            .cloned())
    }

    /// Lowers a window to the bottom of the Z-order without activating it so it
    /// cannot intercept a click aimed underneath it.
    fn send_window_to_back(&self, _id: WindowId) -> Result<(), ComputerError> {
        Ok(())
    }

    /// Waits briefly if a physical mouse button is still held (for example right
    /// after the human clicked "Allow" in a permission prompt).
    fn wait_mouse_buttons_released(&self, _max_wait_ms: u64) {}

    /// Hardware `Esc` kill-switch check: true while the physical Escape key is held.
    fn escape_pressed(&self) -> bool;

    /// Emergency cleanup releasing any modifier keys or mouse buttons that might be held.
    fn release_all_inputs(&self);
}

/// Headless telemetry emitted by Computer Use tools so a host shell (e.g. a
/// desktop overlay) can highlight the target window, move its own HUD away from
/// an upcoming click, or hide itself during screenshots without `yaca-core`
/// knowing anything about windows or UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComputerEvent {
    /// About to capture a screenshot from the OS display/window.
    /// When `hide_host` is `true`, the host shell should temporarily exclude
    /// its own window from capture (e.g. `WDA_EXCLUDEFROMCAPTURE`) so full-screen
    /// snapshots show the real desktop and apps behind it.
    BeforeCapture { hide_host: bool },
    /// Finished capturing a screenshot.
    AfterCapture,
    /// About to inject physical pointer input at `point`.
    BeforeInput {
        point: Option<Point>,
        click: bool,
    },
    /// Human-readable status and target geometry for the active desktop step.
    Activity {
        window_id: Option<WindowId>,
        window_bounds: Option<Rect>,
        point: Option<Point>,
        label: String,
    },
    /// A Computer Use call aborted because of an Escape stop or cancellation.
    Escaped,
}

/// Optional host observer attached to a session's [`state::ComputerState`].
pub trait ComputerObserver: Send + Sync {
    fn on_event(&self, event: ComputerEvent);

    /// Returns the host application's own window id (e.g. Yaca's desktop window)
    /// so Computer Use never accidentally focuses, captures, or clicks on the
    /// host permission dialog instead of the target app.
    fn host_window(&self) -> Option<WindowId> {
        None
    }

    /// Returns `true` if the host has detected a physical human stop (e.g. via
    /// a low-level keyboard hook that ignores injected keys).
    fn is_escaped(&self) -> bool {
        false
    }

    /// Returns `true` when [`Self::is_escaped`] already monitors physical `Esc`
    /// presses via an OS hook, so tools should not also poll `GetAsyncKeyState`
    /// (which cannot distinguish synthetic `Esc` keys sent by the agent itself).
    fn handles_physical_escape(&self) -> bool {
        false
    }

    /// Lowers the host application's own window behind other windows without
    /// activating, minimizing, or hiding floating overlay panels. Returns
    /// `true` when handled natively (e.g. macOS `[NSWindow orderBack:nil]` on
    /// the main thread); otherwise callers fall back to
    /// [`ComputerBackend::send_window_to_back`].
    fn lower_host_window(&self) -> bool {
        false
    }
}

/// Cloneable, debuggable handle wrapping a [`ComputerObserver`] for [`crate::SessionConfig`].
#[derive(Clone)]
pub struct ComputerObserverHandle(Arc<dyn ComputerObserver>);

impl ComputerObserverHandle {
    pub fn new(observer: Arc<dyn ComputerObserver>) -> Self {
        ComputerObserverHandle(observer)
    }

    pub fn into_inner(self) -> Arc<dyn ComputerObserver> {
        self.0
    }
}

impl fmt::Debug for ComputerObserverHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ComputerObserverHandle(..)")
    }
}

/// Cloneable, debuggable handle wrapping a [`ComputerBackend`] so tests or
/// custom hosts can supply a driver through [`crate::SessionConfig`].
#[derive(Clone)]
pub struct ComputerDriver(Arc<dyn ComputerBackend>);

impl ComputerDriver {
    pub fn new(backend: Arc<dyn ComputerBackend>) -> Self {
        ComputerDriver(backend)
    }

    pub fn into_inner(self) -> Arc<dyn ComputerBackend> {
        self.0
    }
}

impl fmt::Debug for ComputerDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ComputerDriver(..)")
    }
}

/// Returns the native OS Computer Use backend for the current platform.
pub fn native_backend() -> Arc<dyn ComputerBackend> {
    #[cfg(target_os = "windows")]
    {
        Arc::new(windows::WindowsBackend::new())
    }
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacOsBackend::new())
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux::LinuxBackend::new())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Arc::new(UnsupportedBackend)
    }
}

/// Computes the union virtual-screen rectangle covering all monitors.
pub fn virtual_screen_bounds(monitors: &[MonitorInfo]) -> Option<Rect> {
    let first = monitors.first()?;
    let mut left = first.bounds.x;
    let mut top = first.bounds.y;
    let mut right = first.bounds.right();
    let mut bottom = first.bounds.bottom();
    for m in &monitors[1..] {
        left = left.min(m.bounds.x);
        top = top.min(m.bounds.y);
        right = right.max(m.bounds.right());
        bottom = bottom.max(m.bounds.bottom());
    }
    Some(Rect {
        x: left,
        y: top,
        width: (right - left).max(0) as u32,
        height: (bottom - top).max(0) as u32,
    })
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
struct UnsupportedBackend;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
impl ComputerBackend for UnsupportedBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn cursor_position(&self) -> Result<Point, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn foreground_window(&self) -> Result<Option<WindowInfo>, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn capture_rect(&self, _rect: Rect) -> Result<RawScreenshot, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn capture_window(&self, _id: WindowId) -> Result<RawScreenshot, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn accessibility_tree(
        &self,
        _window: Option<WindowId>,
        _query: Option<&str>,
        _max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn invoke_element(&self, _window: WindowId, _node: &UiNode) -> Result<bool, ComputerError> {
        Ok(false)
    }
    fn set_element_value(
        &self,
        _window: WindowId,
        _node: &UiNode,
        _text: &str,
    ) -> Result<bool, ComputerError> {
        Ok(false)
    }
    fn move_mouse(&self, _x: i32, _y: i32) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn mouse_down(&self, _button: MouseButton) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn mouse_up(&self, _button: MouseButton) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn mouse_click(
        &self,
        _x: i32,
        _y: i32,
        _button: MouseButton,
        _clicks: u8,
        _modifiers: &[Modifier],
        _abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn mouse_drag(
        &self,
        _points: &[Point],
        _button: MouseButton,
        _abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn mouse_scroll(
        &self,
        _x: Option<i32>,
        _y: Option<i32>,
        _dx: i32,
        _dy: i32,
    ) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn key_chord(
        &self,
        _chord: &KeyChord,
        _repeat: u8,
        _abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn key_down(&self, _key: Key) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn key_up(&self, _key: Key) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn type_text(
        &self,
        _text: &str,
        _method: TypeMethod,
        _abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn launch_app(&self, _app: &str, _args: &[String]) -> Result<Option<u32>, ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn window_action(&self, _id: WindowId, _action: WindowAction) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn move_resize_window(&self, _id: WindowId, _rect: Rect) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "Computer Use is not implemented on this operating system".into(),
        ))
    }
    fn escape_pressed(&self) -> bool {
        false
    }
    fn release_all_inputs(&self) {}
}
