//! Direct2D + DirectWrite rendering and hit-testing for:
//! - the floating dark Computer Use control bar (`Working` / `WaitingApproval` / `Stopped`)
//! - the floating quick-settings popup menu anchored to the bar's Settings button
//! - the brief expanding click-ripple ring

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows_numerics::Vector2;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use super::glow::OverlayPhase;
use super::win_d2d::{rgba, to_wide, D2dContext};
use super::{OverlayConfig, OverlayLabels};
use crate::prefs::{GlowStyle, OverlayBarDock};

/// Outer shadow margin (DIPs) baked into the layered pill canvas so shadows never clip.
pub const BAR_SHADOW_DIP: f32 = 12.0;
pub const BAR_BODY_W_DIP: f32 = 472.0;
pub const BAR_BODY_H_DIP: f32 = 52.0;

pub const MENU_SHADOW_DIP: f32 = 12.0;
pub const MENU_BODY_W_DIP: f32 = 296.0;
const MENU_HEADER_H_DIP: f32 = 34.0;
const MENU_ROW_H_DIP: f32 = 38.0;
const MENU_RULE_H_DIP: f32 = 11.0;
const MENU_FOOTER_H_DIP: f32 = 30.0;
const MENU_PAD_V_DIP: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarHit {
    None,
    Body,
    StopOrClose,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuPage {
    Main,
    MoveBar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    BackToMain,
    ToggleGlow,
    CycleBrightness,
    CycleStyle,
    ToggleRipple,
    OpenMoveBar,
    ToggleRecordings,
    OpenAllSettings,
    PickDock(OverlayBarDock),
    ResetDock,
}

pub struct BarMetrics {
    pub total_w: u32,
    pub total_h: u32,
    pub body: D2D_RECT_F,
    pub stop_btn: D2D_RECT_F,
    pub settings_btn: D2D_RECT_F,
    pub divider_x: f32,
    pub esc_pill: D2D_RECT_F,
    pub text_right: f32,
    pub scale: f32,
}

impl BarMetrics {
    pub fn compute(scale: f32, show_esc: bool) -> Self {
        let s = scale.max(0.5);
        let pad = BAR_SHADOW_DIP * s;
        let bw = BAR_BODY_W_DIP * s;
        let bh = BAR_BODY_H_DIP * s;
        let total_w = (bw + pad * 2.0).round() as u32;
        let total_h = (bh + pad * 2.0).round() as u32;
        let body = D2D_RECT_F {
            left: pad,
            top: pad,
            right: pad + bw,
            bottom: pad + bh,
        };

        let btn_size = 34.0 * s;
        let btn_top = body.top + (bh - btn_size) * 0.5;
        let settings_right = body.right - 8.0 * s;
        let settings_btn = D2D_RECT_F {
            left: settings_right - btn_size,
            top: btn_top,
            right: settings_right,
            bottom: btn_top + btn_size,
        };
        let divider_x = settings_btn.left - 5.0 * s;
        let stop_right = divider_x - 5.0 * s;
        let stop_btn = D2D_RECT_F {
            left: stop_right - btn_size,
            top: btn_top,
            right: stop_right,
            bottom: btn_top + btn_size,
        };

        let esc_w = 32.0 * s;
        let esc_h = 22.0 * s;
        let esc_top = body.top + (bh - esc_h) * 0.5;
        let hint_block_w = if show_esc { 154.0 * s } else { 0.0 };
        let esc_left = stop_btn.left - 96.0 * s;
        let esc_pill = D2D_RECT_F {
            left: esc_left,
            top: esc_top,
            right: esc_left + esc_w,
            bottom: esc_top + esc_h,
        };
        let text_right = (stop_btn.left - hint_block_w - 10.0 * s).max(body.left + 132.0 * s);

        BarMetrics {
            total_w,
            total_h,
            body,
            stop_btn,
            settings_btn,
            divider_x,
            esc_pill,
            text_right,
            scale: s,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> BarHit {
        let fx = x as f32;
        let fy = y as f32;
        if !in_rect(fx, fy, self.body) {
            return BarHit::None;
        }
        if in_rect(fx, fy, self.stop_btn) {
            return BarHit::StopOrClose;
        }
        if in_rect(fx, fy, self.settings_btn) {
            return BarHit::Settings;
        }
        BarHit::Body
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_bar(
    rt: &ID2D1DCRenderTarget,
    ctx: &D2dContext,
    m: &BarMetrics,
    phase: OverlayPhase,
    detail: &str,
    style: GlowStyle,
    labels: &OverlayLabels,
    hover: BarHit,
    pressed: BarHit,
    menu_open: bool,
) {
    let s = m.scale;
    let radius = 14.0 * s;

    unsafe {
        for (i, alpha) in [(3.0, 0.08), (2.0, 0.14), (1.0, 0.20)] {
            let expand = i * 2.4 * s;
            let sh = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: m.body.left - expand * 0.5,
                    top: m.body.top + i * 1.4 * s,
                    right: m.body.right + expand * 0.5,
                    bottom: m.body.bottom + expand + i * 1.0 * s,
                },
                radiusX: radius + expand * 0.4,
                radiusY: radius + expand * 0.4,
            };
            if let Ok(b) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, alpha), None) {
                rt.FillRoundedRectangle(&sh, &b);
            }
        }

        let pill = D2D1_ROUNDED_RECT {
            rect: m.body,
            radiusX: radius,
            radiusY: radius,
        };
        if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(22, 26, 31, 0.94), None) {
            rt.FillRoundedRectangle(&pill, &bg);
        }

        let rim_color = match phase {
            OverlayPhase::WaitingApproval => rgba(232, 184, 90, 0.34),
            OverlayPhase::Stopped => rgba(240, 134, 126, 0.34),
            OverlayPhase::Idle | OverlayPhase::Working => match style {
                GlowStyle::Aurora => rgba(138, 184, 245, 0.24),
                GlowStyle::Teal => rgba(114, 210, 204, 0.26),
            },
        };
        if let Ok(rim) = rt.CreateSolidColorBrush(&rim_color, None) {
            rt.DrawRoundedRectangle(&pill, &rim, 1.0 * s, None);
        }

        let (title_text, title_color) = match phase {
            OverlayPhase::WaitingApproval => (
                labels.waiting_title.as_str(),
                rgba(236, 184, 84, 1.0),
            ),
            OverlayPhase::Stopped => (
                labels.stopped_title.as_str(),
                rgba(240, 134, 126, 1.0),
            ),
            OverlayPhase::Idle | OverlayPhase::Working => {
                let c = match style {
                    GlowStyle::Aurora => rgba(146, 198, 248, 1.0),
                    GlowStyle::Teal => rgba(142, 216, 214, 1.0),
                };
                (labels.working_title.as_str(), c)
            }
        };

        let text_left = m.body.left + 16.0 * s;
        if let (Some(fmt_title), Ok(brush_title)) = (
            ctx.text_format(
                13.0 * s,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            rt.CreateSolidColorBrush(&title_color, None),
        ) {
            let wtext = to_wide(title_text);
            let rect = D2D_RECT_F {
                left: text_left,
                top: m.body.top + 6.0 * s,
                right: m.text_right,
                bottom: m.body.top + 26.0 * s,
            };
            rt.DrawText(
                &wtext[..wtext.len().saturating_sub(1)],
                &fmt_title,
                &rect,
                &brush_title,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        if let (Some(fmt_sub), Ok(brush_sub)) = (
            ctx.text_format(
                11.5 * s,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            ),
            rt.CreateSolidColorBrush(&rgba(158, 168, 178, 0.96), None),
        ) {
            let wtext = to_wide(detail);
            let rect = D2D_RECT_F {
                left: text_left,
                top: m.body.top + 25.0 * s,
                right: m.text_right,
                bottom: m.body.bottom - 6.0 * s,
            };
            rt.DrawText(
                &wtext[..wtext.len().saturating_sub(1)],
                &fmt_sub,
                &rect,
                &brush_sub,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        if phase != OverlayPhase::Stopped {
            if let (Some(fmt_hint), Ok(brush_hint)) = (
                ctx.text_format(
                    11.5 * s,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                rt.CreateSolidColorBrush(&rgba(164, 174, 184, 0.9), None),
            ) {
                let pre = to_wide(&labels.press_prefix);
                let pre_rect = D2D_RECT_F {
                    left: m.esc_pill.left - 56.0 * s,
                    top: m.body.top,
                    right: m.esc_pill.left - 6.0 * s,
                    bottom: m.body.bottom,
                };
                rt.DrawText(
                    &pre[..pre.len().saturating_sub(1)],
                    &fmt_hint,
                    &pre_rect,
                    &brush_hint,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            let key_rr = D2D1_ROUNDED_RECT {
                rect: m.esc_pill,
                radiusX: 5.0 * s,
                radiusY: 5.0 * s,
            };
            if let Ok(kb) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.06), None) {
                rt.FillRoundedRectangle(&key_rr, &kb);
            }
            if let Ok(kr) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.24), None) {
                rt.DrawRoundedRectangle(&key_rr, &kr, 1.0 * s, None);
            }
            if let (Some(fmt_k), Ok(brush_k)) = (
                ctx.text_format(
                    11.0 * s,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                rt.CreateSolidColorBrush(&rgba(232, 237, 242, 0.96), None),
            ) {
                let ek = to_wide(&labels.esc_key);
                rt.DrawText(
                    &ek[..ek.len().saturating_sub(1)],
                    &fmt_k,
                    &m.esc_pill,
                    &brush_k,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            if let (Some(fmt_suf), Ok(brush_suf)) = (
                ctx.text_format(
                    11.5 * s,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                ),
                rt.CreateSolidColorBrush(&rgba(164, 174, 184, 0.9), None),
            ) {
                let suf = to_wide(&labels.press_suffix);
                let suf_rect = D2D_RECT_F {
                    left: m.esc_pill.right + 6.0 * s,
                    top: m.body.top,
                    right: m.stop_btn.left - 4.0 * s,
                    bottom: m.body.bottom,
                };
                rt.DrawText(
                    &suf[..suf.len().saturating_sub(1)],
                    &fmt_suf,
                    &suf_rect,
                    &brush_suf,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }

        draw_button_plate(
            rt,
            m.stop_btn,
            s,
            hover == BarHit::StopOrClose,
            pressed == BarHit::StopOrClose,
            false,
        );
        let scx = (m.stop_btn.left + m.stop_btn.right) * 0.5;
        let scy = (m.stop_btn.top + m.stop_btn.bottom) * 0.5;
        if let Ok(icon_b) = rt.CreateSolidColorBrush(&rgba(238, 242, 246, 0.96), None) {
            if phase == OverlayPhase::Stopped {
                let d = 5.5 * s;
                rt.DrawLine(
                    pt2(scx - d, scy - d),
                    pt2(scx + d, scy + d),
                    &icon_b,
                    1.6 * s,
                    None,
                );
                rt.DrawLine(
                    pt2(scx + d, scy - d),
                    pt2(scx - d, scy + d),
                    &icon_b,
                    1.6 * s,
                    None,
                );
            } else {
                let half = 5.5 * s;
                let sq = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: scx - half,
                        top: scy - half,
                        right: scx + half,
                        bottom: scy + half,
                    },
                    radiusX: 2.2 * s,
                    radiusY: 2.2 * s,
                };
                rt.FillRoundedRectangle(&sq, &icon_b);
            }
        }

        if let Ok(div) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.14), None) {
            rt.DrawLine(
                pt2(m.divider_x, m.body.top + 13.0 * s),
                pt2(m.divider_x, m.body.bottom - 13.0 * s),
                &div,
                1.0 * s,
                None,
            );
        }

        draw_button_plate(
            rt,
            m.settings_btn,
            s,
            hover == BarHit::Settings,
            pressed == BarHit::Settings,
            menu_open,
        );
        draw_sliders_icon(rt, m.settings_btn, s);
    }
}

pub struct MenuRowLayout {
    pub rect: D2D_RECT_F,
    pub kind: MenuRowKind,
}

pub enum MenuRowKind {
    Header { title: String, back: bool },
    Item {
        action: MenuAction,
        label: String,
        note: Option<String>,
        checked: Option<bool>,
        chevron: bool,
    },
    Rule,
    Footer(String),
}

pub struct MenuLayout {
    pub total_w: u32,
    pub total_h: u32,
    pub body: D2D_RECT_F,
    pub rows: Vec<MenuRowLayout>,
    pub scale: f32,
}

impl MenuLayout {
    pub fn build(
        page: MenuPage,
        config: &OverlayConfig,
        labels: &OverlayLabels,
        scale: f32,
        background_driver: bool,
    ) -> Self {
        let s = scale.max(0.5);
        let pad = MENU_SHADOW_DIP * s;
        let bw = MENU_BODY_W_DIP * s;

        let items: Vec<MenuRowKind> = match page {
            MenuPage::Main => {
                let mut rows = vec![MenuRowKind::Header {
                    title: labels.menu_title.clone(),
                    back: false,
                }];
                if !background_driver {
                    rows.push(MenuRowKind::Item {
                        action: MenuAction::ToggleGlow,
                        label: labels.menu_glow.clone(),
                        note: None,
                        checked: Some(config.glow),
                        chevron: false,
                    });
                    rows.push(MenuRowKind::Item {
                        action: MenuAction::CycleBrightness,
                        label: labels.menu_brightness.clone(),
                        note: Some(labels.brightness_label(config.brightness).to_string()),
                        checked: None,
                        chevron: false,
                    });
                    rows.push(MenuRowKind::Item {
                        action: MenuAction::CycleStyle,
                        label: labels.menu_style.clone(),
                        note: Some(labels.style_label(config.style).to_string()),
                        checked: None,
                        chevron: false,
                    });
                    rows.push(MenuRowKind::Item {
                        action: MenuAction::ToggleRipple,
                        label: labels.menu_ripple.clone(),
                        note: None,
                        checked: Some(config.click_ripple),
                        chevron: false,
                    });
                }
                rows.push(MenuRowKind::Item {
                    action: MenuAction::OpenMoveBar,
                    label: labels.menu_move_bar.clone(),
                    note: Some(labels.dock_label(config.dock).to_string()),
                    checked: None,
                    chevron: true,
                });
                if !background_driver {
                    rows.push(MenuRowKind::Item {
                        action: MenuAction::ToggleRecordings,
                        label: labels.menu_recordings.clone(),
                        note: None,
                        checked: Some(config.show_in_recordings),
                        chevron: false,
                    });
                }
                rows.push(MenuRowKind::Rule);
                rows.push(MenuRowKind::Item {
                    action: MenuAction::OpenAllSettings,
                    label: labels.menu_all_settings.clone(),
                    note: None,
                    checked: None,
                    chevron: true,
                });
                rows.push(MenuRowKind::Footer(labels.menu_footer.clone()));
                rows
            }
            MenuPage::MoveBar => {
                let mut rows = vec![MenuRowKind::Header {
                    title: labels.menu_move_bar.clone(),
                    back: true,
                }];
                for dock in OverlayBarDock::DOCKS {
                    rows.push(MenuRowKind::Item {
                        action: MenuAction::PickDock(dock),
                        label: labels.dock_label(dock).to_string(),
                        note: None,
                        checked: Some(config.dock == dock),
                        chevron: false,
                    });
                }
                rows.push(MenuRowKind::Rule);
                rows.push(MenuRowKind::Item {
                    action: MenuAction::ResetDock,
                    label: labels.dock_reset.clone(),
                    note: None,
                    checked: None,
                    chevron: false,
                });
                rows
            }
        };

        let mut y = pad + MENU_PAD_V_DIP * s;
        let mut rows = Vec::with_capacity(items.len());
        for kind in items {
            let h = match kind {
                MenuRowKind::Header { .. } => MENU_HEADER_H_DIP * s,
                MenuRowKind::Item { .. } => MENU_ROW_H_DIP * s,
                MenuRowKind::Rule => MENU_RULE_H_DIP * s,
                MenuRowKind::Footer(_) => MENU_FOOTER_H_DIP * s,
            };
            rows.push(MenuRowLayout {
                rect: D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: pad + bw,
                    bottom: y + h,
                },
                kind,
            });
            y += h;
        }
        let bh = (y + MENU_PAD_V_DIP * s) - pad;
        let body = D2D_RECT_F {
            left: pad,
            top: pad,
            right: pad + bw,
            bottom: pad + bh,
        };
        MenuLayout {
            total_w: (bw + pad * 2.0).round() as u32,
            total_h: (bh + pad * 2.0).round() as u32,
            body,
            rows,
            scale: s,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<MenuAction> {
        let fx = x as f32;
        let fy = y as f32;
        if !in_rect(fx, fy, self.body) {
            return None;
        }
        for row in &self.rows {
            if !in_rect(fx, fy, row.rect) {
                continue;
            }
            match row.kind {
                MenuRowKind::Header { back: true, .. } => return Some(MenuAction::BackToMain),
                MenuRowKind::Item { action, .. } => return Some(action),
                _ => return None,
            }
        }
        None
    }
}

pub fn draw_menu(
    rt: &ID2D1DCRenderTarget,
    ctx: &D2dContext,
    layout: &MenuLayout,
    hover: Option<MenuAction>,
    pressed: Option<MenuAction>,
) {
    let s = layout.scale;
    let radius = 12.0 * s;

    unsafe {
        for (i, alpha) in [(3.0, 0.08), (2.0, 0.14), (1.0, 0.22)] {
            let expand = i * 2.4 * s;
            let sh = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: layout.body.left - expand * 0.5,
                    top: layout.body.top + i * 1.4 * s,
                    right: layout.body.right + expand * 0.5,
                    bottom: layout.body.bottom + expand + i * 1.2 * s,
                },
                radiusX: radius + expand * 0.4,
                radiusY: radius + expand * 0.4,
            };
            if let Ok(b) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, alpha), None) {
                rt.FillRoundedRectangle(&sh, &b);
            }
        }

        let card = D2D1_ROUNDED_RECT {
            rect: layout.body,
            radiusX: radius,
            radiusY: radius,
        };
        if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(24, 29, 35, 0.96), None) {
            rt.FillRoundedRectangle(&card, &bg);
        }
        if let Ok(rim) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.14), None) {
            rt.DrawRoundedRectangle(&card, &rim, 1.0 * s, None);
        }

        for row in &layout.rows {
            match &row.kind {
                MenuRowKind::Header { title, back } => {
                    if *back
                        && (hover == Some(MenuAction::BackToMain)
                            || pressed == Some(MenuAction::BackToMain))
                    {
                        draw_row_plate(rt, row.rect, s, pressed == Some(MenuAction::BackToMain));
                    }
                    let mut left = row.rect.left + 14.0 * s;
                    if *back {
                        if let Ok(br) = rt.CreateSolidColorBrush(&rgba(176, 186, 196, 0.92), None) {
                            let cy = (row.rect.top + row.rect.bottom) * 0.5;
                            let cx = left + 4.0 * s;
                            rt.DrawLine(
                                pt2(cx + 3.0 * s, cy - 4.0 * s),
                                pt2(cx - 1.5 * s, cy),
                                &br,
                                1.5 * s,
                                None,
                            );
                            rt.DrawLine(
                                pt2(cx - 1.5 * s, cy),
                                pt2(cx + 3.0 * s, cy + 4.0 * s),
                                &br,
                                1.5 * s,
                                None,
                            );
                        }
                        left += 16.0 * s;
                    }
                    if let (Some(fmt), Ok(br)) = (
                        ctx.text_format(
                            12.0 * s,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                        ),
                        rt.CreateSolidColorBrush(&rgba(156, 166, 176, 0.95), None),
                    ) {
                        let w = to_wide(title);
                        let r = D2D_RECT_F {
                            left,
                            right: row.rect.right - 14.0 * s,
                            ..row.rect
                        };
                        rt.DrawText(
                            &w[..w.len().saturating_sub(1)],
                            &fmt,
                            &r,
                            &br,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                MenuRowKind::Item {
                    action,
                    label,
                    note,
                    checked,
                    chevron,
                } => {
                    if hover == Some(*action) || pressed == Some(*action) {
                        draw_row_plate(rt, row.rect, s, pressed == Some(*action));
                    }
                    let mut left = row.rect.left + 14.0 * s;
                    if let Some(is_on) = checked {
                        if *is_on {
                            if let Ok(br) =
                                rt.CreateSolidColorBrush(&rgba(142, 216, 214, 1.0), None)
                            {
                                let cy = (row.rect.top + row.rect.bottom) * 0.5;
                                let cx = left + 5.0 * s;
                                rt.DrawLine(
                                    pt2(cx - 4.0 * s, cy),
                                    pt2(cx - 1.0 * s, cy + 3.5 * s),
                                    &br,
                                    1.7 * s,
                                    None,
                                );
                                rt.DrawLine(
                                    pt2(cx - 1.0 * s, cy + 3.5 * s),
                                    pt2(cx + 5.0 * s, cy - 3.5 * s),
                                    &br,
                                    1.7 * s,
                                    None,
                                );
                            }
                        }
                        left += 20.0 * s;
                    }

                    let mut right = row.rect.right - 14.0 * s;
                    if *chevron {
                        if let Ok(br) = rt.CreateSolidColorBrush(&rgba(146, 156, 166, 0.85), None) {
                            let cy = (row.rect.top + row.rect.bottom) * 0.5;
                            let cx = right - 4.0 * s;
                            rt.DrawLine(
                                pt2(cx - 2.5 * s, cy - 4.0 * s),
                                pt2(cx + 2.0 * s, cy),
                                &br,
                                1.5 * s,
                                None,
                            );
                            rt.DrawLine(
                                pt2(cx + 2.0 * s, cy),
                                pt2(cx - 2.5 * s, cy + 4.0 * s),
                                &br,
                                1.5 * s,
                                None,
                            );
                        }
                        right -= 14.0 * s;
                    }

                    let note_w = if note.is_some() { 92.0 * s } else { 0.0 };
                    if let Some(note_text) = note {
                        if let (Some(fmt), Ok(br)) = (
                            ctx.text_format(
                                12.0 * s,
                                DWRITE_FONT_WEIGHT_REGULAR,
                                DWRITE_TEXT_ALIGNMENT_TRAILING,
                                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                            ),
                            rt.CreateSolidColorBrush(&rgba(154, 164, 174, 0.9), None),
                        ) {
                            let w = to_wide(note_text);
                            let nr = D2D_RECT_F {
                                left: right - note_w,
                                right,
                                ..row.rect
                            };
                            rt.DrawText(
                                &w[..w.len().saturating_sub(1)],
                                &fmt,
                                &nr,
                                &br,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }

                    if let (Some(fmt), Ok(br)) = (
                        ctx.text_format(
                            13.0 * s,
                            DWRITE_FONT_WEIGHT_REGULAR,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                        ),
                        rt.CreateSolidColorBrush(&rgba(235, 240, 244, 0.96), None),
                    ) {
                        let w = to_wide(label);
                        let lr = D2D_RECT_F {
                            left,
                            right: right - note_w - 6.0 * s,
                            ..row.rect
                        };
                        rt.DrawText(
                            &w[..w.len().saturating_sub(1)],
                            &fmt,
                            &lr,
                            &br,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                MenuRowKind::Rule => {
                    if let Ok(br) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.11), None) {
                        let cy = (row.rect.top + row.rect.bottom) * 0.5;
                        rt.DrawLine(
                            pt2(row.rect.left + 12.0 * s, cy),
                            pt2(row.rect.right - 12.0 * s, cy),
                            &br,
                            1.0 * s,
                            None,
                        );
                    }
                }
                MenuRowKind::Footer(text) => {
                    if let (Some(fmt), Ok(br)) = (
                        ctx.text_format(
                            11.0 * s,
                            DWRITE_FONT_WEIGHT_REGULAR,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                        ),
                        rt.CreateSolidColorBrush(&rgba(136, 146, 156, 0.88), None),
                    ) {
                        let w = to_wide(text);
                        let fr = D2D_RECT_F {
                            left: row.rect.left + 14.0 * s,
                            right: row.rect.right - 14.0 * s,
                            ..row.rect
                        };
                        rt.DrawText(
                            &w[..w.len().saturating_sub(1)],
                            &fmt,
                            &fr,
                            &br,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
            }
        }
    }
}

/// Renders one animation frame (`progress` in `0.0..=1.0`) of the click ripple.
pub fn draw_ripple(
    rt: &ID2D1DCRenderTarget,
    size_px: u32,
    progress: f32,
    style: GlowStyle,
    scale: f32,
) {
    let p = progress.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - p).powi(3);
    let fade = (1.0 - p).powf(1.4);
    let half = (size_px as f32) * 0.5;
    let r = (5.0 + 20.0 * ease) * scale.max(0.5);
    let (cr, cg, cb) = match style {
        GlowStyle::Aurora => (132, 196, 255),
        GlowStyle::Teal => (116, 218, 212),
    };
    unsafe {
        if let Ok(fill) = rt.CreateSolidColorBrush(&rgba(cr, cg, cb, 0.20 * fade), None) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt2(half, half),
                    radiusX: r,
                    radiusY: r,
                },
                &fill,
            );
        }
        if let Ok(stroke) = rt.CreateSolidColorBrush(&rgba(cr, cg, cb, 0.88 * fade), None) {
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt2(half, half),
                    radiusX: r,
                    radiusY: r,
                },
                &stroke,
                2.0 * scale.max(0.5),
                None,
            );
        }
    }
}

unsafe fn draw_button_plate(
    rt: &ID2D1DCRenderTarget,
    rect: D2D_RECT_F,
    scale: f32,
    hovered: bool,
    pressed: bool,
    active: bool,
) {
    let alpha = if pressed {
        0.20
    } else if hovered || active {
        0.12
    } else {
        0.0
    };
    if alpha <= 0.0 {
        return;
    }
    let rr = D2D1_ROUNDED_RECT {
        rect,
        radiusX: 8.0 * scale,
        radiusY: 8.0 * scale,
    };
    if let Ok(b) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, alpha), None) {
        rt.FillRoundedRectangle(&rr, &b);
    }
}

