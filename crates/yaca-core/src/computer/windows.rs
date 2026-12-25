//! Native Windows Computer Use backend using Win32 GDI, DWM, SendInput,
//! Clipboard, and UI Automation (`windows_uia`).

use std::cell::Cell;
use std::ffi::OsStr;
use std::io::Cursor;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFOEXW, SRCCOPY,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_CONTROL, VK_ESCAPE, VK_LBUTTON,
    VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RETURN, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetSystemMetrics, GetTopWindow, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, MoveWindow, PostMessageW, SetCursorPos, SetForegroundWindow,
    SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, GW_OWNER, HWND_BOTTOM,
    MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, WHEEL_DELTA, WM_CLOSE, WS_EX_DLGMODALFRAME, WS_EX_TOPMOST, WS_POPUP,
};

use super::keys::{Key, KeyChord, Modifier};
use super::{
    windows_uia, ComputerBackend, ComputerError, MonitorInfo, MouseButton, Point, RawScreenshot,
    Rect, TypeMethod, UiNode, WindowAction, WindowId, WindowInfo,
};

const CF_UNICODETEXT: u32 = 13;
const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

static DPI_INIT: Once = Once::new();
/// Timestamp (ms since epoch) of our own synthetic `VK_ESCAPE` injection so
/// `GetAsyncKeyState` does not mistake an agent-sent Escape for a human stop.
static LAST_INJECTED_ESCAPE_MS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static THREAD_DPI_AWARE: Cell<bool> = const { Cell::new(false) };
}

