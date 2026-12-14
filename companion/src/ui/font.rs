// Bitmap text helpers built on the generated Ubuntu-Light glyph table.
// Line layout wraps on spaces and keeps only the newest lines, which is what
// the streaming reply panel needs.

use super::font_data::{Glyph, GLYPHS, LINE_H};

/// Extra vertical advance added between wrapped lines, in font pixels.
pub const LINE_GAP: i32 = 2;

pub fn line_height(scale: i32) -> i32 {
    (LINE_H as i32 + LINE_GAP) * scale
}

fn lookup(ch: char) -> Option<&'static Glyph> {
    let key = ch as u32;
    GLYPHS
        .binary_search_by_key(&key, |g| g.ch as u32)
        .ok()
        .map(|i| &GLYPHS[i])
}

/// Resolve a character to a glyph, folding typographic fallbacks.
pub fn glyph_for(ch: char) -> &'static Glyph {
    if let Some(g) = lookup(ch) {
        return g;
    }
    let mapped = match ch {
        '\u{2014}' | '\u{2013}' | '\u{2212}' => '-',
        '\u{2019}' | '\u{2018}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        '\u{a0}' | '\u{202f}' | '\t' => ' ',
        _ => '?',
    };
    lookup(mapped).unwrap_or(&GLYPHS[0])
}

pub fn char_advance(ch: char, scale: i32) -> i32 {
    glyph_for(ch).adv as i32 * scale
}

pub fn text_width(s: &str, scale: i32) -> i32 {
    s.chars().map(|c| char_advance(c, scale)).sum()
}

#[derive(Clone, Copy, Default)]
pub struct Line {
    pub start: usize,
    pub end: usize,
}

fn push_line(out: &mut [Line; 8], count: &mut usize, start: usize, end: usize) {
    if *count == out.len() {
        out.copy_within(1.., 0);
        *count -= 1;
    }
    out[*count] = Line { start, end };
    *count += 1;
}

/// Wrap `text` to `max_w` pixels and keep the last `out.len()` lines.
/// Returned lines are ordered oldest to newest.
pub fn wrap_tail(text: &str, max_w: i32, scale: i32, out: &mut [Line; 8]) -> usize {
    let mut count = 0usize;
    let mut start = 0usize;
    let mut width = 0i32;
    // Candidate break: line ends before the space, next line starts after it.
    let mut break_at: Option<(usize, usize)> = None;

    for (i, ch) in text.char_indices() {
        if ch == '\n' || ch == '\r' {
            push_line(out, &mut count, start, i);
            start = i + ch.len_utf8();
            width = 0;
            break_at = None;
            continue;
        }
        let cw = char_advance(ch, scale);
        if width + cw > max_w && i > start {
            if let Some((line_end, next_start)) = break_at {
                push_line(out, &mut count, start, line_end);
                width = text[next_start..i]
                    .chars()
                    .map(|c| char_advance(c, scale))
                    .sum();
                start = next_start;
                break_at = None;
            } else {
                push_line(out, &mut count, start, i);
                start = i;
                width = 0;
            }
        }
        width += cw;
        if ch == ' ' && i > start {
            break_at = Some((i, i + ch.len_utf8()));
        }
    }
    if start <= text.len() {
        let mut end = text.len();
        while end > start && matches!(text.as_bytes()[end - 1], b' ' | b'\r' | b'\n') {
            end -= 1;
        }
        if end > start || count == 0 {
            push_line(out, &mut count, start, end);
        }
    }
    count
}
