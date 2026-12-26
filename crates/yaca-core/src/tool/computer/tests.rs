use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::json;

use crate::computer::mock::{MockComputerBackend, RecordedAction};
use crate::computer::state::ComputerState;
use crate::computer::{ComputerDriver, MouseButton, Point, Rect, TypeMethod, WindowAction, WindowId};
use crate::error::ToolError;
use crate::event::AgentEvent;
use crate::intent::{Intent, Mode};
use crate::permission::{PermissionAnswer, PermissionKind};
use crate::provider::mock::{script_text, script_tool_call, MockProvider, Turn};
use crate::testutil::TempDir;
use crate::tool::tests_support::ctx_for;
use crate::tool::Tool;
use crate::{spawn, Command, SessionConfig};

use super::act::ComputerAct;
use super::observe::ComputerObserve;
use super::window::ComputerWindow;

fn setup() -> (TempDir, Arc<MockComputerBackend>, Arc<ComputerState>) {
    let dir = TempDir::new();
    let backend = Arc::new(MockComputerBackend::default());
    let state = Arc::new(ComputerState::new(backend.clone()));
    (dir, backend, state)
}

#[tokio::test]
async fn observe_monitors_windows_and_snapshot_records_coordinate_map_and_stashes_image() {
    let (dir, _backend, state) = setup();
    let (ctx, _ws) = ctx_for(&dir);
    let observe = ComputerObserve::new(state.clone());

    let mons = observe
        .run(&ctx, json!({ "action": "monitors" }))
        .await
        .unwrap();
    assert!(mons.text.contains("DISPLAY1"));
    assert!(mons.text.contains("3840×2160"));
    assert_eq!(mons.meta.items, Some(1));

    let wins = observe
        .run(&ctx, json!({ "action": "windows", "filter": "notepad" }))
        .await
        .unwrap();
    assert!(wins.text.contains("Untitled - Notepad"));
    assert!(wins.text.contains("id=1001"));

    let snap = observe
        .run(&ctx, json!({ "action": "snapshot", "window_id": 1001 }))
        .await
        .unwrap();
    assert!(snap.text.contains("observation_id: obs_1"));
    assert!(snap.text.contains("e2 [Edit] \"Text Editor\" value=\"Hello\""));
    assert!(snap.text.contains("e3 [Button] \"Save\""));
    assert_eq!(snap.pictures.len(), 1);
    assert_eq!(snap.meta.pictures.len(), 1);
    let rel = &snap.meta.pictures[0];
    assert!(
        rel.starts_with(".yaca/cu/"),
        "CU screenshots must be saved in .yaca/cu/, got {rel}"
    );
    assert!(
        snap.text.contains(&format!("screenshot_path: {rel}")),
        "observation output must expose screenshot_path to the model"
    );
    assert!(dir.path().join(rel).is_file());

    // The model must be able to read the saved screenshot later with Read.
    let read_img = crate::tool::read_file::ReadFile
        .run(&ctx, json!({ "path": rel }))
        .await
        .unwrap();
    assert_eq!(read_img.pictures.len(), 1);
    assert_eq!(read_img.meta.pictures, vec![rel.to_string()]);
}

