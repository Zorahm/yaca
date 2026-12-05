//! `ComputerAct` — mouse and keyboard emulation on the live OS desktop.
//!
//! Targets can be semantic accessibility refs (`ref: "e12"`), element name/role,
//! or screenshot pixel coordinates (`x`, `y`) mapped automatically from the
//! referenced `observation_id` to physical virtual-screen pixels. Supports
//! bounded multi-step `batch` execution (up to 10 steps) and hardware `Esc`
//! emergency stop with automatic release of any held buttons or modifier keys.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{
    active_window_note, capture_snapshot, check_abort, ensure_target_ready, foreground_line,
    is_aborted, map_error, permission_need, sleep_interruptible, SnapshotOpts,
};
use crate::computer::keys::{parse_chord, parse_modifier, parse_single_key, Key, KeyChord, Modifier};
use crate::computer::state::{ComputerState, StoredElement};
use crate::computer::{ComputerError, ComputerEvent, MouseButton, Point, Rect, TypeMethod, WindowId};
use crate::error::ToolError;
use crate::intent::Intent;
use crate::permission::PermissionNeed;
use crate::tool::{Narration, Tool, ToolCtx, ToolOutput};
use crate::workspace::Workspace;

const MAX_BATCH_STEPS: usize = 10;
const MAX_DRAG_POINTS: usize = 400;

pub struct ComputerAct {
    state: Arc<ComputerState>,
}

impl ComputerAct {
    pub fn new(state: Arc<ComputerState>) -> Self {
        ComputerAct { state }
    }
}

