// Animated Orbis orb renderer, a direct port of the web SVG character
// (web/js/orb.js and web/css/app.css): same shapes, palette, transforms and
// keyframe timings. Each band is rendered straight to wire-order RGB565 and
// streamed to the panel, so no full frame buffer is needed.
//
// The renderer works in SVG coordinates. Each screen pixel is mapped through
// the inverse of the active CSS transform chain into SVG space, where shapes
// are evaluated with signed distances for smooth edges.

use crate::drivers::co5300::Co5300Display;
use libm::{atan2f, ceilf, cosf, floorf, sinf, sqrtf};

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
}

// Orb region on the 410x502 panel.
pub const ORB_X: u16 = 54;
pub const ORB_Y: u16 = 48;
pub const ORB_W: usize = 302;
pub const ORB_H: usize = 300;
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
const C_INK: (u8, u8, u8) = (0x1a, 0x0c, 0x06);
const C_BLUSH: (u8, u8, u8) = (0xff, 0x4d, 0x2e);
const C_WHITE: (u8, u8, u8) = (0xff, 0xff, 0xff);
const C_GRAD0: (u8, u8, u8) = (0xff, 0xb7, 0x85);
const C_GRAD1: (u8, u8, u8) = (0xff, 0x7a, 0x2f);
const C_GRAD2: (u8, u8, u8) = (0xa8, 0x47, 0x0f);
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
        if r.sleeping && r.state == OrbState::Idle {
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
}

fn filter_offline(c: (u8, u8, u8)) -> (u8, u8, u8) {
    let r = c.0 as f32;
    let g = c.1 as f32;
    let b = c.2 as f32;
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let f = |v: f32| -> u8 { ((v + (lum - v) * 0.55) * 0.72).clamp(0.0, 255.0) as u8 };
    (f(r), f(g), f(b))
}

fn make_palette(offline: bool) -> Palette {
    let t = |c: (u8, u8, u8)| -> u16 {
        c565(if offline { filter_offline(c) } else { c })
    };
    Palette {
        bg_deep: t(C_BG_DEEP),
        body: t(C_BODY),
        body_dark: t(C_BODY_DARK),
        accent: t(C_ACCENT),
        ink: t(C_INK),
        blush: t(C_BLUSH),
        white: t(C_WHITE),
        amber: t(C_AMBER),
        coral: t(C_CORAL),
        spark: t(C_SPARK),
    }
}

fn build_body_lut(offline: bool) -> [u16; 256] {
    let mut lut = [0u16; 256];
    let qmax = GRAD_R * GRAD_R;
    for i in 0..256 {
        let t = sqrtf(i as f32 / 255.0);
        let (a, b, u) = if t < 0.55 {
            (C_GRAD0, C_GRAD1, t / 0.55)
        } else {
            (C_GRAD1, C_GRAD2, (t - 0.55) / 0.45)
        };
        let mut c = (
            (a.0 as f32 + (b.0 as f32 - a.0 as f32) * u) as u8,
            (a.1 as f32 + (b.1 as f32 - a.1 as f32) * u) as u8,
            (a.2 as f32 + (b.2 as f32 - a.2 as f32) * u) as u8,
        );
        if offline {
            c = filter_offline(c);
        }
        lut[i] = c565(c);
    }
    let _ = qmax;
    lut
}

// === Band target ===

struct Band<'a> {
    buf: &'a mut [u16],
    y0: i32,
    h: i32,
}

