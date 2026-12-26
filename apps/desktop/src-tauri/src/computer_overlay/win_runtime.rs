//! Dedicated Windows GUI thread hosting the Computer Use native overlays:
//! - 4 click-through layered edge-glow windows around the controlled window
//! - 1 click-through layered click-ripple window
//! - 1 non-activating layered floating control bar (draggable, 6-dock snap, HUD avoidance)
//! - 1 non-activating layered quick-settings popup menu
//! - `WH_KEYBOARD_LL` physical `Esc` / `Ctrl+Alt+F12` emergency-stop hook (active only while engaged)

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1DCRenderTarget;
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_ESCAPE, VK_F12, VK_LBUTTON, VK_MENU, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetMessageExtraInfo, GetMessageW, KillTimer, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetCursor, SetTimer, SetWindowPos, SetWindowsHookExW,
    ShowWindow, TranslateMessage, UnhookWindowsHookEx, EVENT_OBJECT_LOCATIONCHANGE, HHOOK, HMENU,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MA_NOACTIVATE, MSG,
    OBJID_WINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT, WM_APP, WM_CAPTURECHANGED,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SETCURSOR,
    WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use yaca_core::computer::{Point, Rect, YACA_INPUT_EXTRA_INFO};
use yaca_core::permission::PermissionAnswer;

use super::glow::{
    bar_rect_for_dock, hud_avoidance_rect, snap_bar_position, GlowField, GlowRamp, OverlayPhase,
};
use super::win_bar::{
    draw_bar, draw_menu, draw_ripple, BarHit, BarMetrics, MenuAction, MenuLayout, MenuPage,
    BAR_BODY_H_DIP, BAR_BODY_W_DIP, BAR_SHADOW_DIP, MENU_SHADOW_DIP,
};
use super::win_d2d::{
    monitor_for_point, monitor_for_rect, move_strips_atomically, primary_monitor,
    resolve_target_frame, set_capture_excluded, show_strips_atomically, z_order_above_target,
    D2dContext, LayeredSurface, PaintResult,
};
use super::win_prompt::{
    draw_prompt, PromptAction, PromptLayout, PROMPT_BODY_W_DIP, PROMPT_SHADOW_DIP,
};
use super::{OverlayCallbacks, OverlayCommand, OverlayConfig, OverlayLabels, OverlayStateSnapshot};
use crate::prefs::OverlayBarDock;

pub const SUPPORTED: bool = true;
pub const HAS_APPROVAL_PANEL: bool = true;

const WM_APP_WAKE: u32 = WM_APP + 17;
const WM_APP_DISMISS_POPUPS: u32 = WM_APP + 18;
const WM_MOUSELEAVE: u32 = 0x02A3;
const HOOK_PHASE_IDLE: u8 = 0;
const HOOK_PHASE_ACTIVE: u8 = 1;
const HOOK_PHASE_STOPPED: u8 = 2;

struct HookShared {
    phase: Arc<AtomicU8>,
    wake_hwnd: Arc<AtomicUsize>,
    on_stop: Arc<dyn Fn(bool) + Send + Sync>,
    on_dismiss: Arc<dyn Fn() + Send + Sync>,
}

static HOOK_SHARED: RwLock<Option<Arc<HookShared>>> = RwLock::new(None);
const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 16; // ~60 fps for smooth fade, aim easing, and click ripples; stopped when idle.
const COMPOSE_INTERVAL_MS: u128 = 32; // ~30 fps for slow aurora drift to keep CPU low.
const RIPPLE_DURATION_SECS: f32 = 0.34;
const RIPPLE_SIZE_DIP: f32 = 64.0;

enum RuntimeMsg {
    Command(OverlayCommand),
    SetCaptureExcluded(bool, Arc<(Mutex<bool>, Condvar)>),
    AvoidInput(Point, Arc<(Mutex<bool>, Condvar)>),
    Shutdown(Arc<(Mutex<bool>, Condvar)>),
}

struct SharedQueue {
    items: Mutex<VecDeque<RuntimeMsg>>,
    wake_hwnd: Mutex<Option<usize>>,
}

impl SharedQueue {
    fn push(&self, msg: RuntimeMsg) {
        self.items.lock().unwrap_or_else(|e| e.into_inner()).push_back(msg);
        if let Some(raw) = *self.wake_hwnd.lock().unwrap_or_else(|e| e.into_inner()) {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut std::ffi::c_void)),
                    WM_APP_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

pub struct PlatformRuntime {
    queue: Arc<SharedQueue>,
}

impl PlatformRuntime {
    pub fn start(
        _app: tauri::AppHandle,
        callbacks: OverlayCallbacks,
        kb_hook_active: Arc<AtomicBool>,
    ) -> Self {
        let queue = Arc::new(SharedQueue {
            items: Mutex::new(VecDeque::new()),
            wake_hwnd: Mutex::new(None),
        });
        let hook_phase = Arc::new(AtomicU8::new(HOOK_PHASE_IDLE));
        let wake_hwnd_atomic = Arc::new(AtomicUsize::new(0));
        let shared = Arc::new(HookShared {
            phase: hook_phase.clone(),
            wake_hwnd: wake_hwnd_atomic.clone(),
            on_stop: callbacks.on_stop.clone(),
            on_dismiss: callbacks.on_dismiss.clone(),
        });
        if let Ok(mut guard) = HOOK_SHARED.write() {
            *guard = Some(shared);
        }

        let q_thread = queue.clone();
        let ready = Arc::new((Mutex::new(false), Condvar::new()));
        let ready_thread = ready.clone();

        let _ = thread::Builder::new()
            .name("yaca-computer-overlay".into())
            .spawn(move || {
                run_overlay_thread(
                    q_thread,
                    callbacks,
                    ready_thread,
                    kb_hook_active,
                    hook_phase,
                    wake_hwnd_atomic,
                )
            });

        // Wait briefly for the overlay HWND to register so early commands wake cleanly.
        let (lock, cvar) = &*ready;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = cvar.wait_timeout_while(guard, Duration::from_millis(250), |done| !*done);

        PlatformRuntime { queue }
    }

    pub fn send(&self, cmd: OverlayCommand) {
        self.queue.push(RuntimeMsg::Command(cmd));
    }

    pub fn avoid_input_sync(&self, point: Point) {
        let ack = Arc::new((Mutex::new(false), Condvar::new()));
        self.queue.push(RuntimeMsg::AvoidInput(point, ack.clone()));
        let (lock, cvar) = &*ack;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = cvar.wait_timeout_while(guard, Duration::from_millis(120), |done| !*done);
    }

    pub fn capture_excluded_sync(&self, excluded: bool) {
        let ack = Arc::new((Mutex::new(false), Condvar::new()));
        self.queue
            .push(RuntimeMsg::SetCaptureExcluded(excluded, ack.clone()));
        let (lock, cvar) = &*ack;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = cvar.wait_timeout_while(guard, Duration::from_millis(120), |done| !*done);
    }

    pub fn snapshot_frontmost_focus(&self) {}

    pub fn restore_focus_if_active(&self) {}

