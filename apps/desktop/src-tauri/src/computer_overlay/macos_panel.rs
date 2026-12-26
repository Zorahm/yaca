//! Native macOS non-activating `NSPanel` UI for Computer Use:
//! - a compact floating status/Stop pill shown while Computer Use is engaged
//! - a floating permission approval card (`PendingApproval`) with Allow,
//!   Allow in session, and Deny buttons
//!
//! Both panels use `NSWindowStyleMaskNonactivatingPanel | NSWindowStyleMaskBorderless`,
//! `NSFloatingWindowLevel`, `canJoinAllSpaces`, `hidesOnDeactivate = false`, and
//! `sharingType = NSWindowSharingNone` so the user can approve, deny, or stop
//! desktop actions with a single click without ever activating Yaca or stealing
//! keyboard/mouse focus from the target application.
//!
//! All functions in this module MUST be called on the macOS main thread inside
//! an active [`super::macos_objc::AutoreleasePool`].

use std::cell::RefCell;
use std::ffi::{c_void, CString};
use std::sync::{Arc, OnceLock};

use yaca_core::computer::Point;

use super::glow::OverlayPhase;
use super::macos_model::{
    button_tag_to_answer, cg_point_to_cocoa, pill_avoidance_cocoa, pill_frame_cocoa,
    prompt_frame_cocoa, top_down_to_cocoa, MacButtonSpec, MacPanelButtonTag, MacPillLayout,
    MacPromptLayout, MacRect, PANEL_MARGIN,
};
use super::macos_objc::{
    class, class_addMethod, msg_id_0, msg_id_1_rect, msg_id_1_usize, msg_id_2_f64,
    msg_id_init_panel, msg_isize_0, msg_ptr_0, msg_rect_0, msg_usize_0, msg_void_0,
    msg_void_1_bool, msg_void_1_f64, msg_void_1_id, msg_void_1_isize, msg_void_1_ptr,
    msg_void_1_sel, msg_void_1_usize, msg_void_rect_bool, ns_color, ns_string,
    objc_allocateClassPair, objc_registerClassPair, objc_release, sel, CGPoint, CGRect, Class, Id,
    ObjcBool, Sel, NIL, NO, NS_BACKING_STORE_BUFFERED, NS_BUTTON_TYPE_MOMENTARY_CHANGE,
    NS_FLOATING_WINDOW_LEVEL, NS_FOCUS_RING_TYPE_NONE, NS_FONT_WEIGHT_MEDIUM,
    NS_FONT_WEIGHT_REGULAR, NS_FONT_WEIGHT_SEMIBOLD, NS_LINE_BREAK_BY_TRUNCATING_TAIL,
    NS_LINE_BREAK_BY_WORD_WRAPPING, NS_TEXT_ALIGNMENT_CENTER, NS_TEXT_ALIGNMENT_LEFT,
    NS_WINDOW_COLLECTION_CAN_JOIN_ALL_SPACES, NS_WINDOW_COLLECTION_FULL_SCREEN_AUXILIARY,
    NS_WINDOW_COLLECTION_IGNORES_CYCLE, NS_WINDOW_COLLECTION_STATIONARY, NS_WINDOW_SHARING_NONE,
    NS_WINDOW_STYLE_MASK_BORDERLESS, NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL, YES,
};
use super::{OverlayCallbacks, OverlayLabels, OverlayStateSnapshot, PendingApproval};
use crate::prefs::GlowStyle;

type Rgba = (f64, f64, f64, f64);

struct ObjCClasses {
    panel_cls: Class,
    button_cls: Class,
    label_cls: Class,
    target_cls: Class,
}

// SAFETY: Objective-C `Class` pointers registered once at startup are immutable
// process-global metadata pointers.
unsafe impl Send for ObjCClasses {}
unsafe impl Sync for ObjCClasses {}

static OBJC_CLASSES: OnceLock<ObjCClasses> = OnceLock::new();

