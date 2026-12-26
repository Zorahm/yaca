//! Native Computer Use tools (`ComputerObserve`, `ComputerAct`, `ComputerWindow`).
//!
//! Split into three focused tools so Plan mode and permission rules separate
//! read-only desktop inspection from live OS input and window control.

pub mod act;
pub mod observe;
pub mod window;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::computer::state::{ComputerState, CoordinateMap, Observation};
use crate::computer::{
    virtual_screen_bounds, ComputerBackend, ComputerError, ComputerEvent, MonitorInfo, Point, Rect,
    UiNode, WindowAction, WindowId, WindowInfo,
};
use crate::error::ToolError;
use crate::permission::{PermissionKind, PermissionNeed};
use crate::picture;
use crate::tool::{Tool, ToolOutput};

/// Returns the three Computer Use tools backed by `state`.
pub fn tools(state: Arc<ComputerState>) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(observe::ComputerObserve::new(state.clone())),
        Arc::new(act::ComputerAct::new(state.clone())),
        Arc::new(window::ComputerWindow::new(state)),
    ]
}

pub(super) fn permission_need(
    tool: &str,
    target: impl Into<String>,
    detail: impl Into<String>,
) -> PermissionNeed {
    PermissionNeed::new(PermissionKind::ComputerUse, tool, target).detail(detail)
}

fn format_window_note(win: &WindowInfo) -> Option<String> {
    if win.title.is_empty() && win.process_name.is_empty() {
        return None;
    }
    if win.process_name.is_empty() {
        Some(format!("\"{}\"", win.title))
    } else if win.title.is_empty() {
        Some(win.process_name.clone())
    } else {
        Some(format!("\"{}\" ({})", win.title, win.process_name))
    }
}

/// Formats the active external window (if known) for permission prompts and the
/// safety reviewer so Decision/LLM sees which application is being controlled.
pub(super) fn active_window_note(state: &ComputerState) -> Option<String> {
    let backend = state.backend();
    let win = state
        .active_window()
        .and_then(|id| backend.window_by_id(id).ok().flatten())
        .filter(|w| !state.is_host_window(w.id))
        .or_else(|| {
            backend
                .foreground_window()
                .ok()
                .flatten()
                .filter(|w| !state.is_host_window(w.id))
        })?;
    format_window_note(&win)
}

/// Resolves the concrete target application/window for a tool call's permission
/// prompt and safety review: explicit window selector -> coordinate hit-test ->
/// observation's target window -> active/foreground external window.
pub(super) fn target_window_note(state: &ComputerState, input: &Value) -> Option<String> {
    let backend = state.backend();
    let host_id = state.host_window();

    // 1. Explicit window_id / window_title / process_name.
    if let Some(id) = input["window_id"].as_u64() {
        if let Ok(Some(win)) = backend.window_by_id(WindowId(id)) {
            if !state.is_host_window(win.id) {
                if let Some(note) = format_window_note(&win) {
                    return Some(note);
                }
            }
        }
    }
    if input["window_title"].is_string() || input["process_name"].is_string() {
        if let Ok(Some(win)) = resolve_window(backend.as_ref(), input) {
            if !state.is_host_window(win.id) {
                if let Some(note) = format_window_note(&win) {
                    return Some(note);
                }
            }
        }
    }

    // 2. Coordinate target (single action or first step of a batch) -> hit-test Z-order.
    let coord_source = if input["action"].as_str() == Some("batch") {
        input["steps"]
            .as_array()
            .and_then(|steps| steps.first())
            .unwrap_or(input)
    } else {
        input
    };
    let obs_id = coord_source["observation_id"]
        .as_str()
        .or_else(|| input["observation_id"].as_str());
    let raw_screen = coord_source["raw_screen_coords"]
        .as_bool()
        .or_else(|| input["raw_screen_coords"].as_bool())
        .unwrap_or(false);

    let pt_opt = match (
        coord_source["x"].as_f64().or_else(|| coord_source["from_x"].as_f64()),
        coord_source["y"].as_f64().or_else(|| coord_source["from_y"].as_f64()),
    ) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => {
            if raw_screen {
                Some(Point {
                    x: x.round() as i32,
                    y: y.round() as i32,
                })
            } else {
                state
                    .observation(obs_id)
                    .ok()
                    .and_then(|obs| obs.coord_map)
                    .and_then(|map| map.image_to_screen(x, y).ok())
            }
        }
        _ => None,
    };

    if let Some(pt) = pt_opt {
        if let Ok(Some(win)) = backend.window_at_point(pt.x, pt.y, host_id) {
            if !state.is_host_window(win.id) {
                if let Some(note) = format_window_note(&win) {
                    return Some(note);
                }
            }
        }
    }

    // 3. Observation's recorded target window.
    if let Ok(obs) = state.observation(obs_id) {
        if let Some(win_id) = obs.target_window {
            if !state.is_host_window(win_id) {
                if let Ok(Some(win)) = backend.window_by_id(win_id) {
                    if let Some(note) = format_window_note(&win) {
                        return Some(note);
                    }
                }
            }
        }
    }

    // 4. Fallback to session's remembered active window or live foreground window.
    active_window_note(state)
}

