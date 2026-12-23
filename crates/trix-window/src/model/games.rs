//! What a game has of its own, in the words the Settings page has for it.
//!
//! The rows are the usual ones: a game's page and the page with everything show the
//! same setting in the same way.

use serde_json::Value;
use trix_proto::{GAME_SETTINGS, Game};

use super::settings::{Choice, Config, Control, Row, TIERS, row_of};

/// What Trix takes for a name.
pub const LONGEST_NAME: usize = 100;

/// Stands under a game that is on the list for its name only.
const NOTHING: &str = "Nothing of its own, only its name on the clips";

/// What can be different for a game, in the order its page has.
pub fn rows() -> impl Iterator<Item = &'static Row> {
    GAME_SETTINGS.into_iter().filter_map(row_of)
}

/// What the game is recorded with: the usual settings, and its own laid over them.
pub fn in_force(usual: &Config, game: &Game) -> Config {
    let mut config = usual.clone();
    config.extend(game.settings.clone());
    config
}

/// "60 s · 120 fps · Extra high · Microphone 140": all it has of its own.
pub fn summary(game: &Game) -> String {
    let own = rows().filter_map(|row| Some(in_short(row, game.settings.get(row.key)?)));
    let own: Vec<_> = own.collect();
    if own.is_empty() { NOTHING.to_string() } else { own.join(" · ") }
}

/// Stands under the name of a row on a game's page. As long as the game has no value
/// of its own there, the control beside it shows the usual one.
pub fn standing(row: &Row, usual: &Config, game: &Game) -> String {
    match usual.get(row.key) {
        Some(value) if game.settings.contains_key(row.key) => {
            format!("Default is {}", in_words(row, value))
        }
        _ => "Default".to_string(),
    }
}

/// A value as its control shows it.
fn in_words(row: &Row, value: &Value) -> String {
    let number = value.as_u64().unwrap_or_default();
    match row.control {
        Control::Number(range) => format!("{number} {}", range.unit),
        Control::Bitrate(range) => match name_of(number) {
            Some(name) => format!("{name} · {number} {}", range.unit),
            None => format!("{number} {}", range.unit),
        },
        Control::Segments(choices) | Control::List(choices) => label(choices, value),
        _ => number.to_string(),
    }
}

/// A value without the name of its row beside it.
fn in_short(row: &Row, value: &Value) -> String {
    let number = value.as_u64().unwrap_or_default();
    match row.control {
        Control::Level => format!("{} {number}", row.name),
        Control::Bitrate(_) if let Some(name) = name_of(number) => name.to_string(),
        // On its own it would pass for the bitrate.
        Control::Number(_) if row.key == "max_bitrate_kbps" => match number {
            0 => "Peak 1.5×".to_string(),
            _ => format!("Peak {}", in_words(row, value)),
        },
        _ => in_words(row, value),
    }
}

fn name_of(kbps: u64) -> Option<&'static str> {
    TIERS.iter().find(|(tier, _)| u64::from(*tier) == kbps).map(|(_, name)| *name)
}

/// One that nobody knows here is shown as it is.
fn label(choices: &[Choice], value: &Value) -> String {
    let value = value.as_str().unwrap_or_default();
    choices.iter().find(|choice| choice.value == value).map_or(value, |choice| choice.label).into()
}

/// The letter that stands for a game without a picture.
pub fn letter(name: &str) -> String {
    let first = name.chars().find(|letter| letter.is_alphanumeric());
    first.map_or_else(|| "?".to_string(), |letter| letter.to_uppercase().collect())
}