struct MacPanelState {
    callbacks: OverlayCallbacks,
    action_target: Id,
    pill_panel: Id,
    pill_visible: bool,
    pill_frame: MacRect,
    prompt_panel: Id,
    prompt_visible: bool,
    current_phase: OverlayPhase,
    current_approval: Option<PendingApproval>,
}

impl Drop for MacPanelState {
    fn drop(&mut self) {
        unsafe {
            for panel in [self.prompt_panel, self.pill_panel] {
                if !panel.is_null() {
                    msg_void_1_id(panel, sel("orderOut:"), NIL);
                    msg_void_0(panel, sel("close"));
                    objc_release(panel);
                }
            }
            if !self.action_target.is_null() {
                objc_release(self.action_target);
            }
        }
    }
}

thread_local! {
    static PANEL_STATE: RefCell<Option<MacPanelState>> = const { RefCell::new(None) };
}

extern "C" fn panel_cannot_become_key(_this: Id, _cmd: Sel) -> ObjcBool {
    NO
}

extern "C" fn panel_cancel_operation(_this: Id, _cmd: Sel, _sender: Id) {
    let cb = PANEL_STATE.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.callbacks.on_stop.clone()))
    });
    if let Some(cb) = cb {
        cb(true);
    }
}

extern "C" fn button_accepts_first_mouse(_this: Id, _cmd: Sel, _event: Id) -> ObjcBool {
    YES
}

extern "C" fn label_hit_test_passthrough(_this: Id, _cmd: Sel, _point: CGPoint) -> Id {
    NIL
}

extern "C" fn target_on_button_click(_this: Id, _cmd: Sel, sender: Id) {
    let raw_tag = unsafe { msg_isize_0(sender, sel("tag")) };
    let Some(tag) = MacPanelButtonTag::from_tag(raw_tag) else {
        return;
    };

    enum PendingDispatch {
        Stop(Arc<dyn Fn(bool) + Send + Sync>),
        Dismiss(Arc<dyn Fn() + Send + Sync>),
        Answer(super::AnswerPermissionCallback, PendingApproval, MacPanelButtonTag),
    }

    let dispatch = PANEL_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let state = guard.as_mut()?;
        match tag {
            MacPanelButtonTag::StopOrDismiss => {
                if state.current_phase == OverlayPhase::Stopped {
                    Some(PendingDispatch::Dismiss(state.callbacks.on_dismiss.clone()))
                } else {
                    Some(PendingDispatch::Stop(state.callbacks.on_stop.clone()))
                }
            }
            MacPanelButtonTag::Allow
            | MacPanelButtonTag::AllowSession
            | MacPanelButtonTag::Deny => {
                let approval = state.current_approval.take()?;
                state.hide_prompt();
                Some(PendingDispatch::Answer(
                    state.callbacks.on_answer_permission.clone(),
                    approval,
                    tag,
                ))
            }
        }
    });

    match dispatch {
        Some(PendingDispatch::Stop(cb)) => cb(false),
        Some(PendingDispatch::Dismiss(cb)) => cb(),
        Some(PendingDispatch::Answer(cb, approval, tag)) => {
            if let Some(answer) = button_tag_to_answer(tag, approval.session_scope) {
                cb(approval.session_id, approval.request_id, answer);
            }
        }
        None => {}
    }
}

fn ensure_objc_classes() -> &'static ObjCClasses {
    OBJC_CLASSES.get_or_init(|| unsafe {
        let panel_cls = register_subclass("NSPanel", "YacaNonActivatingPanel", |cls| {
            add_method(cls, "canBecomeKeyWindow", panel_cannot_become_key as *const c_void, "c@:");
            add_method(cls, "canBecomeMainWindow", panel_cannot_become_key as *const c_void, "c@:");
            add_method(cls, "cancelOperation:", panel_cancel_operation as *const c_void, "v@:@");
        });
        let button_cls = register_subclass("NSButton", "YacaOverlayButton", |cls| {
            add_method(cls, "acceptsFirstMouse:", button_accepts_first_mouse as *const c_void, "c@:@");
        });
        let label_cls = register_subclass("NSTextField", "YacaPassThroughLabel", |cls| {
            add_method(cls, "hitTest:", label_hit_test_passthrough as *const c_void, "@@:{CGPoint=dd}");
        });
        let target_cls = register_subclass("NSObject", "YacaPanelActionTarget", |cls| {
            add_method(cls, "onButtonClick:", target_on_button_click as *const c_void, "v@:@");
        });
        ObjCClasses {
            panel_cls,
            button_cls,
            label_cls,
            target_cls,
        }
    })
}