    pub fn shutdown(&self) {
        let ack = Arc::new((Mutex::new(false), Condvar::new()));
        self.queue.push(RuntimeMsg::Shutdown(ack.clone()));
        let (lock, cvar) = &*ack;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = cvar.wait_timeout_while(guard, Duration::from_millis(250), |done| !*done);
    }
}

struct RippleAnim {
    point: Point,
    started: Instant,
}

struct OverlayThread {
    queue: Arc<SharedQueue>,
    callbacks: OverlayCallbacks,
    d2d: Option<D2dContext>,
    glow_hwnds: [HWND; 4],
    glow_surfaces: [LayeredSurface; 4],
    glow_visible: [bool; 4],
    ripple_hwnd: HWND,
    ripple_surface: LayeredSurface,
    ripple_visible: bool,
    bar_hwnd: HWND,
    bar_surface: LayeredSurface,
    bar_visible: bool,
    menu_hwnd: HWND,
    menu_surface: LayeredSurface,
    menu_visible: bool,
    menu_page: MenuPage,
    menu_rect: Rect,
    menu_layout: Option<MenuLayout>,
    menu_hover: Option<MenuAction>,
    menu_pressed: Option<MenuAction>,
    menu_tracking: bool,
    prompt_hwnd: HWND,
    prompt_surface: LayeredSurface,
    prompt_visible: bool,
    prompt_rect: Rect,
    prompt_layout: Option<PromptLayout>,
    prompt_hover: Option<PromptAction>,
    prompt_pressed: Option<PromptAction>,
    prompt_tracking: bool,
    bar_rect: Rect,
    bar_scale: f32,
    bar_hover: BarHit,
    bar_pressed: BarHit,
    bar_tracking: bool,
    bar_displaced: Option<Rect>,
    dragging: bool,
    drag_moved: bool,
    drag_start_cursor: Point,
    drag_start_rect: Rect,
    snapshot: OverlayStateSnapshot,
    glow_field: Option<GlowField>,
    glow_ramp: GlowRamp,
    glow_alpha: f32,
    tracked_target_hwnd: Option<HWND>,
    smooth_aim: Option<(f32, f32)>,
    force_compose: bool,
    last_compose: Instant,
    started_at: Instant,
    last_tick: Instant,
    timer_running: bool,
    capture_override_excluded: bool,
    ripple: Option<RippleAnim>,
    kb_hook: Option<HHOOK>,
    loc_hook: Option<HWINEVENTHOOK>,
    kb_hook_active: Arc<AtomicBool>,
    hook_phase: Arc<AtomicU8>,
    deferred: Vec<Box<dyn FnOnce()>>,
}

impl Drop for OverlayThread {
    fn drop(&mut self) {
        self.uninstall_keyboard_hook();
        self.uninstall_location_hook();
        unsafe {
            for hwnd in self.all_hwnds() {
                if !hwnd.0.is_null() {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
}

thread_local! {
    static THREAD_STATE: RefCell<Option<OverlayThread>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut OverlayThread) -> R) -> Option<R> {
    let (res, deferred) = THREAD_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return (None, Vec::new());
        };
        let Some(state) = guard.as_mut() else {
            return (None, Vec::new());
        };
        let out = f(state);
        let deferred = std::mem::take(&mut state.deferred);
        (Some(out), deferred)
    });
    for job in deferred {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    }
    res
}

fn run_overlay_thread(
    queue: Arc<SharedQueue>,
    callbacks: OverlayCallbacks,
    ready: Arc<(Mutex<bool>, Condvar)>,
    kb_hook_active: Arc<AtomicBool>,
    hook_phase: Arc<AtomicU8>,
    wake_hwnd_atomic: Arc<AtomicUsize>,
) {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let created = create_overlay_state(
        queue.clone(),
        callbacks,
        kb_hook_active.clone(),
        hook_phase.clone(),
    );
    let wake_hwnd = created.as_ref().map(|s| s.bar_hwnd.0 as usize);

    if let Some(state) = created {
        *queue.wake_hwnd.lock().unwrap_or_else(|e| e.into_inner()) = wake_hwnd;
        wake_hwnd_atomic.store(wake_hwnd.unwrap_or(0), Ordering::Release);
        THREAD_STATE.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });
    }

    {
        let (lock, cvar) = &*ready;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cvar.notify_all();
    }

    if wake_hwnd.is_none() {
        kb_hook_active.store(false, Ordering::Release);
        unsafe { CoUninitialize() };
        return;
    }

    // Drain any commands that arrived before the window finished registering.
    let _ = with_state(OverlayThread::drain_queue);

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    *queue.wake_hwnd.lock().unwrap_or_else(|e| e.into_inner()) = None;
    wake_hwnd_atomic.store(0, Ordering::Release);
    hook_phase.store(HOOK_PHASE_IDLE, Ordering::Release);
    THREAD_STATE.with(|cell| {
        drop(cell.borrow_mut().take());
    });
    kb_hook_active.store(false, Ordering::Release);
    unsafe { CoUninitialize() };
}

struct PartialHwnds(Vec<HWND>);

impl PartialHwnds {
    fn disarm(mut self) {
        self.0.clear();
    }
}

impl Drop for PartialHwnds {
    fn drop(&mut self) {
        unsafe {
            for hwnd in self.0.drain(..) {
                if !hwnd.0.is_null() {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
}

fn create_overlay_state(
    queue: Arc<SharedQueue>,
    callbacks: OverlayCallbacks,
    kb_hook_active: Arc<AtomicBool>,
    hook_phase: Arc<AtomicU8>,
) -> Option<OverlayThread> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;

        let passive_cls = w!("YacaComputerGlowStrip");
        let wc_passive = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc_passive),
            hInstance: hinst.into(),
            lpszClassName: passive_cls,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        };
        RegisterClassW(&wc_passive);

        let bar_cls = w!("YacaComputerHudBar");
        let wc_bar = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc_bar),
            hInstance: hinst.into(),
            lpszClassName: bar_cls,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        };
        RegisterClassW(&wc_bar);

        let menu_cls = w!("YacaComputerHudMenu");
        let wc_menu = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc_menu),
            hInstance: hinst.into(),
            lpszClassName: menu_cls,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        };
        RegisterClassW(&wc_menu);

        let prompt_cls = w!("YacaComputerHudPrompt");
        let wc_prompt = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc_prompt),
            hInstance: hinst.into(),
            lpszClassName: prompt_cls,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        };
        RegisterClassW(&wc_prompt);

        // Glow strips stay non-topmost so `z_order_above_target` can sandwich them
        // cleanly around the target window without glowing over foreground dialogs.
        let glow_ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let ripple_ex = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;
        let hud_ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

        let mut partial = PartialHwnds(Vec::with_capacity(8));
        let mut make = |cls: PCWSTR, ex| -> Option<HWND> {
            let hwnd = CreateWindowExW(
                ex,
                cls,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                Some(HMENU::default()),
                Some(hinst.into()),
                None,
            )
            .ok()?;
            set_capture_excluded(hwnd, true);
            partial.0.push(hwnd);
            Some(hwnd)
        };

        let glow_hwnds = [
            make(passive_cls, glow_ex)?,
            make(passive_cls, glow_ex)?,
            make(passive_cls, glow_ex)?,
            make(passive_cls, glow_ex)?,
        ];
        let ripple_hwnd = make(passive_cls, ripple_ex)?;
        let bar_hwnd = make(bar_cls, hud_ex)?;
        let menu_hwnd = make(menu_cls, hud_ex)?;
        let prompt_hwnd = make(prompt_cls, hud_ex)?;
        partial.disarm();

        let config = OverlayConfig::from(&crate::prefs::Preferences::default());
        let style = config.style;
        let snapshot = OverlayStateSnapshot {
            phase: OverlayPhase::Idle,
            detail: String::new(),
            target_window: None,
            target_bounds: None,
            aim_point: None,
            pending_approval: None,
            background_driver: false,
            config,
            labels: OverlayLabels::default(),
        };

        let now = Instant::now();
        Some(OverlayThread {
            queue,
            callbacks,
            d2d: D2dContext::new().ok(),
            glow_hwnds,
            glow_surfaces: [
                LayeredSurface::empty(),
                LayeredSurface::empty(),
                LayeredSurface::empty(),
                LayeredSurface::empty(),
            ],
            glow_visible: [false; 4],
            ripple_hwnd,
            ripple_surface: LayeredSurface::empty(),
            ripple_visible: false,
            bar_hwnd,
            bar_surface: LayeredSurface::empty(),
            bar_visible: false,
            menu_hwnd,
            menu_surface: LayeredSurface::empty(),
            menu_visible: false,
            menu_page: MenuPage::Main,
            menu_rect: Rect::default(),
            menu_layout: None,
            menu_hover: None,
            menu_pressed: None,
            menu_tracking: false,
            prompt_hwnd,
            prompt_surface: LayeredSurface::empty(),
            prompt_visible: false,
            prompt_rect: Rect::default(),
            prompt_layout: None,
            prompt_hover: None,
            prompt_pressed: None,
            prompt_tracking: false,
            bar_rect: Rect::default(),
            bar_scale: 1.0,
            bar_hover: BarHit::None,
            bar_pressed: BarHit::None,
            bar_tracking: false,
            bar_displaced: None,
            dragging: false,
            drag_moved: false,
            drag_start_cursor: Point { x: 0, y: 0 },
            drag_start_rect: Rect::default(),
            snapshot,
            glow_field: None,
            glow_ramp: GlowRamp::for_style(style, OverlayPhase::Idle),
            glow_alpha: 0.0,
            tracked_target_hwnd: None,
            smooth_aim: None,
            force_compose: true,
            last_compose: now - Duration::from_secs(1),
            started_at: now,
            last_tick: now,
            timer_running: false,
            capture_override_excluded: false,
            ripple: None,
            kb_hook: None,
            loc_hook: None,
            kb_hook_active,
            hook_phase,
            deferred: Vec::new(),
        })
    }
}

