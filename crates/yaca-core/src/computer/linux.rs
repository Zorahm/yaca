//! Linux Computer Use backend using standard desktop utilities (`xrandr`,
//! `xdotool`, `wmctrl`, `scrot`/`import`/`grim`, `xclip`/`wl-copy`).
//!
//! Zero extra C library link dependencies so `yaca-core` continues to build on
//! minimal Linux hosts; reports clear actionable errors when a helper binary
//! is missing at runtime.

use std::io::Write;
use std::process::{Command, Stdio};

use super::keys::{Key, KeyChord, Modifier};
use super::{
    ComputerBackend, ComputerError, MonitorInfo, MouseButton, Point, RawScreenshot, Rect,
    TypeMethod, UiNode, WindowAction, WindowId, WindowInfo,
};

pub struct LinuxBackend;

impl LinuxBackend {
    pub fn new() -> Self {
        LinuxBackend
    }
}

impl ComputerBackend for LinuxBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError> {
        let out = run_cmd("xrandr", &["--query"])?;
        let mut monitors = Vec::new();
        for line in out.lines() {
            if !line.contains(" connected") {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            let name = parts.first().copied().unwrap_or("Display").to_string();
            let primary = parts.contains(&"primary");
            let geom = parts
                .iter()
                .find(|tok| tok.contains('x') && tok.contains('+'))
                .copied();
            if let Some(g) = geom {
                if let Some(bounds) = parse_xrandr_geom(g) {
                    monitors.push(MonitorInfo {
                        index: monitors.len(),
                        name,
                        bounds,
                        work_area: bounds,
                        scale_percent: 100,
                        primary,
                    });
                }
            }
        }
        if monitors.is_empty() {
            return Err(ComputerError::Failed(
                "could not detect connected displays via xrandr".into(),
            ));
        }
        Ok(monitors)
    }

