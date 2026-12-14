// Animated Orbis orb renderer, a direct port of the web SVG character
// (web/js/orb.js and web/css/app.css): same shapes, palette, transforms and
// keyframe timings. Each band is rendered straight to wire-order RGB565 and
// streamed to the panel, so no full frame buffer is needed.
//
// The renderer works in SVG coordinates. Each screen pixel is mapped through
// the inverse of the active CSS transform chain into SVG space, where shapes
// are evaluated with signed distances for smooth edges.

use crate::drivers::co5300::Co5300Display;
use libm::{ceilf, cosf, floorf, sinf, sqrtf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrbState {
    Idle,
    Listening,
    Thinking,
    Speaking,
    Offline,
    Connecting,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OrbReaction {
    #[default]
    None,
    Happy,
    Love,
    Surprised,
}

pub struct OrbRender {
    pub state: OrbState,
    /// Audio level 0..=255, opens the mouth while speaking.
    pub level: u8,
    /// Animation clock in milliseconds.
    pub t: u32,
    pub sleeping: bool,
    pub reaction: OrbReaction,
    /// Milliseconds elapsed since the reaction started.
    pub reaction_ms: u32,
    /// Gaze offset, -100..=100, mapped to the web +-6 / +-4 SVG units.
    pub gaze_x: i8,
    pub gaze_y: i8,
    /// True while the server listens for the user's speech after a wake word,
    /// a tap, or during a follow-up window. Passive wake-word standby is false.
    pub active_listen: bool,
}

// Orb region on the 410x502 panel.
pub const ORB_X: u16 = 54;
pub const ORB_Y: u16 = 68;
pub const ORB_W: usize = 302;
pub const ORB_H: usize = 290;
pub const BAND_H: usize = 50;

// Frame scale: SVG viewBox 240x230 fitted into the 302x300 frame with the
// default xMidYMid meet rule.
const S: f32 = 1.25;
const INV_S: f32 = 0.8;
const OX: f32 = ORB_X as f32 + (ORB_W as f32 - 240.0 * S) * 0.5;
const OY: f32 = ORB_Y as f32 + (ORB_H as f32 - 230.0 * S) * 0.5;

// Palette (web CSS variables).
const C_BG: (u8, u8, u8) = (0x00, 0x00, 0x00);
const C_BG_DEEP: (u8, u8, u8) = (0x00, 0x00, 0x00);
const C_BODY: (u8, u8, u8) = (0xff, 0x7a, 0x2f);
const C_BODY_DARK: (u8, u8, u8) = (0xa8, 0x47, 0x0f);
const C_ACCENT: (u8, u8, u8) = (0xff, 0xa0, 0x5c);
const C_BODY_GREEN: (u8, u8, u8) = (0x3c, 0xc9, 0x6e);
const C_BODY_DARK_GREEN: (u8, u8, u8) = (0x11, 0x70, 0x3d);
const C_ACCENT_GREEN: (u8, u8, u8) = (0x86, 0xe6, 0xa5);
const C_INK: (u8, u8, u8) = (0x1a, 0x0c, 0x06);
const C_BLUSH: (u8, u8, u8) = (0xff, 0x4d, 0x2e);
const C_WHITE: (u8, u8, u8) = (0xff, 0xff, 0xff);
const C_GRAD0: (u8, u8, u8) = (0xff, 0xb7, 0x85);
const C_GRAD1: (u8, u8, u8) = (0xff, 0x7a, 0x2f);
const C_GRAD2: (u8, u8, u8) = (0xa8, 0x47, 0x0f);
const C_GRAD0_GREEN: (u8, u8, u8) = (0xa7, 0xf3, 0xbe);
const C_GRAD1_GREEN: (u8, u8, u8) = (0x3c, 0xc9, 0x6e);
const C_GRAD2_GREEN: (u8, u8, u8) = (0x11, 0x70, 0x3d);
const C_AMBER: (u8, u8, u8) = (0xff, 0xb3, 0x47);
const C_CORAL: (u8, u8, u8) = (0xf2, 0x70, 0x5d);
const C_SPARK: (u8, u8, u8) = (0xff, 0xe0, 0xb8);

const BODY_CX: f32 = 120.0;
const BODY_CY: f32 = 104.0;
const BODY_R: f32 = 84.0;
const GRAD_CX: f32 = 94.8;
const GRAD_CY: f32 = 70.4;
const GRAD_R: f32 = 134.4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visual {
    Idle,
    Listening,
    Thinking,
    Speaking,
    Happy,
    Love,
    Surprised,
    Sleep,
    Offline,
}

impl Visual {
    fn from_render(r: &OrbRender) -> Visual {
        if r.state == OrbState::Offline {
            return Visual::Offline;
        }
        match r.reaction {
            OrbReaction::Happy => return Visual::Happy,
            OrbReaction::Love => return Visual::Love,
            OrbReaction::Surprised => return Visual::Surprised,
            OrbReaction::None => {}
        }
        if r.sleeping
            && matches!(r.state, OrbState::Idle | OrbState::Listening)
            && !r.active_listen
        {
            return Visual::Sleep;
        }
        match r.state {
            OrbState::Listening => Visual::Listening,
            OrbState::Thinking => Visual::Thinking,
            OrbState::Speaking => Visual::Speaking,
            OrbState::Idle | OrbState::Connecting => Visual::Idle,
            OrbState::Offline => Visual::Offline,
        }
    }
}

// === Math helpers ===

const fn c565(c: (u8, u8, u8)) -> u16 {
    ((c.0 as u16 & 0xF8) << 8) | ((c.1 as u16 & 0xFC) << 3) | (c.2 as u16 >> 3)
}

#[inline]
fn blend565(fg: u16, bg: u16, a: u32) -> u16 {
    let ia = 255 - a;
    let r = (((fg >> 11) & 0x1F) as u32 * a + ((bg >> 11) & 0x1F) as u32 * ia) >> 8;
    let g = (((fg >> 5) & 0x3F) as u32 * a + ((bg >> 5) & 0x3F) as u32 * ia) >> 8;
    let b = ((fg & 0x1F) as u32 * a + (bg & 0x1F) as u32 * ia) >> 8;
    ((r << 11) | (g << 5) | b) as u16
}

#[inline]
fn fract(x: f32) -> f32 {
    x - floorf(x)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn cubic_bezier(p1x: f32, p1y: f32, p2x: f32, p2y: f32, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let mut t = x;
    for _ in 0..5 {
        let mt = 1.0 - t;
        let cx = 3.0 * mt * mt * t * p1x + 3.0 * mt * t * t * p2x + t * t * t;
        let dx = 3.0 * mt * mt * p1x + 6.0 * mt * t * (p2x - p1x) + 3.0 * t * t * (1.0 - p2x);
        if dx.abs() < 1e-5 {
            break;
        }
        t = (t - (cx - x) / dx).clamp(0.0, 1.0);
    }
    let mt = 1.0 - t;
    3.0 * mt * mt * t * p1y + 3.0 * mt * t * t * p2y + t * t * t
}

fn ease_in_out(x: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 0.58, 1.0, x)
}

fn ease_default(x: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, x)
}

fn ease_out(x: f32) -> f32 {
    cubic_bezier(0.0, 0.0, 0.58, 1.0, x)
}

fn startle_ease(x: f32) -> f32 {
    cubic_bezier(0.3, 1.8, 0.5, 1.0, x)
}

/// 0 -> 1 -> 0 with ease-in-out on each half, for looping CSS keyframes
/// with a single middle keyframe at 50%.
fn pulse_half(t: u32, period_ms: f32) -> f32 {
    let p = fract(t as f32 / period_ms);
    if p < 0.5 {
        ease_in_out(p * 2.0)
    } else {
        ease_in_out((1.0 - p) * 2.0)
    }
}

/// CSS alternate wave: 0 -> 1 over period, then back, with ease-in-out.
fn wave(t: u32, period_ms: f32) -> f32 {
    let p = fract(t as f32 / (2.0 * period_ms));
    if p < 0.5 {
        ease_in_out(p * 2.0)
    } else {
        ease_in_out((1.0 - p) * 2.0)
    }
}

// === Affine transforms ===

#[derive(Clone, Copy)]
struct Aff {
    m00: f32,
    m01: f32,
    m10: f32,
    m11: f32,
    tx: f32,
    ty: f32,
}

impl Aff {
    fn identity() -> Aff {
        Aff {
            m00: 1.0,
            m01: 0.0,
            m10: 0.0,
            m11: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }

    fn translate(tx: f32, ty: f32) -> Aff {
        Aff {
            tx,
            ty,
            ..Aff::identity()
        }
    }

    fn rotate_about(deg: f32, ox: f32, oy: f32) -> Aff {
        let r = deg * core::f32::consts::PI / 180.0;
        let c = cosf(r);
        let s = sinf(r);
        Aff {
            m00: c,
            m01: -s,
            m10: s,
            m11: c,
            tx: ox - c * ox + s * oy,
            ty: oy - s * ox - c * oy,
        }
    }

    fn scale_about(sx: f32, sy: f32, ox: f32, oy: f32) -> Aff {
        Aff {
            m00: sx,
            m01: 0.0,
            m10: 0.0,
            m11: sy,
            tx: ox - sx * ox,
            ty: oy - sy * oy,
        }
    }

    /// self after other: (self * other)(p) = self(other(p)).
    fn mul(&self, o: &Aff) -> Aff {
        Aff {
            m00: self.m00 * o.m00 + self.m01 * o.m10,
            m01: self.m00 * o.m01 + self.m01 * o.m11,
            m10: self.m10 * o.m00 + self.m11 * o.m10,
            m11: self.m10 * o.m01 + self.m11 * o.m11,
            tx: self.m00 * o.tx + self.m01 * o.ty + self.tx,
            ty: self.m10 * o.tx + self.m11 * o.ty + self.ty,
        }
    }

    fn invert(&self) -> Aff {
        let det = self.m00 * self.m11 - self.m01 * self.m10;
        let inv = if det.abs() < 1e-9 { 0.0 } else { 1.0 / det };
        let a = self.m11 * inv;
        let b = -self.m01 * inv;
        let c = -self.m10 * inv;
        let d = self.m00 * inv;
        Aff {
            m00: a,
            m01: b,
            m10: c,
            m11: d,
            tx: -(a * self.tx + b * self.ty),
            ty: -(c * self.tx + d * self.ty),
        }
    }

    #[inline]
    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.m00 * x + self.m01 * y + self.tx,
            self.m10 * x + self.m11 * y + self.ty,
        )
    }
}

