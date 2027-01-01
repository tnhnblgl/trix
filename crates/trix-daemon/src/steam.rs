//! The games of Steam: which of them a program belongs to, and what Steam says about one
//! that is on none of Trix's lists.
//!
//! Steam installs every game into a folder of its own, and beside that it writes down the
//! game's number and name. So where a program lies says which game it is, whatever it is
//! called. Only what Steam has written is read, and nothing of the game.
//!
//! A game that Trix does not know has probably come out after its lists were made. Steam is
//! asked about its number then, once, and the answer is kept (`trix_core::steam`). The
//! recorder does not speak to the internet: the program that sends clips does it
//! (`helper.rs`), and hears nothing but the number. Nobody asks for a game that [`known`]
//! has, or while there is no card on Discord to name it.
//!
//! [`known`]: crate::known

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use trix_core::share::{Order, Word};
use trix_core::steam::{self as file, App, Kind, tidy};

use crate::helper::{End, Helper, Sender};
use crate::known::Known;
use crate::presence::Named;

/// The program that asks answers within this, or hangs.
const SILENCE: Duration = Duration::from_secs(30);

/// How long after a question that came to nothing Steam may be asked again.
const AFTER_TROUBLE: Duration = Duration::from_secs(600);

/// How long a program that belongs to no game is taken for that. Steam may just have been
/// writing down the game while somebody looked.
const NO_GAME: Duration = Duration::from_secs(60);

/// A game as Steam has installed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Installed {
    pub(crate) number: u32,
    pub(crate) name: String,
}

/// What came of asking Steam about a number.
enum Answer {
    Waiting,
    Said(App),
    /// It may get there one day, so this is not written down.
    NotInStore,
    Failed(Instant),
}

pub(crate) struct Steam {
    /// `None` if this recorder has no program to ask with.
    sender: Option<Sender>,
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    /// `None` if there is nowhere to write, as for the settings.
    path: Option<PathBuf>,
    answers: HashMap<u32, Answer>,
    /// The program that was looked up last, when, and its game. It is in front for hours.
    last: Option<(String, Instant, Option<Installed>)>,
}

impl Steam {
    /// With the answers that are written down beside the settings in `config_path`.
    pub(crate) fn beside(config_path: Option<&Path>) -> Self {
        let path = config_path.map(file::path);
        let said = path.as_deref().map(file::load).unwrap_or(Ok(Vec::new()));
        let said = said.unwrap_or_else(|e| {
            // Nobody has typed anything in there. Steam can be asked again.
            tracing::warn!(error = %format!("{e:#}"), "going on without what Steam has said");
            Vec::new()
        });
        let answers = said.into_iter().map(|app| (app.number, Answer::Said(app))).collect();
        Self { sender: None, inner: Arc::new(Mutex::new(Inner { path, answers, last: None })) }
    }

    pub(crate) fn ask_with(&mut self, sender: Sender) {
        self.sender = Some(sender);
    }

    /// The game whose program lies at `path`, if Steam has installed it.
    pub(crate) fn at(&self, path: &str) -> Option<Installed> {
        let (library, folder) = in_library(path)?;
        let mut inner = lock(&self.inner);
        if let Some((last, when, app)) = &inner.last
            && last == path
            && (app.is_some() || when.elapsed() < NO_GAME)
        {
            return app.clone();
        }
        let app = installed(library, folder);
        inner.last = Some((path.to_string(), Instant::now(), app.clone()));
        app
    }