unsafe fn register_subclass(
    super_name: &str,
    sub_name: &str,
    configure: impl FnOnce(Class),
) -> Class {
    let existing = class(sub_name);
    if !existing.is_null() {
        return existing;
    }
    let super_cls = class(super_name);
    let c_name = CString::new(sub_name).expect("class name contains NUL");
    let cls = objc_allocateClassPair(super_cls, c_name.as_ptr(), 0);
    if cls.is_null() {
        return super_cls;
    }
    configure(cls);
    objc_registerClassPair(cls);
    cls
}

unsafe fn add_method(cls: Class, selector_name: &str, imp: *const c_void, types: &str) {
    let c_types = CString::new(types).expect("type encoding contains NUL");
    let _ = class_addMethod(cls, sel(selector_name), imp, c_types.as_ptr());
}

unsafe fn create_panel(panel_cls: Class, initial_frame: MacRect) -> Id {
    let alloc = msg_id_0(panel_cls, sel("alloc"));
    let style = NS_WINDOW_STYLE_MASK_BORDERLESS | NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL;
    let panel = msg_id_init_panel(
        alloc,
        sel("initWithContentRect:styleMask:backing:defer:"),
        CGRect::from(initial_frame),
        style,
        NS_BACKING_STORE_BUFFERED,
        NO,
    );
    if panel.is_null() {
        return NIL;
    }
    msg_void_1_isize(panel, sel("setLevel:"), NS_FLOATING_WINDOW_LEVEL);
    msg_void_1_usize(
        panel,
        sel("setCollectionBehavior:"),
        NS_WINDOW_COLLECTION_CAN_JOIN_ALL_SPACES
            | NS_WINDOW_COLLECTION_STATIONARY
            | NS_WINDOW_COLLECTION_IGNORES_CYCLE
            | NS_WINDOW_COLLECTION_FULL_SCREEN_AUXILIARY,
    );
    msg_void_1_bool(panel, sel("setHidesOnDeactivate:"), NO);
    msg_void_1_bool(panel, sel("setFloatingPanel:"), YES);
    msg_void_1_bool(panel, sel("setBecomesKeyOnlyIfNeeded:"), YES);
    msg_void_1_bool(panel, sel("setOpaque:"), NO);
    msg_void_1_id(panel, sel("setBackgroundColor:"), msg_id_0(class("NSColor"), sel("clearColor")));
    msg_void_1_bool(panel, sel("setHasShadow:"), YES);
    msg_void_1_bool(panel, sel("setReleasedWhenClosed:"), NO);
    msg_void_1_bool(panel, sel("setIgnoresMouseEvents:"), NO);
    // Keep floating Computer Use UI out of screenshots so the model never
    // mistakes its own prompt or Stop pill for target app controls.
    msg_void_1_usize(panel, sel("setSharingType:"), NS_WINDOW_SHARING_NONE);
    panel
}

/// Initializes the main-thread macOS non-activating floating panels.
pub fn init_panels(callbacks: OverlayCallbacks) {
    let classes = ensure_objc_classes();
    unsafe {
        let action_target = msg_id_0(msg_id_0(classes.target_cls, sel("alloc")), sel("init"));
        let initial = MacRect::new(0.0, 0.0, 1.0, 1.0);
        let pill_panel = create_panel(classes.panel_cls, initial);
        let prompt_panel = create_panel(classes.panel_cls, initial);
        PANEL_STATE.with(|cell| {
            *cell.borrow_mut() = Some(MacPanelState {
                callbacks,
                action_target,
                pill_panel,
                pill_visible: false,
                pill_frame: initial,
                prompt_panel,
                prompt_visible: false,
                current_phase: OverlayPhase::Idle,
                current_approval: None,
            });
        });
    }
}