// === Palette ===

struct Palette {
    bg_deep: u16,
    body: u16,
    body_dark: u16,
    accent: u16,
    ink: u16,
    blush: u16,
    white: u16,
    amber: u16,
    coral: u16,
    spark: u16,
    grad0: (u8, u8, u8),
    grad1: (u8, u8, u8),
    grad2: (u8, u8, u8),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Theme {
    Orange,
    Green,
    Offline,
}

fn filter_offline(c: (u8, u8, u8)) -> (u8, u8, u8) {
    let r = c.0 as f32;
    let g = c.1 as f32;
    let b = c.2 as f32;
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let f = |v: f32| -> u8 { ((v + (lum - v) * 0.55) * 0.72).clamp(0.0, 255.0) as u8 };
    (f(r), f(g), f(b))
}

fn make_palette(theme: Theme) -> Palette {
    let offline = theme == Theme::Offline;
    let green = theme == Theme::Green;
    let body = if green { C_BODY_GREEN } else { C_BODY };
    let body_dark = if green { C_BODY_DARK_GREEN } else { C_BODY_DARK };
    let accent = if green { C_ACCENT_GREEN } else { C_ACCENT };
    let t = |c: (u8, u8, u8)| -> u16 {
        c565(if offline { filter_offline(c) } else { c })
    };
    let grad0 = if green { C_GRAD0_GREEN } else { C_GRAD0 };
    let grad1 = if green { C_GRAD1_GREEN } else { C_GRAD1 };
    let grad2 = if green { C_GRAD2_GREEN } else { C_GRAD2 };
    Palette {
        bg_deep: t(C_BG_DEEP),
        body: t(body),
        body_dark: t(body_dark),
        accent: t(accent),
        ink: t(C_INK),
        blush: t(C_BLUSH),
        white: t(C_WHITE),
        amber: t(C_AMBER),
        coral: t(C_CORAL),
        spark: t(C_SPARK),
        grad0: if offline { filter_offline(grad0) } else { grad0 },
        grad1: if offline { filter_offline(grad1) } else { grad1 },
        grad2: if offline { filter_offline(grad2) } else { grad2 },
    }
}

fn build_body_lut(pal: &Palette) -> [u16; 256] {
    let mut lut = [0u16; 256];
    for i in 0..256 {
        let t = sqrtf(i as f32 / 255.0);
        let (a, b, u) = if t < 0.55 {
            (pal.grad0, pal.grad1, t / 0.55)
        } else {
            (pal.grad1, pal.grad2, (t - 0.55) / 0.45)
        };
        let c = (
            (a.0 as f32 + (b.0 as f32 - a.0 as f32) * u) as u8,
            (a.1 as f32 + (b.1 as f32 - a.1 as f32) * u) as u8,
            (a.2 as f32 + (b.2 as f32 - a.2 as f32) * u) as u8,
        );
        lut[i] = c565(c).swap_bytes();
    }
    lut
}

// === Band target ===

#[inline(always)]
fn floor_i(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i - 1 } else { i }
}

#[inline(always)]
fn ceil_i(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) < x { i + 1 } else { i }
}

struct Band<'a> {
    buf: &'a mut [u16],
    y0: i32,
    h: i32,
}

impl<'a> Band<'a> {
    #[inline(always)]
    fn blend(&mut self, sx: i32, sy: i32, color: u16, cov: f32) {
        if cov <= 0.004 {
            return;
        }
        let x = sx - ORB_X as i32;
        let y = sy - self.y0;
        if x < 0 || x >= ORB_W as i32 || y < 0 || y >= self.h {
            return;
        }
        let i = (y as usize) * ORB_W + x as usize;
        let a = if cov >= 1.0 { 255 } else { (cov * 255.0) as u32 };
        if a == 0 {
            return;
        }
        if a >= 255 {
            self.buf[i] = color.swap_bytes();
        } else {
            let bg = self.buf[i].swap_bytes();
            self.buf[i] = blend565(color, bg, a).swap_bytes();
        }
    }

    /// Blend a horizontal span with a constant alpha.
    #[inline(always)]
    fn blend_span(&mut self, sx0: f32, sx1: f32, sy: i32, color: u16, alpha: u8) {
        if alpha == 0 {
            return;
        }
        let x0 = ceil_i(sx0);
        let x1 = floor_i(sx1);
        self.blend_row_native(sy, x0, x1, color, alpha as u32);
    }

    #[inline(always)]
    fn blend_row_native(&mut self, sy: i32, sx0: i32, sx1: i32, fg: u16, alpha: u32) {
        if alpha == 0 {
            return;
        }
        let y = sy - self.y0;
        if y < 0 || y >= self.h {
            return;
        }
        let x0 = (sx0 - ORB_X as i32).max(0);
        let x1 = (sx1 - ORB_X as i32).min(ORB_W as i32 - 1);
        if x1 < x0 {
            return;
        }
        let row = y as usize * ORB_W;
        let px = &mut self.buf[row + x0 as usize..row + x1 as usize + 1];
        if alpha >= 255 {
            let wire = fg.swap_bytes();
            for p in px.iter_mut() {
                *p = wire;
            }
        } else {
            for p in px.iter_mut() {
                let bg = p.swap_bytes();
                *p = blend565(fg, bg, alpha).swap_bytes();
            }
        }
    }

    #[inline(always)]
    fn span_range(&self, sx0: i32, sx1: i32) -> Option<(usize, usize)> {
        let x0 = (sx0 - ORB_X as i32).max(0);
        let x1 = (sx1 - ORB_X as i32).min(ORB_W as i32 - 1);
        if x1 < x0 {
            None
        } else {
            Some((x0 as usize, x1 as usize))
        }
    }

    #[inline(always)]
    fn fill_row(&mut self, sy: i32, sx0: i32, sx1: i32, wire: u16) {
        let y = sy - self.y0;
        if y < 0 || y >= self.h {
            return;
        }
        if let Some((a, b)) = self.span_range(sx0, sx1) {
            let row = y as usize * ORB_W;
            let px = &mut self.buf[row + a..row + b + 1];
            let n = px.len();
            let ptr = px.as_mut_ptr();
            let head = if (ptr as usize) & 2 != 0 && n > 0 {
                unsafe {
                    ptr.write_volatile(wire);
                }
                1
            } else {
                0
            };
            let words = (n - head) / 2;
            let pair = (wire as u32) | ((wire as u32) << 16);
            if words > 0 {
                let wp = unsafe { ptr.add(head) as *mut u32 };
                for k in 0..words {
                    unsafe {
                        wp.add(k).write_volatile(pair);
                    }
                }
            }
            let tail = head + words * 2;
            if tail < n {
                unsafe {
                    ptr.add(tail).write_volatile(wire);
                }
            }
        }
    }

