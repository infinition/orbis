// Animated Orbis orb renderer. The orb region is rendered in horizontal bands
// into a small internal RAM buffer and each band is streamed straight to the
// display. Pixels are stored big-endian (wire order) so flushing is a plain
// DMA copy with no per-pixel work.
//
// Shapes are rasterized span by span with integer math and precomputed
// gradient tables, which keeps a band in the tens of microseconds range.

use crate::drivers::co5300::Co5300Display;
use libm::{cosf, sinf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OrbState {
    Idle,
    Listening,
    Thinking,
    Speaking,
    Offline,
    Connecting,
}

pub struct OrbRender {
    pub state: OrbState,
    pub level: u8, // audio level 0..=255, drives the aura pulse while speaking
    pub t: u32,    // animation time in ms, drives the idle breathing
}

// Dirty region of the orb on the 410x502 panel.
pub const ORB_X: u16 = 54;
pub const ORB_Y: u16 = 62;
pub const ORB_W: usize = 302;
pub const ORB_H: usize = 300;
pub const BAND_H: usize = 50;

// Palette, matching the web orb gradient.
const C_CENTER: (u8, u8, u8) = (0xff, 0xb7, 0x85);
const C_MID: (u8, u8, u8) = (0xff, 0x7a, 0x2f);
const C_EDGE: (u8, u8, u8) = (0xa8, 0x47, 0x0f);
const C_AURA: (u8, u8, u8) = (0xff, 0x8c, 0x3a);
const C_SHINE: (u8, u8, u8) = (0xff, 0xf0, 0xd0);
const C_EYE: (u8, u8, u8) = (0x4a, 0x1e, 0x05);
const C_CHEEK: (u8, u8, u8) = (0xff, 0x9a, 0x6a);
const C_MOUTH: (u8, u8, u8) = (0x4a, 0x1e, 0x05);
const C_RING: (u8, u8, u8) = (0xff, 0xd9, 0xae);

const CX: i32 = 205;
const CY: i32 = 212;
const R_BODY: i32 = 104;
const R_AURA: i32 = 150;
const R_RING: i32 = 132;

#[inline]
fn rgb565((r, g, b): (u8, u8, u8)) -> u16 {
    ((r as u16 & 0xF8) << 8) | ((g as u16 & 0xFC) << 3) | (b as u16 >> 3)
}

#[inline]
fn pack565(r: u32, g: u32, b: u32) -> u16 {
    (((r & 0x1F) << 11) | ((g & 0x3F) << 5) | (b & 0x1F)) as u16
}

/// Integer square root, rounded down.
#[inline]
fn isqrt(n: u32) -> u32 {
    if n == 0 {
        return 0;
    }
    let mut x = 1u32 << ((32 - n.leading_zeros() + 1) / 2);
    loop {
        let y = (x + n / x) >> 1;
        if y >= x {
            return x;
        }
        x = y;
    }
}

/// Blend two logical RGB565 pixels, alpha 0..=255.
#[inline]
fn blend565(fg: u16, bg: u16, a: u32) -> u16 {
    let ia = 255 - a;
    let fr = (fg >> 11) as u32;
    let fg_ = ((fg >> 5) & 0x3F) as u32;
    let fb = (fg & 0x1F) as u32;
    let br = (bg >> 11) as u32;
    let bg_ = ((bg >> 5) & 0x3F) as u32;
    let bb = (bg & 0x1F) as u32;
    pack565(
        (fr * a + br * ia) >> 8,
        (fg_ * a + bg_ * ia) >> 8,
        (fb * a + bb * ia) >> 8,
    )
}

/// One horizontal band of the orb, mapped to screen coordinates.
struct Band<'a> {
    buf: &'a mut [u16],
    y0: i32,
    h: i32,
}

impl<'a> Band<'a> {
    #[inline]
    fn contains_row(&self, y: i32) -> bool {
        y >= self.y0 && y < self.y0 + self.h
    }

    #[inline]
    fn row_mut(&mut self, y: i32) -> Option<&mut [u16]> {
        if !self.contains_row(y) {
            return None;
        }
        let row = (y - self.y0) as usize;
        let start = row * ORB_W;
        Some(&mut self.buf[start..start + ORB_W])
    }