/// Updates the floating pill and permission approval card from a new snapshot.
pub fn apply_snapshot(snap: OverlayStateSnapshot) {
    PANEL_STATE.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.apply_snapshot(snap);
        }
    });
}

/// Slides the floating status pill away from an upcoming pointer action.
pub fn avoid_input_point(point: Point) {
    PANEL_STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(state) = guard.as_mut() else {
            return;
        };
        if !state.pill_visible || state.pill_panel.is_null() {
            return;
        }
        let (primary_h, visible) = screen_geometry();
        let cocoa_pt = cg_point_to_cocoa(point, primary_h);
        if let Some(moved) = pill_avoidance_cocoa(state.pill_frame, visible, cocoa_pt) {
            state.pill_frame = moved;
            unsafe {
                msg_void_rect_bool(state.pill_panel, sel("setFrame:display:"), CGRect::from(moved), YES);
            }
        }
    });
}

/// Destroys and releases both floating panels on application shutdown.
pub fn shutdown_panels() {
    PANEL_STATE.with(|cell| drop(cell.borrow_mut().take()));
}

impl MacPanelState {
    fn apply_snapshot(&mut self, snap: OverlayStateSnapshot) {
        self.current_phase = snap.phase;
        if snap.phase == OverlayPhase::Idle {
            self.current_approval = None;
            self.hide_prompt();
            self.hide_pill();
            return;
        }

        let (_primary_h, visible) = screen_geometry();
        let pill_frame = pill_frame_cocoa(visible, snap.config.dock);
        self.pill_frame = pill_frame;

        if snap.config.bar || snap.pending_approval.is_some() {
            self.render_pill(&snap, pill_frame);
        } else {
            self.hide_pill();
        }

        if let Some(approval) = snap.pending_approval.clone() {
            self.current_approval = Some(approval.clone());
            self.render_prompt(&approval, &snap.labels, pill_frame, visible);
        } else {
            self.current_approval = None;
            self.hide_prompt();
        }
    }

    fn hide_pill(&mut self) {
        if self.pill_visible && !self.pill_panel.is_null() {
            unsafe { msg_void_1_id(self.pill_panel, sel("orderOut:"), NIL) };
            self.pill_visible = false;
        }
    }

    fn hide_prompt(&mut self) {
        if self.prompt_visible && !self.prompt_panel.is_null() {
            unsafe { msg_void_1_id(self.prompt_panel, sel("orderOut:"), NIL) };
            self.prompt_visible = false;
        }
    }

