//! Native Windows UI Automation (Accessibility Tree) inspection and semantic control.
//!
//! Uses COM `IUIAutomation` directly from Rust so models can read buttons, inputs,
//! menus, tabs, and text labels by semantic ref (`e1`, `e2`, ...) without guessing
//! coordinates from raw screenshots. Password fields are always redacted.

use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{HWND, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_AppBarControlTypeId, UIA_ButtonControlTypeId,
    UIA_CalendarControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_CustomControlTypeId, UIA_DataGridControlTypeId, UIA_DataItemControlTypeId,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_GroupControlTypeId,
    UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId, UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId, UIA_InvokePatternId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_MenuBarControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
    UIA_PaneControlTypeId, UIA_ProgressBarControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_ScrollBarControlTypeId, UIA_SelectionItemPatternId, UIA_SemanticZoomControlTypeId,
    UIA_SeparatorControlTypeId, UIA_SliderControlTypeId, UIA_SpinnerControlTypeId,
    UIA_SplitButtonControlTypeId, UIA_StatusBarControlTypeId, UIA_TabControlTypeId,
    UIA_TabItemControlTypeId, UIA_TableControlTypeId, UIA_TextControlTypeId,
    UIA_ThumbControlTypeId, UIA_TitleBarControlTypeId, UIA_TogglePatternId,
    UIA_ToolBarControlTypeId, UIA_ToolTipControlTypeId, UIA_TreeControlTypeId,
    UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId, UIA_CONTROLTYPE_ID,
};

use super::{ComputerError, Rect, UiNode, WindowId};

/// Maximum traversal depth in the UI Automation tree.
const MAX_DEPTH: usize = 16;

/// Upper bound on total elements inspected during one snapshot so huge webviews
/// or virtualized grids never stall a turn.
const MAX_VISITED: usize = 3_000;

/// Maximum length of a control value reported in a snapshot line.
const MAX_VALUE_CHARS: usize = 200;

/// Ensures `CoUninitialize` runs only when this call initialized COM.
struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn enter() -> Self {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let should_uninit = hr == S_OK || hr == S_FALSE;
        ComGuard { should_uninit }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn create_automation() -> Result<IUIAutomation, ComputerError> {
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| ComputerError::Failed(format!("failed to initialize UI Automation: {e}")))
}

fn element_for_window(
    automation: &IUIAutomation,
    hwnd: WindowId,
) -> Result<IUIAutomationElement, ComputerError> {
    let raw = HWND(hwnd.0 as usize as *mut core::ffi::c_void);
    unsafe { automation.ElementFromHandle(raw) }
        .map_err(|e| ComputerError::NotFound(format!("could not access window {}: {e}", hwnd.0)))
}

/// Inspects the accessibility tree of `hwnd` (or the foreground window if `None`).
pub fn inspect_tree(
    hwnd: WindowId,
    query: Option<&str>,
    max_nodes: usize,
) -> Result<Vec<UiNode>, ComputerError> {
    let _com = ComGuard::enter();
    let automation = create_automation()?;
    let root = element_for_window(&automation, hwnd)?;
    let walker = unsafe { automation.ControlViewWalker() }
        .map_err(|e| ComputerError::Failed(format!("failed to get UIA tree walker: {e}")))?;

    let query_lower = query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_ascii_lowercase);
    let cap = max_nodes.clamp(1, 600);

    let mut nodes = Vec::new();
    let mut visited = 0usize;
    let mut path = Vec::new();
    walk(
        &walker,
        &root,
        0,
        &mut path,
        query_lower.as_deref(),
        cap,
        &mut visited,
        &mut nodes,
    );
    Ok(nodes)
}

#[allow(clippy::too_many_arguments)]
fn walk(
    walker: &IUIAutomationTreeWalker,
    element: &IUIAutomationElement,
    depth: usize,
    path: &mut Vec<usize>,
    query: Option<&str>,
    max_nodes: usize,
    visited: &mut usize,
    out: &mut Vec<UiNode>,
) {
    if depth > MAX_DEPTH || out.len() >= max_nodes || *visited >= MAX_VISITED {
        return;
    }
    *visited += 1;

    if let Some(node) = read_node(element, depth, path, out.len() + 1) {
        let matches = match query {
            None => true,
            Some(q) => {
                node.name.to_ascii_lowercase().contains(q)
                    || node.role.to_ascii_lowercase().contains(q)
                    || node
                        .value
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(q))
                    || node
                        .automation_id
                        .as_deref()
                        .is_some_and(|id| id.to_ascii_lowercase().contains(q))
            }
        };
        if matches {
            out.push(node);
            if out.len() >= max_nodes {
                return;
            }
        }
    }

    if depth == MAX_DEPTH {
        return;
    }

    let Ok(mut child) = (unsafe { walker.GetFirstChildElement(element) }) else {
        return;
    };
    let mut index = 0usize;
    loop {
        if out.len() >= max_nodes || *visited >= MAX_VISITED {
            break;
        }
        path.push(index);
        walk(
            walker,
            &child,
            depth + 1,
            path,
            query,
            max_nodes,
            visited,
            out,
        );
        path.pop();

        match unsafe { walker.GetNextSiblingElement(&child) } {
            Ok(next) => {
                child = next;
                index += 1;
            }
            Err(_) => break,
        }
    }
}

