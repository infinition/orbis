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
pub const HEADER_H: i32 = 66;
pub const BOTTOM_Y: i32 = 362;
pub const BOTTOM_H: i32 = 137;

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
const C_LISTEN: u16 = rgb(0x5c, 0xd6, 0x8e);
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
    pub user_text: &'a str,
    pub text: &'a str,
    /// True once the assistant reply exists for this turn, even while its
    /// words are still hidden waiting for the matching speech.
    pub reply_present: bool,
    pub active_listen: bool,
    pub wake_cue: bool,
    pub level: u8,
    pub mic_level: u8,
    pub t: u32,
    pub followup_ms: u32,
}

// Hit boxes for the two header buttons.
pub fn silent_button_hit(x: u16, y: u16) -> bool {
    x >= 64 && x <= 116 && y >= 14 && y <= 66
}

pub fn mic_button_hit(x: u16, y: u16) -> bool {
    x >= 294 && x <= 346 && y >= 14 && y <= 66
}

fn state_color(state: OrbState, active_listen: bool) -> u16 {
    match state {
        OrbState::Idle => C_TEXT_SOFT,
        OrbState::Listening => {
            if active_listen {
                C_LISTEN
            } else {
                C_ORANGE
            }
        }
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
    let (lx, ly_btn) = (70, 20);
    let (lfill, lborder) = if info.silent {
        (C_PANEL_ACTIVE, C_ORANGE)
    } else {
        (C_PANEL_SOFT, C_LINE)
    };
    c.round_rect(lx, ly_btn, 40, 40, 12, lfill, lborder, if info.silent { 2 } else { 1 });
    let icon_col = if info.silent { C_ORANGE } else { C_TEXT_SOFT };
    let lcx = lx + 20;
    let lcy = ly_btn + 20;
    draw_speaker_icon(c, lcx, lcy, icon_col);
    if info.silent {
        c.line(lcx - 8, lcy + 8, lcx + 8, lcy - 8, 3, C_ORANGE);
    } else {
        arc_wrapped(c, lcx + 2, lcy, 5, 2, -45, 45, C_ACCENT);
        arc_wrapped(c, lcx + 2, lcy, 9, 2, -45, 45, C_ACCENT);
    }

    // Right button: microphone / wake listening toggle.
    let rx = 300;
    let (rfill, rborder) = if info.mic_on {
        (C_PANEL_ACTIVE, C_ACCENT)
    } else {
        (C_PANEL_SOFT, C_LINE)
    };
    c.round_rect(rx, ly_btn, 40, 40, 12, rfill, rborder, if info.mic_on { 2 } else { 1 });
    let mic_col = if info.mic_on { C_ACCENT } else { C_MUTED };
    let rcx = rx + 20;
    let rcy = ly_btn + 20;
    draw_mic_icon(c, rcx, rcy, mic_col, rfill);
    if !info.mic_on {
        c.line(rcx - 9, rcy + 9, rcx + 9, rcy - 9, 3, C_MUTED);
    }

    // Center indicators: WiFi, Orbis server, battery.
    let wifi_col = match info.wifi {
        WifiStatus::Up => C_GREEN,
        WifiStatus::Connecting => C_AMBER,
        WifiStatus::Down => C_DANGER,
    };
    draw_wifi_icon(c, 150, 32, wifi_col);

    let srv_col = match info.server {
        ServerStatus::Ready => C_GREEN,
        ServerStatus::Connecting => C_AMBER,
        ServerStatus::Offline => C_DANGER,
    };
    draw_server_icon(c, 186, 35, srv_col, C_BG);

    let pct = info.battery_pct;
    let col = pct.map_or(C_MUTED, |p| battery_color(p, info.charging));
    // Battery outline + nub.
    c.fill_round_rect(212, 29, 26, 15, 4, C_MUTED);
    c.fill_rect(238, 33, 4, 7, C_MUTED);
    c.fill_rect(215, 32, 20, 9, C_BG);
    if let Some(p) = pct {
        let lw = (20 * p as i32 + 50) / 100;
        if lw > 0 {
            c.fill_rect(215, 32, lw.clamp(1, 20), 9, col);
        }
    }
    if info.charging {
        // Small bolt over the battery.
        let bolt = [
            (227.0, 30.0),
            (221.0, 37.0),
            (225.0, 37.0),
            (224.0, 43.0),
            (231.0, 35.0),
            (227.0, 35.0),
        ];
        fill_poly(c, &bolt, C_AMBER);
    }
    let label = match pct {
        Some(p) => format!("{}%", p),
        None => alloc::string::String::from(strings::battery_unknown()),
    };
    c.draw_text(&label, 248, 26, 2, C_TEXT_SOFT);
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

const TXT_X: i32 = 25;
const TXT_W: i32 = 360;
const TXT_ADV: i32 = 26;

fn draw_tail_lines(c: &mut Canvas, body: &str, y: i32, max_lines: usize, color: u16) -> i32 {
    let mut lines: [Line; 8] = [Line::default(); 8];
    let n = wrap_tail(body, TXT_W, 2, &mut lines);
    let shown = n.min(max_lines);
    let mut yy = y;
    for i in (n - shown)..n {
        let line = lines[i];
        let text = &body[line.start..line.end];
        c.draw_text(text, TXT_X, yy, 2, color);
        yy += TXT_ADV;
    }
    yy
}

/// Fill a bottom-anchored panel whose lower corners follow the 111 px glass
/// rounding with a 3 px margin. Top corners use a small radius.
fn draw_panel_shape(
    c: &mut Canvas,
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    r_top: f32,
    r_bot: f32,
    color: u16,
) {
    let top_cy = y0 as f32 + r_top;
    let bot_cy = y1 as f32 - r_bot;
    for y in y0..y1 {
        let yc = y as f32 + 0.5;
        let (mut left, mut right) = (x0 as f32, x1 as f32);
        if yc < top_cy {
            let d = top_cy - yc;
            let off = libm::sqrtf((r_top * r_top - d * d).max(0.0));
            left = x0 as f32 + r_top - off;
            right = x1 as f32 - r_top + off;
        } else if yc > bot_cy {
            let d = yc - bot_cy;
            let off = libm::sqrtf((r_bot * r_bot - d * d).max(0.0));
            left = x0 as f32 + r_bot - off;
            right = x1 as f32 - r_bot + off;
        }
        let xa = libm::ceilf(left - 0.5) as i32;
        let xb = libm::ceilf(right - 0.5) as i32;
        c.hspan(xa, xb, y, color);
    }
}

fn draw_indicator(c: &mut Canvas, info: &BottomInfo) {
    if info.followup_ms > 0 {
        let x = 56;
        let w = 298;
        let by = BOTTOM_Y + 115;
        c.fill_round_rect(x, by, w, 6, 3, C_LINE);
        let frac = (info.followup_ms.min(8000) as i32) * w / 8000;
        if frac > 3 {
            c.fill_round_rect(x, by, frac, 6, 3, C_ACCENT);
        }
    } else if info.state == OrbState::Listening && info.active_listen && !info.sleeping {
        draw_equalizer(c, 205, BOTTOM_Y + 130, info.mic_level, info.t, C_LISTEN);
    } else if info.state == OrbState::Speaking && !info.sleeping {
        draw_equalizer(c, 205, BOTTOM_Y + 130, info.level, info.t, C_ORANGE);
    } else if info.state == OrbState::Thinking {
        draw_thinking_dots(c, 205, BOTTOM_Y + 120, info.t);
    }
}

fn draw_bottom(c: &mut Canvas, info: &BottomInfo) {
    c.clear(C_BG);
    // Panel edge follows the glass rounding, 3 px inside the bezel opening.
    draw_panel_shape(c, 3, 407, BOTTOM_Y, BOTTOM_Y + BOTTOM_H, 20.0, 108.0, C_LINE);
    draw_panel_shape(
        c,
        4,
        406,
        BOTTOM_Y + 1,
        BOTTOM_Y + BOTTOM_H - 1,
        19.0,
        107.0,
        C_PANEL,
    );

    let has_user = !info.user_text.is_empty();
    let has_reply = info.reply_present;

    if !has_user && !has_reply {
        if info.silent {
            let body = strings::text_placeholder();
            let mut lines: [Line; 8] = [Line::default(); 8];
            let n = wrap_tail(body, TXT_W, 2, &mut lines);
            let shown = n.min(4);
            let lh = line_height(2);
            let total = shown as i32 * lh;
            let mut y = BOTTOM_Y + (BOTTOM_H - total) / 2 + 2;
            for i in (n - shown)..n {
                let line = lines[i];
                let text = &body[line.start..line.end];
                c.draw_text(text, TXT_X, y, 2, C_MUTED);
                y += lh;
            }
            return;
        }
        let label_state = if info.sleeping {
            OrbState::Idle
        } else {
            info.state
        };
        let label = strings::status_label(label_state);
        let label_col = state_color(label_state, info.active_listen);
        c.draw_text_centered(label, 205, BOTTOM_Y + 16, 2, label_col);

        let caption = if info.wake_cue && info.state == OrbState::Listening && !info.sleeping {
            strings::wake_cue()
        } else {
            strings::caption(info.state, info.sleeping)
        };
        let mut lines: [Line; 8] = [Line::default(); 8];
        let n = wrap_tail(caption, TXT_W, 2, &mut lines).min(2);
        let mut y = BOTTOM_Y + 50;
        for i in 0..n {
            let line = lines[i];
            let text = &caption[line.start..line.end];
            c.draw_text_centered(text, 205, y, 2, C_TEXT_SOFT);
            y += 28;
        }
        draw_indicator(c, info);
        return;
    }

    // Transcript layout: the user's live words and the assistant reply stay
    // visible together, whatever the voice state or speaker mode.
    let mut y = BOTTOM_Y + 4;
    if has_reply {
        if has_user {
            c.draw_text(strings::user_label(), TXT_X, y, 1, C_LISTEN);
            y += 11;
            draw_tail_lines(c, info.user_text, y, 1, C_TEXT_SOFT);
            y += 27;
        }
        c.draw_text(strings::assistant_label(), TXT_X, y, 1, C_ORANGE);
        y += 11;
        draw_tail_lines(c, info.text, y, 2, C_TEXT);
    } else {
        c.draw_text(strings::user_label(), TXT_X, y, 1, C_LISTEN);
        y += 11;
        draw_tail_lines(c, info.user_text, y, 3, C_TEXT);
    }
    draw_indicator(c, info);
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
    const BAND: i32 = 23;
    let mut y_off = 0i32;
    while y_off < HEADER_H {
        let h = (HEADER_H - y_off).min(BAND);
        let n = SCREEN_W * h as usize;
        let mut c = Canvas::new(&mut buf[..n], SCREEN_W as i32, h, y_off);
        draw_header(&mut c, info);
        flush_band(display, &buf[..n], y_off as u16, SCREEN_W as u16, h as u16);
        y_off += h;
    }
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

/// Redraw only the bottom indicator strip while the panel content is steady.
pub fn render_bottom_strip_to_display(display: &mut Co5300Display, buf: &mut [u16], info: &BottomInfo) {
    const STRIP_Y: i32 = BOTTOM_Y + 108;
    let h = BOTTOM_Y + BOTTOM_H - STRIP_Y;
    let n = SCREEN_W * h as usize;
    let mut c = Canvas::new(&mut buf[..n], SCREEN_W as i32, h, STRIP_Y);
    draw_bottom(&mut c, info);
    flush_band(display, &buf[..n], STRIP_Y as u16, SCREEN_W as u16, h as u16);
}

/// Full orb region height for buffer sizing checks.
pub const ORB_REGION_PIXELS: usize = ORB_W * ORB_H;
