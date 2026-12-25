//! The games that have recording settings of their own: which ones there are,
//! which one is being played, and what that makes of the settings.
//!
//! Like `recorder.rs` this has no lock, no thread and no clock, and it has never
//! heard of a window. `foreground.rs` finds out who is in front, `Daemon` keeps
//! everything here under a mutex and says what time it is.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::Value;
use trix_core::{beside, config::Config, games as file};
use trix_proto::{GAME_SETTINGS, Game};

use crate::state::check_ranges;

/// Enough for anybody, and with the two lengths below it keeps the whole list
/// far under what one line on the pipe may hold.
const MOST_GAMES: usize = 200;
const LONGEST_NAME: usize = 100;
const LONGEST_PATH: usize = 1000;

/// The program that the window in front belongs to.
#[derive(Clone)]
pub(crate) struct Front {
    /// The name of its file.
    pub(crate) exe: String,
    /// The same with all the folders it lies in.
    pub(crate) path: String,
    /// What stands on the window, for a program that runs more than one game.
    /// Empty for all others.
    pub(crate) title: String,
    /// Whether it still runs, however much later that is asked.
    pub(crate) runs: Arc<dyn Fn() -> bool + Send + Sync>,
}

struct Playing {
    front: Front,
    /// When it was first seen to be over.
    ended: Option<Instant>,
}

/// The list, and the game on it that is being played.
#[derive(Default)]
pub(crate) struct Games {
    /// `None` if there is nowhere to write, as for the settings.
    path: Option<PathBuf>,
    /// The file in that place could not be read. It must not be written over.
    unreadable: bool,
    list: Vec<Game>,
    playing: Option<Playing>,
}

impl Games {
    /// The games written down beside the settings in `config_path`.
    pub(crate) fn beside(config_path: Option<&Path>) -> Self {
        let Some(path) = config_path.map(file::path) else { return Self::default() };
        let (read, unreadable) = match file::load(&path) {
            Ok(read) => (read, false),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "going on without any game's settings");
                (Vec::new(), true)
            }
        };
        let mut list: Vec<Game> = Vec::new();
        for game in read.into_iter().filter_map(kept) {
            if list.len() < MOST_GAMES && !list.iter().any(|known| known.is(&game.exe)) {
                list.push(game);
            }
        }
        Self { path: Some(path), unreadable, list, playing: None }
    }

    pub(crate) fn list(&self) -> &[Game] {
        &self.list
    }

    /// What the user calls the game with this program, if it is on the list.
    pub(crate) fn called(&self, exe: &str) -> Option<&str> {
        self.list.iter().find(|game| game.is(exe)).map(|game| game.name.as_str())
    }

    /// Puts `game` on the list, in place of the one with the same program, and
    /// answers with it as it now stands there. On an error nothing has changed.
    pub(crate) fn set(&mut self, game: Game) -> Result<Game> {
        let game = checked(game)?;
        let mut list = self.list.clone();
        if let Some(known) = list.iter_mut().find(|known| known.is(&game.exe)) {
            known.clone_from(&game);
        } else if list.len() < MOST_GAMES {
            list.push(game.clone());
        } else {
            bail!("games.set: the list is full, it holds {MOST_GAMES} games");
        }
        self.write(list)?;
        Ok(game)
    }

    /// Takes the game with this program off the list. It is no longer being
    /// played then, whatever is in front.
    pub(crate) fn remove(&mut self, exe: &str) -> Result<()> {
        let mut list = self.list.clone();
        list.retain(|game| !game.is(exe));
        if list.len() == self.list.len() {
            bail!("games.remove: {exe:?} is not on the list");
        }
        self.write(list)
    }

    /// Disk first, then memory, as for the settings.
    fn write(&mut self, list: Vec<Game>) -> Result<()> {
        let path = self
            .path
            .as_deref()
            .context("there is nowhere to save the games — APPDATA is not set")?;
        if self.unreadable {
            if let Some(aside) = beside::set_aside(path)? {
                tracing::warn!(file = %aside.display(), "the games file nobody could read is here");
            }
            self.unreadable = false;
        }
        file::save(path, &list).context("the games could not be saved")?;
        self.list = list;
        if self.playing().is_none() {
            self.playing = None;
        }
        Ok(())
    }

    /// The game that is being played.
    pub(crate) fn playing(&self) -> Option<&Game> {
        let playing = self.playing.as_ref()?;
        self.list.iter().find(|game| game.is(&playing.front.exe))
    }

    /// Takes in who is in front at `now`; `None` if nobody is or nobody knows.
    ///
    /// A game is being played from the moment it is in front until it has ended,
    /// so looking at the desktop in between changes nothing. After its end it
    /// goes on for as long as the buffer holds: only then can no clip of it be
    /// saved any more, and other settings may empty the buffer.
    pub(crate) fn look(&mut self, front: Option<Front>, config: &Config, now: Instant) {
        if let Some(front) = front
            && self.list.iter().any(|game| game.is(&front.exe))
        {
            self.playing = Some(Playing { front, ended: None });
            return;
        }
        let hold = Duration::from_secs(self.in_force(config).replay_seconds.into());
        let Some(playing) = &mut self.playing else { return };
        if (playing.front.runs)() {
            return;
        }
        let ended = *playing.ended.get_or_insert(now);
        if now.saturating_duration_since(ended) >= hold {
            self.playing = None;
        }
    }

    /// `config` with the played game's own values laid over it.
    pub(crate) fn in_force(&self, config: &Config) -> Config {
        let mut config = config.clone();
        for (key, value) in self.playing().into_iter().flat_map(|game| &game.settings) {
            lay(&mut config, key, value);
        }
        config
    }
}

