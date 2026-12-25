//! Deterministic mock Computer Use backend for unit and session tests.
//!
//! Never touches the host mouse, keyboard, or windows during `cargo test`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::keys::{Key, KeyChord, Modifier};
use super::{
    ComputerBackend, ComputerError, MonitorInfo, MouseButton, Point, RawScreenshot, Rect,
    TypeMethod, UiNode, WindowAction, WindowId, WindowInfo,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedAction {
    MoveMouse(i32, i32),
    MouseDown(MouseButton),
    MouseUp(MouseButton),
    MouseClick {
        x: i32,
        y: i32,
        button: MouseButton,
        clicks: u8,
        modifiers: Vec<Modifier>,
    },
    MouseDrag {
        points: Vec<Point>,
        button: MouseButton,
    },
    MouseScroll {
        x: Option<i32>,
        y: Option<i32>,
        dx: i32,
        dy: i32,
    },
    KeyChord {
        chord: String,
        repeat: u8,
    },
    KeyDown(String),
    KeyUp(String),
    TypeText {
        text: String,
        method: TypeMethod,
    },
    InvokeElement(WindowId, String),
    SetElementValue(WindowId, String, String),
    LaunchApp(String, Vec<String>),
    WindowAction(WindowId, WindowAction),
    MoveResizeWindow(WindowId, Rect),
    SendWindowToBack(WindowId),
    ReleaseAllInputs,
}

pub struct MockComputerBackend {
    pub monitors: Mutex<Vec<MonitorInfo>>,
    pub windows: Mutex<Vec<WindowInfo>>,
    /// Related dialog/popup windows associated with a parent window id.
    pub popups: Mutex<Vec<(WindowId, WindowInfo)>>,
    pub nodes: Mutex<Vec<UiNode>>,
    /// Optional per-window accessibility tree overrides (e.g. for modal dialogs).
    pub window_nodes: Mutex<std::collections::HashMap<WindowId, Vec<UiNode>>>,
    pub cursor: Mutex<Point>,
    pub actions: Mutex<Vec<RecordedAction>>,
    pub invoke_natively: AtomicBool,
    pub set_value_natively: AtomicBool,
    pub escape: AtomicBool,
}

impl Default for MockComputerBackend {
    fn default() -> Self {
        MockComputerBackend {
            monitors: Mutex::new(vec![MonitorInfo {
                index: 0,
                name: "DISPLAY1".into(),
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 3840,
                    height: 2160,
                },
                work_area: Rect {
                    x: 0,
                    y: 0,
                    width: 3840,
                    height: 2100,
                },
                scale_percent: 150,
                primary: true,
            }]),
            windows: Mutex::new(vec![WindowInfo {
                id: WindowId(1001),
                title: "Untitled - Notepad".into(),
                class_name: "Notepad".into(),
                process_name: "notepad.exe".into(),
                pid: 4242,
                bounds: Rect {
                    x: 200,
                    y: 120,
                    width: 1200,
                    height: 800,
                },
                focused: true,
                minimized: false,
                maximized: false,
            }]),
            popups: Mutex::new(Vec::new()),
            nodes: Mutex::new(vec![
                UiNode {
                    element_ref: "e1".into(),
                    role: "Window".into(),
                    name: "Untitled - Notepad".into(),
                    value: None,
                    automation_id: None,
                    bounds: Rect {
                        x: 200,
                        y: 120,
                        width: 1200,
                        height: 800,
                    },
                    enabled: true,
                    focused: false,
                    depth: 0,
                    tree_path: vec![],
                },
                UiNode {
                    element_ref: "e2".into(),
                    role: "Edit".into(),
                    name: "Text Editor".into(),
                    value: Some("Hello".into()),
                    automation_id: Some("Editor".into()),
                    bounds: Rect {
                        x: 210,
                        y: 180,
                        width: 1180,
                        height: 700,
                    },
                    enabled: true,
                    focused: true,
                    depth: 1,
                    tree_path: vec![0],
                },
                UiNode {
                    element_ref: "e3".into(),
                    role: "Button".into(),
                    name: "Save".into(),
                    value: None,
                    automation_id: Some("BtnSave".into()),
                    bounds: Rect {
                        x: 240,
                        y: 140,
                        width: 80,
                        height: 30,
                    },
                    enabled: true,
                    focused: false,
                    depth: 1,
                    tree_path: vec![1],
                },
            ]),
            window_nodes: Mutex::new(std::collections::HashMap::new()),
            cursor: Mutex::new(Point { x: 500, y: 400 }),
            actions: Mutex::new(Vec::new()),
            invoke_natively: AtomicBool::new(false),
            set_value_natively: AtomicBool::new(true),
            escape: AtomicBool::new(false),
        }
    }
}