    /// What Steam says about one that Trix does not know. The first time it is asked, and
    /// the card waits for the answer: half of it now would be all there is for 15 seconds.
    /// `None` if Steam does not know it either.
    pub(crate) fn says(&self, app: &Installed) -> Option<Known> {
        let mut inner = lock(&self.inner);
        match inner.answers.get(&app.number) {
            Some(Answer::Said(said)) => {
                let named = || Named { name: app.name.clone(), logo: said.picture.clone() };
                return Some(match said.kind {
                    Kind::Game => Known::Game(named()),
                    Kind::NoGame => Known::NoGame,
                });
            }
            Some(Answer::Waiting) => return Some(Known::NotYet),
            Some(Answer::NotInStore) => return None,
            Some(Answer::Failed(when)) if when.elapsed() < AFTER_TROUBLE => return None,
            Some(Answer::Failed(_)) | None => {}
        }
        let (sender, number) = (self.sender.clone()?, app.number);
        let answers = Arc::clone(&self.inner);
        let asking = std::thread::Builder::new()
            .name("trix-ask-steam".into())
            .spawn(move || keep(&answers, number, ask(&sender, number)));
        match asking {
            Ok(_) => {
                inner.answers.insert(number, Answer::Waiting);
                Some(Known::NotYet)
            }
            Err(e) => {
                tracing::warn!(error = %e, "there is no thread to ask Steam from");
                inner.answers.insert(number, Answer::Failed(Instant::now()));
                None
            }
        }
    }
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes in an answer, and writes it down if it will still be true tomorrow.
fn keep(inner: &Mutex<Inner>, number: u32, answer: Answer) {
    let mut inner = lock(inner);
    let for_good = matches!(answer, Answer::Said(_));
    inner.answers.insert(number, answer);
    let Some(path) = inner.path.as_deref().filter(|_| for_good) else { return };
    let said = inner.answers.values().filter_map(|answer| match answer {
        Answer::Said(app) => Some(app.clone()),
        _ => None,
    });
    let mut said: Vec<App> = said.collect();
    said.sort_by_key(|app| app.number);
    if let Err(e) = file::save(path, &said) {
        tracing::warn!(error = %format!("{e:#}"), "Steam will be asked again next time");
    }
}

/// Has the program that speaks to the internet ask, and waits for what it says.
fn ask(sender: &Sender, number: u32) -> Answer {
    let asked = Helper::start(sender, &Order::AskSteam { number });
    let why = match asked.map(|helper| helper.listen(SILENCE, |_| ())) {
        Ok(End::Said(Word::OnSteam { app: Some(app) })) => return Answer::Said(app),
        Ok(End::Said(Word::OnSteam { app: None })) => return Answer::NotInStore,
        Ok(End::Said(Word::Failed { detail, .. })) => detail,
        Ok(end) => format!("{end:?}"),
        Err(e) => format!("{e:#}"),
    };
    // Not which one: people send their log to others.
    tracing::warn!(why, "Steam has not said what a game is");
    Answer::Failed(Instant::now())
}

/// For a program that lies where Steam installs games: the folder in which Steam writes them
/// down, and the name of the one the game has for itself.
fn in_library(path: &str) -> Option<(&Path, &str)> {
    const WRITTEN: &str = r"\steamapps";
    const COMMON: &str = r"\common\";
    let at = path.to_ascii_lowercase().find(&[WRITTEN, COMMON].concat())?;
    let (library, rest) = path.split_at(at + WRITTEN.len());
    let (folder, _) = rest[COMMON.len()..].split_once('\\')?;
    Some((Path::new(library), folder))
}

/// The game that has this folder, if Steam says so and there is only one.
fn installed(library: &Path, folder: &str) -> Option<Installed> {
    let folder = folder.to_lowercase();
    let mut found = None;
    for file in std::fs::read_dir(library).ok()?.flatten() {
        let name = file.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
            continue;
        }
        let Ok(manifest) = std::fs::read(file.path()) else { continue };
        let manifest = String::from_utf8_lossy(&manifest);
        if value(&manifest, "installdir").is_none_or(|own| own.to_lowercase() != folder) {
            continue;
        }
        let number = value(&manifest, "appid").and_then(|number| number.parse().ok());
        let name = tidy(&value(&manifest, "name").unwrap_or_default());
        let app = number.filter(|_| !name.is_empty()).map(|number| Installed { number, name });
        // Like Half-Life and Counter-Strike, or a game and its editor. Their programs say
        // which it is.
        if found.replace(app).is_some() {
            return None;
        }
    }
    found?
}