unsafe fn draw_row_plate(rt: &ID2D1DCRenderTarget, rect: D2D_RECT_F, scale: f32, pressed: bool) {
    let pad_x = 6.0 * scale;
    let pad_y = 2.0 * scale;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: rect.left + pad_x,
            top: rect.top + pad_y,
            right: rect.right - pad_x,
            bottom: rect.bottom - pad_y,
        },
        radiusX: 7.0 * scale,
        radiusY: 7.0 * scale,
    };
    let alpha = if pressed { 0.16 } else { 0.09 };
    if let Ok(b) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, alpha), None) {
        rt.FillRoundedRectangle(&rr, &b);
    }
}

unsafe fn draw_sliders_icon(rt: &ID2D1DCRenderTarget, rect: D2D_RECT_F, s: f32) {
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let half_w = 7.5 * s;
    let Ok(line_b) = rt.CreateSolidColorBrush(&rgba(220, 228, 236, 0.92), None) else {
        return;
    };
    let Ok(fill_b) = rt.CreateSolidColorBrush(&rgba(22, 26, 31, 1.0), None) else {
        return;
    };
    for (dy, knob_x) in [(-4.2 * s, 2.5 * s), (4.2 * s, -2.5 * s)] {
        let y = cy + dy;
        rt.DrawLine(
            pt2(cx - half_w, y),
            pt2(cx + half_w, y),
            &line_b,
            1.5 * s,
            None,
        );
        let ell = D2D1_ELLIPSE {
            point: pt2(cx + knob_x, y),
            radiusX: 2.5 * s,
            radiusY: 2.5 * s,
        };
        rt.FillEllipse(&ell, &fill_b);
        rt.DrawEllipse(&ell, &line_b, 1.5 * s, None);
    }
}