/// `game` as the list takes it, or why it does not.
fn checked(game: Game) -> Result<Game> {
    let exe = game.exe.trim();
    let bare = Path::new(exe).file_name().is_some_and(|name| name == exe);
    if !bare || Path::new(exe).extension().is_none() || exe.chars().any(char::is_control) {
        bail!("games.set: {:?} is not the file name of a program, such as game.exe", game.exe);
    }
    let name = game.name.trim();
    if name.is_empty() {
        bail!("games.set: a game needs a name");
    }
    if name.chars().count() > LONGEST_NAME {
        bail!("games.set: a name has at most {LONGEST_NAME} characters");
    }
    if name.chars().any(char::is_control) {
        bail!("games.set: a name is a single line of text");
    }
    if game.path.chars().count() > LONGEST_PATH {
        bail!("games.set: a path has at most {LONGEST_PATH} characters");
    }
    check_ranges("games.set", &game.settings)?;
    let mut config = Config::default();
    for (key, value) in &game.settings {
        if !GAME_SETTINGS.contains(&key.as_str()) {
            bail!(
                "games.set: a game has no {key:?} of its own (it can have: {})",
                GAME_SETTINGS.join(", ")
            );
        }
        if !lay(&mut config, key, value) {
            bail!("games.set: {key:?} does not accept {value}");
        }
    }
    Ok(Game { exe: exe.to_string(), name: name.to_string(), ..game })
}

/// A game out of the file, where anybody can have typed anything. What makes no
/// sense is left out and the rest counts.
fn kept(mut game: Game) -> Option<Game> {
    let exe = game.exe.clone();
    game.settings = std::mem::take(&mut game.settings)
        .into_iter()
        .filter(|(key, value)| {
            let alone = [(key.clone(), value.clone())].into_iter().collect();
            let good = check_ranges("games.toml", &alone).is_ok()
                && lay(&mut Config::default(), key, value);
            if !good {
                tracing::warn!(%exe, %key, %value, "leaving out a setting of the games file");
            }
            good
        })
        .collect();
    checked(game)
        .inspect_err(
            |e| tracing::warn!(error = %format!("{e:#}"), "leaving out a game of the file"),
        )
        .ok()
}

/// Puts one of a game's own values in the place of the usual one. False if it is
/// no value for that setting, or no setting a game can have of its own.
fn lay(config: &mut Config, key: &str, value: &Value) -> bool {
    fn put<T>(setting: &mut T, value: Option<T>) -> bool {
        value.map(|value| *setting = value).is_some()
    }
    let number = value.as_u64().and_then(|number| u32::try_from(number).ok());
    let word = value.as_str().map(str::to_string);
    match key {
        "replay_seconds" => put(&mut config.replay_seconds, number),
        "fps" => put(&mut config.fps, number),
        "bitrate_kbps" => put(&mut config.bitrate_kbps, number),
        "max_bitrate_kbps" => put(&mut config.max_bitrate_kbps, number),
        "rate_control" => put(&mut config.rate_control, word),
        "capture_method" => put(&mut config.capture_method, word),
        "system_volume" => put(&mut config.system_volume, number),
        "mic_volume" => put(&mut config.mic_volume, number),
        _ => false,
    }
}

/// Programs that tests say are in front.
#[cfg(test)]
pub(crate) mod fake {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// A program that runs until [`Self::end`].
    #[derive(Clone)]
    pub(crate) struct Program {
        exe: &'static str,
        folder: &'static str,
        runs: Arc<AtomicBool>,
    }

