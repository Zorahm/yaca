//! Native macOS Accessibility (`AXUIElement`) window management and UI tree
//! inspection, replacing `osascript` / `System Events` entirely.

use std::ffi::c_void;

use super::macos_ffi::{
    activate_running_application, ax_element_window_id, cf_bool, cf_number_f64, cf_string,
    cf_string_to_rust, kAXErrorSuccess, kAXValueTypeCGPoint, kAXValueTypeCGSize, kCFBooleanFalse,
    kCFBooleanTrue, new_null_ref, workspace_frontmost_pid, AXIsProcessTrusted,
    AXUIElementCopyAttributeValue, AXUIElementCreateApplication, AXUIElementCreateSystemWide,
    AXUIElementGetPid, AXUIElementGetTypeID, AXUIElementPerformAction,
    AXUIElementSetAttributeValue, AXUIElementSetMessagingTimeout, AXValueCreate, AXValueGetTypeID,
    AXValueGetValue, CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex, CFGetTypeID,
    CFTypeRef, CGPoint, CGSize, CfRef,
};
use super::macos_logic::{
    match_ax_window, missing_accessibility_error, normalize_ax_role, truncate_chars,
    AxWindowCandidate,
};
use super::{ComputerError, Rect, UiNode, WindowAction, WindowId, WindowInfo};

const AX_TIMEOUT_SECS: f32 = 1.5;
const MAX_TREE_DEPTH: u16 = 10;

/// Non-prompting Accessibility permission check with an actionable error message.
pub fn ensure_accessibility_trusted() -> Result<(), ComputerError> {
    if unsafe { AXIsProcessTrusted() } != 0 {
        Ok(())
    } else {
        Err(ComputerError::Failed(missing_accessibility_error()))
    }
}

/// Returns `(frontmost_pid, focused_window_id)` using Accessibility when trusted,
/// falling back to `NSWorkspace.frontmostApplication` for the PID.
pub fn frontmost_info() -> (Option<u32>, Option<WindowId>) {
    let self_pid = std::process::id();
    let mut front_pid = workspace_frontmost_pid();
    let mut focused_wid = None;

    // Never send synchronous AX IPC into our own process from a worker thread.
    if front_pid == Some(self_pid) || unsafe { AXIsProcessTrusted() } == 0 {
        return (front_pid, None);
    }

    let Some(sys) = create_system_wide() else {
        return (front_pid, None);
    };

    if let Some(app_el) = copy_attr(&sys, "AXFocusedApplication") {
        let mut pid: libc::pid_t = 0;
        if unsafe { AXUIElementGetPid(app_el.as_ptr(), &mut pid) } == kAXErrorSuccess && pid > 0 {
            front_pid = Some(pid as u32);
            if pid as u32 == self_pid {
                return (front_pid, None);
            }
        }
        if let Some(win_el) = copy_attr(&app_el, "AXFocusedWindow")
            .or_else(|| copy_attr(&app_el, "AXMainWindow"))
        {
            if let Some(wid) = ax_element_window_id(win_el.as_ptr()) {
                focused_wid = Some(WindowId(u64::from(wid)));
            }
        }
    }

    (front_pid, focused_wid)
}

/// Queries whether a specific window is currently minimized according to Accessibility.
pub fn window_is_minimized(target: &WindowInfo) -> Option<bool> {
    if unsafe { AXIsProcessTrusted() } == 0 || target.pid == 0 {
        return None;
    }
    let ax_win = find_ax_window(target).ok()?;
    attr_bool(&ax_win, "AXMinimized")
}