    #[inline(always)]
    fn darken_row(&mut self, sy: i32, sx0: i32, sx1: i32, keep: u32) {
        let y = sy - self.y0;
        if y < 0 || y >= self.h {
            return;
        }
        if let Some((a, b)) = self.span_range(sx0, sx1) {
            let row = y as usize * ORB_W;
            for px in &mut self.buf[row + a..row + b + 1] {
                let bg = px.swap_bytes() as u32;
                let r = (((bg >> 11) & 0x1F) * keep) >> 8;
                let g = (((bg >> 5) & 0x3F) * keep) >> 8;
                let bl = ((bg & 0x1F) * keep) >> 8;
                *px = (((r << 11) | (g << 5) | bl) as u16).swap_bytes();
            }
        }
    }

    #[inline(always)]
    fn blend_px(&mut self, sx: i32, sy: i32, color: u16, alpha: u32) {
        if alpha == 0 {
            return;
        }
        let x = sx - ORB_X as i32;
        let y = sy - self.y0;
        if x < 0 || x >= ORB_W as i32 || y < 0 || y >= self.h {
            return;
        }
        let i = y as usize * ORB_W + x as usize;
        if alpha >= 255 {
            self.buf[i] = color.swap_bytes();
        } else {
            let bg = self.buf[i].swap_bytes();
            self.buf[i] = blend565(color, bg, alpha).swap_bytes();
        }
    }
}

// === Frame context ===

struct Ctx<'a> {
    to_local: Aff,
    forward: Aff,
    visual: Visual,
    pal: Palette,
    grad: &'a [u16; 256],
    arm_l: f32,
    arm_r: f32,
    aura_r: f32,
    aura_alpha: f32,
    aura_color: u16,
    shadow_scale: f32,
    shadow_alpha: f32,
    orbit_rot: f32,
    sat_cx: f32,
    sat_cy: f32,
    sat_opacity: f32,
    gaze_x: f32,
    gaze_y: f32,
    look_scale: f32,
    look_ty: f32,
    blink_sy: f32,
    mouth_rx: f32,
    mouth_ry: f32,
}

impl<'a> Ctx<'a> {
    fn has(&self, v: Visual) -> bool {
        self.visual == v
    }

}

// === Shape helpers ===

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 1e-6 {
        (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ex = px - (ax + dx * t);
    let ey = py - (ay + dy * t);
    sqrtf(ex * ex + ey * ey)
}

#[inline]
fn in_triangle(px: f32, py: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let d1 = (px - b.0) * (a.1 - b.1) - (a.0 - b.0) * (py - b.1);
    let d2 = (px - c.0) * (b.1 - c.1) - (b.0 - c.0) * (py - c.1);
    let d3 = (px - a.0) * (c.1 - a.1) - (c.0 - a.0) * (py - a.1);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

fn q8(v: f32) -> i32 {
    (v * 256.0) as i32
}

/// Integer alpha ramp: `a_max` at q <= q_in, 0 at q >= q_out. `k` is
/// (a_max << 32) / (q_out - q_in) computed once per shape.
#[inline(always)]
fn ramp_k(a_max: u32, q_in: i32, q_out: i32) -> u64 {
    let span = (q_out - q_in).max(1) as u64;
    ((a_max as u64) << 32) / span
}

#[inline(always)]
fn ramp_alpha(q: i32, q_in: i32, q_out: i32, k: u64) -> u32 {
    if q <= q_in {
        255
    } else if q >= q_out {
        0
    } else {
        (((q_out - q) as u64 * k) >> 32) as u32
    }
}

// === Frame animation setup ===

fn bob_affine(r: &OrbRender, v: Visual) -> Aff {
    let t = r.t;
    let origin = (120.0, 190.0);
    match v {
        Visual::Idle => {
            let e = pulse_half(t, 3400.0);
            let ty = -10.0 * e;
            Aff::translate(0.0, ty).mul(&Aff::scale_about(
                1.0 + 0.02 * e,
                1.0 - 0.02 * e,
                origin.0,
                origin.1,
            ))
        }
        Visual::Listening => {
            let e = pulse_half(t, 1800.0);
            let rot = -4.0 + 8.0 * e;
            let ty = -3.0 * e;
            Aff::rotate_about(rot, origin.0, origin.1).mul(&Aff::translate(0.0, ty))
        }
        Visual::Thinking => {
            let e = pulse_half(t, 3200.0);
            let rot = -3.0 + 6.0 * e;
            let ty = -3.0 * e;
            Aff::rotate_about(rot, origin.0, origin.1).mul(&Aff::translate(0.0, ty))
        }
        Visual::Speaking => {
            let e = pulse_half(t, 550.0);
            let ty = -6.0 * e;
            Aff::translate(0.0, ty).mul(&Aff::scale_about(
                1.0 + 0.01 * e,
                1.0 - 0.01 * e,
                origin.0,
                origin.1,
            ))
        }
        Visual::Happy | Visual::Love => {
            let p = fract(t as f32 / 750.0);
            let (ty, sx, sy) = if p < 0.40 {
                let u = ease_in_out(p / 0.40);
                (lerp(0.0, -34.0, u), lerp(1.06, 0.94, u), lerp(0.90, 1.08, u))
            } else if p < 0.70 {
                let u = ease_in_out((p - 0.40) / 0.30);
                (lerp(-34.0, 0.0, u), lerp(0.94, 1.06, u), lerp(1.08, 0.92, u))
            } else {
                let u = ease_in_out((p - 0.70) / 0.30);
                (0.0, 1.06, lerp(0.92, 0.90, u))
            };
            Aff::translate(0.0, ty).mul(&Aff::scale_about(sx, sy, origin.0, origin.1))
        }
        Visual::Surprised => {
            let u = (r.reaction_ms as f32 / 700.0).clamp(0.0, 1.0);
            let (ty, sx, sy) = if u < 0.30 {
                let w = startle_ease(u / 0.30);
                (lerp(0.0, -40.0, w), lerp(1.0, 0.92, w), lerp(1.0, 1.14, w))
            } else {
                let w = startle_ease((u - 0.30) / 0.70);
                (lerp(-40.0, 0.0, w), lerp(0.92, 1.0, w), lerp(1.14, 1.0, w))
            };
            Aff::translate(0.0, ty).mul(&Aff::scale_about(sx, sy, origin.0, origin.1))
        }
        Visual::Sleep => {
            let e = pulse_half(t, 4500.0);
            let ty = lerp(14.0, 10.0, e);
            let sx = lerp(1.03, 1.0, e);
            let sy = lerp(0.90, 0.94, e);
            Aff::translate(0.0, ty).mul(&Aff::scale_about(sx, sy, origin.0, origin.1))
        }
        Visual::Offline => Aff::identity(),
    }
}

fn make_ctx<'a>(
    r: &OrbRender,
    v: Visual,
    grad: &'a [u16; 256],
) -> Ctx<'a> {
    let offline = v == Visual::Offline;
    let theme = if offline {
        Theme::Offline
    } else if r.state == OrbState::Listening && r.active_listen {
        Theme::Green
    } else {
        Theme::Orange
    };
    let pal = make_palette(theme);
    let bob = bob_affine(r, v);
    let screen_to_svg = Aff::scale_about(INV_S, INV_S, 0.0, 0.0).mul(&Aff::translate(-OX, -OY));
    // draw_local maps local -> SVG world with forward, then SVG -> screen
    // with OX/OY and S, so forward must be the bob transform alone.
    let forward = bob;
    let to_local = bob.invert().mul(&screen_to_svg);

    let t = r.t;
    let level = r.level as f32 / 255.0;

    // Aura: animation duration and opacity depend on the visual state.
    let (aura_period, aura_amp) = match v {
        Visual::Idle => (3400.0, 0.2),
        Visual::Listening => (700.0, 0.2),
        Visual::Thinking => (1600.0, 0.2),
        Visual::Speaking => (900.0, 0.2),
        Visual::Happy | Visual::Love => (650.0, 0.2),
        Visual::Surprised => (500.0, 0.2),
        Visual::Sleep => (5000.0, 0.08),
        Visual::Offline => (0.0, 0.06),
    };
    let aura_scale = if aura_period > 0.0 {
        1.0 + 0.09 * pulse_half(t, aura_period)
    } else {
        1.0
    };
    let aura_color = pal.accent;

    // Shadow.
    let sh_e = pulse_half(t, 3400.0);
    let shadow_scale = 1.0 - 0.15 * sh_e;
    let shadow_alpha = 0.3 - 0.12 * sh_e;

    // Arms.
    let (arm_l, arm_r) = match v {
        Visual::Speaking => (0.0, 35.0 * wave(t, 600.0)),
        Visual::Happy | Visual::Love => {
            (35.0 * wave(t, 350.0), 35.0 * wave(t, 350.0))
        }
        Visual::Surprised => (-28.0, 28.0),
        _ => (0.0, 0.0),
    };
    let arm_l = if v == Visual::Happy || v == Visual::Love {
        -arm_l
    } else {
        arm_l
    };

    // Orbit path only while thinking.
    let orbit_rot = if v == Visual::Thinking {
        (t as f32 / 4000.0) * 2.0 * core::f32::consts::PI
    } else {
        0.0
    };

    // Satellite: period and opacity per state.
    let (sat_period, sat_opacity): (f32, f32) = match v {
        Visual::Listening => (6000.0, 1.0),
        Visual::Thinking => (2200.0, 1.0),
        Visual::Speaking => (5000.0, 1.0),
        Visual::Sleep => (14000.0, 0.3),
        Visual::Offline => (0.0, 0.2),
        _ => (8000.0, 1.0),
    };
    let sat_angle = if sat_period > 0.0 {
        fract(t as f32 / sat_period) * 2.0 * core::f32::consts::PI
    } else {
        0.0
    };
    let (sat_cx, sat_cy) = (
        120.0 + 100.0 * sinf(sat_angle),
        104.0 - 100.0 * cosf(sat_angle),
    );

    // Gaze and look transforms (only idle/listening use gaze).
    let gaze_x = r.gaze_x as f32 / 100.0 * 6.0;
    let gaze_y = r.gaze_y as f32 / 100.0 * 4.0;
    let (look_scale, look_ty) = match v {
        Visual::Listening | Visual::Surprised => (1.22, 0.0),
        Visual::Thinking => (1.0, -4.0),
        _ => (1.0, 0.0),
    };

    // Blink: 4.8 s cycle, 94%..97% closed, 97%..100% reopening.
    let blink_sy = if matches!(v, Visual::Idle | Visual::Thinking | Visual::Speaking) {
        let p = fract(t as f32 / 4800.0);
        if p < 0.94 {
            1.0
        } else if p < 0.97 {
            let u = ease_default((p - 0.94) / 0.03);
            lerp(1.0, 0.08, u)
        } else {
            let u = ease_default((p - 0.97) / 0.03);
            lerp(0.08, 1.0, u)
        }
    } else {
        1.0
    };

    // Mouth.
    let (mouth_rx, mouth_ry) = match v {
        Visual::Speaking => (7.0 + level * 3.2, 2.4 + level * 9.5),
        Visual::Surprised => (8.0 * 1.15, 3.0 * 1.15),
        Visual::Sleep => {
            let e = pulse_half(t, 4500.0);
            let sc = lerp(0.72, 1.05, e);
            (8.0 * sc, 3.0 * sc)
        }
        _ => (8.0, 3.0),
    };

    Ctx {
        to_local,
        forward,
        visual: v,
        pal,
        grad,
        arm_l,
        arm_r,
        aura_r: 96.0 * aura_scale,
        aura_alpha: aura_amp,
        aura_color,
        shadow_scale,
        shadow_alpha,
        orbit_rot,
        sat_cx,
        sat_cy,
        sat_opacity,
        gaze_x,
        gaze_y,
        look_scale,
        look_ty,
        blink_sy,
        mouth_rx,
        mouth_ry,
    }
}