    impl Program {
        pub(crate) fn new(exe: &'static str) -> Self {
            Self::within(r"C:\Games", exe)
        }

        pub(crate) fn within(folder: &'static str, exe: &'static str) -> Self {
            Self { exe, folder, runs: Arc::new(AtomicBool::new(true)) }
        }

        pub(crate) fn end(&self) {
            self.runs.store(false, Ordering::Relaxed);
        }

        pub(crate) fn in_front(&self) -> Option<Front> {
            let runs = Arc::clone(&self.runs);
            Some(Front {
                exe: self.exe.to_string(),
                path: format!(r"{}\{}", self.folder, self.exe),
                title: String::new(),
                runs: Arc::new(move || runs.load(Ordering::Relaxed)),
            })
        }
    }

    /// A game with these settings of its own.
    pub(crate) fn game(exe: &str, name: &str, settings: Value) -> Game {
        Game {
            exe: exe.to_string(),
            name: name.to_string(),
            path: String::new(),
            settings: settings.as_object().cloned().unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::fake::{Program, game};
    use super::*;

    /// A folder with settings in it, gone when the test is over.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("trix-list-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn games(&self) -> Games {
            Games::beside(Some(&self.0.join("config.toml")))
        }

        fn file(&self) -> PathBuf {
            self.0.join("games.toml")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(games: &Games) -> Vec<&str> {
        games.list().iter().map(|game| game.name.as_str()).collect()
    }

    fn playing(games: &Games) -> Option<&str> {
        games.playing().map(|game| game.name.as_str())
    }

    #[test]
    fn the_list_survives_a_restart() {
        let scratch = Scratch::new("restart");
        let mut games = scratch.games();
        assert!(games.list().is_empty());
        games.set(game("cs2.exe", "  Counter-Strike 2 ", json!({"fps": 120}))).unwrap();
        games.set(game("hades2.exe", "Hades II", json!({}))).unwrap();
        assert_eq!(names(&scratch.games()), ["Counter-Strike 2", "Hades II"]);

        // The same program in other letters is the same game, in its old place.
        let new = games.set(game("CS2.exe", "CS", json!({"mic_volume": 0}))).unwrap();
        assert_eq!(new, game("CS2.exe", "CS", json!({"mic_volume": 0})));
        assert_eq!(names(&scratch.games()), ["CS", "Hades II"]);

        games.remove("cs2.EXE").unwrap();
        assert_eq!(names(&scratch.games()), ["Hades II"]);
        let error = games.remove("cs2.exe").expect_err("it is gone").to_string();
        assert!(error.contains("cs2.exe"), "{error}");
    }

    #[test]
    fn a_game_is_taken_as_a_whole_or_refused_as_a_whole() {
        let scratch = Scratch::new("rules");
        let mut games = scratch.games();
        games.set(game("cs2.exe", "Counter-Strike 2", json!({"fps": 120}))).unwrap();
        let long = "x".repeat(LONGEST_NAME + 1);
        for (wrong, says) in [
            (game("", "A", json!({})), "file name"),
            (game("cs2", "A", json!({})), "file name"),
            (game(r"D:\cs2.exe", "A", json!({})), "file name"),
            (game("..", "A", json!({})), "file name"),
            (game("bin/cs2.exe", "A", json!({})), "file name"),
            (game("cs2.exe", "  ", json!({})), "name"),
            (game("cs2.exe", &long, json!({})), "100"),
            (game("cs2.exe", "two\nlines", json!({})), "single line"),
            (game("cs2.exe", "A", json!({"fps": 0})), "1 to 480"),
            (game("cs2.exe", "A", json!({"fps": 60, "mic_volume": 201})), "mic_volume"),
            (game("cs2.exe", "A", json!({"fps": "sixty"})), "sixty"),
            (game("cs2.exe", "A", json!({"rate_control": 1})), "rate_control"),
            (game("cs2.exe", "A", json!({"clip_dir": "C:\\"})), "clip_dir"),
        ] {
            let error = games.set(wrong.clone()).expect_err("must be refused").to_string();
            assert!(error.contains("games.set") && error.contains(says), "{wrong:?}: {error}");
        }
        assert_eq!(games.list(), [game("cs2.exe", "Counter-Strike 2", json!({"fps": 120}))]);
    }

    #[test]
    fn a_list_that_is_full_still_takes_changes() {
        let scratch = Scratch::new("full");
        let mut games = scratch.games();
        for number in 0..MOST_GAMES {
            games.list.push(game(&format!("{number}.exe"), "A game", json!({})));
        }
        let error = games.set(game("one-more.exe", "A", json!({}))).unwrap_err().to_string();
        assert!(error.contains("200"), "{error}");
        games.set(game("7.exe", "Seven", json!({}))).unwrap();
        assert_eq!(scratch.games().list().len(), MOST_GAMES);
    }

    /// The longest list there can be still fits in one line on the pipe.
    #[test]
    fn the_longest_list_fits_through_the_pipe() {
        let settings = json!({
            "replay_seconds": 600, "fps": 480, "bitrate_kbps": 200_000,
            "max_bitrate_kbps": 200_000, "rate_control": "vbr", "capture_method": "auto",
            "system_volume": 200, "mic_volume": 200,
        });
        let list: Vec<Game> = (0..MOST_GAMES)
            .map(|number| Game {
                // Every character of the path takes two in JSON.
                path: "\\".repeat(LONGEST_PATH),
                ..game(
                    &format!("{number}{}.exe", "x".repeat(250)),
                    &"\u{1F600}".repeat(LONGEST_NAME),
                    settings.clone(),
                )
            })
            .collect();
        checked(list[0].clone()).expect("this is still a game the list takes");
        let line = serde_json::to_string(&list).unwrap();
        assert!(line.len() < trix_proto::MAX_LINE_BYTES * 9 / 10, "{} bytes", line.len());
    }

    #[test]
    fn a_list_that_cannot_be_written_stays_as_it_was() {
        let scratch = Scratch::new("unwritable");
        let mut games = scratch.games();
        games.set(game("a.exe", "A", json!({}))).unwrap();
        // A folder in the place of the file that is written first.
        std::fs::create_dir(scratch.0.join("games.toml.new")).unwrap();
        assert!(games.set(game("b.exe", "B", json!({}))).is_err());
        assert!(games.remove("a.exe").is_err());
        assert_eq!(names(&games), ["A"]);
        assert_eq!(names(&scratch.games()), ["A"]);
    }

    #[test]
    fn what_makes_no_sense_in_the_file_is_left_out() {
        let scratch = Scratch::new("typed");
        let typed = r#"
[[games]]
exe = "cs2.exe"
name = "Counter-Strike 2"
settings = { fps = 1000, mic_volume = 140, volume = 3, rate_control = "cbr", replay_seconds = "20" }
[[games]]
exe = "CS2.EXE"
name = "The same once more"
[[games]]
exe = 'C:\Games\hades2.exe'
name = "Hades II"
[[games]]
exe = "javaw.exe"
name = "Minecraft"
"#;
        std::fs::write(scratch.file(), typed).unwrap();
        assert_eq!(
            scratch.games().list(),
            [
                game(
                    "cs2.exe",
                    "Counter-Strike 2",
                    json!({"mic_volume": 140, "rate_control": "cbr"})
                ),
                game("javaw.exe", "Minecraft", json!({})),
            ]
        );
    }

    /// Somebody typed it, and one character too few must not cost them the rest.
    #[test]
    fn a_file_nobody_can_read_is_not_written_over() {
        let scratch = Scratch::new("unreadable");
        std::fs::write(scratch.file(), "[[games]\nexe = 1").unwrap();
        let mut games = scratch.games();
        assert!(games.list().is_empty());
        games.set(game("a.exe", "A", json!({}))).unwrap();
        assert_eq!(names(&scratch.games()), ["A"]);
        let aside = scratch.0.join("games.toml.unreadable");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "[[games]\nexe = 1");

        games.set(game("b.exe", "B", json!({}))).unwrap();
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "[[games]\nexe = 1");
    }