    /// Fill an inclusive horizontal span with a logical RGB565 color.
    #[inline]
    fn fill_span_i32(&mut self, y: i32, x0: i32, x1: i32, color: u16) {
        let xa = x0.max(ORB_X as i32);
        let xb = x1.min(ORB_X as i32 + ORB_W as i32 - 1);
        if xb < xa {
            return;
        }
        let Some(row) = self.row_mut(y) else {
            return;
        };
        let a = (xa - ORB_X as i32) as usize;
        let b = (xb - ORB_X as i32 + 1) as usize;
        row[a..b].fill(color.swap_bytes());
    }
}

fn fill_circle_opaque(fb: &mut Band, cx: i32, cy: i32, r: i32, color: u16) {
    if r <= 0 {
        return;
    }
    let r2 = (r * r) as u32;
    for dy in -r..=r {
        if !fb.contains_row(cy + dy) {
            continue;
        }
        let w = isqrt(r2 - (dy * dy) as u32) as i32;
        fb.fill_span_i32(cy + dy, cx - w, cx + w, color);
    }
}

/// Filled ellipse, scanline by scanline.
fn fill_ellipse(fb: &mut Band, cx: i32, cy: i32, rx: i32, ry: i32, color: u16) {
    if rx <= 0 || ry <= 0 {
        return;
    }
    let ry2 = (ry * ry) as u32;
    for dy in -ry..=ry {
        if !fb.contains_row(cy + dy) {
            continue;
        }
        let dy2 = (dy * dy) as u32;
        let hw = (rx as u32 * isqrt(ry2 - dy2) / ry as u32) as i32;
        fb.fill_span_i32(cy + dy, cx - hw, cx + hw, color);
    }
}

/// Annulus over rows dy_min..=dy_max (inclusive). Only ring pixels are
/// written, so the aura underneath the inner hole stays untouched.
fn fill_annulus(
    fb: &mut Band,
    cx: i32,
    cy: i32,
    r: i32,
    thickness: i32,
    dy_min: i32,
    dy_max: i32,
    color: u16,
) {
    let inner = r - thickness;
    if r <= 0 || inner <= 0 {
        return;
    }
    let outer2 = (r * r) as u32;
    let inner2 = (inner * inner) as u32;
    for dy in dy_min..=dy_max {
        if dy < -r || dy > r || !fb.contains_row(cy + dy) {
            continue;
        }
        let dy2 = (dy * dy) as u32;
        let wo = isqrt(outer2 - dy2) as i32;
        if dy2 >= inner2 {
            fb.fill_span_i32(cy + dy, cx - wo, cx + wo, color);
        } else {
            let wi = isqrt(inner2 - dy2) as i32;
            fb.fill_span_i32(cy + dy, cx - wo, cx - wi - 1, color);
            fb.fill_span_i32(cy + dy, cx + wi + 1, cx + wo, color);
        }
    }
}

/// Aura glow over the black background. Compositing over black lets us scale
/// the color directly instead of reading and unpacking the background pixel.
/// A small radial LUT turns the inner loop into one multiply and one lookup.
fn fill_aura(fb: &mut Band, cx: i32, cy: i32, r: i32, max_a: u8) {
    if r <= 0 || max_a == 0 {
        return;
    }
    let mut lut = [0u16; 256];
    let ar = (C_AURA.0 >> 3) as u32;
    let ag = (C_AURA.1 >> 2) as u32;
    let ab = (C_AURA.2 >> 3) as u32;
    for i in 0..256u32 {
        let a = (max_a as u32 * (255 - i)) / 255;
        lut[i as usize] = pack565((ar * a) >> 8, (ag * a) >> 8, (ab * a) >> 8).swap_bytes();
    }
    let r2 = (r * r) as u32;
    let recip = (255u32 << 16) / r2;
    let reg0 = ORB_X as i32;
    let reg1 = reg0 + ORB_W as i32;
    for dy in -r..=r {
        let yy = cy + dy;
        if !fb.contains_row(yy) {
            continue;
        }
        let dy2 = (dy * dy) as u32;
        let w = isqrt(r2 - dy2) as i32;
        let x0 = (cx - w).max(reg0);
        let x1 = (cx + w + 1).min(reg1);
        if x1 <= x0 {
            continue;
        }
        let row = fb.row_mut(yy).unwrap();
        let seg = &mut row[(x0 - reg0) as usize..(x1 - reg0) as usize];
        for (i, px) in seg.iter_mut().enumerate() {
            let dx = x0 + i as i32 - cx;
            let d2 = dy2 + (dx * dx) as u32;
            let idx = ((d2 * recip) >> 16).min(255) as usize;
            *px = lut[idx];
        }
    }
}

