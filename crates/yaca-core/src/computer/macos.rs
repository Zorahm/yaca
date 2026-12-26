//! Native macOS Computer Use backend using CoreGraphics, CoreFoundation,
//! ApplicationServices (`AXUIElement`), `screencapture`, `open`, and
//! `pbcopy`/`pbpaste`.
//!
//! Uses direct Apple framework C-ABI FFI instead of `osascript` / `System Events`,
//! requiring only standard Accessibility and Screen Recording permissions without
//! extra Automation (AppleEvents) TCC prompts or subprocess focus races.

use std::io::Write;
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::keys::{Key, KeyChord, Modifier};
use super::macos_ax;
use super::macos_ffi::{
    create_tagged_event_source, dict_bool, dict_f64, dict_i64, dict_rect, dict_string,
    kCGErrorSuccess, kCGEventLeftMouseDown, kCGEventLeftMouseDragged, kCGEventLeftMouseUp,
    kCGEventMouseMoved, kCGEventOtherMouseDown, kCGEventOtherMouseDragged, kCGEventOtherMouseUp,
    kCGEventRightMouseDown, kCGEventRightMouseDragged, kCGEventRightMouseUp,
    kCGEventSourceStateHIDSystemState, kCGEventSourceUserData, kCGHIDEventTap,
    kCGMouseButtonCenter, kCGMouseButtonLeft, kCGMouseButtonRight, kCGMouseEventClickState,
    kCGNullWindowID, kCGScrollEventUnitLine, kCGWindowAlpha, kCGWindowBounds,
    kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowListExcludeDesktopElements,
    kCGWindowListOptionAll, kCGWindowListOptionIncludingWindow, kCGWindowListOptionOnScreenOnly,
    kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID, CFArrayGetCount,
    CFArrayGetValueAtIndex, CFDictionaryGetTypeID, CFDictionaryRef, CFGetTypeID, CFTypeRef, CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayIsBuiltin,
    CGDisplayModeGetPixelWidth, CGDisplayModeGetWidth, CGDisplayModeRelease, CGEventCreate,
    CGEventCreateKeyboardEvent, CGEventCreateMouseEvent, CGEventCreateScrollWheelEvent2,
    CGEventGetLocation, CGEventKeyboardSetUnicodeString, CGEventPost, CGEventSetFlags,
    CGEventSetIntegerValueField, CGEventSourceButtonState, CGEventSourceKeyState,
    CGGetActiveDisplayList, CGMainDisplayID, CGPoint, CGPreflightScreenCaptureAccess,
    CGWindowListCopyWindowInfo, CfRef,
};
use super::macos_logic::{
    build_window_list, cg_modifier_flags, chunk_utf16_for_cgevent, clip_capture_rect,
    collect_offscreen_candidate_pids, compute_macos_work_area, filter_related_popups,
    interpolate_drag_points, is_system_bar_window, map_key, missing_screen_recording_error,
    modifier_keycode, select_window_at_point, MacKeyMapping, RawCgWindow, Utf16Chunk,
    CG_FLAG_SHIFT, MACOS_KEY_COMMAND, MACOS_KEY_CONTROL, MACOS_KEY_ESCAPE, MACOS_KEY_OPTION,
    MACOS_KEY_RETURN, MACOS_KEY_SHIFT, MACOS_KEY_TAB,
};
use super::{
    ComputerBackend, ComputerError, MonitorInfo, MouseButton, Point, RawScreenshot, Rect,
    TypeMethod, UiNode, WindowAction, WindowId, WindowInfo, YACA_INPUT_EXTRA_INFO,
};

