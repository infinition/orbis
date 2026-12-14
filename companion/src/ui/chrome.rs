// Static screen chrome: top bar with the silent and microphone buttons plus
// WiFi, server and battery indicators, and the bottom panel showing either
// the live reply text (silent mode) or the voice state with its indicator.

use alloc::format;

use crate::drivers::co5300::Co5300Display;
use crate::ui::canvas::{rgb, Canvas};
use crate::ui::font::{line_height, wrap_tail, Line};
use crate::ui::orb::{OrbState, ORB_H, ORB_W};
use crate::ui::strings;

pub const SCREEN_W: usize = 410;
pub const SCREEN_H: usize = 502;
pub const HEADER_H: i32 = 56;
pub const BOTTOM_Y: i32 = 346;
pub const BOTTOM_H: i32 = 124;

const C_BG: u16 = rgb(0x00, 0x00, 0x00);
const C_PANEL: u16 = rgb(0x0e, 0x0f, 0x10);
const C_PANEL_SOFT: u16 = rgb(0x16, 0x17, 0x18);
const C_PANEL_ACTIVE: u16 = rgb(0x2e, 0x1f, 0x16);
const C_LINE: u16 = rgb(0x2b, 0x2b, 0x2e);
const C_MUTED: u16 = rgb(0x8b, 0x8b, 0x92);
const C_TEXT: u16 = rgb(0xed, 0xed, 0xef);
const C_TEXT_SOFT: u16 = rgb(0xc9, 0xc9, 0xce);
const C_ORANGE: u16 = rgb(0xe8, 0x83, 0x4f);
const C_ACCENT: u16 = rgb(0xff, 0xa0, 0x5c);
const C_AMBER: u16 = rgb(0xff, 0xb3, 0x47);
const C_CORAL: u16 = rgb(0xf2, 0x70, 0x5d);
const C_GREEN: u16 = rgb(0x7f, 0xcf, 0x9f);
const C_DANGER: u16 = rgb(0xf2, 0x70, 0x5d);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WifiStatus {
    Down,
    Connecting,
    Up,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ServerStatus {
    Offline,
    Connecting,
    Ready,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HeaderInfo {
    pub silent: bool,
    pub mic_on: bool,
    pub wifi: WifiStatus,
    pub server: ServerStatus,
    pub battery_pct: Option<u8>,
    pub charging: bool,
}

pub struct BottomInfo<'a> {
    pub silent: bool,
    pub state: OrbState,
    pub sleeping: bool,
    pub text: &'a str,
    pub wake_cue: bool,
    pub level: u8,
    pub mic_level: u8,
    pub t: u32,
    pub followup_ms: u32,
}

// Hit boxes for the two header buttons.
pub fn silent_button_hit(x: u16, y: u16) -> bool {
    x >= 50 && x <= 102 && y >= 2 && y <= 54
}

pub fn mic_button_hit(x: u16, y: u16) -> bool {
    x >= 308 && x <= 360 && y >= 2 && y <= 54
}

fn state_color(state: OrbState) -> u16 {
    match state {
        OrbState::Idle => C_TEXT_SOFT,
        OrbState::Listening => C_ACCENT,
        OrbState::Thinking => C_AMBER,
        OrbState::Speaking => C_ORANGE,
        OrbState::Offline => C_DANGER,
        OrbState::Connecting => C_AMBER,
    }
}

// === Small vector helpers ===

fn fill_poly(c: &mut Canvas, pts: &[(f32, f32)], color: u16) {
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for p in pts {
        if p.1 < min_y {
            min_y = p.1;
        }
        if p.1 > max_y {
            max_y = p.1;
        }
    }
    let y0 = libm::floorf(min_y) as i32;
    let y1 = libm::ceilf(max_y) as i32;
    for y in y0..=y1 {
        let fy = y as f32 + 0.5;
        let mut xs = [0f32; 8];
        let mut n = 0usize;
        for i in 0..pts.len() {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            if (a.1 <= fy && b.1 > fy) || (b.1 <= fy && a.1 > fy) {
                if n < xs.len() {
                    xs[n] = a.0 + (fy - a.1) * (b.0 - a.0) / (b.1 - a.1);
                    n += 1;
                }
            }
        }
        // Sort crossings (n is tiny).
        for i in 0..n {
            for j in i + 1..n {
                if xs[j] < xs[i] {
                    xs.swap(i, j);
                }
            }
        }
        let mut k = 0;
        while k + 1 < n {
            let xa = libm::ceilf(xs[k]) as i32;
            let xb = libm::floorf(xs[k + 1]) as i32;
            for x in xa..=xb {
                c.put(x, y, color);
            }
            k += 2;
        }
    }
}

fn arc_wrapped(c: &mut Canvas, cx: i32, cy: i32, r: i32, thick: i32, a0: i32, a1: i32, color: u16) {
    if a0 < 0 {
        c.arc(cx, cy, r, thick, 360 + a0, 360, color);
        if a1 > 0 {
            c.arc(cx, cy, r, thick, 0, a1, color);
        }
    } else {
        c.arc(cx, cy, r, thick, a0, a1, color);
    }
}

fn draw_speaker_icon(c: &mut Canvas, cx: i32, cy: i32, color: u16) {
    let pts = [
        (cx as f32 - 8.0, cy as f32 - 2.5),
        (cx as f32 - 3.5, cy as f32 - 2.5),
        (cx as f32 + 2.5, cy as f32 - 8.0),
        (cx as f32 + 2.5, cy as f32 + 8.0),
        (cx as f32 - 3.5, cy as f32 + 2.5),
        (cx as f32 - 8.0, cy as f32 + 2.5),
    ];
    fill_poly(c, &pts, color);
}

fn draw_mic_icon(c: &mut Canvas, cx: i32, cy: i32, color: u16, bg: u16) {
    c.fill_round_rect(cx - 4, cy - 11, 8, 15, 4, color);
    arc_wrapped(c, cx, cy - 1, 8, 2, 0, 180, color);
    c.fill_rect(cx - 1, cy + 7, 2, 4, color);
    c.fill_rect(cx - 5, cy + 11, 10, 2, color);
    let _ = bg;
}

fn draw_wifi_icon(c: &mut Canvas, cx: i32, cy: i32, color: u16) {
    // Dot at the bottom, three arcs fanning upward.
    c.fill_circle(cx, cy + 7, 2, color);
    for r in [5, 10, 15] {
        c.arc(cx, cy + 7, r, 2, 220, 320, color);
    }
}

fn draw_server_icon(c: &mut Canvas, cx: i32, cy: i32, color: u16, bg: u16) {
    c.fill_round_rect(cx - 12, cy - 9, 24, 7, 2, color);
    c.fill_round_rect(cx - 12, cy + 2, 24, 7, 2, color);
    c.fill_circle(cx - 8, cy - 6, 1, bg);
    c.fill_circle(cx - 8, cy + 5, 1, bg);
    c.fill_circle(cx - 5, cy - 6, 1, bg);
    c.fill_circle(cx - 5, cy + 5, 1, bg);
}

fn battery_color(pct: u8, charging: bool) -> u16 {
    if charging {
        C_GREEN
    } else if pct <= 15 {
        C_DANGER
    } else if pct <= 35 {
        C_AMBER
    } else {
        C_GREEN
    }
}

fn draw_header(c: &mut Canvas, info: &HeaderInfo) {
    c.clear(C_BG);

    // Left button: silent / text mode. Buttons sit inward from the rounded
    // panel corners.
    let (lx, lfill, lborder) = if info.silent {
        (56, C_PANEL_ACTIVE, C_ORANGE)
    } else {
        (56, C_PANEL_SOFT, C_LINE)
    };
    c.round_rect(lx, 8, 40, 40, 12, lfill, lborder, if info.silent { 2 } else { 1 });
    let icon_col = if info.silent { C_ORANGE } else { C_TEXT_SOFT };
    let lcx = lx + 20;
    draw_speaker_icon(c, lcx, 28, icon_col);
    if info.silent {
        c.line(lcx - 8, 36, lcx + 8, 20, 3, C_ORANGE);
    } else {
        arc_wrapped(c, lcx + 2, 28, 5, 2, -45, 45, C_ACCENT);
        arc_wrapped(c, lcx + 2, 28, 9, 2, -45, 45, C_ACCENT);
    }

    // Right button: microphone / wake listening toggle.
    let (rx, rfill, rborder) = if info.mic_on {
        (314, C_PANEL_ACTIVE, C_ACCENT)
    } else {
        (314, C_PANEL_SOFT, C_LINE)
    };
    c.round_rect(rx, 8, 40, 40, 12, rfill, rborder, if info.mic_on { 2 } else { 1 });
    let mic_col = if info.mic_on { C_ACCENT } else { C_MUTED };
    let rcx = rx + 20;
    draw_mic_icon(c, rcx, 28, mic_col, rfill);
    if !info.mic_on {
        c.line(rcx - 9, 37, rcx + 9, 19, 3, C_MUTED);
    }

    // Center indicators: WiFi, Orbis server, battery.
    let wifi_col = match info.wifi {
        WifiStatus::Up => C_GREEN,
        WifiStatus::Connecting => C_AMBER,
        WifiStatus::Down => C_DANGER,
    };
    draw_wifi_icon(c, 150, 26, wifi_col);

    let srv_col = match info.server {
        ServerStatus::Ready => C_GREEN,
        ServerStatus::Connecting => C_AMBER,
        ServerStatus::Offline => C_DANGER,
    };
    draw_server_icon(c, 186, 29, srv_col, C_BG);

    let pct = info.battery_pct;
    let col = pct.map_or(C_MUTED, |p| battery_color(p, info.charging));
    // Battery outline + nub.
    c.fill_round_rect(212, 21, 26, 15, 4, C_MUTED);
    c.fill_rect(238, 25, 4, 7, C_MUTED);
    c.fill_rect(215, 24, 20, 9, C_BG);
    if let Some(p) = pct {
        let lw = (20 * p as i32 + 50) / 100;
        if lw > 0 {
            c.fill_rect(215, 24, lw.clamp(1, 20), 9, col);
        }
    }
    if info.charging {
        // Small bolt over the battery.
        let bolt = [
            (227.0, 22.0),
            (221.0, 29.0),
            (225.0, 29.0),
            (224.0, 35.0),
            (231.0, 27.0),
            (227.0, 27.0),
        ];
        fill_poly(c, &bolt, C_AMBER);
    }
    let label = match pct {
        Some(p) => format!("{}%", p),
        None => alloc::string::String::from("--%"),
    };
    c.draw_text(&label, 248, 18, 2, C_TEXT_SOFT);
}

fn draw_equalizer(c: &mut Canvas, cx: i32, baseline: i32, level: u8, t: u32, color: u16) {
    let lvl = level as f32 / 255.0;
    for i in 0..5i32 {
        let phase = t as f32 * 0.014 + i as f32 * 1.15;
        let ripple = 0.35 + 0.65 * (0.5 + 0.5 * libm::sinf(phase));
        let h = 3 + (lvl * ripple * 16.0) as i32;
        let x = cx - 22 + i * 9;
        c.fill_round_rect(x, baseline - h, 5, h, 2, color);
    }
}

fn draw_thinking_dots(c: &mut Canvas, cx: i32, cy: i32, t: u32) {
    for i in 0..3i32 {
        let phase = t as f32 * 0.012 - i as f32 * 1.2;
        let pulse = 0.5 + 0.5 * libm::sinf(phase);
        let r = 2 + (pulse * 2.0) as i32;
        let x = cx - 14 + i * 14;
        c.fill_circle(x, cy - (pulse * 3.0) as i32, r, C_AMBER);
    }
}

fn draw_bottom(c: &mut Canvas, info: &BottomInfo) {
    c.clear(C_BG);
    // Inset from the rounded display corners.
    c.round_rect(28, BOTTOM_Y, 354, BOTTOM_H, 16, C_PANEL, C_LINE, 1);

    if info.silent {
        let body = if info.text.is_empty() {
            strings::text_placeholder()
        } else {
            info.text
        };
        let color = if info.text.is_empty() { C_MUTED } else { C_TEXT };
        let mut lines: [Line; 8] = [Line::default(); 8];
        let n = wrap_tail(body, 322, 2, &mut lines);
        let shown = n.min(4);
        let lh = line_height(2);
        let total = shown as i32 * 26 + (shown as i32 - 1).max(0) * (lh - 26);
        let mut y = BOTTOM_Y + (BOTTOM_H - total) / 2 - 2;
        for i in (n - shown)..n {
            let line = lines[i];
            let text = &body[line.start..line.end];
            c.draw_text(text, 44, y, 2, color);
            y += lh;
        }
        return;
    }

    // Voice layout, also used by the silent panel while no reply is shown.
    let label = strings::status_label(info.state);
    let label_col = state_color(info.state);
    c.draw_text_centered(label, 205, BOTTOM_Y + 10, 2, label_col);

    let caption = if info.wake_cue && info.state == OrbState::Listening && !info.sleeping {
        strings::wake_cue()
    } else {
        strings::caption(info.state, info.sleeping)
    };
    let mut lines: [Line; 8] = [Line::default(); 8];
    let n = wrap_tail(caption, 320, 2, &mut lines).min(2);
    let mut y = BOTTOM_Y + 44;
    for i in 0..n {
        let line = lines[i];
        let text = &caption[line.start..line.end];
        c.draw_text_centered(text, 205, y, 2, C_TEXT_SOFT);
        y += 28;
    }

    // Bottom indicator strip.
    if info.followup_ms > 0 {
        let x = 48;
        let w = 314;
        let by = BOTTOM_Y + 100;
        c.fill_round_rect(x, by, w, 6, 3, C_LINE);
        let frac = (info.followup_ms.min(8000) as i32) * w / 8000;
        if frac > 2 {
            c.fill_round_rect(x, by, frac, 6, 3, C_ACCENT);
        }
    } else if info.state == OrbState::Listening && !info.sleeping {
        draw_equalizer(c, 205, BOTTOM_Y + 108, info.mic_level, info.t, C_ACCENT);
    } else if info.state == OrbState::Speaking && !info.sleeping {
        draw_equalizer(c, 205, BOTTOM_Y + 108, info.level, info.t, C_ORANGE);
    } else if info.state == OrbState::Thinking {
        draw_thinking_dots(c, 205, BOTTOM_Y + 102, info.t);
    }
}

fn flush_band(display: &mut Co5300Display, slice: &[u16], y: u16, w: u16, h: u16) {
    display.set_addr_window(0, y, w, h);
    display.bus_mut().begin_pixels();
    let bytes = unsafe { core::slice::from_raw_parts(slice.as_ptr() as *const u8, slice.len() * 2) };
    display.bus_mut().write_wire_bytes(bytes);
    display.bus_mut().end_pixels();
}

/// Render and flush the top bar. `buf` needs SCREEN_W * HEADER_H elements.
pub fn render_header_to_display(display: &mut Co5300Display, buf: &mut [u16], info: &HeaderInfo) {
    // Two 24-row bands keep the scratch buffer small.
    let band_h = 24usize;
    let mut c = Canvas::new(&mut buf[..SCREEN_W * band_h], SCREEN_W as i32, band_h as i32, 0);
    draw_header(&mut c, info);
    flush_band(display, &buf[..SCREEN_W * band_h], 0, SCREEN_W as u16, band_h as u16);
    let mut c2 = Canvas::new(
        &mut buf[..SCREEN_W * band_h],
        SCREEN_W as i32,
        band_h as i32,
        24,
    );
    draw_header(&mut c2, info);
    flush_band(
        display,
        &buf[..SCREEN_W * band_h],
        24,
        SCREEN_W as u16,
        band_h as u16,
    );
}

/// Render and flush the bottom panel in three bands.
pub fn render_bottom_to_display(display: &mut Co5300Display, buf: &mut [u16], info: &BottomInfo) {
    const BAND: i32 = 48;
    let mut y_off = 0i32;
    while y_off < BOTTOM_H {
        let h = (BOTTOM_H - y_off).min(BAND);
        let n = SCREEN_W * h as usize;
        let mut c = Canvas::new(&mut buf[..n], SCREEN_W as i32, h, BOTTOM_Y + y_off);
        draw_bottom(&mut c, info);
        flush_band(
            display,
            &buf[..n],
            (BOTTOM_Y + y_off) as u16,
            SCREEN_W as u16,
            h as u16,
        );
        y_off += h;
    }
}

/// Full orb region height for buffer sizing checks.
pub const ORB_REGION_PIXELS: usize = ORB_W * ORB_H;