/// Alpha-blend a circle over whatever is already in the band.
fn fill_circle_alpha(fb: &mut Band, cx: i32, cy: i32, r: i32, color: u16, max_a: u8) {
    if r <= 0 || max_a == 0 {
        return;
    }
    let r2 = (r * r) as u32;
    let factor = ((max_a as u32) << 16) / r2;
    let reg0 = ORB_X as i32;
    let reg1 = reg0 + ORB_W as i32;
    for dy in -r..=r {
        let yy = cy + dy;
        if !fb.contains_row(yy) {
            continue;
        }
        let dy2 = (dy * dy) as u32;
        let w = isqrt(r2 - dy2) as i32;
        let x0 = (cx - w).max(reg0);
        let x1 = (cx + w + 1).min(reg1);
        if x1 <= x0 {
            continue;
        }
        let row = fb.row_mut(yy).unwrap();
        let seg = &mut row[(x0 - reg0) as usize..(x1 - reg0) as usize];
        for (i, px) in seg.iter_mut().enumerate() {
            let dx = x0 + i as i32 - cx;
            let d2 = dy2 + (dx * dx) as u32;
            let a = ((r2 - d2) * factor) >> 16;
            if a > 0 {
                let bg = px.swap_bytes();
                *px = blend565(color, bg, a).swap_bytes();
            }
        }
    }
}

fn line_h(fb: &mut Band, cx: i32, cy: i32, half: i32, thickness: i32, color: u16) {
    for dy in 0..thickness {
        fb.fill_span_i32(cy + dy, cx - half, cx + half, color);
    }
}

fn build_body_lut(lut: &mut [u16; 256]) {
    for i in 0..256u32 {
        let (a, b, t) = if i < 128 {
            (C_CENTER, C_MID, i * 2)
        } else {
            (C_MID, C_EDGE, (i - 128) * 2)
        };
        let ia = 256 - t;
        let r = (a.0 as u32 * ia + b.0 as u32 * t) >> 8;
        let g = (a.1 as u32 * ia + b.1 as u32 * t) >> 8;
        let bl = (a.2 as u32 * ia + b.2 as u32 * t) >> 8;
        lut[i as usize] = rgb565((r as u8, g as u8, bl as u8)).swap_bytes();
    }
}

fn draw_body(fb: &mut Band, lut: &[u16; 256]) {
    let r = R_BODY;
    let r2 = (r * r) as u32;
    // idx = d2 * 255 / r2, computed with one multiply and a shift.
    let recip = (255u32 << 16) / r2;
    let reg0 = ORB_X as i32;
    let reg1 = reg0 + ORB_W as i32;
    for dy in -r..=r {
        let yy = CY + dy;
        if !fb.contains_row(yy) {
            continue;
        }
        let dy2 = (dy * dy) as u32;
        let w = isqrt(r2 - dy2) as i32;
        let x0 = (CX - w).max(reg0);
        let x1 = (CX + w + 1).min(reg1);
        if x1 <= x0 {
            continue;
        }
        let row = fb.row_mut(yy).unwrap();
        let seg = &mut row[(x0 - reg0) as usize..(x1 - reg0) as usize];
        for (i, px) in seg.iter_mut().enumerate() {
            let dx = x0 + i as i32 - CX;
            let d2 = dy2 + (dx * dx) as u32;
            let idx = ((d2 * recip) >> 16).min(255) as usize;
            *px = lut[idx];
        }
    }
}

