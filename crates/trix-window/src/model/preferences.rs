//! The settings as they stand, and the changes on their way to the recorder.
//!
//! A change shows at once and is sent right after. One at a time: five quick
//! clicks on a button would otherwise be five requests on five threads, and the
//! last one to arrive need not be the last one that was made. Whatever the
//! recorder refuses goes back to what it was, and says why.
//!
//! The games with settings of their own are changed in the same way. Beside all
//! that this holds what choosing a setting takes: the screens, the microphones,
//! and whether Windows gave Trix its hotkeys.

use serde_json::{Map, Value};
use trix_proto::{Event, Game};

use super::games;
use super::library::Answer;
use super::settings::{self, Config, Control, Microphone, Monitor, Row};
use super::toasts::Toast;

const GONE: &str = "The recorder stopped answering. Try again in a moment.";
const APPLIED: &str = "Applied. Recording restarted, so the last seconds were cleared.";

/// Something the recorder is asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Config,
    Status,
    Monitors,
    Microphones,
    Games,
    Set(Config),
    /// Puts it on the list, or in the place of the one with the same program.
    SetGame(Game),
    /// By the file name of its program.
    RemoveGame(String),
    TestSound,
}

impl Ask {
    /// The command and its arguments.
    pub fn request(&self) -> (&'static str, Map<String, Value>) {
        match self {
            Self::Config => ("config.get", Map::new()),
            Self::Status => ("status", Map::new()),
            Self::Monitors => ("monitors.list", Map::new()),
            Self::Microphones => ("audio.inputs", Map::new()),
            Self::Games => ("games.list", Map::new()),
            Self::TestSound => ("sound.test", Map::new()),
            Self::Set(values) => ("config.set", saving(values.clone())),
            Self::SetGame(game) => {
                let game = serde_json::to_value(game).unwrap_or_default();
                ("games.set", Map::from_iter([("game".to_string(), game)]))
            }
            Self::RemoveGame(exe) => {
                ("games.remove", Map::from_iter([("exe".to_string(), exe.as_str().into())]))
            }
        }
    }

    /// Whether nobody will miss `before` once this has been done.
    fn makes_up_for(&self, before: &Self) -> bool {
        match (self, before) {
            (Self::Set(new), Self::Set(old)) => new.keys().eq(old.keys()),
            (Self::SetGame(new), Self::SetGame(old)) => new.is(&old.exe),
            (Self::RemoveGame(exe), Self::SetGame(game)) => game.is(exe),
            _ => false,
        }
    }
}

/// How settings are saved: for the recording that runs as well. The recorder
/// waits until nothing has been changed for a second, and does nothing if they
/// make no difference to it.
pub fn saving(values: Config) -> Map<String, Value> {
    let arguments = [("values", Value::Object(values)), ("restart", Value::Bool(true))];
    arguments.into_iter().map(|(name, value)| (name.to_string(), value)).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    Ask(Ask),
    Say(Toast),
}

/// The list of microphones takes a moment, and can fail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Listing {
    #[default]
    Done,
    Loading,
    Failed(String),
}

#[derive(Debug, Default)]
pub struct Preferences {
    connected: bool,
    /// What the recorder holds, as far as it has said so.
    config: Config,
    /// The games it has on its list. `None` until it has said so.
    games: Option<Vec<Game>>,
    /// The change that is being saved.
    sending: Option<Ask>,
    /// Those to be saved after that, oldest first.
    waiting: Vec<Ask>,
    monitors: Vec<Monitor>,
    microphones: Vec<Microphone>,
    listing: Listing,
    /// What the recorder last said about itself.
    status: Config,
    /// The first run says itself what became of a hotkey.
    pub first_run: bool,
}

impl Preferences {
    // What there is to see.

    /// Whether something can be changed: somebody is there, and it is known what
    /// it would be changed from.
    pub fn usable(&self) -> bool {
        self.connected && !self.config.is_empty()
    }

    /// The settings as the user means them to be, with everything that is still
    /// on its way.
    pub fn shown(&self) -> Config {
        let mut shown = self.config.clone();
        for change in self.changes() {
            shown.extend(change.clone());
        }
        shown
    }