/// Ensures the current worker thread (`tokio::task::spawn_blocking`) operates in
/// Per-Monitor DPI Aware v2 coordinates so `GetCursorPos`, `SetCursorPos`,
/// `GetWindowRect`, `EnumDisplayMonitors`, and `BitBlt` all share identical
/// physical virtual-screen pixels across mixed-DPI multi-monitor setups.
fn ensure_thread_dpi_aware() {
    THREAD_DPI_AWARE.with(|flag| {
        if !flag.get() {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            flag.set(true);
        }
    });
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn note_if_escape(vk: u16) {
    if vk == VK_ESCAPE {
        LAST_INJECTED_ESCAPE_MS.store(now_millis(), Ordering::Relaxed);
    }
}

pub struct WindowsBackend;

impl WindowsBackend {
    pub fn new() -> Self {
        DPI_INIT.call_once(|| {
            // Ensure physical coordinates agree across GDI capture, GetWindowRect,
            // SendInput, and UI Automation even when running headless from yaca-cli.
            unsafe {
                let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
        });
        WindowsBackend
    }
}

impl ComputerBackend for WindowsBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError> {
        ensure_thread_dpi_aware();
        let mut monitors: Vec<MonitorInfo> = Vec::new();
        let ok = unsafe {
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(enum_monitor_proc),
                &mut monitors as *mut Vec<MonitorInfo> as LPARAM,
            )
        };
        if ok == 0 && monitors.is_empty() {
            return Err(ComputerError::Failed("EnumDisplayMonitors failed".into()));
        }
        // Sort primary monitor first, then left-to-right for deterministic indexing.
        monitors.sort_by(|a, b| {
            b.primary
                .cmp(&a.primary)
                .then_with(|| a.bounds.x.cmp(&b.bounds.x))
                .then_with(|| a.bounds.y.cmp(&b.bounds.y))
        });
        for (idx, m) in monitors.iter_mut().enumerate() {
            m.index = idx;
        }
        Ok(monitors)
    }

    fn cursor_position(&self) -> Result<Point, ComputerError> {
        ensure_thread_dpi_aware();
        let mut pt = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut pt) } == 0 {
            return Err(ComputerError::Failed("GetCursorPos failed".into()));
        }
        Ok(Point { x: pt.x, y: pt.y })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError> {
        ensure_thread_dpi_aware();
        let foreground = unsafe { GetForegroundWindow() };
        let mut state = EnumWindowState {
            foreground,
            windows: Vec::new(),
        };
        unsafe {
            EnumWindows(
                Some(enum_window_proc),
                &mut state as *mut EnumWindowState as LPARAM,
            );
        }
        Ok(state.windows)
    }

    fn foreground_window(&self) -> Result<Option<WindowInfo>, ComputerError> {
        ensure_thread_dpi_aware();
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return Ok(None);
        }
        Ok(window_info(hwnd, hwnd))
    }

    fn capture_rect(&self, rect: Rect) -> Result<RawScreenshot, ComputerError> {
        ensure_thread_dpi_aware();
        if rect.is_empty() {
            return Err(ComputerError::InvalidInput(
                "capture rectangle has zero width or height".into(),
            ));
        }
        capture_screen_gdi(rect)
    }

    fn capture_window(&self, id: WindowId) -> Result<RawScreenshot, ComputerError> {
        ensure_thread_dpi_aware();
        let hwnd = to_hwnd(id)?;
        let bounds = visible_window_rect(hwnd).ok_or_else(|| {
            ComputerError::NotFound(format!("window {} has no visible bounds", id.0))
        })?;
        if bounds.is_empty() {
            return Err(ComputerError::NotFound(format!(
                "window {} is minimized or has zero size",
                id.0
            )));
        }

        // Prefer PrintWindow(PW_RENDERFULLCONTENT) so partially occluded windows
        // render cleanly; fall back to screen BitBlt if the bitmap is empty.
        if let Ok(shot) = capture_window_print(hwnd, bounds) {
            return Ok(shot);
        }
        capture_screen_gdi(bounds)
    }

    fn accessibility_tree(
        &self,
        window: Option<WindowId>,
        query: Option<&str>,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError> {
        let target = match window {
            Some(id) => id,
            None => {
                let fg = unsafe { GetForegroundWindow() };
                if fg.is_null() {
                    return Ok(Vec::new());
                }
                WindowId(fg as usize as u64)
            }
        };
        windows_uia::inspect_tree(target, query, max_nodes)
    }

    fn invoke_element(&self, window: WindowId, node: &UiNode) -> Result<bool, ComputerError> {
        windows_uia::invoke_element(window, node)
    }

    fn set_element_value(
        &self,
        window: WindowId,
        node: &UiNode,
        text: &str,
    ) -> Result<bool, ComputerError> {
        windows_uia::set_element_value(window, node, text)
    }

    fn move_mouse(&self, x: i32, y: i32) -> Result<(), ComputerError> {
        send_mouse_move(x, y)
    }

    fn mouse_down(&self, button: MouseButton) -> Result<(), ComputerError> {
        send_mouse_flags(mouse_down_flag(button), 0)
    }

    fn mouse_up(&self, button: MouseButton) -> Result<(), ComputerError> {
        send_mouse_flags(mouse_up_flag(button), 0)
    }

    fn mouse_click(
        &self,
        x: i32,
        y: i32,
        button: MouseButton,
        clicks: u8,
        modifiers: &[Modifier],
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        ensure_thread_dpi_aware();
        let count = clicks.clamp(1, 3);
        self.wait_mouse_buttons_released(300);
        send_mouse_move(x, y)?;
        thread::sleep(Duration::from_millis(24));

        for &m in modifiers {
            let (vk, ext) = m.win_vk();
            send_key_vk(vk, ext, false)?;
        }

        let result = (|| {
            for i in 0..count {
                if abort() {
                    return Err(ComputerError::Escaped);
                }
                // Re-verify cursor is still at the physical target right before
                // pressing down (guards against slight user hand drift after
                // clicking an approval button on another monitor).
                ensure_cursor_at(x, y)?;
                send_mouse_flags(mouse_down_flag(button), 0)?;
                thread::sleep(Duration::from_millis(24));
                send_mouse_flags(mouse_up_flag(button), 0)?;
                if i + 1 < count {
                    thread::sleep(Duration::from_millis(50));
                }
            }
            Ok(())
        })();

        for &m in modifiers.iter().rev() {
            let (vk, ext) = m.win_vk();
            let _ = send_key_vk(vk, ext, true);
        }
        result
    }

    fn mouse_drag(
        &self,
        points: &[Point],
        button: MouseButton,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        ensure_thread_dpi_aware();
        if points.len() < 2 {
            return Err(ComputerError::InvalidInput(
                "drag requires at least 2 points".into(),
            ));
        }

        self.wait_mouse_buttons_released(300);
        let start = points[0];
        send_mouse_move(start.x, start.y)?;
        thread::sleep(Duration::from_millis(20));
        if abort() {
            return Err(ComputerError::Escaped);
        }
        ensure_cursor_at(start.x, start.y)?;

        send_mouse_flags(mouse_down_flag(button), 0)?;
        thread::sleep(Duration::from_millis(25));

        let drag_res = (|| {
            for pair in points.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let dist = (((b.x - a.x) as f64).hypot((b.y - a.y) as f64)).max(1.0);
                let steps = ((dist / 14.0).ceil() as u32).clamp(2, 60);
                for s in 1..=steps {
                    if abort() {
                        return Err(ComputerError::Escaped);
                    }
                    let t = f64::from(s) / f64::from(steps);
                    let px = (f64::from(a.x) + f64::from(b.x - a.x) * t).round() as i32;
                    let py = (f64::from(a.y) + f64::from(b.y - a.y) * t).round() as i32;
                    send_mouse_move(px, py)?;
                    thread::sleep(Duration::from_millis(6));
                }
            }
            Ok(())
        })();

        // Always release the held mouse button, even if aborted mid-drag.
        let _ = send_mouse_flags(mouse_up_flag(button), 0);
        drag_res
    }

    fn mouse_scroll(
        &self,
        x: Option<i32>,
        y: Option<i32>,
        dx: i32,
        dy: i32,
    ) -> Result<(), ComputerError> {
        ensure_thread_dpi_aware();
        if let (Some(x), Some(y)) = (x, y) {
            send_mouse_move(x, y)?;
            thread::sleep(Duration::from_millis(12));
        }
        // Convention: positive `dy` scrolls down; Win32 `MOUSEEVENTF_WHEEL` uses
        // negative deltas for downward scrolling (`-WHEEL_DELTA` per notch).
        if dy != 0 {
            let delta = (-dy).saturating_mul(WHEEL_DELTA as i32);
            send_mouse_flags(MOUSEEVENTF_WHEEL, delta as u32)?;
        }
        if dx != 0 {
            let delta = dx.saturating_mul(WHEEL_DELTA as i32);
            send_mouse_flags(MOUSEEVENTF_HWHEEL, delta as u32)?;
        }
        Ok(())
    }

    fn key_chord(
        &self,
        chord: &KeyChord,
        repeat: u8,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        let count = repeat.clamp(1, 50);
        let (vk, ext) = chord.key.win_vk().ok_or_else(|| {
            ComputerError::InvalidInput(format!(
                "key \"{}\" is not mapped to a Windows virtual key",
                chord.key.display_name()
            ))
        })?;

        for i in 0..count {
            if abort() {
                return Err(ComputerError::Escaped);
            }
            for &m in &chord.modifiers {
                let (mvk, mext) = m.win_vk();
                send_key_vk(mvk, mext, false)?;
            }
            let press = (|| {
                send_key_vk(vk, ext, false)?;
                thread::sleep(Duration::from_millis(12));
                send_key_vk(vk, ext, true)?;
                Ok(())
            })();
            for &m in chord.modifiers.iter().rev() {
                let (mvk, mext) = m.win_vk();
                let _ = send_key_vk(mvk, mext, true);
            }
            press?;
            if i + 1 < count {
                thread::sleep(Duration::from_millis(30));
            }
        }
        Ok(())
    }

    fn key_down(&self, key: Key) -> Result<(), ComputerError> {
        let (vk, ext) = key.win_vk().ok_or_else(|| {
            ComputerError::InvalidInput(format!(
                "key \"{}\" cannot be held via virtual key",
                key.display_name()
            ))
        })?;
        send_key_vk(vk, ext, false)
    }

    fn key_up(&self, key: Key) -> Result<(), ComputerError> {
        let (vk, ext) = key.win_vk().ok_or_else(|| {
            ComputerError::InvalidInput(format!(
                "key \"{}\" cannot be released via virtual key",
                key.display_name()
            ))
        })?;
        send_key_vk(vk, ext, true)
    }

    fn type_text(
        &self,
        text: &str,
        method: TypeMethod,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        if text.is_empty() {
            return Ok(());
        }
        if abort() {
            return Err(ComputerError::Escaped);
        }
        match method {
            TypeMethod::Unicode => type_unicode(text, abort),
            TypeMethod::Clipboard => type_via_clipboard(text, abort),
        }
    }

    fn launch_app(&self, app: &str, args: &[String]) -> Result<Option<u32>, ComputerError> {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return Err(ComputerError::InvalidInput("app name is empty".into()));
        }
        let child = std::process::Command::new(trimmed)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| ComputerError::Failed(format!("failed to launch \"{trimmed}\": {e}")))?;
        Ok(Some(child.id()))
    }

    fn window_action(&self, id: WindowId, action: WindowAction) -> Result<(), ComputerError> {
        let hwnd = to_hwnd(id)?;
        unsafe {
            match action {
                WindowAction::Focus => {
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                    // Attach briefly to the foreground window's input queue so
                    // Windows grants focus reliably even when Yaca is not foreground.
                    let fg = GetForegroundWindow();
                    let fg_thread = if fg.is_null() {
                        0
                    } else {
                        GetWindowThreadProcessId(fg, null_mut())
                    };
                    let cur_thread = GetCurrentThreadId();
                    let attached =
                        fg_thread != 0 && fg_thread != cur_thread && AttachThreadInput(cur_thread, fg_thread, 1) != 0;
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                    if attached {
                        let _ = AttachThreadInput(cur_thread, fg_thread, 0);
                    }
                }
                WindowAction::Minimize => {
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
                WindowAction::Maximize => {
                    ShowWindow(hwnd, SW_MAXIMIZE);
                }
                WindowAction::Restore => {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                WindowAction::Close => {
                    if PostMessageW(hwnd, WM_CLOSE, 0, 0) == 0 {
                        return Err(ComputerError::Failed(format!(
                            "failed to post WM_CLOSE to window {}",
                            id.0
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn move_resize_window(&self, id: WindowId, rect: Rect) -> Result<(), ComputerError> {
        ensure_thread_dpi_aware();
        let hwnd = to_hwnd(id)?;
        if rect.is_empty() {
            return Err(ComputerError::InvalidInput(
                "window width and height must be positive".into(),
            ));
        }
        unsafe {
            if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            if MoveWindow(hwnd, rect.x, rect.y, rect.width as i32, rect.height as i32, 1) == 0 {
                return Err(ComputerError::Failed(format!(
                    "MoveWindow failed for window {}",
                    id.0
                )));
            }
        }
        Ok(())
    }

    fn window_by_id(&self, id: WindowId) -> Result<Option<WindowInfo>, ComputerError> {
        ensure_thread_dpi_aware();
        let hwnd = id.0 as usize as HWND;
        if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
            return Ok(None);
        }
        let fg = unsafe { GetForegroundWindow() };
        Ok(window_info_ex(hwnd, fg, true))
    }

    fn related_popup_windows(&self, id: WindowId) -> Result<Vec<WindowInfo>, ComputerError> {
        ensure_thread_dpi_aware();
        let target_hwnd = id.0 as usize as HWND;
        if target_hwnd.is_null() || unsafe { IsWindow(target_hwnd) } == 0 {
            return Ok(Vec::new());
        }
        let Some(target_bounds) = visible_window_rect(target_hwnd) else {
            return Ok(Vec::new());
        };
        let mut target_pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(target_hwnd, &mut target_pid);
        }
        let monitors = self.list_monitors().unwrap_or_default();
        let target_monitor = monitors
            .iter()
            .max_by_key(|m| target_bounds.intersection_area(m.bounds))
            .map(|m| m.bounds);

        let mut popups = Vec::new();
        unsafe {
            let fg = GetForegroundWindow();
            let mut cur = GetTopWindow(null_mut());
            let mut above_target = true;
            let mut guard = 0usize;
            while !cur.is_null() && guard < 1024 {
                guard += 1;
                if cur == target_hwnd {
                    above_target = false;
                    cur = GetWindow(cur, GW_HWNDNEXT);
                    continue;
                }
                if IsWindowVisible(cur) != 0 && IsIconic(cur) == 0 {
                    let owned_by_target = is_owned_by(cur, target_hwnd);
                    let mut cur_pid = 0u32;
                    GetWindowThreadProcessId(cur, &mut cur_pid);
                    let same_pid_above = above_target && target_pid != 0 && cur_pid == target_pid;
                    let focused_above = above_target && cur == fg;

                    if owned_by_target || same_pid_above || focused_above {
                        if let Some(info) = window_info_ex(cur, fg, true) {
                            if !is_ignored_shell_or_overlay(&info.class_name)
                                && !info.bounds.is_empty()
                            {
                                let dialog_like = is_dialog_or_popup_window(cur, &info.class_name);
                                let on_same_monitor = target_monitor
                                    .is_none_or(|mon| mon.contains_point(info.bounds.center()));
                                let overlaps_target =
                                    target_bounds.intersection_area(info.bounds) > 0;

                                let include = if owned_by_target {
                                    true
                                } else if same_pid_above {
                                    dialog_like || (on_same_monitor && overlaps_target)
                                } else {
                                    // Cross-process focused modal dialog (e.g. Print, File Open/Save,
                                    // Office/Windows warning) sitting above the target on its monitor.
                                    focused_above && dialog_like && on_same_monitor
                                };
                                if include {
                                    popups.push(info);
                                }
                            }
                        }
                    }
                }
                cur = GetWindow(cur, GW_HWNDNEXT);
            }
        }
        Ok(popups)
    }

    fn window_at_point(
        &self,
        x: i32,
        y: i32,
        exclude: Option<WindowId>,
    ) -> Result<Option<WindowInfo>, ComputerError> {
        ensure_thread_dpi_aware();
        unsafe {
            let fg = GetForegroundWindow();
            let mut cur = GetTopWindow(null_mut());
            let mut guard = 0usize;
            while !cur.is_null() && guard < 1024 {
                guard += 1;
                let id = WindowId(cur as usize as u64);
                if exclude != Some(id) && IsWindowVisible(cur) != 0 && IsIconic(cur) == 0 {
                    if let Some(info) = window_info(cur, fg) {
                        // Skip our own overlay windows and empty shells.
                        let is_overlay = info.class_name.starts_with("YacaComputer");
                        if !is_overlay
                            && !info.bounds.is_empty()
                            && x >= info.bounds.x
                            && x < info.bounds.right()
                            && y >= info.bounds.y
                            && y < info.bounds.bottom()
                        {
                            return Ok(Some(info));
                        }
                    }
                }
                cur = GetWindow(cur, GW_HWNDNEXT);
            }
        }
        Ok(None)
    }

    fn send_window_to_back(&self, id: WindowId) -> Result<(), ComputerError> {
        let hwnd = to_hwnd(id)?;
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    fn wait_mouse_buttons_released(&self, max_wait_ms: u64) {
        let deadline = std::time::Instant::now() + Duration::from_millis(max_wait_ms);
        while std::time::Instant::now() < deadline {
            let down = unsafe {
                (GetAsyncKeyState(i32::from(VK_LBUTTON)) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(i32::from(VK_RBUTTON)) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(i32::from(VK_MBUTTON)) as u16 & 0x8000) != 0
            };
            if !down {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn escape_pressed(&self) -> bool {
        let last = LAST_INJECTED_ESCAPE_MS.load(Ordering::Relaxed);
        if last != 0 && now_millis().saturating_sub(last) < 150 {
            return false;
        }
        // High bit (0x8000) is set while the physical key is currently down.
        let state = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) };
        (state as u16 & 0x8000) != 0
    }

    fn release_all_inputs(&self) {
        for (vk, ext) in [
            (VK_CONTROL, false),
            (VK_SHIFT, false),
            (VK_MENU, false),
            (VK_LWIN, true),
        ] {
            let _ = send_key_vk(vk, ext, true);
        }
        for flag in [MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_MIDDLEUP] {
            let _ = send_mouse_flags(flag, 0);
        }
    }
}

// --- Monitors & Windows enumeration -----------------------------------------

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let monitors = &mut *(lparam as *mut Vec<MonitorInfo>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info.monitorInfo) == 0 {
        return 1;
    }

    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let _ = GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    let scale_percent = ((f64::from(dpi_x) / 96.0) * 100.0).round() as u32;

    let name_len = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let name = String::from_utf16_lossy(&info.szDevice[..name_len]);

    monitors.push(MonitorInfo {
        index: monitors.len(),
        name,
        bounds: rect_from_win(info.monitorInfo.rcMonitor),
        work_area: rect_from_win(info.monitorInfo.rcWork),
        scale_percent: scale_percent.max(100),
        primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
    });
    1
}

struct EnumWindowState {
    foreground: HWND,
    windows: Vec<WindowInfo>,
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam as *mut EnumWindowState);
    if let Some(info) = window_info(hwnd, state.foreground) {
        state.windows.push(info);
    }
    1
}

fn window_info(hwnd: HWND, foreground: HWND) -> Option<WindowInfo> {
    window_info_ex(hwnd, foreground, false)
}

fn window_info_ex(hwnd: HWND, foreground: HWND, allow_empty_title: bool) -> Option<WindowInfo> {
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return None;
        }
        // Skip DWM-cloaked UWP background windows that Windows reports as "visible".
        let mut cloaked: u32 = 0;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if hr == 0 && cloaked != 0 {
            return None;
        }

        let title_len = GetWindowTextLengthW(hwnd);
        let title = if title_len > 0 {
            let mut title_buf = vec![0u16; (title_len + 1) as usize];
            let copied = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            String::from_utf16_lossy(&title_buf[..copied.max(0) as usize])
                .trim()
                .to_string()
        } else {
            String::new()
        };
        if title.is_empty() && !allow_empty_title {
            return None;
        }

        let mut class_buf = [0u16; 256];
        let class_len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        let class_name = String::from_utf16_lossy(&class_buf[..class_len.max(0) as usize]);

        let bounds = visible_window_rect(hwnd)?;
        let minimized = IsIconic(hwnd) != 0;
        let maximized = IsZoomed(hwnd) != 0;
        if !minimized && (bounds.width < 16 || bounds.height < 16) {
            return None;
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process_name = process_name_for_pid(pid).unwrap_or_default();

        Some(WindowInfo {
            id: WindowId(hwnd as usize as u64),
            title,
            class_name,
            process_name,
            pid,
            bounds,
            focused: hwnd == foreground,
            minimized,
            maximized,
        })
    }
}

unsafe fn is_owned_by(mut hwnd: HWND, ancestor: HWND) -> bool {
    for _ in 0..4 {
        let owner = GetWindow(hwnd, GW_OWNER);
        if owner.is_null() {
            return false;
        }
        if owner == ancestor {
            return true;
        }
        hwnd = owner;
    }
    false
}

fn is_ignored_shell_or_overlay(class_name: &str) -> bool {
    class_name.starts_with("YacaComputer")
        || matches!(
            class_name,
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Progman"
                | "WorkerW"
                | "NotifyIconOverflowWindow"
                | "TaskListThumbnailWnd"
                | "Shell_InputSwitchTopLevelWindow"
                | "Windows.UI.Core.CoreWindow"
                | "tooltips_class32"
        )
}

unsafe fn is_dialog_or_popup_window(hwnd: HWND, class_name: &str) -> bool {
    if class_name == "#32770"
        || class_name == "#32768"
        || class_name == "ComboLBox"
        || class_name == "NUIDialog"
        || class_name == "NetUIHWND"
        || class_name == "TaskDialog"
        || class_name == "Credential Dialog Xaml Host"
        || class_name.starts_with("bosa_sdm_")
        || class_name.contains("Dialog")
        || class_name.contains("Popup")
    {
        return true;
    }
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    (style & WS_POPUP) != 0
        || (ex_style & WS_EX_DLGMODALFRAME) != 0
        || (ex_style & WS_EX_TOPMOST) != 0
}

fn visible_window_rect(hwnd: HWND) -> Option<Rect> {
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut rect as *mut RECT as *mut core::ffi::c_void,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr == 0 && rect.right > rect.left && rect.bottom > rect.top {
            return Some(rect_from_win(rect));
        }
        if GetWindowRect(hwnd, &mut rect) != 0 {
            return Some(rect_from_win(rect));
        }
        None
    }
}

fn process_name_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .or(Some(full))
    }
}

fn rect_from_win(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(0) as u32,
        height: (r.bottom - r.top).max(0) as u32,
    }
}

fn to_hwnd(id: WindowId) -> Result<HWND, ComputerError> {
    let hwnd = id.0 as usize as HWND;
    if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
        return Err(ComputerError::NotFound(format!(
            "window {} does not exist anymore",
            id.0
        )));
    }
    Ok(hwnd)
}

// --- Screen & Window Capture (GDI) ------------------------------------------

fn capture_screen_gdi(rect: Rect) -> Result<RawScreenshot, ComputerError> {
    let width = rect.width;
    let height = rect.height;
    unsafe {
        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err(ComputerError::Failed("GetDC(screen) failed".into()));
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return Err(ComputerError::Failed("CreateCompatibleDC failed".into()));
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
        if bitmap.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err(ComputerError::Failed(
                "CreateCompatibleBitmap failed".into(),
            ));
        }
        let old = SelectObject(mem_dc, bitmap);
        let blt = BitBlt(
            mem_dc,
            0,
            0,
            width as i32,
            height as i32,
            screen_dc,
            rect.x,
            rect.y,
            SRCCOPY | CAPTUREBLT,
        );
        let pixels = if blt != 0 {
            read_dib_rgba(mem_dc, bitmap, width, height)
        } else {
            Err(ComputerError::Failed("BitBlt screen capture failed".into()))
        };
        SelectObject(mem_dc, old);
        DeleteObject(bitmap);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);

        let rgba = pixels?;
        encode_screenshot(rgba, rect, width, height)
    }
}

