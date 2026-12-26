//! `ComputerWindow` — launch, focus, resize, minimize, maximize, restore, and
//! close native OS desktop applications and windows.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{
    capture_snapshot, check_abort, foreground_line, map_error, permission_need, resolve_window,
    sleep_interruptible, target_window_note, SnapshotOpts,
};
use crate::computer::state::ComputerState;
use crate::computer::{ComputerError, ComputerEvent, Rect, WindowAction, WindowInfo};
use crate::error::ToolError;
use crate::intent::Intent;
use crate::permission::PermissionNeed;
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};
use crate::workspace::Workspace;

pub struct ComputerWindow {
    state: Arc<ComputerState>,
}

impl ComputerWindow {
    pub fn new(state: Arc<ComputerState>) -> Self {
        ComputerWindow { state }
    }
}

#[async_trait]
impl Tool for ComputerWindow {
    fn name(&self) -> &'static str {
        "ComputerWindow"
    }

    fn description(&self) -> &'static str {
        "Launch and manage native OS desktop applications and windows. Actions: `launch` (start \
         an executable or app and wait for its window), `focus` (bring a window to the front, \
         restoring if minimized), `minimize`, `maximize`, `restore`, `move_resize` (set window \
         x, y, width, height in screen pixels), or `close` (send graceful close request)."
    }

    fn properties(&self) -> Value {
        json!({
            "action": {
                "type": "string",
                "enum": ["launch", "focus", "minimize", "maximize", "restore", "move_resize", "close"],
                "description": "Window or application action to perform.",
            },
            "app": {
                "type": "string",
                "description": "launch: executable name or path (e.g. \"notepad.exe\", \"calc.exe\", \"TextEdit\").",
            },
            "args": {
                "type": "array",
                "items": { "type": "string" },
                "description": "launch: optional command-line arguments.",
            },
            "window_id": {
                "type": "integer",
                "description": "Target window id from ComputerObserve(action=\"windows\").",
            },
            "window_title": {
                "type": "string",
                "description": "Target window by case-insensitive title substring.",
            },
            "process_name": {
                "type": "string",
                "description": "Target window by case-insensitive process name substring.",
            },
            "x": { "type": "integer", "description": "move_resize: target screen x." },
            "y": { "type": "integer", "description": "move_resize: target screen y." },
            "width": { "type": "integer", "minimum": 1, "description": "move_resize: target width in pixels." },
            "height": { "type": "integer", "minimum": 1, "description": "move_resize: target height in pixels." },
            "timeout_ms": {
                "type": "integer",
                "minimum": 200,
                "maximum": 30000,
                "description": "launch: how long to wait for the app's window to appear (default 5000).",
            },
            "observe": {
                "type": "boolean",
                "description": "Capture an observation of the window afterwards (default true for launch/focus/move_resize/maximize/restore).",
            },
            "include_image": {
                "type": "boolean",
                "description": "When observe=true, include a screenshot image (default true for vision models).",
            },
            "include_tree": {
                "type": "boolean",
                "description": "When observe=true, include the accessibility tree (default true).",
            },
        })
    }

    fn required(&self) -> &'static [&'static str] {
        &["action"]
    }

    fn narration(&self) -> Narration {
        Narration::Model
    }

    fn intents(&self) -> &'static [Intent] {
        // Window lifecycle changes are never offered in Plan mode.
        &[Intent::Agent]
    }

    fn target(&self, input: &Value) -> Option<String> {
        let action = input["action"].as_str()?;
        let what = input["app"]
            .as_str()
            .or_else(|| input["window_title"].as_str())
            .or_else(|| input["process_name"].as_str());
        Some(match what {
            Some(w) => format!("{action} {w}"),
            None => match input["window_id"].as_u64() {
                Some(id) => format!("{action} window {id}"),
                None => action.to_string(),
            },
        })
    }

    fn permission(&self, _ws: &Workspace, input: &Value) -> Option<PermissionNeed> {
        let action = input["action"].as_str()?;
        let target = self.target(input).unwrap_or_else(|| action.to_string());
        let mut detail = format!("ComputerWindow: {target}");
        if let Some(args) = input["args"].as_array() {
            let joined: Vec<&str> = args.iter().filter_map(Value::as_str).collect();
            if !joined.is_empty() {
                detail.push_str(&format!("\nargs: {}", joined.join(" ")));
            }
        }
        let mut need = permission_need(self.name(), target, detail);
        if action != "launch" {
            if let Some(win_note) = target_window_note(&self.state, input) {
                need = need.note(win_note);
            }
        }
        Some(need)
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let state = self.state.clone();
        let cancel = ctx.cancel.clone();
        let vision = ctx.vision;
        let home = ctx.ws.home().to_path_buf();

        tokio::task::spawn_blocking(move || run_blocking(&state, &input, &cancel, vision, &home))
            .await
            .map_err(|e| ToolError::failed(format!("computer window task failed: {e}")))?
    }
}