/// Timestamp (ms since epoch) of our own synthetic Escape key injection so
/// `escape_pressed` does not mistake an agent-sent Escape for a human stop.
static LAST_INJECTED_ESCAPE_MS: AtomicU64 = AtomicU64::new(0);

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn note_if_escape(keycode: u16) {
    if keycode == MACOS_KEY_ESCAPE {
        LAST_INJECTED_ESCAPE_MS.store(now_millis(), Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct MacOsBackend;

impl MacOsBackend {
    pub fn new() -> Self {
        MacOsBackend
    }
}

impl ComputerBackend for MacOsBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError> {
        let mut display_ids = [0 as CGDirectDisplayID; 32];
        let mut count: u32 = 0;
        let err = unsafe {
            CGGetActiveDisplayList(
                display_ids.len() as u32,
                display_ids.as_mut_ptr(),
                &mut count,
            )
        };
        if err != kCGErrorSuccess || count == 0 {
            return Err(ComputerError::Failed(format!(
                "CGGetActiveDisplayList failed (CGError {err})"
            )));
        }

        let main_id = unsafe { CGMainDisplayID() };
        let system_bars: Vec<Rect> = query_cg_windows(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        )
        .into_iter()
        .filter(is_system_bar_window)
        .map(|w| w.bounds)
        .collect();

        let mut monitors = Vec::with_capacity(count as usize);
        for (i, &did) in display_ids[..count as usize].iter().enumerate() {
            let bounds = unsafe { CGDisplayBounds(did).to_rect() };
            let work_area = compute_macos_work_area(bounds, &system_bars);
            let scale_percent = display_scale_percent(did);
            let primary = did == main_id;
            let name = if unsafe { CGDisplayIsBuiltin(did) } != 0 {
                "Built-in Display".to_string()
            } else {
                format!("Display {}", i + 1)
            };
            monitors.push(MonitorInfo {
                index: i,
                name,
                bounds,
                work_area,
                scale_percent,
                primary,
            });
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
        let ev = unsafe { CfRef::from_owned(CGEventCreate(null_mut()) as CFTypeRef) }
            .ok_or_else(|| ComputerError::Failed("CGEventCreate failed".into()))?;
        let pt = unsafe { CGEventGetLocation(ev.as_mut_ptr()) };
        Ok(Point {
            x: pt.x.round() as i32,
            y: pt.y.round() as i32,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError> {
        let onscreen = query_cg_windows(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        );
        let onscreen_ids: Vec<u64> = onscreen.iter().map(|w| u64::from(w.id)).collect();

        // Discover minimized windows from off-screen layer-0 candidates owned by
        // external user apps (skipping our own PID and tiny <16x16 helper windows
        // to avoid self-process AX IPC deadlocks and unnecessary daemon queries).
        let self_pid = std::process::id();
        let all = query_cg_windows(
            kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        );
        let pid_pairs = collect_offscreen_candidate_pids(&all, self_pid);
        let minimized_extra = macos_ax::collect_minimized_windows_for_pids(&pid_pairs, &onscreen_ids);

        let (front_pid, focused_wid) = macos_ax::frontmost_info();
        Ok(build_window_list(
            &onscreen,
            &minimized_extra,
            front_pid,
            focused_wid,
            self_pid,
        ))
    }

    fn foreground_window(&self) -> Result<Option<WindowInfo>, ComputerError> {
        let (front_pid, focused_wid) = macos_ax::frontmost_info();
        if let Some(wid) = focused_wid {
            if let Some(mut win) = self.window_by_id(wid)? {
                if !win.minimized {
                    win.focused = true;
                    return Ok(Some(win));
                }
            }
        }
        let windows = self.list_windows()?;
        if let Some(focused) = windows.iter().find(|w| w.focused) {
            return Ok(Some(focused.clone()));
        }
        Ok(front_pid.and_then(|pid| {
            windows
                .into_iter()
                .find(|w| w.pid == pid && !w.minimized)
                .map(|mut w| {
                    w.focused = true;
                    w
                })
        }))
    }

    fn window_by_id(&self, id: WindowId) -> Result<Option<WindowInfo>, ComputerError> {
        let Ok(cg_id) = u32::try_from(id.0) else {
            return Ok(None);
        };
        if cg_id == 0 {
            return Ok(None);
        }
        let list = query_cg_windows(kCGWindowListOptionIncludingWindow, cg_id);
        let Some(raw) = list.into_iter().find(|w| w.id == cg_id) else {
            return Ok(None);
        };
        let (front_pid, focused_wid) = macos_ax::frontmost_info();
        let mut info = raw.to_window_info(false, !raw.is_onscreen);
        // Never send synchronous AX IPC into our own process from a worker thread.
        if info.pid != std::process::id() {
            if let Some(ax_min) = macos_ax::window_is_minimized(&info) {
                info.minimized = ax_min;
            }
        }
        info.focused = !info.minimized
            && match focused_wid {
                Some(fid) => fid == id,
                None => front_pid == Some(info.pid) && raw.is_onscreen && raw.layer == 0,
            };
        Ok(Some(info))
    }

    fn window_at_point(
        &self,
        x: i32,
        y: i32,
        exclude: Option<WindowId>,
    ) -> Result<Option<WindowInfo>, ComputerError> {
        let onscreen = query_cg_windows(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        );
        let (front_pid, focused_wid) = macos_ax::frontmost_info();
        Ok(select_window_at_point(
            x,
            y,
            exclude,
            &onscreen,
            std::process::id(),
            front_pid,
            focused_wid,
        ))
    }

    fn related_popup_windows(&self, id: WindowId) -> Result<Vec<WindowInfo>, ComputerError> {
        let Some(target) = self.window_by_id(id)? else {
            return Ok(Vec::new());
        };
        if target.minimized || target.bounds.is_empty() {
            return Ok(Vec::new());
        }
        let onscreen = query_cg_windows(
            kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
            kCGNullWindowID,
        );
        let monitors = self.list_monitors().unwrap_or_default();
        let (_front_pid, focused_wid) = macos_ax::frontmost_info();
        Ok(filter_related_popups(
            &target,
            &onscreen,
            &monitors,
            std::process::id(),
            focused_wid,
        ))
    }

    fn capture_rect(&self, rect: Rect) -> Result<RawScreenshot, ComputerError> {
        ensure_screen_recording_permission()?;
        if rect.is_empty() {
            return Err(ComputerError::InvalidInput(
                "capture rectangle has zero width or height".into(),
            ));
        }
        let monitors = self.list_monitors().unwrap_or_default();
        let clipped = clip_capture_rect(rect, &monitors).ok_or_else(|| {
            ComputerError::InvalidInput("capture rectangle does not intersect any active display".into())
        })?;
        let region = format!(
            "{},{},{},{}",
            clipped.x, clipped.y, clipped.width, clipped.height
        );
        capture_with_screencapture(&["-x", "-t", "png", "-R", &region], clipped)
    }

    fn capture_window(&self, id: WindowId) -> Result<RawScreenshot, ComputerError> {
        ensure_screen_recording_permission()?;
        let win = self
            .window_by_id(id)?
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        if win.minimized || win.bounds.is_empty() {
            return Err(ComputerError::NotFound(format!(
                "window {} is minimized or has zero size",
                id.0
            )));
        }
        let wid = id.0.to_string();
        capture_with_screencapture(&["-x", "-o", "-t", "png", "-l", &wid], win.bounds)
    }

    fn accessibility_tree(
        &self,
        window: Option<WindowId>,
        query: Option<&str>,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError> {
        let target = match window {
            Some(id) => Some(
                self.window_by_id(id)?
                    .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?,
            ),
            None => None,
        };
        macos_ax::inspect_tree(target.as_ref(), query, max_nodes)
    }

    fn invoke_element(&self, window: WindowId, node: &UiNode) -> Result<bool, ComputerError> {
        let Some(target) = self.window_by_id(window)? else {
            return Ok(false);
        };
        macos_ax::invoke_element(&target, node)
    }

    fn set_element_value(
        &self,
        window: WindowId,
        node: &UiNode,
        text: &str,
    ) -> Result<bool, ComputerError> {
        let Some(target) = self.window_by_id(window)? else {
            return Ok(false);
        };
        macos_ax::set_element_value(&target, node, text)
    }

    fn move_mouse(&self, x: i32, y: i32) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        post_mouse_move(x, y)
    }

    fn mouse_down(&self, button: MouseButton) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        let pt = self.cursor_position()?;
        post_mouse_button(pt.x, pt.y, button, true, 1, 0)
    }

    fn mouse_up(&self, button: MouseButton) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        let pt = self.cursor_position()?;
        post_mouse_button(pt.x, pt.y, button, false, 1, 0)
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
        macos_ax::ensure_accessibility_trusted()?;
        let count = clicks.clamp(1, 3);
        let flags = cg_modifier_flags(modifiers);

        self.wait_mouse_buttons_released(300);
        post_mouse_move(x, y)?;
        thread::sleep(Duration::from_millis(24));

        for &m in modifiers {
            post_key_code(modifier_keycode(m), true, flags)?;
        }

        let res = (|| {
            for c in 1..=count {
                if abort() {
                    return Err(ComputerError::Escaped);
                }
                post_mouse_button(x, y, button, true, c, flags)?;
                thread::sleep(Duration::from_millis(24));
                post_mouse_button(x, y, button, false, c, flags)?;
                if c < count {
                    thread::sleep(Duration::from_millis(50));
                }
            }
            Ok(())
        })();

        for &m in modifiers.iter().rev() {
            let _ = post_key_code(modifier_keycode(m), false, 0);
        }
        res
    }

    fn mouse_drag(
        &self,
        points: &[Point],
        button: MouseButton,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        if points.len() < 2 {
            return Err(ComputerError::InvalidInput(
                "drag requires at least 2 points".into(),
            ));
        }

        self.wait_mouse_buttons_released(300);
        let start = points[0];
        post_mouse_move(start.x, start.y)?;
        thread::sleep(Duration::from_millis(20));
        if abort() {
            return Err(ComputerError::Escaped);
        }

        post_mouse_button(start.x, start.y, button, true, 1, 0)?;
        thread::sleep(Duration::from_millis(25));

        let drag_type = match button {
            MouseButton::Left => kCGEventLeftMouseDragged,
            MouseButton::Right => kCGEventRightMouseDragged,
            MouseButton::Middle => kCGEventOtherMouseDragged,
        };
        let cg_btn = cg_button(button);
        let steps = interpolate_drag_points(points);
        let mut last_pt = start;

        let res = (|| {
            for pt in steps {
                if abort() {
                    return Err(ComputerError::Escaped);
                }
                post_mouse_raw(drag_type, pt.x, pt.y, cg_btn, 1, 0)?;
                last_pt = pt;
                thread::sleep(Duration::from_millis(6));
            }
            Ok(())
        })();

        let _ = post_mouse_button(last_pt.x, last_pt.y, button, false, 1, 0);
        res
    }

    fn mouse_scroll(
        &self,
        x: Option<i32>,
        y: Option<i32>,
        dx: i32,
        dy: i32,
    ) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        if let (Some(x), Some(y)) = (x, y) {
            post_mouse_move(x, y)?;
            thread::sleep(Duration::from_millis(12));
        }
        let source = create_tagged_event_source(YACA_INPUT_EXTRA_INFO as i64);
        let src_ptr = source.as_ref().map_or(null_mut(), CfRef::as_mut_ptr);
        let ev = unsafe {
            CfRef::from_owned(CGEventCreateScrollWheelEvent2(
                src_ptr,
                kCGScrollEventUnitLine,
                2,
                (-dy).saturating_mul(3),
                (-dx).saturating_mul(3),
                0,
            ) as CFTypeRef)
        }
        .ok_or_else(|| ComputerError::Failed("CGEventCreateScrollWheelEvent2 failed".into()))?;
        unsafe {
            CGEventSetIntegerValueField(
                ev.as_mut_ptr(),
                kCGEventSourceUserData,
                YACA_INPUT_EXTRA_INFO as i64,
            );
            CGEventPost(kCGHIDEventTap, ev.as_mut_ptr());
        }
        Ok(())
    }

    fn key_chord(
        &self,
        chord: &KeyChord,
        repeat: u8,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        let count = repeat.clamp(1, 50);
        let mapping = map_key(chord.key).ok_or_else(|| {
            ComputerError::InvalidInput(format!(
                "key \"{}\" is not mapped on macOS",
                chord.key.display_name()
            ))
        })?;

        let mut flags = cg_modifier_flags(&chord.modifiers);
        let needs_extra_shift = matches!(
            mapping,
            MacKeyMapping::KeyCode {
                needs_shift: true,
                ..
            }
        ) && !chord.modifiers.contains(&Modifier::Shift);
        if needs_extra_shift {
            flags |= CG_FLAG_SHIFT;
        }

        for i in 0..count {
            if abort() {
                return Err(ComputerError::Escaped);
            }
            for &m in &chord.modifiers {
                post_key_code(modifier_keycode(m), true, flags)?;
            }
            if needs_extra_shift {
                post_key_code(MACOS_KEY_SHIFT, true, flags)?;
            }

            let press = match mapping {
                MacKeyMapping::KeyCode { code, .. } => {
                    let down = post_key_code(code, true, flags);
                    if down.is_ok() {
                        thread::sleep(Duration::from_millis(12));
                        post_key_code(code, false, flags)
                    } else {
                        down
                    }
                }
                MacKeyMapping::Unicode(ch) => {
                    let mut buf = [0u16; 2];
                    let units = ch.encode_utf16(&mut buf);
                    post_unicode_units(units, flags)
                }
            };

            if needs_extra_shift {
                let _ = post_key_code(MACOS_KEY_SHIFT, false, 0);
            }
            for &m in chord.modifiers.iter().rev() {
                let _ = post_key_code(modifier_keycode(m), false, 0);
            }
            press?;
            if i + 1 < count {
                thread::sleep(Duration::from_millis(30));
            }
        }
        Ok(())
    }

    fn key_down(&self, key: Key) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        match map_key(key) {
            Some(MacKeyMapping::KeyCode { code, .. }) => post_key_code(code, true, 0),
            _ => Err(ComputerError::InvalidInput(format!(
                "key \"{}\" cannot be held via virtual keycode on macOS",
                key.display_name()
            ))),
        }
    }

    fn key_up(&self, key: Key) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        match map_key(key) {
            Some(MacKeyMapping::KeyCode { code, .. }) => post_key_code(code, false, 0),
            _ => Err(ComputerError::InvalidInput(format!(
                "key \"{}\" cannot be released via virtual keycode on macOS",
                key.display_name()
            ))),
        }
    }

    fn type_text(
        &self,
        text: &str,
        method: TypeMethod,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        macos_ax::ensure_accessibility_trusted()?;
        if text.is_empty() {
            return Ok(());
        }
        if abort() {
            return Err(ComputerError::Escaped);
        }

        match method {
            TypeMethod::Clipboard => {
                let prev = Command::new("pbpaste")
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8(o.stdout).ok());
                write_pbcopy(text)?;
                let paste = KeyChord {
                    modifiers: vec![Modifier::Meta],
                    key: Key::Char('v'),
                };
                self.key_chord(&paste, 1, abort)?;
                thread::sleep(Duration::from_millis(120));
                if let Some(prev) = prev {
                    let _ = write_pbcopy(&prev);
                }
                Ok(())
            }
            TypeMethod::Unicode => {
                for chunk in chunk_utf16_for_cgevent(text) {
                    if abort() {
                        return Err(ComputerError::Escaped);
                    }
                    match chunk {
                        Utf16Chunk::Return => {
                            post_key_code(MACOS_KEY_RETURN, true, 0)?;
                            thread::sleep(Duration::from_millis(8));
                            post_key_code(MACOS_KEY_RETURN, false, 0)?;
                        }
                        Utf16Chunk::Tab => {
                            post_key_code(MACOS_KEY_TAB, true, 0)?;
                            thread::sleep(Duration::from_millis(8));
                            post_key_code(MACOS_KEY_TAB, false, 0)?;
                        }
                        Utf16Chunk::Units(units) => {
                            post_unicode_units(&units, 0)?;
                        }
                    }
                    thread::sleep(Duration::from_millis(6));
                }
                Ok(())
            }
        }
    }

    fn launch_app(&self, app: &str, args: &[String]) -> Result<Option<u32>, ComputerError> {
        let mut cmd = Command::new("open");
        cmd.arg("-a").arg(app);
        if !args.is_empty() {
            cmd.arg("--args").args(args);
        }
        let status = cmd
            .status()
            .map_err(|e| ComputerError::Failed(format!("failed to open \"{app}\": {e}")))?;
        if !status.success() {
            return Err(ComputerError::Failed(format!(
                "open -a \"{app}\" exited with {status}"
            )));
        }
        Ok(None)
    }

    fn window_action(&self, id: WindowId, action: WindowAction) -> Result<(), ComputerError> {
        let target = self
            .window_by_id(id)?
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        macos_ax::perform_window_action(&target, action)
    }

    fn move_resize_window(&self, id: WindowId, rect: Rect) -> Result<(), ComputerError> {
        let target = self
            .window_by_id(id)?
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        macos_ax::move_resize_window(&target, rect)
    }

    fn wait_mouse_buttons_released(&self, max_wait_ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(max_wait_ms);
        while Instant::now() < deadline {
            let down = unsafe {
                CGEventSourceButtonState(kCGEventSourceStateHIDSystemState, kCGMouseButtonLeft)
                    || CGEventSourceButtonState(
                        kCGEventSourceStateHIDSystemState,
                        kCGMouseButtonRight,
                    )
                    || CGEventSourceButtonState(
                        kCGEventSourceStateHIDSystemState,
                        kCGMouseButtonCenter,
                    )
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
        unsafe { CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, MACOS_KEY_ESCAPE) }
    }

    fn release_all_inputs(&self) {
        for code in [
            MACOS_KEY_COMMAND,
            MACOS_KEY_SHIFT,
            MACOS_KEY_OPTION,
            MACOS_KEY_CONTROL,
        ] {
            let _ = post_key_code(code, false, 0);
        }
        if let Ok(pt) = self.cursor_position() {
            for btn in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
                let _ = post_mouse_button(pt.x, pt.y, btn, false, 1, 0);
            }
        }
    }
}