/// Collects minimized windows belonging to a set of candidate PIDs via `AXWindows`.
pub fn collect_minimized_windows_for_pids(
    pids: &[(u32, String)],
    onscreen_ids: &[u64],
) -> Vec<WindowInfo> {
    if unsafe { AXIsProcessTrusted() } == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (pid, owner_name) in pids {
        if *pid == 0 {
            continue;
        }
        let Some(app_el) = create_app(*pid) else {
            continue;
        };
        for win_el in copy_element_array(&app_el, "AXWindows") {
            let Some(wid) = ax_element_window_id(win_el.as_ptr()) else {
                continue;
            };
            let wid_u64 = u64::from(wid);
            if onscreen_ids.contains(&wid_u64) {
                continue;
            }
            if attr_bool(&win_el, "AXMinimized") != Some(true) {
                continue;
            }
            let title = attr_string(&win_el, "AXTitle")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| owner_name.clone());
            let bounds = element_bounds(&win_el).unwrap_or_default();
            out.push(WindowInfo {
                id: WindowId(wid_u64),
                title,
                class_name: String::new(),
                process_name: owner_name.clone(),
                pid: *pid,
                bounds,
                focused: false,
                minimized: true,
                maximized: false,
            });
        }
    }
    out
}

/// Executes a window lifecycle action on the exact `target` window (never blindly `window 1`).
pub fn perform_window_action(target: &WindowInfo, action: WindowAction) -> Result<(), ComputerError> {
    ensure_accessibility_trusted()?;
    if target.pid == 0 {
        return Err(ComputerError::NotFound(format!(
            "window {} has no owning process",
            target.id.0
        )));
    }
    let app_el = create_app(target.pid).ok_or_else(|| {
        ComputerError::Failed(format!(
            "failed to create AX application handle for pid {}",
            target.pid
        ))
    })?;
    let win_el = find_ax_window_in_app(&app_el, target)?;

    match action {
        WindowAction::Focus => {
            if attr_bool(&win_el, "AXMinimized") == Some(true) {
                let _ = set_attr_bool(&win_el, "AXMinimized", false);
            }
            let _ = set_attr_bool(&app_el, "AXFrontmost", true);
            let _ = activate_running_application(target.pid);
            let _ = set_attr_bool(&win_el, "AXMain", true);
            let _ = perform_action(&win_el, "AXRaise");
            Ok(())
        }
        WindowAction::Restore => {
            let _ = set_attr_bool(&win_el, "AXMinimized", false);
            if attr_bool(&win_el, "AXFullScreen") == Some(true) {
                let _ = set_attr_bool(&win_el, "AXFullScreen", false);
            }
            let _ = set_attr_bool(&app_el, "AXFrontmost", true);
            let _ = activate_running_application(target.pid);
            let _ = set_attr_bool(&win_el, "AXMain", true);
            let _ = perform_action(&win_el, "AXRaise");
            Ok(())
        }
        WindowAction::Minimize => {
            set_attr_bool(&win_el, "AXMinimized", true).map_err(|err| {
                ComputerError::Failed(format!(
                    "failed to minimize window {} (AXError {err})",
                    target.id.0
                ))
            })
        }
        WindowAction::Maximize => {
            if attr_bool(&win_el, "AXMinimized") == Some(true) {
                let _ = set_attr_bool(&win_el, "AXMinimized", false);
            }
            let _ = set_attr_bool(&app_el, "AXFrontmost", true);
            let _ = activate_running_application(target.pid);
            let _ = perform_action(&win_el, "AXRaise");
            if let Some(zoom_btn) = copy_attr(&win_el, "AXZoomButton") {
                if perform_action(&zoom_btn, "AXPress").is_ok() {
                    return Ok(());
                }
            }
            if let Some(fs_btn) = copy_attr(&win_el, "AXFullScreenButton") {
                if perform_action(&fs_btn, "AXPress").is_ok() {
                    return Ok(());
                }
            }
            Err(ComputerError::Failed(format!(
                "window {} does not expose a zoom/maximize button",
                target.id.0
            )))
        }
        WindowAction::Close => {
            let close_btn = copy_attr(&win_el, "AXCloseButton").ok_or_else(|| {
                ComputerError::Failed(format!(
                    "window {} does not expose an AXCloseButton",
                    target.id.0
                ))
            })?;
            perform_action(&close_btn, "AXPress").map_err(|err| {
                ComputerError::Failed(format!(
                    "failed to close window {} (AXError {err})",
                    target.id.0
                ))
            })
        }
    }
}