pub(super) fn map_error(err: ComputerError) -> ToolError {
    match err {
        ComputerError::Escaped => ToolError::Interrupted,
        ComputerError::Unsupported(msg) => ToolError::failed(msg),
        ComputerError::NotFound(msg) => ToolError::failed(msg),
        ComputerError::InvalidInput(msg) => ToolError::failed(msg),
        ComputerError::Failed(msg) => ToolError::failed(msg),
    }
}

pub(super) fn is_aborted(state: &ComputerState, cancel: &CancellationToken) -> bool {
    if cancel.is_cancelled() || state.observer_escaped() {
        return true;
    }
    if state.observer_handles_escape() {
        return false;
    }
    state.backend().escape_pressed()
}

pub(super) fn check_abort(
    state: &ComputerState,
    cancel: &CancellationToken,
) -> Result<(), ComputerError> {
    if is_aborted(state, cancel) {
        state.notify(ComputerEvent::Escaped);
        Err(ComputerError::Escaped)
    } else {
        Ok(())
    }
}

pub(super) fn sleep_interruptible(
    duration_ms: u64,
    state: &ComputerState,
    cancel: &CancellationToken,
) -> Result<(), ComputerError> {
    if duration_ms == 0 {
        return check_abort(state, cancel);
    }
    let deadline = Instant::now() + Duration::from_millis(duration_ms);
    loop {
        check_abort(state, cancel)?;
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        let step = (deadline - now).min(Duration::from_millis(25));
        std::thread::sleep(step);
    }
}

struct CaptureGuard<'a>(&'a ComputerState);

impl Drop for CaptureGuard<'_> {
    fn drop(&mut self) {
        self.0.notify(ComputerEvent::AfterCapture);
    }
}