#[tokio::test]
async fn snapshot_captures_window_and_owned_dialog_excluding_taskbar() {
    use crate::computer::{UiNode, WindowInfo};

    let (dir, backend, state) = setup();
    // Resize Notepad so it extends down to y=2160 (overlapping the mock taskbar y=2100..2160).
    {
        let mut wins = backend.windows.lock().unwrap();
        wins[0].bounds = Rect {
            x: 200,
            y: 120,
            width: 1200,
            height: 2040,
        };
    }
    // Attach an Office-style confirmation dialog extending slightly past Notepad's right edge.
    let dlg = WindowInfo {
        id: WindowId(2002),
        title: "Microsoft Word".into(),
        class_name: "#32770".into(),
        process_name: "notepad.exe".into(),
        pid: 4242,
        bounds: Rect {
            x: 1250,
            y: 420,
            width: 450,
            height: 200,
        },
        focused: true,
        minimized: false,
        maximized: false,
    };
    backend.popups.lock().unwrap().push((WindowId(1001), dlg));
    backend.window_nodes.lock().unwrap().insert(
        WindowId(2002),
        vec![UiNode {
            element_ref: "e1".into(),
            role: "Button".into(),
            name: "Don't Save".into(),
            value: None,
            automation_id: Some("BtnDontSave".into()),
            bounds: Rect {
                x: 1420,
                y: 540,
                width: 100,
                height: 32,
            },
            enabled: true,
            focused: true,
            depth: 1,
            tree_path: vec![0],
        }],
    );

    let (ctx, _ws) = ctx_for(&dir);
    let observe = ComputerObserve::new(state.clone());
    let snap = observe
        .run(&ctx, json!({ "action": "snapshot" }))
        .await
        .unwrap();

    // Capture must include both Notepad (x=200..1400) and the dialog (x=1250..1700),
    // and clip bottom to work_area.bottom() = 2100 (excluding the taskbar 2100..2160).
    let obs = state.observation(None).unwrap();
    assert_eq!(obs.capture_bounds.x, 200);
    assert_eq!(obs.capture_bounds.y, 120);
    assert_eq!(obs.capture_bounds.right(), 1700);
    assert_eq!(obs.capture_bounds.bottom(), 2100);
    assert!(snap.text.contains("active_dialog: \"Microsoft Word\""));
    assert!(snap.text.contains("e1 [Button] \"Don't Save\""));
}