#[async_trait]
impl Tool for ComputerAct {
    fn name(&self) -> &'static str {
        "ComputerAct"
    }

    fn description(&self) -> &'static str {
        "Perform real OS mouse and keyboard input on the desktop. Actions: `click`, \
         `double_click`, `right_click`, `middle_click`, `move`, `mouse_down`, `mouse_up`, \
         `drag` (from/to or multi-point curve), `scroll`, `type`, `set_value`, `key`, \
         `key_down`, `key_up`, `wait`, or `batch` (up to 10 sequential steps in one call). \
         Aim by `ref` (e.g. \"e12\") or `name` (+ optional `role`) from an observation's UI tree, \
         or by pixel `x`/`y` from the screenshot of `observation_id` (mapped automatically to \
         physical screen coordinates). By default returns a fresh observation after settling. \
         Pressing physical Esc immediately aborts and releases held keys/buttons."
    }

    fn properties(&self) -> Value {
        json!({
            "action": {
                "type": "string",
                "enum": [
                    "click", "double_click", "right_click", "middle_click",
                    "move", "mouse_down", "mouse_up", "drag", "scroll",
                    "type", "set_value", "key", "key_down", "key_up",
                    "wait", "batch"
                ],
                "description": "Input action to execute.",
            },
            "observation_id": {
                "type": "string",
                "description": "Observation id from ComputerObserve (defaults to the latest observation).",
            },
            "ref": {
                "type": "string",
                "description": "Element ref from the observation's accessibility tree (e.g. \"e5\").",
            },
            "name": {
                "type": "string",
                "description": "Match an accessibility element by name when `ref` is omitted.",
            },
            "role": {
                "type": "string",
                "description": "Optional accessibility role filter paired with `name` (e.g. \"Button\", \"Edit\").",
            },
            "physical": {
                "type": "boolean",
                "description": "click: force a real mouse click instead of native accessibility invoke.",
            },
            "x": {
                "type": "number",
                "description": "Pixel x coordinate in the observation's screenshot space.",
            },
            "y": {
                "type": "number",
                "description": "Pixel y coordinate in the observation's screenshot space.",
            },
            "raw_screen_coords": {
                "type": "boolean",
                "description": "Treat x/y/points as physical virtual-screen pixels instead of screenshot pixels.",
            },
            "button": {
                "type": "string",
                "enum": ["left", "right", "middle"],
                "description": "Mouse button (default \"left\").",
            },
            "clicks": {
                "type": "integer",
                "minimum": 1,
                "maximum": 3,
                "description": "click: number of clicks (1..3).",
            },
            "modifiers": {
                "type": "array",
                "items": { "type": "string" },
                "description": "click: modifier keys held during the click (e.g. [\"Ctrl\"], [\"Shift\"]).",
            },
            "from_x": { "type": "number", "description": "drag: start x in screenshot pixels." },
            "from_y": { "type": "number", "description": "drag: start y in screenshot pixels." },
            "to_x": { "type": "number", "description": "drag: end x in screenshot pixels." },
            "to_y": { "type": "number", "description": "drag: end y in screenshot pixels." },
            "points": {
                "type": "array",
                "items": {
                    "type": "array",
                    "items": { "type": "number" },
                    "minItems": 2,
                    "maxItems": 2,
                },
                "description": "drag: 2..400 [x, y] waypoints for a continuous curve stroke.",
            },
            "dx": {
                "type": "integer",
                "description": "scroll: horizontal wheel notches (positive scrolls right).",
            },
            "dy": {
                "type": "integer",
                "description": "scroll: vertical wheel notches (positive scrolls down, negative scrolls up; default 3).",
            },
            "text": {
                "type": "string",
                "description": "type/set_value: Unicode text to enter.",
            },
            "method": {
                "type": "string",
                "enum": ["unicode", "clipboard"],
                "description": "type: \"unicode\" keystrokes (default) or \"clipboard\" paste for long/multiline text.",
            },
            "clear": {
                "type": "boolean",
                "description": "type: select all (Ctrl+A) and clear existing field content first.",
            },
            "submit": {
                "type": "boolean",
                "description": "type/set_value: press Enter afterwards.",
            },
            "keys": {
                "type": "string",
                "description": "key/key_down/key_up: key or chord such as \"Enter\", \"Escape\", \"Ctrl+s\", \"Alt+F4\", \"Win+r\".",
            },
            "repeat": {
                "type": "integer",
                "minimum": 1,
                "maximum": 50,
                "description": "key: repeat count (default 1).",
            },
            "duration_ms": {
                "type": "integer",
                "minimum": 50,
                "maximum": 10000,
                "description": "wait: pause in milliseconds.",
            },
            "steps": {
                "type": "array",
                "description": "batch: ordered array of 1..10 action objects using the same fields as single actions.",
                "items": { "type": "object" },
            },
            "step_delay_ms": {
                "type": "integer",
                "minimum": 0,
                "maximum": 2000,
                "description": "batch: delay between steps in milliseconds (default 80).",
            },
            "observe": {
                "type": "boolean",
                "description": "Capture a fresh observation after the action finishes (default true).",
            },
            "include_image": {
                "type": "boolean",
                "description": "When observe=true, include a screenshot image (default true for vision models).",
            },
            "include_tree": {
                "type": "boolean",
                "description": "When observe=true, include the accessibility tree (default true).",
            },
            "settle_ms": {
                "type": "integer",
                "minimum": 0,
                "maximum": 5000,
                "description": "Milliseconds to wait for the UI to settle before capturing the post-action observation (default 250).",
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
        // Mutating OS input is never offered in Plan mode.
        &[Intent::Agent]
    }

    fn target(&self, input: &Value) -> Option<String> {
        let action = input["action"].as_str()?;
        Some(summarize_action(action, input))
    }

    fn permission(&self, _ws: &Workspace, input: &Value) -> Option<PermissionNeed> {
        let action = input["action"].as_str()?;
        let target = summarize_action_with_state(&self.state, action, input);
        let detail = format_act_detail(&self.state, action, input);
        let mut need = permission_need(self.name(), target, detail);
        if let Some(win_note) = active_window_note(&self.state) {
            need = need.note(win_note);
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
            .map_err(|e| ToolError::failed(format!("computer act task failed: {e}")))?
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
    let action = input["action"]
        .as_str()
        .ok_or_else(|| ToolError::failed("missing action"))?;

    let obs_id = input["observation_id"].as_str();
    let raw_screen = input["raw_screen_coords"].as_bool().unwrap_or(false);

    let exec_result = if action == "batch" {
        run_batch(state, input, obs_id, raw_screen, cancel)
    } else {
        execute_single(state, action, input, obs_id, raw_screen, cancel)
    };

    let summary = match exec_result {
        Ok(msg) => msg,
        Err(err) => {
            // Never leave a mouse button or modifier key stuck down after abort/failure.
            state.release_held_inputs();
            return Err(map_error(err));
        }
    };

    let observe = input["observe"].as_bool().unwrap_or(true);
    if !observe {
        let text = format!("{summary}\n{}", foreground_line(backend.as_ref()));
        return Ok(ToolOutput::new(text));
    }

    let settle_ms = input["settle_ms"].as_u64().unwrap_or(250).min(5_000);
    if settle_ms > 0 {
        if let Err(err) = sleep_interruptible(settle_ms, state, cancel) {
            state.release_held_inputs();
            return Err(map_error(err));
        }
    }

    let include_image = input["include_image"].as_bool().unwrap_or(vision);
    let include_tree = input["include_tree"].as_bool().unwrap_or(true);
    capture_snapshot(
        state,
        cancel,
        vision,
        home,
        SnapshotOpts {
            window: None,
            monitor: None,
            all_monitors: false,
            include_taskbar: false,
            region: None,
            include_image,
            include_tree,
            query: None,
            max_nodes: 200,
            prefix: Some(summary),
        },
    )
}

fn run_batch(
    state: &ComputerState,
    input: &Value,
    default_obs_id: Option<&str>,
    default_raw_screen: bool,
    cancel: &CancellationToken,
) -> Result<String, ComputerError> {
    let steps = input["steps"]
        .as_array()
        .ok_or_else(|| ComputerError::InvalidInput("batch requires a `steps` array".into()))?;
    if steps.is_empty() {
        return Err(ComputerError::InvalidInput(
            "batch `steps` array cannot be empty".into(),
        ));
    }
    if steps.len() > MAX_BATCH_STEPS {
        return Err(ComputerError::InvalidInput(format!(
            "batch supports at most {MAX_BATCH_STEPS} steps (got {})",
            steps.len()
        )));
    }
    let delay_ms = input["step_delay_ms"].as_u64().unwrap_or(80).min(2_000);
    let mut notes = Vec::with_capacity(steps.len());

    for (idx, step) in steps.iter().enumerate() {
        check_abort(state, cancel)?;
        let step_action = step["action"].as_str().ok_or_else(|| {
            ComputerError::InvalidInput(format!("batch step {} is missing `action`", idx + 1))
        })?;
        if step_action == "batch" {
            return Err(ComputerError::InvalidInput(
                "nested batch actions are not allowed".into(),
            ));
        }
        let step_obs = step["observation_id"].as_str().or(default_obs_id);
        let step_raw = step["raw_screen_coords"]
            .as_bool()
            .unwrap_or(default_raw_screen);
        let note = execute_single(state, step_action, step, step_obs, step_raw, cancel)
            .map_err(|err| match err {
                ComputerError::Escaped => ComputerError::Escaped,
                other => ComputerError::Failed(format!("step {} ({step_action}): {other}", idx + 1)),
            })?;
        notes.push(format!("{}. {note}", idx + 1));
        if idx + 1 < steps.len() && delay_ms > 0 {
            sleep_interruptible(delay_ms, state, cancel)?;
        }
    }

    Ok(format!("batch completed ({} steps):\n{}", notes.len(), notes.join("\n")))
}

enum ResolvedTarget {
    Element {
        target_window: Option<WindowId>,
        target_bounds: Option<Rect>,
        element: Box<StoredElement>,
    },
    ScreenPoint {
        target_window: Option<WindowId>,
        target_bounds: Option<Rect>,
        point: Point,
    },
}

impl ResolvedTarget {
    fn base_point(&self) -> Point {
        match self {
            ResolvedTarget::Element { element, .. } => element.screen_bounds.center(),
            ResolvedTarget::ScreenPoint { point, .. } => *point,
        }
    }

    fn window_hint(&self) -> (Option<WindowId>, Option<Rect>, bool) {
        match self {
            ResolvedTarget::Element {
                target_window,
                target_bounds,
                ..
            } => (*target_window, *target_bounds, true),
            ResolvedTarget::ScreenPoint {
                target_window,
                target_bounds,
                ..
            } => (*target_window, *target_bounds, false),
        }
    }
}

fn shift_point(pt: Point, delta: (i32, i32)) -> Point {
    Point {
        x: pt.x.saturating_add(delta.0),
        y: pt.y.saturating_add(delta.1),
    }
}

fn execute_single(
    state: &ComputerState,
    action: &str,
    input: &Value,
    obs_id: Option<&str>,
    raw_screen: bool,
    cancel: &CancellationToken,
) -> Result<String, ComputerError> {
    let backend = state.backend();
    check_abort(state, cancel)?;
    let abort = || is_aborted(state, cancel);
    let fg_now = backend
        .foreground_window()
        .ok()
        .flatten()
        .filter(|w| !state.is_host_window(w.id));
    let fg_id = fg_now.as_ref().map(|w| w.id).or_else(|| state.active_window());
    let fg_bounds = fg_now.as_ref().map(|w| w.bounds);

    match action {
        "click" | "double_click" | "right_click" | "middle_click" => {
            let (button, clicks) = match action {
                "double_click" => (MouseButton::Left, 2u8),
                "right_click" => (MouseButton::Right, 1u8),
                "middle_click" => (MouseButton::Middle, 1u8),
                _ => {
                    let b = input["button"]
                        .as_str()
                        .map(|s| {
                            MouseButton::parse(s).ok_or_else(|| {
                                ComputerError::InvalidInput(format!("unknown mouse button \"{s}\""))
                            })
                        })
                        .transpose()?
                        .unwrap_or(MouseButton::Left);
                    let c = input["clicks"].as_u64().unwrap_or(1).clamp(1, 3) as u8;
                    (b, c)
                }
            };
            let modifiers = parse_modifiers(&input["modifiers"])?;
            let physical = input["physical"].as_bool().unwrap_or(false);
            let target = resolve_target(state, input, obs_id, raw_screen)?;

            match target {
                ResolvedTarget::Element {
                    target_window,
                    target_bounds,
                    element,
                } => {
                    let base_pt = element.screen_bounds.center();
                    let label = if element.node.name.is_empty() {
                        format!("Clicking {}", element.node.element_ref)
                    } else {
                        format!("Clicking \"{}\"", element.node.name)
                    };
                    if !physical
                        && button == MouseButton::Left
                        && clicks == 1
                        && modifiers.is_empty()
                    {
                        if let Some(win_id) = target_window {
                            let ready = ensure_target_ready(
                                state,
                                Some(win_id),
                                target_bounds,
                                None,
                                true,
                                cancel,
                            )?;
                            let pt = shift_point(base_pt, ready.delta);
                            state.notify(ComputerEvent::Activity {
                                window_id: ready.window_id.or(Some(win_id)),
                                window_bounds: ready.window_bounds.or(fg_bounds),
                                point: Some(pt),
                                label: label.clone(),
                            });
                            if backend.invoke_element(win_id, &element.node)? {
                                state.notify(ComputerEvent::BeforeInput {
                                    point: Some(pt),
                                    click: true,
                                });
                                return Ok(format!(
                                    "invoked {} [{}] \"{}\"",
                                    element.node.element_ref, element.node.role, element.node.name
                                ));
                            }
                        }
                    }
                    let ready = ensure_target_ready(
                        state,
                        target_window,
                        target_bounds,
                        Some(base_pt),
                        true,
                        cancel,
                    )?;
                    let pt = shift_point(base_pt, ready.delta);
                    state.notify(ComputerEvent::Activity {
                        window_id: ready.window_id.or(target_window).or(fg_id),
                        window_bounds: ready.window_bounds.or(fg_bounds),
                        point: Some(pt),
                        label,
                    });
                    state.notify(ComputerEvent::BeforeInput {
                        point: Some(pt),
                        click: true,
                    });
                    backend.mouse_click(pt.x, pt.y, button, clicks, &modifiers)?;
                    Ok(format!(
                        "{action} {} [{}] \"{}\" at screen ({}, {})",
                        element.node.element_ref, element.node.role, element.node.name, pt.x, pt.y
                    ))
                }
                ResolvedTarget::ScreenPoint {
                    target_window,
                    target_bounds,
                    point: base_pt,
                } => {
                    let ready = ensure_target_ready(
                        state,
                        target_window,
                        target_bounds,
                        Some(base_pt),
                        false,
                        cancel,
                    )?;
                    let pt = shift_point(base_pt, ready.delta);
                    state.notify(ComputerEvent::Activity {
                        window_id: ready.window_id.or(fg_id),
                        window_bounds: ready.window_bounds.or(fg_bounds),
                        point: Some(pt),
                        label: format!("Clicking ({}, {})", pt.x, pt.y),
                    });
                    state.notify(ComputerEvent::BeforeInput {
                        point: Some(pt),
                        click: true,
                    });
                    backend.mouse_click(pt.x, pt.y, button, clicks, &modifiers)?;
                    Ok(format!(
                        "{action} ({} ×{clicks}) at screen ({}, {})",
                        button.name(),
                        pt.x,
                        pt.y
                    ))
                }
            }
        }

        "move" => {
            let target = resolve_target(state, input, obs_id, raw_screen)?;
            let (tw, tb, is_el) = target.window_hint();
            let base_pt = target.base_point();
            let ready = ensure_target_ready(state, tw, tb, Some(base_pt), is_el, cancel)?;
            let pt = shift_point(base_pt, ready.delta);
            state.notify(ComputerEvent::Activity {
                window_id: ready.window_id.or(fg_id),
                window_bounds: ready.window_bounds.or(fg_bounds),
                point: Some(pt),
                label: "Moving pointer".into(),
            });
            state.notify(ComputerEvent::BeforeInput {
                point: Some(pt),
                click: false,
            });
            backend.move_mouse(pt.x, pt.y)?;
            Ok(format!("moved cursor to screen ({}, {})", pt.x, pt.y))
        }

        "mouse_down" => {
            let mut pt_opt = None;
            let mut active_id = fg_id;
            let mut active_bounds = fg_bounds;
            if has_target_fields(input) {
                let target = resolve_target(state, input, obs_id, raw_screen)?;
                let (tw, tb, is_el) = target.window_hint();
                let base_pt = target.base_point();
                let ready = ensure_target_ready(state, tw, tb, Some(base_pt), is_el, cancel)?;
                let pt = shift_point(base_pt, ready.delta);
                active_id = ready.window_id.or(active_id);
                active_bounds = ready.window_bounds.or(active_bounds);
                pt_opt = Some(pt);
                state.notify(ComputerEvent::BeforeInput {
                    point: Some(pt),
                    click: true,
                });
                backend.move_mouse(pt.x, pt.y)?;
            }
            let button = parse_button(input)?;
            state.notify(ComputerEvent::Activity {
                window_id: active_id,
                window_bounds: active_bounds,
                point: pt_opt,
                label: format!("Holding {} button", button.name()),
            });
            backend.mouse_down(button)?;
            state.note_button_down(button);
            Ok(format!("pressed {} mouse button down", button.name()))
        }

        "mouse_up" => {
            let button = parse_button(input)?;
            backend.mouse_up(button)?;
            state.note_button_up(button);
            Ok(format!("released {} mouse button", button.name()))
        }

        "drag" => {
            let button = parse_button(input)?;
            let mut points = resolve_drag_points(state, input, obs_id, raw_screen)?;
            let (obs_win, obs_bounds) = state
                .observation(obs_id)
                .ok()
                .map(|o| (o.target_window, o.target_window_bounds))
                .unwrap_or((None, None));
            let ready = ensure_target_ready(
                state,
                obs_win,
                obs_bounds,
                Some(points[0]),
                false,
                cancel,
            )?;
            if ready.delta != (0, 0) {
                for p in &mut points {
                    *p = shift_point(*p, ready.delta);
                }
            }
            let first = points[0];
            let last = points[points.len() - 1];
            state.notify(ComputerEvent::Activity {
                window_id: ready.window_id.or(fg_id),
                window_bounds: ready.window_bounds.or(fg_bounds),
                point: Some(first),
                label: "Dragging".into(),
            });
            state.notify(ComputerEvent::BeforeInput {
                point: Some(first),
                click: true,
            });
            backend.mouse_drag(&points, button, &abort)?;
            Ok(format!(
                "dragged {} button across {} points from ({}, {}) to ({}, {})",
                button.name(),
                points.len(),
                first.x,
                first.y,
                last.x,
                last.y
            ))
        }

        "scroll" => {
            let (pos, active_id, active_bounds) = if has_target_fields(input) {
                let target = resolve_target(state, input, obs_id, raw_screen)?;
                let (tw, tb, is_el) = target.window_hint();
                let base_pt = target.base_point();
                let ready = ensure_target_ready(state, tw, tb, Some(base_pt), is_el, cancel)?;
                (
                    Some(shift_point(base_pt, ready.delta)),
                    ready.window_id.or(fg_id),
                    ready.window_bounds.or(fg_bounds),
                )
            } else {
                let ready = ensure_target_ready(state, None, None, None, false, cancel)?;
                let bounds = ready.window_bounds.or(fg_bounds);
                // If the cursor is sitting outside the target window (for example
                // on a second monitor where Yaca's chat window lives), move it to
                // the target window center so scrolling lands inside the target app.
                let fallback_pos = bounds.and_then(|b| {
                    let cur = backend.cursor_position().ok()?;
                    if b.contains_point(cur) {
                        None
                    } else {
                        Some(b.center())
                    }
                });
                (fallback_pos, ready.window_id.or(fg_id), bounds)
            };
            let dx = input["dx"].as_i64().unwrap_or(0).clamp(-50, 50) as i32;
            let dy = input["dy"]
                .as_i64()
                .unwrap_or(if dx == 0 { 3 } else { 0 })
                .clamp(-50, 50) as i32;
            state.notify(ComputerEvent::Activity {
                window_id: active_id,
                window_bounds: active_bounds,
                point: pos,
                label: if dy > 0 {
                    "Scrolling down".into()
                } else if dy < 0 {
                    "Scrolling up".into()
                } else {
                    "Scrolling".into()
                },
            });
            if let Some(pt) = pos {
                state.notify(ComputerEvent::BeforeInput {
                    point: Some(pt),
                    click: false,
                });
            }
            backend.mouse_scroll(pos.map(|p| p.x), pos.map(|p| p.y), dx, dy)?;
            Ok(format!("scrolled dx={dx}, dy={dy}"))
        }

        "type" => {
            let text = input["text"]
                .as_str()
                .ok_or_else(|| ComputerError::InvalidInput("type requires `text`".into()))?;
            let method = input["method"]
                .as_str()
                .map(|m| {
                    TypeMethod::parse(m).ok_or_else(|| {
                        ComputerError::InvalidInput(format!(
                            "unknown type method \"{m}\" (use \"unicode\" or \"clipboard\")"
                        ))
                    })
                })
                .transpose()?
                .unwrap_or(TypeMethod::Unicode);

            let (target_pt, active_id, active_bounds) = if has_target_fields(input) {
                let target = resolve_target(state, input, obs_id, raw_screen)?;
                let (tw, tb, is_el) = target.window_hint();
                let base_pt = target.base_point();
                let ready = ensure_target_ready(state, tw, tb, Some(base_pt), is_el, cancel)?;
                let pt = shift_point(base_pt, ready.delta);
                state.notify(ComputerEvent::BeforeInput {
                    point: Some(pt),
                    click: true,
                });
                backend.mouse_click(pt.x, pt.y, MouseButton::Left, 1, &[])?;
                sleep_interruptible(40, state, cancel)?;
                (
                    Some(pt),
                    ready.window_id.or(fg_id),
                    ready.window_bounds.or(fg_bounds),
                )
            } else {
                let ready = ensure_target_ready(state, None, None, None, false, cancel)?;
                (
                    None,
                    ready.window_id.or(fg_id),
                    ready.window_bounds.or(fg_bounds),
                )
            };

            state.notify(ComputerEvent::Activity {
                window_id: active_id,
                window_bounds: active_bounds,
                point: target_pt,
                label: "Typing text".into(),
            });

            if input["clear"].as_bool().unwrap_or(false) {
                let select_all = KeyChord {
                    modifiers: vec![Modifier::Ctrl],
                    key: Key::Char('a'),
                };
                backend.key_chord(&select_all, 1, &abort)?;
                sleep_interruptible(25, state, cancel)?;
                let bs = KeyChord {
                    modifiers: vec![],
                    key: Key::Backspace,
                };
                backend.key_chord(&bs, 1, &abort)?;
                sleep_interruptible(25, state, cancel)?;
            }

            backend.type_text(text, method, &abort)?;

            if input["submit"].as_bool().unwrap_or(false) {
                sleep_interruptible(25, state, cancel)?;
                let enter = KeyChord {
                    modifiers: vec![],
                    key: Key::Enter,
                };
                backend.key_chord(&enter, 1, &abort)?;
            }

            Ok(format!("typed {} chars", text.chars().count()))
        }

        "set_value" => {
            let text = input["text"]
                .as_str()
                .ok_or_else(|| ComputerError::InvalidInput("set_value requires `text`".into()))?;
            let target = resolve_target(state, input, obs_id, raw_screen)?;
            let mut used_native = false;
            let label = match target {
                ResolvedTarget::Element {
                    target_window,
                    target_bounds,
                    element,
                } => {
                    let base_pt = element.screen_bounds.center();
                    let ready = ensure_target_ready(
                        state,
                        target_window,
                        target_bounds,
                        Some(base_pt),
                        true,
                        cancel,
                    )?;
                    let pt = shift_point(base_pt, ready.delta);
                    state.notify(ComputerEvent::Activity {
                        window_id: ready.window_id.or(target_window).or(fg_id),
                        window_bounds: ready.window_bounds.or(fg_bounds),
                        point: Some(pt),
                        label: if element.node.name.is_empty() {
                            "Entering text".into()
                        } else {
                            format!("Filling \"{}\"", element.node.name)
                        },
                    });
                    if let Some(win_id) = target_window {
                        used_native = backend.set_element_value(win_id, &element.node, text)?;
                    }
                    if !used_native {
                        state.notify(ComputerEvent::BeforeInput {
                            point: Some(pt),
                            click: true,
                        });
                        backend.mouse_click(pt.x, pt.y, MouseButton::Left, 1, &[])?;
                        sleep_interruptible(40, state, cancel)?;
                        clear_and_type(state, text, &abort, cancel)?;
                    }
                    format!(
                        "{} [{}] \"{}\"",
                        element.node.element_ref, element.node.role, element.node.name
                    )
                }
                ResolvedTarget::ScreenPoint {
                    target_window,
                    target_bounds,
                    point: base_pt,
                } => {
                    let ready = ensure_target_ready(
                        state,
                        target_window,
                        target_bounds,
                        Some(base_pt),
                        false,
                        cancel,
                    )?;
                    let pt = shift_point(base_pt, ready.delta);
                    state.notify(ComputerEvent::Activity {
                        window_id: ready.window_id.or(fg_id),
                        window_bounds: ready.window_bounds.or(fg_bounds),
                        point: Some(pt),
                        label: "Entering text".into(),
                    });
                    state.notify(ComputerEvent::BeforeInput {
                        point: Some(pt),
                        click: true,
                    });
                    backend.mouse_click(pt.x, pt.y, MouseButton::Left, 1, &[])?;
                    sleep_interruptible(40, state, cancel)?;
                    clear_and_type(state, text, &abort, cancel)?;
                    format!("screen ({}, {})", pt.x, pt.y)
                }
            };
            if input["submit"].as_bool().unwrap_or(false) {
                sleep_interruptible(25, state, cancel)?;
                let enter = KeyChord {
                    modifiers: vec![],
                    key: Key::Enter,
                };
                backend.key_chord(&enter, 1, &abort)?;
            }
            let via = if used_native {
                "via accessibility ValuePattern"
            } else {
                "via click+clear+type"
            };
            Ok(format!(
                "set value ({} chars) on {label} {via}",
                text.chars().count()
            ))
        }

        "key" => {
            let raw = input["keys"]
                .as_str()
                .ok_or_else(|| ComputerError::InvalidInput("key requires `keys`".into()))?;
            let chord = parse_chord(raw).map_err(ComputerError::InvalidInput)?;
            let repeat = input["repeat"].as_u64().unwrap_or(1).clamp(1, 50) as u8;
            let (target_pt, active_id, active_bounds) = if has_target_fields(input) {
                let target = resolve_target(state, input, obs_id, raw_screen)?;
                let (tw, tb, is_el) = target.window_hint();
                let base_pt = target.base_point();
                let ready = ensure_target_ready(state, tw, tb, Some(base_pt), is_el, cancel)?;
                let pt = shift_point(base_pt, ready.delta);
                state.notify(ComputerEvent::BeforeInput {
                    point: Some(pt),
                    click: true,
                });
                backend.mouse_click(pt.x, pt.y, MouseButton::Left, 1, &[])?;
                sleep_interruptible(30, state, cancel)?;
                (
                    Some(pt),
                    ready.window_id.or(fg_id),
                    ready.window_bounds.or(fg_bounds),
                )
            } else {
                let ready = ensure_target_ready(state, None, None, None, false, cancel)?;
                (
                    None,
                    ready.window_id.or(fg_id),
                    ready.window_bounds.or(fg_bounds),
                )
            };
            state.notify(ComputerEvent::Activity {
                window_id: active_id,
                window_bounds: active_bounds,
                point: target_pt,
                label: format!("Pressing {chord}"),
            });
            backend.key_chord(&chord, repeat, &abort)?;
            Ok(if repeat > 1 {
                format!("pressed {chord} ×{repeat}")
            } else {
                format!("pressed {chord}")
            })
        }

        "key_down" => {
            let raw = input["keys"]
                .as_str()
                .ok_or_else(|| ComputerError::InvalidInput("key_down requires `keys`".into()))?;
            let key = parse_single_key(raw).map_err(ComputerError::InvalidInput)?;
            let ready = ensure_target_ready(state, None, None, None, false, cancel)?;
            state.notify(ComputerEvent::Activity {
                window_id: ready.window_id.or(fg_id),
                window_bounds: ready.window_bounds.or(fg_bounds),
                point: None,
                label: format!("Holding {}", key.display_name()),
            });
            backend.key_down(key)?;
            state.note_key_down(key);
            Ok(format!("held key {} down", key.display_name()))
        }

        "key_up" => {
            let raw = input["keys"]
                .as_str()
                .ok_or_else(|| ComputerError::InvalidInput("key_up requires `keys`".into()))?;
            let key = parse_single_key(raw).map_err(ComputerError::InvalidInput)?;
            backend.key_up(key)?;
            state.note_key_up(key);
            Ok(format!("released key {}", key.display_name()))
        }

        "wait" => {
            let ms = input["duration_ms"].as_u64().unwrap_or(500).clamp(50, 10_000);
            state.notify(ComputerEvent::Activity {
                window_id: fg_id,
                window_bounds: fg_bounds,
                point: None,
                label: "Waiting".into(),
            });
            sleep_interruptible(ms, state, cancel)?;
            Ok(format!("waited {ms} ms"))
        }

        other => Err(ComputerError::InvalidInput(format!(
            "unknown ComputerAct action \"{other}\""
        ))),
    }
}

fn clear_and_type(
    state: &ComputerState,
    text: &str,
    abort: &dyn Fn() -> bool,
    cancel: &CancellationToken,
) -> Result<(), ComputerError> {
    let backend = state.backend();
    let select_all = KeyChord {
        modifiers: vec![Modifier::Ctrl],
        key: Key::Char('a'),
    };
    backend.key_chord(&select_all, 1, abort)?;
    sleep_interruptible(25, state, cancel)?;
    let bs = KeyChord {
        modifiers: vec![],
        key: Key::Backspace,
    };
    backend.key_chord(&bs, 1, abort)?;
    sleep_interruptible(25, state, cancel)?;
    let method = if text.len() > 80 || text.contains('\n') {
        TypeMethod::Clipboard
    } else {
        TypeMethod::Unicode
    };
    backend.type_text(text, method, abort)
}

fn has_target_fields(input: &Value) -> bool {
    input["ref"].is_string()
        || input["name"].is_string()
        || (input["x"].is_number() && input["y"].is_number())
}

fn resolve_target(
    state: &ComputerState,
    input: &Value,
    obs_id: Option<&str>,
    raw_screen: bool,
) -> Result<ResolvedTarget, ComputerError> {
    if let Some(el_ref) = input["ref"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let obs = state.observation(obs_id)?;
        let element = obs.find_by_ref(el_ref).cloned().ok_or_else(|| {
            ComputerError::NotFound(format!(
                "element ref \"{el_ref}\" was not found in {}; take a fresh snapshot",
                obs.id
            ))
        })?;
        return Ok(ResolvedTarget::Element {
            target_window: obs.target_window,
            target_bounds: obs.target_window_bounds,
            element: Box::new(element),
        });
    }

    if let Some(name) = input["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let role = input["role"].as_str();
        let obs = state.observation(obs_id)?;
        let element = obs.find_by_name_and_role(name, role).cloned().ok_or_else(|| {
            ComputerError::NotFound(format!(
                "no element matching name \"{name}\"{} in {}; take a fresh snapshot",
                role.map(|r| format!(" and role \"{r}\"")).unwrap_or_default(),
                obs.id
            ))
        })?;
        return Ok(ResolvedTarget::Element {
            target_window: obs.target_window,
            target_bounds: obs.target_window_bounds,
            element: Box::new(element),
        });
    }

    if let (Some(x), Some(y)) = (input["x"].as_f64(), input["y"].as_f64()) {
        let pt = map_point(state, x, y, obs_id, raw_screen)?;
        let (target_window, target_bounds) = if raw_screen {
            (None, None)
        } else {
            state
                .observation(obs_id)
                .ok()
                .map(|o| (o.target_window, o.target_window_bounds))
                .unwrap_or((None, None))
        };
        return Ok(ResolvedTarget::ScreenPoint {
            target_window,
            target_bounds,
            point: pt,
        });
    }

    Err(ComputerError::InvalidInput(
        "target required: pass `ref`, `name` (+ optional `role`), or pixel `x` and `y`".into(),
    ))
}

fn map_point(
    state: &ComputerState,
    x: f64,
    y: f64,
    obs_id: Option<&str>,
    raw_screen: bool,
) -> Result<Point, ComputerError> {
    if !x.is_finite() || !y.is_finite() {
        return Err(ComputerError::InvalidInput(
            "coordinates must be finite numbers".into(),
        ));
    }
    if raw_screen {
        return Ok(Point {
            x: x.round() as i32,
            y: y.round() as i32,
        });
    }
    let obs = state.observation(obs_id)?;
    let map = obs.coord_map.ok_or_else(|| {
        ComputerError::InvalidInput(format!(
            "observation {} has no screenshot coordinate map; capture with include_image=true or set raw_screen_coords=true",
            obs.id
        ))
    })?;
    map.image_to_screen(x, y)
}

fn resolve_drag_points(
    state: &ComputerState,
    input: &Value,
    obs_id: Option<&str>,
    raw_screen: bool,
) -> Result<Vec<Point>, ComputerError> {
    if let Some(arr) = input["points"].as_array() {
        if arr.len() < 2 || arr.len() > MAX_DRAG_POINTS {
            return Err(ComputerError::InvalidInput(format!(
                "drag `points` must contain between 2 and {MAX_DRAG_POINTS} coordinates"
            )));
        }
        let mut pts = Vec::with_capacity(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let pair = entry.as_array().ok_or_else(|| {
                ComputerError::InvalidInput(format!("points[{i}] must be a [x, y] array"))
            })?;
            let (Some(x), Some(y)) = (
                pair.first().and_then(Value::as_f64),
                pair.get(1).and_then(Value::as_f64),
            ) else {
                return Err(ComputerError::InvalidInput(format!(
                    "points[{i}] must contain two numbers [x, y]"
                )));
            };
            pts.push(map_point(state, x, y, obs_id, raw_screen)?);
        }
        return Ok(pts);
    }

    let (Some(fx), Some(fy), Some(tx), Some(ty)) = (
        input["from_x"].as_f64(),
        input["from_y"].as_f64(),
        input["to_x"].as_f64(),
        input["to_y"].as_f64(),
    ) else {
        return Err(ComputerError::InvalidInput(
            "drag requires either `points` or `from_x`/`from_y`/`to_x`/`to_y`".into(),
        ));
    };
    Ok(vec![
        map_point(state, fx, fy, obs_id, raw_screen)?,
        map_point(state, tx, ty, obs_id, raw_screen)?,
    ])
}

fn parse_button(input: &Value) -> Result<MouseButton, ComputerError> {
    match input["button"].as_str() {
        Some(raw) => MouseButton::parse(raw)
            .ok_or_else(|| ComputerError::InvalidInput(format!("unknown mouse button \"{raw}\""))),
        None => Ok(MouseButton::Left),
    }
}

fn parse_modifiers(value: &Value) -> Result<Vec<Modifier>, ComputerError> {
    let Some(arr) = value.as_array() else {
        return Ok(Vec::new());
    };
    let mut mods = Vec::with_capacity(arr.len());
    for item in arr {
        let raw = item
            .as_str()
            .ok_or_else(|| ComputerError::InvalidInput("modifier must be a string".into()))?;
        let m = parse_modifier(raw).ok_or_else(|| {
            ComputerError::InvalidInput(format!("unknown modifier \"{raw}\""))
        })?;
        if !mods.contains(&m) {
            mods.push(m);
        }
    }
    Ok(mods)
}

fn summarize_action(action: &str, input: &Value) -> String {
    match action {
        "batch" => {
            let n = input["steps"].as_array().map_or(0, Vec::len);
            format!("batch ({n} steps)")
        }
        "key" | "key_down" | "key_up" => match input["keys"].as_str() {
            Some(k) => format!("{action} {k}"),
            None => action.to_string(),
        },
        "type" | "set_value" => {
            let len = input["text"].as_str().map_or(0, |s| s.chars().count());
            format!("{action} ({len} chars)")
        }
        _ => {
            if let Some(r) = input["ref"].as_str() {
                format!("{action} {r}")
            } else if let Some(n) = input["name"].as_str() {
                format!("{action} \"{n}\"")
            } else if let (Some(x), Some(y)) = (input["x"].as_f64(), input["y"].as_f64()) {
                format!("{action} ({:.0}, {:.0})", x, y)
            } else {
                action.to_string()
            }
        }
    }
}

fn describe_ref(state: &ComputerState, input: &Value) -> Option<String> {
    let r = input["ref"].as_str()?;
    let obs = state.observation(input["observation_id"].as_str()).ok()?;
    let el = obs.find_by_ref(r)?;
    if el.node.name.is_empty() {
        Some(format!("{r} [{}]", el.node.role))
    } else {
        Some(format!("{r} [{}] \"{}\"", el.node.role, el.node.name))
    }
}

fn summarize_action_with_state(state: &ComputerState, action: &str, input: &Value) -> String {
    if let Some(el_desc) = describe_ref(state, input) {
        return match action {
            "type" | "set_value" => {
                let len = input["text"].as_str().map_or(0, |s| s.chars().count());
                format!("{action} {el_desc} ({len} chars)")
            }
            _ => format!("{action} {el_desc}"),
        };
    }
    summarize_action(action, input)
}

fn format_act_detail(state: &ComputerState, action: &str, input: &Value) -> String {
    if action == "batch" {
        if let Some(steps) = input["steps"].as_array() {
            let lines: Vec<String> = steps
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let a = s["action"].as_str().unwrap_or("?");
                    let mut line = format!("{}. {}", i + 1, summarize_action_with_state(state, a, s));
                    if let Some(text) = s["text"].as_str() {
                        let preview: String = text.chars().take(60).collect();
                        let ellipsis = if text.chars().count() > 60 { "…" } else { "" };
                        line.push_str(&format!(" \"{preview}{ellipsis}\""));
                    }
                    line
                })
                .collect();
            return format!("ComputerAct batch:\n{}", lines.join("\n"));
        }
    }
    let mut detail = format!(
        "ComputerAct: {}",
        summarize_action_with_state(state, action, input)
    );
    if let Some(text) = input["text"].as_str() {
        let preview: String = text.chars().take(120).collect();
        let ellipsis = if text.chars().count() > 120 { "…" } else { "" };
        detail.push_str(&format!("\ntext: \"{preview}{ellipsis}\""));
    }
    detail
}