    fn render_pill(&mut self, snap: &OverlayStateSnapshot, frame: MacRect) {
        if self.pill_panel.is_null() {
            return;
        }
        let classes = ensure_objc_classes();
        let layout = MacPillLayout::build(snap.phase, frame.width);
        let (border, accent, title_text) = match snap.phase {
            OverlayPhase::WaitingApproval => (
                (0.95, 0.70, 0.36, 0.45),
                (0.96, 0.72, 0.38, 1.0),
                snap.labels.waiting_title.as_str(),
            ),
            OverlayPhase::Stopped => (
                (0.94, 0.53, 0.49, 0.45),
                (0.94, 0.53, 0.49, 1.0),
                snap.labels.stopped_title.as_str(),
            ),
            OverlayPhase::Idle | OverlayPhase::Working => match snap.config.style {
                GlowStyle::Aurora => (
                    (0.54, 0.72, 0.96, 0.32),
                    (0.57, 0.78, 0.97, 1.0),
                    snap.labels.working_title.as_str(),
                ),
                GlowStyle::Teal => (
                    (0.45, 0.82, 0.80, 0.34),
                    (0.56, 0.85, 0.84, 1.0),
                    snap.labels.working_title.as_str(),
                ),
            },
        };

        unsafe {
            let h = frame.height;
            // Resize before attaching the root view so AppKit does not squash
            // the content view to the previous panel dimensions.
            msg_void_rect_bool(self.pill_panel, sel("setFrame:display:"), CGRect::from(frame), NO);
            let root = attach_root_card(
                self.pill_panel,
                frame,
                (0.086, 0.102, 0.122, 0.94),
                border,
                14.0,
                1.0,
            );
            add_card_subview(root, top_down_to_cocoa(layout.dot_rect, h), accent, (0.0, 0.0, 0.0, 0.0), 4.0, 0.0);
            add_label(
                root,
                classes.label_cls,
                top_down_to_cocoa(layout.title_rect, h),
                title_text,
                12.5,
                NS_FONT_WEIGHT_SEMIBOLD,
                false,
                accent,
                NS_TEXT_ALIGNMENT_LEFT,
                1,
            );
            let detail_text = if snap.detail.is_empty() {
                snap.labels.working_default.as_str()
            } else {
                snap.detail.as_str()
            };
            add_label(
                root,
                classes.label_cls,
                top_down_to_cocoa(layout.detail_rect, h),
                detail_text,
                11.0,
                NS_FONT_WEIGHT_REGULAR,
                false,
                (0.75, 0.80, 0.87, 1.0),
                NS_TEXT_ALIGNMENT_LEFT,
                1,
            );
            let (bg, bd, fg) = if snap.phase == OverlayPhase::Stopped {
                ((0.18, 0.21, 0.26, 1.0), (1.0, 1.0, 1.0, 0.15), (0.88, 0.91, 0.96, 1.0))
            } else {
                ((0.34, 0.14, 0.17, 1.0), (0.88, 0.42, 0.46, 0.55), (1.0, 0.86, 0.88, 1.0))
            };
            add_button(root, classes, self.action_target, &layout.stop_button, h, bg, bd, fg, NS_FONT_WEIGHT_SEMIBOLD);

            msg_void_rect_bool(self.pill_panel, sel("setFrame:display:"), CGRect::from(frame), YES);
            msg_void_0(self.pill_panel, sel("invalidateShadow"));
            msg_void_0(self.pill_panel, sel("orderFrontRegardless"));
            self.pill_visible = true;
        }
    }