// === Layer drawing ===

#[inline(never)]
fn draw_rings(band: &mut Band, t: u32, color: u16) {
    let cx = ORB_X as f32 + ORB_W as f32 * 0.5;
    let cy = ORB_Y as f32 + ORB_H as f32 * 0.12;
    let r0 = ORB_W as f32 * 0.26 * 0.5;
    for i in 0..3i64 {
        let elapsed = t as i64 + 6_000_000 - i * 550;
        let p = (elapsed.rem_euclid(1800)) as f32 / 1800.0;
        let e = ease_out(p);
        let r = r0 * (0.45 + (3.0 - 0.45) * e);
        let alpha = 0.55 * 0.75 * (1.0 - e);
        if alpha <= 0.004 {
            continue;
        }
        let a8 = (alpha * 255.0).min(255.0) as u8;
        let ro = r + 1.5;
        let ri = (r - 1.5).max(0.0);
        let ro2 = ro * ro;
        let ri2 = ri * ri;
        let sy0 = floor_i(cy - ro).max(band.y0);
        let sy1 = ceil_i(cy + ro).min(band.y0 + band.h - 1);
        for sy in sy0..=sy1 {
            let dy = sy as f32 - cy;
            let dy2 = dy * dy;
            if dy2 >= ro2 {
                continue;
            }
            let wo = sqrtf(ro2 - dy2);
            let wi = if dy2 < ri2 { sqrtf(ri2 - dy2) } else { 0.0 };
            if wi > 0.5 {
                band.blend_span(cx - wo, cx - wi, sy, color, a8);
                band.blend_span(cx + wi, cx + wo, sy, color, a8);
            } else {
                band.blend_span(cx - wo, cx + wo, sy, color, a8);
            }
        }
    }
}

// === Analytic quadratic shape rasterizer ===

#[derive(Clone, Copy)]
struct QuadShape {
    cx: f32,
    cy: f32,
    m00: f32,
    m01: f32,
    m10: f32,
    m11: f32,
}

impl QuadShape {
    fn circle(cx: f32, cy: f32, r: f32) -> Self {
        let k = 1.0 / r;
        Self { cx, cy, m00: k, m01: 0.0, m10: 0.0, m11: k }
    }

    fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Self {
        Self { cx, cy, m00: 1.0 / rx, m01: 0.0, m10: 0.0, m11: 1.0 / ry }
    }
}

fn shape_bbox(
    fwd: &Aff,
    bx0: f32,
    by0: f32,
    bx1: f32,
    by1: f32,
    band: &Band,
) -> Option<(i32, i32, i32, i32)> {
    let (mut minx, mut miny) = (f32::MAX, f32::MAX);
    let (mut maxx, mut maxy) = (f32::MIN, f32::MIN);
    for &(lx, ly) in &[(bx0, by0), (bx1, by0), (bx1, by1), (bx0, by1)] {
        let (wx, wy) = fwd.apply(lx, ly);
        let sx = OX + wx * S;
        let sy = OY + wy * S;
        if sx < minx { minx = sx; }
        if sx > maxx { maxx = sx; }
        if sy < miny { miny = sy; }
        if sy > maxy { maxy = sy; }
    }
    let ix0 = ((minx as i32) - 1).max(ORB_X as i32);
    let ix1 = ((maxx as i32) + 1).min(ORB_X as i32 + ORB_W as i32 - 1);
    let iy0 = ((miny as i32) - 1).max(band.y0);
    let iy1 = ((maxy as i32) + 1).min(band.y0 + band.h - 1);
    if ix0 > ix1 || iy0 > iy1 {
        None
    } else {
        Some((ix0, ix1, iy0, iy1))
    }
}

