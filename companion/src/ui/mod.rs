// Screen composition: the animated orb plus a color-coded state strip. The
// strip is language-neutral, so no font or text is required on the screen.

pub mod orb;

use crate::drivers::framebuffer::Framebuffer;
use crate::ui::orb::OrbState;

const BAR_Y: usize = 398;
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

/// Draw the state strip under the orb. Returns the strip dirty region.
pub fn draw_status(fb: &mut Framebuffer, state: OrbState) -> (u16, u16, u16, u16) {
    fb.fill_rect(0, BAR_Y - 1, 410, BAR_H + 2, 0);
    let c = state_color(state);
    let x0 = (410 - BAR_W) / 2;
    fb.fill_rect(x0, BAR_Y, BAR_W, BAR_H, c);
    (0, (BAR_Y - 1) as u16, 410, (BAR_H + 2) as u16)
}
