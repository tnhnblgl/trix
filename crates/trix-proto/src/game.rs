//! A game that is recorded with settings of its own, as it goes over the pipe
//! and stands in the recorder's list.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The settings a game can have of its own, by the names `config.get` has for
/// them. All others are the same for every game.
pub const GAME_SETTINGS: [&str; 8] = [
    "replay_seconds",
    "fps",
    "bitrate_kbps",
    "max_bitrate_kbps",
    "rate_control",
    "capture_method",
    "system_volume",
    "mic_volume",
];

/// One game of the list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Game {
    /// The file name of its program, `cs2.exe`. A list has one game for each.
    pub exe: String,
    /// What it is called. Its clips are named after it.
    pub name: String,
    /// Where the program was when the game was added, for its icon only. A game
    /// that has moved to another drive is still the same game.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// The values it has of its own, by the names in [`GAME_SETTINGS`]. It
    /// follows the usual settings in everything that is not here.
    #[serde(default)]
    pub settings: Map<String, Value>,
}

impl Game {
    /// Whether `exe` is the program of this game.
    pub fn is(&self, exe: &str) -> bool {
        same_program(&self.exe, exe)
    }
}

/// Whether two file names are the same to Windows, which takes `CS2.exe` and
/// `cs2.exe` for one file.
pub fn same_program(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Published names, and the shape every client reads.
    #[test]
    fn a_game_on_the_wire() {
        let game = Game {
            exe: "cs2.exe".to_string(),
            name: "Counter-Strike 2".to_string(),
            path: r"D:\Steam\cs2.exe".to_string(),
            settings: Map::from_iter([("fps".to_string(), json!(120))]),
        };
        let wire = json!({
            "exe": "cs2.exe",
            "name": "Counter-Strike 2",
            "path": r"D:\Steam\cs2.exe",
            "settings": {"fps": 120},
        });
        assert_eq!(serde_json::to_value(&game).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Game>(wire).unwrap(), game);
    }

    /// A client that only names a game sends no more than this. `settings` is
    /// always in the answer, so nobody has to ask whether it is there.
    #[test]
    fn a_game_with_nothing_but_a_name() {
        let game: Game = serde_json::from_value(json!({"exe": "a.exe", "name": "A"})).unwrap();
        assert_eq!((game.path.as_str(), game.settings.len()), ("", 0));
        let wire = json!({"exe": "a.exe", "name": "A", "settings": {}});
        assert_eq!(serde_json::to_value(&game).unwrap(), wire);
    }

    #[test]
    fn upper_and_lower_case_make_no_other_program() {
        assert!(same_program("CS2.exe", "cs2.EXE"));
        assert!(same_program("Çığ Oyunu.exe", "Çığ OYUNU.EXE"));
        assert!(!same_program("cs2.exe", "cs.exe"));
    }
}