    #[test]
    fn without_a_place_to_write_there_is_no_list() {
        let mut games = Games::beside(None);
        let error = games.set(game("a.exe", "A", json!({}))).unwrap_err().to_string();
        assert!(error.contains("APPDATA"), "{error}");
        assert!(games.list().is_empty());
    }

    /// Every name in [`GAME_SETTINGS`] has a place in the settings, and only
    /// that one is written to.
    #[test]
    fn every_setting_a_game_can_have_is_laid_over_the_usual_one() {
        let usual = Config::default();
        let before = serde_json::to_value(&usual).unwrap();
        for key in GAME_SETTINGS {
            let value = match before[key] {
                Value::Number(_) => json!(7),
                _ => json!("other"),
            };
            let mut config = usual.clone();
            assert!(lay(&mut config, key, &value), "{key}");
            let mut wanted = before.clone();
            wanted[key] = value;
            assert_eq!(serde_json::to_value(&config).unwrap(), wanted, "{key}");
        }
        assert!(!lay(&mut usual.clone(), "clip_dir", &json!("C:\\")));
    }

    /// A list of two games and ten seconds of buffer.
    fn two_games(scratch: &Scratch) -> (Games, Config) {
        let mut games = scratch.games();
        games.set(game("cs2.exe", "Counter-Strike 2", json!({"fps": 120}))).unwrap();
        games.set(game("hades2.exe", "Hades II", json!({"replay_seconds": 30}))).unwrap();
        (games, Config { replay_seconds: 10, fps: 60, ..Config::default() })
    }

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn a_game_is_played_from_when_it_is_in_front_until_after_its_end() {
        let scratch = Scratch::new("played");
        let (mut games, config) = two_games(&scratch);
        let start = Instant::now();
        let (cs, browser) = (Program::new("CS2.exe"), Program::new("browser.exe"));

        games.look(browser.in_front(), &config, start);
        assert_eq!(playing(&games), None);
        assert_eq!(games.in_force(&config).fps, 60);

        games.look(cs.in_front(), &config, start);
        assert_eq!(playing(&games), Some("Counter-Strike 2"));
        assert_eq!(games.in_force(&config).fps, 120);
        assert_eq!(games.in_force(&config).replay_seconds, 10, "the rest is as usual");

        // An hour at the desktop, the lock screen in between.
        for front in [browser.in_front(), None, browser.in_front()] {
            games.look(front, &config, start + seconds(3600));
            assert_eq!(playing(&games), Some("Counter-Strike 2"));
        }

        cs.end();
        let end = start + seconds(4000);
        for (passed, still) in [(0, true), (9, true), (10, false), (11, false)] {
            games.look(browser.in_front(), &config, end + seconds(passed));
            assert_eq!(playing(&games).is_some(), still, "{passed} s after its end");
        }
        assert_eq!(games.in_force(&config).fps, 60);
    }