/// Moves and resizes the exact `target` window in CoreGraphics display points.
pub fn move_resize_window(target: &WindowInfo, rect: Rect) -> Result<(), ComputerError> {
    ensure_accessibility_trusted()?;
    if rect.is_empty() {
        return Err(ComputerError::InvalidInput(
            "window width and height must be positive".into(),
        ));
    }
    let app_el = create_app(target.pid).ok_or_else(|| {
        ComputerError::Failed(format!(
            "failed to create AX application handle for pid {}",
            target.pid
        ))
    })?;
    let win_el = find_ax_window_in_app(&app_el, target)?;

    if attr_bool(&win_el, "AXMinimized") == Some(true) {
        let _ = set_attr_bool(&win_el, "AXMinimized", false);
    }

    // Setting size -> position -> size works reliably when moving across displays
    // with different resolutions where macOS clamps oversized windows mid-move.
    let size = CGSize {
        width: f64::from(rect.width),
        height: f64::from(rect.height),
    };
    let pos = CGPoint {
        x: f64::from(rect.x),
        y: f64::from(rect.y),
    };
    let _ = set_attr_size(&win_el, "AXSize", size);
    let pos_res = set_attr_point(&win_el, "AXPosition", pos);
    let size_res = set_attr_size(&win_el, "AXSize", size);
    if pos_res.is_err() && size_res.is_err() {
        return Err(ComputerError::Failed(format!(
            "window {} rejected move/resize",
            target.id.0
        )));
    }
    Ok(())
}

/// Walks the native `AXUIElement` tree of `target` (or the currently focused window).
pub fn inspect_tree(
    target: Option<&WindowInfo>,
    query: Option<&str>,
    max_nodes: usize,
) -> Result<Vec<UiNode>, ComputerError> {
    ensure_accessibility_trusted()?;
    let cap = max_nodes.clamp(1, 600);
    let q = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let root = match target {
        Some(win) => find_ax_window(win)?,
        None => {
            let sys = create_system_wide().ok_or_else(|| {
                ComputerError::Failed("failed to create AX system-wide element".into())
            })?;
            let app = copy_attr(&sys, "AXFocusedApplication").ok_or_else(|| {
                ComputerError::NotFound("no focused application available".into())
            })?;
            copy_attr(&app, "AXFocusedWindow")
                .or_else(|| copy_attr(&app, "AXMainWindow"))
                .ok_or_else(|| ComputerError::NotFound("no focused window available".into()))?
        }
    };

    let mut out = Vec::new();
    let mut path = Vec::new();
    walk_element(&root, 0, &mut path, q.as_deref(), cap, &mut out);
    Ok(out)
}

/// Performs a native `AXPress` on `node` resolved by its `tree_path`.
pub fn invoke_element(target: &WindowInfo, node: &UiNode) -> Result<bool, ComputerError> {
    ensure_accessibility_trusted()?;
    if node.tree_path.is_empty() {
        return Ok(false);
    }
    let Ok(root) = find_ax_window(target) else {
        return Ok(false);
    };
    let Some(el) = resolve_tree_path(&root, &node.tree_path) else {
        return Ok(false);
    };
    if !element_matches_node(&el, node) {
        return Ok(false);
    }
    Ok(perform_action(&el, "AXPress").is_ok())
}

/// Sets `AXValue` natively on an editable `node` resolved by its `tree_path`.
pub fn set_element_value(
    target: &WindowInfo,
    node: &UiNode,
    text: &str,
) -> Result<bool, ComputerError> {
    ensure_accessibility_trusted()?;
    if node.tree_path.is_empty() {
        return Ok(false);
    }
    let Ok(root) = find_ax_window(target) else {
        return Ok(false);
    };
    let Some(el) = resolve_tree_path(&root, &node.tree_path) else {
        return Ok(false);
    };
    if !element_matches_node(&el, node) {
        return Ok(false);
    }
    if attr_string(&el, "AXSubrole").as_deref() == Some("AXSecureTextField") {
        return Ok(false);
    }
    let role = attr_string(&el, "AXRole").unwrap_or_default();
    if !matches!(
        role.as_str(),
        "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
    ) {
        return Ok(false);
    }
    let Some(cf_val) = cf_string(text) else {
        return Ok(false);
    };
    let _ = set_attr_bool(&el, "AXFocused", true);
    let Some(attr) = cf_string("AXValue") else {
        return Ok(false);
    };
    let err = unsafe { AXUIElementSetAttributeValue(el.as_ptr(), attr.as_ptr(), cf_val.as_ptr()) };
    Ok(err == kAXErrorSuccess)
}

