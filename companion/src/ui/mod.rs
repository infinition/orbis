// Screen composition: the animated orb plus a color-coded state strip. The
// strip is language-neutral, so no font or text is required on the screen.

pub mod orb;

use crate::ui::orb::OrbState;

pub const STATUS_Y: u16 = 397;
pub const STATUS_W: usize = 410;
pub const STATUS_H: usize = 7;

const BAR_H: usize = 5;
const BAR_W: usize = 120;

fn state_color(state: OrbState) -> u16 {
    match state {
        OrbState::Idle => 0x8410,       // soft white
        OrbState::Listening => 0x07E0,  // green
        OrbState::Thinking => 0xFD20,   // amber
        OrbState::Speaking => 0xB9FF,   // pink
        OrbState::Offline => 0xC618,    // dim red
        OrbState::Connecting => 0x07FF, // cyan
    }
}

/// Fill the state strip buffer with big-endian RGB565 pixels, ready to be
/// streamed to the panel.
pub fn render_status(state: OrbState, buf: &mut [u16]) {
    buf.fill(0);
    let c = state_color(state).swap_bytes();
    let x0 = (STATUS_W - BAR_W) / 2;
    for row in 1..(1 + BAR_H) {
        let start = row * STATUS_W + x0;
        buf[start..start + BAR_W].fill(c);
    }
}
