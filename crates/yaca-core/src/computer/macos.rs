//! macOS Computer Use backend built on standard OS utilities (`screencapture`,
//! `osascript` JXA with CoreGraphics/AppKit, `open`, `pbcopy`/`pbpaste`).
//!
//! Requires Screen Recording and Accessibility permissions granted to the host
//! process (Yaca or Terminal) in System Settings -> Privacy & Security.

use std::io::Write;
use std::process::{Command, Stdio};

use super::keys::{Key, KeyChord, Modifier};
use super::{
    ComputerBackend, ComputerError, MonitorInfo, MouseButton, Point, RawScreenshot, Rect,
    TypeMethod, UiNode, WindowAction, WindowId, WindowInfo,
};

#[derive(Default)]
pub struct MacOsBackend;

impl MacOsBackend {
    pub fn new() -> Self {
        MacOsBackend
    }
}

impl ComputerBackend for MacOsBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError> {
        let script = r#"
ObjC.import('AppKit');
const screens = $.NSScreen.screens;
const out = [];
const primaryH = screens.count > 0 ? screens.objectAtIndex(0).frame.size.height : 0;
for (let i = 0; i < screens.count; i++) {
  const s = screens.objectAtIndex(i);
  const f = s.frame;
  const v = s.visibleFrame;
  const scale = Math.round(s.backingScaleFactor * 100);
  out.push({
    index: i,
    name: ObjC.unwrap(s.localizedName) || ('Display ' + (i + 1)),
    x: Math.round(f.origin.x),
    y: Math.round(primaryH - (f.origin.y + f.size.height)),
    w: Math.round(f.size.width),
    h: Math.round(f.size.height),
    vx: Math.round(v.origin.x),
    vy: Math.round(primaryH - (v.origin.y + v.size.height)),
    vw: Math.round(v.size.width),
    vh: Math.round(v.size.height),
    scale: scale,
    primary: i === 0
  });
}
JSON.stringify(out);
"#;
        let json = run_jxa(script)?;
        let items: Vec<serde_json::Value> = serde_json::from_str(&json)
            .map_err(|e| ComputerError::Failed(format!("failed to parse displays: {e}")))?;
        Ok(items
            .into_iter()
            .enumerate()
            .map(|(idx, v)| MonitorInfo {
                index: idx,
                name: v["name"].as_str().unwrap_or("Display").to_string(),
                bounds: Rect {
                    x: v["x"].as_i64().unwrap_or(0) as i32,
                    y: v["y"].as_i64().unwrap_or(0) as i32,
                    width: v["w"].as_u64().unwrap_or(0) as u32,
                    height: v["h"].as_u64().unwrap_or(0) as u32,
                },
                work_area: Rect {
                    x: v["vx"].as_i64().unwrap_or(0) as i32,
                    y: v["vy"].as_i64().unwrap_or(0) as i32,
                    width: v["vw"].as_u64().unwrap_or(0) as u32,
                    height: v["vh"].as_u64().unwrap_or(0) as u32,
                },
                scale_percent: v["scale"].as_u64().unwrap_or(100) as u32,
                primary: v["primary"].as_bool().unwrap_or(idx == 0),
            })
            .collect())
    }

    fn cursor_position(&self) -> Result<Point, ComputerError> {
        let script = r#"
ObjC.import('CoreGraphics');
const ev = $.CGEventCreate(null);
const pt = $.CGEventGetLocation(ev);
JSON.stringify({ x: Math.round(pt.x), y: Math.round(pt.y) });
"#;
        let json = run_jxa(script)?;
        let v: serde_json::Value = serde_json::from_str(&json)
            .map_err(|e| ComputerError::Failed(format!("failed to parse cursor: {e}")))?;
        Ok(Point {
            x: v["x"].as_i64().unwrap_or(0) as i32,
            y: v["y"].as_i64().unwrap_or(0) as i32,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError> {
        let script = r#"
ObjC.import('CoreGraphics');
ObjC.import('AppKit');
const frontPid = $.NSWorkspace.sharedWorkspace.frontmostApplication
  ? $.NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier : -1;
const opts = $.kCGWindowListOptionOnScreenOnly | $.kCGWindowListExcludeDesktopElements;
const list = ObjC.deepUnwrap($.CGWindowListCopyWindowInfo(opts, $.kCGNullWindowID)) || [];
const out = [];
for (const w of list) {
  if ((w.kCGWindowLayer || 0) !== 0) continue;
  const b = w.kCGWindowBounds || {};
  if ((b.Width || 0) < 16 || (b.Height || 0) < 16) continue;
  const owner = w.kCGWindowOwnerName || '';
  const title = w.kCGWindowName || owner;
  if (!title) continue;
  out.push({
    id: w.kCGWindowNumber || 0,
    title: String(title),
    process: String(owner),
    pid: w.kCGWindowOwnerPID || 0,
    x: Math.round(b.X || 0),
    y: Math.round(b.Y || 0),
    w: Math.round(b.Width || 0),
    h: Math.round(b.Height || 0),
    focused: (w.kCGWindowOwnerPID || -2) === frontPid
  });
}
JSON.stringify(out);
"#;
        let json = run_jxa(script)?;
        let items: Vec<serde_json::Value> = serde_json::from_str(&json)
            .map_err(|e| ComputerError::Failed(format!("failed to parse windows: {e}")))?;
        Ok(items
            .into_iter()
            .map(|v| WindowInfo {
                id: WindowId(v["id"].as_u64().unwrap_or(0)),
                title: v["title"].as_str().unwrap_or_default().to_string(),
                class_name: String::new(),
                process_name: v["process"].as_str().unwrap_or_default().to_string(),
                pid: v["pid"].as_u64().unwrap_or(0) as u32,
                bounds: Rect {
                    x: v["x"].as_i64().unwrap_or(0) as i32,
                    y: v["y"].as_i64().unwrap_or(0) as i32,
                    width: v["w"].as_u64().unwrap_or(0) as u32,
                    height: v["h"].as_u64().unwrap_or(0) as u32,
                },
                focused: v["focused"].as_bool().unwrap_or(false),
                minimized: false,
                maximized: false,
            })
            .collect())
    }

    fn foreground_window(&self) -> Result<Option<WindowInfo>, ComputerError> {
        let windows = self.list_windows()?;
        Ok(windows.into_iter().find(|w| w.focused))
    }

    fn capture_rect(&self, rect: Rect) -> Result<RawScreenshot, ComputerError> {
        if rect.is_empty() {
            return Err(ComputerError::InvalidInput(
                "capture rectangle has zero width or height".into(),
            ));
        }
        let region = format!("{},{},{},{}", rect.x, rect.y, rect.width, rect.height);
        capture_with_screencapture(&["-x", "-t", "png", "-R", &region], rect)
    }

    fn capture_window(&self, id: WindowId) -> Result<RawScreenshot, ComputerError> {
        let bounds = self
            .list_windows()?
            .into_iter()
            .find(|w| w.id == id)
            .map(|w| w.bounds)
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        let wid = id.0.to_string();
        capture_with_screencapture(&["-x", "-o", "-t", "png", "-l", &wid], bounds)
    }

    fn accessibility_tree(
        &self,
        _window: Option<WindowId>,
        query: Option<&str>,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError> {
        let cap = max_nodes.clamp(1, 400);
        let q = serde_json::to_string(query.unwrap_or("")).unwrap_or_else(|_| "\"\"".into());
        let script = format!(
            r#"
const se = Application('System Events');
const front = se.processes.whose({{ frontmost: true }})[0];
const out = [];
const q = {q}.toLowerCase();
const cap = {cap};
function walk(el, depth, path) {{
  if (depth > 8 || out.length >= cap) return;
  try {{
    const role = String(el.role() || 'Control');
    let name = '';
    try {{ name = String(el.title() || el.description() || ''); }} catch (e) {{}}
    let val = null;
    try {{
      const sr = String(el.subrole() || '');
      if (sr === 'AXSecureTextField') val = '[password]';
      else if (el.value() !== null && el.value() !== undefined) val = String(el.value()).slice(0, 200);
    }} catch (e) {{}}
    let pos = [0, 0], size = [0, 0];
    try {{ pos = el.position(); size = el.size(); }} catch (e) {{}}
    if (size[0] > 0 && size[1] > 0) {{
      const match = !q || name.toLowerCase().includes(q) || role.toLowerCase().includes(q) || (val && val.toLowerCase().includes(q));
      if (match && (name || val || depth === 0)) {{
        out.push({{
          role, name, value: val, x: Math.round(pos[0]), y: Math.round(pos[1]),
          w: Math.round(size[0]), h: Math.round(size[1]), depth, path: path.slice()
        }});
      }}
    }}
    const kids = el.uiElements();
    for (let i = 0; i < kids.length && out.length < cap; i++) {{
      path.push(i);
      walk(kids[i], depth + 1, path);
      path.pop();
    }}
  }} catch (e) {{}}
}}
if (front && front.windows.length > 0) walk(front.windows[0], 0, []);
JSON.stringify(out);
"#
        );
        let json = run_jxa(&script)?;
        let items: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap_or_default();
        Ok(items
            .into_iter()
            .enumerate()
            .map(|(i, v)| UiNode {
                element_ref: format!("e{}", i + 1),
                role: v["role"].as_str().unwrap_or("Control").to_string(),
                name: v["name"].as_str().unwrap_or_default().to_string(),
                value: v["value"].as_str().map(str::to_string),
                automation_id: None,
                bounds: Rect {
                    x: v["x"].as_i64().unwrap_or(0) as i32,
                    y: v["y"].as_i64().unwrap_or(0) as i32,
                    width: v["w"].as_u64().unwrap_or(0) as u32,
                    height: v["h"].as_u64().unwrap_or(0) as u32,
                },
                enabled: true,
                focused: false,
                depth: v["depth"].as_u64().unwrap_or(0) as u16,
                tree_path: Vec::new(),
            })
            .collect())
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

    fn move_mouse(&self, x: i32, y: i32) -> Result<(), ComputerError> {
        let script = format!(
            "ObjC.import('CoreGraphics'); const pt = $.CGPointMake({x}, {y}); \
             const ev = $.CGEventCreateMouseEvent(null, $.kCGEventMouseMoved, pt, $.kCGMouseButtonLeft); \
             $.CGEventPost($.kCGHIDEventTap, ev);"
        );
        run_jxa(&script).map(|_| ())
    }

    fn mouse_down(&self, button: MouseButton) -> Result<(), ComputerError> {
        let pt = self.cursor_position()?;
        post_mouse_event(pt.x, pt.y, button, true, 1)
    }

    fn mouse_up(&self, button: MouseButton) -> Result<(), ComputerError> {
        let pt = self.cursor_position()?;
        post_mouse_event(pt.x, pt.y, button, false, 1)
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
        let count = clicks.clamp(1, 3);
        for c in 1..=count {
            if abort() {
                return Err(ComputerError::Escaped);
            }
            post_mouse_event_with_mods(x, y, button, true, c, modifiers)?;
            post_mouse_event_with_mods(x, y, button, false, c, modifiers)?;
        }
        Ok(())
    }

    fn mouse_drag(
        &self,
        points: &[Point],
        button: MouseButton,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        if points.len() < 2 {
            return Err(ComputerError::InvalidInput(
                "drag requires at least 2 points".into(),
            ));
        }
        let first = points[0];
        post_mouse_event(first.x, first.y, button, true, 1)?;
        let last = points[points.len() - 1];
        for pt in &points[1..] {
            if abort() {
                let _ = post_mouse_event(pt.x, pt.y, button, false, 1);
                return Err(ComputerError::Escaped);
            }
            let drag_type = match button {
                MouseButton::Left => "$.kCGEventLeftMouseDragged",
                MouseButton::Right => "$.kCGEventRightMouseDragged",
                MouseButton::Middle => "$.kCGEventOtherMouseDragged",
            };
            let btn = cg_button(button);
            let script = format!(
                "ObjC.import('CoreGraphics'); const pt = $.CGPointMake({}, {}); \
                 const ev = $.CGEventCreateMouseEvent(null, {drag_type}, pt, {btn}); \
                 $.CGEventPost($.kCGHIDEventTap, ev);",
                pt.x, pt.y
            );
            run_jxa(&script)?;
        }
        post_mouse_event(last.x, last.y, button, false, 1)
    }

    fn mouse_scroll(
        &self,
        x: Option<i32>,
        y: Option<i32>,
        dx: i32,
        dy: i32,
    ) -> Result<(), ComputerError> {
        if let (Some(x), Some(y)) = (x, y) {
            self.move_mouse(x, y)?;
        }
        let script = format!(
            "ObjC.import('CoreGraphics'); \
             const ev = $.CGEventCreateScrollWheelEvent(null, $.kCGScrollEventUnitLine, 2, {}, {}); \
             $.CGEventPost($.kCGHIDEventTap, ev);",
            -dy * 3,
            -dx * 3
        );
        run_jxa(&script).map(|_| ())
    }

    fn key_chord(
        &self,
        chord: &KeyChord,
        repeat: u8,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        let count = repeat.clamp(1, 50);
        let mods = applescript_modifiers(&chord.modifiers);
        let action = applescript_key_action(chord.key, &mods)?;
        for _ in 0..count {
            if abort() {
                return Err(ComputerError::Escaped);
            }
            match &action {
                KeyAction::Script(stmt) => {
                    run_applescript(&format!("tell application \"System Events\" to {stmt}"))?;
                }
                KeyAction::Char(ch) => {
                    let s = ch.to_string();
                    run_applescript_with_args(
                        &format!(
                            "on run argv\n\
                             tell application \"System Events\" to keystroke (item 1 of argv){mods}\n\
                             end run"
                        ),
                        &[&s],
                    )?;
                }
            }
        }
        Ok(())
    }

    fn key_down(&self, _key: Key) -> Result<(), ComputerError> {
        Err(ComputerError::Unsupported(
            "standalone key_down is not supported on macOS backend; use key chords instead".into(),
        ))
    }

    fn key_up(&self, _key: Key) -> Result<(), ComputerError> {
        Ok(())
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
            TypeMethod::Clipboard => {
                let prev = Command::new("pbpaste")
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8(o.stdout).ok());
                let mut child = Command::new("pbcopy")
                    .stdin(Stdio::piped())
                    .spawn()
                    .map_err(|e| ComputerError::Failed(format!("pbcopy failed: {e}")))?;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
                run_applescript(
                    "tell application \"System Events\" to keystroke \"v\" using {command down}",
                )?;
                std::thread::sleep(std::time::Duration::from_millis(120));
                if let Some(prev) = prev {
                    if let Ok(mut restore) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
                        if let Some(mut stdin) = restore.stdin.take() {
                            let _ = stdin.write_all(prev.as_bytes());
                        }
                        let _ = restore.wait();
                    }
                }
                Ok(())
            }
            TypeMethod::Unicode => run_applescript_with_args(
                "on run argv\n\
                 tell application \"System Events\" to keystroke (item 1 of argv)\n\
                 end run",
                &[text],
            ),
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
            .list_windows()?
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        let proc_expr = if target.pid > 0 {
            format!("(first process whose unix id is {})", target.pid)
        } else {
            "(first process whose name is (item 1 of argv))".to_string()
        };
        let body = match action {
            WindowAction::Focus => {
                format!("tell application \"System Events\" to set frontmost of {proc_expr} to true")
            }
            WindowAction::Restore => format!(
                "tell application \"System Events\"\n\
                 tell {proc_expr}\n\
                 set value of attribute \"AXMinimized\" of window 1 to false\n\
                 set frontmost to true\n\
                 end tell\n\
                 end tell"
            ),
            WindowAction::Minimize => format!(
                "tell application \"System Events\" to tell {proc_expr} to set value of attribute \"AXMinimized\" of window 1 to true"
            ),
            WindowAction::Maximize => format!(
                "tell application \"System Events\" to tell {proc_expr} to click (first button of window 1 whose subrole is \"AXZoomButton\")"
            ),
            WindowAction::Close => format!(
                "tell application \"System Events\" to tell {proc_expr} to click (first button of window 1 whose subrole is \"AXCloseButton\")"
            ),
        };
        if target.pid > 0 {
            run_applescript(&body)
        } else {
            run_applescript_with_args(
                &format!("on run argv\n{body}\nend run"),
                &[&target.process_name],
            )
        }
    }

    fn move_resize_window(&self, id: WindowId, rect: Rect) -> Result<(), ComputerError> {
        let target = self
            .list_windows()?
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        let proc_expr = if target.pid > 0 {
            format!("(first process whose unix id is {})", target.pid)
        } else {
            "(first process whose name is (item 1 of argv))".to_string()
        };
        let body = format!(
            "tell application \"System Events\" to tell {proc_expr} to tell window 1\n\
             set position to {{{}, {}}}\n\
             set size to {{{}, {}}}\n\
             end tell",
            rect.x, rect.y, rect.width, rect.height
        );
        if target.pid > 0 {
            run_applescript(&body)
        } else {
            run_applescript_with_args(
                &format!("on run argv\n{body}\nend run"),
                &[&target.process_name],
            )
        }
    }

    fn escape_pressed(&self) -> bool {
        let script = "ObjC.import('CoreGraphics'); \
                      $.CGEventSourceKeyState($.kCGEventSourceStateHIDSystemState, 53) ? '1' : '0';";
        run_jxa(script).is_ok_and(|out| out == "1")
    }

    // macOS backend uses one-shot CGEvent/osascript calls without persistent held keys.
    fn release_all_inputs(&self) {}
}

fn cg_button(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "$.kCGMouseButtonLeft",
        MouseButton::Right => "$.kCGMouseButtonRight",
        MouseButton::Middle => "$.kCGMouseButtonCenter",
    }
}

fn post_mouse_event(
    x: i32,
    y: i32,
    button: MouseButton,
    down: bool,
    click_count: u8,
) -> Result<(), ComputerError> {
    post_mouse_event_with_mods(x, y, button, down, click_count, &[])
}

fn post_mouse_event_with_mods(
    x: i32,
    y: i32,
    button: MouseButton,
    down: bool,
    click_count: u8,
    modifiers: &[Modifier],
) -> Result<(), ComputerError> {
    let ev_type = match (button, down) {
        (MouseButton::Left, true) => "$.kCGEventLeftMouseDown",
        (MouseButton::Left, false) => "$.kCGEventLeftMouseUp",
        (MouseButton::Right, true) => "$.kCGEventRightMouseDown",
        (MouseButton::Right, false) => "$.kCGEventRightMouseUp",
        (MouseButton::Middle, true) => "$.kCGEventOtherMouseDown",
        (MouseButton::Middle, false) => "$.kCGEventOtherMouseUp",
    };
    let btn = cg_button(button);
    let flags = cg_modifier_expr(modifiers);
    let script = format!(
        "ObjC.import('CoreGraphics'); const pt = $.CGPointMake({x}, {y}); \
         const ev = $.CGEventCreateMouseEvent(null, {ev_type}, pt, {btn}); \
         $.CGEventSetIntegerValueField(ev, $.kCGMouseEventClickState, {click_count}); \
         if ({flags} !== 0) {{ $.CGEventSetFlags(ev, {flags}); }} \
         $.CGEventPost($.kCGHIDEventTap, ev);"
    );
    run_jxa(&script).map(|_| ())
}

fn cg_modifier_expr(mods: &[Modifier]) -> String {
    if mods.is_empty() {
        return "0".to_string();
    }
    let parts: Vec<&str> = mods
        .iter()
        .map(|m| match m {
            Modifier::Ctrl => "$.kCGEventFlagMaskControl",
            Modifier::Shift => "$.kCGEventFlagMaskShift",
            Modifier::Alt => "$.kCGEventFlagMaskAlternate",
            Modifier::Meta => "$.kCGEventFlagMaskCommand",
        })
        .collect();
    format!("({})", parts.join(" | "))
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

fn run_jxa(script: &str) -> Result<String, ComputerError> {
    let output = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", script])
        .output()
        .map_err(|e| ComputerError::Failed(format!("osascript failed: {e}")))?;
    if !output.status.success() {
        return Err(ComputerError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn run_applescript(script: &str) -> Result<(), ComputerError> {
    run_applescript_with_args(script, &[])
}

fn run_applescript_with_args(script: &str, args: &[&str]) -> Result<(), ComputerError> {
    let mut cmd = Command::new("osascript");
    cmd.args(["-e", script]);
    if !args.is_empty() {
        cmd.arg("--").args(args);
    }
    let output = cmd
        .output()
        .map_err(|e| ComputerError::Failed(format!("osascript failed: {e}")))?;
    if !output.status.success() {
        return Err(ComputerError::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

fn applescript_modifiers(mods: &[Modifier]) -> String {
    if mods.is_empty() {
        return String::new();
    }
    let items: Vec<&str> = mods
        .iter()
        .map(|m| match m {
            Modifier::Ctrl => "control down",
            Modifier::Shift => "shift down",
            Modifier::Alt => "option down",
            Modifier::Meta => "command down",
        })
        .collect();
    format!(" using {{{}}}", items.join(", "))
}

enum KeyAction {
    Script(String),
    Char(char),
}

fn applescript_key_action(key: Key, mods: &str) -> Result<KeyAction, ComputerError> {
    let code = match key {
        Key::Enter => Some(36),
        Key::Tab => Some(48),
        Key::Space => Some(49),
        Key::Backspace => Some(51),
        Key::Escape => Some(53),
        Key::Delete => Some(117),
        Key::Home => Some(115),
        Key::End => Some(119),
        Key::PageUp => Some(116),
        Key::PageDown => Some(121),
        Key::Left => Some(123),
        Key::Right => Some(124),
        Key::Down => Some(125),
        Key::Up => Some(126),
        Key::F(1) => Some(122),
        Key::F(2) => Some(120),
        Key::F(3) => Some(99),
        Key::F(4) => Some(118),
        Key::F(5) => Some(96),
        Key::F(6) => Some(97),
        Key::F(7) => Some(98),
        Key::F(8) => Some(100),
        Key::F(9) => Some(101),
        Key::F(10) => Some(109),
        Key::F(11) => Some(103),
        Key::F(12) => Some(111),
        _ => None,
    };
    if let Some(c) = code {
        return Ok(KeyAction::Script(format!("key code {c}{mods}")));
    }
    if let Key::Char(c) = key {
        return Ok(KeyAction::Char(c));
    }
    Err(ComputerError::InvalidInput(format!(
        "key \"{}\" is not mapped on macOS",
        key.display_name()
    )))
}
