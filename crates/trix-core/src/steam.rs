//! What Steam says about its apps: which of them are games that the card on Discord can
//! name, and the file that keeps the answers, `steam.toml`.
//!
//! Steam is asked only about what is on none of the lists that Trix comes with. Whoever asks
//! is the program of [`crate::share`].

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::beside;

/// An app that Steam has in its store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub number: u32,
    pub kind: Kind,
    /// The address of a picture of it, if it is a game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Game,
    /// Steam also has programs, films and music.
    NoGame,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    app: Vec<App>,
}

/// Where the answers are, given where the settings are.
pub fn path(config_path: &Path) -> PathBuf {
    beside::beside(config_path, "steam.toml")
}

/// The answers so far; none if there is no file.
pub fn load(path: &Path) -> Result<Vec<App>> {
    let Some(text) = beside::read(path)? else { return Ok(Vec::new()) };
    let file: File = toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
    Ok(file.app)
}

pub fn save(path: &Path, apps: &[App]) -> Result<()> {
    let text = toml::to_string_pretty(&File { app: apps.to_vec() })
        .context("writing down what Steam has said")?;
    beside::write(path, &text)
}

/// What a game is called, without the signs that stand for who owns it.
pub fn tidy(name: &str) -> String {
    let none = |letter: &char| "™®©\u{200b}".contains(*letter);
    let name: String = name.chars().filter(|letter| !none(letter)).collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What an app is, out of what Steam calls its `type`.
pub fn kind(of: u64) -> Kind {
    match of {
        // Films, guides, software, videos, series, hardware, music and tools.
        3 | 5..=11 | 13 => Kind::NoGame,
        // A game is not always called one: what a game grew out of, or is part of, can be an
        // addition to it.
        _ => Kind::Game,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beside::tests::Scratch;

    /// The numbers are Steam's, as it gave them on 2027-01-01.
    #[test]
    fn games_are_told_from_programs() {
        for (what, of) in [
            ("ROB RUN", 0),
            ("a demo", 1),
            ("Black Mesa", 2),
            ("Halo Infinite", 4),
            ("a playtest", 12),
        ] {
            assert_eq!(kind(of), Kind::Game, "{what}");
        }
        for (what, of) in [("Wallpaper Engine", 6), ("a soundtrack", 11), ("SteamVR", 13)] {
            assert_eq!(kind(of), Kind::NoGame, "{what}");
        }
    }

    #[test]
    fn a_name_is_only_the_name() {
        assert_eq!(
            tidy("Call of Duty®: Black Ops\u{200b} Cold War™"),
            "Call of Duty: Black Ops Cold War"
        );
        assert_eq!(tidy(" ROB  RUN\n"), "ROB RUN");
        assert_eq!(tidy("®"), "");
    }

    #[test]
    fn what_steam_said_is_kept() {
        let scratch = Scratch::new("steam");
        let file = path(&scratch.config());
        assert_eq!(file, scratch.0.join("steam.toml"));
        assert_eq!(load(&file).unwrap(), [], "no file is no answer");
        let picture = Some("https://shared.akamai.steamstatic.com/a/b.jpg?t=1".to_string());
        let apps = [
            App { number: 7, kind: Kind::Game, picture },
            App { number: 9, kind: Kind::NoGame, picture: None },
        ];
        save(&file, &apps).unwrap();
        assert_eq!(load(&file).unwrap(), apps);
    }
}
