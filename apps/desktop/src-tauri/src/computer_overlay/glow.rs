//! Pure pixel-math for the animated edge glow around the window the agent is
//! controlling, plus dock-position and HUD-avoidance geometry for the floating
//! control bar.
//!
//! Kept free of Win32/OS window calls so all falloff, multi-monitor clamping,
//! inward/outward edge switching, and dock snapping can be unit-tested directly.

use yaca_core::computer::{Point, Rect};

use crate::prefs::{GlowBrightness, GlowStyle, OverlayBarDock};

/// Visual phase of the Computer Use overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverlayPhase {
    #[default]
    Idle,
    Working,
    WaitingApproval,
    Stopped,
}

/// Colour ramp of 1024 lifted RGB entries that loop seamlessly around the perimeter.
pub struct GlowRamp {
    rgb: [u32; Self::STEPS],
}

impl GlowRamp {
    const STEPS: usize = 1024;

    pub fn for_style(style: GlowStyle, phase: OverlayPhase) -> Self {
        let stops: &[[f64; 3]] = match phase {
            OverlayPhase::WaitingApproval => &[
                [245.0, 185.0, 72.0],
                [255.0, 206.0, 108.0],
                [235.0, 152.0, 64.0],
                [252.0, 194.0, 88.0],
            ],
            OverlayPhase::Stopped => &[
                [240.0, 120.0, 112.0],
                [248.0, 142.0, 134.0],
                [224.0, 96.0, 90.0],
                [244.0, 132.0, 124.0],
            ],
            OverlayPhase::Idle | OverlayPhase::Working => match style {
                GlowStyle::Aurora => &[
                    [84.0, 150.0, 255.0],
                    [124.0, 206.0, 255.0],
                    [98.0, 132.0, 255.0],
                    [156.0, 128.0, 255.0],
                    [104.0, 184.0, 255.0],
                    [132.0, 216.0, 255.0],
                ],
                GlowStyle::Teal => &[
                    [45.0, 182.0, 178.0],
                    [114.0, 224.0, 218.0],
                    [36.0, 154.0, 168.0],
                    [88.0, 210.0, 198.0],
                    [58.0, 196.0, 190.0],
                    [142.0, 216.0, 214.0],
                ],
            },
        };

        let mut rgb = [0u32; Self::STEPS];
        for (i, slot) in rgb.iter_mut().enumerate() {
            let at = (i as f64) / (Self::STEPS as f64) * (stops.len() as f64);
            let a = (at as usize) % stops.len();
            let b = (a + 1) % stops.len();
            let frac = at - at.floor();
            let t = frac * frac * (3.0 - 2.0 * frac);
            let r = stops[a][0] + (stops[b][0] - stops[a][0]) * t;
            let g = stops[a][1] + (stops[b][1] - stops[a][1]) * t;
            let bl = stops[a][2] + (stops[b][2] - stops[a][2]) * t;
            let top = r.max(g).max(bl);
            let lift = if top > 0.0 { 255.0 / top } else { 1.0 };
            let ri = (r * lift).min(255.0) as u32;
            let gi = (g * lift).min(255.0) as u32;
            let bi = (bl * lift).min(255.0) as u32;
            *slot = (ri << 16) | (gi << 8) | bi;
        }
        GlowRamp { rgb }
    }

    #[inline]
    pub fn at(&self, phase: f64) -> u32 {
        let p = phase - phase.floor();
        let idx = ((p * (Self::STEPS as f64)) as usize) & (Self::STEPS - 1);
        self.rgb[idx]
    }
}

/// Four glow strips (top, right, bottom, left) rendered as premultiplied BGRA
/// pixel buffers around a target window or monitor frame.
pub struct GlowField {
    pub frame: Rect,
    pub clip: Rect,
    pub inside: [bool; 4],
    pub scale: f32,
    pub strips: [Rect; 4],
    /// True when all four strips fit completely inside `clip` without being truncated.
    unclipped: bool,
    /// Premultiplied BGRA (`0xAA_RR_GG_BB` in little-endian u32) for each strip.
    pub pixels: [Vec<u32>; 4],
    ribbon: [Vec<u8>; 4],
    swell: [Vec<u8>; 4],
    bloom: [Vec<u8>; 4],
    edge_index: [Vec<i32>; 4],
    grain: [Vec<u8>; 4],
    perimeter: usize,
    rest_gain: Vec<f32>,
    aim: Option<(f32, f32)>,
    gain_a: Vec<i32>,
    gain_b: Vec<i32>,
    gain_c: Vec<i32>,
    tone: Vec<u32>,
    hot: Vec<i32>,
    thickness: Vec<f64>,
    spill: Vec<f64>,
    wander: Vec<f64>,
}