    fn render_prompt(
        &mut self,
        approval: &PendingApproval,
        labels: &OverlayLabels,
        pill_frame: MacRect,
        visible: MacRect,
    ) {
        if self.prompt_panel.is_null() {
            return;
        }
        let classes = ensure_objc_classes();
        let max_w = (visible.width - PANEL_MARGIN * 2.0).max(260.0);
        let layout = MacPromptLayout::build_with_width(approval, labels, max_w);
        let frame = prompt_frame_cocoa(pill_frame, visible, layout.width, layout.height);

        unsafe {
            let h = frame.height;
            // Resize before attaching the root view so AppKit does not squash
            // the content view to `1x1` or the previous prompt's height.
            msg_void_rect_bool(self.prompt_panel, sel("setFrame:display:"), CGRect::from(frame), NO);
            let root = attach_root_card(
                self.prompt_panel,
                frame,
                (0.094, 0.106, 0.125, 0.97),
                (0.95, 0.70, 0.36, 0.45),
                14.0,
                1.2,
            );
            add_card_subview(
                root,
                top_down_to_cocoa(layout.dot_rect, h),
                (0.96, 0.72, 0.38, 1.0),
                (0.0, 0.0, 0.0, 0.0),
                4.0,
                0.0,
            );
            add_label(
                root,
                classes.label_cls,
                top_down_to_cocoa(layout.header_rect, h),
                &labels.waiting_title,
                12.5,
                NS_FONT_WEIGHT_SEMIBOLD,
                false,
                (0.97, 0.76, 0.44, 1.0),
                NS_TEXT_ALIGNMENT_LEFT,
                1,
            );
            let tool_pill = add_card_subview(
                root,
                top_down_to_cocoa(layout.tool_pill_rect, h),
                (0.16, 0.18, 0.22, 1.0),
                (1.0, 1.0, 1.0, 0.08),
                6.0,
                0.8,
            );
            add_label(
                tool_pill,
                classes.label_cls,
                MacRect::new(4.0, 2.0, (layout.tool_pill_rect.width - 8.0).max(20.0), 16.0),
                &approval.tool,
                10.5,
                NS_FONT_WEIGHT_MEDIUM,
                true,
                (0.66, 0.72, 0.80, 1.0),
                NS_TEXT_ALIGNMENT_CENTER,
                1,
            );
            if let Some(cp_rect) = layout.counter_pill_rect {
                let cp = add_card_subview(
                    root,
                    top_down_to_cocoa(cp_rect, h),
                    (0.24, 0.20, 0.14, 1.0),
                    (0.95, 0.70, 0.36, 0.25),
                    6.0,
                    0.8,
                );
                let counter = format!("{}/{}", approval.position, approval.total);
                add_label(
                    cp,
                    classes.label_cls,
                    MacRect::new(2.0, 2.0, (cp_rect.width - 4.0).max(16.0), 16.0),
                    &counter,
                    10.5,
                    NS_FONT_WEIGHT_SEMIBOLD,
                    false,
                    (0.97, 0.76, 0.44, 1.0),
                    NS_TEXT_ALIGNMENT_CENTER,
                    1,
                );
            }
            add_label(
                root,
                classes.label_cls,
                top_down_to_cocoa(layout.target_rect, h),
                &approval.target,
                13.0,
                NS_FONT_WEIGHT_SEMIBOLD,
                false,
                (0.95, 0.96, 0.98, 1.0),
                NS_TEXT_ALIGNMENT_LEFT,
                1,
            );
            add_card_subview(
                root,
                top_down_to_cocoa(layout.detail_box_rect, h),
                (0.059, 0.071, 0.090, 0.95),
                (1.0, 1.0, 1.0, 0.08),
                8.0,
                1.0,
            );
            let detail_text = if approval.detail.is_empty() {
                approval.target.as_str()
            } else {
                approval.detail.as_str()
            };
            add_label(
                root,
                classes.label_cls,
                top_down_to_cocoa(layout.detail_text_rect, h),
                detail_text,
                11.0,
                NS_FONT_WEIGHT_REGULAR,
                true,
                (0.79, 0.83, 0.89, 1.0),
                NS_TEXT_ALIGNMENT_LEFT,
                3,
            );
            if let (Some(nr), Some(note_str)) = (layout.note_rect, approval.note.as_deref()) {
                add_label(
                    root,
                    classes.label_cls,
                    top_down_to_cocoa(nr, h),
                    note_str,
                    11.0,
                    NS_FONT_WEIGHT_REGULAR,
                    false,
                    (0.56, 0.62, 0.70, 1.0),
                    NS_TEXT_ALIGNMENT_LEFT,
                    1,
                );
            }
            for btn in &layout.buttons {
                let (bg, bd, fg, weight) = match btn.tag {
                    MacPanelButtonTag::Allow => (
                        (0.11, 0.52, 0.46, 1.0),
                        (0.20, 0.70, 0.62, 0.85),
                        (0.98, 0.99, 1.0, 1.0),
                        NS_FONT_WEIGHT_SEMIBOLD,
                    ),
                    MacPanelButtonTag::AllowSession => (
                        (0.15, 0.17, 0.22, 1.0),
                        (1.0, 1.0, 1.0, 0.14),
                        (0.86, 0.90, 0.95, 1.0),
                        NS_FONT_WEIGHT_MEDIUM,
                    ),
                    MacPanelButtonTag::Deny | MacPanelButtonTag::StopOrDismiss => (
                        (0.15, 0.17, 0.21, 1.0),
                        (0.84, 0.40, 0.44, 0.36),
                        (0.91, 0.68, 0.71, 1.0),
                        NS_FONT_WEIGHT_MEDIUM,
                    ),
                };
                add_button(root, classes, self.action_target, btn, h, bg, bd, fg, weight);
            }

            msg_void_rect_bool(self.prompt_panel, sel("setFrame:display:"), CGRect::from(frame), YES);
            msg_void_0(self.prompt_panel, sel("invalidateShadow"));
            msg_void_0(self.prompt_panel, sel("orderFrontRegardless"));
            self.prompt_visible = true;
        }
    }
}