// --- Internal AX helpers -----------------------------------------------------

fn create_system_wide() -> Option<CfRef> {
    unsafe {
        let el = CfRef::from_owned(AXUIElementCreateSystemWide())?;
        let _ = AXUIElementSetMessagingTimeout(el.as_ptr(), AX_TIMEOUT_SECS);
        Some(el)
    }
}

fn create_app(pid: u32) -> Option<CfRef> {
    unsafe {
        let el = CfRef::from_owned(AXUIElementCreateApplication(pid as libc::pid_t))?;
        let _ = AXUIElementSetMessagingTimeout(el.as_ptr(), AX_TIMEOUT_SECS);
        Some(el)
    }
}

fn find_ax_window(target: &WindowInfo) -> Result<CfRef, ComputerError> {
    if target.pid == 0 {
        return Err(ComputerError::NotFound(format!(
            "window {} has no owning process",
            target.id.0
        )));
    }
    let app_el = create_app(target.pid).ok_or_else(|| {
        ComputerError::Failed(format!(
            "failed to create AX application handle for pid {}",
            target.pid
        ))
    })?;
    find_ax_window_in_app(&app_el, target)
}

fn find_ax_window_in_app(app_el: &CfRef, target: &WindowInfo) -> Result<CfRef, ComputerError> {
    let mut ax_windows = copy_element_array(app_el, "AXWindows");
    // Also check focused/main window in case a sheet/dialog is not listed in AXWindows.
    if let Some(focused) = copy_attr(app_el, "AXFocusedWindow") {
        let focused_wid = ax_element_window_id(focused.as_ptr());
        if focused_wid == Some(target.id.0 as u32) {
            return Ok(focused);
        }
        if ax_windows.is_empty() {
            ax_windows.push(focused);
        }
    }

    let candidates: Vec<AxWindowCandidate> = ax_windows
        .iter()
        .map(|el| AxWindowCandidate {
            cg_window_id: ax_element_window_id(el.as_ptr()).map(|w| WindowId(u64::from(w))),
            title: attr_string(el, "AXTitle").unwrap_or_default(),
            bounds: element_bounds(el).unwrap_or_default(),
            minimized: attr_bool(el, "AXMinimized").unwrap_or(false),
        })
        .collect();

    let Some(idx) = match_ax_window(target, &candidates) else {
        return Err(ComputerError::NotFound(format!(
            "no accessible window matched id={} \"{}\" (pid={})",
            target.id.0, target.title, target.pid
        )));
    };
    Ok(ax_windows.swap_remove(idx))
}

