//! Direct2D + DirectWrite + Win32 layered-window helpers (`UpdateLayeredWindow`,
//! `WDA_EXCLUDEFROMCAPTURE`, DPI scaling, and DWM window frame queries).

use std::ptr::null_mut;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_TEXT_ALIGNMENT, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, MonitorFromRect, MonitorFromWindow, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    HMONITOR, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, DeferWindowPos, EndDeferWindowPos, GetForegroundWindow, GetWindow,
    GetWindowLongW, GetWindowRect, IsIconic, IsWindow, IsWindowVisible, SetWindowDisplayAffinity,
    UpdateLayeredWindow, GWL_EXSTYLE, GW_HWNDPREV, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, ULW_ALPHA,
    WINDOW_DISPLAY_AFFINITY, WS_EX_TOPMOST,
};
use yaca_core::computer::{Point, Rect, WindowId};

/// Result of painting a layered surface with Direct2D.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintResult {
    Ok,
    RecreateTarget,
    Failed,
}

const D2DERR_RECREATE_TARGET_HR: i32 = 0x8899_000Cu32 as i32;

/// Excludes a window from screen capture / recordings (Windows 10 2004+).
const WDA_NONE_VAL: u32 = 0x0000_0000;
const WDA_EXCLUDEFROMCAPTURE_VAL: u32 = 0x0000_0011;

pub struct D2dContext {
    _factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub rt: ID2D1DCRenderTarget,
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?;
            Ok(D2dContext {
                _factory: factory,
                dwrite,
                rt,
            })
        }
    }

    pub fn text_format(
        &self,
        size_px: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Option<IDWriteTextFormat> {
        self.font_text_format(w!("Segoe UI"), size_px, weight, align, valign)
    }

    pub fn mono_text_format(
        &self,
        size_px: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Option<IDWriteTextFormat> {
        self.font_text_format(w!("Consolas"), size_px, weight, align, valign)
    }

    fn font_text_format(
        &self,
        family: windows::core::PCWSTR,
        size_px: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Option<IDWriteTextFormat> {
        unsafe {
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size_px,
                    w!(""),
                )
                .ok()?;
            let _ = fmt.SetTextAlignment(align);
            let _ = fmt.SetParagraphAlignment(valign);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(ellipsis) = self.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trimming, &ellipsis);
            }
            Some(fmt)
        }
    }
}

/// Reusable 32-bit premultiplied BGRA DIB surface for `UpdateLayeredWindow`.
pub struct LayeredSurface {
    hdc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub width: u32,
    pub height: u32,
}

impl LayeredSurface {
    pub fn empty() -> Self {
        LayeredSurface {
            hdc: HDC::default(),
            bitmap: HBITMAP::default(),
            old: HGDIOBJ::default(),
            bits: null_mut(),
            width: 0,
            height: 0,
        }
    }

