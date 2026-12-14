// Orbis WebSocket protocol helpers: a minimal JSON field extractor and the
// session state tracked by the firmware. JSON keys are ASCII so parsing is
// a plain byte scan with no allocation.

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

fn find_value<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let key = key.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j] != b'"' {
            j += 1;
        }
        if j >= bytes.len() {
            return None;
        }
        // Only accept the quoted token when it is followed by ':' (a key),
        // not when it is itself a string value such as "state" in
        // {"type":"state","state":"idle"}.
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
            let mut q = start;
            while q < bytes.len() && bytes[q] != b'"' {
                q += 1;
            }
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