#[tokio::test]
async fn act_clicks_by_ref_and_by_scaled_screenshot_coordinates() {
    let (dir, backend, state) = setup();
    let (ctx, _ws) = ctx_for(&dir);
    let observe = ComputerObserve::new(state.clone());
    let act = ComputerAct::new(state.clone());

    // Capture full 4K monitor (mock produces 640×360 PNG over 3840×2160 physical rect).
    let snap = observe
        .run(&ctx, json!({ "action": "snapshot", "monitor": 0 }))
        .await
        .unwrap();
    assert!(snap.text.contains("observation_id: obs_1"));

    // Click element by semantic ref (`e3` = Save button at screen (240,140 80×30) -> center (280,155)).
    let res = act
        .run(
            &ctx,
            json!({
                "action": "click",
                "observation_id": "obs_1",
                "ref": "e3",
                "observe": false
            }),
        )
        .await
        .unwrap();
    assert!(res.text.contains("e3 [Button] \"Save\""));
    assert_eq!(
        backend.recorded(),
        vec![RecordedAction::MouseClick {
            x: 280,
            y: 155,
            button: MouseButton::Left,
            clicks: 1,
            modifiers: vec![],
        }]
    );

    // Click center of the 640×360 image -> maps to physical 4K center (1920, 1080).
    backend.actions.lock().unwrap().clear();
    act.run(
        &ctx,
        json!({
            "action": "double_click",
            "observation_id": "obs_1",
            "x": 320,
            "y": 180,
            "observe": false
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        backend.recorded(),
        vec![RecordedAction::MouseClick {
            x: 1920,
            y: 1080,
            button: MouseButton::Left,
            clicks: 2,
            modifiers: vec![],
        }]
    );
}

#[tokio::test]
async fn act_prefers_native_uia_invoke_and_value_pattern_when_supported() {
    let (dir, backend, state) = setup();
    backend.invoke_natively.store(true, Ordering::Relaxed);
    backend.set_value_natively.store(true, Ordering::Relaxed);
    let (ctx, _ws) = ctx_for(&dir);

    let observe = ComputerObserve::new(state.clone());
    let act = ComputerAct::new(state.clone());
    observe
        .run(&ctx, json!({ "action": "snapshot", "window_id": 1001 }))
        .await
        .unwrap();

    act.run(
        &ctx,
        json!({ "action": "click", "ref": "e3", "observe": false }),
    )
    .await
    .unwrap();
    act.run(
        &ctx,
        json!({ "action": "set_value", "name": "Text Editor", "role": "Edit", "text": "Привет!", "observe": false }),
    )
    .await
    .unwrap();

    assert_eq!(
        backend.recorded(),
        vec![
            RecordedAction::InvokeElement(WindowId(1001), "e3".into()),
            RecordedAction::SetElementValue(WindowId(1001), "e2".into(), "Привет!".into()),
        ]
    );
}

#[tokio::test]
async fn act_batch_executes_steps_and_supports_curve_drag_type_and_key() {
    let (dir, backend, state) = setup();
    let (ctx, _ws) = ctx_for(&dir);
    let observe = ComputerObserve::new(state.clone());
    let act = ComputerAct::new(state.clone());
    observe
        .run(&ctx, json!({ "action": "snapshot", "monitor": 0 }))
        .await
        .unwrap();

    let out = act
        .run(
            &ctx,
            json!({
                "action": "batch",
                "step_delay_ms": 0,
                "observe": false,
                "steps": [
                    { "action": "type", "ref": "e2", "clear": true, "text": "hello", "method": "unicode", "submit": true },
                    { "action": "key", "keys": "Ctrl+s" },
                    { "action": "drag", "points": [[0, 0], [320, 180], [640, 360]] }
                ]
            }),
        )
        .await
        .unwrap();
    assert!(out.text.contains("batch completed (3 steps)"));

    let actions = backend.recorded();
    assert!(actions.contains(&RecordedAction::TypeText {
        text: "hello".into(),
        method: TypeMethod::Unicode,
    }));
    assert!(actions.contains(&RecordedAction::KeyChord {
        chord: "Ctrl+s".into(),
        repeat: 1,
    }));
    assert!(actions.contains(&RecordedAction::MouseDrag {
        points: vec![
            Point { x: 0, y: 0 },
            Point { x: 1920, y: 1080 },
            Point { x: 3839, y: 2159 },
        ],
        button: MouseButton::Left,
    }));
}

#[tokio::test]
async fn hardware_escape_aborts_immediately_and_releases_held_inputs() {
    let (dir, backend, state) = setup();
    let (ctx, _ws) = ctx_for(&dir);
    let act = ComputerAct::new(state.clone());

    act.run(
        &ctx,
        json!({ "action": "key_down", "keys": "Shift", "observe": false }),
    )
    .await
    .unwrap();
    act.run(
        &ctx,
        json!({ "action": "mouse_down", "button": "left", "observe": false }),
    )
    .await
    .unwrap();

    backend.escape.store(true, Ordering::Relaxed);
    let err = act
        .run(
            &ctx,
            json!({ "action": "key", "keys": "Enter", "observe": false }),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ToolError::Interrupted), "got {err:?}");

    let actions = backend.recorded();
    assert!(actions.contains(&RecordedAction::MouseUp(MouseButton::Left)));
    assert!(actions.contains(&RecordedAction::KeyUp("Shift".into())));
    assert!(actions.contains(&RecordedAction::ReleaseAllInputs));
}

#[tokio::test]
async fn window_tool_launches_focuses_resizes_and_closes_windows() {
    let (dir, backend, state) = setup();
    let (ctx, _ws) = ctx_for(&dir);
    let win = ComputerWindow::new(state);

    let launched = win
        .run(
            &ctx,
            json!({ "action": "launch", "app": "calc.exe", "timeout_ms": 500, "observe": false }),
        )
        .await
        .unwrap();
    assert!(launched.text.contains("launched \"calc.exe\""));

    win.run(
        &ctx,
        json!({
            "action": "move_resize",
            "window_id": 1001,
            "x": 50,
            "y": 60,
            "width": 900,
            "height": 700,
            "observe": false
        }),
    )
    .await
    .unwrap();
    assert!(backend.recorded().contains(&RecordedAction::MoveResizeWindow(
        WindowId(1001),
        Rect {
            x: 50,
            y: 60,
            width: 900,
            height: 700,
        }
    )));

    win.run(
        &ctx,
        json!({ "action": "close", "window_id": 1001, "observe": false }),
    )
    .await
    .unwrap();
    assert!(backend
        .recorded()
        .contains(&RecordedAction::WindowAction(WindowId(1001), WindowAction::Close)));
}

#[test]
fn plan_mode_allows_only_observation_and_requires_computer_use_permission() {
    let (dir, _backend, state) = setup();
    let ws = crate::workspace::Workspace::open(dir.path()).unwrap();
    let observe = ComputerObserve::new(state.clone());
    let act = ComputerAct::new(state.clone());
    let win = ComputerWindow::new(state);

    assert!(observe.intents().contains(&Intent::Plan));
    assert!(!act.intents().contains(&Intent::Plan));
    assert!(!win.intents().contains(&Intent::Plan));

    let need = observe
        .permission(&ws, &json!({ "action": "snapshot" }))
        .unwrap();
    assert_eq!(need.kind, PermissionKind::ComputerUse);

    let act_need = act
        .permission(&ws, &json!({ "action": "click", "x": 10, "y": 20 }))
        .unwrap();
    assert_eq!(act_need.kind, PermissionKind::ComputerUse);
}

#[tokio::test]
async fn computer_use_approved_by_decision_and_session_llm_runs_without_human_prompt() {
    // 1. Decision model approves safe Computer Use even in Manual mode (no button-spam).
    let dir = TempDir::new();
    let backend = Arc::new(MockComputerBackend::default());
    let main = Arc::new(MockProvider::new(vec![
        Turn::Events(script_tool_call(
            "call_1",
            "ComputerObserve",
            json!({ "action": "windows", "description": "List open desktop windows" }),
        )),
        Turn::Events(script_text("Notepad is open.")),
    ]));
    let decision = Arc::new(MockProvider::text("SAFE"));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Manual;
    cfg.checkpoints = false;
    cfg.computer_use = true;
    cfg.computer_driver = Some(ComputerDriver::new(backend));
    cfg.decision = Some(crate::tool::decision::DecisionSetup {
        provider: decision.clone(),
        model: "decision-small".into(),
        systemone: None,
    });

    let handle = spawn(cfg, main).unwrap();
    let mut rx = handle.subscribe();
    handle
        .send(Command::SendMessage {
            text: "what windows are open?".into(),
            attachments: vec![],
        })
        .await
        .unwrap();

    let mut saw_permission = false;
    let mut saw_finished_tool = false;
    while let Ok(event) = rx.recv().await {
        match event {
            AgentEvent::PermissionRequested { .. } => saw_permission = true,
            AgentEvent::ToolCallFinished { call_id, .. } if call_id.0 == "call_1" => {
                saw_finished_tool = true;
            }
            AgentEvent::TurnFinished { .. } => break,
            _ => {}
        }
    }
    assert!(!saw_permission, "SAFE decision should not prompt the human");
    assert!(saw_finished_tool);
    assert_eq!(decision.seen.lock().unwrap().len(), 1);

    // 2. Without a Decision model, the session's own LLM reviews the action.
    let dir2 = TempDir::new();
    let backend2 = Arc::new(MockComputerBackend::default());
    let main2 = Arc::new(MockProvider::new(vec![
        Turn::Events(script_tool_call(
            "call_2",
            "ComputerObserve",
            json!({ "action": "monitors" }),
        )),
        Turn::Events(script_text("SAFE")),
        Turn::Events(script_text("One 4K monitor.")),
    ]));
    let mut cfg2 = SessionConfig::new(dir2.path());
    cfg2.mode = Mode::Manual;
    cfg2.checkpoints = false;
    cfg2.computer_use = true;
    cfg2.computer_driver = Some(ComputerDriver::new(backend2));

    let handle2 = spawn(cfg2, main2.clone()).unwrap();
    let mut rx2 = handle2.subscribe();
    handle2
        .send(Command::SendMessage {
            text: "check monitors".into(),
            attachments: vec![],
        })
        .await
        .unwrap();

    let mut saw_permission2 = false;
    let mut saw_finished2 = false;
    while let Ok(event) = rx2.recv().await {
        match event {
            AgentEvent::PermissionRequested { .. } => saw_permission2 = true,
            AgentEvent::ToolCallFinished { call_id, .. } if call_id.0 == "call_2" => {
                saw_finished2 = true;
            }
            AgentEvent::TurnFinished { .. } => break,
            _ => {}
        }
    }
    assert!(
        !saw_permission2,
        "session LLM SAFE verdict should not prompt the human"
    );
    assert!(saw_finished2);
    assert_eq!(main2.seen.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn computer_use_flagged_unsafe_asks_human_and_runs_after_approval() {
    let dir = TempDir::new();
    let backend = Arc::new(MockComputerBackend::default());

    let provider = Arc::new(MockProvider::new(vec![
        Turn::Events(script_tool_call(
            "call_1",
            "ComputerWindow",
            json!({ "action": "launch", "app": "powershell.exe" }),
        )),
        Turn::Events(script_text("Opened.")),
    ]));
    let decision = Arc::new(MockProvider::text("UNSAFE"));

    let mut cfg = SessionConfig::new(dir.path());
    cfg.mode = Mode::Auto;
    cfg.checkpoints = false;
    cfg.computer_use = true;
    cfg.computer_driver = Some(ComputerDriver::new(backend));
    cfg.decision = Some(crate::tool::decision::DecisionSetup {
        provider: decision,
        model: "decision-small".into(),
        systemone: None,
    });

    let handle = spawn(cfg, provider).unwrap();
    let mut rx = handle.subscribe();
    handle
        .send(Command::SendMessage {
            text: "open powershell".into(),
            attachments: vec![],
        })
        .await
        .unwrap();

    let mut saw_permission = false;
    let mut saw_finished_tool = false;
    while let Ok(event) = rx.recv().await {
        match event {
            AgentEvent::PermissionRequested { request } => {
                assert_eq!(request.kind, PermissionKind::ComputerUse);
                saw_permission = true;
                handle
                    .send(Command::AnswerPermission {
                        request_id: request.id,
                        answer: PermissionAnswer::Allow,
                    })
                    .await
                    .unwrap();
            }
            AgentEvent::ToolCallFinished { call_id, .. } if call_id.0 == "call_1" => {
                saw_finished_tool = true;
            }
            AgentEvent::TurnFinished { .. } => break,
            _ => {}
        }
    }

    assert!(
        saw_permission,
        "UNSAFE reviewer verdict must escalate ComputerUse to the human"
    );
    assert!(saw_finished_tool);
}

#[tokio::test]
async fn observer_receives_capture_activity_and_input_events_and_can_abort() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    use crate::computer::{ComputerEvent, ComputerObserver, Point};

    struct RecordingObserver {
        events: Mutex<Vec<ComputerEvent>>,
        escaped: AtomicBool,
    }

    impl ComputerObserver for RecordingObserver {
        fn on_event(&self, event: ComputerEvent) {
            self.events.lock().unwrap().push(event);
        }
        fn is_escaped(&self) -> bool {
            self.escaped.load(Ordering::Relaxed)
        }
        fn handles_physical_escape(&self) -> bool {
            true
        }
    }

    let dir = TempDir::new();
    let backend = Arc::new(MockComputerBackend::default());
    let observer = Arc::new(RecordingObserver {
        events: Mutex::new(Vec::new()),
        escaped: AtomicBool::new(false),
    });
    let state = Arc::new(ComputerState::with_observer(
        backend.clone(),
        Some(observer.clone()),
    ));
    let (ctx, _ws) = ctx_for(&dir);

    let observe = ComputerObserve::new(state.clone());
    observe
        .run(&ctx, json!({ "action": "snapshot" }))
        .await
        .unwrap();

    let act = ComputerAct::new(state.clone());
    act.run(
        &ctx,
        json!({
            "action": "click",
            "x": 100,
            "y": 100,
            "raw_screen_coords": true,
            "observe": false,
        }),
    )
    .await
    .unwrap();

    // Observer-reported physical Esc must abort even when backend.escape_pressed() is false.
    observer.escaped.store(true, Ordering::Relaxed);
    let err = act
        .run(
            &ctx,
            json!({
                "action": "click",
                "x": 100,
                "y": 100,
                "raw_screen_coords": true,
                "observe": false,
            }),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, crate::error::ToolError::Interrupted));

    let events = observer.events.lock().unwrap();
    assert!(events.contains(&ComputerEvent::BeforeCapture { hide_host: true }));
    assert!(events.contains(&ComputerEvent::AfterCapture));
    assert!(events.iter().any(|e| matches!(
        e,
        ComputerEvent::BeforeInput {
            point: Some(Point { x: 100, y: 100 }),
            click: true
        }
    )));
    assert!(events.contains(&ComputerEvent::Escaped));
}

#[tokio::test]
async fn act_restores_minimized_target_adjusts_moved_window_and_lowers_host_window() {
    use crate::computer::{ComputerEvent, ComputerObserver, WindowInfo};

    struct HostObserver(WindowId);
    impl ComputerObserver for HostObserver {
        fn on_event(&self, _event: ComputerEvent) {}
        fn host_window(&self) -> Option<WindowId> {
            Some(self.0)
        }
    }

    let dir = TempDir::new();
    let backend = Arc::new(MockComputerBackend::default());
    let host_id = WindowId(9999);
    // Add Yaca host window covering the screen, while Notepad (1001) starts focused.
    backend.windows.lock().unwrap().push(WindowInfo {
        id: host_id,
        title: "Yaca".into(),
        class_name: "TauriWindow".into(),
        process_name: "yaca-desktop.exe".into(),
        pid: 1111,
        bounds: Rect {
            x: 0,
            y: 0,
            width: 3840,
            height: 2100,
        },
        focused: false,
        minimized: false,
        maximized: true,
    });

    let state = Arc::new(ComputerState::with_observer(
        backend.clone(),
        Some(Arc::new(HostObserver(host_id))),
    ));
    let (ctx, _ws) = ctx_for(&dir);

    let observe = ComputerObserve::new(state.clone());
    observe
        .run(&ctx, json!({ "action": "snapshot" }))
        .await
        .unwrap();

    // Simulate user minimizing Notepad, shifting its restored rect by (+150, +80),
    // and focusing Yaca to click the "Allow" button!
    {
        let mut wins = backend.windows.lock().unwrap();
        for w in wins.iter_mut() {
            if w.id == WindowId(1001) {
                w.minimized = true;
                w.focused = false;
                w.bounds.x += 150;
                w.bounds.y += 80;
            } else if w.id == host_id {
                w.focused = true;
            }
        }
    }

    let act = ComputerAct::new(state.clone());
    // Click Notepad's e3 Save button physically (originally at screen center 280, 155).
    act.run(
        &ctx,
        json!({
            "action": "click",
            "ref": "e3",
            "physical": true,
            "observe": false,
        }),
    )
    .await
    .unwrap();

    // Notepad must be restored & focused, and click must land shifted by (+150, +80)!
    let notepad = backend
        .windows
        .lock()
        .unwrap()
        .iter()
        .find(|w| w.id == WindowId(1001))
        .cloned()
        .unwrap();
    assert!(!notepad.minimized);
    assert!(notepad.focused);

    let actions = backend.actions.lock().unwrap().clone();
    assert!(actions.contains(&RecordedAction::WindowAction(
        WindowId(1001),
        WindowAction::Focus
    )));
    assert!(actions.iter().any(|a| matches!(
        a,
        RecordedAction::MouseClick { x: 430, y: 235, .. }
    )));

    // Now simulate clicking a desktop coordinate covered by Yaca when Yaca is focused.
    {
        let mut wins = backend.windows.lock().unwrap();
        for w in wins.iter_mut() {
            w.focused = w.id == host_id;
        }
    }
    act.run(
        &ctx,
        json!({
            "action": "click",
            "x": 50,
            "y": 50,
            "raw_screen_coords": true,
            "observe": false,
        }),
    )
    .await
    .unwrap();
    assert!(backend
        .actions
        .lock()
        .unwrap()
        .contains(&RecordedAction::SendWindowToBack(host_id)));
}

#[tokio::test]
async fn permission_note_resolves_window_by_id_and_click_point_ignoring_host() {
    use crate::computer::{ComputerEvent, ComputerObserver, WindowInfo};

    struct HostObserver(WindowId);
    impl ComputerObserver for HostObserver {
        fn on_event(&self, _event: ComputerEvent) {}
        fn host_window(&self) -> Option<WindowId> {
            Some(self.0)
        }
    }

    let dir = TempDir::new();
    let ws = crate::workspace::Workspace::open(dir.path()).unwrap();
    let backend = Arc::new(MockComputerBackend::default());
    let host_id = WindowId(9999);
    {
        let mut wins = backend.windows.lock().unwrap();
        wins[0].focused = false;
        wins.push(WindowInfo {
            id: host_id,
            title: "Yaca".into(),
            class_name: "TauriWindow".into(),
            process_name: "Yaca".into(),
            pid: 1111,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 3840,
                height: 2100,
            },
            focused: true,
            minimized: false,
            maximized: false,
        });
    }

    let state = Arc::new(ComputerState::with_observer(
        backend.clone(),
        Some(Arc::new(HostObserver(host_id))),
    ));
    let win_tool = ComputerWindow::new(state.clone());
    let act_tool = ComputerAct::new(state.clone());

    // Explicit window_id resolves the target app title/process even when Yaca is focused.
    let need = win_tool
        .permission(&ws, &json!({ "action": "focus", "window_id": 1001 }))
        .unwrap();
    assert_eq!(
        need.note.as_deref(),
        Some("\"Untitled - Notepad\" (notepad.exe)")
    );

    // Coordinate click hit-tests non-host windows at the point so the reviewer sees the app.
    let click_need = act_tool
        .permission(
            &ws,
            &json!({
                "action": "click",
                "x": 500,
                "y": 400,
                "raw_screen_coords": true
            }),
        )
        .unwrap();
    assert_eq!(
        click_need.note.as_deref(),
        Some("\"Untitled - Notepad\" (notepad.exe)")
    );
}