/// Fill a quadratic-form shape (ellipse/circle under any affine) with
/// analytic scanline spans and a one pixel antialiased edge.
#[inline(never)]
fn fill_quad(
    band: &mut Band,
    fwd: &Aff,
    inv: &Aff,
    shape: &QuadShape,
    bx0: f32,
    by0: f32,
    bx1: f32,
    by1: f32,
    color: u16,
    alpha: u32,
) {
    if alpha == 0 {
        return;
    }
    let Some((ix0, ix1, iy0, iy1)) = shape_bbox(fwd, bx0, by0, bx1, by1, band) else {
        return;
    };
    let count = ix1 - ix0;
    let du = shape.m00 * inv.m00 + shape.m01 * inv.m10;
    let dv = shape.m10 * inv.m00 + shape.m11 * inv.m10;
    let a = du * du + dv * dv;
    if a <= 0.0 {
        return;
    }
    let inv_2a = 0.5 / a;
    let wire = color.swap_bytes();
    let af = alpha as f32;
    let xbase = ix0 - ORB_X as i32;
    for sy in iy0..=iy1 {
        let syf = sy as f32;
        let lx = inv.m00 * ix0 as f32 + inv.m01 * syf + inv.tx;
        let ly = inv.m10 * ix0 as f32 + inv.m11 * syf + inv.ty;
        let dx = lx - shape.cx;
        let dy = ly - shape.cy;
        let u0 = shape.m00 * dx + shape.m01 * dy;
        let v0 = shape.m10 * dx + shape.m11 * dy;
        let b = 2.0 * (u0 * du + v0 * dv);
        let c0 = u0 * u0 + v0 * v0;
        let disc = b * b - 4.0 * a * (c0 - 1.0);
        if disc <= 0.0 {
            continue;
        }
        let sq = sqrtf(disc);
        let t0 = (-b - sq) * inv_2a;
        let t1 = (-b + sq) * inv_2a;
        let lo = ceil_i(t0 - 0.5).max(0);
        let hi = floor_i(t1 + 0.5).min(count);
        if lo > hi {
            continue;
        }
        let fa = ceil_i(t0 + 0.5).max(0);
        let fb = floor_i(t1 - 0.5).min(count);
        let row = (sy - band.y0) as usize * ORB_W + xbase as usize;
        let mut ready = false;
        if fa <= fb {
            if alpha >= 255 {
                band.fill_row(sy, ix0 + fa, ix0 + fb, wire);
            } else {
                band.blend_row_native(sy, ix0 + fa, ix0 + fb, color, alpha);
            }
            ready = true;
        }
        let mut edge = |i: i32| {
            if i < lo || i > hi || (ready && i >= fa && i <= fb) {
                return;
            }
            let t = i as f32;
            let f = a * t * t + b * t + c0;
            let mut cov = 0.5 + (1.0 - f) / sq;
            if cov <= 0.0 {
                return;
            }
            if cov > 1.0 {
                cov = 1.0;
            }
            let a8 = (af * cov) as u32;
            if a8 == 0 {
                return;
            }
            let px = unsafe { band.buf.get_unchecked_mut(row + i as usize) };
            if a8 >= 255 {
                *px = wire;
            } else {
                let bg = (*px).swap_bytes();
                *px = blend565(color, bg, a8).swap_bytes();
            }
        };
        if ready {
            for i in lo..fa {
                edge(i);
            }
            for i in (fb + 1)..=hi {
                edge(i);
            }
        } else {
            for i in lo..=hi {
                edge(i);
            }
        }
    }
}

fn stamp_disc(
    band: &mut Band,
    fwd: &Aff,
    inv: &Aff,
    cx: f32,
    cy: f32,
    r: f32,
    color: u16,
) {
    let shape = QuadShape::circle(cx, cy, r);
    fill_quad(band, fwd, inv, &shape, cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0, color, 255);
}

#[inline(never)]
fn draw_shadow(band: &mut Band, ctx: &Ctx) {
    let rx = 70.0 * ctx.shadow_scale * S;
    let ry = 9.0 * ctx.shadow_scale * S;
    let cx = OX + 120.0 * S;
    let cy = OY + 206.0 * S;
    let a = (ctx.shadow_alpha * 255.0) as u32;
    if a == 0 || ry <= 0.0 {
        return;
    }
    let keep = 255 - a;
    let sy0 = floor_i(cy - ry).max(band.y0);
    let sy1 = ceil_i(cy + ry).min(band.y0 + band.h - 1);
    for sy in sy0..=sy1 {
        let dy = (sy as f32 - cy) / ry;
        let rem = 1.0 - dy * dy;
        if rem <= 0.0 {
            continue;
        }
        let half = rx * sqrtf(rem);
        let xa = ceil_i(cx - half);
        let xb = floor_i(cx + half);
        band.darken_row(sy, xa, xb, keep);
    }
}

#[inline(never)]
fn draw_aura(band: &mut Band, ctx: &Ctx) {
    let (wx, wy) = ctx.forward.apply(120.0, 104.0);
    let cx = OX + wx * S;
    let cy = OY + wy * S;
    let scale = sqrtf(ctx.forward.m00 * ctx.forward.m00 + ctx.forward.m10 * ctx.forward.m10);
    let r = ctx.aura_r * S * scale;
    let a = (ctx.aura_alpha * 255.0 + 0.5) as u32;
    if a == 0 {
        return;
    }
    let wire = blend565(ctx.aura_color, c565(C_BG), a.min(255)).swap_bytes();
    let r2 = r * r;
    let sy0 = floor_i(cy - r).max(band.y0);
    let sy1 = ceil_i(cy + r).min(band.y0 + band.h - 1);
    for sy in sy0..=sy1 {
        let dy = sy as f32 - cy;
        let rem = r2 - dy * dy;
        if rem <= 0.0 {
            continue;
        }
        let half = sqrtf(rem);
        let xa = ceil_i(cx - half);
        let xb = floor_i(cx + half);
        band.fill_row(sy, xa, xb, wire);
    }
}

#[inline(never)]
fn draw_orbit_path(band: &mut Band, ctx: &Ctx) {
    if !ctx.has(Visual::Thinking) {
        return;
    }
    let color = ctx.pal.accent;
    let rot = ctx.orbit_rot;
    let (wx, wy) = ctx.forward.apply(120.0, 104.0);
    let cx = OX + wx * S;
    let cy = OY + wy * S;
    let scale = sqrtf(ctx.forward.m00 * ctx.forward.m00 + ctx.forward.m10 * ctx.forward.m10);
    let radius = 100.0 * S * scale;
    // 3 unit dashes every 13 units around the circle, sampled into short
    // stamps instead of evaluating atan2 per pixel.
    let arc_to_rad = 1.0 / 100.0;
    let dashes = 49;
    let samples = 6;
    for k in 0..dashes {
        let start = k as f32 * 13.0;
        for j in 0..samples {
            let arc = start + 3.0 * (j as f32 + 0.5) / samples as f32;
            let ang = rot + arc * arc_to_rad;
            let sx = cx + radius * cosf(ang);
            let sy = cy + radius * sinf(ang);
            let x0 = floorf(sx) as i32;
            let y0 = floorf(sy) as i32;
            band.blend_px(x0, y0, color, 72);
            band.blend_px(x0 + 1, y0, color, 72);
            band.blend_px(x0, y0 + 1, color, 72);
            band.blend_px(x0 + 1, y0 + 1, color, 72);
        }
    }
}

#[inline(never)]
fn draw_arm(band: &mut Band, ctx: &Ctx, is_left: bool) {
    let (origin, center, angle) = if is_left {
        ((60.0, 104.0), (30.0, 114.0), ctx.arm_l)
    } else {
        ((180.0, 104.0), (210.0, 114.0), ctx.arm_r)
    };
    let rot = Aff::rotate_about(angle, origin.0, origin.1);
    let fwd = ctx.forward.mul(&rot);
    let inv = Aff::rotate_about(-angle, origin.0, origin.1).mul(&ctx.to_local);
    let outer = QuadShape::circle(center.0, center.1, 16.0);
    fill_quad(band, &fwd, &inv, &outer, center.0 - 17.5, center.1 - 17.5, center.0 + 17.5, center.1 + 17.5, ctx.pal.body_dark, 255);
    let inner = QuadShape::circle(center.0, center.1, 14.0);
    fill_quad(band, &fwd, &inv, &inner, center.0 - 17.5, center.1 - 17.5, center.0 + 17.5, center.1 + 17.5, ctx.pal.body, 255);
}

