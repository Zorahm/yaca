//! Platform-independent macOS Computer Use logic: virtual keycode mapping,
//! Retina/display capture clipping, work-area calculation, Z-order window
//! matching, related-popup detection, AX window matching, and UTF-16 chunking.
//!
//! Compiled unconditionally on all platforms so every piece of logic is
//! clippy-checked and unit-tested even when developing on Windows or Linux.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use super::keys::{Key, Modifier};
use super::{MonitorInfo, Point, Rect, WindowId, WindowInfo};

// Carbon HIToolbox virtual keycodes (macOS).
pub const MACOS_KEY_RETURN: u16 = 36;
pub const MACOS_KEY_TAB: u16 = 48;
pub const MACOS_KEY_SPACE: u16 = 49;
pub const MACOS_KEY_DELETE_BACKSPACE: u16 = 51;
pub const MACOS_KEY_ESCAPE: u16 = 53;
pub const MACOS_KEY_COMMAND: u16 = 55;
pub const MACOS_KEY_SHIFT: u16 = 56;
pub const MACOS_KEY_CAPS_LOCK: u16 = 57;
pub const MACOS_KEY_OPTION: u16 = 58;
pub const MACOS_KEY_CONTROL: u16 = 59;

// CoreGraphics `CGEventFlags` modifier masks.
pub const CG_FLAG_SHIFT: u64 = 0x0002_0000;
pub const CG_FLAG_CONTROL: u64 = 0x0004_0000;
pub const CG_FLAG_ALTERNATE: u64 = 0x0008_0000;
pub const CG_FLAG_COMMAND: u64 = 0x0010_0000;

/// Maximum UTF-16 code units attached to a single `CGEventKeyboardSetUnicodeString` call.
const MAX_CG_UNICODE_UNITS: usize = 16;