#[tokio::test]
async fn observer_lower_host_window_is_used_instead_of_backend_fallback() {
    use std::sync::atomic::AtomicBool;

    use crate::computer::{ComputerEvent, ComputerObserver, WindowInfo};

    struct LoweringObserver {
        host: WindowId,
        lowered: AtomicBool,
    }
    impl ComputerObserver for LoweringObserver {
        fn on_event(&self, _event: ComputerEvent) {}
        fn host_window(&self) -> Option<WindowId> {
            Some(self.host)
        }
        fn lower_host_window(&self) -> bool {
            self.lowered.store(true, Ordering::Relaxed);
            true
        }
    }

    let dir = TempDir::new();
    let backend = Arc::new(MockComputerBackend::default());
    let host_id = WindowId(9999);
    {
        let mut wins = backend.windows.lock().unwrap();
        wins[0].focused = false;
        wins.push(WindowInfo {
            id: host_id,
            title: "Yaca".into(),
            class_name: "TauriWindow".into(),
            process_name: "Yaca".into(),
            pid: 1111,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 3840,
                height: 2100,
            },
            focused: true,
            minimized: false,
            maximized: false,
        });
    }
    let observer = Arc::new(LoweringObserver {
        host: host_id,
        lowered: AtomicBool::new(false),
    });
    let state = Arc::new(ComputerState::with_observer(
        backend.clone(),
        Some(observer.clone()),
    ));
    let (ctx, _ws) = ctx_for(&dir);
    let act = ComputerAct::new(state);

    act.run(
        &ctx,
        json!({
            "action": "click",
            "x": 50,
            "y": 50,
            "raw_screen_coords": true,
            "observe": false,
        }),
    )
    .await
    .unwrap();

    assert!(observer.lowered.load(Ordering::Relaxed));
    assert!(!backend
        .recorded()
        .contains(&RecordedAction::SendWindowToBack(host_id)));
}