impl<'a> Band<'a> {
    #[inline]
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
    fn blend_span(&mut self, sx0: f32, sx1: f32, sy: i32, color: u16, alpha: u8) {
        let y = sy - self.y0;
        if y < 0 || y >= self.h || alpha == 0 {
            return;
        }
        let x0 = ((ceilf(sx0) as i32) - ORB_X as i32).max(0);
        let x1 = ((floorf(sx1) as i32) - ORB_X as i32).min(ORB_W as i32 - 1);
        if x1 < x0 {
            return;
        }
        let row = (y as usize) * ORB_W;
        let a = alpha as u32;
        for x in x0..=x1 {
            let i = row + x as usize;
            let bg = self.buf[i].swap_bytes();
            self.buf[i] = blend565(color, bg, a).swap_bytes();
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
    sat_rot: f32,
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

    fn blink_enabled(&self) -> bool {
        matches!(self.visual, Visual::Idle | Visual::Thinking | Visual::Speaking)
    }
}

/// Draw a shape given in bob-local SVG coordinates. `bx0..by1` is a local
/// bounding box that is projected to screen space to limit the pixel loop.
/// The closure receives local coordinates and returns (color, coverage).
fn draw_local<F>(band: &mut Band, ctx: &Ctx, bx0: f32, by0: f32, bx1: f32, by1: f32, mut f: F)
where
    F: FnMut(f32, f32) -> Option<(u16, f32)>,
{
    let (mut minx, mut miny) = (f32::MAX, f32::MAX);
    let (mut maxx, mut maxy) = (f32::MIN, f32::MIN);
    let corners = [(bx0, by0), (bx1, by0), (bx1, by1), (bx0, by1)];
    for &(lx, ly) in &corners {
        let (wx, wy) = ctx.forward.apply(lx, ly);
        let sx = OX + wx * S;
        let sy = OY + wy * S;
        if sx < minx {
            minx = sx;
        }
        if sx > maxx {
            maxx = sx;
        }
        if sy < miny {
            miny = sy;
        }
        if sy > maxy {
            maxy = sy;
        }
    }
    let ix0 = (floorf(minx) as i32).max(ORB_X as i32);
    let ix1 = (ceilf(maxx) as i32).min(ORB_X as i32 + ORB_W as i32 - 1);
    let iy0 = (floorf(miny) as i32).max(band.y0);
    let iy1 = (ceilf(maxy) as i32).min(band.y0 + band.h - 1);
    if ix0 > ix1 || iy0 > iy1 {
        return;
    }
    let tl = &ctx.to_local;
    for sy in iy0..=iy1 {
        let mut lx = tl.m00 * ix0 as f32 + tl.m01 * sy as f32 + tl.tx;
        let mut ly = tl.m10 * ix0 as f32 + tl.m11 * sy as f32 + tl.ty;
        for sx in ix0..=ix1 {
            if let Some((color, cov)) = f(lx, ly) {
                band.blend(sx, sy, color, cov);
            }
            lx += tl.m00;
            ly += tl.m10;
        }
    }
}

/// Same as draw_local but in SVG coordinates outside the bob group.
fn draw_svg<F>(band: &mut Band, wx0: f32, wy0: f32, wx1: f32, wy1: f32, mut f: F)
where
    F: FnMut(f32, f32) -> Option<(u16, f32)>,
{
    let ix0 = (floorf(OX + wx0 * S) as i32).max(ORB_X as i32);
    let ix1 = (ceilf(OX + wx1 * S) as i32).min(ORB_X as i32 + ORB_W as i32 - 1);
    let iy0 = (floorf(OY + wy0 * S) as i32).max(band.y0);
    let iy1 = (ceilf(OY + wy1 * S) as i32).min(band.y0 + band.h - 1);
    if ix0 > ix1 || iy0 > iy1 {
        return;
    }
    for sy in iy0..=iy1 {
        let wy = ((sy as f32) - OY) * INV_S;
        for sx in ix0..=ix1 {
            let wx = ((sx as f32) - OX) * INV_S;
            if let Some((color, cov)) = f(wx, wy) {
                band.blend(sx, sy, color, cov);
            }
        }
    }
}

// === Shape helpers ===

#[inline]
fn circle_cov(q: f32, r: f32) -> f32 {
    // Linear approximation of distance to the edge, in screen pixels.
    ((1.0 - q / (r * r)) * r * 0.5 * S + 0.5).clamp(0.0, 1.0)
}

#[inline]
fn ellipse_cov(q: f32, rx: f32) -> f32 {
    ((1.0 - q) * rx * 0.5 * S + 0.5).clamp(0.0, 1.0)
}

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

/// Signed distance to a quadratic stroke made of sampled segments.
fn quad_stroke_cov(px: f32, py: f32, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) -> f32 {
    let mut d = f32::MAX;
    let mut prev = p0;
    const N: i32 = 8;
    for i in 1..=N {
        let t = i as f32 / N as f32;
        let mt = 1.0 - t;
        let cur = (
            mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0,
            mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1,
        );
        let seg = sd_segment(px, py, prev.0, prev.1, cur.0, cur.1);
        if seg < d {
            d = seg;
        }
        prev = cur;
    }
    d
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
    let pal = make_palette(offline);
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
    let aura_color = if v == Visual::Listening {
        pal.white
    } else {
        pal.accent
    };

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
    let sat_rot = -sat_angle;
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
        sat_rot,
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
        let sy0 = (floorf(cy - ro) as i32).max(band.y0);
        let sy1 = (ceilf(cy + ro) as i32).min(band.y0 + band.h - 1);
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

fn draw_shadow(band: &mut Band, ctx: &Ctx) {
    let rx = 70.0 * ctx.shadow_scale;
    let ry = 9.0 * ctx.shadow_scale;
    let alpha = ctx.shadow_alpha;
    let black = 0u16;
    draw_svg(
        band,
        120.0 - rx - 2.0,
        206.0 - ry - 2.0,
        120.0 + rx + 2.0,
        206.0 + ry + 2.0,
        |wx, wy| {
            let dx = (wx - 120.0) / rx;
            let dy = (wy - 206.0) / ry;
            let q = dx * dx + dy * dy;
            if q >= 1.2 {
                return None;
            }
            let cov = ((1.0 - q) * 10.0).clamp(0.0, 1.0) * alpha;
            Some((black, cov))
        },
    );
}

fn draw_aura(band: &mut Band, ctx: &Ctx) {
    let r = ctx.aura_r;
    let color = ctx.aura_color;
    let alpha = ctx.aura_alpha;
    draw_local(
        band,
        ctx,
        120.0 - r - 1.0,
        104.0 - r - 1.0,
        120.0 + r + 1.0,
        104.0 + r + 1.0,
        |lx, ly| {
            let dx = lx - 120.0;
            let dy = ly - 104.0;
            let q = dx * dx + dy * dy;
            let cov = circle_cov(q, r);
            if cov <= 0.0 {
                return None;
            }
            Some((color, cov * alpha))
        },
    );
}

fn draw_orbit_path(band: &mut Band, ctx: &Ctx) {
    if !ctx.has(Visual::Thinking) {
        return;
    }
    let color = ctx.pal.accent;
    let rot = ctx.orbit_rot;
    let two_pi = 2.0 * core::f32::consts::PI;
    draw_local(band, ctx, 120.0 - 101.5, 104.0 - 101.5, 120.0 + 101.5, 104.0 + 101.5, |lx, ly| {
        let dx = lx - 120.0;
        let dy = ly - 104.0;
        let d2 = dx * dx + dy * dy;
        if (d2 - 10000.0).abs() > 320.0 {
            return None;
        }
        let d = sqrtf(d2);
        let cov = ((0.6 - (d - 100.0).abs()) * S + 0.5).clamp(0.0, 1.0);
        if cov <= 0.0 {
            return None;
        }
        let mut ang = atan2f(dy, dx) - rot;
        let turns = ang / two_pi;
        ang -= floorf(turns) * two_pi;
        let arc = ang * 100.0;
        let dash = arc - floorf(arc / 13.0) * 13.0;
        if dash < 3.0 {
            Some((color, cov * 0.5))
        } else {
            None
        }
    });
}

fn draw_arm(band: &mut Band, ctx: &Ctx, is_left: bool) {
    let (origin, center, angle) = if is_left {
        ((60.0, 104.0), (30.0, 114.0), ctx.arm_l)
    } else {
        ((180.0, 104.0), (210.0, 114.0), ctx.arm_r)
    };
    let a = angle * core::f32::consts::PI / 180.0;
    let c = cosf(a);
    let s = sinf(a);
    let rel_x = center.0 - origin.0;
    let rel_y = center.1 - origin.1;
    let cx = origin.0 + c * rel_x - s * rel_y;
    let cy = origin.1 + s * rel_x + c * rel_y;
    let body = ctx.pal.body;
    let dark = ctx.pal.body_dark;
    draw_local(band, ctx, cx - 17.5, cy - 17.5, cx + 17.5, cy + 17.5, |lx, ly| {
        // Inverse of rotate(angle) around origin.
        let dx = lx - origin.0;
        let dy = ly - origin.1;
        let px = origin.0 + c * dx + s * dy;
        let py = origin.1 - s * dx + c * dy;
        let ex = px - center.0;
        let ey = py - center.1;
        let q = ex * ex + ey * ey;
        let cov = circle_cov(q, 16.0);
        if cov <= 0.0 {
            return None;
        }
        let color = if q >= 14.0 * 14.0 { dark } else { body };
        Some((color, cov))
    });
}

fn draw_body(band: &mut Band, ctx: &Ctx) {
    let r = BODY_R;
    let r2 = r * r;
    let lut_scale = 255.0 / (GRAD_R * GRAD_R);
    draw_local(
        band,
        ctx,
        BODY_CX - r - 1.0,
        BODY_CY - r - 1.0,
        BODY_CX + r + 1.0,
        BODY_CY + r + 1.0,
        |lx, ly| {
            let dx = lx - BODY_CX;
            let dy = ly - BODY_CY;
            let q = dx * dx + dy * dy;
            if q > r2 * 1.03 {
                return None;
            }
            let cov = circle_cov(q, r);
            if cov <= 0.0 {
                return None;
            }
            let gx = lx - GRAD_CX;
            let gy = ly - GRAD_CY;
            let gq = gx * gx + gy * gy;
            let idx = (gq * lut_scale) as i32;
            let color = ctx.grad[idx.clamp(0, 255) as usize];
            Some((color, cov))
        },
    );
}

fn draw_shine(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.white;
    // Inverse of rotate(-35 84 56): rotate pixel by +35 degrees.
    const DEG: f32 = 35.0 * core::f32::consts::PI / 180.0;
    let c = cosf(DEG);
    let s = sinf(DEG);
    draw_local(band, ctx, 56.0, 28.0, 112.0, 84.0, |lx, ly| {
        let dx = lx - 84.0;
        let dy = ly - 56.0;
        let ex = 84.0 + c * dx - s * dy;
        let ey = 56.0 + s * dx + c * dy;
        let ux = (ex - 84.0) / 22.0;
        let uy = (ey - 56.0) / 11.0;
        let q = ux * ux + uy * uy;
        if q >= 1.15 {
            return None;
        }
        let cov = ellipse_cov(q, 22.0);
        if cov <= 0.0 {
            return None;
        }
        Some((color, cov * 0.4))
    });
}

fn draw_cheeks(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.blush;
    draw_local(band, ctx, 54.0, 88.0, 186.0, 112.0, |lx, ly| {
        let c1 = {
            let dx = (lx - 70.0) / 13.0;
            let dy = (ly - 100.0) / 8.0;
            dx * dx + dy * dy
        };
        let c2 = {
            let dx = (lx - 170.0) / 13.0;
            let dy = (ly - 100.0) / 8.0;
            dx * dx + dy * dy
        };
        let q = c1.min(c2);
        if q >= 1.15 {
            return None;
        }
        let cov = ellipse_cov(q, 13.0);
        if cov <= 0.0 {
            return None;
        }
        Some((color, cov * 0.42))
    });
}

fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    sqrtf(ax * ax + ay * ay) + qx.max(qy).min(0.0) - r
}

fn eye_coverage(ctx: &Ctx, ex: f32, ey: f32) -> f32 {
    match ctx.visual {
        Visual::Happy | Visual::Love => {
            // Polylines (80,62)-(100,76)-(80,90) and mirrored.
            if ex < 72.0 || ex > 168.0 || ey < 54.0 || ey > 98.0 {
                return 0.0;
            }
            let d1 = sd_segment(ex, ey, 80.0, 62.0, 100.0, 76.0)
                .min(sd_segment(ex, ey, 100.0, 76.0, 80.0, 90.0));
            let d2 = sd_segment(ex, ey, 160.0, 62.0, 140.0, 76.0)
                .min(sd_segment(ex, ey, 140.0, 76.0, 160.0, 90.0));
            let d = d1.min(d2);
            ((0.5 + (4.0 - d) * S).clamp(0.0, 1.0))
                * (0.5 + 4.0 * S).min(1.0)
        }
        Visual::Sleep | Visual::Offline => {
            // Quadratic lids: M80 74 Q90 84 100 74 and M140 74 Q150 84 160 74.
            let left = ex >= 72.0 && ex <= 108.0 && ey >= 68.0 && ey <= 90.0;
            let right = ex >= 132.0 && ex <= 168.0 && ey >= 68.0 && ey <= 90.0;
            if !left && !right {
                return 0.0;
            }
            let d = if left {
                quad_stroke_cov(ex, ey, (80.0, 74.0), (90.0, 84.0), (100.0, 74.0))
            } else {
                quad_stroke_cov(ex, ey, (140.0, 74.0), (150.0, 84.0), (160.0, 74.0))
            };
            (0.5 + (4.0 - d) * S).clamp(0.0, 1.0)
        }
        _ => {
            // Open eyes: rounded rects x80 y62 w16 h28 rx8 and x144.
            if ex < 76.0 || ex > 164.0 || ey < 58.0 || ey > 94.0 {
                return 0.0;
            }
            let d = sd_round_rect(ex, ey, 88.0, 76.0, 8.0, 14.0, 8.0)
                .min(sd_round_rect(ex, ey, 152.0, 76.0, 8.0, 14.0, 8.0));
            (0.5 - d * S).clamp(0.0, 1.0)
        }
    }
}

fn draw_eyes(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.ink;
    draw_local(band, ctx, 54.0, 42.0, 186.0, 110.0, |lx, ly| {
        let mut ex = lx - ctx.gaze_x;
        let mut ey = ly - ctx.gaze_y;
        if ctx.look_scale != 1.0 {
            ex = 120.0 + (ex - 120.0) / ctx.look_scale;
            ey = 76.0 + (ey - 76.0) / ctx.look_scale;
        }
        if ctx.look_ty != 0.0 {
            ey -= ctx.look_ty;
        }
        if ctx.blink_sy != 1.0 {
            ey = 76.0 + (ey - 76.0) / ctx.blink_sy;
        }
        let cov = eye_coverage(ctx, ex, ey);
        if cov <= 0.0 {
            None
        } else {
            Some((color, cov))
        }
    });
}

fn draw_mouth(band: &mut Band, ctx: &Ctx) {
    let color = ctx.pal.ink;
    match ctx.visual {
        Visual::Idle | Visual::Listening | Visual::Happy | Visual::Love => {
            // Smile: M108 104 Q120 116 132 104, stroke 5.
            draw_local(band, ctx, 103.0, 100.0, 137.0, 120.0, |lx, ly| {
                let d = quad_stroke_cov(lx, ly, (108.0, 104.0), (120.0, 116.0), (132.0, 104.0));
                let cov = (0.5 + (2.5 - d) * S).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    None
                } else {
                    Some((color, cov))
                }
            });
        }
        Visual::Thinking | Visual::Offline => {
            // Flat mouth: M112 108 Q120 112 128 108, stroke 4.
            draw_local(band, ctx, 108.0, 104.0, 132.0, 116.0, |lx, ly| {
                let d = quad_stroke_cov(lx, ly, (112.0, 108.0), (120.0, 112.0), (128.0, 108.0));
                let cov = (0.5 + (2.0 - d) * S).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    None
                } else {
                    Some((color, cov))
                }
            });
        }
        Visual::Speaking | Visual::Surprised | Visual::Sleep => {
            let rx = ctx.mouth_rx;
            let ry = ctx.mouth_ry;
            let m = rx.max(ry) + 1.0;
            draw_local(band, ctx, 120.0 - m, 108.0 - m, 120.0 + m, 108.0 + m, |lx, ly| {
                let ux = (lx - 120.0) / rx;
                let uy = (ly - 108.0) / ry;
                let q = ux * ux + uy * uy;
                if q >= 1.15 {
                    return None;
                }
                let cov = ellipse_cov(q, rx.min(ry).max(2.0));
                if cov <= 0.0 {
                    None
                } else {
                    Some((color, cov))
                }
            });
        }
    }
}