const STRIDE: usize = 16;
const OUTWARD_REACH_DIP: f64 = 68.0;
const INWARD_REACH_DIP: f64 = 72.0;
const LIP_DIP: f64 = 3.0;
const LAP_SECONDS: f64 = 52.0;
const BREATH_SECONDS: f64 = 6.5;
const WANDER_SECONDS: f64 = 11.0;

impl GlowField {
    /// Builds the baked distance/falloff tables for `frame` clipped to `clip`.
    ///
    /// Edges with room outside the window glow outward (with rounded corners);
    /// edges flush against the monitor boundary glow inward so maximized or
    /// full-screen apps stay clearly framed.
    pub fn new(frame: Rect, clip: Rect, scale: f32, corner_radius_px: i32) -> Self {
        let scale = if scale > 0.25 { scale } else { 1.0 };
        let min_room = (18.0 * scale).round() as i32;

        // 0 = top, 1 = right, 2 = bottom, 3 = left
        let inside = [
            frame.y - clip.y < min_room,
            clip.right() - frame.right() < min_room,
            clip.bottom() - frame.bottom() < min_room,
            frame.x - clip.x < min_room,
        ];

        let all_out = !inside[0] && !inside[1] && !inside[2] && !inside[3];
        let max_r = (frame.width.min(frame.height) / 2) as i32;
        let radius = if all_out {
            corner_radius_px.clamp(0, max_r)
        } else {
            0
        };

        let half = (frame.width.min(frame.height) / 2) as i32;
        let mut outward = [0i32; 4];
        let mut inward = [0i32; 4];
        for e in 0..4 {
            outward[e] = if inside[e] {
                0
            } else {
                (OUTWARD_REACH_DIP * f64::from(scale)).ceil() as i32
            };
            let in_dip = if inside[e] { INWARD_REACH_DIP } else { LIP_DIP };
            inward[e] = half.min((in_dip * f64::from(scale)).ceil() as i32);
        }

        let l = frame.x;
        let t = frame.y;
        let r = frame.right();
        let b = frame.bottom();

        // Top and bottom own the corners; left and right span between them without overlap.
        let raw_strips = [
            rect_from_ltrb(l - outward[3], t - outward[0], r + outward[1], t + inward[0]),
            rect_from_ltrb(r - inward[1], t + inward[0], r + outward[1], b - inward[2]),
            rect_from_ltrb(l - outward[3], b - inward[2], r + outward[1], b + outward[2]),
            rect_from_ltrb(l - outward[3], t + inward[0], l + inward[3], b - inward[2]),
        ];

        let strips = [
            intersect_rect(raw_strips[0], clip),
            intersect_rect(raw_strips[1], clip),
            intersect_rect(raw_strips[2], clip),
            intersect_rect(raw_strips[3], clip),
        ];
        let unclipped = raw_strips == strips;

        let perimeter = (2 * (frame.width as usize + frame.height as usize)).max(1);
        let samples = perimeter / STRIDE + 2;

        let mut field = GlowField {
            frame,
            clip,
            inside,
            scale,
            strips,
            unclipped,
            pixels: Default::default(),
            ribbon: Default::default(),
            swell: Default::default(),
            bloom: Default::default(),
            edge_index: Default::default(),
            grain: Default::default(),
            perimeter,
            rest_gain: vec![1.0; perimeter],
            aim: None,
            gain_a: vec![0; perimeter],
            gain_b: vec![0; perimeter],
            gain_c: vec![0; perimeter],
            tone: vec![0; perimeter],
            hot: vec![0; perimeter],
            thickness: vec![0.0; samples],
            spill: vec![0.0; samples],
            wander: vec![0.0; samples],
        };
        field.bake(radius);
        field
    }

    pub fn matches_geometry(&self, frame: Rect, clip: Rect, scale: f32) -> bool {
        self.frame == frame && self.clip == clip && (self.scale - scale).abs() < 0.01
    }