// --- CoreGraphics helpers ----------------------------------------------------

fn ensure_screen_recording_permission() -> Result<(), ComputerError> {
    if unsafe { CGPreflightScreenCaptureAccess() } {
        Ok(())
    } else {
        Err(ComputerError::Failed(missing_screen_recording_error()))
    }
}

fn display_scale_percent(display_id: CGDirectDisplayID) -> u32 {
    unsafe {
        let mode = CGDisplayCopyDisplayMode(display_id);
        if mode.is_null() {
            return 100;
        }
        let logical_w = CGDisplayModeGetWidth(mode);
        let pixel_w = CGDisplayModeGetPixelWidth(mode);
        CGDisplayModeRelease(mode);
        if logical_w == 0 || pixel_w == 0 {
            return 100;
        }
        let pct = ((pixel_w as f64 / logical_w as f64) * 100.0).round() as u32;
        pct.max(100)
    }
}

fn query_cg_windows(option: u32, relative_to: u32) -> Vec<RawCgWindow> {
    let Some(arr) = (unsafe { CfRef::from_owned(CGWindowListCopyWindowInfo(option, relative_to)) })
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    unsafe {
        let count = CFArrayGetCount(arr.as_ptr());
        let dict_type = CFDictionaryGetTypeID();
        for i in 0..count {
            let item = CFArrayGetValueAtIndex(arr.as_ptr(), i);
            if item.is_null() || CFGetTypeID(item) != dict_type {
                continue;
            }
            let dict = item as CFDictionaryRef;
            let id = dict_i64(dict, kCGWindowNumber).unwrap_or(0).max(0) as u32;
            if id == 0 {
                continue;
            }
            let layer = dict_i64(dict, kCGWindowLayer).unwrap_or(0) as i32;
            let bounds = dict_rect(dict, kCGWindowBounds).unwrap_or_default();
            let pid = dict_i64(dict, kCGWindowOwnerPID).unwrap_or(0).max(0) as u32;
            let owner_name = dict_string(dict, kCGWindowOwnerName).unwrap_or_default();
            let title = dict_string(dict, kCGWindowName).unwrap_or_default();
            let is_onscreen = dict_bool(dict, kCGWindowIsOnscreen).unwrap_or(false);
            let alpha = dict_f64(dict, kCGWindowAlpha).unwrap_or(1.0);
            out.push(RawCgWindow {
                id,
                layer,
                bounds,
                pid,
                owner_name,
                title,
                is_onscreen,
                alpha,
            });
        }
    }
    out
}