    pub fn ensure_size(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        if self.width == width && self.height == height && !self.bits.is_null() {
            return true;
        }
        self.destroy();

        unsafe {
            let hdc = CreateCompatibleDC(None);
            if hdc.is_invalid() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [Default::default()],
            };
            let mut raw_bits = null_mut();
            let bitmap =
                CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut raw_bits, None, 0);
            let Ok(bitmap) = bitmap else {
                let _ = DeleteDC(hdc);
                return false;
            };
            if raw_bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(hdc);
                return false;
            }
            let old = SelectObject(hdc, HGDIOBJ(bitmap.0));
            self.hdc = hdc;
            self.bitmap = bitmap;
            self.old = old;
            self.bits = raw_bits as *mut u32;
            self.width = width;
            self.height = height;
            true
        }
    }

    /// Copies a premultiplied BGRA pixel slice (`width * height`) into the DIB.
    pub fn upload_pixels(&mut self, width: u32, height: u32, pixels: &[u32]) -> bool {
        if !self.ensure_size(width, height) {
            return false;
        }
        let expected = (width as usize) * (height as usize);
        if pixels.len() < expected {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.bits, expected);
        }
        true
    }

    /// Binds the shared Direct2D DC render target to this surface and executes `draw`.
    pub fn paint_d2d(
        &mut self,
        ctx: &D2dContext,
        width: u32,
        height: u32,
        draw: impl FnOnce(&ID2D1DCRenderTarget),
    ) -> PaintResult {
        if !self.ensure_size(width, height) {
            return PaintResult::Failed;
        }
        let rect = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        unsafe {
            if let Err(err) = ctx.rt.BindDC(self.hdc, &rect) {
                if err.code().0 == D2DERR_RECREATE_TARGET_HR {
                    return PaintResult::RecreateTarget;
                }
                return PaintResult::Failed;
            }
            ctx.rt.BeginDraw();
            ctx.rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            draw(&ctx.rt);
            match ctx.rt.EndDraw(None, None) {
                Ok(()) => PaintResult::Ok,
                Err(err) if err.code().0 == D2DERR_RECREATE_TARGET_HR => {
                    PaintResult::RecreateTarget
                }
                Err(_) => PaintResult::Failed,
            }
        }
    }

    /// Commits the DIB surface to a `WS_EX_LAYERED` window at screen position `(x, y)`.
    pub fn present(&self, hwnd: HWND, x: i32, y: i32, alpha: u8) -> bool {
        if self.hdc.is_invalid() || self.width == 0 || self.height == 0 {
            return false;
        }
        let dst = POINT { x, y };
        let src = POINT { x: 0, y: 0 };
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&size),
                Some(self.hdc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok()
        }
    }

    fn destroy(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                if !self.old.is_invalid() {
                    let _ = SelectObject(self.hdc, self.old);
                    self.old = HGDIOBJ::default();
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                    self.bitmap = HBITMAP::default();
                }
                let _ = DeleteDC(self.hdc);
                self.hdc = HDC::default();
            }
        }
        self.bits = null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub fn set_capture_excluded(hwnd: HWND, excluded: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let flag = if excluded {
        WDA_EXCLUDEFROMCAPTURE_VAL
    } else {
        WDA_NONE_VAL
    };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, WINDOW_DISPLAY_AFFINITY(flag));
    }
}

#[inline]
pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn monitor_info_for_handle(mon: HMONITOR) -> (Rect, Rect, f32) {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (bounds, work) = unsafe {
        if GetMonitorInfoW(mon, &mut info).as_bool() {
            (rect_from_win(info.rcMonitor), rect_from_win(info.rcWork))
        } else {
            let fallback = Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            };
            (fallback, fallback)
        }
    };
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let scale = unsafe {
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x > 0 {
            (dpi_x as f32) / 96.0
        } else {
            1.0
        }
    };
    (bounds, work, scale)
}