/// Returns `(primary_screen_height, active_visible_frame)` in AppKit screen points.
fn screen_geometry() -> (f64, MacRect) {
    unsafe {
        let screens = msg_id_0(class("NSScreen"), sel("screens"));
        let count = msg_usize_0(screens, sel("count"));
        let primary = if count > 0 {
            msg_id_1_usize(screens, sel("objectAtIndex:"), 0)
        } else {
            msg_id_0(class("NSScreen"), sel("mainScreen"))
        };
        if primary.is_null() {
            return (900.0, MacRect::new(0.0, 40.0, 1440.0, 835.0));
        }
        let full = msg_rect_0(primary, sel("frame"));
        let visible = msg_rect_0(primary, sel("visibleFrame"));
        (full.size.height.max(1.0), MacRect::from(visible))
    }
}

/// Attaches a new root `NSView` to `panel` BEFORE configuring `view.layer` so
/// AppKit materializes the backing `CALayer` reliably on all macOS versions.
unsafe fn attach_root_card(
    panel: Id,
    frame: MacRect,
    bg: Rgba,
    border: Rgba,
    radius: f64,
    border_width: f64,
) -> Id {
    let local = MacRect::new(0.0, 0.0, frame.width, frame.height);
    let root = msg_id_1_rect(msg_id_0(class("NSView"), sel("alloc")), sel("initWithFrame:"), CGRect::from(local));
    if root.is_null() {
        return NIL;
    }
    msg_void_1_id(panel, sel("setContentView:"), root);
    style_layer(root, bg, border, radius, border_width);
    // `panel` retains `root`; drop our `+1` ownership while keeping the borrowed pointer.
    objc_release(root);
    root
}

unsafe fn add_card_subview(
    parent: Id,
    frame: MacRect,
    bg: Rgba,
    border: Rgba,
    radius: f64,
    border_width: f64,
) -> Id {
    if parent.is_null() {
        return NIL;
    }
    let view = msg_id_1_rect(msg_id_0(class("NSView"), sel("alloc")), sel("initWithFrame:"), CGRect::from(frame));
    if view.is_null() {
        return NIL;
    }
    msg_void_1_id(parent, sel("addSubview:"), view);
    style_layer(view, bg, border, radius, border_width);
    objc_release(view);
    view
}