fn cg_button(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => kCGMouseButtonLeft,
        MouseButton::Right => kCGMouseButtonRight,
        MouseButton::Middle => kCGMouseButtonCenter,
    }
}

fn post_mouse_move(x: i32, y: i32) -> Result<(), ComputerError> {
    post_mouse_raw(kCGEventMouseMoved, x, y, kCGMouseButtonLeft, 0, 0)
}

fn post_mouse_button(
    x: i32,
    y: i32,
    button: MouseButton,
    down: bool,
    click_count: u8,
    flags: u64,
) -> Result<(), ComputerError> {
    let ev_type = match (button, down) {
        (MouseButton::Left, true) => kCGEventLeftMouseDown,
        (MouseButton::Left, false) => kCGEventLeftMouseUp,
        (MouseButton::Right, true) => kCGEventRightMouseDown,
        (MouseButton::Right, false) => kCGEventRightMouseUp,
        (MouseButton::Middle, true) => kCGEventOtherMouseDown,
        (MouseButton::Middle, false) => kCGEventOtherMouseUp,
    };
    post_mouse_raw(ev_type, x, y, cg_button(button), click_count, flags)
}

fn post_mouse_raw(
    ev_type: u32,
    x: i32,
    y: i32,
    button: u32,
    click_count: u8,
    flags: u64,
) -> Result<(), ComputerError> {
    let source = create_tagged_event_source(YACA_INPUT_EXTRA_INFO as i64);
    let src_ptr = source.as_ref().map_or(null_mut(), CfRef::as_mut_ptr);
    let pt = CGPoint {
        x: f64::from(x),
        y: f64::from(y),
    };
    let ev = unsafe {
        CfRef::from_owned(CGEventCreateMouseEvent(src_ptr, ev_type, pt, button) as CFTypeRef)
    }
    .ok_or_else(|| ComputerError::Failed("CGEventCreateMouseEvent failed".into()))?;
    unsafe {
        if click_count > 0 {
            CGEventSetIntegerValueField(
                ev.as_mut_ptr(),
                kCGMouseEventClickState,
                i64::from(click_count),
            );
        }
        CGEventSetFlags(ev.as_mut_ptr(), flags);
        CGEventSetIntegerValueField(
            ev.as_mut_ptr(),
            kCGEventSourceUserData,
            YACA_INPUT_EXTRA_INFO as i64,
        );
        CGEventPost(kCGHIDEventTap, ev.as_mut_ptr());
    }
    Ok(())
}