/// System processes whose decorative/chrome windows should not be listed as user targets.
const IGNORED_SYSTEM_OWNERS: &[&str] = &[
    "Window Server",
    "Dock",
    "Control Center",
    "Notification Center",
    "Wallpaper",
    "WindowManager",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacKeyMapping {
    /// Hardware virtual keycode (`CGKeyCode`) with optional implicit Shift for shifted ASCII symbols.
    KeyCode { code: u16, needs_shift: bool },
    /// Non-ASCII character injected via `CGEventKeyboardSetUnicodeString`.
    Unicode(char),
}

/// Maps a [`Modifier`] to its macOS hardware virtual keycode.
pub fn modifier_keycode(modifier: Modifier) -> u16 {
    match modifier {
        Modifier::Ctrl => MACOS_KEY_CONTROL,
        Modifier::Shift => MACOS_KEY_SHIFT,
        Modifier::Alt => MACOS_KEY_OPTION,
        Modifier::Meta => MACOS_KEY_COMMAND,
    }
}

/// Maps a [`Modifier`] to its CoreGraphics `CGEventFlags` bitmask.
pub fn modifier_flag(modifier: Modifier) -> u64 {
    match modifier {
        Modifier::Ctrl => CG_FLAG_CONTROL,
        Modifier::Shift => CG_FLAG_SHIFT,
        Modifier::Alt => CG_FLAG_ALTERNATE,
        Modifier::Meta => CG_FLAG_COMMAND,
    }
}

/// Combines a slice of modifiers into one `CGEventFlags` bitmask.
pub fn cg_modifier_flags(modifiers: &[Modifier]) -> u64 {
    modifiers
        .iter()
        .fold(0u64, |acc, &m| acc | modifier_flag(m))
}

/// Maps a [`Key`] to its macOS Carbon virtual keycode or Unicode fallback.
pub fn map_key(key: Key) -> Option<MacKeyMapping> {
    let code = |c: u16| Some(MacKeyMapping::KeyCode { code: c, needs_shift: false });
    let shifted = |c: u16| Some(MacKeyMapping::KeyCode { code: c, needs_shift: true });

    match key {
        Key::Enter => code(MACOS_KEY_RETURN),
        Key::Tab => code(MACOS_KEY_TAB),
        Key::Space => code(MACOS_KEY_SPACE),
        Key::Backspace => code(MACOS_KEY_DELETE_BACKSPACE),
        Key::Escape => code(MACOS_KEY_ESCAPE),
        Key::Delete => code(117),
        Key::Home => code(115),
        Key::End => code(119),
        Key::PageUp => code(116),
        Key::PageDown => code(121),
        Key::Left => code(123),
        Key::Right => code(124),
        Key::Down => code(125),
        Key::Up => code(126),
        Key::CapsLock => code(MACOS_KEY_CAPS_LOCK),
        Key::VolumeUp => code(72),
        Key::VolumeDown => code(73),
        Key::VolumeMute => code(74),
        Key::F(1) => code(122),
        Key::F(2) => code(120),
        Key::F(3) => code(99),
        Key::F(4) => code(118),
        Key::F(5) => code(96),
        Key::F(6) => code(97),
        Key::F(7) => code(98),
        Key::F(8) => code(100),
        Key::F(9) => code(101),
        Key::F(10) => code(109),
        Key::F(11) => code(103),
        Key::F(12) => code(111),
        Key::F(13) => code(105),
        Key::F(14) => code(107),
        Key::F(15) => code(113),
        Key::F(16) => code(106),
        Key::F(17) => code(64),
        Key::F(18) => code(79),
        Key::F(19) => code(80),
        Key::F(20) => code(90),
        Key::ModifierOnly(m) => code(modifier_keycode(m)),
        Key::Char(c) => match c {
            'a' => code(0),
            'A' => shifted(0),
            's' => code(1),
            'S' => shifted(1),
            'd' => code(2),
            'D' => shifted(2),
            'f' => code(3),
            'F' => shifted(3),
            'h' => code(4),
            'H' => shifted(4),
            'g' => code(5),
            'G' => shifted(5),
            'z' => code(6),
            'Z' => shifted(6),
            'x' => code(7),
            'X' => shifted(7),
            'c' => code(8),
            'C' => shifted(8),
            'v' => code(9),
            'V' => shifted(9),
            'b' => code(11),
            'B' => shifted(11),
            'q' => code(12),
            'Q' => shifted(12),
            'w' => code(13),
            'W' => shifted(13),
            'e' => code(14),
            'E' => shifted(14),
            'r' => code(15),
            'R' => shifted(15),
            'y' => code(16),
            'Y' => shifted(16),
            't' => code(17),
            'T' => shifted(17),
            '1' => code(18),
            '!' => shifted(18),
            '2' => code(19),
            '@' => shifted(19),
            '3' => code(20),
            '#' => shifted(20),
            '4' => code(21),
            '$' => shifted(21),
            '6' => code(22),
            '^' => shifted(22),
            '5' => code(23),
            '%' => shifted(23),
            '=' => code(24),
            '+' => shifted(24),
            '9' => code(25),
            '(' => shifted(25),
            '7' => code(26),
            '&' => shifted(26),
            '-' => code(27),
            '_' => shifted(27),
            '8' => code(28),
            '*' => shifted(28),
            '0' => code(29),
            ')' => shifted(29),
            ']' => code(30),
            '}' => shifted(30),
            'o' => code(31),
            'O' => shifted(31),
            'u' => code(32),
            'U' => shifted(32),
            '[' => code(33),
            '{' => shifted(33),
            'i' => code(34),
            'I' => shifted(34),
            'p' => code(35),
            'P' => shifted(35),
            'l' => code(37),
            'L' => shifted(37),
            'j' => code(38),
            'J' => shifted(38),
            '\'' => code(39),
            '"' => shifted(39),
            'k' => code(40),
            'K' => shifted(40),
            ';' => code(41),
            ':' => shifted(41),
            '\\' => code(42),
            '|' => shifted(42),
            ',' => code(43),
            '<' => shifted(43),
            '/' => code(44),
            '?' => shifted(44),
            'n' => code(45),
            'N' => shifted(45),
            'm' => code(46),
            'M' => shifted(46),
            '.' => code(47),
            '>' => shifted(47),
            '`' => code(50),
            '~' => shifted(50),
            ' ' => code(MACOS_KEY_SPACE),
            '\n' => code(MACOS_KEY_RETURN),
            '\t' => code(MACOS_KEY_TAB),
            other => Some(MacKeyMapping::Unicode(other)),
        },
        Key::Insert
        | Key::PrintScreen
        | Key::Pause
        | Key::Apps
        | Key::MediaPlayPause
        | Key::MediaNext
        | Key::MediaPrev
        | Key::F(_) => None,
    }
}

/// A unit of keyboard output for `type_text` via CoreGraphics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Utf16Chunk {
    Return,
    Tab,
    Units(Vec<u16>),
}

/// Splits arbitrary Unicode text into `CGEventKeyboardSetUnicodeString`-safe
/// UTF-16 chunks without splitting surrogate pairs, translating newlines and
/// tabs into real Return/Tab key events.
pub fn chunk_utf16_for_cgevent(text: &str) -> Vec<Utf16Chunk> {
    let mut out = Vec::new();
    let mut buf: Vec<u16> = Vec::new();
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            if !buf.is_empty() {
                out.push(Utf16Chunk::Units(std::mem::take(&mut buf)));
            }
            out.push(Utf16Chunk::Return);
            continue;
        }
        if ch == '\n' {
            if !buf.is_empty() {
                out.push(Utf16Chunk::Units(std::mem::take(&mut buf)));
            }
            out.push(Utf16Chunk::Return);
            continue;
        }
        if ch == '\t' {
            if !buf.is_empty() {
                out.push(Utf16Chunk::Units(std::mem::take(&mut buf)));
            }
            out.push(Utf16Chunk::Tab);
            continue;
        }

        let mut encoded = [0u16; 2];
        let units = ch.encode_utf16(&mut encoded);
        if buf.len() + units.len() > MAX_CG_UNICODE_UNITS && !buf.is_empty() {
            out.push(Utf16Chunk::Units(std::mem::take(&mut buf)));
        }
        buf.extend_from_slice(units);
    }

    if !buf.is_empty() {
        out.push(Utf16Chunk::Units(buf));
    }
    out
}