    /// Games start themselves anew to change the resolution or the language.
    #[test]
    fn a_game_that_comes_back_in_time_was_never_away() {
        let scratch = Scratch::new("back");
        let (mut games, config) = two_games(&scratch);
        let start = Instant::now();
        let first = Program::new("cs2.exe");
        games.look(first.in_front(), &config, start);
        first.end();
        games.look(None, &config, start + seconds(1));
        let second = Program::new("cs2.exe");
        games.look(second.in_front(), &config, start + seconds(9));
        games.look(None, &config, start + seconds(60));
        assert_eq!(playing(&games), Some("Counter-Strike 2"), "the second one runs");
        second.end();
        games.look(None, &config, start + seconds(61));
        assert!(playing(&games).is_some(), "its ten seconds begin only now");
        games.look(None, &config, start + seconds(71));
        assert_eq!(playing(&games), None);
    }

    #[test]
    fn of_two_games_the_one_in_front_counts() {
        let scratch = Scratch::new("two");
        let (mut games, config) = two_games(&scratch);
        let start = Instant::now();
        let (cs, hades) = (Program::new("cs2.exe"), Program::new("hades2.exe"));
        games.look(cs.in_front(), &config, start);
        games.look(hades.in_front(), &config, start + seconds(1));
        assert_eq!(playing(&games), Some("Hades II"));
        let config_now = games.in_force(&config);
        assert_eq!((config_now.fps, config_now.replay_seconds), (60, 30));

        // It is waited for as long as *its* buffer is.
        hades.end();
        games.look(None, &config, start + seconds(2));
        games.look(None, &config, start + seconds(31));
        assert_eq!(playing(&games), Some("Hades II"));
        games.look(cs.in_front(), &config, start + seconds(31));
        assert_eq!(playing(&games), Some("Counter-Strike 2"));
    }

    #[test]
    fn a_game_taken_off_the_list_is_no_longer_being_played() {
        let scratch = Scratch::new("off");
        let (mut games, config) = two_games(&scratch);
        let now = Instant::now();
        let cs = Program::new("cs2.exe");
        games.look(cs.in_front(), &config, now);
        games.remove("cs2.exe").unwrap();
        assert_eq!(playing(&games), None);
        games.look(cs.in_front(), &config, now);
        assert_eq!(playing(&games), None);

        // Back on the list it counts from when it is in front again.
        games.set(game("cs2.exe", "CS", json!({}))).unwrap();
        assert_eq!(playing(&games), None);
        games.look(cs.in_front(), &config, now);
        assert_eq!(playing(&games), Some("CS"));
    }
}