fn post_key_code(keycode: u16, key_down: bool, flags: u64) -> Result<(), ComputerError> {
    note_if_escape(keycode);
    let source = create_tagged_event_source(YACA_INPUT_EXTRA_INFO as i64);
    let src_ptr = source.as_ref().map_or(null_mut(), CfRef::as_mut_ptr);
    let ev = unsafe {
        CfRef::from_owned(CGEventCreateKeyboardEvent(src_ptr, keycode, key_down) as CFTypeRef)
    }
    .ok_or_else(|| ComputerError::Failed("CGEventCreateKeyboardEvent failed".into()))?;
    unsafe {
        CGEventSetFlags(ev.as_mut_ptr(), flags);
        CGEventSetIntegerValueField(
            ev.as_mut_ptr(),
            kCGEventSourceUserData,
            YACA_INPUT_EXTRA_INFO as i64,
        );
        CGEventPost(kCGHIDEventTap, ev.as_mut_ptr());
    }
    Ok(())
}

fn post_unicode_units(units: &[u16], flags: u64) -> Result<(), ComputerError> {
    if units.is_empty() {
        return Ok(());
    }
    let source = create_tagged_event_source(YACA_INPUT_EXTRA_INFO as i64);
    let src_ptr = source.as_ref().map_or(null_mut(), CfRef::as_mut_ptr);
    for key_down in [true, false] {
        let ev = unsafe {
            CfRef::from_owned(CGEventCreateKeyboardEvent(src_ptr, 0, key_down) as CFTypeRef)
        }
        .ok_or_else(|| ComputerError::Failed("CGEventCreateKeyboardEvent failed".into()))?;
        unsafe {
            CGEventKeyboardSetUnicodeString(ev.as_mut_ptr(), units.len(), units.as_ptr());
            CGEventSetFlags(ev.as_mut_ptr(), flags);
            CGEventSetIntegerValueField(
                ev.as_mut_ptr(),
                kCGEventSourceUserData,
                YACA_INPUT_EXTRA_INFO as i64,
            );
            CGEventPost(kCGHIDEventTap, ev.as_mut_ptr());
        }
        if key_down {
            thread::sleep(Duration::from_millis(6));
        }
    }
    Ok(())
}