/// Interpolates smooth intermediate drag waypoints (~14 display points per step)
/// so macOS apps, window dividers, and canvas tools receive fluid drag events.
pub fn interpolate_drag_points(points: &[Point]) -> Vec<Point> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut out = Vec::new();
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dist = (((b.x - a.x) as f64).hypot((b.y - a.y) as f64)).max(1.0);
        let steps = ((dist / 14.0).ceil() as u32).clamp(2, 60);
        for s in 1..=steps {
            let t = f64::from(s) / f64::from(steps);
            out.push(Point {
                x: (f64::from(a.x) + f64::from(b.x - a.x) * t).round() as i32,
                y: (f64::from(a.y) + f64::from(b.y - a.y) * t).round() as i32,
            });
        }
    }
    out
}

/// Clips a capture rectangle in CoreGraphics global display points to the
/// visible monitor area so `screencapture -R` bounds match the PNG pixel extent.
pub fn clip_capture_rect(rect: Rect, monitors: &[MonitorInfo]) -> Option<Rect> {
    if rect.is_empty() {
        return None;
    }
    if monitors.is_empty() {
        return Some(rect);
    }
    let mut clipped = Rect::default();
    for m in monitors {
        if let Some(inter) = rect.intersect(m.bounds) {
            clipped = clipped.union(inter);
        }
    }
    if clipped.is_empty() {
        None
    } else {
        Some(clipped)
    }
}

/// Subtracts menu bar and Dock edge strips from a display's `bounds` to compute
/// `MonitorInfo.work_area` in CoreGraphics top-left display points.
pub fn compute_macos_work_area(display: Rect, system_bars: &[Rect]) -> Rect {
    if display.is_empty() {
        return display;
    }
    let mut left = display.x;
    let mut top = display.y;
    let mut right = display.right();
    let mut bottom = display.bottom();

    let max_h_inset = (display.width / 4) as i32;
    let max_v_inset = (display.height / 4) as i32;

    for bar in system_bars {
        let Some(inter) = display.intersect(*bar) else {
            continue;
        };
        let w = inter.width as i32;
        let h = inter.height as i32;
        // Top strip (menu bar).
        if inter.y == display.y && h > 0 && h <= max_v_inset && w >= (display.width / 2) as i32 {
            top = top.max(inter.bottom());
        } else if inter.bottom() == display.bottom()
            && h > 0
            && h <= max_v_inset
            && w >= (display.width / 5) as i32
        {
            // Bottom Dock.
            bottom = bottom.min(inter.y);
        } else if inter.x == display.x
            && w > 0
            && w <= max_h_inset
            && h >= (display.height / 5) as i32
        {
            // Left Dock.
            left = left.max(inter.right());
        } else if inter.right() == display.right()
            && w > 0
            && w <= max_h_inset
            && h >= (display.height / 5) as i32
        {
            // Right Dock.
            right = right.min(inter.x);
        }
    }

    if right <= left || bottom <= top {
        return display;
    }
    Rect {
        x: left,
        y: top,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    }
}

/// Platform-independent snapshot of a single CoreGraphics window info dict.
#[derive(Debug, Clone, PartialEq)]
pub struct RawCgWindow {
    pub id: u32,
    pub layer: i32,
    pub bounds: Rect,
    pub pid: u32,
    pub owner_name: String,
    pub title: String,
    pub is_onscreen: bool,
    pub alpha: f64,
}

impl RawCgWindow {
    pub fn to_window_info(&self, focused: bool, minimized: bool) -> WindowInfo {
        let title = if self.title.is_empty() {
            self.owner_name.clone()
        } else {
            self.title.clone()
        };
        WindowInfo {
            id: WindowId(u64::from(self.id)),
            title,
            class_name: if self.layer != 0 {
                format!("layer:{}", self.layer)
            } else {
                String::new()
            },
            process_name: self.owner_name.clone(),
            pid: self.pid,
            bounds: self.bounds,
            focused,
            minimized,
            maximized: false,
        }
    }
}

pub fn is_ignored_system_owner(owner: &str) -> bool {
    IGNORED_SYSTEM_OWNERS
        .iter()
        .any(|ignored| owner.eq_ignore_ascii_case(ignored))
}

