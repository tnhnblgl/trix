//! `games.toml`: the games that have recording settings of their own.
//!
//! Beside `config.toml` and not in it. That file is refused as a whole over a
//! key it does not know, so a Trix from before there were games would lose
//! every setting of somebody who goes back to it.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use trix_proto::Game;

/// Where the list lives, given where the settings do. Derived, so that a test
/// with settings of its own has a list of its own too.
pub fn path(config_path: &Path) -> PathBuf {
    config_path.with_file_name("games.toml")
}

#[derive(Deserialize)]
struct Read {
    #[serde(default)]
    games: Vec<toml::Value>,
}

#[derive(Serialize)]
struct Written<'a> {
    games: &'a [Game],
}

/// The games in the file; none if there is no file.
///
/// People edit it by hand, so an entry that is no game is left out and the rest
/// counts. What the settings in an entry are worth is not decided here.
pub fn load(path: &Path) -> Result<Vec<Game>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let read: Read =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let mut games = Vec::with_capacity(read.games.len());
    for entry in read.games {
        match entry.try_into::<Game>() {
            Ok(game) => games.push(game),
            Err(error) => tracing::warn!(%error, "leaving out an entry of the games file"),
        }
    }
    Ok(games)
}

/// Writes the whole list to a file beside `path` and puts that in its place, so
/// a crash in between costs nobody their games.
pub fn save(path: &Path, games: &[Game]) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    let text = toml::to_string_pretty(&Written { games }).context("writing down the games")?;
    let new = path.with_extension("toml.new");
    std::fs::write(&new, text).with_context(|| format!("writing {}", new.display()))?;
    std::fs::rename(&new, path).with_context(|| format!("renaming into {}", path.display()))
}

/// Moves a file nobody could read out of the way of the next one, and says
/// where it is now: somebody typed what is in there. `None` if it is gone.
pub fn set_aside(path: &Path) -> Result<Option<PathBuf>> {
    let aside = path.with_extension("toml.unreadable");
    match std::fs::rename(path, &aside) {
        Ok(()) => Ok(Some(aside)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("moving {} out of the way", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::*;

    /// A folder of its own for each test, gone when the test is over.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("trix-games-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn file(&self) -> PathBuf {
            path(&self.0.join("config.toml"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn game(exe: &str, settings: serde_json::Value) -> Game {
        Game {
            exe: exe.to_string(),
            name: format!("The {exe} game"),
            path: String::new(),
            settings: settings.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn the_list_lies_beside_the_settings() {
        let file = path(Path::new(r"C:\x\trix\config.toml"));
        assert_eq!(file, PathBuf::from(r"C:\x\trix\games.toml"));
    }

    #[test]
    fn what_is_written_is_what_is_read() {
        let scratch = Scratch::new("round-trip");
        assert_eq!(load(&scratch.file()).unwrap(), [], "no file is no game");

        let mut first = game("cs2.exe", json!({"fps": 120, "rate_control": "cbr"}));
        first.path = r"D:\Steam\cs2.exe".to_string();
        first.name = "Counter-Strike \"2\" · çığ".to_string();
        let games = [first, game("javaw.exe", json!({}))];
        save(&scratch.file(), &games).unwrap();
        assert_eq!(load(&scratch.file()).unwrap(), games);

        // Once more over the file that is there.
        save(&scratch.file(), &games[1..]).unwrap();
        assert_eq!(load(&scratch.file()).unwrap(), games[1..]);
        let left: Vec<_> = std::fs::read_dir(&scratch.0).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "nothing is left lying about: {left:?}");
    }

    /// The form of it, which people will type themselves.
    #[test]
    fn a_file_somebody_typed() {
        let scratch = Scratch::new("typed");
        let typed = r#"
# my games
[[games]]
exe = "cs2.exe"
name = "Counter-Strike 2"
favourite = true
[games.settings]
fps = 120
mic_volume = 140

[[games]]
name = "I forgot the program"

[[games]]
exe = "hades2.exe"
name = "Hades II"
"#;
        std::fs::write(scratch.file(), typed).unwrap();
        let games = load(&scratch.file()).unwrap();
        let names: Vec<_> = games.iter().map(|game| game.name.as_str()).collect();
        assert_eq!(names, ["Counter-Strike 2", "Hades II"]);
        assert_eq!(
            games[0].settings,
            Map::from_iter([
                ("fps".to_string(), json!(120)),
                ("mic_volume".to_string(), json!(140))
            ])
        );
    }

    #[test]
    fn a_file_nobody_can_read_is_an_error_and_can_be_set_aside() {
        let scratch = Scratch::new("unreadable");
        std::fs::write(scratch.file(), "[[games]\nexe = ").unwrap();
        let error = format!("{:#}", load(&scratch.file()).expect_err("this is no TOML"));
        assert!(error.contains("games.toml"), "the message names the file: {error}");

        let aside = set_aside(&scratch.file()).unwrap().expect("it was there");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "[[games]\nexe = ");
        assert_eq!(load(&scratch.file()).unwrap(), []);
        assert_eq!(set_aside(&scratch.file()).unwrap(), None, "now it is not");
    }
}