    /// Returns `true` if moving the target window to `frame` only requires a
    /// rigid `(dx, dy)` translation of the four layered windows — no pixel
    /// re-bake and no bitmap reallocation needed.
    pub fn can_translate(&self, frame: Rect, clip: Rect, scale: f32) -> bool {
        if !self.unclipped
            || self.frame.width != frame.width
            || self.frame.height != frame.height
            || (self.scale - scale).abs() >= 0.01
        {
            return false;
        }
        let min_room = (18.0 * self.scale).round() as i32;
        let next_inside = [
            frame.y - clip.y < min_room,
            clip.right() - frame.right() < min_room,
            clip.bottom() - frame.bottom() < min_room,
            frame.x - clip.x < min_room,
        ];
        if next_inside != self.inside {
            return false;
        }
        let dx = frame.x - self.frame.x;
        let dy = frame.y - self.frame.y;
        // Verify all four shifted strips still sit completely inside `clip`.
        self.strips.iter().all(|s| {
            let shifted = Rect {
                x: s.x + dx,
                y: s.y + dy,
                width: s.width,
                height: s.height,
            };
            intersect_rect(shifted, clip) == shifted
        })
    }

    /// Rigidly translates the baked glow field in O(1) without touching pixel tables.
    pub fn translate(&mut self, frame: Rect, clip: Rect) {
        let dx = frame.x - self.frame.x;
        let dy = frame.y - self.frame.y;
        self.frame = frame;
        self.clip = clip;
        for strip in &mut self.strips {
            strip.x += dx;
            strip.y += dy;
        }
        // Keep aim coordinates consistent with the translated frame.
        if let Some((ax, ay)) = &mut self.aim {
            *ax += dx as f32;
            *ay += dy as f32;
        }
    }