/// True for system menu bar / Dock windows used to compute monitor work areas.
pub fn is_system_bar_window(w: &RawCgWindow) -> bool {
    if !w.is_onscreen || w.bounds.is_empty() || w.alpha <= 0.0 {
        return false;
    }
    // Menu bar sits at layer 24 (`kCGMainMenuWindowLevel`) owned by Window Server;
    // Dock sits at layer 20 (`kCGDockWindowLevel`) owned by Dock.
    (w.owner_name.eq_ignore_ascii_case("Window Server") && w.layer == 24)
        || (w.owner_name.eq_ignore_ascii_case("Dock") && w.layer == 20)
}

/// Selects distinct `(pid, owner_name)` pairs for off-screen layer-0 user
/// windows that could represent minimized windows, excluding our own process
/// (to avoid self-process AX IPC deadlocks) and tiny `<16x16` helper windows.
pub fn collect_offscreen_candidate_pids(
    all_windows: &[RawCgWindow],
    self_pid: u32,
) -> Vec<(u32, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for w in all_windows {
        if !w.is_onscreen
            && w.layer == 0
            && w.pid != 0
            && w.pid != self_pid
            && w.bounds.width >= 16
            && w.bounds.height >= 16
            && !is_ignored_system_owner(&w.owner_name)
            && !w.owner_name.is_empty()
            && seen.insert(w.pid)
        {
            out.push((w.pid, w.owner_name.clone()));
        }
    }
    out
}

/// Builds the ordered list of user-facing windows, keeping exact Z-order for
/// on-screen windows, appending minimized windows, and marking at most ONE
/// window `focused: true`.
pub fn build_window_list(
    onscreen: &[RawCgWindow],
    minimized_extra: &[WindowInfo],
    front_pid: Option<u32>,
    focused_window_id: Option<WindowId>,
    self_pid: u32,
) -> Vec<WindowInfo> {
    let mut windows = Vec::new();
    for w in onscreen {
        if !w.is_onscreen || w.layer != 0 || w.alpha <= 0.0 {
            continue;
        }
        if w.bounds.width < 16 || w.bounds.height < 16 {
            continue;
        }
        if is_ignored_system_owner(&w.owner_name) {
            continue;
        }
        // Skip empty-title utility shells that have neither a title nor an owner.
        if w.title.is_empty() && w.owner_name.is_empty() {
            continue;
        }
        // Keep Yaca's main window (layer 0) so `host_window` checks work, while
        // any non-layer-0 auxiliary overlay panels were already skipped above.
        let _ = self_pid;
        windows.push(w.to_window_info(false, false));
    }

    for extra in minimized_extra {
        if !windows.iter().any(|w| w.id == extra.id) {
            let mut m = extra.clone();
            m.focused = false;
            m.minimized = true;
            windows.push(m);
        }
    }

    select_focused_window(&mut windows, front_pid, focused_window_id);
    windows
}

/// Marks at most one window in `windows` as `focused = true`:
/// 1. Exact `focused_window_id` from `AXFocusedWindow` (if visible/non-minimized).
/// 2. Otherwise the topmost (first in Z-order) non-minimized window owned by `front_pid`.
pub fn select_focused_window(
    windows: &mut [WindowInfo],
    front_pid: Option<u32>,
    focused_window_id: Option<WindowId>,
) {
    for w in windows.iter_mut() {
        w.focused = false;
    }
    if let Some(fid) = focused_window_id {
        if let Some(win) = windows.iter_mut().find(|w| w.id == fid && !w.minimized) {
            win.focused = true;
            return;
        }
    }
    if let Some(pid) = front_pid {
        if let Some(win) = windows.iter_mut().find(|w| w.pid == pid && !w.minimized) {
            win.focused = true;
        }
    }
}

/// Z-order hit-test at `(x, y)` in CoreGraphics global display points.
///
/// Skips `exclude` (such as Yaca's host window), Yaca's own floating overlay
/// panels (`pid == self_pid && layer != 0`), desktop chrome, and invisible windows.
pub fn select_window_at_point(
    x: i32,
    y: i32,
    exclude: Option<WindowId>,
    z_ordered_onscreen: &[RawCgWindow],
    self_pid: u32,
    front_pid: Option<u32>,
    focused_window_id: Option<WindowId>,
) -> Option<WindowInfo> {
    let pt = Point { x, y };
    for w in z_ordered_onscreen {
        if !w.is_onscreen || w.alpha <= 0.0 || w.bounds.width < 16 || w.bounds.height < 16 {
            continue;
        }
        let wid = WindowId(u64::from(w.id));
        if exclude == Some(wid) {
            continue;
        }
        if is_ignored_system_owner(&w.owner_name) {
            continue;
        }
        // Ignore Yaca's own floating overlay panels (NSFloatingWindowLevel, etc.).
        if w.pid == self_pid && w.layer != 0 {
            continue;
        }
        // Allow normal windows (layer 0) and standard modal/sheet/popover/menu layers (1..=101).
        if w.layer < 0 || w.layer > 101 {
            continue;
        }
        if w.title.is_empty() && w.owner_name.is_empty() {
            continue;
        }
        if w.bounds.contains_point(pt) {
            let focused = focused_window_id
                .map(|fid| fid == wid)
                .unwrap_or_else(|| front_pid == Some(w.pid) && w.layer == 0);
            return Some(w.to_window_info(focused, false));
        }
    }
    None
}