fn capture_window_print(hwnd: HWND, bounds: Rect) -> Result<RawScreenshot, ComputerError> {
    unsafe {
        let mut raw_rect: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut raw_rect) == 0 {
            return Err(ComputerError::Failed("GetWindowRect failed".into()));
        }
        let full_w = (raw_rect.right - raw_rect.left).max(0) as u32;
        let full_h = (raw_rect.bottom - raw_rect.top).max(0) as u32;
        if full_w == 0 || full_h == 0 {
            return Err(ComputerError::Failed("window has empty rect".into()));
        }

        let screen_dc = GetDC(null_mut());
        if screen_dc.is_null() {
            return Err(ComputerError::Failed("GetDC failed".into()));
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
            return Err(ComputerError::Failed("CreateCompatibleDC failed".into()));
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, full_w as i32, full_h as i32);
        if bitmap.is_null() {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
            return Err(ComputerError::Failed(
                "CreateCompatibleBitmap failed".into(),
            ));
        }
        let old = SelectObject(mem_dc, bitmap);
        let ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT);
        let pixels = if ok != 0 {
            read_dib_rgba(mem_dc, bitmap, full_w, full_h)
        } else {
            Err(ComputerError::Failed("PrintWindow failed".into()))
        };
        SelectObject(mem_dc, old);
        DeleteObject(bitmap);
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);

        let rgba = pixels?;
        // If PrintWindow returned an all-black buffer (some hardware-accelerated
        // apps do), sample evenly across the entire image so dark-header windows
        // are not misclassified as blank.
        let px_count = rgba.len() / 4;
        let step = (px_count / 4096).max(1);
        if px_count > 0
            && (0..px_count)
                .step_by(step)
                .all(|i| rgba[i * 4] == 0 && rgba[i * 4 + 1] == 0 && rgba[i * 4 + 2] == 0)
        {
            return Err(ComputerError::Failed("PrintWindow returned blank surface".into()));
        }

        // Crop invisible drop-shadow margins down to DWM extended frame bounds.
        let crop_x = (bounds.x - raw_rect.left).max(0) as u32;
        let crop_y = (bounds.y - raw_rect.top).max(0) as u32;
        let crop_w = bounds.width.min(full_w.saturating_sub(crop_x));
        let crop_h = bounds.height.min(full_h.saturating_sub(crop_y));
        if crop_w == 0 || crop_h == 0 {
            return encode_screenshot(rgba, rect_from_win(raw_rect), full_w, full_h);
        }

        let img = RgbaImage::from_raw(full_w, full_h, rgba)
            .ok_or_else(|| ComputerError::Failed("failed to build RGBA buffer".into()))?;
        let cropped = image::imageops::crop_imm(&img, crop_x, crop_y, crop_w, crop_h).to_image();
        let cropped_bounds = Rect {
            x: raw_rect.left + crop_x as i32,
            y: raw_rect.top + crop_y as i32,
            width: crop_w,
            height: crop_h,
        };
        encode_screenshot(cropped.into_raw(), cropped_bounds, crop_w, crop_h)
    }
}