fn run_blocking(
    state: &ComputerState,
    input: &Value,
    cancel: &CancellationToken,
    vision: bool,
    home: &std::path::Path,
) -> Result<ToolOutput, ToolError> {
    let backend = state.backend();
    check_abort(state, cancel).map_err(map_error)?;
    let action = input["action"]
        .as_str()
        .ok_or_else(|| ToolError::failed("missing action"))?;

    let include_image = input["include_image"].as_bool().unwrap_or(vision);
    let include_tree = input["include_tree"].as_bool().unwrap_or(true);

    match action {
        "launch" => {
            let app = input["app"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ToolError::failed("launch requires `app`"))?;
            let args: Vec<String> = input["args"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();

            let before_ids: Vec<u64> = backend
                .list_windows()
                .unwrap_or_default()
                .into_iter()
                .map(|w| w.id.0)
                .collect();

            state.notify(ComputerEvent::Activity {
                window_id: None,
                window_bounds: None,
                point: None,
                label: format!("Opening {app}"),
            });
            let pid = backend.launch_app(app, &args).map_err(map_error)?;
            let timeout_ms = input["timeout_ms"].as_u64().unwrap_or(5_000).clamp(200, 30_000);
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);

            let stem = std::path::Path::new(app)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(app)
                .to_ascii_lowercase();

            let mut appeared: Option<WindowInfo> = None;
            while Instant::now() < deadline {
                sleep_interruptible(150, state, cancel).map_err(map_error)?;
                let windows = backend.list_windows().unwrap_or_default();
                if let Some(found) = windows
                    .iter()
                    .find(|w| !state.is_host_window(w.id) && pid.is_some_and(|p| w.pid == p))
                    .or_else(|| {
                        windows.iter().find(|w| {
                            !state.is_host_window(w.id)
                                && !before_ids.contains(&w.id.0)
                                && (w.process_name.to_ascii_lowercase().contains(&stem)
                                    || w.title.to_ascii_lowercase().contains(&stem))
                        })
                    })
                    .or_else(|| {
                        // On macOS, `open -a <app>` activates an already-running app's
                        // existing window without creating a new window id.
                        windows.iter().find(|w| {
                            !state.is_host_window(w.id)
                                && w.focused
                                && !w.minimized
                                && (w.process_name.to_ascii_lowercase().contains(&stem)
                                    || w.title.to_ascii_lowercase().contains(&stem))
                        })
                    })
                    .or_else(|| {
                        windows
                            .iter()
                            .find(|w| !state.is_host_window(w.id) && !before_ids.contains(&w.id.0))
                    })
                {
                    state.set_active_window(found.id);
                    appeared = Some(found.clone());
                    break;
                }
            }

            let prefix = match (&appeared, pid) {
                (Some(w), _) => format!(
                    "launched \"{app}\" -> window id={} \"{}\" ({})",
                    w.id.0, w.title, w.process_name
                ),
                (None, Some(p)) => format!(
                    "launched \"{app}\" (pid={p}); no top-level window appeared within {timeout_ms} ms"
                ),
                (None, None) => format!(
                    "launched \"{app}\"; no new top-level window appeared within {timeout_ms} ms"
                ),
            };

            let observe = input["observe"].as_bool().unwrap_or(true);
            if observe {
                if let Some(win) = appeared {
                    return capture_snapshot(
                        state,
                        cancel,
                        vision,
                        home,
                        SnapshotOpts {
                            window: Some(win),
                            monitor: None,
                            all_monitors: false,
                            include_taskbar: false,
                            region: None,
                            include_image,
                            include_tree,
                            query: None,
                            max_nodes: 200,
                            prefix: Some(prefix),
                        },
                    );
                }
            }
            Ok(ToolOutput::new(format!(
                "{prefix}\n{}",
                foreground_line(backend.as_ref())
            )))
        }

        "focus" | "minimize" | "maximize" | "restore" | "close" => {
            let win = resolve_window(backend.as_ref(), input)
                .map_err(map_error)?
                .ok_or_else(|| {
                    ToolError::failed(
                        "specify target window via `window_id`, `window_title`, or `process_name`",
                    )
                })?;
            let wa = match action {
                "focus" => WindowAction::Focus,
                "minimize" => WindowAction::Minimize,
                "maximize" => WindowAction::Maximize,
                "restore" => WindowAction::Restore,
                "close" => WindowAction::Close,
                _ => unreachable!(),
            };
            state.notify(ComputerEvent::Activity {
                window_id: Some(win.id),
                window_bounds: Some(win.bounds),
                point: None,
                label: format!("{action} \"{}\"", win.title),
            });
            if matches!(action, "focus" | "maximize" | "restore") {
                state.set_active_window(win.id);
            }
            backend.window_action(win.id, wa).map_err(map_error)?;
            sleep_interruptible(200, state, cancel).map_err(map_error)?;

            let prefix = format!("{action}d window id={} \"{}\"", win.id.0, win.title);
            let default_observe = matches!(action, "focus" | "maximize" | "restore");
            if input["observe"].as_bool().unwrap_or(default_observe) {
                let refreshed = backend
                    .window_by_id(win.id)
                    .ok()
                    .flatten()
                    .unwrap_or(win);
                return capture_snapshot(
                    state,
                    cancel,
                    vision,
                    home,
                    SnapshotOpts {
                        window: Some(refreshed),
                        monitor: None,
                        all_monitors: false,
                        include_taskbar: false,
                        region: None,
                        include_image,
                        include_tree,
                        query: None,
                        max_nodes: 200,
                        prefix: Some(prefix),
                    },
                );
            }
            Ok(ToolOutput::new(format!(
                "{prefix}\n{}",
                foreground_line(backend.as_ref())
            )))
        }

        "move_resize" => {
            let win = resolve_window(backend.as_ref(), input)
                .map_err(map_error)?
                .ok_or_else(|| {
                    ToolError::failed(
                        "specify target window via `window_id`, `window_title`, or `process_name`",
                    )
                })?;
            let x = input["x"]
                .as_i64()
                .ok_or_else(|| ToolError::failed("move_resize requires `x`"))? as i32;
            let y = input["y"]
                .as_i64()
                .ok_or_else(|| ToolError::failed("move_resize requires `y`"))? as i32;
            let width = input["width"]
                .as_u64()
                .filter(|&w| w > 0)
                .ok_or_else(|| ToolError::failed("move_resize requires positive `width`"))?
                as u32;
            let height = input["height"]
                .as_u64()
                .filter(|&h| h > 0)
                .ok_or_else(|| ToolError::failed("move_resize requires positive `height`"))?
                as u32;
            let rect = Rect {
                x,
                y,
                width,
                height,
            };
            state.notify(ComputerEvent::Activity {
                window_id: Some(win.id),
                window_bounds: Some(rect),
                point: None,
                label: format!("Resizing \"{}\"", win.title),
            });
            state.set_active_window(win.id);
            backend.move_resize_window(win.id, rect).map_err(map_error)?;
            sleep_interruptible(200, state, cancel).map_err(map_error)?;

            let prefix = format!(
                "moved/resized window id={} \"{}\" to ({x},{y} {width}×{height})",
                win.id.0, win.title
            );
            if input["observe"].as_bool().unwrap_or(true) {
                let refreshed = backend
                    .window_by_id(win.id)
                    .ok()
                    .flatten()
                    .unwrap_or(win);
                return capture_snapshot(
                    state,
                    cancel,
                    vision,
                    home,
                    SnapshotOpts {
                        window: Some(refreshed),
                        monitor: None,
                        all_monitors: false,
                        include_taskbar: false,
                        region: None,
                        include_image,
                        include_tree,
                        query: None,
                        max_nodes: 200,
                        prefix: Some(prefix),
                    },
                );
            }
            Ok(ToolOutput::new(format!(
                "{prefix}\n{}",
                foreground_line(backend.as_ref())
            )))
        }

        other => Err(map_error(ComputerError::InvalidInput(format!(
            "unknown ComputerWindow action \"{other}\""
        )))),
    }
}