    /// What is on its way, oldest first.
    fn on_its_way(&self) -> impl Iterator<Item = &Ask> {
        self.sending.iter().chain(&self.waiting)
    }

    /// The settings among that.
    fn changes(&self) -> impl Iterator<Item = &Config> {
        self.on_its_way().filter_map(|ask| match ask {
            Ask::Set(change) => Some(change),
            _ => None,
        })
    }

    /// Whether a game can be put on the list. One that nobody knows yet may have
    /// that game on it, with settings that would be gone then.
    pub fn takes_games(&self) -> bool {
        self.usable() && self.games.is_some()
    }

    /// The games on the list as the user means it to be, with everything that is
    /// still on its way.
    pub fn games(&self) -> Vec<Game> {
        let mut games = self.games.clone().unwrap_or_default();
        for change in self.on_its_way() {
            match change {
                Ask::SetGame(game) => put(&mut games, game.clone()),
                Ask::RemoveGame(exe) => games.retain(|game| !game.is(exe)),
                _ => {}
            }
        }
        games
    }

    /// The game with this program, if it is on the list.
    pub fn game(&self, exe: &str) -> Option<Game> {
        self.games().into_iter().find(|game| game.is(exe))
    }

    /// [`settings::hotkey_problem`] of this row. While its combination is on its
    /// way, what is known is about the one before.
    pub fn hotkey_problem(&self, row: &Row) -> Option<String> {
        let Control::Hotkey(hotkey) = row.control else { return None };
        let on_its_way =
            |change: &Config| change.contains_key(row.key) || change.contains_key("hotkey_mode");
        if self.changes().any(on_its_way) {
            return None;
        }
        let bound = self.status.get(hotkey.bound).and_then(Value::as_bool);
        settings::hotkey_problem(row, bound, &self.config)
    }

    pub fn monitors(&self) -> &[Monitor] {
        &self.monitors
    }

    pub fn microphones(&self) -> &[Microphone] {
        &self.microphones
    }

    pub fn listing(&self) -> &Listing {
        &self.listing
    }

    // What happens.

    /// `status` is what the recorder says about itself.
    pub fn connected(&mut self, status: &Value) -> Vec<Order> {
        self.connected = true;
        self.know(status);
        vec![Order::Ask(Ask::Config), Order::Ask(Ask::Games)]
    }