unsafe fn read_dib_rgba(
    dc: HDC,
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ComputerError> {
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        // Negative height requests a top-down DIB so rows arrive in natural order.
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| ComputerError::Failed("screenshot dimensions overflow".into()))?;
    let mut buf = vec![0u8; byte_len];
    let lines = GetDIBits(
        dc,
        bitmap,
        0,
        height,
        buf.as_mut_ptr() as *mut core::ffi::c_void,
        &mut info,
        DIB_RGB_COLORS,
    );
    if lines == 0 {
        return Err(ComputerError::Failed("GetDIBits failed".into()));
    }
    // Convert BGRA (opaque screen surface) to RGBA.
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    Ok(buf)
}

fn encode_screenshot(
    rgba: Vec<u8>,
    bounds: Rect,
    width: u32,
    height: u32,
) -> Result<RawScreenshot, ComputerError> {
    let img = RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| ComputerError::Failed("invalid screenshot pixel buffer".into()))?;
    let mut png = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|e| ComputerError::Failed(format!("failed to encode PNG screenshot: {e}")))?;
    Ok(RawScreenshot {
        png,
        bounds,
        width,
        height,
    })
}

// --- Mouse & Keyboard SendInput helpers -------------------------------------

fn virtual_screen_rect() -> Rect {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32;
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32;
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }
}