/// What Steam has written down under a key. Each has a line with its value behind it, both in
/// quotes, and the game's own keys come first in the file.
fn value(manifest: &str, key: &str) -> Option<String> {
    manifest.lines().find_map(|line| {
        let (found, rest) = line.trim_start().strip_prefix('"')?.split_once('"')?;
        let mut letters = rest.trim_start().strip_prefix('"')?.chars();
        if !found.eq_ignore_ascii_case(key) {
            return None;
        }
        let mut value = String::new();
        loop {
            match letters.next()? {
                '"' => return Some(value),
                '\\' => value.push(letters.next()?),
                letter => value.push(letter),
            }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::helper::tests::Scripts;

    /// A Steam with these games, gone when the test is over.
    pub(crate) struct Library(PathBuf);

    impl Library {
        pub(crate) fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("trix-steam-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join(r"SteamApps\common")).unwrap();
            Self(folder)
        }

        /// Writes down a game the way Steam does.
        pub(crate) fn has(&self, number: u32, name: &str, folder: &str) {
            let manifest = format!(
                "\"AppState\"\n{{\n\t\"appid\"\t\t\"{number}\"\n\t\"universe\"\t\t\"1\"\n\
                 \t\"LauncherPath\"\t\t\"C:\\\\Steam\\\\steam.exe\"\n\t\"name\"\t\t\"{name}\"\n\
                 \t\"installdir\"\t\t\"{folder}\"\n\t\"UserConfig\"\n\t{{\n\
                 \t\t\"name\"\t\t\"another\"\n\t}}\n}}\n"
            );
            let file = self.0.join(format!(r"SteamApps\appmanifest_{number}.acf"));
            std::fs::write(file, manifest).unwrap();
        }

        /// Where a program of it lies.
        pub(crate) fn path(&self, program: &str) -> String {
            self.0.join(r"SteamApps\common").join(program).to_string_lossy().into_owned()
        }

        fn config(&self) -> PathBuf {
            self.0.join("config.toml")
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn installed(number: u32, name: &str) -> Installed {
        Installed { number, name: name.to_string() }
    }

    #[test]
    fn a_program_belongs_to_the_game_in_whose_folder_it_lies() {
        let library = Library::new("folder");
        library.has(7, "ROB RUN", "Rob Run");
        library.has(8, r#"The \"Ball\"™ \\ Ç"#, "Top Çayı");
        library.has(9, "®", "Nameless");
        let steam = Steam::beside(None);
        for (program, game) in [
            (r"Rob Run\ROB RUN.exe", Some(installed(7, "ROB RUN"))),
            (r"rob run\bin\win64\x.exe", Some(installed(7, "ROB RUN"))),
            (r"TOP çAYı\ball.exe", Some(installed(8, r#"The "Ball" \ Ç"#))),
            (r"Rob Run 2\x.exe", None),
            (r"Nameless\x.exe", None),
            ("x.exe", None),
        ] {
            assert_eq!(steam.at(&library.path(program)), game, "{program}");
        }
        for path in ["", r"C:\Games\Rob Run\ROB RUN.exe", r"C:\nowhere\steamapps\common\x\x.exe"] {
            assert_eq!(steam.at(path), None, "{path}");
        }
    }

    /// Half-Life and Counter-Strike are in one, and so are some games and their editor. Only
    /// the program tells them apart.
    #[test]
    fn a_folder_of_two_games_says_nothing() {
        let library = Library::new("two");
        library.has(70, "Half-Life", "Half-Life");
        library.has(10, "Counter-Strike", "half-life");
        assert_eq!(Steam::beside(None).at(&library.path(r"Half-Life\hl.exe")), None);
    }

    /// It is asked about once a second, and there can be hundreds of games.
    #[test]
    fn what_was_found_is_not_looked_for_again() {
        let library = Library::new("again");
        library.has(7, "ROB RUN", "Rob Run");
        let (steam, path) = (Steam::beside(None), library.path(r"Rob Run\ROB RUN.exe"));
        assert!(steam.at(&path).is_some());
        std::fs::remove_dir_all(&library.0).unwrap();
        assert!(steam.at(&path).is_some(), "it has looked again");
        assert_eq!(steam.at(&library.path(r"Rob Run\other.exe")), None);
    }

    /// Waits until Steam has said something, which takes as long as starting a program does.
    pub(crate) fn said(mut says: impl FnMut() -> bool) {
        let begun = Instant::now();
        while !says() {
            assert!(begun.elapsed() < Duration::from_secs(20), "nothing was heard");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn steam(library: &Library, scripts: &Scripts) -> Steam {
        let mut steam = Steam::beside(Some(&library.config()));
        steam.ask_with(scripts.sender());
        steam
    }

    #[test]
    fn steam_is_asked_once_and_its_answer_is_kept() {
        let (library, scripts) = (Library::new("once"), Scripts::new("steam-once"));
        let picture = "https://shared.akamai.steamstatic.com/a.jpg";
        scripts.on(
            "ask_steam",
            &[&format!(
                r#"{{"word":"on_steam","app":{{"number":7,"kind":"game","picture":"{picture}"}}}}"#
            )],
        );
        let (ours, app) = (steam(&library, &scripts), installed(7, "ROB RUN"));
        assert_eq!(ours.says(&app), Some(Known::NotYet));
        assert_eq!(ours.says(&app), Some(Known::NotYet));
        said(|| ours.says(&app) != Some(Known::NotYet));
        let named = Named { name: "ROB RUN".to_string(), logo: Some(picture.to_string()) };
        let game = Some(Known::Game(named));
        assert_eq!(ours.says(&app), game);
        assert_eq!(scripts.asked(), [Order::AskSteam { number: 7 }]);

        // The next time Trix runs it is still known, also where nobody can ask.
        assert_eq!(Steam::beside(Some(&library.config())).says(&app), game);
        assert_eq!(steam(&library, &scripts).says(&app), game);
        assert_eq!(scripts.asked().len(), 1);
    }

    #[test]
    fn not_everything_on_steam_is_a_game() {
        let (library, scripts) = (Library::new("none"), Scripts::new("steam-none"));
        scripts.on("ask_steam", &[r#"{"word":"on_steam","app":{"number":8,"kind":"no_game"}}"#]);
        let (ours, app) = (steam(&library, &scripts), installed(8, "Wallpapers"));
        said(|| ours.says(&app) != Some(Known::NotYet));
        assert_eq!(ours.says(&app), Some(Known::NoGame));
        assert_eq!(Steam::beside(Some(&library.config())).says(&app), Some(Known::NoGame));
    }

    /// The user's own name counts then, if there is one.
    #[test]
    fn without_an_answer_it_is_unknown() {
        let (library, scripts) = (Library::new("without"), Scripts::new("steam-without"));
        let failed = r#"{"word":"failed","why":"Steam did not answer.","detail":"","gone":false}"#;
        for (number, steps) in [(1, r#"{"word":"on_steam","app":null}"#), (2, failed), (3, "break")]
        {
            scripts.on("ask_steam", &[steps]);
            let (ours, app) = (steam(&library, &scripts), installed(number, "New"));
            assert_eq!(ours.says(&app), Some(Known::NotYet));
            said(|| ours.says(&app).is_none());
            assert_eq!(ours.says(&app), None, "and it is not asked again at once");
            assert_eq!(scripts.asked().len(), number as usize, "{steps}");
        }
        assert!(!file::path(&library.config()).exists(), "there is nothing to keep");
        assert_eq!(Steam::beside(None).says(&installed(4, "New")), None, "nobody can ask");
    }
}
