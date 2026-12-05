//! Direct2D + DirectWrite floating permission approval card rendered directly
//! on the user's screen under (or above) the Computer Use HUD bar.
//!
//! Always non-activating (`WS_EX_NOACTIVATE`) and always excluded from screen
//! capture (`WDA_EXCLUDEFROMCAPTURE`) so the user can approve or deny sensitive
//! desktop actions without switching focus back to Yaca's chat window.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows_numerics::Vector2;

use super::win_bar::BAR_BODY_W_DIP;
use super::win_d2d::{rgba, to_wide, D2dContext};
use super::{OverlayLabels, PendingApproval};

pub const PROMPT_SHADOW_DIP: f32 = 12.0;
pub const PROMPT_BODY_W_DIP: f32 = BAR_BODY_W_DIP;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptAction {
    Allow,
    AllowSession,
    Deny,
}

pub struct PromptButton {
    pub action: PromptAction,
    pub rect: D2D_RECT_F,
    pub label: String,
}

pub struct PromptLayout {
    pub total_w: u32,
    pub total_h: u32,
    pub body: D2D_RECT_F,
    pub header_rect: D2D_RECT_F,
    pub tool_pill: D2D_RECT_F,
    pub counter_pill: Option<D2D_RECT_F>,
    pub target_rect: D2D_RECT_F,
    pub detail_box: D2D_RECT_F,
    pub detail_text_rect: D2D_RECT_F,
    pub note_rect: Option<D2D_RECT_F>,
    pub buttons: Vec<PromptButton>,
    pub scale: f32,
}