/// Converts a physical virtual-screen point to normalized `[0..=65535]` SendInput units.
pub(crate) fn normalize_virtual_point(x: i32, y: i32, vs: Rect) -> (i32, i32) {
    let denom_x = f64::from(vs.width.saturating_sub(1).max(1));
    let denom_y = f64::from(vs.height.saturating_sub(1).max(1));
    let nx = ((f64::from(x - vs.x) * 65535.0) / denom_x)
        .round()
        .clamp(0.0, 65535.0) as i32;
    let ny = ((f64::from(y - vs.y) * 65535.0) / denom_y)
        .round()
        .clamp(0.0, 65535.0) as i32;
    (nx, ny)
}

fn cursor_near(x: i32, y: i32) -> bool {
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return false;
    }
    (pt.x - x).abs() <= 2 && (pt.y - y).abs() <= 2
}

fn ensure_cursor_at(x: i32, y: i32) -> Result<(), ComputerError> {
    if cursor_near(x, y) {
        return Ok(());
    }
    send_mouse_move(x, y)
}

fn send_mouse_move(x: i32, y: i32) -> Result<(), ComputerError> {
    ensure_thread_dpi_aware();
    // Cross-monitor DPI transitions can cause a single `SetCursorPos` call to
    // scale against the origin monitor's DPI before crossing onto the target
    // monitor. Retrying up to 4 times with `GetCursorPos` verification lands on
    // the exact physical virtual-screen pixel without letting `MOUSEEVENTF_VIRTUALDESK`
    // warp the cursor back onto another monitor on mixed-DPI displays.
    let mut positioned = false;
    for attempt in 0..4 {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
        if cursor_near(x, y) {
            positioned = true;
            break;
        }
        if attempt < 3 {
            thread::sleep(Duration::from_millis(2));
        }
    }

    if positioned {
        // Emit a zero-delta relative move so apps listening to raw input or
        // hover transitions wake up without displacing the cursor.
        let nudge = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dwExtraInfo: super::YACA_INPUT_EXTRA_INFO,
                },
            },
        };
        return send_inputs(&[nudge]);
    }

    // Fallback (e.g. remote/virtual display drivers where SetCursorPos is ignored).
    let vs = virtual_screen_rect();
    let (dx, dy) = normalize_virtual_point(x, y, vs);
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: super::YACA_INPUT_EXTRA_INFO,
            },
        },
    };
    send_inputs(&[input])
}