#[test]
fn retina_2x_screenshot_maps_accurately_to_logical_display_points() {
    use crate::computer::state::CoordinateMap;

    // macOS 2x Retina window at logical points (200, 120, 1200x800) produces a 2400x1600 PNG.
    let logical_bounds = Rect {
        x: 200,
        y: 120,
        width: 1200,
        height: 800,
    };
    let retina_png = crate::picture::tests::png(2400, 1600);
    let pic = crate::picture::prepare(retina_png).unwrap();
    // 2400x1600 scales down to long edge 1568 -> 1568x1045.
    assert_eq!(pic.width, 1568);
    assert_eq!(pic.height, 1045);

    let map = CoordinateMap::new(logical_bounds, pic.width, pic.height);
    // Center of prepared image maps back to logical center (200 + 600, 120 + 400) = (800, 520).
    let center = map
        .image_to_screen(f64::from(pic.width) / 2.0, f64::from(pic.height) / 2.0)
        .unwrap();
    assert_eq!(center, Point { x: 800, y: 520 });

    // An AX button at logical (240, 140, 80x30) projects cleanly into image coordinates and back.
    let ax_btn = Rect {
        x: 240,
        y: 140,
        width: 80,
        height: 30,
    };
    let img_btn = map.screen_to_image(ax_btn);
    let clicked = map
        .image_to_screen(
            f64::from(img_btn.center().x),
            f64::from(img_btn.center().y),
        )
        .unwrap();
    assert!((clicked.x - ax_btn.center().x).abs() <= 1);
    assert!((clicked.y - ax_btn.center().y).abs() <= 1);
}