/// Selects visible dialogs, sheets, popovers, alerts, and Open/Save XPC panels
/// stacked above `target` in CoreGraphics Z-order.
pub fn filter_related_popups(
    target: &WindowInfo,
    z_ordered_onscreen: &[RawCgWindow],
    monitors: &[MonitorInfo],
    self_pid: u32,
    focused_window_id: Option<WindowId>,
) -> Vec<WindowInfo> {
    if target.bounds.is_empty() {
        return Vec::new();
    }
    let target_monitor = monitors
        .iter()
        .max_by_key(|m| target.bounds.intersection_area(m.bounds))
        .map(|m| m.bounds);

    let mut popups = Vec::new();
    for w in z_ordered_onscreen {
        let wid = WindowId(u64::from(w.id));
        if wid == target.id {
            // Everything after `target` is behind it in Z-order.
            break;
        }
        if !w.is_onscreen || w.alpha <= 0.0 || w.bounds.width < 16 || w.bounds.height < 16 {
            continue;
        }
        if is_ignored_system_owner(&w.owner_name) {
            continue;
        }
        if w.pid == self_pid {
            continue;
        }
        if w.layer < 0 || w.layer > 101 {
            continue;
        }

        let same_pid = target.pid != 0 && w.pid == target.pid;
        let is_focused = focused_window_id == Some(wid);
        let overlaps = target.bounds.intersection_area(w.bounds) > 0;
        let on_same_monitor =
            target_monitor.is_none_or(|mon| mon.contains_point(w.bounds.center()));
        let is_panel_or_sheet = w.layer > 0
            || w.owner_name
                .to_ascii_lowercase()
                .contains("openandsavepanelservice");

        let include = if same_pid {
            is_panel_or_sheet || (on_same_monitor && (overlaps || is_focused))
        } else {
            // Out-of-process macOS file dialogs (`openAndSavePanelService`) or
            // focused modal alerts stacked directly over the target app.
            on_same_monitor && overlaps && (is_focused || is_panel_or_sheet)
        };

        if include {
            popups.push(w.to_window_info(is_focused, false));
        }
    }
    popups
}

/// Candidate window returned by an application's `AXWindows` attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxWindowCandidate {
    pub cg_window_id: Option<WindowId>,
    pub title: String,
    pub bounds: Rect,
    pub minimized: bool,
}

/// Selects the index in `candidates` that best matches `target`.
///
/// Prefers an exact `_AXUIElementGetWindow` `CGWindowID` match; when unavailable,
/// falls back to matching by title and frame geometry so multi-window apps still
/// target the right window instead of blindly hitting `window 1`.
pub fn match_ax_window(target: &WindowInfo, candidates: &[AxWindowCandidate]) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    if let Some(idx) = candidates
        .iter()
        .position(|c| c.cg_window_id == Some(target.id))
    {
        return Some(idx);
    }

    let mut best_idx = None;
    let mut best_score = i64::MIN;

    for (idx, cand) in candidates.iter().enumerate() {
        let mut score = 0i64;
        if !target.title.is_empty() && cand.title == target.title {
            score += 10_000;
        } else if !target.title.is_empty()
            && !cand.title.is_empty()
            && (cand.title.contains(&target.title) || target.title.contains(&cand.title))
        {
            score += 4_000;
        }

        if cand.minimized == target.minimized {
            score += 1_000;
        }

        if !target.bounds.is_empty() && !cand.bounds.is_empty() {
            let dx = (i64::from(cand.bounds.x) - i64::from(target.bounds.x)).abs();
            let dy = (i64::from(cand.bounds.y) - i64::from(target.bounds.y)).abs();
            let dw = (i64::from(cand.bounds.width) - i64::from(target.bounds.width)).abs();
            let dh = (i64::from(cand.bounds.height) - i64::from(target.bounds.height)).abs();
            let dist = dx + dy + dw + dh;
            if dist <= 8 {
                score += 8_000;
            } else {
                score += (5_000 - dist.min(5_000)).max(0);
            }
        }

        if score > best_score {
            best_score = score;
            best_idx = Some(idx);
        }
    }

    best_idx
}