fn send_mouse_flags(flags: u32, mouse_data: u32) -> Result<(), ComputerError> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: super::YACA_INPUT_EXTRA_INFO,
            },
        },
    };
    send_inputs(&[input])
}

fn mouse_down_flag(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
        MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
        MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
    }
}

fn mouse_up_flag(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => MOUSEEVENTF_LEFTUP,
        MouseButton::Right => MOUSEEVENTF_RIGHTUP,
        MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
    }
}

fn send_key_vk(vk: u16, extended: bool, up: bool) -> Result<(), ComputerError> {
    note_if_escape(vk);
    let mut flags = 0u32;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: super::YACA_INPUT_EXTRA_INFO,
            },
        },
    };
    send_inputs(&[input])
}

fn send_unicode_unit(unit: u16) -> Result<(), ComputerError> {
    let down = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE,
                time: 0,
                dwExtraInfo: super::YACA_INPUT_EXTRA_INFO,
            },
        },
    };
    let up = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: super::YACA_INPUT_EXTRA_INFO,
            },
        },
    };
    send_inputs(&[down, up])
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), ComputerError> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(ComputerError::Failed(
            "SendInput was blocked (target window may be elevated/UIPI-protected or desktop locked)"
                .into(),
        ));
    }
    Ok(())
}

