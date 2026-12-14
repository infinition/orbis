// User-facing strings for the companion screen. The language is chosen at
// build time from ORBIS_LANG, with French as the default.

use super::orb::OrbState;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

pub fn lang() -> Lang {
    match option_env!("ORBIS_LANG") {
        Some("en") => Lang::En,
        _ => Lang::Fr,
    }
}

pub fn status_label(state: OrbState) -> &'static str {
    match (lang(), state) {
        (Lang::Fr, OrbState::Idle) => "En veille",
        (Lang::Fr, OrbState::Listening) => "J'écoute",
        (Lang::Fr, OrbState::Thinking) => "Je réfléchis",
        (Lang::Fr, OrbState::Speaking) => "Je parle",
        (Lang::Fr, OrbState::Offline) => "Hors ligne",
        (Lang::Fr, OrbState::Connecting) => "Connexion",
        (Lang::En, OrbState::Idle) => "Idle",
        (Lang::En, OrbState::Listening) => "Listening",
        (Lang::En, OrbState::Thinking) => "Thinking",
        (Lang::En, OrbState::Speaking) => "Speaking",
        (Lang::En, OrbState::Offline) => "Offline",
        (Lang::En, OrbState::Connecting) => "Connecting",
    }
}

pub fn caption(state: OrbState, sleeping: bool) -> &'static str {
    if sleeping && matches!(state, OrbState::Idle | OrbState::Listening) {
        return match lang() {
            Lang::Fr => "Je veille. Dis mon nom.",
            Lang::En => "I am listening. Say my name.",
        };
    }
    match (lang(), state) {
        (Lang::Fr, OrbState::Idle) => "Je t'écoute quand tu veux.",
        (Lang::Fr, OrbState::Listening) => "Parle, je suis là.",
        (Lang::Fr, OrbState::Thinking) => "Je cherche la meilleure réponse.",
        (Lang::Fr, OrbState::Speaking) => "Je te réponds.",
        (Lang::Fr, OrbState::Offline) => "Je n'arrive plus à joindre le serveur.",
        (Lang::Fr, OrbState::Connecting) => "Je me connecte au serveur.",
        (Lang::En, OrbState::Idle) => "I am here whenever you are ready.",
        (Lang::En, OrbState::Listening) => "Go ahead, I am listening.",
        (Lang::En, OrbState::Thinking) => "Looking for the best answer.",
        (Lang::En, OrbState::Speaking) => "Here is my answer.",
        (Lang::En, OrbState::Offline) => "I cannot reach the server.",
        (Lang::En, OrbState::Connecting) => "Connecting to the server.",
    }
}

pub fn wake_cue() -> &'static str {
    match lang() {
        Lang::Fr => "Oui, je t'écoute.",
        Lang::En => "Yes, I am listening.",
    }
}

pub fn text_placeholder() -> &'static str {
    match lang() {
        Lang::Fr => "Le texte des réponses s'affiche ici.",
        Lang::En => "Replies appear here as text.",
    }
}

pub fn user_label() -> &'static str {
    match lang() {
        Lang::Fr => "Vous",
        Lang::En => "You",
    }
}

pub fn assistant_label() -> &'static str {
    "Orbis"
}

pub fn battery_unknown() -> &'static str {
    "--%"
}