/// Normalizes macOS Accessibility role names (`AXButton`, `AXTextField`, ...)
/// into clean cross-platform role labels consistent with `ComputerAct` guidance.
pub fn normalize_ax_role(ax_role: &str) -> String {
    match ax_role {
        "AXWindow" => "Window".into(),
        "AXSheet" | "AXDialog" => "Dialog".into(),
        "AXButton" => "Button".into(),
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField" => "Edit".into(),
        "AXStaticText" => "Text".into(),
        "AXCheckBox" => "CheckBox".into(),
        "AXRadioButton" => "RadioButton".into(),
        "AXPopUpButton" | "AXMenuButton" => "ComboBox".into(),
        "AXMenu" => "Menu".into(),
        "AXMenuBar" => "MenuBar".into(),
        "AXMenuBarItem" | "AXMenuItem" => "MenuItem".into(),
        "AXLink" => "Link".into(),
        "AXTab" => "Tab".into(),
        "AXTabGroup" => "TabGroup".into(),
        "AXList" => "List".into(),
        "AXOutline" => "Tree".into(),
        "AXTable" => "Table".into(),
        "AXRow" => "Row".into(),
        "AXCell" => "Cell".into(),
        "AXSlider" => "Slider".into(),
        "AXScrollArea" => "ScrollArea".into(),
        "AXScrollBar" => "ScrollBar".into(),
        "AXToolbar" => "ToolBar".into(),
        "AXImage" => "Image".into(),
        "AXWebArea" => "Document".into(),
        "" => "Control".into(),
        other => other.strip_prefix("AX").unwrap_or(other).to_string(),
    }
}

/// Truncates a string to at most `max_chars` Unicode scalar values cleanly.
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Actionable error message returned when macOS Accessibility permission is absent.
pub fn missing_accessibility_error() -> String {
    "macOS Accessibility permission is required for Computer Use. Enable Yaca (or your terminal) \
     in System Settings -> Privacy & Security -> Accessibility, then retry."
        .into()
}

