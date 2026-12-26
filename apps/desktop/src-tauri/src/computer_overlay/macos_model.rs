//! Platform-independent state machine and layout math for the macOS Computer Use
//! non-activating floating panels and focus save/restore safety net.
//!
//! Compiled and unit-tested on all platforms (including Windows CI/dev hosts) so
//! coordinate conversions, focus-preservation rules, button hit targets, and
//! panel placement invariants are verified continuously without macOS hardware.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use yaca_core::computer::{Point, Rect};
use yaca_core::permission::{PermissionAnswer, ScopeKey};

use super::glow::OverlayPhase;
use super::{OverlayLabels, PendingApproval};
use crate::prefs::OverlayBarDock;

/// Logical-point rectangle used by macOS AppKit / CoreGraphics layout math.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MacRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl MacRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        MacRect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(self) -> f64 {
        self.y + self.height
    }

    pub fn contains(self, x: f64, y: f64) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && x >= self.x
            && x <= self.right()
            && y >= self.y
            && y <= self.bottom()
    }

    pub fn expanded(self, margin: f64) -> Self {
        MacRect {
            x: self.x - margin,
            y: self.y - margin,
            width: self.width + margin * 2.0,
            height: self.height + margin * 2.0,
        }
    }
}

/// Logical-point 2D coordinate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MacPoint {
    pub x: f64,
    pub y: f64,
}

/// Converts a top-down rectangle inside a container (or Quartz global display
/// space with top-left origin) into AppKit/Cocoa bottom-left coordinates.
pub fn top_down_to_cocoa(rect: MacRect, container_height: f64) -> MacRect {
    MacRect {
        x: rect.x,
        y: container_height - rect.y - rect.height,
        width: rect.width,
        height: rect.height,
    }
}

/// Converts a CoreGraphics global display point (origin top-left of primary
/// screen, Y increasing downward) into AppKit screen points (origin bottom-left
/// of primary screen, Y increasing upward).
pub fn cg_point_to_cocoa(pt: Point, primary_screen_height: f64) -> MacPoint {
    MacPoint {
        x: pt.x as f64,
        y: primary_screen_height - pt.y as f64,
    }
}

/// Action taken on macOS when a `ComputerUse` permission request resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusRestoreAction {
    /// Yaca is not active (for example, the user answered via the non-activating
    /// `NSPanel`), so the target application never lost focus.
    None,
    /// Yaca is active (for example, the user answered from Yaca's main window):
    /// cooperatively re-activate the saved external `NSRunningApplication` PID,
    /// falling back to hiding Yaca if activation fails.
    ActivatePid(i32),
    /// Yaca is active and no prior external application PID was captured:
    /// call `[NSApp hide:nil]` so macOS returns focus to the previous app.
    HideSelf,
}

/// Tracks the last external frontmost application PID during a Computer Use
/// session so macOS focus can be returned if Yaca ever becomes active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusTracker {
    self_pid: i32,
    saved_target_pid: Option<i32>,
}

impl FocusTracker {
    pub fn new(self_pid: i32) -> Self {
        FocusTracker {
            self_pid,
            saved_target_pid: None,
        }
    }

    /// Records the frontmost application PID if it belongs to an external app
    /// (ignoring invalid PIDs and Yaca's own PID so a previously captured target
    /// is never overwritten when the user switches to Yaca).
    pub fn record_frontmost(&mut self, frontmost_pid: Option<i32>) {
        if let Some(pid) = frontmost_pid {
            if pid > 0 && pid != self.self_pid {
                self.saved_target_pid = Some(pid);
            }
        }
    }

    pub fn saved_target_pid(&self) -> Option<i32> {
        self.saved_target_pid
    }

    /// Decides whether and how to restore focus after a `ComputerUse` permission
    /// resolves.
    pub fn decide_restore(&self, yaca_is_active: bool) -> FocusRestoreAction {
        if !yaca_is_active {
            return FocusRestoreAction::None;
        }
        match self.saved_target_pid {
            Some(pid) if pid > 0 && pid != self.self_pid => FocusRestoreAction::ActivatePid(pid),
            _ => FocusRestoreAction::HideSelf,
        }
    }

    /// Clears remembered target state once Computer Use returns to `Idle`.
    pub fn reset(&mut self) {
        self.saved_target_pid = None;
    }
}

