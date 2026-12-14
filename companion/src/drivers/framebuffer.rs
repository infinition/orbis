// Single-buffer framebuffer in PSRAM for the CO5300 display.
// 410x502 RGB565 = 411,640 bytes (~402 KB).
// The Orbis animation redraws a fixed region and flushes only that region,
// so a single buffer is enough and saves ~400 KB of PSRAM versus double
// buffering. The background stays black, so partial flushes never tear.

use alloc::vec;
use alloc::vec::Vec;

use crate::board;
use crate::drivers::co5300::Co5300Display;

const WIDTH: usize = board::LCD_WIDTH as usize;
const HEIGHT: usize = board::LCD_HEIGHT as usize;

pub struct Framebuffer {
    buf: Vec<u16>,
}

impl Framebuffer {
    pub fn new() -> Self {
        let buf = vec![0u16; WIDTH * HEIGHT];
        Self { buf }
    }

    pub fn clear(&mut self) {
        self.buf.fill(0);
    }

    pub fn width(&self) -> usize {
        WIDTH
    }

    pub fn height(&self) -> usize {
        HEIGHT
    }

    #[inline(always)]
    pub fn set_pixel(&mut self, x: usize, y: usize, color: u16) {
        if x < WIDTH && y < HEIGHT {
            self.buf[y * WIDTH + x] = color;
        }
    }

    #[inline(always)]
    pub fn get_pixel(&self, x: usize, y: usize) -> u16 {
        if x < WIDTH && y < HEIGHT {
            self.buf[y * WIDTH + x]
        } else {
            0
        }
    }

    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: u16) {
        let x0 = x.min(WIDTH);
        let x1 = (x + w).min(WIDTH);
        let y0 = y.min(HEIGHT);
        let y1 = (y + h).min(HEIGHT);
        for row in y0..y1 {
            let start = row * WIDTH + x0;
            let end = row * WIDTH + x1;
            self.buf[start..end].fill(color);
        }
    }

    pub fn buffer_mut(&mut self) -> &mut [u16] {
        &mut self.buf
    }

    /// Flush only a rectangular region, aligned to even boundaries. This is
    /// the fast path used by the animation: a ~300x300 region streams in a
    /// few milliseconds, leaving headroom for smooth motion.
    pub fn flush_region(&self, display: &mut Co5300Display, x: u16, y: u16, w: u16, h: u16) {
        if w == 0 || h == 0 {
            return;
        }
        let mut x0 = (x as usize).min(WIDTH.saturating_sub(1));
        let mut y0 = (y as usize).min(HEIGHT.saturating_sub(1));
        let mut x1 = ((x as usize).saturating_add(w as usize)).min(WIDTH);
        let mut y1 = ((y as usize).saturating_add(h as usize)).min(HEIGHT);

        x0 &= !1;
        y0 &= !1;
        if x1 & 1 != 0 && x1 < WIDTH {
            x1 += 1;
        }
        if y1 & 1 != 0 && y1 < HEIGHT {
            y1 += 1;
        }
        if x1 <= x0 {
            x1 = (x0 + 2).min(WIDTH);
        }
        if y1 <= y0 {
            y1 = (y0 + 2).min(HEIGHT);
        }

        let flush_w = (x1 - x0).max(2).min(WIDTH - x0);
        let flush_h = (y1 - y0).max(2).min(HEIGHT - y0);

        display.set_addr_window(x0 as u16, y0 as u16, flush_w as u16, flush_h as u16);
        display.bus_mut().begin_pixels();
        for row in y0..(y0 + flush_h) {
            let start = row * WIDTH + x0;
            let end = start + flush_w;
            display.bus_mut().stream_pixels(&self.buf[start..end]);
        }
        display.bus_mut().end_pixels();
    }

    /// Flush the entire framebuffer.
    pub fn flush(&self, display: &mut Co5300Display) {
        display.set_addr_window(0, 0, WIDTH as u16, HEIGHT as u16);
        display.bus_mut().write_pixels(&self.buf);
    }
}