unsafe fn style_layer(view: Id, bg: Rgba, border: Rgba, radius: f64, border_width: f64) {
    msg_void_1_bool(view, sel("setWantsLayer:"), YES);
    let mut layer = msg_id_0(view, sel("layer"));
    if layer.is_null() {
        msg_void_0(view, sel("layoutSubtreeIfNeeded"));
        layer = msg_id_0(view, sel("layer"));
    }
    if layer.is_null() {
        return;
    }
    msg_void_1_f64(layer, sel("setCornerRadius:"), radius);
    msg_void_1_bool(layer, sel("setMasksToBounds:"), YES);
    let bg_color = ns_color(bg.0, bg.1, bg.2, bg.3);
    msg_void_1_ptr(layer, sel("setBackgroundColor:"), msg_ptr_0(bg_color, sel("CGColor")));
    if border_width > 0.0 {
        msg_void_1_f64(layer, sel("setBorderWidth:"), border_width);
        let bd_color = ns_color(border.0, border.1, border.2, border.3);
        msg_void_1_ptr(layer, sel("setBorderColor:"), msg_ptr_0(bd_color, sel("CGColor")));
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_label(
    parent: Id,
    label_cls: Class,
    frame: MacRect,
    text: &str,
    font_size: f64,
    font_weight: f64,
    monospace: bool,
    color_rgba: Rgba,
    alignment: isize,
    max_lines: isize,
) {
    if parent.is_null() {
        return;
    }
    let tf = msg_id_1_rect(msg_id_0(label_cls, sel("alloc")), sel("initWithFrame:"), CGRect::from(frame));
    if tf.is_null() {
        return;
    }
    msg_void_1_id(tf, sel("setStringValue:"), ns_string(text));
    msg_void_1_bool(tf, sel("setBezeled:"), NO);
    msg_void_1_bool(tf, sel("setDrawsBackground:"), NO);
    msg_void_1_bool(tf, sel("setEditable:"), NO);
    msg_void_1_bool(tf, sel("setSelectable:"), NO);
    msg_void_1_isize(tf, sel("setAlignment:"), alignment);
    msg_void_1_isize(tf, sel("setMaximumNumberOfLines:"), max_lines);
    if max_lines <= 1 {
        msg_void_1_bool(tf, sel("setUsesSingleLineMode:"), YES);
        msg_void_1_usize(tf, sel("setLineBreakMode:"), NS_LINE_BREAK_BY_TRUNCATING_TAIL);
    } else {
        msg_void_1_bool(tf, sel("setUsesSingleLineMode:"), NO);
        msg_void_1_usize(tf, sel("setLineBreakMode:"), NS_LINE_BREAK_BY_WORD_WRAPPING);
    }
    let font_sel = if monospace {
        sel("monospacedSystemFontOfSize:weight:")
    } else {
        sel("systemFontOfSize:weight:")
    };
    let font = msg_id_2_f64(class("NSFont"), font_sel, font_size, font_weight);
    msg_void_1_id(tf, sel("setFont:"), font);
    let color = ns_color(color_rgba.0, color_rgba.1, color_rgba.2, color_rgba.3);
    msg_void_1_id(tf, sel("setTextColor:"), color);
    msg_void_1_id(parent, sel("addSubview:"), tf);
    objc_release(tf);
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_button(
    parent: Id,
    classes: &ObjCClasses,
    action_target: Id,
    spec: &MacButtonSpec,
    parent_height: f64,
    bg: Rgba,
    border: Rgba,
    fg: Rgba,
    font_weight: f64,
) {
    if parent.is_null() {
        return;
    }
    let cocoa_rect = top_down_to_cocoa(spec.rect, parent_height);
    let btn = msg_id_1_rect(msg_id_0(classes.button_cls, sel("alloc")), sel("initWithFrame:"), CGRect::from(cocoa_rect));
    if btn.is_null() {
        return;
    }
    msg_void_1_id(btn, sel("setTitle:"), ns_string(""));
    msg_void_1_bool(btn, sel("setBordered:"), NO);
    msg_void_1_usize(btn, sel("setButtonType:"), NS_BUTTON_TYPE_MOMENTARY_CHANGE);
    msg_void_1_usize(btn, sel("setFocusRingType:"), NS_FOCUS_RING_TYPE_NONE);
    msg_void_1_bool(btn, sel("setRefusesFirstResponder:"), YES);
    msg_void_1_id(btn, sel("setTarget:"), action_target);
    msg_void_1_sel(btn, sel("setAction:"), sel("onButtonClick:"));
    msg_void_1_isize(btn, sel("setTag:"), spec.tag as isize);

    msg_void_1_id(parent, sel("addSubview:"), btn);
    style_layer(btn, bg, border, 8.0, 1.0);

    // Click-through centered label renders crisply in both Light and Dark Mode
    // without intercepting `mouseDown:`.
    let label_h = 18.0;
    let label_y = ((spec.rect.height - label_h) * 0.5).max(0.0);
    add_label(
        btn,
        classes.label_cls,
        MacRect::new(4.0, label_y, (spec.rect.width - 8.0).max(16.0), label_h),
        &spec.label,
        12.0,
        font_weight,
        false,
        fg,
        NS_TEXT_ALIGNMENT_CENTER,
        1,
    );
    objc_release(btn);
}