/// Interactive button tags shared between the macOS `NSPanel` action target and
/// the layout specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(isize)]
pub enum MacPanelButtonTag {
    Allow = 1,
    AllowSession = 2,
    Deny = 3,
    StopOrDismiss = 4,
}

impl MacPanelButtonTag {
    pub fn from_tag(tag: isize) -> Option<Self> {
        match tag {
            1 => Some(MacPanelButtonTag::Allow),
            2 => Some(MacPanelButtonTag::AllowSession),
            3 => Some(MacPanelButtonTag::Deny),
            4 => Some(MacPanelButtonTag::StopOrDismiss),
            _ => None,
        }
    }
}

/// Converts a floating approval-card button click into the core's
/// [`PermissionAnswer`].
pub fn button_tag_to_answer(
    tag: MacPanelButtonTag,
    session_scope: Option<ScopeKey>,
) -> Option<PermissionAnswer> {
    match tag {
        MacPanelButtonTag::Allow => Some(PermissionAnswer::Allow),
        MacPanelButtonTag::AllowSession => Some(match session_scope {
            Some(scope) => PermissionAnswer::AllowAlways { scope },
            None => PermissionAnswer::Allow,
        }),
        MacPanelButtonTag::Deny => Some(PermissionAnswer::Deny { reason: None }),
        MacPanelButtonTag::StopOrDismiss => None,
    }
}

/// Logical dimensions for the compact macOS floating status/Stop pill.
pub const PILL_WIDTH: f64 = 380.0;
pub const PILL_HEIGHT: f64 = 48.0;
pub const PROMPT_WIDTH: f64 = 420.0;
pub const PANEL_MARGIN: f64 = 16.0;
pub const PANEL_GAP: f64 = 10.0;

/// Button descriptor in top-down local coordinates inside its panel.
#[derive(Debug, Clone, PartialEq)]
pub struct MacButtonSpec {
    pub tag: MacPanelButtonTag,
    pub rect: MacRect,
    pub label: String,
}

/// Internal layout of the floating status/Stop pill in top-down local coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct MacPillLayout {
    pub width: f64,
    pub height: f64,
    pub dot_rect: MacRect,
    pub title_rect: MacRect,
    pub detail_rect: MacRect,
    pub stop_button: MacButtonSpec,
}

impl MacPillLayout {
    pub fn build(phase: OverlayPhase, width: f64) -> Self {
        let width = width.max(200.0);
        let height = PILL_HEIGHT;
        let btn_w = if phase == OverlayPhase::Stopped {
            32.0
        } else {
            64.0
        };
        let btn_h = 28.0;
        let btn_x = width - 12.0 - btn_w;
        let btn_y = (height - btn_h) * 0.5;
        let stop_label = if phase == OverlayPhase::Stopped {
            "×".to_string()
        } else {
            "Stop".to_string()
        };

        let text_left = 30.0;
        let text_w = (btn_x - text_left - 10.0).max(80.0);

        MacPillLayout {
            width,
            height,
            dot_rect: MacRect::new(14.0, (height - 8.0) * 0.5, 8.0, 8.0),
            title_rect: MacRect::new(text_left, 6.0, text_w, 18.0),
            detail_rect: MacRect::new(text_left, 24.0, text_w, 17.0),
            stop_button: MacButtonSpec {
                tag: MacPanelButtonTag::StopOrDismiss,
                rect: MacRect::new(btn_x, btn_y, btn_w, btn_h),
                label: stop_label,
            },
        }
    }
}

/// Internal layout of the floating permission approval card in top-down local
/// coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct MacPromptLayout {
    pub width: f64,
    pub height: f64,
    pub dot_rect: MacRect,
    pub header_rect: MacRect,
    pub tool_pill_rect: MacRect,
    pub counter_pill_rect: Option<MacRect>,
    pub target_rect: MacRect,
    pub detail_box_rect: MacRect,
    pub detail_text_rect: MacRect,
    pub note_rect: Option<MacRect>,
    pub buttons: Vec<MacButtonSpec>,
}

impl MacPromptLayout {
    pub fn build(approval: &PendingApproval, labels: &OverlayLabels) -> Self {
        Self::build_with_width(approval, labels, PROMPT_WIDTH)
    }