/// Actionable error message returned when macOS Screen Recording permission is absent.
pub fn missing_screen_recording_error() -> String {
    "macOS Screen Recording permission is required for Computer Use screenshots. Enable Yaca (or \
     your terminal) in System Settings -> Privacy & Security -> Screen & System Audio Recording, \
     then restart Yaca."
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(index: usize, x: i32, y: i32, w: u32, h: u32, primary: bool) -> MonitorInfo {
        let bounds = Rect {
            x,
            y,
            width: w,
            height: h,
        };
        MonitorInfo {
            index,
            name: format!("Display {}", index + 1),
            bounds,
            work_area: bounds,
            scale_percent: 200,
            primary,
        }
    }

    fn cg_win(
        id: u32,
        pid: u32,
        owner: &str,
        title: &str,
        bounds: Rect,
        layer: i32,
    ) -> RawCgWindow {
        RawCgWindow {
            id,
            layer,
            bounds,
            pid,
            owner_name: owner.into(),
            title: title.into(),
            is_onscreen: true,
            alpha: 1.0,
        }
    }

    #[test]
    fn maps_macos_keys_modifiers_and_unicode_fallback() {
        assert_eq!(
            map_key(Key::Char('a')),
            Some(MacKeyMapping::KeyCode {
                code: 0,
                needs_shift: false
            })
        );
        assert_eq!(
            map_key(Key::Char('A')),
            Some(MacKeyMapping::KeyCode {
                code: 0,
                needs_shift: true
            })
        );
        assert_eq!(
            map_key(Key::Char('+')),
            Some(MacKeyMapping::KeyCode {
                code: 24,
                needs_shift: true
            })
        );
        assert_eq!(
            map_key(Key::Escape),
            Some(MacKeyMapping::KeyCode {
                code: 53,
                needs_shift: false
            })
        );
        assert_eq!(
            map_key(Key::F(12)),
            Some(MacKeyMapping::KeyCode {
                code: 111,
                needs_shift: false
            })
        );
        assert_eq!(map_key(Key::Char('Ж')), Some(MacKeyMapping::Unicode('Ж')));

        let flags = cg_modifier_flags(&[Modifier::Meta, Modifier::Shift]);
        assert_eq!(flags, CG_FLAG_COMMAND | CG_FLAG_SHIFT);
    }

    #[test]
    fn chunks_utf16_preserving_surrogates_and_control_keys() {
        let chunks = chunk_utf16_for_cgevent("Hi\r\nПривет\t🚀end");
        assert_eq!(chunks.len(), 5);
        assert_eq!(chunks[0], Utf16Chunk::Units("Hi".encode_utf16().collect()));
        assert_eq!(chunks[1], Utf16Chunk::Return);
        assert_eq!(
            chunks[2],
            Utf16Chunk::Units("Привет".encode_utf16().collect())
        );
        assert_eq!(chunks[3], Utf16Chunk::Tab);
        assert_eq!(
            chunks[4],
            Utf16Chunk::Units("🚀end".encode_utf16().collect())
        );

        // Long emoji string must never split a UTF-16 surrogate pair across chunks.
        let emojis = "🚀".repeat(12); // 24 UTF-16 code units
        let split = chunk_utf16_for_cgevent(&emojis);
        assert_eq!(split.len(), 2);
        for part in split {
            let Utf16Chunk::Units(u) = part else {
                panic!("expected Units");
            };
            assert!(u.len() <= MAX_CG_UNICODE_UNITS);
            assert!(String::from_utf16(&u).is_ok());
        }
    }

    #[test]
    fn clips_offscreen_capture_rect_to_display_bounds() {
        let monitors = vec![
            mon(0, 0, 0, 1512, 982, true),
            mon(1, -1920, 0, 1920, 1080, false),
        ];

        // Window dragged partially off the right edge of primary monitor.
        let clipped = clip_capture_rect(
            Rect {
                x: 1000,
                y: 100,
                width: 800,
                height: 600,
            },
            &monitors,
        )
        .unwrap();
        assert_eq!(
            clipped,
            Rect {
                x: 1000,
                y: 100,
                width: 512,
                height: 600,
            }
        );

        // Window on negative-X secondary display stays intact.
        let left_win = Rect {
            x: -1500,
            y: 50,
            width: 1000,
            height: 700,
        };
        assert_eq!(clip_capture_rect(left_win, &monitors), Some(left_win));
    }

    #[test]
    fn computes_work_area_excluding_menubar_and_dock() {
        let display = Rect {
            x: 0,
            y: 0,
            width: 1512,
            height: 982,
        };
        let bars = vec![
            Rect {
                x: 0,
                y: 0,
                width: 1512,
                height: 32,
            },
            Rect {
                x: 300,
                y: 912,
                width: 912,
                height: 70,
            },
        ];
        assert_eq!(
            compute_macos_work_area(display, &bars),
            Rect {
                x: 0,
                y: 32,
                width: 1512,
                height: 880,
            }
        );
    }

    #[test]
    fn marks_only_single_focused_window_and_preserves_minimized_windows() {
        let onscreen = vec![
            cg_win(
                10,
                500,
                "Safari",
                "Docs",
                Rect {
                    x: 100,
                    y: 50,
                    width: 1000,
                    height: 700,
                },
                0,
            ),
            cg_win(
                11,
                500,
                "Safari",
                "Second Tab",
                Rect {
                    x: 200,
                    y: 80,
                    width: 1000,
                    height: 700,
                },
                0,
            ),
            cg_win(
                12,
                999,
                "Yaca",
                "Overlay",
                Rect {
                    x: 0,
                    y: 0,
                    width: 300,
                    height: 50,
                },
                3,
            ),
        ];
        let minimized = vec![WindowInfo {
            id: WindowId(13),
            title: "Minimized Notes".into(),
            class_name: String::new(),
            process_name: "Notes".into(),
            pid: 600,
            bounds: Rect {
                x: 50,
                y: 50,
                width: 600,
                height: 400,
            },
            focused: false,
            minimized: true,
            maximized: false,
        }];

        // Explicit AXFocusedWindow picks window 11 only (not window 10!).
        let wins = build_window_list(&onscreen, &minimized, Some(500), Some(WindowId(11)), 999);
        assert_eq!(wins.len(), 3);
        assert!(!wins[0].focused);
        assert!(wins[1].focused);
        assert!(!wins[2].focused);
        assert!(wins[2].minimized);

        // Without AXFocusedWindow, only the topmost window of front_pid is focused.
        let wins2 = build_window_list(&onscreen, &minimized, Some(500), None, 999);
        assert_eq!(wins2.iter().filter(|w| w.focused).count(), 1);
        assert_eq!(wins2.iter().find(|w| w.focused).unwrap().id, WindowId(10));
    }

    #[test]
    fn window_at_point_follows_z_order_and_ignores_host_and_self_overlays() {
        let z_list = vec![
            // Yaca's own floating NSPanel (layer 3)
            cg_win(
                900,
                999,
                "Yaca",
                "Approval Panel",
                Rect {
                    x: 200,
                    y: 200,
                    width: 400,
                    height: 200,
                },
                3,
            ),
            // Yaca's main window (layer 0)
            cg_win(
                901,
                999,
                "Yaca",
                "Yaca",
                Rect {
                    x: 0,
                    y: 0,
                    width: 1440,
                    height: 900,
                },
                0,
            ),
            // Safari underneath Yaca
            cg_win(
                200,
                500,
                "Safari",
                "GitHub",
                Rect {
                    x: 100,
                    y: 100,
                    width: 1000,
                    height: 700,
                },
                0,
            ),
        ];

        // Without exclude, Yaca's main window is found (floating overlay panel skipped).
        let top = select_window_at_point(300, 300, None, &z_list, 999, Some(500), None).unwrap();
        assert_eq!(top.id, WindowId(901));

        // Excluding Yaca's main window finds Safari behind it.
        let behind = select_window_at_point(
            300,
            300,
            Some(WindowId(901)),
            &z_list,
            999,
            Some(500),
            None,
        )
        .unwrap();
        assert_eq!(behind.id, WindowId(200));
    }

    #[test]
    fn matches_ax_window_by_id_first_then_title_and_geometry() {
        let target = WindowInfo {
            id: WindowId(42),
            title: "Project - VS Code".into(),
            class_name: String::new(),
            process_name: "Code".into(),
            pid: 700,
            bounds: Rect {
                x: 100,
                y: 80,
                width: 1200,
                height: 800,
            },
            focused: false,
            minimized: false,
            maximized: false,
        };
        let candidates = vec![
            AxWindowCandidate {
                cg_window_id: Some(WindowId(41)),
                title: "Other".into(),
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                minimized: false,
            },
            AxWindowCandidate {
                cg_window_id: Some(WindowId(42)),
                title: "Different Title After Navigation".into(),
                bounds: Rect {
                    x: 100,
                    y: 80,
                    width: 1200,
                    height: 800,
                },
                minimized: false,
            },
        ];
        assert_eq!(match_ax_window(&target, &candidates), Some(1));

        // Without CGWindowID, geometry + title fallback still picks candidate 1.
        let no_ids = vec![
            AxWindowCandidate {
                cg_window_id: None,
                title: "Other".into(),
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 600,
                },
                minimized: false,
            },
            AxWindowCandidate {
                cg_window_id: None,
                title: "Project - VS Code".into(),
                bounds: Rect {
                    x: 102,
                    y: 80,
                    width: 1200,
                    height: 800,
                },
                minimized: false,
            },
        ];
        assert_eq!(match_ax_window(&target, &no_ids), Some(1));
    }

    #[test]
    fn finds_related_same_pid_and_open_save_panel_popups() {
        let target = WindowInfo {
            id: WindowId(100),
            title: "Document.txt".into(),
            class_name: String::new(),
            process_name: "TextEdit".into(),
            pid: 500,
            bounds: Rect {
                x: 200,
                y: 100,
                width: 800,
                height: 600,
            },
            focused: false,
            minimized: false,
            maximized: false,
        };
        let monitors = vec![mon(0, 0, 0, 1512, 982, true)];
        let z_list = vec![
            // Yaca floating panel (ignored)
            cg_win(
                900,
                999,
                "Yaca",
                "Bar",
                Rect {
                    x: 500,
                    y: 20,
                    width: 300,
                    height: 40,
                },
                3,
            ),
            // Out-of-process macOS Save sheet overlapping TextEdit
            cg_win(
                105,
                888,
                "com.apple.appkit.xpc.openAndSavePanelService",
                "Save",
                Rect {
                    x: 350,
                    y: 200,
                    width: 500,
                    height: 300,
                },
                0,
            ),
            // Target window itself
            cg_win(100, 500, "TextEdit", "Document.txt", target.bounds, 0),
            // Window behind target (ignored)
            cg_win(
                99,
                500,
                "TextEdit",
                "Old Doc",
                Rect {
                    x: 200,
                    y: 100,
                    width: 800,
                    height: 600,
                },
                0,
            ),
        ];

        let popups = filter_related_popups(&target, &z_list, &monitors, 999, Some(WindowId(105)));
        assert_eq!(popups.len(), 1);
        assert_eq!(popups[0].id, WindowId(105));
    }

    #[test]
    fn interpolates_drag_normalizes_ax_roles_and_identifies_system_bars() {
        let pts = interpolate_drag_points(&[Point { x: 0, y: 0 }, Point { x: 70, y: 0 }]);
        assert_eq!(pts.len(), 5);
        assert_eq!(*pts.last().unwrap(), Point { x: 70, y: 0 });

        assert_eq!(normalize_ax_role("AXButton"), "Button");
        assert_eq!(normalize_ax_role("AXTextField"), "Edit");
        assert_eq!(normalize_ax_role("AXStaticText"), "Text");
        assert_eq!(normalize_ax_role("AXWebArea"), "Document");
        assert_eq!(normalize_ax_role("AXCustomWidget"), "CustomWidget");
        assert_eq!(truncate_chars("Привет мир", 6), "Привет");

        let menubar = cg_win(
            1,
            0,
            "Window Server",
            "Menubar",
            Rect {
                x: 0,
                y: 0,
                width: 1512,
                height: 32,
            },
            24,
        );
        assert!(is_system_bar_window(&menubar));
        assert!(missing_accessibility_error().contains("Accessibility"));
        assert!(missing_screen_recording_error().contains("Screen Recording"));

        let mut self_offscreen = cg_win(
            20,
            999,
            "Yaca",
            "Yaca",
            Rect {
                x: 0,
                y: 0,
                width: 1000,
                height: 700,
            },
            0,
        );
        self_offscreen.is_onscreen = false;
        let mut tiny_daemon = cg_win(
            21,
            777,
            "HelperDaemon",
            "Helper",
            Rect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            },
            0,
        );
        tiny_daemon.is_onscreen = false;
        let mut real_minimized = cg_win(
            22,
            555,
            "Notes",
            "My Note",
            Rect {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            },
            0,
        );
        real_minimized.is_onscreen = false;

        let pids = collect_offscreen_candidate_pids(
            &[self_offscreen, tiny_daemon, real_minimized],
            999,
        );
        assert_eq!(pids, vec![(555, "Notes".to_string())]);
    }
}