#[inline(never)]
fn draw_body(band: &mut Band, ctx: &Ctx) {
    let r = BODY_R;
    let r2 = r * r;
    let edge_k = 1.0 / (r * S);
    let r_in = r * sqrtf(1.0 - edge_k);
    let r_out = r * sqrtf(1.0 + edge_k);
    let r_in2 = r_in * r_in;
    let r_out2 = r_out * r_out;
    let inv_r2 = 1.0 / r2;
    let cov_k = r * 0.5 * S;
    let grad_mul = 255.0 / (GRAD_R * GRAD_R);

    let (mut minx, mut miny) = (f32::MAX, f32::MAX);
    let (mut maxx, mut maxy) = (f32::MIN, f32::MIN);
    for &(lx, ly) in &[
        (BODY_CX - r - 1.0, BODY_CY - r - 1.0),
        (BODY_CX + r + 1.0, BODY_CY - r - 1.0),
        (BODY_CX + r + 1.0, BODY_CY + r + 1.0),
        (BODY_CX - r - 1.0, BODY_CY + r + 1.0),
    ] {
        let (wx, wy) = ctx.forward.apply(lx, ly);
        let sx = OX + wx * S;
        let sy = OY + wy * S;
        if sx < minx { minx = sx; }
        if sx > maxx { maxx = sx; }
        if sy < miny { miny = sy; }
        if sy > maxy { maxy = sy; }
    }
    let ix0 = floor_i(minx).max(ORB_X as i32);
    let ix1 = ceil_i(maxx).min(ORB_X as i32 + ORB_W as i32 - 1);
    let iy0 = floor_i(miny).max(band.y0);
    let iy1 = ceil_i(maxy).min(band.y0 + band.h - 1);
    if ix0 > ix1 || iy0 > iy1 {
        return;
    }
    let tl = &ctx.to_local;
    let stx = tl.m00;
    let sty = tl.m10;
    let a = stx * stx + sty * sty;
    let inv_2a = 0.5 / a;
    let step_x_q = q8(stx);
    let step_y_q = q8(sty);
    let grad_cx_q = q8(GRAD_CX);
    let grad_cy_q = q8(GRAD_CY);
    let width = ix1 - ix0;
    let xbase = ix0 - ORB_X as i32;
    let sx_sq = step_x_q * step_x_q;
    let sy_sq = step_y_q * step_y_q;
    let step_d = 2 * (sx_sq + sy_sq);
    let step_h = sx_sq + sy_sq;
    let grad_ptr = ctx.grad.as_ptr();

    for sy in iy0..=iy1 {
        let syf = sy as f32;
        let lx0 = tl.m00 * ix0 as f32 + tl.m01 * syf + tl.tx;
        let ly0 = tl.m10 * ix0 as f32 + tl.m11 * syf + tl.ty;
        let dx0 = lx0 - BODY_CX;
        let dy0 = ly0 - BODY_CY;
        let b = 2.0 * (dx0 * stx + dy0 * sty);
        let c = dx0 * dx0 + dy0 * dy0;
        let disc_out = b * b - 4.0 * a * (c - r_out2);
        if disc_out <= 0.0 {
            continue;
        }
        let sd = sqrtf(disc_out);
        let t0 = (-b - sd) * inv_2a;
        let t1 = (-b + sd) * inv_2a;
        let col0 = ceil_i(t0).max(0);
        let col1 = floor_i(t1).min(width);
        if col0 > col1 {
            continue;
        }
        let (in0, in1) = {
            let disc_in = b * b - 4.0 * a * (c - r_in2);
            if disc_in > 0.0 {
                let sdi = sqrtf(disc_in);
                let u0 = ceil_i((-b - sdi) * inv_2a).max(0);
                let u1 = floor_i((-b + sdi) * inv_2a).min(width);
                (u0, u1)
            } else {
                (1, 0)
            }
        };
        let row = (sy - band.y0) as usize * ORB_W;
        let i0 = in0.max(col0);
        let i1 = in1.min(col1);
        if i0 <= i1 {
            let lx = lx0 + stx * i0 as f32;
            let ly = ly0 + sty * i0 as f32;
            let gx = q8(lx) - grad_cx_q;
            let gy = q8(ly) - grad_cy_q;
            let mut gq = gx * gx + gy * gy;
            let mut dlin = 2 * (gx * step_x_q + gy * step_y_q);
            let mut p = unsafe { band.buf.as_mut_ptr().add(row + (xbase + i0) as usize) };
            let end = unsafe { p.add((i1 - i0 + 1) as usize) };
            unsafe {
                while p < end {
                    gq += dlin + step_h;
                    dlin += step_d;
                    let idx = (((gq as u32 >> 12) * 925) >> 20) as usize;
                    *p = *grad_ptr.add(idx);
                    p = p.add(1);
                }
            }
        }
        let mut col = col0;
        while col <= col1 {
            if col >= i0 && col <= i1 {
                col = i1 + 1;
                continue;
            }
            let t = col as f32;
            let lx = lx0 + stx * t;
            let ly = ly0 + sty * t;
            let dx = lx - BODY_CX;
            let dy = ly - BODY_CY;
            let q = dx * dx + dy * dy;
            let cov = (1.0 - q * inv_r2) * cov_k + 0.5;
            if cov > 0.0 {
                let gx = lx - GRAD_CX;
                let gy = ly - GRAD_CY;
                let mut idx = ((gx * gx + gy * gy) * grad_mul) as usize;
                if idx > 255 {
                    idx = 255;
                }
                let color = unsafe { (*ctx.grad.get_unchecked(idx)).swap_bytes() };
                let a = if cov >= 1.0 { 255 } else { (cov * 255.0) as u32 };
                if a > 0 {
                    let i = row + (xbase + col) as usize;
                    if a >= 255 {
                        band.buf[i] = color.swap_bytes();
                    } else {
                        let bg = band.buf[i].swap_bytes();
                        band.buf[i] = blend565(color, bg, a).swap_bytes();
                    }
                }
            }
            col += 1;
        }
    }
}

#[inline(never)]
fn draw_shine(band: &mut Band, ctx: &Ctx) {
    const COS35: f32 = 0.8191520;
    const SIN35: f32 = 0.5735764;
    let shape = QuadShape {
        cx: 84.0,
        cy: 56.0,
        m00: COS35 / 22.0,
        m01: -SIN35 / 22.0,
        m10: SIN35 / 11.0,
        m11: COS35 / 11.0,
    };
    fill_quad(band, &ctx.forward, &ctx.to_local, &shape, 63.5, 38.5, 104.5, 73.5, ctx.pal.white, 102);
}

#[inline(never)]
fn draw_cheeks(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.blush;
    for cx in [70.0f32, 170.0f32] {
        let shape = QuadShape::ellipse(cx, 100.0, 13.0, 8.0);
        fill_quad(band, &ctx.forward, &ctx.to_local, &shape, cx - 14.5, 91.0, cx + 14.5, 109.0, color, 107);
    }
}

const SMILE_PTS: [(f32, f32); 13] = [
    (108.0, 104.0), (110.0, 105.83), (112.0, 107.33), (114.0, 108.5),
    (116.0, 109.33), (118.0, 109.83), (120.0, 110.0), (122.0, 109.83),
    (124.0, 109.33), (126.0, 108.5), (128.0, 107.33), (130.0, 105.83),
    (132.0, 104.0),
];
const FLAT_PTS: [(f32, f32); 9] = [
    (112.0, 108.0), (114.0, 108.88), (116.0, 109.5), (118.0, 109.88),
    (120.0, 110.0), (122.0, 109.88), (124.0, 109.5), (126.0, 108.88),
    (128.0, 108.0),
];
const LID_PTS: [(f32, f32); 13] = [
    (80.0, 74.0), (81.67, 75.53), (83.33, 76.78), (85.0, 77.75),
    (86.67, 78.44), (88.33, 78.86), (90.0, 79.0), (91.67, 78.86),
    (93.33, 78.44), (95.0, 77.75), (96.67, 76.78), (98.33, 75.53),
    (100.0, 74.0),
];

#[inline(never)]
fn draw_eye_pill(
    band: &mut Band,
    fwd: &Aff,
    inv: &Aff,
    eye_cx: f32,
    color: u16,
) {
    let (bx0, by0, bx1, by1) = (eye_cx - 9.5, 61.0, eye_cx + 9.5, 91.0);
    let Some((ix0, ix1, iy0, iy1)) = shape_bbox(fwd, bx0, by0, bx1, by1, band) else {
        return;
    };
    let cx_q = q8(eye_cx);
    let cy_q = q8(76.0);
    let half_q = q8(6.0);
    let r_in = q8(7.6);
    let r_out = q8(8.4);
    let q_in = r_in * r_in;
    let q_out = r_out * r_out;
    let k = ramp_k(255, q_in, q_out);
    let step_x = q8(inv.m00);
    let step_y = q8(inv.m10);
    let count = ix1 - ix0;
    let xbase = ix0 - ORB_X as i32;
    let wire = color.swap_bytes();
    for sy in iy0..=iy1 {
        let syf = sy as f32;
        let mut lx = q8(inv.m00 * ix0 as f32 + inv.m01 * syf + inv.tx);
        let mut ly = q8(inv.m10 * ix0 as f32 + inv.m11 * syf + inv.ty);
        let row = (sy - band.y0) as usize * ORB_W + xbase as usize;
        for i in 0..=count {
            let dx = lx - cx_q;
            let dy = ly - cy_q;
            let ad = dy.abs() - half_q;
            let qy = if ad > 0 { ad } else { 0 };
            let q = dx * dx + qy * qy;
            if q < q_out {
                let alpha = if q <= q_in { 255 } else { ramp_alpha(q, q_in, q_out, k) };
                if alpha > 0 {
                    let px = unsafe { band.buf.get_unchecked_mut(row + i as usize) };
                    if alpha >= 255 {
                        *px = wire;
                    } else {
                        let bg = (*px).swap_bytes();
                        *px = blend565(color, bg, alpha).swap_bytes();
                    }
                }
            }
            lx += step_x;
            ly += step_y;
        }
    }
}