pub fn monitor_for_point(pt: Point) -> (Rect, Rect, f32) {
    let mon = unsafe { MonitorFromPoint(POINT { x: pt.x, y: pt.y }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_info_for_handle(mon)
}

pub fn monitor_for_rect(rect: Rect) -> (Rect, Rect, f32) {
    let wr = RECT {
        left: rect.x,
        top: rect.y,
        right: rect.right(),
        bottom: rect.bottom(),
    };
    let mon = unsafe { MonitorFromRect(&wr, MONITOR_DEFAULTTOPRIMARY) };
    monitor_info_for_handle(mon)
}

pub fn primary_monitor() -> (Rect, Rect, f32) {
    let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_info_for_handle(mon)
}

/// Queries the visible target HWND, DWM frame bounds, and monitor bounds for
/// `target_window` (or the current foreground window if `target_window` is `None`).
pub fn resolve_target_frame(
    target_window: Option<WindowId>,
    fallback_bounds: Option<Rect>,
    own_hwnds: &[HWND],
) -> Option<(Option<HWND>, Rect, Rect, f32)> {
    let hwnd = target_window
        .map(|w| HWND(w.0 as usize as *mut std::ffi::c_void))
        .or_else(|| {
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() || own_hwnds.contains(&fg) {
                None
            } else {
                Some(fg)
            }
        });

    if let Some(hwnd) = hwnd {
        if !own_hwnds.contains(&hwnd) {
            if let Some(frame) = visible_window_bounds(hwnd) {
                let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
                let (mon_bounds, _, scale) = monitor_info_for_handle(mon);
                return Some((Some(hwnd), frame, mon_bounds, scale));
            }
            // If an explicit target window was minimized, hide the glow rather than
            // jumping awkwardly onto the whole screen while minimized.
            if target_window.is_some() {
                return None;
            }
        }
    }

    if let Some(bounds) = fallback_bounds.filter(|r| !r.is_empty()) {
        let (mon_bounds, _, scale) = monitor_for_rect(bounds);
        return Some((None, bounds, mon_bounds, scale));
    }

    let (mon_bounds, _, scale) = primary_monitor();
    Some((None, mon_bounds, mon_bounds, scale))
}

/// Atomically repositions all visible glow strips in a single DWM composition
/// transaction so the four corners never split apart during fast window drags.
pub fn move_strips_atomically(
    hwnds: &[HWND; 4],
    strips: &[Rect; 4],
    visible: &[bool; 4],
    insert_after: Option<HWND>,
) {
    unsafe {
        let Ok(mut hdwp) = BeginDeferWindowPos(4) else {
            return;
        };
        let mut flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW;
        if insert_after.is_none() {
            flags |= SWP_NOZORDER;
        }
        for k in 0..4 {
            if !visible[k] || strips[k].is_empty() {
                continue;
            }
            match DeferWindowPos(
                hdwp,
                hwnds[k],
                insert_after,
                strips[k].x,
                strips[k].y,
                0,
                0,
                flags,
            ) {
                Ok(next) => hdwp = next,
                Err(_) => return,
            }
        }
        let _ = EndDeferWindowPos(hdwp);
    }
}

/// Computes the HWND that non-topmost glow strips should sit immediately after
/// so they hug `target_hwnd` in Z-order without floating over unrelated windows
/// (such as Yaca's own permission prompt) that are in front of `target_hwnd`.
pub fn z_order_above_target(target_hwnd: Option<HWND>, own_hwnds: &[HWND]) -> HWND {
    let Some(target) = target_hwnd else {
        return HWND_TOPMOST;
    };
    unsafe {
        let ex = GetWindowLongW(target, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOPMOST.0) != 0 {
            return HWND_TOPMOST;
        }
        // Walk upward past our own glow strips to find the nearest foreign window
        // immediately in front of `target`.
        let mut prev = GetWindow(target, GW_HWNDPREV).unwrap_or_default();
        while !prev.0.is_null() && own_hwnds.contains(&prev) {
            prev = GetWindow(prev, GW_HWNDPREV).unwrap_or_default();
        }
        if prev.0.is_null() {
            HWND_TOP
        } else {
            let pex = GetWindowLongW(prev, GWL_EXSTYLE) as u32;
            if (pex & WS_EX_TOPMOST.0) != 0 {
                HWND_TOP
            } else {
                prev
            }
        }
    }
}

/// Shows and stacks all visible glow strips atomically right above `target_hwnd`.
pub fn show_strips_atomically(
    hwnds: &[HWND; 4],
    strips: &[Rect; 4],
    visible: &mut [bool; 4],
    target_hwnd: Option<HWND>,
    own_hwnds: &[HWND],
) {
    let after = z_order_above_target(target_hwnd, own_hwnds);
    unsafe {
        let Ok(mut hdwp) = BeginDeferWindowPos(4) else {
            return;
        };
        for k in 0..4 {
            if strips[k].is_empty() {
                continue;
            }
            let mut flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            if !visible[k] {
                flags |= SWP_SHOWWINDOW;
            }
            match DeferWindowPos(
                hdwp,
                hwnds[k],
                Some(after),
                strips[k].x,
                strips[k].y,
                0,
                0,
                flags,
            ) {
                Ok(next) => {
                    hdwp = next;
                    visible[k] = true;
                }
                Err(_) => return,
            }
        }
        let _ = EndDeferWindowPos(hdwp);
    }
}

pub fn visible_window_bounds(hwnd: HWND) -> Option<Rect> {
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            return None;
        }
        let mut r = RECT::default();
        let dwm_ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok();
        if !dwm_ok && GetWindowRect(hwnd, &mut r).is_err() {
            return None;
        }
        let rect = rect_from_win(r);
        if rect.width >= 32 && rect.height >= 32 {
            Some(rect)
        } else {
            None
        }
    }
}

fn rect_from_win(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(0) as u32,
        height: (r.bottom - r.top).max(0) as u32,
    }
}