fn draw_satellite(band: &mut Band, ctx: &Ctx) {
    let cx = ctx.sat_cx;
    let cy = ctx.sat_cy;
    let a = ctx.sat_rot;
    let c = cosf(a);
    let s = sinf(a);
    let bg_deep = ctx.pal.bg_deep;
    let accent = ctx.pal.accent;
    let op = ctx.sat_opacity;
    draw_local(band, ctx, cx - 15.0, cy - 15.0, cx + 15.0, cy + 15.0, |lx, ly| {
        // Inverse rotate around (120, 104) by sat_angle: point in satellite
        // group coordinates.
        let dx = lx - 120.0;
        let dy = ly - 104.0;
        let qx = 120.0 + c * dx - s * dy;
        let qy = 104.0 + s * dx + c * dy;
        let ex = qx - 120.0;
        let ey = qy - 4.0;
        let q = ex * ex + ey * ey;
        if q > 15.0 * 15.0 {
            return None;
        }
        let r_outer = 8.5f32;
        let r_inner = 5.5f32;
        if q <= r_outer * r_outer {
            let cov = circle_cov(q, r_outer);
            if q <= r_inner * r_inner {
                let cov_i = circle_cov(q, r_inner);
                // Inner fill over stroke: blend dark over the accent stroke.
                let mix = cov_i / cov.max(0.001);
                let col = blend565(bg_deep, accent, (mix * 255.0) as u32);
                Some((col, cov * op))
            } else {
                Some((accent, cov * op))
            }
        } else {
            // Soft glow outside the ring.
            let d = sqrtf(q) - r_outer;
            if d >= 4.5 {
                return None;
            }
            let cov = (1.0 - d / 4.5) * 0.4 * op;
            Some((accent, cov))
        }
    });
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

    if ctx.visual == Visual::Listening {
        draw_rings(&mut band, t, ctx.pal.accent);
    }
    draw_shadow(&mut band, ctx);
    draw_aura(&mut band, ctx);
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
    let grad = build_body_lut(offline);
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