impl PromptLayout {
    pub fn build(approval: &PendingApproval, labels: &OverlayLabels, scale: f32) -> Self {
        let s = scale.max(0.5);
        let pad = PROMPT_SHADOW_DIP * s;
        let bw = PROMPT_BODY_W_DIP * s;
        let inner_x = pad + 16.0 * s;
        let inner_w = bw - 32.0 * s;

        let mut y = pad + 13.0 * s;

        // Row 1: Header + tool pill + optional queue counter.
        let header_h = 22.0 * s;
        let tool_w = ((approval.tool.chars().count().clamp(6, 18) as f32) * 6.8 + 16.0) * s;
        let counter_w = if approval.total > 1 { 42.0 * s } else { 0.0 };
        let counter_gap = if approval.total > 1 { 6.0 * s } else { 0.0 };

        let counter_pill = (approval.total > 1).then_some(D2D_RECT_F {
            left: inner_x + inner_w - counter_w,
            top: y + 1.0 * s,
            right: inner_x + inner_w,
            bottom: y + header_h - 1.0 * s,
        });
        let tool_right = inner_x + inner_w - counter_w - counter_gap;
        let tool_pill = D2D_RECT_F {
            left: (tool_right - tool_w).max(inner_x + 140.0 * s),
            top: y + 1.0 * s,
            right: tool_right,
            bottom: y + header_h - 1.0 * s,
        };
        let header_rect = D2D_RECT_F {
            left: inner_x + 15.0 * s,
            top: y,
            right: tool_pill.left - 8.0 * s,
            bottom: y + header_h,
        };
        y += header_h + 7.0 * s;

        // Row 2: Action target summary.
        let target_h = 21.0 * s;
        let target_rect = D2D_RECT_F {
            left: inner_x,
            top: y,
            right: inner_x + inner_w,
            bottom: y + target_h,
        };
        y += target_h + 7.0 * s;

        // Row 3: Monospace detail box (1..3 lines) + optional active-window note.
        let detail_lines = estimate_lines(&approval.detail, 54).clamp(1, 3) as f32;
        let detail_text_h = detail_lines * 15.5 * s;
        let detail_box_h = detail_text_h + 14.0 * s;
        let detail_box = D2D_RECT_F {
            left: inner_x,
            top: y,
            right: inner_x + inner_w,
            bottom: y + detail_box_h,
        };
        let detail_text_rect = D2D_RECT_F {
            left: detail_box.left + 10.0 * s,
            top: detail_box.top + 7.0 * s,
            right: detail_box.right - 10.0 * s,
            bottom: detail_box.bottom - 7.0 * s,
        };
        y += detail_box_h;

        let note_rect = approval
            .note
            .as_deref()
            .filter(|n| !n.trim().is_empty())
            .map(|_| {
                y += 6.0 * s;
                let nh = 16.0 * s;
                let r = D2D_RECT_F {
                    left: inner_x + 2.0 * s,
                    top: y,
                    right: inner_x + inner_w,
                    bottom: y + nh,
                };
                y += nh;
                r
            });

        y += 12.0 * s;

        // Row 4: Action buttons (Allow, optional Allow in session, Deny).
        let btn_h = 32.0 * s;
        let gap = 8.0 * s;
        let mut buttons = Vec::with_capacity(3);
        if approval.session_scope.is_some() {
            let allow_w = (inner_w - gap * 2.0) * 0.30;
            let session_w = (inner_w - gap * 2.0) * 0.42;
            let deny_w = inner_w - gap * 2.0 - allow_w - session_w;

            let r_allow = D2D_RECT_F {
                left: inner_x,
                top: y,
                right: inner_x + allow_w,
                bottom: y + btn_h,
            };
            let r_session = D2D_RECT_F {
                left: r_allow.right + gap,
                top: y,
                right: r_allow.right + gap + session_w,
                bottom: y + btn_h,
            };
            let r_deny = D2D_RECT_F {
                left: r_session.right + gap,
                top: y,
                right: r_session.right + gap + deny_w,
                bottom: y + btn_h,
            };
            buttons.push(PromptButton {
                action: PromptAction::Allow,
                rect: r_allow,
                label: labels.prompt_allow.clone(),
            });
            buttons.push(PromptButton {
                action: PromptAction::AllowSession,
                rect: r_session,
                label: labels.prompt_allow_session.clone(),
            });
            buttons.push(PromptButton {
                action: PromptAction::Deny,
                rect: r_deny,
                label: labels.prompt_deny.clone(),
            });
        } else {
            let half_w = (inner_w - gap) * 0.5;
            buttons.push(PromptButton {
                action: PromptAction::Allow,
                rect: D2D_RECT_F {
                    left: inner_x,
                    top: y,
                    right: inner_x + half_w,
                    bottom: y + btn_h,
                },
                label: labels.prompt_allow.clone(),
            });
            buttons.push(PromptButton {
                action: PromptAction::Deny,
                rect: D2D_RECT_F {
                    left: inner_x + half_w + gap,
                    top: y,
                    right: inner_x + inner_w,
                    bottom: y + btn_h,
                },
                label: labels.prompt_deny.clone(),
            });
        }

        let body_bottom = y + btn_h + 14.0 * s;
        let body = D2D_RECT_F {
            left: pad,
            top: pad,
            right: pad + bw,
            bottom: body_bottom,
        };
        let total_w = (bw + pad * 2.0).round() as u32;
        let total_h = (body_bottom + pad).round() as u32;

        PromptLayout {
            total_w,
            total_h,
            body,
            header_rect,
            tool_pill,
            counter_pill,
            target_rect,
            detail_box,
            detail_text_rect,
            note_rect,
            buttons,
            scale: s,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<PromptAction> {
        let fx = x as f32;
        let fy = y as f32;
        for btn in &self.buttons {
            if fx >= btn.rect.left
                && fx <= btn.rect.right
                && fy >= btn.rect.top
                && fy <= btn.rect.bottom
            {
                return Some(btn.action);
            }
        }
        None
    }
}

pub fn draw_prompt(
    rt: &ID2D1DCRenderTarget,
    ctx: &D2dContext,
    layout: &PromptLayout,
    approval: &PendingApproval,
    labels: &OverlayLabels,
    hover: Option<PromptAction>,
    pressed: Option<PromptAction>,
) {
    let s = layout.scale;
    let radius = 14.0 * s;

    unsafe {
        // Layered soft drop shadow matching the floating bar & quick-settings menu.
        for &(inflate, dy, alpha) in &[
            (7.0, 5.0, 0.12_f32),
            (4.0, 3.0, 0.18),
            (1.5, 1.5, 0.24),
        ] {
            if let Ok(b) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, alpha), None) {
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: layout.body.left - inflate * s,
                        top: layout.body.top - inflate * s + dy * s,
                        right: layout.body.right + inflate * s,
                        bottom: layout.body.bottom + inflate * s + dy * s,
                    },
                    radiusX: radius + inflate * s * 0.5,
                    radiusY: radius + inflate * s * 0.5,
                };
                rt.FillRoundedRectangle(&rr, &b);
            }
        }

        // Dark graphite card body with warm amber-tinted border.
        let card_rr = D2D1_ROUNDED_RECT {
            rect: layout.body,
            radiusX: radius,
            radiusY: radius,
        };
        if let Ok(fill) = rt.CreateSolidColorBrush(&rgba(24, 27, 32, 0.97), None) {
            rt.FillRoundedRectangle(&card_rr, &fill);
        }
        if let Ok(border) = rt.CreateSolidColorBrush(&rgba(242, 178, 92, 0.34), None) {
            rt.DrawRoundedRectangle(&card_rr, &border, 1.1 * s, None);
        }

        // Header status dot.
        let dot_cy = (layout.header_rect.top + layout.header_rect.bottom) * 0.5;
        let dot_cx = layout.body.left + 20.0 * s;
        if let Ok(dot_brush) = rt.CreateSolidColorBrush(&rgba(245, 184, 97, 1.0), None) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: dot_cx, Y: dot_cy },
                    radiusX: 4.0 * s,
                    radiusY: 4.0 * s,
                },
                &dot_brush,
            );
        }

        // Header title.
        draw_text(
            rt,
            ctx,
            &labels.waiting_title,
            layout.header_rect,
            12.5 * s,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rgba(247, 194, 112, 1.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            false,
        );

        // Tool pill.
        let tool_rr = D2D1_ROUNDED_RECT {
            rect: layout.tool_pill,
            radiusX: 6.0 * s,
            radiusY: 6.0 * s,
        };
        if let Ok(pill_bg) = rt.CreateSolidColorBrush(&rgba(41, 46, 56, 1.0), None) {
            rt.FillRoundedRectangle(&tool_rr, &pill_bg);
        }
        draw_text(
            rt,
            ctx,
            &approval.tool,
            layout.tool_pill,
            10.5 * s,
            DWRITE_FONT_WEIGHT_MEDIUM,
            rgba(168, 184, 204, 1.0),
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            true,
            false,
        );

        // Queue counter pill (e.g. "1/2").
        if let Some(cp) = layout.counter_pill {
            let cp_rr = D2D1_ROUNDED_RECT {
                rect: cp,
                radiusX: 6.0 * s,
                radiusY: 6.0 * s,
            };
            if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(61, 51, 36, 1.0), None) {
                rt.FillRoundedRectangle(&cp_rr, &bg);
            }
            let counter = format!("{}/{}", approval.position, approval.total);
            draw_text(
                rt,
                ctx,
                &counter,
                cp,
                10.5 * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                rgba(247, 194, 112, 1.0),
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
                false,
            );
        }

        // Primary action target line.
        draw_text(
            rt,
            ctx,
            &approval.target,
            layout.target_rect,
            13.5 * s,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            rgba(242, 245, 250, 1.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            false,
        );

        // Monospace detail well.
        let well_rr = D2D1_ROUNDED_RECT {
            rect: layout.detail_box,
            radiusX: 8.0 * s,
            radiusY: 8.0 * s,
        };
        if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(15, 18, 23, 0.95), None) {
            rt.FillRoundedRectangle(&well_rr, &bg);
        }
        if let Ok(bd) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.08), None) {
            rt.DrawRoundedRectangle(&well_rr, &bd, 1.0 * s, None);
        }
        let detail_display = if approval.detail.is_empty() {
            approval.target.as_str()
        } else {
            approval.detail.as_str()
        };
        draw_text(
            rt,
            ctx,
            detail_display,
            layout.detail_text_rect,
            11.5 * s,
            DWRITE_FONT_WEIGHT_REGULAR,
            rgba(201, 212, 227, 1.0),
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            true,
            true,
        );

        // Optional active window note.
        if let (Some(nr), Some(note)) = (layout.note_rect, approval.note.as_deref()) {
            draw_text(
                rt,
                ctx,
                note,
                nr,
                11.0 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                rgba(143, 158, 179, 1.0),
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
                false,
            );
        }

        // Action buttons.
        for btn in &layout.buttons {
            let is_hover = hover == Some(btn.action);
            let is_pressed = pressed == Some(btn.action);
            let (bg, border, fg) = match btn.action {
                PromptAction::Allow => {
                    if is_pressed {
                        (
                            rgba(23, 112, 97, 1.0),
                            rgba(46, 173, 153, 0.9),
                            rgba(255, 255, 255, 1.0),
                        )
                    } else if is_hover {
                        (
                            rgba(36, 153, 135, 1.0),
                            rgba(66, 199, 176, 0.95),
                            rgba(255, 255, 255, 1.0),
                        )
                    } else {
                        (
                            rgba(28, 133, 117, 1.0),
                            rgba(51, 179, 158, 0.85),
                            rgba(250, 252, 255, 1.0),
                        )
                    }
                }
                PromptAction::AllowSession => {
                    if is_pressed {
                        (
                            rgba(33, 38, 48, 1.0),
                            rgba(255, 255, 255, 0.16),
                            rgba(214, 224, 240, 1.0),
                        )
                    } else if is_hover {
                        (
                            rgba(51, 59, 74, 1.0),
                            rgba(255, 255, 255, 0.22),
                            rgba(245, 247, 252, 1.0),
                        )
                    } else {
                        (
                            rgba(38, 43, 56, 1.0),
                            rgba(255, 255, 255, 0.13),
                            rgba(219, 230, 242, 1.0),
                        )
                    }
                }
                PromptAction::Deny => {
                    if is_pressed {
                        (
                            rgba(66, 28, 33, 1.0),
                            rgba(214, 92, 102, 0.85),
                            rgba(255, 214, 219, 1.0),
                        )
                    } else if is_hover {
                        (
                            rgba(87, 36, 43, 1.0),
                            rgba(224, 107, 117, 0.9),
                            rgba(255, 224, 230, 1.0),
                        )
                    } else {
                        (
                            rgba(38, 43, 54, 1.0),
                            rgba(214, 102, 112, 0.32),
                            rgba(232, 173, 181, 1.0),
                        )
                    }
                }
            };

            let brr = D2D1_ROUNDED_RECT {
                rect: btn.rect,
                radiusX: 8.0 * s,
                radiusY: 8.0 * s,
            };
            if let Ok(b) = rt.CreateSolidColorBrush(&bg, None) {
                rt.FillRoundedRectangle(&brr, &b);
            }
            if let Ok(bd) = rt.CreateSolidColorBrush(&border, None) {
                rt.DrawRoundedRectangle(&brr, &bd, 1.0 * s, None);
            }
            draw_text(
                rt,
                ctx,
                &btn.label,
                btn.rect,
                12.0 * s,
                if btn.action == PromptAction::Allow {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                fg,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
                false,
            );
        }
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

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(
    rt: &ID2D1DCRenderTarget,
    ctx: &D2dContext,
    text: &str,
    rect: D2D_RECT_F,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    color: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
    monospace: bool,
    wrap: bool,
) {
    let fmt = if monospace {
        ctx.mono_text_format(size, weight, align, valign)
    } else {
        ctx.text_format(size, weight, align, valign)
    };
    let Some(fmt) = fmt else {
        return;
    };
    if wrap {
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    }
    let Ok(brush) = rt.CreateSolidColorBrush(&color, None) else {
        return;
    };
    let wide = to_wide(text);
    let slice = &wide[..wide.len().saturating_sub(1)];
    rt.DrawText(
        slice,
        &fmt,
        &rect,
        &brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use yaca_core::id::SessionId;
    use yaca_core::permission::ScopeKey;

    fn sample_approval(with_scope: bool) -> PendingApproval {
        PendingApproval {
            session_id: SessionId::from("sess_1"),
            request_id: "req_1".into(),
            tool: "ComputerAct".into(),
            target: "click \"Send\"".into(),
            detail: "ComputerAct: click e7 [Button] \"Send\"".into(),
            note: Some("\"Telegram\" (Telegram.exe)".into()),
            session_scope: with_scope.then(|| ScopeKey::Tool {
                name: "ComputerAct".into(),
            }),
            position: 1,
            total: 2,
        }
    }

    #[test]
    fn prompt_layout_positions_and_hits_all_three_buttons() {
        let approval = sample_approval(true);
        let labels = OverlayLabels::default();
        let layout = PromptLayout::build(&approval, &labels, 1.5);
        assert_eq!(layout.buttons.len(), 3);
        assert!(layout.counter_pill.is_some());
        assert!(layout.note_rect.is_some());

        for btn in &layout.buttons {
            let cx = ((btn.rect.left + btn.rect.right) * 0.5).round() as i32;
            let cy = ((btn.rect.top + btn.rect.bottom) * 0.5).round() as i32;
            assert_eq!(layout.hit_test(cx, cy), Some(btn.action));
        }
        assert_eq!(layout.hit_test(0, 0), None);
    }

    #[test]
    fn prompt_layout_omits_session_button_when_scope_is_absent() {
        let approval = sample_approval(false);
        let labels = OverlayLabels::default();
        let layout = PromptLayout::build(&approval, &labels, 1.0);
        assert_eq!(layout.buttons.len(), 2);
        assert_eq!(layout.buttons[0].action, PromptAction::Allow);
        assert_eq!(layout.buttons[1].action, PromptAction::Deny);
    }
}