    /// What was on its way may have arrived or not. The next connection tells.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.sending = None;
        self.waiting.clear();
        self.listing = Listing::Done;
    }

    /// Settings, or the first run, comes on the screen. Screens and microphones
    /// come and go meanwhile, and so do other programs' hotkeys.
    pub fn opened(&mut self) -> Vec<Order> {
        if !self.connected {
            return Vec::new();
        }
        let mut orders = vec![Order::Ask(Ask::Monitors), Order::Ask(Ask::Status)];
        orders.extend(self.list_microphones());
        orders
    }

    pub fn list_microphones(&mut self) -> Vec<Order> {
        if !self.connected || self.listing == Listing::Loading {
            return Vec::new();
        }
        self.listing = Listing::Loading;
        vec![Order::Ask(Ask::Microphones)]
    }

    pub fn test_sound(&self) -> Vec<Order> {
        if self.connected { vec![Order::Ask(Ask::TestSound)] } else { Vec::new() }
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) -> Vec<Order> {
        let value = value.into();
        if !self.usable() || self.shown().get(key) == Some(&value) {
            return Vec::new();
        }
        let mut change = Config::new();
        // Who has Trix start with Windows wants to clip then. That can be
        // switched off again right below.
        if key == "autostart" && value == Value::Bool(true) {
            change.insert("auto_arm".to_string(), Value::Bool(true));
        }
        change.insert(key.to_string(), value);
        self.save(Ask::Set(change))
    }

    /// Puts a game on the list, or changes the one with the same program.
    pub fn set_game(&mut self, game: Game) -> Vec<Order> {
        if !self.takes_games() || self.game(&game.exe).as_ref() == Some(&game) {
            return Vec::new();
        }
        self.save(Ask::SetGame(game))
    }

    /// Gives a game on the list a setting of its own. Without a value it follows
    /// the usual one again.
    pub fn set_of_game(&mut self, exe: &str, key: &str, value: Option<Value>) -> Vec<Order> {
        let Some(mut game) = self.game(exe) else { return Vec::new() };
        match value {
            Some(value) => game.settings.insert(key.to_string(), value),
            None => game.settings.remove(key),
        };
        self.set_game(game)
    }

    /// Its clips are named after it. Nothing happens if that is no name.
    pub fn rename_game(&mut self, exe: &str, typed: &str) -> Vec<Order> {
        match (self.game(exe), games::name(typed)) {
            (Some(game), Some(name)) => self.set_game(Game { name, ..game }),
            _ => Vec::new(),
        }
    }

    pub fn remove_game(&mut self, exe: &str) -> Vec<Order> {
        if !self.takes_games() || self.game(exe).is_none() {
            return Vec::new();
        }
        self.save(Ask::RemoveGame(exe.to_string()))
    }

    fn save(&mut self, change: Ask) -> Vec<Order> {
        self.waiting.retain(|waiting| !change.makes_up_for(waiting));
        self.waiting.push(change);
        self.send()
    }

    fn send(&mut self) -> Vec<Order> {
        if self.sending.is_some() || self.waiting.is_empty() {
            return Vec::new();
        }
        let change = self.waiting.remove(0);
        self.sending = Some(change.clone());
        vec![Order::Ask(change)]
    }

    pub fn event(&mut self, event: &Event) -> Vec<Order> {
        match event.event.as_str() {
            // Not from here only: the tray changes settings too, and so does
            // every other client.
            "config_changed" => {
                self.take(&event.data);
                Vec::new()
            }
            "games_changed" => {
                self.take_games(event.data.clone());
                Vec::new()
            }
            "restarted" => vec![Order::Say(Toast::info(APPLIED))],
            "hotkey_rebound" => {
                // Asked in either case: one that is free again takes the warning
                // about the one before away.
                let mut orders = vec![Order::Ask(Ask::Status)];
                let refused = event.data.get("registered") == Some(&Value::Bool(false));
                if refused && !self.first_run {
                    let spec = event.data.get("spec").and_then(Value::as_str);
                    orders.push(Order::Say(Toast::problem(format!(
                        "Windows would not give Trix {}. Another app already owns it.",
                        spec.unwrap_or("that combination")
                    ))));
                }
                orders
            }
            _ => Vec::new(),
        }
    }

    pub fn answered(&mut self, ask: &Ask, answer: Answer) -> Vec<Order> {
        // The connection ended. What that means is said elsewhere, and the next
        // one begins by asking for everything again.
        let Some(answer) = answer else {
            if *ask == Ask::Microphones {
                self.listing = Listing::Failed(GONE.to_string());
            }
            return Vec::new();
        };
        match (ask, answer) {
            (Ask::Config, Ok(config)) => self.take(&config),
            (Ask::Status, Ok(status)) => self.know(&status),
            (Ask::Monitors, Ok(found)) => {
                self.monitors = listed(found, "monitors").unwrap_or_default();
            }
            (Ask::Microphones, Ok(found)) => {
                self.microphones = listed(found, "inputs").unwrap_or_default();
                self.listing = Listing::Done;
            }
            (Ask::Microphones, Err(why)) => self.listing = Listing::Failed(why),
            (Ask::Games, Ok(found)) => self.take_games(found),
            // Only one that is older than this window has no such list, and it is
            // about to be replaced.
            (Ask::Games, Err(_)) | (Ask::TestSound, Ok(_)) => {}
            (Ask::Set(_) | Ask::SetGame(_) | Ask::RemoveGame(_), answer) => {
                self.sending = None;
                let refusal = match answer {
                    Ok(answer) => {
                        self.saved(ask, answer);
                        None
                    }
                    Err(why) => Some(Order::Say(Toast::problem(why))),
                };
                return refusal.into_iter().chain(self.send()).collect();
            }
            (Ask::Config | Ask::Status | Ask::Monitors | Ask::TestSound, Err(why)) => {
                return vec![Order::Say(Toast::problem(why))];
            }
        }
        Vec::new()
    }

    /// What the recorder holds after a change, which need not be what it was asked
    /// for.
    fn saved(&mut self, change: &Ask, mut answer: Value) {
        match change {
            Ask::Set(_) => {
                if let Some(accepted) = answer.get_mut("accepted") {
                    let accepted = accepted.take();
                    self.take(&accepted);
                }
            }
            Ask::SetGame(_) => {
                if let (Some(games), Ok(game)) = (&mut self.games, serde_json::from_value(answer)) {
                    put(games, game);
                }
            }
            Ask::RemoveGame(exe) => {
                if let Some(games) = &mut self.games {
                    games.retain(|game| !game.is(exe));
                }
            }
            _ => {}
        }
    }

    fn take_games(&mut self, said: Value) {
        if let Some(games) = listed(said, "games") {
            self.games = Some(games);
        }
    }

    fn take(&mut self, values: &Value) {
        if let Value::Object(values) = values {
            self.config.extend(values.clone());
        }
    }

    fn know(&mut self, status: &Value) {
        if let Value::Object(status) = status {
            self.status = status.clone();
        }
    }
}