fn write_pbcopy(text: &str) -> Result<(), ComputerError> {
    let mut child = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| ComputerError::Failed(format!("pbcopy failed: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| ComputerError::Failed(format!("pbcopy write failed: {e}")))?;
    }
    let status = child
        .wait()
        .map_err(|e| ComputerError::Failed(format!("pbcopy wait failed: {e}")))?;
    if !status.success() {
        return Err(ComputerError::Failed(format!(
            "pbcopy exited with {status}"
        )));
    }
    Ok(())
}

fn capture_with_screencapture(args: &[&str], bounds: Rect) -> Result<RawScreenshot, ComputerError> {
    let tmp = std::env::temp_dir().join(format!("yaca-cu-{}.png", uuid::Uuid::new_v4()));
    let output = Command::new("screencapture")
        .args(args)
        .arg(&tmp)
        .output()
        .map_err(|e| ComputerError::Failed(format!("screencapture failed: {e}")))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(ComputerError::Failed(format!(
            "screencapture failed (ensure Screen Recording permission is granted): {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let png = std::fs::read(&tmp)
        .map_err(|e| ComputerError::Failed(format!("failed to read screenshot: {e}")))?;
    let _ = std::fs::remove_file(&tmp);
    let img = image::load_from_memory(&png)
        .map_err(|e| ComputerError::Failed(format!("invalid PNG screenshot: {e}")))?;
    Ok(RawScreenshot {
        png,
        bounds,
        width: img.width(),
        height: img.height(),
    })
}