    pub fn build_with_width(
        approval: &PendingApproval,
        labels: &OverlayLabels,
        max_width: f64,
    ) -> Self {
        let width = max_width.clamp(260.0, PROMPT_WIDTH);
        let pad_x = 16.0;
        let inner_w = width - pad_x * 2.0;
        let mut y = 14.0;

        // Row 1: amber status dot, header title, tool pill, optional queue counter.
        let header_h = 20.0;
        let counter_w = if approval.total > 1 { 40.0 } else { 0.0 };
        let counter_gap = if approval.total > 1 { 6.0 } else { 0.0 };
        let tool_w = ((approval.tool.chars().count().clamp(6, 18) as f64) * 6.5 + 16.0)
            .min(inner_w * 0.42);

        let counter_pill_rect = (approval.total > 1).then_some(MacRect::new(
            pad_x + inner_w - counter_w,
            y,
            counter_w,
            header_h,
        ));
        let tool_right = pad_x + inner_w - counter_w - counter_gap;
        let tool_left = (tool_right - tool_w).max(pad_x + 130.0);
        let tool_pill_rect = MacRect::new(tool_left, y, (tool_right - tool_left).max(40.0), header_h);
        let dot_rect = MacRect::new(pad_x, y + (header_h - 8.0) * 0.5, 8.0, 8.0);
        let header_rect = MacRect::new(
            pad_x + 14.0,
            y,
            (tool_pill_rect.x - (pad_x + 14.0) - 8.0).max(60.0),
            header_h,
        );
        y += header_h + 8.0;

        // Row 2: primary action target summary.
        let target_h = 20.0;
        let target_rect = MacRect::new(pad_x, y, inner_w, target_h);
        y += target_h + 8.0;

        // Row 3: monospace detail box (1..3 lines).
        let lines = estimate_lines(&approval.detail, 50).clamp(1, 3) as f64;
        let detail_text_h = lines * 15.5 + 4.0;
        let detail_box_h = detail_text_h + 14.0;
        let detail_box_rect = MacRect::new(pad_x, y, inner_w, detail_box_h);
        let detail_text_rect = MacRect::new(pad_x + 10.0, y + 7.0, inner_w - 20.0, detail_text_h);
        y += detail_box_h;

        // Optional active window note.
        let note_rect = approval
            .note
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .map(|_| {
                y += 6.0;
                let r = MacRect::new(pad_x + 2.0, y, inner_w - 4.0, 16.0);
                y += 16.0;
                r
            });

        y += 12.0;

        // Row 4: Allow, optional Allow in session, Deny buttons.
        let btn_h = 30.0;
        let gap = 8.0;
        let mut buttons = Vec::with_capacity(3);
        if approval.session_scope.is_some() {
            let avail = inner_w - gap * 2.0;
            let allow_w = (avail * 0.28).round();
            let session_w = (avail * 0.44).round();
            let deny_w = avail - allow_w - session_w;

            buttons.push(MacButtonSpec {
                tag: MacPanelButtonTag::Allow,
                rect: MacRect::new(pad_x, y, allow_w, btn_h),
                label: labels.prompt_allow.clone(),
            });
            buttons.push(MacButtonSpec {
                tag: MacPanelButtonTag::AllowSession,
                rect: MacRect::new(pad_x + allow_w + gap, y, session_w, btn_h),
                label: labels.prompt_allow_session.clone(),
            });
            buttons.push(MacButtonSpec {
                tag: MacPanelButtonTag::Deny,
                rect: MacRect::new(pad_x + allow_w + gap + session_w + gap, y, deny_w, btn_h),
                label: labels.prompt_deny.clone(),
            });
        } else {
            let half_w = ((inner_w - gap) * 0.5).floor();
            let second_w = inner_w - gap - half_w;
            buttons.push(MacButtonSpec {
                tag: MacPanelButtonTag::Allow,
                rect: MacRect::new(pad_x, y, half_w, btn_h),
                label: labels.prompt_allow.clone(),
            });
            buttons.push(MacButtonSpec {
                tag: MacPanelButtonTag::Deny,
                rect: MacRect::new(pad_x + half_w + gap, y, second_w, btn_h),
                label: labels.prompt_deny.clone(),
            });
        }

        let height = y + btn_h + 14.0;

        MacPromptLayout {
            width,
            height,
            dot_rect,
            header_rect,
            tool_pill_rect,
            counter_pill_rect,
            target_rect,
            detail_box_rect,
            detail_text_rect,
            note_rect,
            buttons,
        }
    }
}