fn read_node(
    element: &IUIAutomationElement,
    depth: usize,
    path: &[usize],
    seq: usize,
) -> Option<UiNode> {
    let offscreen = unsafe { element.CurrentIsOffscreen() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    if offscreen {
        return None;
    }

    let rect = unsafe { element.CurrentBoundingRectangle() }.ok()?;
    let width = (rect.right - rect.left).max(0) as u32;
    let height = (rect.bottom - rect.top).max(0) as u32;
    if width == 0 || height == 0 {
        return None;
    }

    let control_type = unsafe { element.CurrentControlType() }.ok()?;
    let role = role_name(control_type).to_string();

    let name = unsafe { element.CurrentName() }
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default();
    let automation_id = unsafe { element.CurrentAutomationId() }
        .ok()
        .map(|s| s.to_string().trim().to_string())
        .filter(|s| !s.is_empty());

    let is_password = unsafe { element.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let value = if is_password {
        Some("[password]".to_string())
    } else {
        read_value(element)
    };

    let enabled = unsafe { element.CurrentIsEnabled() }
        .map(|b| b.as_bool())
        .unwrap_or(true);
    let focused = unsafe { element.CurrentHasKeyboardFocus() }
        .map(|b| b.as_bool())
        .unwrap_or(false);

    // Skip unnamed structural containers that carry no semantic information,
    // while still keeping the root window (depth 0) and interactive controls.
    let container_noise = matches!(
        role.as_str(),
        "Pane" | "Group" | "Custom" | "Separator" | "Thumb" | "ScrollBar" | "Image"
    );
    if depth > 0 && container_noise && name.is_empty() && value.is_none() && !focused {
        return None;
    }

    Some(UiNode {
        element_ref: format!("e{seq}"),
        role,
        name: truncate(&name, 140),
        value,
        automation_id: automation_id.map(|id| truncate(&id, 80)),
        bounds: Rect {
            x: rect.left,
            y: rect.top,
            width,
            height,
        },
        enabled,
        focused,
        depth: depth as u16,
        tree_path: path.to_vec(),
    })
}

fn read_value(element: &IUIAutomationElement) -> Option<String> {
    let unknown = unsafe { element.GetCurrentPattern(UIA_ValuePatternId) }.ok()?;
    let pattern: IUIAutomationValuePattern = unknown.cast().ok()?;
    let raw = unsafe { pattern.CurrentValue() }.ok()?.to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(truncate(trimmed, MAX_VALUE_CHARS))
    }
}

fn locate_by_path(
    automation: &IUIAutomation,
    hwnd: WindowId,
    node: &UiNode,
) -> Result<Option<IUIAutomationElement>, ComputerError> {
    let root = element_for_window(automation, hwnd)?;
    let walker = unsafe { automation.ControlViewWalker() }
        .map_err(|e| ComputerError::Failed(format!("failed to get UIA tree walker: {e}")))?;

    let mut current = root;
    for &step in &node.tree_path {
        let Ok(mut child) = (unsafe { walker.GetFirstChildElement(&current) }) else {
            return Ok(None);
        };
        for _ in 0..step {
            match unsafe { walker.GetNextSiblingElement(&child) } {
                Ok(next) => child = next,
                Err(_) => return Ok(None),
            }
        }
        current = child;
    }

    // Confirm role, name, automation_id, and enabled state before acting so a
    // layout shift cannot invoke a wrong or disabled button.
    let actual_role = unsafe { current.CurrentControlType() }
        .map(role_name)
        .unwrap_or("");
    let actual_name = unsafe { current.CurrentName() }
        .map(|s| truncate(s.to_string().trim(), 140))
        .unwrap_or_default();
    if actual_role != node.role || (!node.name.is_empty() && actual_name != node.name) {
        return Ok(None);
    }
    if let Some(expected_id) = &node.automation_id {
        let actual_id = unsafe { current.CurrentAutomationId() }
            .ok()
            .map(|s| truncate(s.to_string().trim(), 80))
            .filter(|s| !s.is_empty());
        if actual_id.as_deref() != Some(expected_id.as_str()) {
            return Ok(None);
        }
    }
    let enabled = unsafe { current.CurrentIsEnabled() }
        .map(|b| b.as_bool())
        .unwrap_or(true);
    if !enabled {
        return Err(ComputerError::InvalidInput(format!(
            "control {} ({}) is disabled",
            node.element_ref, node.name
        )));
    }

    Ok(Some(current))
}

/// Attempts native UIA Invoke / Toggle / SelectionItem on `node`.
pub fn invoke_element(hwnd: WindowId, node: &UiNode) -> Result<bool, ComputerError> {
    let _com = ComGuard::enter();
    let automation = create_automation()?;
    let Some(element) = locate_by_path(&automation, hwnd, node)? else {
        return Ok(false);
    };

    if let Ok(unknown) = unsafe { element.GetCurrentPattern(UIA_InvokePatternId) } {
        if let Ok(pattern) = unknown.cast::<IUIAutomationInvokePattern>() {
            if unsafe { pattern.Invoke() }.is_ok() {
                return Ok(true);
            }
        }
    }
    if let Ok(unknown) = unsafe { element.GetCurrentPattern(UIA_TogglePatternId) } {
        if let Ok(pattern) = unknown.cast::<IUIAutomationTogglePattern>() {
            if unsafe { pattern.Toggle() }.is_ok() {
                return Ok(true);
            }
        }
    }
    if let Ok(unknown) = unsafe { element.GetCurrentPattern(UIA_SelectionItemPatternId) } {
        if let Ok(pattern) = unknown.cast::<IUIAutomationSelectionItemPattern>() {
            if unsafe { pattern.Select() }.is_ok() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Attempts native UIA `ValuePattern::SetValue` on `node`.
pub fn set_element_value(hwnd: WindowId, node: &UiNode, text: &str) -> Result<bool, ComputerError> {
    let _com = ComGuard::enter();
    let automation = create_automation()?;
    let Some(element) = locate_by_path(&automation, hwnd, node)? else {
        return Ok(false);
    };

    let Ok(unknown) = (unsafe { element.GetCurrentPattern(UIA_ValuePatternId) }) else {
        return Ok(false);
    };
    let Ok(pattern) = unknown.cast::<IUIAutomationValuePattern>() else {
        return Ok(false);
    };
    if unsafe { pattern.CurrentIsReadOnly() }
        .map(|b| b.as_bool())
        .unwrap_or(false)
    {
        return Err(ComputerError::InvalidInput(format!(
            "control {} ({}) is read-only",
            node.element_ref, node.name
        )));
    }
    let _ = unsafe { element.SetFocus() };
    let bstr = BSTR::from(text);
    Ok(unsafe { pattern.SetValue(&bstr) }.is_ok())
}

#[allow(non_upper_case_globals)]
fn role_name(id: UIA_CONTROLTYPE_ID) -> &'static str {
    match id {
        UIA_ButtonControlTypeId => "Button",
        UIA_CalendarControlTypeId => "Calendar",
        UIA_CheckBoxControlTypeId => "CheckBox",
        UIA_ComboBoxControlTypeId => "ComboBox",
        UIA_EditControlTypeId => "Edit",
        UIA_HyperlinkControlTypeId => "Hyperlink",
        UIA_ImageControlTypeId => "Image",
        UIA_ListItemControlTypeId => "ListItem",
        UIA_ListControlTypeId => "List",
        UIA_MenuControlTypeId => "Menu",
        UIA_MenuBarControlTypeId => "MenuBar",
        UIA_MenuItemControlTypeId => "MenuItem",
        UIA_ProgressBarControlTypeId => "ProgressBar",
        UIA_RadioButtonControlTypeId => "RadioButton",
        UIA_ScrollBarControlTypeId => "ScrollBar",
        UIA_SliderControlTypeId => "Slider",
        UIA_SpinnerControlTypeId => "Spinner",
        UIA_StatusBarControlTypeId => "StatusBar",
        UIA_TabControlTypeId => "Tab",
        UIA_TabItemControlTypeId => "TabItem",
        UIA_TextControlTypeId => "Text",
        UIA_ToolBarControlTypeId => "ToolBar",
        UIA_ToolTipControlTypeId => "ToolTip",
        UIA_TreeControlTypeId => "Tree",
        UIA_TreeItemControlTypeId => "TreeItem",
        UIA_CustomControlTypeId => "Custom",
        UIA_GroupControlTypeId => "Group",
        UIA_ThumbControlTypeId => "Thumb",
        UIA_DataGridControlTypeId => "DataGrid",
        UIA_DataItemControlTypeId => "DataItem",
        UIA_DocumentControlTypeId => "Document",
        UIA_SplitButtonControlTypeId => "SplitButton",
        UIA_WindowControlTypeId => "Window",
        UIA_PaneControlTypeId => "Pane",
        UIA_HeaderControlTypeId => "Header",
        UIA_HeaderItemControlTypeId => "HeaderItem",
        UIA_TableControlTypeId => "Table",
        UIA_TitleBarControlTypeId => "TitleBar",
        UIA_SeparatorControlTypeId => "Separator",
        UIA_SemanticZoomControlTypeId => "SemanticZoom",
        UIA_AppBarControlTypeId => "AppBar",
        _ => "Control",
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    let single_line = text.replace(['\r', '\n'], " ");
    let mut chars = single_line.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}