#[inline(never)]
fn draw_eyes(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.ink;
    let inv_look = 1.0 / ctx.look_scale;
    let inv_blink = 1.0 / ctx.blink_sy;
    let ax = inv_look;
    let bx = 120.0 + (-ctx.gaze_x - 120.0) * inv_look;
    let ay = inv_blink * inv_look;
    let by = inv_blink * (76.0 + (-ctx.gaze_y - 76.0) * inv_look - ctx.look_ty)
        + 76.0 * (1.0 - inv_blink);
    let e = Aff {
        m00: ax,
        m01: 0.0,
        m10: 0.0,
        m11: ay,
        tx: bx,
        ty: by,
    };
    let to_eye = e.mul(&ctx.to_local);
    let eye_inv = e.invert();
    let eye_to_world = ctx.forward.mul(&eye_inv);

    let kind: u8 = match ctx.visual {
        Visual::Happy | Visual::Love => 1,
        Visual::Sleep | Visual::Offline => 2,
        _ => 0,
    };
    if kind == 0 {
        draw_eye_pill(band, &eye_to_world, &to_eye, 88.0, color);
        draw_eye_pill(band, &eye_to_world, &to_eye, 152.0, color);
    } else if kind == 1 {
        for side in 0..2 {
            let base = if side == 0 { 0.0 } else { 160.0 };
            let pts = if side == 0 {
                [(80.0, 62.0), (100.0, 76.0), (80.0, 90.0)]
            } else {
                [(160.0, 62.0), (140.0, 76.0), (160.0, 90.0)]
            };
            for seg in 0..2 {
                let (x0, y0) = pts[seg];
                let (x1, y1) = pts[seg + 1];
                let len = sqrtf((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0));
                let steps = ceil_i(len / 2.0);
                for i in 0..=steps {
                    let t = i as f32 / steps.max(1) as f32;
                    let x = x0 + (x1 - x0) * t;
                    let y = y0 + (y1 - y0) * t;
                    stamp_disc(band, &eye_to_world, &to_eye, x, y, 4.0, color);
                }
            }
            let _ = base;
        }
    } else {
        for side in 0..2 {
            for &(px, py) in LID_PTS.iter() {
                let x = if side == 0 { px } else { 240.0 - px };
                stamp_disc(band, &eye_to_world, &to_eye, x, py, 4.0, color);
            }
        }
    }
}

#[inline(never)]
fn draw_mouth(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.ink;
    match ctx.visual {
        Visual::Idle | Visual::Listening | Visual::Happy | Visual::Love => {
            for &(x, y) in SMILE_PTS.iter() {
                stamp_disc(band, &ctx.forward, &ctx.to_local, x, y, 2.5, color);
            }
        }
        Visual::Thinking | Visual::Offline => {
            for &(x, y) in FLAT_PTS.iter() {
                stamp_disc(band, &ctx.forward, &ctx.to_local, x, y, 2.0, color);
            }
        }
        Visual::Speaking | Visual::Surprised | Visual::Sleep => {
            let rx = ctx.mouth_rx;
            let ry = ctx.mouth_ry;
            let shape = QuadShape::ellipse(120.0, 108.0, rx, ry);
            let m = rx.max(ry) + 1.5;
            fill_quad(band, &ctx.forward, &ctx.to_local, &shape, 120.0 - m, 108.0 - m, 120.0 + m, 108.0 + m, color, 255);
        }
    }
}

#[inline(never)]
fn draw_satellite(band: &mut Band, ctx: &Ctx) {
    let cx_q = q8(ctx.sat_cx);
    let cy_q = q8(ctx.sat_cy);
    let bg_deep = ctx.pal.bg_deep;
    let accent = ctx.pal.accent;
    let op = ctx.sat_opacity;
    let op_a = (op * 255.0 + 0.5) as u32;
    let r_outer = 8.5f32;
    let r_inner = 5.5f32;
    let glow_r = r_outer + 4.5;
    let r_in_q = q8(r_inner);
    let r_in2_q = r_in_q * r_in_q;
    let r_out_q = q8(r_outer);
    let r_out2_q = r_out_q * r_out_q;
    let r_low = q8(r_outer - 0.4);
    let r_high = q8(r_outer + 0.4);
    let r_low2 = r_low * r_low;
    let r_high2 = r_high * r_high;
    let k_ring = ramp_k(op_a.max(1), r_low2, r_high2);
    let glow_q = q8(glow_r);
    let glow2_q = glow_q * glow_q;
    let glow_max = ((0.4 * op * 255.0) as u32).min(255);
    let k_glow = (((glow_max as u64) << 32) / ((glow2_q - r_out2_q).max(1) as u64)) as u64;
    let Some((ix0, ix1, iy0, iy1)) = shape_bbox(
        &ctx.forward,
        ctx.sat_cx - glow_r,
        ctx.sat_cy - glow_r,
        ctx.sat_cx + glow_r,
        ctx.sat_cy + glow_r,
        band,
    ) else {
        return;
    };
    let step_x = q8(ctx.to_local.m00);
    let step_y = q8(ctx.to_local.m10);
    let count = ix1 - ix0;
    let xbase = ix0 - ORB_X as i32;
    for sy in iy0..=iy1 {
        let syf = sy as f32;
        let mut lx = q8(ctx.to_local.m00 * ix0 as f32 + ctx.to_local.m01 * syf + ctx.to_local.tx);
        let mut ly = q8(ctx.to_local.m10 * ix0 as f32 + ctx.to_local.m11 * syf + ctx.to_local.ty);
        let row = (sy - band.y0) as usize * ORB_W + xbase as usize;
        for i in 0..=count {
            let ex = lx - cx_q;
            let ey = ly - cy_q;
            let q = ex * ex + ey * ey;
            if q < glow2_q {
                let (color, alpha) = if q <= r_out2_q {
                    if q <= r_in2_q {
                        (bg_deep, op_a)
                    } else if q <= r_low2 {
                        (accent, op_a)
                    } else if q >= r_high2 {
                        (accent, 0)
                    } else {
                        (accent, (((r_high2 - q) as u64 * k_ring) >> 32) as u32)
                    }
                } else {
                    (accent, (((glow2_q - q) as u64 * k_glow) >> 32) as u32)
                };
                if alpha > 0 {
                    let px = unsafe { band.buf.get_unchecked_mut(row + i as usize) };
                    if alpha >= 255 {
                        *px = color.swap_bytes();
                    } else {
                        let bg = (*px).swap_bytes();
                        *px = blend565(color, bg, alpha).swap_bytes();
                    }
                }
            }
            lx += step_x;
            ly += step_y;
        }
    }
}

// === FX layer (Zzz, sparks, hearts) ===

fn float_anim(t: u32, dur_ms: i64, delay_ms: i64) -> (f32, f32, f32, f32) {
    // Returns (tx, ty, scale, opacity) in screen pixels.
    let elapsed = t as i64 + 12_000_000 - delay_ms;
    let p = (elapsed.rem_euclid(dur_ms)) as f32 / dur_ms as f32;
    let e = ease_out(p);
    let tx = 0.06 * ORB_W as f32 * e;
    let ty = -0.5 * ORB_H as f32 * e;
    let scale = 0.8 + 0.4 * e;
    let opacity = if p < 0.15 {
        p / 0.15
    } else {
        (1.0 - p) / 0.85
    };
    (tx, ty, scale, opacity.clamp(0.0, 1.0))
}