    fn cursor_position(&self) -> Result<Point, ComputerError> {
        let out = run_cmd("xdotool", &["getmouselocation", "--shell"])?;
        let mut x = 0i32;
        let mut y = 0i32;
        for line in out.lines() {
            if let Some(v) = line.strip_prefix("X=") {
                x = v.trim().parse().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("Y=") {
                y = v.trim().parse().unwrap_or(0);
            }
        }
        Ok(Point { x, y })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError> {
        let active_id = run_cmd("xdotool", &["getactivewindow"])
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        let out = run_cmd("wmctrl", &["-lpG"])?;
        let mut windows = Vec::new();
        for line in out.lines() {
            // Format: 0x04000003  0 1234   x y w h  host Window Title...
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 9 {
                continue;
            }
            let Ok(id) = u64::from_str_radix(cols[0].trim_start_matches("0x"), 16) else {
                continue;
            };
            let pid = cols[2].parse::<u32>().unwrap_or(0);
            let x = cols[3].parse::<i32>().unwrap_or(0);
            let y = cols[4].parse::<i32>().unwrap_or(0);
            let width = cols[5].parse::<u32>().unwrap_or(0);
            let height = cols[6].parse::<u32>().unwrap_or(0);
            let title = cols[8..].join(" ");
            let process_name = std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            windows.push(WindowInfo {
                id: WindowId(id),
                title,
                class_name: String::new(),
                process_name,
                pid,
                bounds: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                focused: active_id == Some(id),
                minimized: false,
                maximized: false,
            });
        }
        Ok(windows)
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
        let tmp = std::env::temp_dir().join(format!("yaca-cu-{}.png", uuid::Uuid::new_v4()));
        let tmp_str = tmp.to_string_lossy().into_owned();

        let captured = if command_exists("grim") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
            let geom = format!("{},{} {}x{}", rect.x, rect.y, rect.width, rect.height);
            run_cmd("grim", &["-g", &geom, &tmp_str]).map(|_| ())
        } else if command_exists("import") {
            let geom = format!("{}x{}{:+}{:+}", rect.width, rect.height, rect.x, rect.y);
            run_cmd("import", &["-window", "root", "-crop", &geom, &tmp_str]).map(|_| ())
        } else if command_exists("scrot") {
            let area = format!("{},{},{},{}", rect.x, rect.y, rect.width, rect.height);
            run_cmd("scrot", &["-a", &area, &tmp_str]).map(|_| ())
        } else {
            return Err(ComputerError::Unsupported(
                "no screenshot tool found; install `scrot`, ImageMagick (`import`), or `grim` (Wayland)".into(),
            ));
        };

        if let Err(err) = captured {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        let png = std::fs::read(&tmp)
            .map_err(|e| ComputerError::Failed(format!("failed to read screenshot: {e}")))?;
        let _ = std::fs::remove_file(&tmp);
        let img = image::load_from_memory(&png)
            .map_err(|e| ComputerError::Failed(format!("invalid PNG screenshot: {e}")))?;
        Ok(RawScreenshot {
            png,
            bounds: rect,
            width: img.width(),
            height: img.height(),
        })
    }

    fn capture_window(&self, id: WindowId) -> Result<RawScreenshot, ComputerError> {
        let bounds = self
            .list_windows()?
            .into_iter()
            .find(|w| w.id == id)
            .map(|w| w.bounds)
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        self.capture_rect(bounds)
    }

    fn accessibility_tree(
        &self,
        _window: Option<WindowId>,
        _query: Option<&str>,
        _max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError> {
        // AT-SPI tree extraction is not wired on Linux yet; callers still get full
        // screenshots and pixel/window controls.
        Ok(Vec::new())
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
        run_cmd(
            "xdotool",
            &["mousemove", "--sync", "--", &x.to_string(), &y.to_string()],
        )
        .map(|_| ())
    }

    fn mouse_down(&self, button: MouseButton) -> Result<(), ComputerError> {
        run_cmd("xdotool", &["mousedown", xdotool_button(button)]).map(|_| ())
    }

    fn mouse_up(&self, button: MouseButton) -> Result<(), ComputerError> {
        run_cmd("xdotool", &["mouseup", xdotool_button(button)]).map(|_| ())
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
        if abort() {
            return Err(ComputerError::Escaped);
        }
        self.move_mouse(x, y)?;
        for &m in modifiers {
            let _ = run_cmd("xdotool", &["keydown", m.x11_name()]);
        }
        let res = if abort() {
            Err(ComputerError::Escaped)
        } else {
            let repeat = clicks.clamp(1, 3).to_string();
            run_cmd(
                "xdotool",
                &["click", "--repeat", &repeat, xdotool_button(button)],
            )
            .map(|_| ())
        };
        for &m in modifiers.iter().rev() {
            let _ = run_cmd("xdotool", &["keyup", m.x11_name()]);
        }
        res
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
        self.move_mouse(points[0].x, points[0].y)?;
        self.mouse_down(button)?;
        for pt in &points[1..] {
            if abort() {
                let _ = self.mouse_up(button);
                return Err(ComputerError::Escaped);
            }
            if let Err(err) = self.move_mouse(pt.x, pt.y) {
                let _ = self.mouse_up(button);
                return Err(err);
            }
        }
        self.mouse_up(button)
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
        if dy != 0 {
            let btn = if dy > 0 { "5" } else { "4" };
            let count = dy.unsigned_abs().clamp(1, 50).to_string();
            run_cmd("xdotool", &["click", "--repeat", &count, btn])?;
        }
        if dx != 0 {
            let btn = if dx > 0 { "7" } else { "6" };
            let count = dx.unsigned_abs().clamp(1, 50).to_string();
            run_cmd("xdotool", &["click", "--repeat", &count, btn])?;
        }
        Ok(())
    }

    fn key_chord(
        &self,
        chord: &KeyChord,
        repeat: u8,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        let mut parts: Vec<String> = chord
            .modifiers
            .iter()
            .map(|m| m.x11_name().to_string())
            .collect();
        parts.push(chord.key.x11_name());
        let combo = parts.join("+");
        for _ in 0..repeat.clamp(1, 50) {
            if abort() {
                return Err(ComputerError::Escaped);
            }
            run_cmd("xdotool", &["key", "--clearmodifiers", &combo])?;
        }
        Ok(())
    }

    fn key_down(&self, key: Key) -> Result<(), ComputerError> {
        run_cmd("xdotool", &["keydown", &key.x11_name()]).map(|_| ())
    }

    fn key_up(&self, key: Key) -> Result<(), ComputerError> {
        run_cmd("xdotool", &["keyup", &key.x11_name()]).map(|_| ())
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
            TypeMethod::Unicode => run_cmd(
                "xdotool",
                &["type", "--clearmodifiers", "--delay", "8", "--", text],
            )
            .map(|_| ()),
            TypeMethod::Clipboard => {
                let mut child = Command::new("xclip")
                    .args(["-selection", "clipboard"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| ComputerError::Failed(format!("xclip failed: {e}")))?;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
                run_cmd("xdotool", &["key", "--clearmodifiers", "ctrl+v"]).map(|_| ())
            }
        }
    }

    fn launch_app(&self, app: &str, args: &[String]) -> Result<Option<u32>, ComputerError> {
        let mut child = Command::new(app)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| ComputerError::Failed(format!("failed to launch \"{app}\": {e}")))?;
        let pid = child.id();
        // Reap launched GUI child in a background thread so exited apps do not stay zombies.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(Some(pid))
    }

    fn window_action(&self, id: WindowId, action: WindowAction) -> Result<(), ComputerError> {
        let hex = format!("0x{:x}", id.0);
        match action {
            WindowAction::Focus => run_cmd("wmctrl", &["-i", "-a", &hex]).map(|_| ()),
            WindowAction::Minimize => {
                run_cmd("xdotool", &["windowminimize", &id.0.to_string()]).map(|_| ())
            }
            WindowAction::Maximize => {
                run_cmd("wmctrl", &["-i", "-r", &hex, "-b", "add,maximized_vert,maximized_horz"])
                    .map(|_| ())
            }
            WindowAction::Restore => run_cmd(
                "wmctrl",
                &["-i", "-r", &hex, "-b", "remove,maximized_vert,maximized_horz"],
            )
            .map(|_| ()),
            WindowAction::Close => run_cmd("wmctrl", &["-i", "-c", &hex]).map(|_| ()),
        }
    }

    fn move_resize_window(&self, id: WindowId, rect: Rect) -> Result<(), ComputerError> {
        let hex = format!("0x{:x}", id.0);
        let spec = format!("0,{},{},{},{}", rect.x, rect.y, rect.width, rect.height);
        run_cmd("wmctrl", &["-i", "-r", &hex, "-e", &spec]).map(|_| ())
    }

    // Hardware Escape polling and forced modifier release are unimplemented on Linux (X11/Wayland);
    // desktop/session cancellation and tool abort closures still stop sequences between steps.
    fn escape_pressed(&self) -> bool {
        false
    }

    fn release_all_inputs(&self) {}
}

fn xdotool_button(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "1",
        MouseButton::Middle => "2",
        MouseButton::Right => "3",
    }
}

fn command_exists(program: &str) -> bool {
    Command::new("which")
        .arg(program)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn run_cmd(program: &str, args: &[&str]) -> Result<String, ComputerError> {
    let output = Command::new(program).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ComputerError::Unsupported(format!(
                "`{program}` was not found on PATH; install it for Linux Computer Use"
            ))
        } else {
            ComputerError::Failed(format!("failed to run `{program}`: {e}"))
        }
    })?;
    if !output.status.success() {
        return Err(ComputerError::Failed(format!(
            "`{program}` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn parse_xrandr_geom(raw: &str) -> Option<Rect> {
    let (dims, rest) = raw.split_once('+')?;
    let (w, h) = dims.split_once('x')?;
    let (x, y) = rest.split_once('+')?;
    Some(Rect {
        x: x.parse().ok()?,
        y: y.parse().ok()?,
        width: w.parse().ok()?,
        height: h.parse().ok()?,
    })
}