/// Computes the AppKit (bottom-left origin) frame of the floating status pill
/// docked within `visible_frame`.
pub fn pill_frame_cocoa(visible_frame: MacRect, dock: OverlayBarDock) -> MacRect {
    let w = PILL_WIDTH.min((visible_frame.width - PANEL_MARGIN * 2.0).max(200.0));
    let h = PILL_HEIGHT;
    let left_x = visible_frame.x + PANEL_MARGIN;
    let center_x = visible_frame.x + (visible_frame.width - w) * 0.5;
    let right_x = visible_frame.right() - PANEL_MARGIN - w;
    let top_y = visible_frame.bottom() - PANEL_MARGIN - h;
    let bottom_y = visible_frame.y + PANEL_MARGIN;

    let (x, y) = match dock {
        OverlayBarDock::TopLeft => (left_x, top_y),
        OverlayBarDock::TopCenter | OverlayBarDock::Free => (center_x, top_y),
        OverlayBarDock::TopRight => (right_x, top_y),
        OverlayBarDock::BottomLeft => (left_x, bottom_y),
        OverlayBarDock::BottomCenter => (center_x, bottom_y),
        OverlayBarDock::BottomRight => (right_x, bottom_y),
    };

    clamp_frame(MacRect::new(x, y, w, h), visible_frame)
}

/// Computes an alternate AppKit pill frame when an upcoming click lands on or
/// near `current_pill` so the pill never intercepts synthetic clicks.
pub fn pill_avoidance_cocoa(
    current_pill: MacRect,
    visible_frame: MacRect,
    cocoa_point: MacPoint,
) -> Option<MacRect> {
    if !current_pill.expanded(24.0).contains(cocoa_point.x, cocoa_point.y) {
        return None;
    }
    let mid_y = visible_frame.y + visible_frame.height * 0.5;
    let alt_y = if current_pill.y + current_pill.height * 0.5 >= mid_y {
        visible_frame.y + PANEL_MARGIN
    } else {
        visible_frame.bottom() - PANEL_MARGIN - current_pill.height
    };
    let candidate = clamp_frame(
        MacRect::new(current_pill.x, alt_y, current_pill.width, current_pill.height),
        visible_frame,
    );
    if !candidate.expanded(24.0).contains(cocoa_point.x, cocoa_point.y) {
        return Some(candidate);
    }
    // Fall back to sliding horizontally away from the click point.
    let mid_x = visible_frame.x + visible_frame.width * 0.5;
    let alt_x = if cocoa_point.x >= mid_x {
        visible_frame.x + PANEL_MARGIN
    } else {
        visible_frame.right() - PANEL_MARGIN - current_pill.width
    };
    Some(clamp_frame(
        MacRect::new(alt_x, alt_y, current_pill.width, current_pill.height),
        visible_frame,
    ))
}

/// Computes the AppKit (bottom-left origin) frame of the floating permission
/// approval card anchored cleanly below (or above if near the bottom edge) the
/// status pill, clamped inside `visible_frame`.
pub fn prompt_frame_cocoa(
    pill_frame: MacRect,
    visible_frame: MacRect,
    card_width: f64,
    card_height: f64,
) -> MacRect {
    let w = card_width.min((visible_frame.width - PANEL_MARGIN * 2.0).max(260.0));
    let h = card_height;
    let cx = pill_frame.x + (pill_frame.width - w) * 0.5;

    // In Cocoa, smaller Y is lower on screen (below the pill).
    let below_y = pill_frame.y - PANEL_GAP - h;
    let above_y = pill_frame.bottom() + PANEL_GAP;
    let y = if below_y >= visible_frame.y + PANEL_MARGIN {
        below_y
    } else if above_y + h <= visible_frame.bottom() - PANEL_MARGIN {
        above_y
    } else {
        visible_frame.y + (visible_frame.height - h) * 0.5
    };

    clamp_frame(MacRect::new(cx, y, w, h), visible_frame)
}

fn clamp_frame(frame: MacRect, visible_frame: MacRect) -> MacRect {
    let min_x = visible_frame.x + PANEL_MARGIN;
    let max_x = (visible_frame.right() - PANEL_MARGIN - frame.width).max(min_x);
    let min_y = visible_frame.y + PANEL_MARGIN;
    let max_y = (visible_frame.bottom() - PANEL_MARGIN - frame.height).max(min_y);
    MacRect {
        x: frame.x.clamp(min_x, max_x),
        y: frame.y.clamp(min_y, max_y),
        width: frame.width,
        height: frame.height,
    }
}