fn draw_fx_item<F>(band: &mut Band, cx: f32, cy: f32, hx: f32, hy: f32, rot: f32, scale: f32, opacity: f32, color: u16, mut shape: F)
where
    F: FnMut(f32, f32, f32) -> f32, // (normalized x, normalized y, pixel size) -> signed dist px
{
    if opacity <= 0.01 {
        return;
    }
    let c = cosf(rot);
    let s = sinf(rot);
    let reach = hx.max(hy) * scale + 3.0;
    let mut minx = f32::MAX;
    let mut maxx = f32::MIN;
    let mut miny = f32::MAX;
    let mut maxy = f32::MIN;
    for &(ox, oy) in &[(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)] {
        let px = cx + scale * (c * ox - s * oy);
        let py = cy + scale * (s * ox + c * oy);
        if px < minx {
            minx = px;
        }
        if px > maxx {
            maxx = px;
        }
        if py < miny {
            miny = py;
        }
        if py > maxy {
            maxy = py;
        }
    }
    let ix0 = (floorf(minx - 1.0) as i32).max(ORB_X as i32);
    let ix1 = (ceilf(maxx + 1.0) as i32).min(ORB_X as i32 + ORB_W as i32 - 1);
    let iy0 = (floorf(miny - 1.0) as i32).max(band.y0);
    let iy1 = (ceilf(maxy + 1.0) as i32).min(band.y0 + band.h - 1);
    if ix0 > ix1 || iy0 > iy1 {
        return;
    }
    let _ = reach;
    for sy in iy0..=iy1 {
        for sx in ix0..=ix1 {
            let dx = sx as f32 - cx;
            let dy = sy as f32 - cy;
            // Inverse rotate and scale into item pixel coordinates.
            let px = (c * dx + s * dy) / scale;
            let py = (-s * dx + c * dy) / scale;
            let d = shape(px / hx, py / hy, hx.min(hy) * scale);
            let cov = (0.5 - d).clamp(0.0, 1.0) * opacity;
            if cov > 0.004 {
                band.blend(sx, sy, color, cov);
            }
        }
    }
}

fn heart_sdf(x: f32, y: f32, px: f32) -> f32 {
    let c1 = {
        let dx = x + 0.35;
        let dy = y + 0.22;
        sqrtf(dx * dx + dy * dy) - 0.42
    };
    let c2 = {
        let dx = x - 0.35;
        let dy = y + 0.22;
        sqrtf(dx * dx + dy * dy) - 0.42
    };
    let a = (-0.66f32, 0.02f32);
    let b = (0.66f32, 0.02f32);
    let c = (0.0f32, 0.92f32);
    let inside = in_triangle(x, y, a, b, c);
    let edge = sd_segment(x, y, a.0, a.1, b.0, b.1)
        .min(sd_segment(x, y, b.0, b.1, c.0, c.1))
        .min(sd_segment(x, y, c.0, c.1, a.0, a.1));
    let tri = if inside { -edge } else { edge };
    let d_n = c1.min(c2).min(tri);
    d_n * px
}

const SPARK_PTS: [(f32, f32); 8] = [
    (0.0, -1.0),
    (0.24, -0.35),
    (1.0, 0.0),
    (0.24, 0.35),
    (0.0, 1.0),
    (-0.24, 0.35),
    (-1.0, 0.0),
    (-0.24, -0.35),
];

fn spark_sdf(x: f32, y: f32, px: f32) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    for i in 0..8 {
        let a = SPARK_PTS[i];
        let b = SPARK_PTS[(i + 1) % 8];
        let seg = sd_segment(x, y, a.0, a.1, b.0, b.1);
        if seg < d {
            d = seg;
        }
        if (a.1 > y) != (b.1 > y) {
            let xint = (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0;
            if x < xint {
                inside = !inside;
            }
        }
    }
    (if inside { -d } else { d }) * px
}

fn z_sdf(px: f32, py: f32, _px: f32) -> f32 {
    // Local pixel coordinates in a 12x16 box centered on the origin.
    let d1 = sd_segment(px, py, -4.2, -5.2, 4.2, -5.2);
    let d2 = sd_segment(px, py, 4.2, -5.2, -4.2, 5.2);
    let d3 = sd_segment(px, py, -4.2, 5.2, 4.2, 5.2);
    d1.min(d2).min(d3) - 1.5
}

fn draw_fx(band: &mut Band, ctx: &Ctx, t: u32) {
    const SLOTS: [(f32, f32); 3] = [(0.26, 0.09), (0.50, 0.03), (0.74, 0.09)];
    const Z_SLOTS: [(f32, f32); 3] = [(0.60, 0.42), (0.68, 0.32), (0.76, 0.22)];
    let (dur, color, z) = match ctx.visual {
        Visual::Happy => (1800i64, ctx.pal.spark, false),
        Visual::Love => (2200i64, ctx.pal.coral, false),
        Visual::Sleep => (3600i64, ctx.pal.amber, true),
        _ => return,
    };
    for i in 0..3i64 {
        let (tx, ty, scale, opacity) = float_anim(t, dur, i * 550);
        if opacity <= 0.02 {
            continue;
        }
        let (left, top) = if z { Z_SLOTS[i as usize] } else { SLOTS[i as usize] };
        let size = if z { 16.0 } else { 14.0 };
        let ax = ORB_X as f32 + left * ORB_W as f32;
        let ay = ORB_Y as f32 + top * ORB_H as f32;
        let cx = ax + size * 0.5 + tx;
        let cy = ay + size * 0.5 + ty;
        let rot = 12.0 * core::f32::consts::PI / 180.0 * (ty / (-0.5 * ORB_H as f32)).clamp(0.0, 1.0);
        if z {
            let hx = 6.0;
            let hy = 8.0;
            let half = 7.0;
            draw_fx_item(band, cx, cy, hx, hy, rot, scale, opacity, color, |nx, ny, sz| {
                let _ = sz;
                // Convert normalized coords back to the 12x16 pixel box.
                z_sdf(nx * hx, ny * hy, half)
            });
        } else {
            let half = 7.0;
            let f = if ctx.visual == Visual::Love {
                heart_sdf as fn(f32, f32, f32) -> f32
            } else {
                spark_sdf as fn(f32, f32, f32) -> f32
            };
            draw_fx_item(band, cx, cy, half, half, rot, scale, opacity, color, |nx, ny, sz| {
                f(nx, ny, sz)
            });
        }
    }
}

// === Band entry point ===

fn render_band(buf: &mut [u16], ctx: &Ctx, t: u32, y0: i32, h: i32) {
    let n = ORB_W * h as usize;
    buf[..n].fill(c565(C_BG).swap_bytes());
    let mut band = Band { buf, y0, h };

    draw_aura(&mut band, ctx);
    draw_shadow(&mut band, ctx);
    if ctx.visual == Visual::Listening {
        draw_rings(&mut band, t, ctx.pal.accent);
    }
    draw_orbit_path(&mut band, ctx);
    draw_arm(&mut band, ctx, true);
    draw_arm(&mut band, ctx, false);
    draw_body(&mut band, ctx);
    draw_shine(&mut band, ctx);
    draw_cheeks(&mut band, ctx);
    draw_eyes(&mut band, ctx);
    draw_mouth(&mut band, ctx);
    draw_satellite(&mut band, ctx);
    draw_fx(&mut band, ctx, t);
}

/// Render the full orb band by band and stream each band to the panel.
pub fn render_to_display(display: &mut Co5300Display, band_buf: &mut [u16], r: &OrbRender) {
    let visual = Visual::from_render(r);
    let offline = visual == Visual::Offline;
    let theme = if offline {
        Theme::Offline
    } else if r.state == OrbState::Listening && r.active_listen {
        Theme::Green
    } else {
        Theme::Orange
    };
    let pal = make_palette(theme);
    let grad = build_body_lut(&pal);
    let ctx = make_ctx(r, visual, &grad);
    let bands = (ORB_H + BAND_H - 1) / BAND_H;
    for band in 0..bands {
        let y_off = band * BAND_H;
        let h = (ORB_H - y_off).min(BAND_H);
        let n = ORB_W * h;
        let slice = &mut band_buf[..n];
        render_band(slice, &ctx, r.t, (ORB_Y as usize + y_off) as i32, h as i32);
        display.set_addr_window(ORB_X, ORB_Y + y_off as u16, ORB_W as u16, h as u16);
        display.bus_mut().begin_pixels();
        let bytes = unsafe { core::slice::from_raw_parts(slice.as_ptr() as *const u8, n * 2) };
        display.bus_mut().write_wire_bytes(bytes);
        display.bus_mut().end_pixels();
    }
}