/// Where the recorder puts it: in the place of the one with the same program, or
/// at the end.
fn put(games: &mut Vec<Game>, game: Game) {
    match games.iter_mut().find(|known| known.is(&game.exe)) {
        Some(known) => *known = game,
        None => games.push(game),
    }
}

fn listed<T: serde::de::DeserializeOwned>(mut answer: Value, name: &str) -> Option<Vec<T>> {
    serde_json::from_value(answer.get_mut(name)?.take()).ok()
}

/// The settings a test begins with: what the recorder answers `config.get` on
/// its first day.
#[cfg(test)]
pub(crate) fn sample() -> Config {
    use serde_json::json;
    let config = json!({
        "fps": 60,
        "bitrate_kbps": 8000,
        "max_bitrate_kbps": 0,
        "rate_control": "vbr",
        "replay_seconds": 15,
        "monitor_index": 0,
        "clip_hotkey": "alt+f10",
        "gpu_priority": "low",
        "capture_method": "auto",
        "stats_seconds": 0,
        "clip_dir": "",
        "max_library_gb": 0,
        "system_volume": 100,
        "mic_volume": 100,
        "mic_device": "",
        "autostart": false,
        "auto_arm": false,
        "check_for_updates": true,
        "clip_sound": true,
        "clip_sound_path": "",
        "discord_presence": true,
        "screenshot_hotkey": "alt+f8",
        "screenshot_sound": true,
        "hotkey_mode": "standard",
        "clip_dir_resolved": "C:\\Users\\You\\Videos\\Trix",
        "config_file_exists": true,
    });
    let config: Config = serde_json::from_value(config).unwrap();
    assert!(settings::ROWS.iter().all(|row| config.contains_key(row.key)), "a setting is missing");
    config
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::settings::{is_on, number, row_of, words};

    fn ready() -> Preferences {
        let mut settings = Preferences::default();
        let asked = settings.connected(&json!({ "state": "ready" }));
        assert_eq!(asked, [Order::Ask(Ask::Config), Order::Ask(Ask::Games)]);
        settings.answered(&Ask::Config, Some(Ok(Value::Object(sample()))));
        settings.answered(&Ask::Games, Some(Ok(json!({ "games": [] }))));
        settings
    }

    fn change(values: Value) -> Config {
        serde_json::from_value(values).unwrap()
    }

    fn asks(orders: &[Order]) -> Vec<Config> {
        let set = orders.iter().filter_map(|order| match order {
            Order::Ask(Ask::Set(values)) => Some(values.clone()),
            _ => None,
        });
        set.collect()
    }

    fn accept(settings: &mut Preferences, values: Value) -> Vec<Order> {
        let answer = json!({ "accepted": values, "requires_rearm": [] });
        settings.answered(&Ask::Set(change(values)), Some(Ok(answer)))
    }

    #[test]
    fn a_change_shows_at_once_and_is_asked_to_count_at_once() {
        let mut settings = ready();
        let orders = settings.set("fps", 90);
        assert_eq!(number(&settings.shown(), "fps"), 90);
        let [Order::Ask(ask)] = &orders[..] else { panic!("{orders:?}") };
        let (command, arguments) = ask.request();
        assert_eq!(command, "config.set");
        let arguments = Value::Object(arguments);
        assert_eq!(arguments, json!({ "values": { "fps": 90 }, "restart": true }));
    }

    /// Two requests on two threads would arrive as they please.
    #[test]
    fn quick_changes_go_one_after_the_other_and_the_last_one_counts() {
        let mut settings = ready();
        assert_eq!(asks(&settings.set("fps", 61)).len(), 1);
        for fps in 62..=65 {
            assert_eq!(settings.set("fps", fps), [], "the first is still on its way");
        }
        assert_eq!(settings.set("replay_seconds", 20), []);
        assert_eq!(number(&settings.shown(), "fps"), 65);

        let next = accept(&mut settings, json!({ "fps": 61 }));
        assert_eq!(asks(&next), [change(json!({ "fps": 65 }))], "nobody misses 62 to 64");
        assert_eq!(number(&settings.shown(), "fps"), 65, "and it never jumps back");
        let next = accept(&mut settings, json!({ "fps": 65 }));
        assert_eq!(asks(&next), [change(json!({ "replay_seconds": 20 }))]);
        assert_eq!(accept(&mut settings, json!({ "replay_seconds": 20 })), []);
        assert_eq!(number(&settings.shown(), "replay_seconds"), 20);
    }

    #[test]
    fn a_refused_change_goes_back_and_says_why() {
        let mut settings = ready();
        settings.set("clip_dir", "Z:\\gone");
        settings.set("fps", 30);
        let why = "could not create clip directory".to_string();
        let ask = Ask::Set(change(json!({ "clip_dir": "Z:\\gone" })));
        let orders = settings.answered(&ask, Some(Err(why.clone())));
        assert_eq!(orders[0], Order::Say(Toast::problem(why)));
        assert_eq!(asks(&orders), [change(json!({ "fps": 30 }))], "the other one is not to blame");
        assert_eq!(words(&settings.shown(), "clip_dir"), "");
    }

    #[test]
    fn what_is_so_already_is_not_sent() {
        let mut settings = ready();
        assert_eq!(settings.set("fps", 60), []);
        settings.set("fps", 90);
        assert_eq!(settings.set("fps", 90), []);
        settings.set("fps", 60);
        let next = accept(&mut settings, json!({ "fps": 90 }));
        assert_eq!(asks(&next), [change(json!({ "fps": 60 }))], "changed back is a change");
    }

    /// The recorder reads back what it saved.
    #[test]
    fn the_answer_is_what_counts() {
        let mut settings = ready();
        settings.set("fps", 90);
        let answer = json!({ "accepted": { "fps": 88 }, "requires_rearm": ["fps"] });
        settings.answered(&Ask::Set(change(json!({ "fps": 90 }))), Some(Ok(answer)));
        assert_eq!(number(&settings.shown(), "fps"), 88);
    }

    #[test]
    fn starting_with_windows_means_being_ready_then() {
        let mut settings = ready();
        let orders = settings.set("autostart", true);
        assert_eq!(asks(&orders), [change(json!({ "autostart": true, "auto_arm": true }))]);
        accept(&mut settings, json!({ "autostart": true, "auto_arm": true }));

        let orders = settings.set("auto_arm", false);
        assert_eq!(asks(&orders), [change(json!({ "auto_arm": false }))], "but not by force");
        accept(&mut settings, json!({ "auto_arm": false }));
        let orders = settings.set("autostart", false);
        assert_eq!(asks(&orders), [change(json!({ "autostart": false }))]);
        assert!(!is_on(&settings.shown(), "autostart"));
    }

    /// The tray has a folder dialog of its own.
    #[test]
    fn changes_from_elsewhere_arrive() {
        let mut settings = ready();
        let moved = json!({ "clip_dir": "D:\\Clips", "clip_dir_resolved": "D:\\Clips" });
        settings.event(&Event::new("config_changed", moved));
        assert_eq!(words(&settings.shown(), "clip_dir_resolved"), "D:\\Clips");

        settings.set("fps", 90);
        settings.event(&Event::new("config_changed", json!({ "fps": 30 })));
        assert_eq!(number(&settings.shown(), "fps"), 90, "what the user does here comes last");
    }

    #[test]
    fn nothing_can_be_changed_without_a_recorder() {
        let mut settings = Preferences::default();
        assert!(!settings.usable());
        assert_eq!(settings.set("fps", 90), []);
        assert_eq!(settings.opened(), []);
        settings.connected(&json!({}));
        assert!(!settings.usable(), "it has not said yet what there is");

        let mut settings = ready();
        settings.set("fps", 90);
        settings.set("fps", 120);
        settings.disconnected();
        assert_eq!(settings.set("fps", 30), []);
        assert_eq!(number(&settings.shown(), "fps"), 60, "nobody knows whether it arrived");
        // Its answer belongs to a connection that is gone.
        assert_eq!(settings.answered(&Ask::Set(change(json!({ "fps": 90 }))), None), []);
    }

    #[test]
    fn a_restarted_recording_is_said() {
        let mut settings = ready();
        let orders = settings.event(&Event::new("restarted", json!({})));
        assert_eq!(orders, [Order::Say(Toast::info(APPLIED))]);
    }

    #[test]
    fn a_hotkey_windows_refused_is_said_and_marked() {
        let clip = row_of("clip_hotkey").unwrap();
        let mut settings = ready();
        let refused =
            Event::new("hotkey_rebound", json!({ "spec": "alt+f9", "registered": false }));
        let orders = settings.event(&refused);
        let complaint = "Windows would not give Trix alt+f9. Another app already owns it.";
        assert_eq!(orders, [Order::Ask(Ask::Status), Order::Say(Toast::problem(complaint))]);
        let status = json!({ "clip_hotkey_bound": false, "screenshot_hotkey_bound": true });
        settings.answered(&Ask::Status, Some(Ok(status)));
        assert!(settings.hotkey_problem(clip).is_some());
        assert_eq!(settings.hotkey_problem(row_of("screenshot_hotkey").unwrap()), None);

        // The next one is on its way. The warning is about the one before.
        settings.set("clip_hotkey", "ctrl+f9");
        assert_eq!(settings.hotkey_problem(clip), None);
        accept(&mut settings, json!({ "clip_hotkey": "ctrl+f9" }));
        let taken = Event::new("hotkey_rebound", json!({ "spec": "ctrl+f9", "registered": true }));
        assert_eq!(settings.event(&taken), [Order::Ask(Ask::Status)]);
        settings.answered(&Ask::Status, Some(Ok(json!({ "clip_hotkey_bound": true }))));
        assert_eq!(settings.hotkey_problem(clip), None);

        settings.first_run = true;
        assert_eq!(settings.event(&refused), [Order::Ask(Ask::Status)]);
    }

    #[test]
    fn screens_and_microphones_are_looked_up_each_time() {
        let mut settings = ready();
        let orders = settings.opened();
        for ask in [Ask::Monitors, Ask::Status, Ask::Microphones] {
            assert!(orders.contains(&Order::Ask(ask.clone())), "{ask:?}");
        }
        assert_eq!(settings.listing(), &Listing::Loading);
        assert_eq!(settings.list_microphones(), [], "it is being done");

        let monitor = json!({
            "index": 0, "name": "\\\\.\\DISPLAY1", "width": 1920, "height": 1200,
            "left": 0, "top": 0, "adapter": "RTX",
        });
        settings.answered(&Ask::Monitors, Some(Ok(json!({ "monitors": [monitor] }))));
        assert_eq!(settings.monitors()[0].label(settings.monitors()), "Display 1 · 1920×1200");

        let microphone = json!({ "id": "{one}", "name": "USB", "is_default": true });
        let found = json!({ "inputs": [microphone] });
        settings.answered(&Ask::Microphones, Some(Ok(found)));
        assert_eq!((settings.listing(), settings.microphones().len()), (&Listing::Done, 1));

        settings.list_microphones();
        settings.answered(&Ask::Microphones, Some(Err("no".into())));
        assert_eq!(settings.listing(), &Listing::Failed("no".into()));
        assert_eq!(settings.microphones().len(), 1, "those known are still worth choosing");
        assert_eq!(settings.list_microphones(), [Order::Ask(Ask::Microphones)]);
        settings.answered(&Ask::Microphones, None);
        assert_eq!(settings.listing(), &Listing::Failed(GONE.into()));
    }

    #[test]
    fn a_failed_question_is_said() {
        let mut settings = ready();
        for ask in [Ask::Config, Ask::Monitors, Ask::TestSound] {
            let orders = settings.answered(&ask, Some(Err("no".into())));
            assert_eq!(orders, [Order::Say(Toast::problem("no"))], "{ask:?}");
        }
        assert_eq!(settings.test_sound(), [Order::Ask(Ask::TestSound)]);
        // Whatever it is, it does not bring the window down.
        for answer in [
            json!(null),
            json!([]),
            json!({ "monitors": 3 }),
            json!({ "monitors": [{}] }),
            json!({ "games": "all" }),
            json!({ "games": [{ "exe": 1 }] }),
        ] {
            for ask in [
                Ask::Config,
                Ask::Status,
                Ask::Monitors,
                Ask::Microphones,
                Ask::Games,
                Ask::SetGame(game("cs2.exe", json!({}))),
                Ask::RemoveGame("cs2.exe".into()),
            ] {
                settings.answered(&ask, Some(Ok(answer.clone())));
            }
            settings.event(&Event::new("games_changed", answer));
        }
        assert!(settings.usable() && settings.games().is_empty());
    }

    // The games.

    fn game(exe: &str, settings: Value) -> Game {
        let (exe, name) = (exe.to_string(), format!("The game {exe}"));
        Game { exe, name, path: String::new(), settings: change(settings) }
    }

    /// The names of the games, and what they have of their own.
    fn games(settings: &Preferences) -> Vec<(String, Value)> {
        let games = settings.games().into_iter();
        games.map(|game| (game.exe, Value::Object(game.settings))).collect()
    }

    /// What it is asked to save next, as it goes over the pipe.
    fn sent(orders: &[Order]) -> Vec<(&'static str, Value)> {
        let asked = orders.iter().filter_map(|order| match order {
            Order::Ask(ask) => Some(ask.request()),
            Order::Say(_) => None,
        });
        asked.map(|(command, arguments)| (command, Value::Object(arguments))).collect()
    }

    #[test]
    fn a_game_is_on_the_list_at_once() {
        let mut settings = ready();
        let orders = settings.set_game(game("cs2.exe", json!({})));
        let wire =
            json!({ "game": { "exe": "cs2.exe", "name": "The game cs2.exe", "settings": {} } });
        assert_eq!(sent(&orders), [("games.set", wire)]);
        assert_eq!(games(&settings), [("cs2.exe".to_string(), json!({}))]);

        // The recorder has the last word.
        let kept = json!({ "exe": "cs2.exe", "name": "CS", "settings": { "fps": 30 } });
        let ask = Ask::SetGame(game("cs2.exe", json!({})));
        assert_eq!(settings.answered(&ask, Some(Ok(kept))), []);
        assert_eq!(settings.game("CS2.EXE").map(|game| game.name), Some("CS".to_string()));
        assert_eq!(games(&settings), [("cs2.exe".to_string(), json!({ "fps": 30 }))]);

        let orders = settings.remove_game("cs2.exe");
        assert_eq!(sent(&orders), [("games.remove", json!({ "exe": "cs2.exe" }))]);
        assert!(settings.games().is_empty());
        let ask = Ask::RemoveGame("cs2.exe".into());
        assert_eq!(settings.answered(&ask, Some(Ok(json!({ "exe": "cs2.exe" })))), []);
        assert!(settings.games().is_empty());
        assert_eq!(settings.remove_game("cs2.exe"), [], "there is none");
    }

    #[test]
    fn a_game_has_settings_of_its_own_and_follows_again() {
        let mut settings = ready();
        settings
            .event(&Event::new("games_changed", json!({ "games": [game("a.exe", json!({}))] })));
        let orders = settings.set_of_game("a.exe", "fps", Some(json!(120)));
        assert_eq!(sent(&orders)[0].1["game"]["settings"], json!({ "fps": 120 }));
        assert_eq!(number(&settings.shown(), "fps"), 60, "the usual one is what it was");
        assert_eq!(settings.set_of_game("a.exe", "fps", Some(json!(120))), [], "it is so already");

        // While that is on its way, the rest waits. Only the last of it counts.
        assert_eq!(settings.set_of_game("a.exe", "mic_volume", Some(json!(110))), []);
        assert_eq!(settings.set("fps", 30), []);
        assert_eq!(settings.set_of_game("a.exe", "mic_volume", Some(json!(140))), []);
        assert_eq!(settings.set_of_game("a.exe", "fps", None), []);
        assert_eq!(games(&settings), [("a.exe".to_string(), json!({ "mic_volume": 140 }))]);
        let answer = json!(game("a.exe", json!({ "fps": 120 })));
        let next = settings
            .answered(&Ask::SetGame(game("a.exe", json!({ "fps": 120 }))), Some(Ok(answer)));
        assert_eq!(asks(&next), [change(json!({ "fps": 30 }))]);
        assert_eq!(games(&settings), [("a.exe".to_string(), json!({ "mic_volume": 140 }))]);
        let next = accept(&mut settings, json!({ "fps": 30 }));
        assert_eq!(sent(&next)[0].1["game"]["settings"], json!({ "mic_volume": 140 }));
        assert_eq!(settings.set_of_game("b.exe", "fps", Some(json!(1))), [], "nobody knows it");
    }

    #[test]
    fn a_game_can_be_called_something_else() {
        let mut settings = ready();
        let known = json!({ "games": [game("a.exe", json!({ "fps": 30 }))] });
        settings.event(&Event::new("games_changed", known));
        for no_name in ["", "  ", "The game a.exe"] {
            assert_eq!(settings.rename_game("a.exe", no_name), [], "{no_name:?}");
        }
        let orders = settings.rename_game("a.exe", " Ağır Çekim ");
        let wire = json!({ "exe": "a.exe", "name": "Ağır Çekim", "settings": { "fps": 30 } });
        assert_eq!(sent(&orders), [("games.set", json!({ "game": wire }))]);
        assert_eq!(settings.rename_game("b.exe", "B"), []);
    }

    #[test]
    fn a_game_that_is_refused_goes_back() {
        let mut settings = ready();
        settings.set_game(game("a.exe", json!({})));
        settings.set_game(game("b.exe", json!({})));
        let why = "the games could not be saved: access denied".to_string();
        let ask = Ask::SetGame(game("a.exe", json!({})));
        let orders = settings.answered(&ask, Some(Err(why.clone())));
        assert_eq!(orders[0], Order::Say(Toast::problem(why)));
        assert_eq!(sent(&orders)[0].1["game"]["exe"], "b.exe");
        assert_eq!(games(&settings), [("b.exe".to_string(), json!({}))]);

        // Whoever takes it off again has nothing to save first.
        settings.set_of_game("b.exe", "fps", Some(json!(30)));
        settings.remove_game("b.exe");
        let answer = json!(game("b.exe", json!({})));
        let ask = Ask::SetGame(game("b.exe", json!({})));
        let next = settings.answered(&ask, Some(Ok(answer)));
        assert_eq!(sent(&next), [("games.remove", json!({ "exe": "b.exe" }))]);
    }

    /// It may hold that very game, with settings that would be lost.
    #[test]
    fn nothing_is_put_on_a_list_nobody_knows() {
        let mut settings = Preferences::default();
        settings.connected(&json!({}));
        settings.answered(&Ask::Config, Some(Ok(Value::Object(sample()))));
        assert!(settings.usable() && !settings.takes_games());
        assert_eq!(settings.set_game(game("a.exe", json!({}))), []);
        // An old recorder that is about to be replaced is no reason to complain.
        assert_eq!(settings.answered(&Ask::Games, Some(Err("unknown command".into()))), []);
        assert!(!settings.takes_games());
        let known = json!({ "games": [game("a.exe", json!({ "fps": 30 }))] });
        settings.answered(&Ask::Games, Some(Ok(known)));
        assert!(settings.takes_games());
        settings.disconnected();
        assert!(!settings.takes_games());
        assert_eq!(settings.games().len(), 1, "it is still what is known");
    }
}