fn type_unicode(text: &str, abort: &dyn Fn() -> bool) -> Result<(), ComputerError> {
    let mut utf16 = [0u16; 2];
    let mut prev_cr = false;
    for ch in text.chars() {
        if abort() {
            return Err(ComputerError::Escaped);
        }
        if ch == '\n' && prev_cr {
            prev_cr = false;
            continue;
        }
        prev_cr = ch == '\r';
        match ch {
            '\r' | '\n' => {
                send_key_vk(VK_RETURN, false, false)?;
                send_key_vk(VK_RETURN, false, true)?;
            }
            '\t' => {
                send_key_vk(VK_TAB, false, false)?;
                send_key_vk(VK_TAB, false, true)?;
            }
            _ => {
                for unit in ch.encode_utf16(&mut utf16) {
                    send_unicode_unit(*unit)?;
                }
            }
        }
        thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}

enum ClipboardBackup {
    Text(Option<String>),
    PreserveNonText,
}

fn inspect_clipboard_before_type() -> ClipboardBackup {
    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(null_mut()) != 0 {
                opened = true;
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        if !opened {
            return ClipboardBackup::PreserveNonText;
        }
        let result = (|| {
            // Preserve images, files, audio, and metafiles (or custom binary formats
            // with no text representation) instead of clobbering the user's clipboard.
            let mut has_binary = false;
            let mut has_any = false;
            let mut fmt = 0u32;
            loop {
                fmt = EnumClipboardFormats(fmt);
                if fmt == 0 {
                    break;
                }
                has_any = true;
                if matches!(fmt, 2 | 3 | 6 | 8 | 9 | 11 | 12 | 14 | 15 | 17) {
                    has_binary = true;
                    break;
                }
            }
            if has_binary {
                return ClipboardBackup::PreserveNonText;
            }
            let text = read_clipboard_unicode_open();
            if has_any && text.is_none() {
                return ClipboardBackup::PreserveNonText;
            }
            ClipboardBackup::Text(text)
        })();
        CloseClipboard();
        result
    }
}

unsafe fn read_clipboard_unicode_open() -> Option<String> {
    let handle = GetClipboardData(CF_UNICODETEXT);
    if handle.is_null() {
        return None;
    }
    let size_bytes = GlobalSize(handle);
    let max_units = (size_bytes / std::mem::size_of::<u16>()).min(1_000_000);
    if max_units == 0 {
        return None;
    }
    let ptr = GlobalLock(handle) as *const u16;
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < max_units && *ptr.add(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    let text = String::from_utf16_lossy(slice);
    GlobalUnlock(handle);
    Some(text)
}

fn type_via_clipboard(text: &str, abort: &dyn Fn() -> bool) -> Result<(), ComputerError> {
    let previous = match inspect_clipboard_before_type() {
        ClipboardBackup::PreserveNonText => {
            // Fall back to direct Unicode key events so non-text clipboard items
            // (screenshots, files, custom binary data) remain intact.
            return type_unicode(text, abort);
        }
        ClipboardBackup::Text(prev) => prev,
    };
    set_clipboard_text(text)?;
    thread::sleep(Duration::from_millis(25));

    let paste = (|| {
        send_key_vk(VK_CONTROL, false, false)?;
        let res = (|| {
            send_key_vk(b'V' as u16, false, false)?;
            thread::sleep(Duration::from_millis(12));
            send_key_vk(b'V' as u16, false, true)?;
            Ok(())
        })();
        let _ = send_key_vk(VK_CONTROL, false, true);
        res
    })();

    // Give the receiving app time to read CF_UNICODETEXT before restoring.
    thread::sleep(Duration::from_millis(140));
    if let Some(prev) = previous {
        let _ = set_clipboard_text(&prev);
    }
    paste
}

fn set_clipboard_text(text: &str) -> Result<(), ComputerError> {
    let wide: Vec<u16> = OsStr::new(text).encode_wide().chain(Some(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        // Retry briefly: another process (like clipboard history) may hold the lock.
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(null_mut()) != 0 {
                opened = true;
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        if !opened {
            return Err(ComputerError::Failed("could not open Windows clipboard".into()));
        }

        let res = (|| {
            if EmptyClipboard() == 0 {
                return Err(ComputerError::Failed("EmptyClipboard failed".into()));
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if hmem.is_null() {
                return Err(ComputerError::Failed("GlobalAlloc failed".into()));
            }
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                GlobalFree(hmem);
                return Err(ComputerError::Failed("GlobalLock failed".into()));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                GlobalFree(hmem);
                return Err(ComputerError::Failed("SetClipboardData failed".into()));
            }
            Ok(())
        })();

        CloseClipboard();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_multi_monitor_coordinates_including_negative_left_display() {
        let vs = Rect {
            x: -1920,
            y: 0,
            width: 3840,
            height: 1080,
        };
        assert_eq!(normalize_virtual_point(-1920, 0, vs), (0, 0));
        assert_eq!(normalize_virtual_point(1919, 1079, vs), (65535, 65535));
        let (mid_x, mid_y) = normalize_virtual_point(0, 540, vs);
        assert!((mid_x - 32776).abs() <= 20, "mid_x={mid_x}");
        assert!((mid_y - 32798).abs() <= 40, "mid_y={mid_y}");
    }

    #[test]
    fn live_windows_read_only_observation_works_on_interactive_desktop() {
        let backend = WindowsBackend::new();
        let Ok(monitors) = backend.list_monitors() else {
            return;
        };
        assert!(!monitors.is_empty(), "expected at least one display monitor");
        let primary = monitors
            .iter()
            .find(|m| m.primary)
            .unwrap_or(&monitors[0]);
        assert!(primary.bounds.width > 0 && primary.bounds.height > 0);
        assert!(primary.scale_percent >= 100);

        // Processes running under a locked screen, Session 0, or restricted Job Object
        // cannot query cursor or interactive desktop surfaces; skip the rest cleanly.
        if backend.cursor_position().is_err() {
            return;
        }
        let windows = backend.list_windows().unwrap();
        assert!(!windows.is_empty(), "expected at least one visible window");

        let patch = Rect {
            x: primary.bounds.x,
            y: primary.bounds.y,
            width: primary.bounds.width.min(64),
            height: primary.bounds.height.min(64),
        };
        let shot = backend.capture_rect(patch).unwrap();
        assert_eq!(shot.width, patch.width);
        assert_eq!(shot.height, patch.height);
        let decoded = image::load_from_memory(&shot.png).unwrap();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (patch.width, patch.height)
        );

        let target_id = backend
            .foreground_window()
            .ok()
            .flatten()
            .map(|w| w.id)
            .or_else(|| windows.first().map(|w| w.id));
        let nodes = backend.accessibility_tree(target_id, None, 25).unwrap();
        assert!(!nodes.is_empty(), "expected UIA nodes on an interactive window");
    }
}