fn estimate_lines(text: &str, chars_per_line: usize) -> usize {
    if text.trim().is_empty() {
        return 1;
    }
    let mut lines = 0usize;
    for raw in text.lines() {
        let len = raw.chars().count();
        lines += len.max(1).div_ceil(chars_per_line);
    }
    lines.max(1)
}

/// Converts a Cocoa `visibleFrame` rectangle to a top-left CoreGraphics `Rect`
/// (utility kept alongside the inverse transform for symmetry and testing).
#[allow(dead_code)]
pub fn cocoa_rect_to_cg(rect: MacRect, primary_screen_height: f64) -> Rect {
    Rect {
        x: rect.x.round() as i32,
        y: (primary_screen_height - rect.y - rect.height).round() as i32,
        width: rect.width.max(0.0).round() as u32,
        height: rect.height.max(0.0).round() as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yaca_core::id::SessionId;

    fn sample_approval(with_scope: bool) -> PendingApproval {
        PendingApproval {
            session_id: SessionId::from("sess_mac"),
            request_id: "req_1".into(),
            tool: "ComputerAct".into(),
            target: "click \"Send\"".into(),
            detail: "ComputerAct: click e7 [Button] \"Send\"".into(),
            note: Some("\"Safari\" (Safari)".into()),
            session_scope: with_scope.then(|| ScopeKey::Tool {
                name: "ComputerAct".into(),
            }),
            position: 1,
            total: 2,
        }
    }

    #[test]
    fn focus_tracker_ignores_self_pid_and_preserves_external_target() {
        let mut tracker = FocusTracker::new(500);
        tracker.record_frontmost(Some(500));
        assert_eq!(tracker.saved_target_pid(), None);

        tracker.record_frontmost(Some(1234));
        assert_eq!(tracker.saved_target_pid(), Some(1234));

        // Switching to Yaca or getting None must not wipe out Safari's PID.
        tracker.record_frontmost(Some(500));
        tracker.record_frontmost(None);
        tracker.record_frontmost(Some(0));
        assert_eq!(tracker.saved_target_pid(), Some(1234));
    }

    #[test]
    fn focus_tracker_restores_only_when_yaca_is_active() {
        let mut tracker = FocusTracker::new(500);
        tracker.record_frontmost(Some(900));

        // Non-activating NSPanel path: Yaca never became active.
        assert_eq!(tracker.decide_restore(false), FocusRestoreAction::None);

        // User answered from Yaca's main window: restore the saved target app.
        assert_eq!(
            tracker.decide_restore(true),
            FocusRestoreAction::ActivatePid(900)
        );

        // After reset (no saved external app): hide Yaca so macOS returns focus.
        tracker.reset();
        assert_eq!(tracker.decide_restore(true), FocusRestoreAction::HideSelf);
        assert_eq!(tracker.decide_restore(false), FocusRestoreAction::None);
    }

    #[test]
    fn button_tag_maps_to_expected_permission_answers() {
        let scope = ScopeKey::Tool {
            name: "ComputerAct".into(),
        };
        assert_eq!(
            button_tag_to_answer(MacPanelButtonTag::Allow, Some(scope.clone())),
            Some(PermissionAnswer::Allow)
        );
        assert_eq!(
            button_tag_to_answer(MacPanelButtonTag::AllowSession, Some(scope.clone())),
            Some(PermissionAnswer::AllowAlways { scope })
        );
        assert_eq!(
            button_tag_to_answer(MacPanelButtonTag::AllowSession, None),
            Some(PermissionAnswer::Allow)
        );
        assert_eq!(
            button_tag_to_answer(MacPanelButtonTag::Deny, None),
            Some(PermissionAnswer::Deny { reason: None })
        );
        assert_eq!(
            button_tag_to_answer(MacPanelButtonTag::StopOrDismiss, None),
            None
        );
        assert_eq!(MacPanelButtonTag::from_tag(1), Some(MacPanelButtonTag::Allow));
        assert_eq!(
            MacPanelButtonTag::from_tag(2),
            Some(MacPanelButtonTag::AllowSession)
        );
        assert_eq!(MacPanelButtonTag::from_tag(3), Some(MacPanelButtonTag::Deny));
        assert_eq!(
            MacPanelButtonTag::from_tag(4),
            Some(MacPanelButtonTag::StopOrDismiss)
        );
        assert_eq!(MacPanelButtonTag::from_tag(99), None);
    }

    #[test]
    fn pill_layout_fits_inside_bounds_for_working_and_stopped() {
        let working = MacPillLayout::build(OverlayPhase::Working, PILL_WIDTH);
        assert_eq!(working.stop_button.label, "Stop");
        assert!(working.title_rect.right() < working.stop_button.rect.x);
        assert!(working.stop_button.rect.right() <= working.width);

        let stopped = MacPillLayout::build(OverlayPhase::Stopped, 260.0);
        assert_eq!(stopped.stop_button.label, "×");
        assert!(stopped.stop_button.rect.right() <= stopped.width);
    }

    #[test]
    fn cg_and_cocoa_coordinate_conversions_match_macos_primary_screen() {
        let primary_h = 900.0;
        let pt = cg_point_to_cocoa(Point { x: 100, y: 50 }, primary_h);
        assert_eq!(pt, MacPoint { x: 100.0, y: 850.0 });

        let local = top_down_to_cocoa(MacRect::new(10.0, 20.0, 100.0, 30.0), 200.0);
        assert_eq!(local, MacRect::new(10.0, 150.0, 100.0, 30.0));

        let roundtrip = cocoa_rect_to_cg(local, 200.0);
        assert_eq!(
            roundtrip,
            Rect {
                x: 10,
                y: 20,
                width: 100,
                height: 30,
            }
        );
    }

    #[test]
    fn prompt_layout_contains_all_elements_inside_card_bounds() {
        let labels = OverlayLabels::default();
        let layout = MacPromptLayout::build(&sample_approval(true), &labels);
        assert_eq!(layout.buttons.len(), 3);
        assert!(layout.counter_pill_rect.is_some());
        assert!(layout.note_rect.is_some());

        let bounds = MacRect::new(0.0, 0.0, layout.width, layout.height);
        for btn in &layout.buttons {
            assert!(btn.rect.x >= bounds.x && btn.rect.right() <= bounds.right() + 0.01);
            assert!(btn.rect.y >= bounds.y && btn.rect.bottom() <= bounds.bottom() + 0.01);
        }
        // Buttons must not overlap horizontally.
        assert!(layout.buttons[0].rect.right() < layout.buttons[1].rect.x);
        assert!(layout.buttons[1].rect.right() < layout.buttons[2].rect.x);

        let two_btn = MacPromptLayout::build(&sample_approval(false), &labels);
        assert_eq!(two_btn.buttons.len(), 2);
        assert_eq!(two_btn.buttons[0].tag, MacPanelButtonTag::Allow);
        assert_eq!(two_btn.buttons[1].tag, MacPanelButtonTag::Deny);
    }

    #[test]
    fn prompt_and_pill_stay_within_visible_frame_and_avoid_clicks() {
        let visible = MacRect::new(0.0, 40.0, 1440.0, 835.0);

        let top_pill = pill_frame_cocoa(visible, OverlayBarDock::TopCenter);
        let below_card = prompt_frame_cocoa(top_pill, visible, PROMPT_WIDTH, 180.0);
        assert!(
            below_card.bottom() <= top_pill.y,
            "card should anchor below a top-docked pill in Cocoa coordinates"
        );
        assert!(below_card.y >= visible.y + PANEL_MARGIN);

        let bottom_pill = pill_frame_cocoa(visible, OverlayBarDock::BottomCenter);
        let above_card = prompt_frame_cocoa(bottom_pill, visible, PROMPT_WIDTH, 180.0);
        assert!(
            above_card.y >= bottom_pill.bottom(),
            "card should anchor above a bottom-docked pill in Cocoa coordinates"
        );

        // Click on the pill should move it away to the opposite vertical edge.
        let hit = MacPoint {
            x: top_pill.x + top_pill.width * 0.5,
            y: top_pill.y + top_pill.height * 0.5,
        };
        let moved = pill_avoidance_cocoa(top_pill, visible, hit).expect("pill should move");
        assert!(!moved.expanded(24.0).contains(hit.x, hit.y));

        // Distant click leaves the pill untouched.
        let far = MacPoint { x: 100.0, y: 100.0 };
        assert!(pill_avoidance_cocoa(top_pill, visible, far).is_none());
    }
}
