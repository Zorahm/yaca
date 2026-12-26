//! `ComputerObserve` — read-only OS desktop inspection: displays, open windows,
//! screenshots with automatic coordinate mapping, accessibility trees, and waits.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{
    capture_snapshot, check_abort, map_error, parse_region, permission_need, resolve_window,
    sleep_interruptible, target_window_note, SnapshotOpts,
};
use crate::computer::state::ComputerState;
use crate::computer::{virtual_screen_bounds, ComputerError, ComputerEvent};
use crate::error::ToolError;
use crate::intent::Intent;
use crate::permission::PermissionNeed;
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};
use crate::workspace::Workspace;

pub struct ComputerObserve {
    state: Arc<ComputerState>,
}

impl ComputerObserve {
    pub fn new(state: Arc<ComputerState>) -> Self {
        ComputerObserve { state }
    }
}

#[async_trait]
impl Tool for ComputerObserve {
    fn name(&self) -> &'static str {
        "ComputerObserve"
    }

    fn description(&self) -> &'static str {
        "Inspect the live OS desktop without modifying it. Actions: `monitors` (list displays, \
         DPI scale and cursor position), `windows` (list visible top-level windows with ids and \
         titles), `snapshot` (capture a screenshot and/or accessibility tree with numbered element \
         refs e1..eN and an observation_id for pixel/ref actions), or `wait` (pause or wait until \
         text appears/disappears in a window's UI tree). Pressing Esc stops waits immediately."
    }

    fn properties(&self) -> Value {
        json!({
            "action": {
                "type": "string",
                "enum": ["monitors", "windows", "snapshot", "wait"],
                "description": "Observation action to perform.",
            },
            "window_id": {
                "type": "integer",
                "description": "Optional target window id from action=\"windows\".",
            },
            "window_title": {
                "type": "string",
                "description": "Optional case-insensitive window title substring to target.",
            },
            "process_name": {
                "type": "string",
                "description": "Optional case-insensitive process name substring (e.g. \"notepad\").",
            },
            "filter": {
                "type": "string",
                "description": "windows: optional case-insensitive filter on title or process name.",
            },
            "monitor": {
                "type": "integer",
                "minimum": 0,
                "description": "snapshot: 0-based display index from action=\"monitors\".",
            },
            "all_monitors": {
                "type": "boolean",
                "description": "snapshot: capture the entire multi-monitor virtual desktop.",
            },
            "include_taskbar": {
                "type": "boolean",
                "description": "snapshot: include the OS taskbar when capturing a window or desktop (default false; taskbar is excluded automatically).",
            },
            "region": {
                "type": "object",
                "description": "snapshot: crop to a physical screen rectangle {x, y, width, height}.",
                "properties": {
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "width": { "type": "integer", "minimum": 1 },
                    "height": { "type": "integer", "minimum": 1 },
                },
                "required": ["x", "y", "width", "height"],
                "additionalProperties": false,
            },
            "include_image": {
                "type": "boolean",
                "description": "snapshot/wait: capture a screenshot image (default true).",
            },
            "include_tree": {
                "type": "boolean",
                "description": "snapshot/wait: inspect the OS accessibility tree (default true).",
            },
            "query": {
                "type": "string",
                "description": "snapshot: keep only accessibility elements matching this text.",
            },
            "max_nodes": {
                "type": "integer",
                "minimum": 1,
                "maximum": 600,
                "description": "snapshot: maximum accessibility elements to return (default 200).",
            },
            "settle_ms": {
                "type": "integer",
                "minimum": 0,
                "maximum": 5000,
                "description": "snapshot: wait this many milliseconds before capturing.",
            },
            "duration_ms": {
                "type": "integer",
                "minimum": 50,
                "maximum": 30000,
                "description": "wait: fixed delay in milliseconds when not waiting for text.",
            },
            "until_text": {
                "type": "string",
                "description": "wait: poll until this text appears in the target window's UI tree.",
            },
            "until_gone": {
                "type": "string",
                "description": "wait: poll until this text disappears from the target window's UI tree.",
            },
            "abort_on": {
                "type": "array",
                "items": { "type": "string" },
                "description": "wait: stop waiting early if any of these texts appear (e.g. \"Error\", \"Failed\").",
            },
            "timeout_ms": {
                "type": "integer",
                "minimum": 100,
                "maximum": 30000,
                "description": "wait: maximum milliseconds to wait for until_text/until_gone (default 10000).",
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
        // Read-only desktop observation is permitted in Plan mode too (still asks permission).
        &[Intent::Plan, Intent::Agent]
    }

    fn target(&self, input: &Value) -> Option<String> {
        let action = input["action"].as_str()?;
        let scope = input["window_title"]
            .as_str()
            .or_else(|| input["process_name"].as_str())
            .or_else(|| input["filter"].as_str())
            .or_else(|| input["until_text"].as_str())
            .or_else(|| input["until_gone"].as_str());
        Some(match scope {
            Some(s) => format!("{action} ({s})"),
            None => action.to_string(),
        })
    }

    fn permission(&self, _ws: &Workspace, input: &Value) -> Option<PermissionNeed> {
        let action = input["action"].as_str()?;
        let target = self.target(input).unwrap_or_else(|| action.to_string());
        let detail = format_observe_detail(action, input);
        let mut need = permission_need(self.name(), target, detail);
        if let Some(win_note) = target_window_note(&self.state, input) {
            need = need.note(win_note);
        }
        Some(need)
    }

    async fn run(&self, ctx: &ToolCtx, input: Value) -> Result<ToolOutput, ToolError> {
        let action = input["action"]
            .as_str()
            .ok_or_else(|| ToolError::failed("missing action"))?
            .to_string();
        let state = self.state.clone();
        let cancel = ctx.cancel.clone();
        let vision = ctx.vision;
        let home = ctx.ws.home().to_path_buf();

        // Run Win32/COM/subprocess inspection off the async runtime.
        let outcome = tokio::task::spawn_blocking(move || {
            run_blocking(&state, &action, &input, &cancel, vision, &home)
        })
        .await
        .map_err(|e| ToolError::failed(format!("computer observe task failed: {e}")))?;

        outcome
    }
}

fn run_blocking(
    state: &ComputerState,
    action: &str,
    input: &Value,
    cancel: &tokio_util::sync::CancellationToken,
    vision: bool,
    home: &std::path::Path,
) -> Result<ToolOutput, ToolError> {
    let backend = state.backend();
    check_abort(state, cancel).map_err(map_error)?;

    match action {
        "monitors" => {
            state.notify(ComputerEvent::Activity {
                window_id: None,
                window_bounds: None,
                point: None,
                label: "Checking displays".into(),
            });
            let monitors = backend.list_monitors().map_err(map_error)?;
            let cursor = backend.cursor_position().ok();
            let mut text = String::new();
            if let Some(vs) = virtual_screen_bounds(&monitors) {
                text.push_str(&format!(
                    "virtual_screen: origin=({},{}) size={}×{}\n",
                    vs.x, vs.y, vs.width, vs.height
                ));
            }
            if let Some(pt) = cursor {
                text.push_str(&format!("cursor: ({}, {})\n", pt.x, pt.y));
            }
            text.push_str(&format!("monitors ({}):\n", monitors.len()));
            for m in &monitors {
                let primary = if m.primary { " [primary]" } else { "" };
                text.push_str(&format!(
                    "- [{}] {} bounds=({},{},{}×{}) work=({},{},{}×{}) scale={}%{}\n",
                    m.index,
                    m.name,
                    m.bounds.x,
                    m.bounds.y,
                    m.bounds.width,
                    m.bounds.height,
                    m.work_area.x,
                    m.work_area.y,
                    m.work_area.width,
                    m.work_area.height,
                    m.scale_percent,
                    primary
                ));
            }
            Ok(ToolOutput::new(text).items(monitors.len() as u32))
        }

        "windows" => {
            state.notify(ComputerEvent::Activity {
                window_id: None,
                window_bounds: None,
                point: None,
                label: "Listing open windows".into(),
            });
            let filter = input["filter"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase);
            let mut windows = backend.list_windows().map_err(map_error)?;
            if let Some(q) = &filter {
                windows.retain(|w| {
                    w.title.to_ascii_lowercase().contains(q)
                        || w.process_name.to_ascii_lowercase().contains(q)
                });
            }
            let mut text = format!("windows ({}):\n", windows.len());
            for w in &windows {
                let mut flags = Vec::new();
                if w.focused {
                    flags.push("focused");
                }
                if w.minimized {
                    flags.push("minimized");
                }
                if w.maximized {
                    flags.push("maximized");
                }
                let flag_str = if flags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", flags.join(", "))
                };
                text.push_str(&format!(
                    "- id={} \"{}\" ({}, pid={}) rect=({},{},{}×{}){}\n",
                    w.id.0,
                    w.title,
                    w.process_name,
                    w.pid,
                    w.bounds.x,
                    w.bounds.y,
                    w.bounds.width,
                    w.bounds.height,
                    flag_str
                ));
            }
            Ok(ToolOutput::new(text).items(windows.len() as u32))
        }

        "snapshot" => {
            let settle_ms = input["settle_ms"].as_u64().unwrap_or(0).min(5_000);
            if settle_ms > 0 {
                sleep_interruptible(settle_ms, state, cancel).map_err(map_error)?;
            }
            let window = resolve_window(backend.as_ref(), input).map_err(map_error)?;
            let monitor = input["monitor"].as_u64().map(|n| n as usize);
            let all_monitors = input["all_monitors"].as_bool().unwrap_or(false);
            let include_taskbar = input["include_taskbar"].as_bool().unwrap_or(false);
            let region = parse_region(&input["region"]).map_err(map_error)?;
            let include_image = input["include_image"].as_bool().unwrap_or(true);
            let include_tree = input["include_tree"].as_bool().unwrap_or(true);
            let query = input["query"].as_str();
            let max_nodes = input["max_nodes"].as_u64().unwrap_or(200).clamp(1, 600) as usize;

            capture_snapshot(
                state,
                cancel,
                vision,
                home,
                SnapshotOpts {
                    window,
                    monitor,
                    all_monitors,
                    include_taskbar,
                    region,
                    include_image,
                    include_tree,
                    query,
                    max_nodes,
                    prefix: None,
                },
            )
        }

        "wait" => {
            let until_text = input["until_text"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let until_gone = input["until_gone"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let abort_on: Vec<String> = input["abort_on"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let window = resolve_window(backend.as_ref(), input).map_err(map_error)?;
            state.notify(ComputerEvent::Activity {
                window_id: window.as_ref().map(|w| w.id),
                window_bounds: window.as_ref().map(|w| w.bounds),
                point: None,
                label: until_text
                    .map(|t| format!("Waiting for \"{t}\""))
                    .or_else(|| until_gone.map(|t| format!("Waiting for \"{t}\" to close")))
                    .unwrap_or_else(|| "Waiting".into()),
            });
            let include_image = input["include_image"].as_bool().unwrap_or(true);
            let include_tree = input["include_tree"].as_bool().unwrap_or(true);
            let max_nodes = input["max_nodes"].as_u64().unwrap_or(200).clamp(1, 600) as usize;

            let prefix = if until_text.is_none() && until_gone.is_none() {
                let duration_ms = input["duration_ms"].as_u64().unwrap_or(1_000).clamp(50, 30_000);
                sleep_interruptible(duration_ms, state, cancel).map_err(map_error)?;
                format!("waited {duration_ms} ms")
            } else {
                let timeout_ms = input["timeout_ms"].as_u64().unwrap_or(10_000).clamp(100, 30_000);
                let start = Instant::now();
                let deadline = start + Duration::from_millis(timeout_ms);
                // Exclude Yaca's own foreground window when no explicit window was specified.
                let target_window = window.as_ref().cloned().or_else(|| {
                    let fg = backend.foreground_window().ok().flatten();
                    super::resolve_implicit_target_window(backend.as_ref(), state, fg.as_ref())
                });
                let target_id = target_window.as_ref().map(|w| w.id);
                let wanted = until_text.map(str::to_ascii_lowercase);
                let gone = until_gone.map(str::to_ascii_lowercase);
                let mut saw_tree = false;

                loop {
                    check_abort(state, cancel).map_err(map_error)?;
                    // Skip polling when there is no non-host window and foreground is Yaca itself.
                    let nodes = if target_id.is_none()
                        && backend
                            .foreground_window()
                            .ok()
                            .flatten()
                            .is_some_and(|w| state.is_host_window(w.id))
                    {
                        Vec::new()
                    } else {
                        match backend.accessibility_tree(target_id, None, 400) {
                            Ok(list) => {
                                if !list.is_empty() {
                                    saw_tree = true;
                                }
                                list
                            }
                            Err(err) => {
                                // Only interpret a vanishing target window as "gone" when we
                                // previously observed a tree and are solely waiting for disappearance.
                                if matches!(err, ComputerError::NotFound(_))
                                    && gone.is_some()
                                    && wanted.is_none()
                                    && saw_tree
                                {
                                    break format!(
                                        "\"{}\" disappeared after {} ms",
                                        until_gone.unwrap_or_default(),
                                        start.elapsed().as_millis()
                                    );
                                }
                                return Err(map_error(err));
                            }
                        }
                    };
                    let contains = |needle: &str| {
                        nodes.iter().any(|n| {
                            n.name.to_ascii_lowercase().contains(needle)
                                || n.value
                                    .as_deref()
                                    .is_some_and(|v| v.to_ascii_lowercase().contains(needle))
                        })
                    };

                    if let Some(aborted) = abort_on.iter().find(|needle| contains(needle)) {
                        return Err(ToolError::failed(format!(
                            "wait aborted: observed \"{aborted}\" after {} ms",
                            start.elapsed().as_millis()
                        )));
                    }
                    let text_ok = wanted.as_ref().is_none_or(|w| contains(w));
                    let gone_ok = gone.as_ref().is_none_or(|g| saw_tree && !contains(g));
                    if text_ok && gone_ok {
                        break match (until_text, until_gone) {
                            (Some(t), Some(g)) => format!(
                                "observed \"{t}\" and \"{g}\" disappeared after {} ms",
                                start.elapsed().as_millis()
                            ),
                            (Some(t), None) => format!(
                                "observed \"{t}\" after {} ms",
                                start.elapsed().as_millis()
                            ),
                            (None, Some(g)) => format!(
                                "\"{g}\" disappeared after {} ms",
                                start.elapsed().as_millis()
                            ),
                            (None, None) => unreachable!(),
                        };
                    }
                    if Instant::now() >= deadline {
                        let cond = match (until_text, until_gone) {
                            (Some(t), Some(g)) => format!("until_text \"{t}\" and until_gone \"{g}\""),
                            (Some(t), None) => format!("until_text \"{t}\""),
                            (None, Some(g)) if !saw_tree => {
                                return Err(ToolError::failed(format!(
                                    "timed out after {timeout_ms} ms waiting for until_gone \"{g}\" (no accessible UI elements observed)"
                                )));
                            }
                            (None, Some(g)) => format!("until_gone \"{g}\""),
                            (None, None) => String::new(),
                        };
                        return Err(ToolError::failed(format!(
                            "timed out after {timeout_ms} ms waiting for {cond}"
                        )));
                    }
                    sleep_interruptible(200, state, cancel).map_err(map_error)?;
                }
            };

            capture_snapshot(
                state,
                cancel,
                vision,
                home,
                SnapshotOpts {
                    window,
                    monitor: None,
                    all_monitors: false,
                    include_taskbar: false,
                    region: None,
                    include_image,
                    include_tree,
                    query: None,
                    max_nodes,
                    prefix: Some(prefix),
                },
            )
        }

        other => Err(map_error(ComputerError::InvalidInput(format!(
            "unknown ComputerObserve action \"{other}\""
        )))),
    }
}

fn format_observe_detail(action: &str, input: &Value) -> String {
    let mut parts = vec![format!("ComputerObserve: {action}")];
    if let Some(id) = input["window_id"].as_u64() {
        parts.push(format!("window_id={id}"));
    }
    if let Some(title) = input["window_title"].as_str() {
        parts.push(format!("window_title=\"{title}\""));
    }
    if let Some(proc_name) = input["process_name"].as_str() {
        parts.push(format!("process=\"{proc_name}\""));
    }
    if let Some(m) = input["monitor"].as_u64() {
        parts.push(format!("monitor={m}"));
    }
    if input["all_monitors"].as_bool() == Some(true) {
        parts.push("all_monitors=true".into());
    }
    if let Some(t) = input["until_text"].as_str() {
        parts.push(format!("until_text=\"{t}\""));
    }
    if let Some(t) = input["until_gone"].as_str() {
        parts.push(format!("until_gone=\"{t}\""));
    }
    parts.join(" · ")
}
