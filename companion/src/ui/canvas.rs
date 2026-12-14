// Generic RGB565 canvas in wire byte order (big-endian pixels), used for the
// header and bottom panels. The canvas can be offset vertically so a tall
// panel is drawn band by band into a small buffer.

use super::font::{glyph_for, text_width};

pub const fn rgb(r: u8, g: u8, b: u8) -> u16 {
    ((r as u16 & 0xF8) << 8) | ((g as u16 & 0xFC) << 3) | (b as u16 >> 3)
}

pub fn blend(fg: u16, bg: u16, alpha: u8) -> u16 {
    if alpha == 255 {
        return fg;
    }
    if alpha == 0 {
        return bg;
    }
    let a = alpha as u32;
    let ia = 255 - a;
    let r = ((fg >> 11) as u32 * a + (bg >> 11) as u32 * ia) >> 8;
    let g = (((fg >> 5) & 0x3F) as u32 * a + ((bg >> 5) & 0x3F) as u32 * ia) >> 8;
    let b = ((fg & 0x1F) as u32 * a + (bg & 0x1F) as u32 * ia) >> 8;
    ((r << 11) | (g << 5) | b) as u16
}

pub struct Canvas<'a> {
    buf: &'a mut [u16],
    w: i32,
    h: i32,
    /// Screen y of the first buffer row. Drawing uses screen coordinates.
    oy: i32,
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut [u16], w: i32, h: i32, oy: i32) -> Self {
        Self { buf, w, h, oy }
    }

    #[inline]
    fn ly(&self, y: i32) -> i32 {
        y - self.oy
    }

    #[inline]
    fn idx(&self, x: i32, y: i32) -> Option<usize> {
        let y = self.ly(y);
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            None
        } else {
            Some((y * self.w + x) as usize)
        }
    }

    pub fn clear(&mut self, color: u16) {
        let wire = color.swap_bytes();
        self.buf.fill(wire);
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, color: u16) {
        if let Some(i) = self.idx(x, y) {
            self.buf[i] = color.swap_bytes();
        }
    }

    #[inline]
    pub fn blend_px(&mut self, x: i32, y: i32, color: u16, alpha: u8) {
        if let Some(i) = self.idx(x, y) {
            let bg = self.buf[i].swap_bytes();
            self.buf[i] = blend(color, bg, alpha).swap_bytes();
        }
    }

    /// Fill the horizontal span `[x0, x1)` on a single screen row.
    pub fn hspan(&mut self, x0: i32, x1: i32, y: i32, color: u16) {
        let ly = self.ly(y);
        if ly < 0 || ly >= self.h {
            return;
        }
        let a = x0.max(0);
        let b = x1.min(self.w);
        if b <= a {
            return;
        }
        let wire = color.swap_bytes();
        let row = (ly * self.w) as usize;
        self.buf[row + a as usize..row + b as usize].fill(wire);
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u16) {
        let wire = color.swap_bytes();
        let x0 = x.max(0);
        let x1 = (x + w).min(self.w);
        let y0 = self.ly(y).max(0);
        let y1 = (self.ly(y + h)).min(self.h);
        if x1 <= x0 {
            return;
        }
        for yy in y0..y1 {
            let row = (yy * self.w) as usize;
            self.buf[row + x0 as usize..row + x1 as usize].fill(wire);
        }
    }

    fn in_round_rect(x: i32, y: i32, rx: i32, ry: i32, w: i32, h: i32, r: i32) -> bool {
        if x < rx || y < ry || x >= rx + w || y >= ry + h {
            return false;
        }
        let r = r.min(w / 2).min(h / 2);
        if r <= 0 {
            return true;
        }
        let cx = if x < rx + r {
            rx + r
        } else if x >= rx + w - r {
            rx + w - r - 1
        } else {
            x
        };
        let cy = if y < ry + r {
            ry + r
        } else if y >= ry + h - r {
            ry + h - r - 1
        } else {
            y
        };
        let dx = x - cx;
        let dy = y - cy;
        dx * dx + dy * dy <= r * r
    }

    fn round_span(x: i32, y: i32, w: i32, h: i32, r: i32, sy: i32) -> Option<(i32, i32)> {
        if sy < y || sy >= y + h {
            return None;
        }
        let r = r.min(w / 2).min(h / 2);
        if r <= 0 {
            return Some((x, x + w - 1));
        }
        let ext = if sy < y + r {
            let dy = y + r - sy;
            isqrt(((r * r - dy * dy).max(0)) as u32) as i32
        } else if sy >= y + h - r {
            let dy = sy - (y + h - r - 1);
            isqrt(((r * r - dy * dy).max(0)) as u32) as i32
        } else {
            r
        };
        Some((x + r - ext, x + w - r - 1 + ext))
    }

    pub fn fill_round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, color: u16) {
        let wire = color.swap_bytes();
        let y0 = self.ly(y).max(0);
        let y1 = self.ly(y + h).min(self.h);
        for yy in y0..y1 {
            let sy = yy + self.oy;
            if let Some((xa, xb)) = Self::round_span(x, y, w, h, r, sy) {
                let a = xa.max(0);
                let b = xb.min(self.w - 1);
                if b >= a {
                    let row = (yy * self.w) as usize;
                    self.buf[row + a as usize..=row + b as usize].fill(wire);
                }
            }
        }
    }

    /// Rounded rectangle with a filled body and an inner border ring.
    pub fn round_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        r: i32,
        fill: u16,
        border: u16,
        border_w: i32,
    ) {
        let fill_wire = fill.swap_bytes();
        let border_wire = border.swap_bytes();
        let y0 = self.ly(y).max(0);
        let y1 = self.ly(y + h).min(self.h);
        let iw = w - border_w * 2;
        let ih = h - border_w * 2;
        let ir = (r - border_w).max(0);
        for yy in y0..y1 {
            let sy = yy + self.oy;
            if let Some((xa, xb)) = Self::round_span(x, y, w, h, r, sy) {
                let a = xa.max(0);
                let b = xb.min(self.w - 1);
                if b >= a {
                    let row = (yy * self.w) as usize;
                    self.buf[row + a as usize..=row + b as usize].fill(border_wire);
                }
                if border_w > 0 && iw > 0 && ih > 0 {
                    if let Some((ia, ib)) =
                        Self::round_span(x + border_w, y + border_w, iw, ih, ir, sy)
                    {
                        let a2 = ia.max(0);
                        let b2 = ib.min(self.w - 1);
                        if b2 >= a2 {
                            let row = (yy * self.w) as usize;
                            self.buf[row + a2 as usize..=row + b2 as usize].fill(fill_wire);
                        }
                    }
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, r: i32, color: u16) {
        if r <= 0 {
            return;
        }
        let wire = color.swap_bytes();
        let r2 = r * r;
        for dy in -r..=r {
            let yy = cy + dy;
            let ly = self.ly(yy);
            if ly < 0 || ly >= self.h {
                continue;
            }
            let span = isqrt((r2 - dy * dy).max(0) as u32) as i32;
            let x0 = (cx - span).max(0);
            let x1 = (cx + span + 1).min(self.w);
            if x1 > x0 {
                let row = (ly * self.w) as usize;
                self.buf[row + x0 as usize..row + x1 as usize].fill(wire);
            }
        }
    }

    pub fn fill_circle_alpha(&mut self, cx: i32, cy: i32, r: i32, color: u16, alpha: u8) {
        if r <= 0 {
            return;
        }
        let r2 = r * r;
        for dy in -r..=r {
            let yy = cy + dy;
            let ly = self.ly(yy);
            if ly < 0 || ly >= self.h {
                continue;
            }
            let span = isqrt((r2 - dy * dy).max(0) as u32) as i32;
            for dx in -span..=span {
                let xx = cx + dx;
                if xx >= 0 && xx < self.w {
                    let i = (ly * self.w + xx) as usize;
                    let bg = self.buf[i].swap_bytes();
                    self.buf[i] = blend(color, bg, alpha).swap_bytes();
                }
            }
        }
    }

    pub fn stroke_circle(&mut self, cx: i32, cy: i32, r: i32, thickness: i32, color: u16) {
        if r <= 0 || thickness <= 0 {
            return;
        }
        let ro = r;
        let ri = (r - thickness).max(0);
        let ro2 = ro * ro;
        let ri2 = ri * ri;
        for dy in -ro..=ro {
            let yy = cy + dy;
            let ly = self.ly(yy);
            if ly < 0 || ly >= self.h {
                continue;
            }
            let dy2 = dy * dy;
            let wo = isqrt((ro2 - dy2).max(0) as u32) as i32;
            let mut put = |x: i32| {
                if x >= 0 && x < self.w {
                    self.buf[(ly * self.w + x) as usize] = color.swap_bytes();
                }
            };
            if dy2 >= ri2 {
                for xx in (cx - wo)..=(cx + wo) {
                    put(xx);
                }
            } else {
                let wi = isqrt((ri2 - dy2) as u32) as i32;
                for xx in (cx - wo)..(cx - wi) {
                    put(xx);
                }
                for xx in (cx + wi + 1)..=(cx + wo) {
                    put(xx);
                }
            }
        }
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, thickness: i32, color: u16) {
        let half = (thickness as f32) * 0.5;
        let min_x = (x0 as f32).min(x1 as f32) - half - 1.0;
        let max_x = (x0 as f32).max(x1 as f32) + half + 1.0;
        let min_y = (y0 as f32).min(y1 as f32) - half - 1.0;
        let max_y = (y0 as f32).max(y1 as f32) + half + 1.0;
        let dx = (x1 - x0) as f32;
        let dy = (y1 - y0) as f32;
        let len2 = (dx * dx + dy * dy).max(0.0001);
        let y_start = (libm::floorf(min_y) as i32).max(self.oy);
        let y_end = (libm::ceilf(max_y) as i32).min(self.oy + self.h - 1);
        let x_start = (libm::floorf(min_x) as i32).max(0);
        let x_end = (libm::ceilf(max_x) as i32).min(self.w - 1);
        for yy in y_start..=y_end {
            for xx in x_start..=x_end {
                let px = xx as f32 - x0 as f32;
                let py = yy as f32 - y0 as f32;
                let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
                let ex = px - dx * t;
                let ey = py - dy * t;
                if ex * ex + ey * ey <= half * half {
                    self.put(xx, yy, color);
                }
            }
        }
    }

    /// Stroke an arc from `a0` to `a1` degrees, 0 degrees pointing right and
    /// positive angles going down (screen coordinates).
    pub fn arc(
        &mut self,
        cx: i32,
        cy: i32,
        r: i32,
        thickness: i32,
        a0: i32,
        a1: i32,
        color: u16,
    ) {
        let half = thickness as f32 * 0.5;
        let ro = r + thickness;
        let y_start = (cy - ro).max(self.oy);
        let y_end = (cy + ro).min(self.oy + self.h - 1);
        for yy in y_start..=y_end {
            for xx in (cx - ro).max(0)..=(cx + ro).min(self.w - 1) {
                let dx = (xx - cx) as f32;
                let dy = (yy - cy) as f32;
                let d = libm::sqrtf(dx * dx + dy * dy);
                if (d - r as f32).abs() > half {
                    continue;
                }
                let mut ang = libm::atan2f(dy, dx) * (180.0 / core::f32::consts::PI);
                if ang < 0.0 {
                    ang += 360.0;
                }
                if ang >= a0 as f32 && ang <= a1 as f32 {
                    self.put(xx, yy, color);
                }
            }
        }
    }

    pub fn draw_text(&mut self, text: &str, x: i32, y: i32, scale: i32, color: u16) {
        let mut pen = x;
        for ch in text.chars() {
            self.draw_glyph(ch, pen, y, scale, color);
            pen += glyph_for(ch).adv as i32 * scale;
        }
    }

    pub fn draw_text_centered(&mut self, text: &str, cx: i32, y: i32, scale: i32, color: u16) {
        let w = text_width(text, scale);
        self.draw_text(text, cx - w / 2, y, scale, color);
    }

    pub fn draw_glyph(&mut self, ch: char, x: i32, y: i32, scale: i32, color: u16) {
        let g = glyph_for(ch);
        if g.w == 0 || g.h == 0 {
            return;
        }
        let gx = x + g.xoff as i32 * scale;
        let gy = y + g.yoff as i32 * scale;
        let w = g.w as i32;
        for (row, bits) in g.rows.iter().enumerate() {
            let mask = *bits as u32;
            let mut col = 0;
            while col < w {
                if mask & (1 << (w - 1 - col)) != 0 {
                    let start = col;
                    while col < w && mask & (1 << (w - 1 - col)) != 0 {
                        col += 1;
                    }
                    self.fill_rect(
                        gx + start * scale,
                        gy + row as i32 * scale,
                        (col - start) * scale,
                        scale,
                        color,
                    );
                } else {
                    col += 1;
                }
            }
        }
    }
}

pub fn isqrt(n: u32) -> u32 {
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