fn draw_eyes(fb: &mut Band, state: OrbState) {
    let eye = rgb565(C_EYE);
    let (ex, ey, er) = match state {
        OrbState::Listening => (40, 6, 15),
        OrbState::Thinking => (38, 34, 9),
        _ => (40, 10, 12),
    };
    // Sleep (offline) draws closed lids instead of pupils.
    if state == OrbState::Offline {
        line_h(fb, CX - ex, CY - ey, er + 2, 3, eye);
        line_h(fb, CX + ex, CY - ey, er + 2, 3, eye);
        return;
    }
    fill_circle_opaque(fb, CX - ex, CY - ey, er, eye);
    fill_circle_opaque(fb, CX + ex, CY - ey, er, eye);
}

fn draw_mouth(fb: &mut Band, state: OrbState) {
    let mouth = rgb565(C_MOUTH);
    match state {
        OrbState::Speaking => {
            fill_ellipse(fb, CX, CY + 40, 22, 30, mouth);
        }
        OrbState::Thinking => {
            fill_circle_opaque(fb, CX, CY + 42, 9, mouth);
        }
        OrbState::Listening => {}
        _ => {
            fill_annulus(fb, CX, CY + 18, 26, 4, 0, 26, mouth);
        }
    }
}

fn draw_shine(fb: &mut Band) {
    let shine = rgb565(C_SHINE);
    fill_ellipse(fb, CX - 42, CY - 44, 18, 11, shine);
}

fn draw_cheeks(fb: &mut Band) {
    let cheek = rgb565(C_CHEEK);
    fill_circle_alpha(fb, CX - 52, CY + 24, 14, cheek, 120);
    fill_circle_alpha(fb, CX + 52, CY + 24, 14, cheek, 120);
}

/// Render one horizontal band of the orb (screen rows y0..y0+h) into `buf`.
fn render_band(buf: &mut [u16], r: &OrbRender, y0: i32, h: i32) {
    buf.fill(0);
    let mut fb = Band { buf, y0, h };

    // Aura: radius and intensity follow the audio level while speaking, and
    // a slow sine breath while idle/connecting.
    let breath = sinf((r.t as f32) * 0.0025) * 0.5 + 0.5;
    let (aura_r, aura_a) = match r.state {
        OrbState::Speaking => (
            R_BODY + 20 + (r.level as i32) * 26 / 255,
            (60 + (r.level as i32) * 40 / 255) as u8,
        ),
        OrbState::Listening => (R_BODY + 24, 70),
        OrbState::Thinking => (R_BODY + 18 + (breath * 8.0) as i32, 55),
        _ => (R_BODY + 14 + (breath * 14.0) as i32, 60),
    };
    fill_aura(&mut fb, CX, CY, aura_r, aura_a);

    // Orbit ring behind the body.
    fill_annulus(&mut fb, CX, CY, R_RING, 3, -R_RING, R_RING, rgb565(C_RING));

    let mut lut = [0u16; 256];
    build_body_lut(&mut lut);
    draw_body(&mut fb, &lut);

    // A small satellite dot on the ring gives a slow rotation hint.
    let ang = (r.t as f32) * 0.0009;
    let sx = CX + ((cosf(ang) * R_RING as f32) as i32);
    let sy = CY + ((sinf(ang) * R_RING as f32) as i32);
    fill_circle_opaque(&mut fb, sx, sy, 6, rgb565(C_CENTER));

    draw_shine(&mut fb);
    draw_eyes(&mut fb, r.state);
    draw_mouth(&mut fb, r.state);
    draw_cheeks(&mut fb);

    let _ = R_AURA;
}

/// Render the full orb band by band and stream each band to the panel.
pub fn render_to_display(display: &mut Co5300Display, band_buf: &mut [u16], r: &OrbRender) {
    let bands = (ORB_H + BAND_H - 1) / BAND_H;
    for band in 0..bands {
        let y_off = band * BAND_H;
        let h = (ORB_H - y_off).min(BAND_H);
        let n = ORB_W * h;
        let slice = &mut band_buf[..n];
        render_band(slice, r, (ORB_Y as usize + y_off) as i32, h as i32);
        display.set_addr_window(ORB_X, ORB_Y + y_off as u16, ORB_W as u16, h as u16);
        display.bus_mut().begin_pixels();
        let bytes = unsafe { core::slice::from_raw_parts(slice.as_ptr() as *const u8, n * 2) };
        display.bus_mut().write_wire_bytes(bytes);
        display.bus_mut().end_pixels();
    }
}