/// What a game may be called: one line of text, and not too long. `None` if nothing
/// is left of it.
pub fn name(typed: &str) -> Option<String> {
    let line: String = typed.chars().filter(|letter| !letter.is_control()).collect();
    let name: String = line.trim().chars().take(LONGEST_NAME).collect();
    (!name.is_empty()).then(|| name.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::preferences::sample;
    use crate::model::settings::memory;

    fn game(settings: Value) -> Game {
        let settings = serde_json::from_value(settings).unwrap();
        Game {
            exe: "cs2.exe".into(),
            name: "Counter-Strike 2".into(),
            path: String::new(),
            settings,
        }
    }

    #[test]
    fn everything_a_game_can_have_is_on_its_page() {
        let keys: Vec<_> = rows().map(|row| row.key).collect();
        assert_eq!(keys, GAME_SETTINGS);
    }

    /// Whoever looks at the list sees all of it at a glance.
    #[test]
    fn a_game_says_what_it_has_of_its_own() {
        let says = |settings| summary(&game(settings));
        let much =
            json!({ "mic_volume": 140, "fps": 120, "replay_seconds": 60, "bitrate_kbps": 20_000 });
        assert_eq!(says(much), "60 s · 120 fps · Extra high · Microphone 140");
        assert_eq!(says(json!({ "capture_method": "dd" })), "Desktop Duplication");
        assert_eq!(says(json!({ "bitrate_kbps": 12_000 })), "12000 kbps");
        let peak = json!({ "max_bitrate_kbps": 30_000, "rate_control": "cbr", "system_volume": 0 });
        assert_eq!(says(peak), "Peak 30000 kbps · CBR · PC sound 0");
        assert_eq!(says(json!({ "max_bitrate_kbps": 0 })), "Peak 1.5×");
        assert_eq!(says(json!({})), "Nothing of its own, only its name on the clips");
        assert_eq!(says(json!({ "monitor_index": 1 })), says(json!({})), "that is no game's own");
    }

    #[test]
    fn a_row_says_what_the_game_would_follow() {
        let mut usual = sample();
        let says = |key: &str, usual: &Config, settings: Value| {
            standing(row_of(key).unwrap(), usual, &game(settings))
        };
        assert_eq!(says("fps", &usual, json!({ "mic_volume": 1 })), "Default");
        let own = json!({
            "replay_seconds": 60, "fps": 120, "bitrate_kbps": 20_000, "max_bitrate_kbps": 1,
            "rate_control": "cbr", "capture_method": "dd", "system_volume": 1, "mic_volume": 1,
        });
        for (key, words) in [
            ("replay_seconds", "Default is 15 s"),
            ("fps", "Default is 60 fps"),
            ("bitrate_kbps", "Default is Medium · 8000 kbps"),
            ("max_bitrate_kbps", "Default is 0 kbps"),
            ("rate_control", "Default is VBR"),
            ("capture_method", "Default is Automatic"),
            ("system_volume", "Default is 100"),
            ("mic_volume", "Default is 100"),
        ] {
            assert_eq!(says(key, &usual, own.clone()), words);
        }
        usual.insert("bitrate_kbps".into(), json!(9500));
        usual.insert("capture_method".into(), json!("magic"));
        assert_eq!(says("bitrate_kbps", &usual, own.clone()), "Default is 9500 kbps");
        assert_eq!(says("capture_method", &usual, own.clone()), "Default is magic");
        assert_eq!(says("fps", &Config::new(), own), "Default", "nobody has said what it is");
    }

    /// The memory it takes is worked out from what counts for the game.
    #[test]
    fn its_own_settings_lie_over_the_usual_ones() {
        let config =
            in_force(&sample(), &game(json!({ "replay_seconds": 60, "bitrate_kbps": 20_000 })));
        assert_eq!((&config["fps"], &config["replay_seconds"]), (&json!(60), &json!(60)));
        assert_eq!(memory(&config), "≈ 169.6\u{a0}MB of RAM · at most 248.4\u{a0}MB");
    }

    #[test]
    fn a_game_without_a_picture_has_a_letter() {
        assert_eq!(letter("Counter-Strike 2"), "C");
        assert_eq!(letter("  «7 Days to Die»"), "7");
        assert_eq!(letter("ınce"), "I");
        assert_eq!(letter("…"), "?");
    }

    #[test]
    fn a_name_is_one_line_and_not_too_long() {
        assert_eq!(name("  Ağır Çekim\n"), Some("Ağır Çekim".to_string()));
        assert_eq!(name(" \t "), None);
        let long = name(&"ş".repeat(300)).unwrap();
        assert_eq!(long.chars().count(), LONGEST_NAME);
    }

    /// The recorder is the one who refuses.
    #[test]
    fn the_longest_name_is_the_recorders() {
        let theirs = include_str!("../../../trix-daemon/src/games.rs");
        assert!(theirs.contains(&format!("LONGEST_NAME: usize = {LONGEST_NAME};")));
    }
}