impl MockComputerBackend {
    pub fn recorded(&self) -> Vec<RecordedAction> {
        self.actions.lock().unwrap().clone()
    }
}

impl ComputerBackend for MockComputerBackend {
    fn list_monitors(&self) -> Result<Vec<MonitorInfo>, ComputerError> {
        Ok(self.monitors.lock().unwrap().clone())
    }

    fn cursor_position(&self) -> Result<Point, ComputerError> {
        Ok(*self.cursor.lock().unwrap())
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, ComputerError> {
        Ok(self.windows.lock().unwrap().clone())
    }

    fn related_popup_windows(&self, id: WindowId) -> Result<Vec<WindowInfo>, ComputerError> {
        Ok(self
            .popups
            .lock()
            .unwrap()
            .iter()
            .filter(|(owner, w)| *owner == id && !w.minimized && !w.bounds.is_empty())
            .map(|(_, w)| w.clone())
            .collect())
    }

    fn foreground_window(&self) -> Result<Option<WindowInfo>, ComputerError> {
        Ok(self
            .windows
            .lock()
            .unwrap()
            .iter()
            .find(|w| w.focused)
            .cloned())
    }

    fn capture_rect(&self, rect: Rect) -> Result<RawScreenshot, ComputerError> {
        let w = rect.width.clamp(16, 640);
        let h = rect.height.clamp(16, 360);
        let png = crate::picture::tests::png(w, h);
        Ok(RawScreenshot {
            png,
            bounds: rect,
            width: w,
            height: h,
        })
    }

    fn capture_window(&self, id: WindowId) -> Result<RawScreenshot, ComputerError> {
        let win = self
            .windows
            .lock()
            .unwrap()
            .iter()
            .find(|w| w.id == id)
            .cloned()
            .ok_or_else(|| ComputerError::NotFound(format!("window {} not found", id.0)))?;
        self.capture_rect(win.bounds)
    }

    fn accessibility_tree(
        &self,
        window: Option<WindowId>,
        query: Option<&str>,
        max_nodes: usize,
    ) -> Result<Vec<UiNode>, ComputerError> {
        let override_nodes = window.and_then(|id| self.window_nodes.lock().unwrap().get(&id).cloned());
        let fallback = self.nodes.lock().unwrap();
        let slice: &[UiNode] = override_nodes.as_deref().unwrap_or(&fallback);
        let q = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        Ok(slice
            .iter()
            .filter(|n| match &q {
                None => true,
                Some(q) => {
                    n.name.to_ascii_lowercase().contains(q)
                        || n.role.to_ascii_lowercase().contains(q)
                        || n.value
                            .as_deref()
                            .is_some_and(|v| v.to_ascii_lowercase().contains(q))
                }
            })
            .take(max_nodes)
            .cloned()
            .collect())
    }

    fn invoke_element(&self, window: WindowId, node: &UiNode) -> Result<bool, ComputerError> {
        if self.invoke_natively.load(Ordering::Relaxed) {
            self.actions
                .lock()
                .unwrap()
                .push(RecordedAction::InvokeElement(
                    window,
                    node.element_ref.clone(),
                ));
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn set_element_value(
        &self,
        window: WindowId,
        node: &UiNode,
        text: &str,
    ) -> Result<bool, ComputerError> {
        if self.set_value_natively.load(Ordering::Relaxed) {
            self.actions
                .lock()
                .unwrap()
                .push(RecordedAction::SetElementValue(
                    window,
                    node.element_ref.clone(),
                    text.to_string(),
                ));
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn move_mouse(&self, x: i32, y: i32) -> Result<(), ComputerError> {
        *self.cursor.lock().unwrap() = Point { x, y };
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MoveMouse(x, y));
        Ok(())
    }

    fn mouse_down(&self, button: MouseButton) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MouseDown(button));
        Ok(())
    }

    fn mouse_up(&self, button: MouseButton) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MouseUp(button));
        Ok(())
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
        if abort() || self.escape_pressed() {
            return Err(ComputerError::Escaped);
        }
        *self.cursor.lock().unwrap() = Point { x, y };
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MouseClick {
                x,
                y,
                button,
                clicks,
                modifiers: modifiers.to_vec(),
            });
        Ok(())
    }

    fn mouse_drag(
        &self,
        points: &[Point],
        button: MouseButton,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        if abort() || self.escape_pressed() {
            return Err(ComputerError::Escaped);
        }
        if let Some(last) = points.last() {
            *self.cursor.lock().unwrap() = *last;
        }
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MouseDrag {
                points: points.to_vec(),
                button,
            });
        Ok(())
    }

    fn mouse_scroll(
        &self,
        x: Option<i32>,
        y: Option<i32>,
        dx: i32,
        dy: i32,
    ) -> Result<(), ComputerError> {
        if let (Some(x), Some(y)) = (x, y) {
            *self.cursor.lock().unwrap() = Point { x, y };
        }
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MouseScroll { x, y, dx, dy });
        Ok(())
    }

    fn key_chord(
        &self,
        chord: &KeyChord,
        repeat: u8,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        if abort() || self.escape_pressed() {
            return Err(ComputerError::Escaped);
        }
        self.actions.lock().unwrap().push(RecordedAction::KeyChord {
            chord: chord.to_string(),
            repeat,
        });
        Ok(())
    }

    fn key_down(&self, key: Key) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::KeyDown(key.display_name()));
        Ok(())
    }

    fn key_up(&self, key: Key) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::KeyUp(key.display_name()));
        Ok(())
    }

    fn type_text(
        &self,
        text: &str,
        method: TypeMethod,
        abort: &dyn Fn() -> bool,
    ) -> Result<(), ComputerError> {
        if abort() || self.escape_pressed() {
            return Err(ComputerError::Escaped);
        }
        self.actions.lock().unwrap().push(RecordedAction::TypeText {
            text: text.to_string(),
            method,
        });
        Ok(())
    }

    fn launch_app(&self, app: &str, args: &[String]) -> Result<Option<u32>, ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::LaunchApp(app.to_string(), args.to_vec()));
        let mut windows = self.windows.lock().unwrap();
        let pid = 9000 + windows.len() as u32;
        for w in windows.iter_mut() {
            w.focused = false;
        }
        let next_id = WindowId(2000 + windows.len() as u64);
        windows.push(WindowInfo {
            id: next_id,
            title: format!("{app} Window"),
            class_name: "MockApp".into(),
            process_name: app.to_string(),
            pid,
            bounds: Rect {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            },
            focused: true,
            minimized: false,
            maximized: false,
        });
        Ok(Some(pid))
    }

    fn window_action(&self, id: WindowId, action: WindowAction) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::WindowAction(id, action));
        let mut windows = self.windows.lock().unwrap();
        if !windows.iter().any(|w| w.id == id) {
            return Err(ComputerError::NotFound(format!("window {} not found", id.0)));
        }
        match action {
            WindowAction::Focus => {
                for w in windows.iter_mut() {
                    w.focused = w.id == id;
                    if w.id == id {
                        w.minimized = false;
                    }
                }
            }
            WindowAction::Minimize => {
                if let Some(w) = windows.iter_mut().find(|w| w.id == id) {
                    w.minimized = true;
                    w.focused = false;
                }
            }
            WindowAction::Maximize => {
                if let Some(w) = windows.iter_mut().find(|w| w.id == id) {
                    w.maximized = true;
                    w.minimized = false;
                }
            }
            WindowAction::Restore => {
                if let Some(w) = windows.iter_mut().find(|w| w.id == id) {
                    w.minimized = false;
                    w.maximized = false;
                }
            }
            WindowAction::Close => {
                windows.retain(|w| w.id != id);
            }
        }
        Ok(())
    }

    fn move_resize_window(&self, id: WindowId, rect: Rect) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::MoveResizeWindow(id, rect));
        let mut windows = self.windows.lock().unwrap();
        let Some(w) = windows.iter_mut().find(|w| w.id == id) else {
            return Err(ComputerError::NotFound(format!("window {} not found", id.0)));
        };
        w.bounds = rect;
        Ok(())
    }

    fn send_window_to_back(&self, id: WindowId) -> Result<(), ComputerError> {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::SendWindowToBack(id));
        let mut windows = self.windows.lock().unwrap();
        if let Some(w) = windows.iter_mut().find(|w| w.id == id) {
            w.focused = false;
        }
        Ok(())
    }

    fn escape_pressed(&self) -> bool {
        self.escape.load(Ordering::Relaxed)
    }

    fn release_all_inputs(&self) {
        self.actions
            .lock()
            .unwrap()
            .push(RecordedAction::ReleaseAllInputs);
    }
}