pub(super) fn resolve_window(
    backend: &dyn ComputerBackend,
    input: &Value,
) -> Result<Option<WindowInfo>, ComputerError> {
    let window_id = input["window_id"].as_u64();
    let title_q = input["window_title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let proc_q = input["process_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    if window_id.is_none() && title_q.is_none() && proc_q.is_none() {
        return Ok(None);
    }

    let windows = backend.list_windows()?;
    if let Some(id) = window_id {
        let found = windows
            .into_iter()
            .find(|w| w.id == WindowId(id))
            .ok_or_else(|| {
                ComputerError::NotFound(format!(
                    "window id {id} not found; list open windows with ComputerObserve(action=\"windows\")"
                ))
            })?;
        return Ok(Some(found));
    }

    let matched = windows.into_iter().find(|w| {
        let title_ok = title_q
            .as_ref()
            .is_none_or(|q| w.title.to_ascii_lowercase().contains(q));
        let proc_ok = proc_q
            .as_ref()
            .is_none_or(|q| w.process_name.to_ascii_lowercase().contains(q));
        title_ok && proc_ok
    });

    matched.map(Some).ok_or_else(|| {
        let mut desc = Vec::new();
        if let Some(t) = title_q {
            desc.push(format!("title containing \"{t}\""));
        }
        if let Some(p) = proc_q {
            desc.push(format!("process containing \"{p}\""));
        }
        ComputerError::NotFound(format!(
            "no visible window matched {}; list open windows with ComputerObserve(action=\"windows\")",
            desc.join(" and ")
        ))
    })
}

/// Resolved live window state and optional coordinate adjustment after bringing
/// the target app back into view (e.g. after the user clicked "Allow" in Yaca
/// or minimized/dragged the target window while the model was thinking).
pub(super) struct ReadyTarget {
    pub window_id: Option<WindowId>,
    pub window_bounds: Option<Rect>,
    pub delta: (i32, i32),
}

/// Ensures the intended target window is restored (if minimized), brought above
/// the host window (Yaca), and not occluded at `click_point` before any input
/// action executes.
pub(super) fn ensure_target_ready(
    state: &ComputerState,
    explicit_window: Option<WindowId>,
    expected_bounds: Option<Rect>,
    click_point: Option<Point>,
    is_element_target: bool,
    cancel: &CancellationToken,
) -> Result<ReadyTarget, ComputerError> {
    let backend = state.backend();
    let host_id = state.host_window();

    if click_point.is_some() {
        backend.wait_mouse_buttons_released(300);
    }
    check_abort(state, cancel)?;

    // Determine whether this action targets a remembered application window or a
    // different area on the desktop (e.g. clicking the taskbar on a full screenshot).
    let point_in_expected = match (click_point, expected_bounds) {
        (Some(pt), Some(b)) => {
            pt.x >= b.x && pt.x < b.right() && pt.y >= b.y && pt.y < b.bottom()
        }
        _ => false,
    };

    let candidate_win: Option<WindowId> = if is_element_target {
        explicit_window
            .filter(|&id| host_id != Some(id))
            .or_else(|| state.active_window())
    } else if let Some(pt) = click_point {
        if point_in_expected {
            explicit_window
                .filter(|&id| host_id != Some(id))
                .or_else(|| state.active_window())
        } else {
            backend
                .window_at_point(pt.x, pt.y, host_id)
                .ok()
                .flatten()
                .map(|w| w.id)
        }
    } else {
        // Keyboard-only action: always restore/focus the active external app so
        // keystrokes never land in the host permission window.
        explicit_window
            .filter(|&id| host_id != Some(id))
            .or_else(|| state.active_window())
    };

    let mut ready_id = None;
    let mut ready_bounds = None;
    let mut delta = (0i32, 0i32);

    if let Some(win_id) = candidate_win {
        if let Ok(Some(mut info)) = backend.window_by_id(win_id) {
            let popups = backend.related_popup_windows(win_id).unwrap_or_default();
            let needs_restore = info.minimized;
            let top_at_point = click_point.and_then(|pt| {
                backend
                    .window_at_point(pt.x, pt.y, None)
                    .ok()
                    .flatten()
            });
            let popup_at_point = top_at_point.as_ref().and_then(|top| {
                popups.iter().find(|p| p.id == top.id)
            });

            if let Some(popup) = popup_at_point {
                // Click lands on an active owned dialog/popup (e.g. Office confirm prompt):
                // focus the dialog itself rather than burying it under its owner.
                if !popup.focused {
                    let _ = backend.window_action(popup.id, WindowAction::Focus);
                    sleep_interruptible(80, state, cancel)?;
                }
                ready_id = Some(popup.id);
                ready_bounds = Some(popup.bounds);
            } else {
                let covered_at_point = top_at_point
                    .as_ref()
                    .is_some_and(|top| top.id != win_id);

                if needs_restore || !info.focused || covered_at_point {
                    let _ = backend.window_action(win_id, WindowAction::Focus);
                    // Wait until the OS finishes unminimizing (macOS animations can take
                    // ~250-350 ms) and focusing the target window before injecting input.
                    let max_wait = if needs_restore { 360 } else { 180 };
                    let deadline = Instant::now() + Duration::from_millis(max_wait);
                    loop {
                        sleep_interruptible(40, state, cancel)?;
                        if let Ok(Some(refreshed)) = backend.window_by_id(win_id) {
                            info = refreshed;
                        }
                        if (!info.minimized && info.focused) || Instant::now() >= deadline {
                            break;
                        }
                    }
                }

                if !info.minimized && !info.bounds.is_empty() {
                    // Adjust coordinates if the window moved cleanly without changing size.
                    if let Some(old) = expected_bounds {
                        if (is_element_target || point_in_expected)
                            && info.bounds.width == old.width
                            && info.bounds.height == old.height
                        {
                            delta = (info.bounds.x - old.x, info.bounds.y - old.y);
                        }
                    }
                    state.set_active_window(win_id);
                    ready_id = Some(win_id);
                    ready_bounds = Some(info.bounds);
                }
            }
        }
    }

    // If the host window (Yaca) still covers the adjusted click point (e.g.
    // clicking on the desktop/taskbar or a smaller window underneath Yaca),
    // lower the host window so the click never hits Yaca's Allow button.
    if let (Some(pt), Some(host)) = (click_point, host_id) {
        let adj = Point {
            x: pt.x.saturating_add(delta.0),
            y: pt.y.saturating_add(delta.1),
        };
        let host_on_top = backend
            .window_at_point(adj.x, adj.y, None)
            .ok()
            .flatten()
            .is_some_and(|top| top.id == host);
        if host_on_top {
            if !state.lower_host_window() {
                let _ = backend.send_window_to_back(host);
            }
            sleep_interruptible(70, state, cancel)?;
        }
    }

    Ok(ReadyTarget {
        window_id: ready_id,
        window_bounds: ready_bounds,
        delta,
    })
}

pub(super) struct SnapshotOpts<'a> {
    pub window: Option<WindowInfo>,
    pub monitor: Option<usize>,
    pub all_monitors: bool,
    pub include_taskbar: bool,
    pub region: Option<Rect>,
    pub include_image: bool,
    pub include_tree: bool,
    pub query: Option<&'a str>,
    pub max_nodes: usize,
    pub prefix: Option<String>,
}

