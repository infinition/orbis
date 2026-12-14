// Orbis WebSocket protocol helpers: a minimal JSON field extractor and the
// session state tracked by the firmware. JSON keys are ASCII so parsing is
// a plain byte scan with no allocation for short fields.

use alloc::vec::Vec;

use crate::ui::orb::OrbState;

pub fn json_str<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    find_value(s, key)
}

pub fn json_u32(s: &str, key: &str) -> Option<u32> {
    find_value(s, key).and_then(|v| v.parse::<u32>().ok())
}

pub fn json_bool(s: &str, key: &str) -> Option<bool> {
    find_value(s, key).map(|v| v == "true")
}

/// Extract and unescape a JSON string value into UTF-8 bytes.
pub fn json_text(s: &str, key: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    let key_bytes = key.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let end = skip_string(bytes, i)?;
        let is_key = &bytes[i + 1..end] == key_bytes;
        let mut colon = end + 1;
        while colon < bytes.len() && bytes[colon] == b' ' {
            colon += 1;
        }
        if !is_key || colon >= bytes.len() || bytes[colon] != b':' {
            i = end + 1;
            continue;
        }
        let mut p = colon + 1;
        while p < bytes.len() && bytes[p] == b' ' {
            p += 1;
        }
        if p >= bytes.len() || bytes[p] != b'"' {
            return None;
        }
        let v_end = skip_string(bytes, p)?;
        return Some(unescape(&bytes[p + 1..v_end]));
    }
    None
}

/// Index of the closing quote of the string starting at `start` (the opening
/// quote), skipping escaped characters.
fn skip_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn find_value<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let key = key.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let j = skip_string(bytes, i)?;
        let is_key = &bytes[i + 1..j] == key;
        let mut colon = j + 1;
        while colon < bytes.len() && bytes[colon] == b' ' {
            colon += 1;
        }
        if !is_key || colon >= bytes.len() || bytes[colon] != b':' {
            i = j + 1;
            continue;
        }
        let mut p = colon + 1;
        while p < bytes.len() && bytes[p] == b' ' {
            p += 1;
        }
        if p >= bytes.len() {
            return None;
        }
        if bytes[p] == b'"' {
            let start = p + 1;
            let q = skip_string(bytes, p)?;
            return Some(&s[start..q]);
        }
        let start = p;
        let mut q = p;
        while q < bytes.len() && bytes[q] != b',' && bytes[q] != b'}' {
            q += 1;
        }
        return Some(s[start..q].trim());
    }
    None
}

fn push_utf8(out: &mut Vec<u8>, cp: u32) {
    if cp < 0x80 {
        out.push(cp as u8);
    } else if cp < 0x800 {
        out.push(0xC0 | (cp >> 6) as u8);
        out.push(0x80 | (cp & 0x3F) as u8);
    } else if cp < 0x10000 {
        out.push(0xE0 | (cp >> 12) as u8);
        out.push(0x80 | ((cp >> 6) & 0x3F) as u8);
        out.push(0x80 | (cp & 0x3F) as u8);
    } else {
        out.push(0xF0 | (cp >> 18) as u8);
        out.push(0x80 | ((cp >> 12) & 0x3F) as u8);
        out.push(0x80 | ((cp >> 6) & 0x3F) as u8);
        out.push(0x80 | (cp & 0x3F) as u8);
    }
}

fn hex4(bytes: &[u8], at: usize) -> Option<u32> {
    if at + 4 > bytes.len() {
        return None;
    }
    let mut v = 0u32;
    for &b in &bytes[at..at + 4] {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        v = (v << 4) | d as u32;
    }
    Some(v)
}

fn unescape(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0usize;
    while i < raw.len() {
        let b = raw[i];
        if b != b'\\' || i + 1 >= raw.len() {
            out.push(b);
            i += 1;
            continue;
        }
        let e = raw[i + 1];
        i += 2;
        match e {
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'/' => out.push(b'/'),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0C),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'u' => {
                if let Some(cp) = hex4(raw, i) {
                    i += 4;
                    let cp = if (0xD800..0xDC00).contains(&cp)
                        && i + 6 <= raw.len()
                        && raw[i] == b'\\'
                        && raw[i + 1] == b'u'
                    {
                        if let Some(lo) = hex4(raw, i + 2) {
                            if (0xDC00..0xE000).contains(&lo) {
                                i += 6;
                                0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00)
                            } else {
                                0xFFFD
                            }
                        } else {
                            0xFFFD
                        }
                    } else if (0xD800..0xE000).contains(&cp) {
                        0xFFFD
                    } else {
                        cp
                    };
                    push_utf8(&mut out, cp);
                } else {
                    out.push(b'?');
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Map a server state string plus connection flag to the visual orb state.
pub fn state_from_server(s: &str, connected: bool) -> OrbState {
    if !connected {
        return OrbState::Offline;
    }
    match s {
        "listening" => OrbState::Listening,
        "thinking" => OrbState::Thinking,
        "speaking" => OrbState::Speaking,
        _ => OrbState::Idle,
    }
}

/// Per-connection turn state.
pub struct Session {
    pub turn_id: u32,
    pub followup: bool,
    pub mic_active: bool,
    pub wake_mode: bool,
}

impl Session {
    pub fn new(wake_mode: bool) -> Self {
        Session {
            turn_id: 0,
            followup: false,
            mic_active: false,
            wake_mode,
        }
    }
}