fn walk_element(
    el: &CfRef,
    depth: u16,
    path: &mut Vec<usize>,
    query: Option<&str>,
    cap: usize,
    out: &mut Vec<UiNode>,
) {
    if depth > MAX_TREE_DEPTH || out.len() >= cap {
        return;
    }

    let raw_role = attr_string(el, "AXRole").unwrap_or_default();
    let role = normalize_ax_role(&raw_role);
    let name = attr_string(el, "AXTitle")
        .filter(|s| !s.is_empty())
        .or_else(|| attr_string(el, "AXDescription").filter(|s| !s.is_empty()))
        .or_else(|| attr_string(el, "AXHelp").filter(|s| !s.is_empty()))
        .unwrap_or_default();

    let subrole = attr_string(el, "AXSubrole").unwrap_or_default();
    let value = if subrole == "AXSecureTextField" {
        Some("[password]".into())
    } else {
        attr_value_text(el)
    };

    let automation_id = attr_string(el, "AXIdentifier").filter(|s| !s.is_empty());
    let enabled = attr_bool(el, "AXEnabled").unwrap_or(true);
    let focused = attr_bool(el, "AXFocused").unwrap_or(false);

    if let Some(bounds) = element_bounds(el) {
        if !bounds.is_empty() {
            let matches_query = query.is_none_or(|q| {
                name.to_ascii_lowercase().contains(q)
                    || role.to_ascii_lowercase().contains(q)
                    || value
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(q))
                    || automation_id
                        .as_deref()
                        .is_some_and(|id| id.to_ascii_lowercase().contains(q))
            });
            let meaningful = !name.is_empty()
                || value.is_some()
                || automation_id.is_some()
                || depth == 0
                || matches!(
                    role.as_str(),
                    "Button" | "Edit" | "CheckBox" | "RadioButton" | "ComboBox" | "MenuItem" | "Link" | "Tab"
                );
            if matches_query && meaningful {
                let idx = out.len() + 1;
                out.push(UiNode {
                    element_ref: format!("e{idx}"),
                    role,
                    name,
                    value,
                    automation_id,
                    bounds,
                    enabled,
                    focused,
                    depth,
                    tree_path: path.clone(),
                });
            }
        }
    }

    if out.len() >= cap || depth >= MAX_TREE_DEPTH {
        return;
    }

    let children = copy_element_array(el, "AXChildren");
    for (idx, child) in children.into_iter().enumerate() {
        if out.len() >= cap {
            break;
        }
        path.push(idx);
        walk_element(&child, depth + 1, path, query, cap, out);
        path.pop();
    }
}

fn resolve_tree_path(root: &CfRef, path: &[usize]) -> Option<CfRef> {
    let mut current = unsafe { CfRef::from_borrowed(root.as_ptr())? };
    for &idx in path {
        let mut children = copy_element_array(&current, "AXChildren");
        if idx >= children.len() {
            return None;
        }
        current = children.swap_remove(idx);
    }
    Some(current)
}

fn element_matches_node(el: &CfRef, node: &UiNode) -> bool {
    let role = normalize_ax_role(&attr_string(el, "AXRole").unwrap_or_default());
    if !role.eq_ignore_ascii_case(&node.role) {
        return false;
    }
    if let Some(want_id) = &node.automation_id {
        if let Some(got_id) = attr_string(el, "AXIdentifier") {
            if got_id != *want_id {
                return false;
            }
        }
    }
    true
}

fn copy_attr(el: &CfRef, name: &str) -> Option<CfRef> {
    let key = cf_string(name)?;
    let mut val: CFTypeRef = new_null_ref();
    let err = unsafe { AXUIElementCopyAttributeValue(el.as_ptr(), key.as_ptr(), &mut val) };
    if err != kAXErrorSuccess {
        return None;
    }
    unsafe { CfRef::from_owned(val) }
}

fn copy_element_array(el: &CfRef, name: &str) -> Vec<CfRef> {
    let Some(arr) = copy_attr(el, name) else {
        return Vec::new();
    };
    unsafe {
        if CFGetTypeID(arr.as_ptr()) != CFArrayGetTypeID() {
            return Vec::new();
        }
        let ax_type = AXUIElementGetTypeID();
        let count = CFArrayGetCount(arr.as_ptr());
        let mut out = Vec::with_capacity(count.max(0) as usize);
        for i in 0..count {
            let item = CFArrayGetValueAtIndex(arr.as_ptr(), i);
            if !item.is_null() && CFGetTypeID(item) == ax_type {
                if let Some(owned) = CfRef::from_borrowed(item) {
                    out.push(owned);
                }
            }
        }
        out
    }
}

fn attr_string(el: &CfRef, name: &str) -> Option<String> {
    let val = copy_attr(el, name)?;
    unsafe { cf_string_to_rust(val.as_ptr()) }.map(|s| s.trim().to_string())
}