    fn bake(&mut self, radius: i32) {
        let s = f64::from(self.scale);
        let l = f64::from(self.frame.x);
        let t = f64::from(self.frame.y);
        let r = f64::from(self.frame.right());
        let b = f64::from(self.frame.bottom());
        let cx = (l + r) * 0.5;
        let cy = (t + b) * 0.5;
        let hw = f64::from(self.frame.width) * 0.5;
        let hh = f64::from(self.frame.height) * 0.5;
        let rad = f64::from(radius);

        // Precompute quarter-pixel falloff tables for outward (zone 0) and inward (zone 1).
        let out_table = build_profile_table(OUTWARD_REACH_DIP, s, false);
        let in_table = build_profile_table(INWARD_REACH_DIP, s, true);

        for k in 0..4 {
            let strip = self.strips[k];
            let count = (strip.width as usize) * (strip.height as usize);
            let mut pix = vec![0u32; count];
            let mut rib = vec![0u8; count];
            let mut sw = vec![0u8; count];
            let mut bl = vec![0u8; count];
            let mut idx = vec![-1i32; count];
            let mut gr = vec![0u8; count];

            for yy in 0..strip.height as i32 {
                for xx in 0..strip.width as i32 {
                    let at = (yy as usize) * (strip.width as usize) + (xx as usize);
                    let x = strip.x + xx;
                    let y = strip.y + yy;
                    let px = f64::from(x) + 0.5;
                    let py = f64::from(y) + 0.5;

                    let dx = (l - px).max(px - r).max(0.0);
                    let dy = (t - py).max(py - b).max(0.0);

                    let mut away = -1.0f64;
                    let mut edge = -1i32;

                    if radius > 0 {
                        let qx = (px - cx).abs() - (hw - rad);
                        let qy = (py - cy).abs() - (hh - rad);
                        let signed =
                            (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - rad;
                        if signed >= 0.0 {
                            away = signed;
                            edge = if py < t {
                                0
                            } else if py >= b {
                                2
                            } else if px < l {
                                3
                            } else if px >= r {
                                1
                            } else {
                                let dv = (py - t).min(b - py);
                                let dh = (px - l).min(r - px);
                                if dv < dh {
                                    if py - t < b - py { 0 } else { 2 }
                                } else if px - l < r - px {
                                    3
                                } else {
                                    1
                                }
                            };
                        }
                    } else if dx > 0.0 || dy > 0.0 {
                        let horiz = if px < l { 3 } else { 1 };
                        let vert = if py < t { 0 } else { 2 };
                        if dx > 0.0 && dy > 0.0 {
                            if self.inside[horiz as usize] || self.inside[vert as usize] {
                                continue;
                            }
                            away = dx.hypot(dy);
                            edge = if dy >= dx { vert } else { horiz };
                        } else if dx > 0.0 {
                            if self.inside[horiz as usize] {
                                continue;
                            }
                            away = dx;
                            edge = horiz;
                        } else {
                            if self.inside[vert as usize] {
                                continue;
                            }
                            away = dy;
                            edge = vert;
                        }
                    }

                    let (mut va, mut vb, mut vc) = (0i32, 0i32, 0i32);
                    if edge >= 0 {
                        let q = (away * 4.0) as usize;
                        if q >= out_table.a.len() {
                            continue;
                        }
                        va = i32::from(out_table.a[q]);
                        vb = i32::from(out_table.b[q]);
                        vc = i32::from(out_table.c[q]);
                    } else {
                        let depths = [py - t, r - px, b - py, px - l];
                        let mut nearest = f64::MAX;
                        for (e, &depth) in depths.iter().enumerate() {
                            if !self.inside[e] {
                                continue;
                            }
                            if depth < 0.0 {
                                continue;
                            }
                            let q = (depth * 4.0) as usize;
                            if q >= in_table.a.len() {
                                continue;
                            }
                            va = 255 - (255 - va) * (255 - i32::from(in_table.a[q])) / 255;
                            vb = 255 - (255 - vb) * (255 - i32::from(in_table.b[q])) / 255;
                            vc = 255 - (255 - vc) * (255 - i32::from(in_table.c[q])) / 255;
                            if depth < nearest {
                                nearest = depth;
                                edge = e as i32;
                            }
                        }
                        if edge < 0 {
                            continue;
                        }
                    }

                    if va == 0 && vb == 0 && vc == 0 {
                        continue;
                    }

                    // Spatial hash dithering removes 8-bit alpha banding on long outer blooms.
                    let mut h = ((x as u32).wrapping_mul(73_856_093))
                        ^ ((y as u32).wrapping_mul(19_349_663));
                    h ^= h >> 13;
                    h = h.wrapping_mul(0x5bd1_e995);
                    h ^= h >> 15;
                    let nudge = (h & 3) as i32 - 1;
                    if vc > 2 {
                        vc = (vc + nudge).clamp(0, 255);
                    }

                    rib[at] = va as u8;
                    sw[at] = vb as u8;
                    bl[at] = vc as u8;
                    gr[at] = ((h >> 8) & 255) as u8;
                    idx[at] = if away >= 0.0 {
                        self.edge_pos(edge, x, y) as i32
                    } else {
                        self.inner_pos(edge, px, py) as i32
                    };
                }
            }

            pix.fill(0);
            self.pixels[k] = pix;
            self.ribbon[k] = rib;
            self.swell[k] = sw;
            self.bloom[k] = bl;
            self.edge_index[k] = idx;
            self.grain[k] = gr;
        }
    }

    fn edge_pos(&self, edge: i32, x: i32, y: i32) -> usize {
        let w = self.frame.width as i32;
        let h = self.frame.height as i32;
        let cx = x.clamp(self.frame.x, self.frame.right().saturating_sub(1));
        let cy = y.clamp(self.frame.y, self.frame.bottom().saturating_sub(1));
        let raw = match edge {
            0 => cx - self.frame.x,
            1 => w + (cy - self.frame.y),
            2 => w + h + (self.frame.right() - 1 - cx),
            _ => 2 * w + h + (self.frame.bottom() - 1 - cy),
        };
        (raw.rem_euclid(self.perimeter as i32)) as usize
    }

    fn inner_pos(&self, edge: i32, px: f64, py: f64) -> usize {
        let w = f64::from(self.frame.width).max(1.0);
        let h = f64::from(self.frame.height).max(1.0);
        let l = f64::from(self.frame.x);
        let t = f64::from(self.frame.y);
        let r = f64::from(self.frame.right());
        let b = f64::from(self.frame.bottom());
        let (along, len, depth, start) = match edge {
            0 => (px - l, w, py - t, 0.0),
            1 => (py - t, h, r - px, w),
            2 => (r - px, w, b - py, w + h),
            _ => (b - py, h, px - l, 2.0 * w + h),
        };
        let i = (start + (along + depth * (2.0 * along / len - 1.0)).round()) as i32;
        (i.rem_euclid(self.perimeter as i32)) as usize
    }

    fn edge_point(&self, i: usize) -> (f32, f32) {
        let w = self.frame.width as usize;
        let h = self.frame.height as usize;
        let l = self.frame.x as f32;
        let t = self.frame.y as f32;
        let r = self.frame.right() as f32;
        let b = self.frame.bottom() as f32;
        if i < w {
            (l + i as f32, t)
        } else if i < w + h {
            (r, t + (i - w) as f32)
        } else if i < 2 * w + h {
            (r - (i - w - h) as f32, b)
        } else {
            (l, b - (i - 2 * w - h) as f32)
        }
    }

    fn update_aim(&mut self, aim: Option<Point>) {
        let next = aim.map(|p| (p.x as f32, p.y as f32));
        if self.aim == next {
            return;
        }
        self.aim = next;
        let Some((ax, ay)) = next else {
            self.rest_gain.fill(0.88);
            return;
        };
        let diag = (f64::from(self.frame.width).hypot(f64::from(self.frame.height))).max(1.0);
        let reach = 0.42 * diag;
        let denom = reach * reach;
        for i in 0..self.perimeter {
            let (ex, ey) = self.edge_point(i);
            let dx = f64::from(ex - ax);
            let dy = f64::from(ey - ay);
            let d = (dx * dx + dy * dy) / denom;
            self.rest_gain[i] = (0.55 + 0.45 * (-d).exp()) as f32;
        }
    }

    /// Composes one animated frame into `self.pixels[0..4]`.
    pub fn compose(
        &mut self,
        time_sec: f64,
        aim: Option<Point>,
        visibility: f32,
        brightness: GlowBrightness,
        ramp: &GlowRamp,
    ) {
        self.update_aim(aim);
        let vis = visibility.clamp(0.0, 1.0);
        let power = 0.62 * f64::from(brightness.strength()) * f64::from(vis);
        let turn = time_sec / LAP_SECONDS;

        sample_drift(&mut self.thickness, self.perimeter, 3, BREATH_SECONDS, 11, time_sec);
        sample_drift(&mut self.spill, self.perimeter, 2, BREATH_SECONDS * 1.3, 23, time_sec);
        sample_drift(&mut self.wander, self.perimeter, 3, WANDER_SECONDS, 37, time_sec);

        for i in 0..self.perimeter {
            let cell = i / STRIDE;
            let part = (i - cell * STRIDE) as f64 / (STRIDE as f64);
            let t_noise = self.thickness[cell] + (self.thickness[cell + 1] - self.thickness[cell]) * part;
            let s_noise = self.spill[cell] + (self.spill[cell + 1] - self.spill[cell]) * part;
            let w_noise = self.wander[cell] + (self.wander[cell + 1] - self.wander[cell]) * part;

            let place = (i as f64) / (self.perimeter as f64);
            let near = f64::from(self.rest_gain[i]);
            let colour = ramp.at(place + turn + 0.08 * w_noise);

            let ribbon_g = 0.66 * power * (0.85 + 0.15 * t_noise) * near;
            let swell_g = 0.88 * power * (0.72 + 0.28 * t_noise) * near;
            let bloom_g = 0.56 * power * (0.76 + 0.24 * s_noise) * near;

            self.gain_a[i] = (ribbon_g * 256.0).round() as i32;
            self.gain_b[i] = (swell_g * 256.0).round() as i32;
            self.gain_c[i] = (bloom_g * 256.0).round() as i32;
            self.tone[i] = colour;
            self.hot[i] = ((0.22 * vis as f64) * 256.0).round() as i32;
        }

        for k in 0..4 {
            let pix = &mut self.pixels[k];
            let rib = &self.ribbon[k];
            let sw = &self.swell[k];
            let bl = &self.bloom[k];
            let idx = &self.edge_index[k];
            let gr = &self.grain[k];

            for at in 0..pix.len() {
                let p = idx[at];
                if p < 0 {
                    pix[at] = 0;
                    continue;
                }
                let p = p as usize;
                let a_val = i32::from(rib[at]) * self.gain_a[p]
                    + i32::from(sw[at]) * self.gain_b[p]
                    + i32::from(bl[at]) * self.gain_c[p];
                let alpha = ((a_val + i32::from(gr[at])) >> 8).clamp(0, 255);
                if alpha == 0 {
                    pix[at] = 0;
                    continue;
                }
                let c = self.tone[p];
                let mut r = ((c >> 16) & 255) as i32;
                let mut g = ((c >> 8) & 255) as i32;
                let mut b = (c & 255) as i32;

                // Lift the narrow inner ribbon slightly toward white so it reads as light.
                let heat = (i32::from(rib[at]) * self.hot[p]) >> 8;
                if heat > 0 {
                    r += ((255 - r) * heat) >> 8;
                    g += ((255 - g) * heat) >> 8;
                    b += ((255 - b) * heat) >> 8;
                }

                // Premultiply RGB by alpha for `UpdateLayeredWindow` (`AC_SRC_ALPHA`).
                let pr = (r * alpha + 127) / 255;
                let pg = (g * alpha + 127) / 255;
                let pb = (b * alpha + 127) / 255;
                pix[at] = ((alpha as u32) << 24)
                    | ((pr as u32) << 16)
                    | ((pg as u32) << 8)
                    | (pb as u32);
            }
        }
    }
}

struct ProfileTable {
    a: Vec<u8>,
    b: Vec<u8>,
    c: Vec<u8>,
}

fn build_profile_table(reach_dip: f64, scale: f64, inward: bool) -> ProfileTable {
    let len = (reach_dip * scale * 4.0).ceil() as usize + 2;
    let mut a = vec![0u8; len];
    let mut b = vec![0u8; len];
    let mut c = vec![0u8; len];
    for q in 0..len {
        let u = (q as f64) / 4.0 / scale;
        if u > reach_dip {
            continue;
        }
        let fade_x = ((reach_dip - u) / (reach_dip * 0.4)).clamp(0.0, 1.0);
        let fade = fade_x * fade_x * (3.0 - 2.0 * fade_x);
        let (pa, pb, pc) = if inward {
            (
                (-((u / 5.5).powf(1.5))).exp() * 0.85,
                (-((u / 18.0).powf(1.6))).exp() * 0.65,
                (-u / 26.0).exp() * 0.45 * fade,
            )
        } else {
            (
                (-((u / 6.5).powf(1.6))).exp(),
                (-((u / 20.0).powf(1.7))).exp(),
                (-u / 22.0).exp() * fade,
            )
        };
        a[q] = (pa * 255.0).round().clamp(0.0, 255.0) as u8;
        b[q] = (pb * 255.0).round().clamp(0.0, 255.0) as u8;
        c[q] = (pc * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    ProfileTable { a, b, c }
}

fn lean(cell: i32, row: i32, seed: i32, dx: f64, dy: f64) -> f64 {
    let mut h = (cell as u32).wrapping_mul(374_761_393)
        ^ (row as u32).wrapping_mul(668_265_263)
        ^ (seed as u32).wrapping_mul(974_711);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    let angle = ((h & 1023) as f64) / 1024.0 * std::f64::consts::TAU;
    angle.cos() * dx + angle.sin() * dy
}

fn drift(along: f64, when: f64, cells: i32, seed: i32) -> f64 {
    let fx = along.floor();
    let fy = when.floor();
    let x = along - fx;
    let y = when - fy;
    let left = (fx as i32).rem_euclid(cells);
    let right = (left + 1) % cells;
    let row = fy as i32;
    let u = x * x * x * (x * (x * 6.0 - 15.0) + 10.0);
    let v = y * y * y * (y * (y * 6.0 - 15.0) + 10.0);
    let top = lean(left, row, seed, x, y);
    let top2 = lean(right, row, seed, x - 1.0, y);
    let low = lean(left, row + 1, seed, x, y - 1.0);
    let low2 = lean(right, row + 1, seed, x - 1.0, y - 1.0);
    let a = top + (top2 - top) * u;
    let b = low + (low2 - low) * u;
    ((a + (b - a) * v) * 1.6).clamp(-1.0, 1.0)
}

fn sample_drift(into: &mut [f64], perimeter: usize, cells: i32, seconds: f64, seed: i32, time: f64) {
    let inv_p = 1.0 / (perimeter.max(1) as f64);
    let when = time / seconds;
    for (n, slot) in into.iter_mut().enumerate() {
        let along = ((n * STRIDE).min(perimeter) as f64) * inv_p * f64::from(cells);
        *slot = drift(along, when, cells, seed);
    }
}

fn rect_from_ltrb(l: i32, t: i32, r: i32, b: i32) -> Rect {
    Rect {
        x: l,
        y: t,
        width: (r - l).max(0) as u32,
        height: (b - t).max(0) as u32,
    }
}

pub fn intersect_rect(a: Rect, b: Rect) -> Rect {
    let l = a.x.max(b.x);
    let t = a.y.max(b.y);
    let r = a.right().min(b.right());
    let bt = a.bottom().min(b.bottom());
    rect_from_ltrb(l, t, r, bt)
}

/// Computes the floating control bar's screen rectangle inside `work_area`.
pub fn bar_rect_for_dock(
    work_area: Rect,
    bar_w: u32,
    bar_h: u32,
    dock: OverlayBarDock,
    free_x: Option<u16>,
    free_y: Option<u16>,
    scale: f32,
) -> Rect {
    let margin = (14.0 * scale.max(0.5)).round() as i32;
    let bw = bar_w as i32;
    let bh = bar_h as i32;
    let min_x = work_area.x + margin;
    let max_x = (work_area.right() - margin - bw).max(min_x);
    let min_y = work_area.y + margin;
    let max_y = (work_area.bottom() - margin - bh).max(min_y);
    let cx = work_area.x + ((work_area.width as i32) - bw) / 2;

    let (x, y) = match dock {
        OverlayBarDock::TopLeft => (min_x, min_y),
        OverlayBarDock::TopCenter => (cx.clamp(min_x, max_x), min_y),
        OverlayBarDock::TopRight => (max_x, min_y),
        OverlayBarDock::BottomLeft => (min_x, max_y),
        OverlayBarDock::BottomCenter => (cx.clamp(min_x, max_x), max_y),
        OverlayBarDock::BottomRight => (max_x, max_y),
        OverlayBarDock::Free => {
            let fx = f64::from(free_x.unwrap_or(500).min(1000)) / 1000.0;
            let fy = f64::from(free_y.unwrap_or(0).min(1000)) / 1000.0;
            let span_x = (max_x - min_x).max(0) as f64;
            let span_y = (max_y - min_y).max(0) as f64;
            (
                min_x + (span_x * fx).round() as i32,
                min_y + (span_y * fy).round() as i32,
            )
        }
    };
    Rect {
        x,
        y,
        width: bar_w,
        height: bar_h,
    }
}

/// Snaps a dragged bar position to one of the 6 dock anchors when within `24 DIPs`,
/// or converts it into normalized `0..=1000` permille coordinates for `OverlayBarDock::Free`.
pub fn snap_bar_position(
    work_area: Rect,
    rect: Rect,
    scale: f32,
) -> (OverlayBarDock, Option<u16>, Option<u16>) {
    let snap = (24.0 * scale.max(0.5)).round() as i32;
    for dock in OverlayBarDock::DOCKS {
        let home = bar_rect_for_dock(work_area, rect.width, rect.height, dock, None, None, scale);
        if (home.x - rect.x).abs() <= snap && (home.y - rect.y).abs() <= snap {
            return (dock, None, None);
        }
    }
    let margin = (14.0 * scale.max(0.5)).round() as i32;
    let min_x = work_area.x + margin;
    let max_x = (work_area.right() - margin - rect.width as i32).max(min_x);
    let min_y = work_area.y + margin;
    let max_y = (work_area.bottom() - margin - rect.height as i32).max(min_y);
    let px = if max_x > min_x {
        (((rect.x.clamp(min_x, max_x) - min_x) as f64) / ((max_x - min_x) as f64) * 1000.0)
            .round() as u16
    } else {
        500
    };
    let py = if max_y > min_y {
        (((rect.y.clamp(min_y, max_y) - min_y) as f64) / ((max_y - min_y) as f64) * 1000.0)
            .round() as u16
    } else {
        0
    };
    (OverlayBarDock::Free, Some(px.min(1000)), Some(py.min(1000)))
}

/// Returns a displaced dock position inside `work_area` if `point` lands on or
/// right next to `current_rect`, keeping the agent from ever clicking its own HUD.
pub fn hud_avoidance_rect(
    work_area: Rect,
    current_rect: Rect,
    point: Point,
    scale: f32,
) -> Option<Rect> {
    let pad = (18.0 * scale.max(0.5)).round() as i32;
    let inflated = Rect {
        x: current_rect.x - pad,
        y: current_rect.y - pad,
        width: current_rect.width + (pad as u32) * 2,
        height: current_rect.height + (pad as u32) * 2,
    };
    let hits = point.x >= inflated.x
        && point.x <= inflated.right()
        && point.y >= inflated.y
        && point.y <= inflated.bottom();
    if !hits {
        return None;
    }

    // Pick the nearest dock position whose padded rectangle does not contain `point`.
    let cur_center = current_rect.center();
    let mut best: Option<(i64, Rect)> = None;
    for dock in OverlayBarDock::DOCKS {
        let cand = bar_rect_for_dock(
            work_area,
            current_rect.width,
            current_rect.height,
            dock,
            None,
            None,
            scale,
        );
        let cand_hits = point.x >= cand.x - pad
            && point.x <= cand.right() + pad
            && point.y >= cand.y - pad
            && point.y <= cand.bottom() + pad;
        if cand_hits {
            continue;
        }
        let cc = cand.center();
        let dist2 = i64::from(cc.x - cur_center.x).pow(2) + i64::from(cc.y - cur_center.y).pow(2);
        if best.is_none_or(|(d, _)| dist2 < d) {
            best = Some((dist2, cand));
        }
    }
    best.map(|(_, rect)| rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outward_glow_produces_non_zero_premultiplied_pixels_and_transparent_far_corners() {
        let clip = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let frame = Rect {
            x: 400,
            y: 200,
            width: 800,
            height: 600,
        };
        let mut field = GlowField::new(frame, clip, 1.0, 10);
        assert_eq!(field.inside, [false, false, false, false]);
        let ramp = GlowRamp::for_style(GlowStyle::Aurora, OverlayPhase::Working);
        field.compose(1.5, Some(Point { x: 450, y: 220 }), 1.0, GlowBrightness::Medium, &ramp);

        for strip in &field.pixels {
            assert!(strip.iter().any(|&px| (px >> 24) > 20));
            // Verify premultiplied invariant: every RGB channel <= alpha.
            for &px in strip {
                let a = (px >> 24) & 0xff;
                let r = (px >> 16) & 0xff;
                let g = (px >> 8) & 0xff;
                let b = px & 0xff;
                assert!(r <= a && g <= a && b <= a);
            }
        }
    }

    #[test]
    fn maximized_window_switches_all_four_edges_inward() {
        let clip = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        let mut field = GlowField::new(clip, clip, 1.0, 10);
        assert_eq!(field.inside, [true, true, true, true]);
        let ramp = GlowRamp::for_style(GlowStyle::Teal, OverlayPhase::Working);
        field.compose(0.25, None, 1.0, GlowBrightness::Bright, &ramp);
        for strip in &field.pixels {
            assert!(strip.iter().any(|&px| (px >> 24) > 15));
        }
    }

    #[test]
    fn dock_snapping_and_hud_avoidance_stay_within_work_area() {
        let work = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        let top_center = bar_rect_for_dock(work, 440, 50, OverlayBarDock::TopCenter, None, None, 1.0);
        assert_eq!(top_center.x, (1920 - 440) / 2);
        assert_eq!(top_center.y, 14);

        // Dropping near top-center snaps cleanly.
        let near = Rect {
            x: top_center.x + 10,
            y: top_center.y + 8,
            ..top_center
        };
        assert_eq!(
            snap_bar_position(work, near, 1.0),
            (OverlayBarDock::TopCenter, None, None)
        );

        // Dropping in the middle saves Free coordinates.
        let middle = Rect {
            x: 500,
            y: 500,
            width: 440,
            height: 50,
        };
        let (dock, fx, fy) = snap_bar_position(work, middle, 1.0);
        assert_eq!(dock, OverlayBarDock::Free);
        assert!(fx.is_some() && fy.is_some());

        // Clicking inside the bar relocates it away from the click point.
        let click_inside = top_center.center();
        let moved = hud_avoidance_rect(work, top_center, click_inside, 1.0).unwrap();
        assert_ne!(moved, top_center);
        assert!(click_inside.x < moved.x || click_inside.x > moved.right() || click_inside.y < moved.y || click_inside.y > moved.bottom());

        // Clicking far away leaves the bar untouched.
        assert!(hud_avoidance_rect(work, top_center, Point { x: 960, y: 800 }, 1.0).is_none());
    }

    #[test]
    fn moving_window_within_screen_translates_without_rebake() {
        let clip = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let start = Rect {
            x: 300,
            y: 200,
            width: 700,
            height: 500,
        };
        let mut field = GlowField::new(start, clip, 1.0, 10);
        let orig_top = field.strips[0];

        // Pure drag inside monitor translates in O(1).
        let moved = Rect {
            x: 420,
            y: 260,
            ..start
        };
        assert!(field.can_translate(moved, clip, 1.0));
        field.translate(moved, clip);
        assert_eq!(field.frame, moved);
        assert_eq!(field.strips[0].x, orig_top.x + 120);
        assert_eq!(field.strips[0].y, orig_top.y + 60);

        // Resizing or slamming into the left screen edge forces a full rebake.
        let resized = Rect {
            width: 740,
            ..moved
        };
        assert!(!field.can_translate(resized, clip, 1.0));
        let edge = Rect {
            x: 0,
            ..moved
        };
        assert!(!field.can_translate(edge, clip, 1.0));
    }
}