impl OverlayThread {
    fn all_hwnds(&self) -> [HWND; 8] {
        [
            self.glow_hwnds[0],
            self.glow_hwnds[1],
            self.glow_hwnds[2],
            self.glow_hwnds[3],
            self.ripple_hwnd,
            self.bar_hwnd,
            self.menu_hwnd,
            self.prompt_hwnd,
        ]
    }

    fn drain_queue(&mut self) {
        loop {
            let msg = self
                .queue
                .items
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            let Some(msg) = msg else { break };
            match msg {
                RuntimeMsg::Command(OverlayCommand::Update(next)) => self.apply_snapshot(*next),
                RuntimeMsg::Command(OverlayCommand::Ripple(pt)) => self.start_ripple(pt),
                RuntimeMsg::SetCaptureExcluded(excluded, ack) => {
                    self.capture_override_excluded = excluded;
                    self.apply_capture_affinity();
                    let (lock, cvar) = &*ack;
                    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    cvar.notify_all();
                }
                RuntimeMsg::AvoidInput(pt, ack) => {
                    self.avoid_point(pt);
                    let (lock, cvar) = &*ack;
                    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    cvar.notify_all();
                }
                RuntimeMsg::Shutdown(ack) => {
                    self.uninstall_keyboard_hook();
                    self.uninstall_location_hook();
                    unsafe {
                        PostQuitMessage(0);
                    }
                    let (lock, cvar) = &*ack;
                    *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    cvar.notify_all();
                    break;
                }
            }
        }
    }

    fn apply_snapshot(&mut self, next: OverlayStateSnapshot) {
        let style_changed = self.snapshot.config.style != next.config.style
            || self.snapshot.phase != next.phase;
        let brightness_changed =
            self.snapshot.config.brightness != next.config.brightness;
        let dock_changed = self.snapshot.config.dock != next.config.dock
            || self.snapshot.config.bar_x != next.config.bar_x
            || self.snapshot.config.bar_y != next.config.bar_y;
        let rec_changed =
            self.snapshot.config.show_in_recordings != next.config.show_in_recordings;

        self.snapshot = next;
        let phase_code = match self.snapshot.phase {
            OverlayPhase::Idle => HOOK_PHASE_IDLE,
            OverlayPhase::Stopped => HOOK_PHASE_STOPPED,
            OverlayPhase::Working | OverlayPhase::WaitingApproval => HOOK_PHASE_ACTIVE,
        };
        self.hook_phase.store(phase_code, Ordering::Release);

        if style_changed {
            self.glow_ramp = GlowRamp::for_style(self.snapshot.config.style, self.snapshot.phase);
            self.force_compose = true;
        }
        if brightness_changed {
            self.force_compose = true;
        }
        if dock_changed {
            self.bar_displaced = None;
        }
        if rec_changed {
            self.apply_capture_affinity();
        }

        if self.snapshot.phase == OverlayPhase::Idle {
            self.close_menu();
            self.hide_prompt();
            self.hide_bar();
            self.uninstall_keyboard_hook();
            self.uninstall_location_hook();
            self.tracked_target_hwnd = None;
            self.smooth_aim = None;
            self.bar_displaced = None;
        } else {
            self.install_keyboard_hook();
            if !self.snapshot.background_driver && self.snapshot.config.glow {
                self.install_location_hook();
            } else {
                self.uninstall_location_hook();
            }
            if self.snapshot.config.bar {
                self.render_and_show_bar();
                if self.menu_visible {
                    self.render_and_show_menu();
                }
            } else {
                self.close_menu();
                self.hide_bar();
            }
            if self.snapshot.pending_approval.is_some() {
                self.close_menu();
                self.render_and_show_prompt();
            } else {
                self.hide_prompt();
            }
        }

        self.ensure_timer_state();
        self.tick_frame();
    }

    fn apply_capture_affinity(&self) {
        // In `background_driver` mode Yaca has no BeforeCapture/AfterCapture
        // hook with `cua-driver`, so keep the bar capture-excluded to prevent
        // it from appearing inside `cua-driver` screenshots.
        let excluded = self.capture_override_excluded
            || self.snapshot.background_driver
            || !self.snapshot.config.show_in_recordings;
        for hwnd in self.all_hwnds() {
            // The permission approval card must never appear in screenshots or
            // recordings so the agent cannot inspect or click its own prompt.
            let hide = if hwnd == self.prompt_hwnd {
                true
            } else {
                excluded
            };
            set_capture_excluded(hwnd, hide);
        }
    }