fn attr_value_text(el: &CfRef) -> Option<String> {
    let val = copy_attr(el, "AXValue")?;
    unsafe {
        if let Some(s) = cf_string_to_rust(val.as_ptr()) {
            let trimmed = s.trim();
            return (!trimmed.is_empty()).then(|| truncate_chars(trimmed, 200));
        }
        if let Some(b) = cf_bool(val.as_ptr()) {
            return Some(if b { "true" } else { "false" }.into());
        }
        if let Some(n) = cf_number_f64(val.as_ptr()) {
            if n.fract() == 0.0 {
                return Some(format!("{}", n as i64));
            }
            return Some(format!("{n:.2}"));
        }
    }
    None
}

fn attr_bool(el: &CfRef, name: &str) -> Option<bool> {
    let val = copy_attr(el, name)?;
    unsafe { cf_bool(val.as_ptr()) }
}

fn element_bounds(el: &CfRef) -> Option<Rect> {
    let pos_val = copy_attr(el, "AXPosition")?;
    let size_val = copy_attr(el, "AXSize")?;
    unsafe {
        let ax_val_type = AXValueGetTypeID();
        if CFGetTypeID(pos_val.as_ptr()) != ax_val_type
            || CFGetTypeID(size_val.as_ptr()) != ax_val_type
        {
            return None;
        }
        let mut pt = CGPoint::default();
        let mut sz = CGSize::default();
        let ok_p = AXValueGetValue(
            pos_val.as_ptr(),
            kAXValueTypeCGPoint,
            &mut pt as *mut CGPoint as *mut c_void,
        );
        let ok_s = AXValueGetValue(
            size_val.as_ptr(),
            kAXValueTypeCGSize,
            &mut sz as *mut CGSize as *mut c_void,
        );
        if ok_p == 0 || ok_s == 0 {
            return None;
        }
        Some(Rect {
            x: pt.x.round() as i32,
            y: pt.y.round() as i32,
            width: sz.width.round().max(0.0) as u32,
            height: sz.height.round().max(0.0) as u32,
        })
    }
}

fn set_attr_bool(el: &CfRef, name: &str, value: bool) -> Result<(), i32> {
    let key = cf_string(name).ok_or(-1)?;
    let err = unsafe {
        let cf_b = if value {
            kCFBooleanTrue
        } else {
            kCFBooleanFalse
        };
        AXUIElementSetAttributeValue(el.as_ptr(), key.as_ptr(), cf_b)
    };
    if err == kAXErrorSuccess {
        Ok(())
    } else {
        Err(err)
    }
}

fn set_attr_point(el: &CfRef, name: &str, point: CGPoint) -> Result<(), i32> {
    let key = cf_string(name).ok_or(-1)?;
    let val = unsafe {
        CfRef::from_owned(AXValueCreate(
            kAXValueTypeCGPoint,
            &point as *const CGPoint as *const c_void,
        ))
    }
    .ok_or(-1)?;
    let err = unsafe { AXUIElementSetAttributeValue(el.as_ptr(), key.as_ptr(), val.as_ptr()) };
    if err == kAXErrorSuccess {
        Ok(())
    } else {
        Err(err)
    }
}

fn set_attr_size(el: &CfRef, name: &str, size: CGSize) -> Result<(), i32> {
    let key = cf_string(name).ok_or(-1)?;
    let val = unsafe {
        CfRef::from_owned(AXValueCreate(
            kAXValueTypeCGSize,
            &size as *const CGSize as *const c_void,
        ))
    }
    .ok_or(-1)?;
    let err = unsafe { AXUIElementSetAttributeValue(el.as_ptr(), key.as_ptr(), val.as_ptr()) };
    if err == kAXErrorSuccess {
        Ok(())
    } else {
        Err(err)
    }
}

fn perform_action(el: &CfRef, action: &str) -> Result<(), i32> {
    let key = cf_string(action).ok_or(-1)?;
    let err = unsafe { AXUIElementPerformAction(el.as_ptr(), key.as_ptr()) };
    if err == kAXErrorSuccess {
        Ok(())
    } else {
        Err(err)
    }
}
