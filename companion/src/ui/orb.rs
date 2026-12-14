// Animated Orbis orb renderer. Draws directly into the RGB565 framebuffer
// with alpha blending for the aura glow. Returns the dirty region so only
// that part of the screen is streamed, keeping the animation fluid.

use crate::drivers::framebuffer::Framebuffer;
use libm::{cosf, sinf};

#[derive(Clone, Copy, PartialEq, Eq)]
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
fn unpack(c: u16) -> (u8, u8, u8) {
    let r = ((c >> 11) & 0x1F) as u8;
    let g = ((c >> 5) & 0x3F) as u8;
    let b = (c & 0x1F) as u8;
    (r << 3, g << 2, b << 3)
}

#[inline]
fn blend(fg: u16, bg: u16, alpha: u8) -> u16 {
    let a = alpha as u32;
    let (fr, fg_, fb) = unpack(fg);
    let (br, bg_, bb) = unpack(bg);
    let r = ((fr as u32 * a + br as u32 * (255 - a)) / 255) as u8;
    let g = ((fg_ as u32 * a + bg_ as u32 * (255 - a)) / 255) as u8;
    let b = ((fb as u32 * a + bb as u32 * (255 - a)) / 255) as u8;
    rgb565((r, g, b))
}

#[inline]
fn lerp(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t) as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t) as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t) as u8,
    )
}

fn body_color(t: f32) -> (u8, u8, u8) {
    if t < 0.5 {
        lerp(C_CENTER, C_MID, t / 0.5)
    } else {
        lerp(C_MID, C_EDGE, (t - 0.5) / 0.5)
    }
}

#[inline]
fn set(fb: &mut Framebuffer, x: i32, y: i32, c: u16) {
    if x >= 0 && y >= 0 {
        fb.set_pixel(x as usize, y as usize, c);
    }
}

fn fill_circle_opaque(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, color: u16) {
    let r2 = r * r;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r2 {
                set(fb, cx + dx, cy + dy, color);
            }
        }
    }
}

fn fill_circle_alpha(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, color: u16, max_a: u8) {
    if r <= 0 || max_a == 0 {
        return;
    }
    let r2 = (r * r) as f32;
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 <= r2 {
                let t = 1.0 - d2 / r2;
                let a = (max_a as f32 * t) as u8;
                if a > 0 {
                    let x = cx + dx;
                    let y = cy + dy;
                    if x >= 0 && y >= 0 {
                        let bg = fb.get_pixel(x as usize, y as usize);
                        set(fb, x, y, blend(color, bg, a));
                    }
                }
            }
        }
    }
}

fn fill_ellipse(fb: &mut Framebuffer, cx: i32, cy: i32, rx: i32, ry: i32, color: u16) {
    if rx <= 0 || ry <= 0 {
        return;
    }
    let rx2 = (rx * rx) as f32;
    let ry2 = (ry * ry) as f32;
    for dy in -ry..=ry {
        for dx in -rx..=rx {
            if (dx * dx) as f32 / rx2 + (dy * dy) as f32 / ry2 <= 1.0 {
                set(fb, cx + dx, cy + dy, color);
            }
        }
    }
}

fn fill_ring(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, thickness: i32, color: u16) {
    let outer2 = r * r;
    let inner = r - thickness;
    let inner2 = inner * inner;
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = dx * dx + dy * dy;
            if d2 <= outer2 && d2 >= inner2 {
                set(fb, cx + dx, cy + dy, color);
            }
        }
    }
}

// Smile: bottom half of a ring, used for the mouth and happy eyes.
fn arc_bottom(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, thickness: i32, color: u16) {
    let outer2 = r * r;
    let inner = r - thickness;
    let inner2 = inner * inner;
    for dy in 0..=r {
        for dx in -r..=r {
            let d2 = dx * dx + dy * dy;
            if d2 <= outer2 && d2 >= inner2 {
                set(fb, cx + dx, cy + dy, color);
            }
        }
    }
}

fn line_h(fb: &mut Framebuffer, cx: i32, cy: i32, half: i32, thickness: i32, color: u16) {
    for dy in 0..thickness {
        for dx in -half..=half {
            set(fb, cx + dx, cy + dy, color);
        }
    }
}

fn draw_body(fb: &mut Framebuffer) {
    let r2 = (R_BODY * R_BODY) as f32;
    for dy in -R_BODY..=R_BODY {
        for dx in -R_BODY..=R_BODY {
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 <= r2 {
                let t = d2 / r2;
                let c = rgb565(body_color(t));
                set(fb, CX + dx, CY + dy, c);
            }
        }
    }
}

fn draw_eyes(fb: &mut Framebuffer, state: OrbState) {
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

fn draw_mouth(fb: &mut Framebuffer, state: OrbState) {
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
            arc_bottom(fb, CX, CY + 18, 26, 4, mouth);
        }
    }
}

fn draw_shine(fb: &mut Framebuffer) {
    let shine = rgb565(C_SHINE);
    fill_ellipse(fb, CX - 42, CY - 44, 18, 11, shine);
}

fn draw_cheeks(fb: &mut Framebuffer) {
    let cheek = rgb565(C_CHEEK);
    fill_circle_alpha(fb, CX - 52, CY + 24, 14, cheek, 120);
    fill_circle_alpha(fb, CX + 52, CY + 24, 14, cheek, 120);
}

/// Render one frame. Returns the dirty region as (x, y, w, h).
pub fn render(fb: &mut Framebuffer, r: &OrbRender) -> (u16, u16, u16, u16) {
    // Clear the orb region first. The aura is alpha-blended over the previous
    // frame, so without this clear it saturates to full intensity after a few
    // frames and the breathing stops being visible.
    fb.fill_rect(54, 62, 302, 300, 0);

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
    fill_circle_alpha(fb, CX, CY, aura_r, rgb565(C_AURA), aura_a);

    // Orbit ring behind the body.
    fill_ring(fb, CX, CY, R_RING, 3, rgb565(C_RING));

    draw_body(fb);

    // A small satellite dot on the ring gives a slow rotation hint.
    let ang = (r.t as f32) * 0.0009;
    let sx = CX + ((cosf(ang) * R_RING as f32) as i32);
    let sy = CY + ((sinf(ang) * R_RING as f32) as i32);
    fill_circle_opaque(fb, sx, sy, 6, rgb565(C_CENTER));

    draw_shine(fb);
    draw_eyes(fb, r.state);
    draw_mouth(fb, r.state);
    draw_cheeks(fb);

    // Dirty region covers the aura plus the satellite orbit.
    (54, 62, 302, 300)
}