    fn install_keyboard_hook(&mut self) {
        if self.kb_hook.is_some() {
            self.kb_hook_active.store(true, Ordering::Release);
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).ok();
            if let Ok(hook) = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(low_level_keyboard_proc),
                hinst.map(Into::into),
                0,
            ) {
                self.kb_hook = Some(hook);
                self.kb_hook_active.store(true, Ordering::Release);
            } else {
                self.kb_hook_active.store(false, Ordering::Release);
            }
        }
    }

    fn uninstall_keyboard_hook(&mut self) {
        self.kb_hook_active.store(false, Ordering::Release);
        if let Some(hook) = self.kb_hook.take() {
            unsafe {
                let _ = UnhookWindowsHookEx(hook);
            }
        }
    }

    fn install_location_hook(&mut self) {
        if self.loc_hook.is_some() {
            return;
        }
        unsafe {
            let hook = SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(win_event_location_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            if !hook.is_invalid() {
                self.loc_hook = Some(hook);
            }
        }
    }

    fn uninstall_location_hook(&mut self) {
        if let Some(hook) = self.loc_hook.take() {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }

    fn ensure_timer_state(&mut self) {
        let want_timer = self.snapshot.phase != OverlayPhase::Idle
            || self.glow_alpha > 0.005
            || self.ripple.is_some()
            || self.menu_visible;
        if want_timer && !self.timer_running {
            self.last_tick = Instant::now();
            unsafe {
                SetTimer(Some(self.bar_hwnd), TIMER_ID, FRAME_MS, None);
            }
            self.timer_running = true;
        } else if !want_timer && self.timer_running {
            unsafe {
                let _ = KillTimer(Some(self.bar_hwnd), TIMER_ID);
            }
            self.timer_running = false;
        }
    }

    fn start_ripple(&mut self, pt: Point) {
        if !self.snapshot.config.click_ripple {
            return;
        }
        self.ripple = Some(RippleAnim {
            point: pt,
            started: Instant::now(),
        });
        self.ensure_timer_state();
        self.tick_ripple();
    }

    fn avoid_point(&mut self, pt: Point) {
        if !self.bar_visible || self.dragging {
            return;
        }
        let (_, work, scale) = monitor_for_rect(self.bar_rect);
        if self.menu_visible && !self.menu_rect.is_empty() {
            let margin = (20.0 * scale).round() as i32;
            let expanded = Rect {
                x: self.menu_rect.x - margin,
                y: self.menu_rect.y - margin,
                width: self.menu_rect.width.saturating_add((margin * 2) as u32),
                height: self.menu_rect.height.saturating_add((margin * 2) as u32),
            };
            if point_in_rect(pt.x, pt.y, expanded) {
                self.close_menu();
            }
        }
        let pad = (BAR_SHADOW_DIP * scale).round() as i32;
        let visible_body = Rect {
            x: self.bar_rect.x + pad,
            y: self.bar_rect.y + pad,
            width: self.bar_rect.width.saturating_sub((pad * 2) as u32),
            height: self.bar_rect.height.saturating_sub((pad * 2) as u32),
        };
        if let Some(moved_body) = hud_avoidance_rect(work, visible_body, pt, scale) {
            self.close_menu();
            self.bar_displaced = Some(Rect {
                x: moved_body.x - pad,
                y: moved_body.y - pad,
                width: self.bar_rect.width,
                height: self.bar_rect.height,
            });
            self.render_and_show_bar();
        }
    }

    fn tick_frame(&mut self) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.12);
        self.last_tick = now;

        // Close the floating quick-settings menu if the user clicked elsewhere.
        if self.menu_visible && self.outside_click_pressed() {
            self.close_menu();
        }

        let prev_alpha = self.glow_alpha;
        let want_glow = !self.snapshot.background_driver
            && self.snapshot.config.glow
            && matches!(
                self.snapshot.phase,
                OverlayPhase::Working | OverlayPhase::WaitingApproval
            );
        let target_alpha = if want_glow { 1.0 } else { 0.0 };
        let rate = if want_glow { 1.0 / 0.22 } else { 1.0 / 0.14 };
        if self.glow_alpha < target_alpha {
            self.glow_alpha = (self.glow_alpha + dt * rate).min(target_alpha);
        } else if self.glow_alpha > target_alpha {
            self.glow_alpha = (self.glow_alpha - dt * rate).max(target_alpha);
        }
        let alpha_changed = (self.glow_alpha - prev_alpha).abs() > 0.001;

        // Smoothly glide the glow's bright focus point toward the latest action point.
        if let Some(target_pt) = self.snapshot.aim_point {
            let tx = target_pt.x as f32;
            let ty = target_pt.y as f32;
            match &mut self.smooth_aim {
                Some((cx, cy)) => {
                    let k = 1.0 - (-dt * 10.0).exp();
                    *cx += (tx - *cx) * k;
                    *cy += (ty - *cy) * k;
                }
                None => self.smooth_aim = Some((tx, ty)),
            }
        } else {
            self.smooth_aim = None;
        }

        if self.glow_alpha > 0.005 {
            self.tick_glow(now, alpha_changed);
        } else {
            self.hide_glow();
        }

        self.tick_ripple();
        self.ensure_timer_state();
    }

    fn outside_click_pressed(&self) -> bool {
        let down = unsafe {
            (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000) != 0
        };
        if !down {
            return false;
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return false;
        }
        let in_bar = self.bar_visible && point_in_rect(pt.x, pt.y, self.bar_rect);
        let in_menu = self.menu_visible && point_in_rect(pt.x, pt.y, self.menu_rect);
        let in_prompt = self.prompt_visible && point_in_rect(pt.x, pt.y, self.prompt_rect);
        !in_bar && !in_menu && !in_prompt
    }

    /// Fast path invoked directly from `EVENT_OBJECT_LOCATIONCHANGE` whenever
    /// the tracked window is dragged or resized: shifts the four layered strips
    /// atomically in one `DeferWindowPos` batch without rebaking pixels.
    fn sync_glow_location_fast(&mut self, moved_hwnd: HWND) {
        if self.glow_alpha <= 0.005 {
            return;
        }
        if self.tracked_target_hwnd != Some(moved_hwnd) {
            return;
        }
        let own = self.all_hwnds();
        let Some((target_hwnd, frame, clip, scale)) = resolve_target_frame(
            self.snapshot.target_window,
            self.snapshot.target_bounds,
            &own,
        ) else {
            self.hide_glow();
            return;
        };
        if let Some(field) = self.glow_field.as_mut() {
            if field.matches_geometry(frame, clip, scale) {
                return;
            }
            if field.can_translate(frame, clip, scale) {
                field.translate(frame, clip);
                let after = z_order_above_target(target_hwnd, &own);
                move_strips_atomically(
                    &self.glow_hwnds,
                    &field.strips,
                    &self.glow_visible,
                    Some(after),
                );
                return;
            }
        }
        // Size or edge clipping changed: rebuild and present immediately.
        self.force_compose = true;
        self.tick_glow(Instant::now(), true);
    }

    fn tick_glow(&mut self, now: Instant, alpha_changed: bool) {
        let own = self.all_hwnds();
        let Some((target_hwnd, frame, clip, scale)) = resolve_target_frame(
            self.snapshot.target_window,
            self.snapshot.target_bounds,
            &own,
        ) else {
            self.hide_glow();
            return;
        };

        let target_switched = self.tracked_target_hwnd != target_hwnd;
        self.tracked_target_hwnd = target_hwnd;
        if target_switched && self.glow_visible.iter().any(|&v| v) {
            // Brief soft restart when hopping to another window so the glow eases in.
            self.glow_alpha = self.glow_alpha.min(0.25);
        }

        let mut rebaked = false;
        let mut translated = false;
        match self.glow_field.as_mut() {
            Some(field) if field.matches_geometry(frame, clip, scale) => {}
            Some(field) if field.can_translate(frame, clip, scale) => {
                field.translate(frame, clip);
                translated = true;
            }
            _ => {
                let radius = (10.0 * scale).round() as i32;
                self.glow_field = Some(GlowField::new(frame, clip, scale, radius));
                rebaked = true;
            }
        }

        let Some(field) = self.glow_field.as_mut() else {
            return;
        };

        let due_compose = self.force_compose
            || rebaked
            || now.duration_since(self.last_compose).as_millis() >= COMPOSE_INTERVAL_MS;
        let alpha_byte = (self.glow_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;

        if due_compose {
            let elapsed = now.duration_since(self.started_at).as_secs_f64();
            let aim = self.smooth_aim.map(|(x, y)| Point {
                x: x.round() as i32,
                y: y.round() as i32,
            });
            // Keep per-pixel alpha at full strength and drive fade via
            // UpdateLayeredWindow's SourceConstantAlpha so fades run at 60 fps.
            field.compose(
                elapsed,
                aim,
                1.0,
                self.snapshot.config.brightness,
                &self.glow_ramp,
            );
            self.last_compose = now;
            self.force_compose = false;

            for k in 0..4 {
                let strip = field.strips[k];
                if strip.is_empty() {
                    if self.glow_visible[k] {
                        unsafe {
                            let _ = ShowWindow(self.glow_hwnds[k], SW_HIDE);
                        }
                        self.glow_visible[k] = false;
                    }
                    continue;
                }
                if self.glow_surfaces[k].upload_pixels(strip.width, strip.height, &field.pixels[k])
                {
                    self.glow_surfaces[k].present(
                        self.glow_hwnds[k],
                        strip.x,
                        strip.y,
                        alpha_byte,
                    );
                }
            }
            show_strips_atomically(
                &self.glow_hwnds,
                &field.strips,
                &mut self.glow_visible,
                target_hwnd,
                &own,
            );
        } else if alpha_changed {
            for k in 0..4 {
                let strip = field.strips[k];
                if !strip.is_empty() && self.glow_visible[k] {
                    self.glow_surfaces[k].present(
                        self.glow_hwnds[k],
                        strip.x,
                        strip.y,
                        alpha_byte,
                    );
                }
            }
            if translated || target_switched {
                let after = z_order_above_target(target_hwnd, &own);
                move_strips_atomically(
                    &self.glow_hwnds,
                    &field.strips,
                    &self.glow_visible,
                    Some(after),
                );
            }
        } else if translated || target_switched {
            let after = z_order_above_target(target_hwnd, &own);
            move_strips_atomically(
                &self.glow_hwnds,
                &field.strips,
                &self.glow_visible,
                Some(after),
            );
        }
    }

    fn hide_glow(&mut self) {
        for k in 0..4 {
            if self.glow_visible[k] {
                unsafe {
                    let _ = ShowWindow(self.glow_hwnds[k], SW_HIDE);
                }
                self.glow_visible[k] = false;
            }
        }
    }

    fn tick_ripple(&mut self) {
        let Some(anim) = &self.ripple else {
            if self.ripple_visible {
                unsafe {
                    let _ = ShowWindow(self.ripple_hwnd, SW_HIDE);
                }
                self.ripple_visible = false;
            }
            return;
        };
        let progress = anim.started.elapsed().as_secs_f32() / RIPPLE_DURATION_SECS;
        if progress >= 1.0 {
            self.ripple = None;
            if self.ripple_visible {
                unsafe {
                    let _ = ShowWindow(self.ripple_hwnd, SW_HIDE);
                }
                self.ripple_visible = false;
            }
            return;
        }
        let (_, _, scale) = monitor_for_point(anim.point);
        let size = (RIPPLE_SIZE_DIP * scale).round().max(16.0) as u32;
        let style = self.snapshot.config.style;
        let ok = paint_surface_with_d2d(
            &mut self.d2d,
            &mut self.ripple_surface,
            size,
            size,
            |rt, _| draw_ripple(rt, size, progress, style, scale),
        );
        if ok {
            let x = anim.point.x - (size as i32) / 2;
            let y = anim.point.y - (size as i32) / 2;
            self.ripple_surface.present(self.ripple_hwnd, x, y, 255);
            if !self.ripple_visible {
                unsafe {
                    let _ = SetWindowPos(
                        self.ripple_hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                self.ripple_visible = true;
            }
        }
    }

    fn render_and_show_bar(&mut self) {
        let (_, work, scale) = if self.dragging && !self.bar_rect.is_empty() {
            monitor_for_rect(self.bar_rect)
        } else if let Some(bounds) = self.snapshot.target_bounds {
            monitor_for_rect(bounds)
        } else {
            primary_monitor()
        };

        self.bar_scale = scale;
        let show_esc = self.snapshot.phase != OverlayPhase::Stopped;
        let metrics = BarMetrics::compute(scale, show_esc);

        if !self.dragging {
            if let Some(disp) = self.bar_displaced {
                self.bar_rect = Rect {
                    x: disp.x,
                    y: disp.y,
                    width: metrics.total_w,
                    height: metrics.total_h,
                };
            } else {
                let pad = (BAR_SHADOW_DIP * scale).round() as i32;
                let body_w = (BAR_BODY_W_DIP * scale).round() as u32;
                let body_h = (BAR_BODY_H_DIP * scale).round() as u32;
                let body = bar_rect_for_dock(
                    work,
                    body_w,
                    body_h,
                    self.snapshot.config.dock,
                    self.snapshot.config.bar_x,
                    self.snapshot.config.bar_y,
                    scale,
                );
                self.bar_rect = Rect {
                    x: body.x - pad,
                    y: body.y - pad,
                    width: metrics.total_w,
                    height: metrics.total_h,
                };
            }
        }

        let phase = self.snapshot.phase;
        let detail = self.snapshot.detail.clone();
        let style = self.snapshot.config.style;
        let labels = self.snapshot.labels.clone();
        let hover = self.bar_hover;
        let pressed = self.bar_pressed;
        let menu_open = self.menu_visible;

        let ok = paint_surface_with_d2d(
            &mut self.d2d,
            &mut self.bar_surface,
            metrics.total_w,
            metrics.total_h,
            |rt, d2d| {
                draw_bar(
                    rt, d2d, &metrics, phase, &detail, style, &labels, hover, pressed, menu_open,
                );
            },
        );

        if ok {
            self.bar_surface
                .present(self.bar_hwnd, self.bar_rect.x, self.bar_rect.y, 255);
            if !self.bar_visible {
                unsafe {
                    let _ = ShowWindow(self.bar_hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.bar_hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                self.bar_visible = true;
            }
        }
    }

    fn hide_bar(&mut self) {
        if self.bar_visible {
            unsafe {
                let _ = ShowWindow(self.bar_hwnd, SW_HIDE);
            }
            self.bar_visible = false;
            self.bar_hover = BarHit::None;
            self.bar_pressed = BarHit::None;
            self.dragging = false;
        }
    }

    fn toggle_menu(&mut self) {
        if self.menu_visible {
            self.close_menu();
        } else {
            self.menu_page = MenuPage::Main;
            self.menu_hover = None;
            self.menu_pressed = None;
            self.menu_visible = true;
            self.render_and_show_bar();
            self.render_and_show_menu();
            self.ensure_timer_state();
        }
    }

    fn close_menu(&mut self) {
        if !self.menu_visible {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.menu_hwnd, SW_HIDE);
        }
        self.menu_visible = false;
        self.menu_layout = None;
        self.menu_hover = None;
        self.menu_pressed = None;
        if self.bar_visible {
            self.render_and_show_bar();
        }
    }

    fn render_and_show_menu(&mut self) {
        if !self.bar_visible {
            self.close_menu();
            return;
        }
        let (_, work, scale) = monitor_for_rect(self.bar_rect);
        let layout = MenuLayout::build(
            self.menu_page,
            &self.snapshot.config,
            &self.snapshot.labels,
            scale,
            self.snapshot.background_driver,
        );

        let bar_pad = (BAR_SHADOW_DIP * scale).round() as i32;
        let menu_pad = (MENU_SHADOW_DIP * scale).round() as i32;
        let gap = (8.0 * scale).round() as i32;
        let bar_body_right = self.bar_rect.right() - bar_pad;
        let bar_body_top = self.bar_rect.y + bar_pad;
        let bar_body_bottom = self.bar_rect.bottom() - bar_pad;
        let menu_body_w = layout.total_w as i32 - menu_pad * 2;
        let menu_body_h = layout.total_h as i32 - menu_pad * 2;

        // Align menu right edge with bar right edge, opening downward unless near bottom.
        let mut bx = bar_body_right - menu_body_w;
        bx = bx.clamp(work.x + gap, (work.right() - gap - menu_body_w).max(work.x));
        let below_y = bar_body_bottom + gap;
        let by = if below_y + menu_body_h <= work.bottom() - gap {
            below_y
        } else {
            (bar_body_top - gap - menu_body_h).max(work.y + gap)
        };

        self.menu_rect = Rect {
            x: bx - menu_pad,
            y: by - menu_pad,
            width: layout.total_w,
            height: layout.total_h,
        };

        let hover = self.menu_hover;
        let pressed = self.menu_pressed;
        let ok = paint_surface_with_d2d(
            &mut self.d2d,
            &mut self.menu_surface,
            layout.total_w,
            layout.total_h,
            |rt, d2d| {
                draw_menu(rt, d2d, &layout, hover, pressed);
            },
        );

        self.menu_layout = Some(layout);

        if ok {
            self.menu_surface
                .present(self.menu_hwnd, self.menu_rect.x, self.menu_rect.y, 255);
            unsafe {
                let _ = ShowWindow(self.menu_hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.menu_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    fn defer_update_config(&mut self, mutate: super::PrefsMutator) {
        let cb = self.callbacks.on_update_config.clone();
        self.deferred.push(Box::new(move || cb(mutate)));
    }

    fn execute_menu_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::BackToMain => {
                self.menu_page = MenuPage::Main;
                self.menu_hover = None;
                self.menu_pressed = None;
                self.render_and_show_menu();
            }
            MenuAction::OpenMoveBar => {
                self.menu_page = MenuPage::MoveBar;
                self.menu_hover = None;
                self.menu_pressed = None;
                self.render_and_show_menu();
            }
            MenuAction::ToggleGlow if !self.snapshot.background_driver => {
                self.snapshot.config.glow = !self.snapshot.config.glow;
                let v = self.snapshot.config.glow;
                self.defer_update_config(Box::new(move |p| p.computer_use_glow = v));
                self.render_and_show_menu();
            }
            MenuAction::CycleBrightness if !self.snapshot.background_driver => {
                let next = self.snapshot.config.brightness.next();
                self.snapshot.config.brightness = next;
                self.defer_update_config(Box::new(move |p| {
                    p.computer_use_glow_brightness = next;
                }));
                self.render_and_show_menu();
            }
            MenuAction::CycleStyle if !self.snapshot.background_driver => {
                let next = self.snapshot.config.style.toggle();
                self.snapshot.config.style = next;
                self.glow_ramp = GlowRamp::for_style(next, self.snapshot.phase);
                self.defer_update_config(Box::new(move |p| {
                    p.computer_use_glow_style = next;
                }));
                self.render_and_show_bar();
                self.render_and_show_menu();
            }
            MenuAction::ToggleRipple if !self.snapshot.background_driver => {
                self.snapshot.config.click_ripple = !self.snapshot.config.click_ripple;
                let v = self.snapshot.config.click_ripple;
                self.defer_update_config(Box::new(move |p| {
                    p.computer_use_click_ripple = v;
                }));
                self.render_and_show_menu();
            }
            MenuAction::ToggleRecordings if !self.snapshot.background_driver => {
                self.snapshot.config.show_in_recordings = !self.snapshot.config.show_in_recordings;
                let v = self.snapshot.config.show_in_recordings;
                self.apply_capture_affinity();
                self.defer_update_config(Box::new(move |p| {
                    p.computer_use_show_in_recordings = v;
                }));
                self.render_and_show_menu();
            }
            MenuAction::ToggleGlow
            | MenuAction::CycleBrightness
            | MenuAction::CycleStyle
            | MenuAction::ToggleRipple
            | MenuAction::ToggleRecordings => {}
            MenuAction::PickDock(dock) => {
                self.snapshot.config.dock = dock;
                self.snapshot.config.bar_x = None;
                self.snapshot.config.bar_y = None;
                self.bar_displaced = None;
                self.close_menu();
                self.render_and_show_bar();
                self.defer_update_config(Box::new(move |p| {
                    p.computer_use_bar_dock = dock;
                    p.computer_use_bar_x = None;
                    p.computer_use_bar_y = None;
                }));
            }
            MenuAction::ResetDock => {
                self.execute_menu_action(MenuAction::PickDock(OverlayBarDock::TopCenter));
            }
            MenuAction::OpenAllSettings => {
                self.close_menu();
                let cb = self.callbacks.on_open_settings.clone();
                self.deferred.push(Box::new(move || cb()));
            }
        }
    }

    fn on_bar_mouse_move(&mut self, lx: i32, ly: i32) {
        if !self.bar_tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.bar_hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.bar_tracking = true;
        }

        if self.dragging {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let dx = pt.x - self.drag_start_cursor.x;
                let dy = pt.y - self.drag_start_cursor.y;
                if !self.drag_moved && (dx.abs() >= 4 || dy.abs() >= 4) {
                    self.drag_moved = true;
                    self.close_menu();
                }
                if self.drag_moved {
                    let (_, work, scale) = monitor_for_point(Point { x: pt.x, y: pt.y });
                    let pad = (BAR_SHADOW_DIP * scale).round() as i32;
                    let body_w = self.bar_rect.width as i32 - pad * 2;
                    let body_h = self.bar_rect.height as i32 - pad * 2;
                    let raw_bx = self.drag_start_rect.x + pad + dx;
                    let raw_by = self.drag_start_rect.y + pad + dy;
                    let clamped_bx = raw_bx.clamp(work.x, (work.right() - body_w).max(work.x));
                    let clamped_by = raw_by.clamp(work.y, (work.bottom() - body_h).max(work.y));
                    self.bar_rect.x = clamped_bx - pad;
                    self.bar_rect.y = clamped_by - pad;
                    self.bar_surface
                        .present(self.bar_hwnd, self.bar_rect.x, self.bar_rect.y, 255);
                }
            }
            return;
        }

        let metrics = BarMetrics::compute(self.bar_scale, self.snapshot.phase != OverlayPhase::Stopped);
        let hit = metrics.hit_test(lx, ly);
        if hit != self.bar_hover {
            self.bar_hover = hit;
            self.render_and_show_bar();
        }
    }

    fn on_bar_mouse_down(&mut self, lx: i32, ly: i32) {
        let metrics = BarMetrics::compute(self.bar_scale, self.snapshot.phase != OverlayPhase::Stopped);
        let hit = metrics.hit_test(lx, ly);
        self.bar_pressed = hit;
        if hit == BarHit::Body {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                self.dragging = true;
                self.drag_moved = false;
                self.drag_start_cursor = Point { x: pt.x, y: pt.y };
                self.drag_start_rect = self.bar_rect;
                unsafe {
                    SetCapture(self.bar_hwnd);
                }
            }
        } else if hit != BarHit::None {
            self.render_and_show_bar();
        }
    }

    fn on_bar_mouse_up(&mut self, lx: i32, ly: i32) {
        let was_pressed = self.bar_pressed;
        self.bar_pressed = BarHit::None;

        if self.dragging {
            unsafe {
                let _ = ReleaseCapture();
            }
            let moved = self.drag_moved;
            self.dragging = false;
            self.drag_moved = false;
            if moved {
                let (_, work, scale) = monitor_for_rect(self.bar_rect);
                let pad = (BAR_SHADOW_DIP * scale).round() as i32;
                let body = Rect {
                    x: self.bar_rect.x + pad,
                    y: self.bar_rect.y + pad,
                    width: self.bar_rect.width.saturating_sub((pad * 2) as u32),
                    height: self.bar_rect.height.saturating_sub((pad * 2) as u32),
                };
                let (dock, fx, fy) = snap_bar_position(work, body, scale);
                self.snapshot.config.dock = dock;
                self.snapshot.config.bar_x = fx;
                self.snapshot.config.bar_y = fy;
                self.bar_displaced = None;
                self.render_and_show_bar();
                if self.prompt_visible {
                    self.render_and_show_prompt();
                }
                self.defer_update_config(Box::new(move |p| {
                    p.computer_use_bar_dock = dock;
                    p.computer_use_bar_x = fx;
                    p.computer_use_bar_y = fy;
                }));
            } else if self.snapshot.phase == OverlayPhase::WaitingApproval {
                let cb = self.callbacks.on_focus_yaca.clone();
                self.deferred.push(Box::new(move || cb()));
            }
            return;
        }

        let metrics = BarMetrics::compute(self.bar_scale, self.snapshot.phase != OverlayPhase::Stopped);
        let hit = metrics.hit_test(lx, ly);
        self.render_and_show_bar();
        if hit == was_pressed {
            match hit {
                BarHit::StopOrClose => {
                    self.close_menu();
                    if self.snapshot.phase == OverlayPhase::Stopped {
                        let cb = self.callbacks.on_dismiss.clone();
                        self.deferred.push(Box::new(move || cb()));
                    } else {
                        let cb = self.callbacks.on_stop.clone();
                        self.deferred.push(Box::new(move || cb(false)));
                    }
                }
                BarHit::Settings => self.toggle_menu(),
                _ => {}
            }
        }
    }

    fn on_menu_mouse_move(&mut self, lx: i32, ly: i32) {
        if !self.menu_tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.menu_hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.menu_tracking = true;
        }
        let hit = self.menu_layout.as_ref().and_then(|l| l.hit_test(lx, ly));
        if hit != self.menu_hover {
            self.menu_hover = hit;
            self.render_and_show_menu();
        }
    }

    fn on_menu_mouse_down(&mut self, lx: i32, ly: i32) {
        let hit = self.menu_layout.as_ref().and_then(|l| l.hit_test(lx, ly));
        if hit != self.menu_pressed {
            self.menu_pressed = hit;
            self.render_and_show_menu();
        }
    }

    fn on_menu_mouse_up(&mut self, lx: i32, ly: i32) {
        let was = self.menu_pressed.take();
        let hit = self.menu_layout.as_ref().and_then(|l| l.hit_test(lx, ly));
        if was.is_some() && was == hit {
            if let Some(action) = hit {
                self.execute_menu_action(action);
                return;
            }
        }
        if self.menu_visible {
            self.render_and_show_menu();
        }
    }

    fn hide_prompt(&mut self) {
        if !self.prompt_visible {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.prompt_hwnd, SW_HIDE);
        }
        self.prompt_visible = false;
        self.prompt_layout = None;
        self.prompt_hover = None;
        self.prompt_pressed = None;
    }

    fn render_and_show_prompt(&mut self) {
        let Some(approval) = self.snapshot.pending_approval.clone() else {
            self.hide_prompt();
            return;
        };

        let (_, work, scale) = if self.bar_visible && !self.bar_rect.is_empty() {
            monitor_for_rect(self.bar_rect)
        } else if let Some(bounds) = self.snapshot.target_bounds {
            monitor_for_rect(bounds)
        } else {
            primary_monitor()
        };

        let labels = self.snapshot.labels.clone();
        let layout = PromptLayout::build(&approval, &labels, scale);
        let prompt_pad = (PROMPT_SHADOW_DIP * scale).round() as i32;
        let gap = (8.0 * scale).round() as i32;
        let card_body_w = layout.total_w as i32 - prompt_pad * 2;
        let card_body_h = layout.total_h as i32 - prompt_pad * 2;

        let (bx, by) = if self.bar_visible && !self.bar_rect.is_empty() {
            let bar_pad = (BAR_SHADOW_DIP * scale).round() as i32;
            let bar_body_left = self.bar_rect.x + bar_pad;
            let bar_body_w = self.bar_rect.width as i32 - bar_pad * 2;
            let bar_body_top = self.bar_rect.y + bar_pad;
            let bar_body_bottom = self.bar_rect.bottom() - bar_pad;

            let centered_x = bar_body_left + (bar_body_w - card_body_w) / 2;
            let x = centered_x.clamp(work.x + gap, (work.right() - gap - card_body_w).max(work.x));
            let below_y = bar_body_bottom + gap;
            let y = if below_y + card_body_h <= work.bottom() - gap {
                below_y
            } else {
                (bar_body_top - gap - card_body_h).max(work.y + gap)
            };
            (x, y)
        } else {
            let body_w = (PROMPT_BODY_W_DIP * scale).round() as i32;
            let x = work.x + ((work.width as i32 - body_w) / 2).max(gap);
            let y = work.y + (18.0 * scale).round() as i32;
            (
                x.clamp(work.x + gap, (work.right() - gap - card_body_w).max(work.x)),
                y.clamp(work.y + gap, (work.bottom() - gap - card_body_h).max(work.y)),
            )
        };

        self.prompt_rect = Rect {
            x: bx - prompt_pad,
            y: by - prompt_pad,
            width: layout.total_w,
            height: layout.total_h,
        };

        let hover = self.prompt_hover;
        let pressed = self.prompt_pressed;
        let ok = paint_surface_with_d2d(
            &mut self.d2d,
            &mut self.prompt_surface,
            layout.total_w,
            layout.total_h,
            |rt, d2d| {
                draw_prompt(rt, d2d, &layout, &approval, &labels, hover, pressed);
            },
        );

        self.prompt_layout = Some(layout);

        if ok {
            set_capture_excluded(self.prompt_hwnd, true);
            self.prompt_surface
                .present(self.prompt_hwnd, self.prompt_rect.x, self.prompt_rect.y, 255);
            unsafe {
                let _ = ShowWindow(self.prompt_hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.prompt_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            self.prompt_visible = true;
        }
    }

    fn on_prompt_mouse_move(&mut self, lx: i32, ly: i32) {
        if !self.prompt_tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.prompt_hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.prompt_tracking = true;
        }
        let hit = self.prompt_layout.as_ref().and_then(|l| l.hit_test(lx, ly));
        if hit != self.prompt_hover {
            self.prompt_hover = hit;
            self.render_and_show_prompt();
        }
    }

    fn on_prompt_mouse_down(&mut self, lx: i32, ly: i32) {
        let hit = self.prompt_layout.as_ref().and_then(|l| l.hit_test(lx, ly));
        if hit != self.prompt_pressed {
            self.prompt_pressed = hit;
            self.render_and_show_prompt();
        }
    }

    fn on_prompt_mouse_up(&mut self, lx: i32, ly: i32) {
        let was = self.prompt_pressed.take();
        let hit = self.prompt_layout.as_ref().and_then(|l| l.hit_test(lx, ly));
        if was.is_some() && was == hit {
            if let (Some(action), Some(approval)) = (hit, self.snapshot.pending_approval.take()) {
                let answer = match action {
                    PromptAction::Allow => PermissionAnswer::Allow,
                    PromptAction::AllowSession => match approval.session_scope {
                        Some(scope) => PermissionAnswer::AllowAlways { scope },
                        None => PermissionAnswer::Allow,
                    },
                    PromptAction::Deny => PermissionAnswer::Deny { reason: None },
                };
                self.hide_prompt();
                let cb = self.callbacks.on_answer_permission.clone();
                let sid = approval.session_id;
                let rid = approval.request_id;
                self.deferred.push(Box::new(move || cb(sid, rid, answer)));
                return;
            }
        }
        if self.prompt_visible {
            self.render_and_show_prompt();
        }
    }
}

fn paint_surface_with_d2d(
    d2d_slot: &mut Option<D2dContext>,
    surface: &mut LayeredSurface,
    width: u32,
    height: u32,
    draw: impl Fn(&ID2D1DCRenderTarget, &D2dContext),
) -> bool {
    for attempt in 0..2 {
        let Some(ctx) = d2d_slot.as_ref() else {
            if attempt == 0 {
                *d2d_slot = D2dContext::new().ok();
                continue;
            }
            return false;
        };
        match surface.paint_d2d(ctx, width, height, |rt| draw(rt, ctx)) {
            PaintResult::Ok => return true,
            PaintResult::RecreateTarget => {
                *d2d_slot = D2dContext::new().ok();
            }
            PaintResult::Failed => return false,
        }
    }
    false
}

unsafe fn is_yaca_injected_input() -> bool {
    GetMessageExtraInfo().0 as usize == YACA_INPUT_EXTRA_INFO
}

unsafe extern "system" fn wnd_proc_passive(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if msg == WM_MOUSEACTIVATE {
            return Some(LRESULT(MA_NOACTIVATE as isize));
        }
        None
    }));
    if let Ok(Some(res)) = result {
        return res;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn wnd_proc_bar(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_APP_WAKE => {
            let _ = with_state(OverlayThread::drain_queue);
            Some(LRESULT(0))
        }
        WM_APP_DISMISS_POPUPS => {
            let _ = with_state(|s| {
                s.close_menu();
                s.hide_prompt();
            });
            Some(LRESULT(0))
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            let _ = with_state(OverlayThread::tick_frame);
            Some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            let _ = with_state(|s| {
                s.dragging = false;
                s.drag_moved = false;
                s.bar_pressed = BarHit::None;
            });
            Some(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_bar_mouse_move(x, y));
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            let _ = with_state(|s| {
                s.bar_tracking = false;
                if s.bar_hover != BarHit::None {
                    s.bar_hover = BarHit::None;
                    s.render_and_show_bar();
                }
            });
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_bar_mouse_down(x, y));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_bar_mouse_up(x, y));
            Some(LRESULT(0))
        }
        WM_SETCURSOR => {
            let hand = with_state(|s| {
                matches!(s.bar_hover, BarHit::StopOrClose | BarHit::Settings)
                    || (s.bar_hover == BarHit::Body
                        && s.snapshot.phase == OverlayPhase::WaitingApproval)
            })
            .unwrap_or(false);
            let cursor_id = if hand { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(Some(cur));
            }
            Some(LRESULT(1))
        }
        _ => None,
    }));
    if let Ok(Some(res)) = result {
        return res;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn wnd_proc_menu(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_MOUSEMOVE => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_menu_mouse_move(x, y));
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            let _ = with_state(|s| {
                s.menu_tracking = false;
                if s.menu_hover.is_some() {
                    s.menu_hover = None;
                    s.render_and_show_menu();
                }
            });
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_menu_mouse_down(x, y));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_menu_mouse_up(x, y));
            Some(LRESULT(0))
        }
        WM_SETCURSOR => {
            let hand = with_state(|s| s.menu_hover.is_some()).unwrap_or(false);
            let cursor_id = if hand { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(Some(cur));
            }
            Some(LRESULT(1))
        }
        _ => None,
    }));
    if let Ok(Some(res)) = result {
        return res;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn wnd_proc_prompt(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_MOUSEMOVE => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_prompt_mouse_move(x, y));
            Some(LRESULT(0))
        }
        WM_MOUSELEAVE => {
            let _ = with_state(|s| {
                s.prompt_tracking = false;
                if s.prompt_hover.is_some() {
                    s.prompt_hover = None;
                    s.render_and_show_prompt();
                }
            });
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_prompt_mouse_down(x, y));
            Some(LRESULT(0))
        }
        WM_LBUTTONUP => {
            if is_yaca_injected_input() {
                return Some(LRESULT(0));
            }
            let (x, y) = unpack_lparam_xy(lparam);
            let _ = with_state(|s| s.on_prompt_mouse_up(x, y));
            Some(LRESULT(0))
        }
        WM_SETCURSOR => {
            let hand = with_state(|s| s.prompt_hover.is_some()).unwrap_or(false);
            let cursor_id = if hand { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = LoadCursorW(None, cursor_id) {
                SetCursor(Some(cur));
            }
            Some(LRESULT(1))
        }
        _ => None,
    }));
    if let Ok(Some(res)) = result {
        return res;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            // Ignore synthetic keystrokes injected by ComputerAct itself.
            if (kb.flags.0 & LLKHF_INJECTED.0) == 0 {
                let is_esc = kb.vkCode == u32::from(VK_ESCAPE.0);
                let is_backup_kill = kb.vkCode == u32::from(VK_F12.0)
                    && (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0
                    && (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0;

                if is_esc || is_backup_kill {
                    let shared = HOOK_SHARED.try_read().ok().and_then(|g| g.clone());
                    if let Some(shared) = shared {
                        match shared.phase.load(Ordering::Acquire) {
                            HOOK_PHASE_STOPPED => {
                                (shared.on_dismiss)();
                            }
                            HOOK_PHASE_ACTIVE => {
                                let wake = shared.wake_hwnd.load(Ordering::Acquire);
                                if wake != 0 {
                                    let _ = PostMessageW(
                                        Some(HWND(wake as *mut std::ffi::c_void)),
                                        WM_APP_DISMISS_POPUPS,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                                (shared.on_stop)(true);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }));
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn win_event_location_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if id_object == OBJID_WINDOW.0 && id_child == 0 && !hwnd.0.is_null() {
            let _ = with_state(|s| s.sync_glow_location_fast(hwnd));
        }
    }));
}

fn unpack_lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as u32;
    let x = (raw & 0xffff) as i16 as i32;
    let y = ((raw >> 16) & 0xffff) as i16 as i32;
    (x, y)
}

fn point_in_rect(x: i32, y: i32, r: Rect) -> bool {
    x >= r.x && x < r.right() && y >= r.y && y < r.bottom()
}