#[inline]
fn pt2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Preferences;

    #[test]
    fn background_driver_menu_omits_native_glow_ripple_and_recording_controls() {
        let config = OverlayConfig::from(&Preferences::default());
        let labels = OverlayLabels::default();

        let native = MenuLayout::build(MenuPage::Main, &config, &labels, 1.0, false);
        let native_actions: Vec<MenuAction> = native
            .rows
            .iter()
            .filter_map(|row| match &row.kind {
                MenuRowKind::Item { action, .. } => Some(*action),
                _ => None,
            })
            .collect();
        assert!(native_actions.contains(&MenuAction::ToggleGlow));
        assert!(native_actions.contains(&MenuAction::CycleBrightness));
        assert!(native_actions.contains(&MenuAction::CycleStyle));
        assert!(native_actions.contains(&MenuAction::ToggleRipple));
        assert!(native_actions.contains(&MenuAction::ToggleRecordings));

        let bg = MenuLayout::build(MenuPage::Main, &config, &labels, 1.0, true);
        let bg_actions: Vec<MenuAction> = bg
            .rows
            .iter()
            .filter_map(|row| match &row.kind {
                MenuRowKind::Item { action, .. } => Some(*action),
                _ => None,
            })
            .collect();
        assert_eq!(
            bg_actions,
            vec![MenuAction::OpenMoveBar, MenuAction::OpenAllSettings]
        );
    }
}