fn is_true_fullscreen(bounds: Rect, monitors: &[MonitorInfo]) -> bool {
    monitors.iter().any(|m| {
        bounds.x <= m.bounds.x
            && bounds.y <= m.bounds.y
            && bounds.right() >= m.bounds.right()
            && bounds.bottom() >= m.bounds.bottom()
    })
}

/// Clips `rect` to the union of monitor `work_area`s overlapping `rect` so the
/// OS taskbar is excluded unless the target window is true fullscreen.
fn clip_to_work_area(rect: Rect, monitors: &[MonitorInfo]) -> Rect {
    let mut work_union = Rect::default();
    for m in monitors {
        if rect.intersection_area(m.bounds) > 0 && !m.work_area.is_empty() {
            work_union = work_union.union(m.work_area);
        }
    }
    if work_union.is_empty() {
        if let Some(primary) = monitors.iter().find(|m| m.primary).or(monitors.first()) {
            work_union = primary.work_area;
        }
    }
    if work_union.is_empty() {
        return rect;
    }
    rect.intersect(work_union).unwrap_or(rect)
}

pub(super) fn capture_snapshot(
    state: &ComputerState,
    cancel: &CancellationToken,
    vision: bool,
    home: &Path,
    opts: SnapshotOpts<'_>,
) -> Result<ToolOutput, ToolError> {
    let backend = state.backend();
    check_abort(state, cancel).map_err(map_error)?;

    // If an explicit target window was minimized while the model was thinking,
    // restore and bring it forward before capturing so capture_window succeeds.
    let explicit_window = match opts.window {
        Some(mut win) => {
            if win.minimized {
                let _ = backend.window_action(win.id, WindowAction::Focus);
                let deadline = Instant::now() + Duration::from_millis(360);
                loop {
                    sleep_interruptible(40, state, cancel).map_err(map_error)?;
                    if let Ok(Some(refreshed)) = backend.window_by_id(win.id) {
                        win = refreshed;
                    }
                    if !win.minimized || Instant::now() >= deadline {
                        break;
                    }
                }
            }
            if !state.is_host_window(win.id) {
                state.set_active_window(win.id);
            }
            Some(win)
        }
        None => None,
    };

    let foreground = backend.foreground_window().ok().flatten();
    let cursor = backend.cursor_position().ok();

    // Never treat the host application window (Yaca) as the implicit target when
    // taking a snapshot right after the user clicked "Allow".
    let target_window = explicit_window
        .clone()
        .or_else(|| resolve_implicit_target_window(backend.as_ref(), state, foreground.as_ref()));

    let activity_label = match &target_window {
        Some(win) if !win.title.is_empty() => format!("Reading \"{}\"", win.title),
        _ => "Reading the screen".to_string(),
    };
    state.notify(ComputerEvent::Activity {
        window_id: target_window.as_ref().map(|w| w.id),
        window_bounds: target_window.as_ref().map(|w| w.bounds).or(opts.region),
        point: None,
        label: activity_label,
    });

    let monitors = backend.list_monitors().unwrap_or_default();
    let related_popups: Vec<WindowInfo> = target_window
        .as_ref()
        .and_then(|win| backend.related_popup_windows(win.id).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !state.is_host_window(p.id))
        .collect();

    let mut target_label = String::new();
    let mut capture_bounds = Rect::default();
    let mut raw_shot = None;

    if opts.include_image {
        // Hide the host window (Yaca) during screen captures so the model sees
        // the clean target window and any dialogs behind Yaca's chat UI.
        let hide_host = explicit_window
            .as_ref()
            .is_none_or(|w| !state.is_host_window(w.id));

        // When capturing a target window (and its owned dialogs/warnings), bring
        // it forward if covered by another unrelated window so screen BitBlt
        // captures both the window and any popups/confirmations on top of it.
        if opts.region.is_none() && !opts.all_monitors && opts.monitor.is_none() {
            if let Some(win) = &target_window {
                if !state.is_host_window(win.id) {
                    let host_id = state.host_window();
                    if let Some(popup) = related_popups.first() {
                        if !popup.focused {
                            let covered = backend
                                .window_at_point(popup.bounds.center().x, popup.bounds.center().y, host_id)
                                .ok()
                                .flatten()
                                .is_some_and(|top| top.id != popup.id);
                            if covered {
                                let _ = backend.window_action(popup.id, WindowAction::Focus);
                                sleep_interruptible(80, state, cancel).map_err(map_error)?;
                            }
                        }
                    } else if explicit_window.is_some() && !win.focused {
                        let covered = backend
                            .window_at_point(win.bounds.center().x, win.bounds.center().y, host_id)
                            .ok()
                            .flatten()
                            .is_some_and(|top| top.id != win.id);
                        if covered {
                            let _ = backend.window_action(win.id, WindowAction::Focus);
                            sleep_interruptible(80, state, cancel).map_err(map_error)?;
                        }
                    }
                }
            }
        }

        state.notify(ComputerEvent::BeforeCapture { hide_host });
        let _capture_guard = CaptureGuard(state);
        let shot = if let Some(region) = opts.region {
            target_label = format!(
                "region ({}, {} {}×{})",
                region.x, region.y, region.width, region.height
            );
            backend.capture_rect(region)
        } else if opts.all_monitors {
            if monitors.is_empty() {
                return Err(ToolError::failed("no display monitors available"));
            }
            target_label = format!("all monitors ({})", monitors.len());
            let rect = virtual_screen_bounds(&monitors)
                .ok_or_else(|| ToolError::failed("no display monitors available"))?;
            backend.capture_rect(rect)
        } else if let Some(idx) = opts.monitor {
            let mon = monitors.get(idx).ok_or_else(|| {
                ToolError::failed(format!(
                    "monitor index {idx} not found ({} available)",
                    monitors.len()
                ))
            })?;
            target_label = format!("monitor {idx} ({})", mon.name);
            backend.capture_rect(mon.bounds)
        } else if let Some(win) = &target_window {
            // Capture the target window together with any visible owned dialogs,
            // confirmations, warnings, or menus, clipped to the monitor work area
            // so the OS taskbar is excluded unless the app is true fullscreen.
            let mut union_rect = win.bounds;
            for popup in &related_popups {
                union_rect = union_rect.union(popup.bounds);
            }
            let rect = if opts.include_taskbar || is_true_fullscreen(win.bounds, &monitors) {
                union_rect
            } else {
                clip_to_work_area(union_rect, &monitors)
            };
            target_label = if related_popups.is_empty() {
                format!("window id={} \"{}\"", win.id.0, win.title)
            } else {
                format!(
                    "window id={} \"{}\" + {} dialog/popup(s)",
                    win.id.0,
                    win.title,
                    related_popups.len()
                )
            };
            if rect.is_empty() {
                backend.capture_window(win.id)
            } else {
                backend.capture_rect(rect)
            }
        } else {
            let primary = monitors
                .iter()
                .find(|m| m.primary)
                .or_else(|| monitors.first())
                .ok_or_else(|| ToolError::failed("no display monitors available"))?;
            let rect = if opts.include_taskbar || primary.work_area.is_empty() {
                primary.bounds
            } else {
                primary.work_area
            };
            target_label = format!("primary desktop ({})", primary.name);
            backend.capture_rect(rect)
        }
        .map_err(map_error)?;

        capture_bounds = shot.bounds;
        raw_shot = Some(shot);
    } else if let Some(win) = &target_window {
        let mut union_rect = win.bounds;
        for popup in &related_popups {
            union_rect = union_rect.union(popup.bounds);
        }
        capture_bounds = if opts.include_taskbar || is_true_fullscreen(win.bounds, &monitors) {
            union_rect
        } else {
            clip_to_work_area(union_rect, &monitors)
        };
        target_label = format!("window id={} \"{}\"", win.id.0, win.title);
    } else if let Some(primary) = monitors.iter().find(|m| m.primary).or(monitors.first()) {
        capture_bounds = if opts.include_taskbar || primary.work_area.is_empty() {
            primary.bounds
        } else {
            primary.work_area
        };
        target_label = format!("primary desktop ({})", primary.name);
    }

    // When an owned modal dialog or warning popup is active over the target
    // window, inspect its accessibility tree first so dialog buttons ("Save",
    // "Don't Save", "OK", "Cancel") receive immediate element refs `e1..eN`.
    let mut tree_owner = target_window.clone();
    let mut active_dialog: Option<WindowInfo> = related_popups.first().cloned();
    let nodes: Vec<UiNode> = if opts.include_tree {
        let popup_nodes = active_dialog.as_ref().and_then(|dlg| {
            backend
                .accessibility_tree(Some(dlg.id), opts.query, opts.max_nodes)
                .ok()
                .filter(|list| !list.is_empty())
        });
        if let Some(list) = popup_nodes {
            tree_owner = active_dialog.clone();
            list
        } else {
            match target_window.as_ref().map(|w| w.id) {
                Some(win_id) => {
                    match backend.accessibility_tree(Some(win_id), opts.query, opts.max_nodes) {
                        Ok(list) => list,
                        Err(err) => {
                            tracing::debug!(%err, "UI automation tree inspection failed");
                            Vec::new()
                        }
                    }
                }
                None => Vec::new(),
            }
        }
    } else {
        Vec::new()
    };
    if active_dialog.as_ref().map(|d| d.id) == target_window.as_ref().map(|w| w.id) {
        active_dialog = None;
    }

    // Prepare the screenshot for vision models and save full-res PNG in `.yaca/cu/`.
    let mut prepared_pic = None;
    let mut stashed_path = None;
    let mut coord_map = None;
    if let Some(shot) = raw_shot {
        stashed_path = stash_cu_screenshot(home, &shot.png);
        if vision {
            let pic = picture::prepare(shot.png)
                .map_err(|e| ToolError::failed(format!("failed to prepare screenshot: {e}")))?;
            coord_map = Some(CoordinateMap::new(shot.bounds, pic.width, pic.height));
            prepared_pic = Some(pic);
        } else {
            coord_map = Some(CoordinateMap::new(shot.bounds, shot.width, shot.height));
        }
    }

    let obs = state.record_observation(
        tree_owner.as_ref().map(|w| w.id),
        tree_owner.as_ref().map(|w| w.bounds),
        capture_bounds,
        coord_map,
        nodes,
    );

    let text = format_observation(
        opts.prefix.as_deref(),
        &obs,
        &target_label,
        foreground.as_ref(),
        active_dialog.as_ref(),
        cursor,
        stashed_path.as_deref(),
        prepared_pic.as_ref(),
        vision,
        opts.include_image,
        opts.include_tree,
    );

    let mut out = ToolOutput::new(text);
    if let Some(rel) = stashed_path {
        out.meta.pictures.push(rel);
    }
    if let Some(pic) = prepared_pic {
        out = out.picture(format!("desktop-{}", obs.id), pic);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn format_observation(
    prefix: Option<&str>,
    obs: &Observation,
    target_label: &str,
    foreground: Option<&WindowInfo>,
    active_dialog: Option<&WindowInfo>,
    cursor: Option<crate::computer::Point>,
    screenshot_path: Option<&str>,
    pic: Option<&picture::Picture>,
    vision: bool,
    requested_image: bool,
    requested_tree: bool,
) -> String {
    let mut out = String::new();
    if let Some(prefix) = prefix {
        if !prefix.is_empty() {
            out.push_str(prefix);
            if !prefix.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out.push_str(&format!("observation_id: {}\n", obs.id));
    if let Some(fg) = foreground {
        out.push_str(&format!(
            "foreground: \"{}\" ({}, id={}, {}×{} at {},{})\n",
            fg.title, fg.process_name, fg.id.0, fg.bounds.width, fg.bounds.height, fg.bounds.x, fg.bounds.y
        ));
    } else {
        out.push_str("foreground: none\n");
    }
    if let Some(dlg) = active_dialog {
        let title = if dlg.title.is_empty() {
            dlg.class_name.as_str()
        } else {
            dlg.title.as_str()
        };
        out.push_str(&format!(
            "active_dialog: \"{}\" ({}, id={}, {}×{} at {},{})\n",
            title, dlg.process_name, dlg.id.0, dlg.bounds.width, dlg.bounds.height, dlg.bounds.x, dlg.bounds.y
        ));
    }
    if let Some(pt) = cursor {
        out.push_str(&format!("cursor: ({}, {})\n", pt.x, pt.y));
    }
    if !target_label.is_empty() {
        out.push_str(&format!(
            "capture: {target_label}, screen rect ({},{} {}×{})\n",
            obs.capture_bounds.x,
            obs.capture_bounds.y,
            obs.capture_bounds.width,
            obs.capture_bounds.height
        ));
    }
    if let Some(path) = screenshot_path {
        out.push_str(&format!("screenshot_path: {path}\n"));
    }
    if requested_image {
        if let Some(pic) = pic {
            if let Some((ow, oh)) = pic.scaled_from {
                out.push_str(&format!(
                    "image: {}×{} (scaled from {}×{}; pass pixel x/y in 0..{} × 0..{} with observation_id=\"{}\" — Yaca maps to physical screen automatically)\n",
                    pic.width, pic.height, ow, oh, pic.width, pic.height, obs.id
                ));
            } else {
                out.push_str(&format!(
                    "image: {}×{} (pass pixel x/y in 0..{} × 0..{} with observation_id=\"{}\")\n",
                    pic.width, pic.height, pic.width, pic.height, obs.id
                ));
            }
        } else if !vision {
            out.push_str(
                "image: current model does not accept images (use accessibility_tree element refs)\n",
            );
        }
    }

    if requested_tree {
        if obs.elements.is_empty() {
            out.push_str("accessibility_tree: (no accessible elements found)\n");
        } else {
            out.push_str(&format!(
                "\naccessibility_tree ({} elements):\n",
                obs.elements.len()
            ));
            for el in &obs.elements {
                let n = &el.node;
                let indent = "  ".repeat(usize::from(n.depth.min(8)));
                out.push_str(&format!("{indent}{} [{}]", n.element_ref, n.role));
                if !n.name.is_empty() {
                    out.push_str(&format!(" \"{}\"", n.name));
                }
                if let Some(val) = &n.value {
                    out.push_str(&format!(" value=\"{val}\""));
                }
                if let Some(aid) = &n.automation_id {
                    out.push_str(&format!(" id={aid}"));
                }
                out.push_str(&format!(
                    " @({},{},{}×{})",
                    n.bounds.x, n.bounds.y, n.bounds.width, n.bounds.height
                ));
                if n.focused {
                    out.push_str(" [focused]");
                }
                if !n.enabled {
                    out.push_str(" [disabled]");
                }
                out.push('\n');
            }
        }
    }
    out
}

pub(super) fn foreground_line(backend: &dyn ComputerBackend) -> String {
    match backend.foreground_window() {
        Ok(Some(fg)) => format!(
            "foreground: \"{}\" ({}, id={})\n",
            fg.title, fg.process_name, fg.id.0
        ),
        _ => "foreground: none\n".to_string(),
    }
}

fn stash_cu_screenshot(home: &Path, png: &[u8]) -> Option<String> {
    match picture::stash_cu(home, png) {
        Ok(path) => {
            let shown = path.strip_prefix(home).unwrap_or(&path);
            Some(shown.to_string_lossy().replace('\\', "/"))
        }
        Err(err) => {
            tracing::warn!(%err, "computer-use screenshot could not be saved in .yaca/cu");
            None
        }
    }
}

pub(super) fn resolve_implicit_target_window(
    backend: &dyn ComputerBackend,
    state: &ComputerState,
    foreground: Option<&WindowInfo>,
) -> Option<WindowInfo> {
    let fg_external = foreground
        .filter(|w| !state.is_host_window(w.id) && !w.minimized)
        .cloned();
    fg_external
        .or_else(|| {
            state
                .active_window()
                .and_then(|id| backend.window_by_id(id).ok().flatten())
                .filter(|w| !w.minimized && !state.is_host_window(w.id))
        })
        .or_else(|| {
            // Pick the topmost visible external window sitting behind Yaca.
            backend
                .list_windows()
                .ok()?
                .into_iter()
                .find(|w| !w.minimized && !state.is_host_window(w.id) && !w.title.is_empty())
        })
}

const MAX_REGION_DIMENSION: u64 = 16_384;

pub(super) fn parse_region(value: &Value) -> Result<Option<Rect>, ComputerError> {
    let Some(obj) = value.as_object() else {
        return Ok(None);
    };
    let x_raw = obj
        .get("x")
        .and_then(Value::as_i64)
        .ok_or_else(|| ComputerError::InvalidInput("region.x is required".into()))?;
    let x = i32::try_from(x_raw)
        .map_err(|_| ComputerError::InvalidInput("region.x is out of range".into()))?;
    let y_raw = obj
        .get("y")
        .and_then(Value::as_i64)
        .ok_or_else(|| ComputerError::InvalidInput("region.y is required".into()))?;
    let y = i32::try_from(y_raw)
        .map_err(|_| ComputerError::InvalidInput("region.y is out of range".into()))?;
    let width_raw = obj
        .get("width")
        .and_then(Value::as_u64)
        .filter(|&w| w > 0)
        .ok_or_else(|| ComputerError::InvalidInput("region.width must be positive".into()))?;
    if width_raw > MAX_REGION_DIMENSION {
        return Err(ComputerError::InvalidInput(format!(
            "region.width exceeds maximum {MAX_REGION_DIMENSION}"
        )));
    }
    let width = u32::try_from(width_raw)
        .map_err(|_| ComputerError::InvalidInput("region.width is out of range".into()))?;
    let height_raw = obj
        .get("height")
        .and_then(Value::as_u64)
        .filter(|&h| h > 0)
        .ok_or_else(|| ComputerError::InvalidInput("region.height must be positive".into()))?;
    if height_raw > MAX_REGION_DIMENSION {
        return Err(ComputerError::InvalidInput(format!(
            "region.height exceeds maximum {MAX_REGION_DIMENSION}"
        )));
    }
    let height = u32::try_from(height_raw)
        .map_err(|_| ComputerError::InvalidInput("region.height is out of range".into()))?;
    Ok(Some(Rect {
        x,
        y,
        width,
        height,
    }))
}
