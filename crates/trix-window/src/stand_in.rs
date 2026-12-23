//! A recorder for the tests. It answers as the real one does, but is nothing
//! more than a list in memory: no pipe, no recording, nothing on the screen.

use std::cell::{Cell, RefCell, RefMut};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use futures::channel::{mpsc, oneshot};
use gpui::{Bounds, Pixels, RenderImage};
use serde_json::{Map, Value, json};
use trix_client::daemon::Notice;
use trix_client::peer::Peer;
use trix_client::update::{Release, UpdateState};
use trix_proto::share::{Channel, Job, Part, ShareState, Shared, Stage, limit_bytes};
use trix_proto::{ClipMeta, Event, Game, ShotMeta};

use crate::clock::Clock;
use crate::dialogs::{Dialogs, Pick};
use crate::keyboard::Keyboard;
use crate::link::Link;
use crate::memory::Memory;
use crate::model::hotkey::Down;
use crate::model::settings::Config;
use crate::model::text::{sample, shared};
use crate::model::time::{Hours, Now};
use crate::model::trim::Cut;
use crate::model::{preferences, shots};
use crate::programs::Programs;
use crate::updater::Updater;
use crate::video::{How, Said, Spot, Video, Videos};
use crate::world::World;

pub const FOLDER: &str = r"C:\clips";

/// Of every video that is on Discord.
pub const LINK: &str = "https://cdn.discordapp.com/attachments/3/5/clip.mp4?ex=6947d5a0&is=1&hm=2";

/// A clock that stands still on 20 December 2026 at 13:52, in Turkey.
pub fn noon() -> Clock {
    Rc::new(|| (Now { utc: 1_797_763_920, offset: 3 * 3600 }, Hours::TwentyFour))
}

/// A keyboard on which every key types what is printed on it.
fn plain_keyboard() -> Keyboard {
    Rc::new(|keystroke| {
        let held = keystroke.modifiers;
        let one = keystroke.key.len() == 1;
        let letters = keystroke.key.chars().filter(|key| one && key.is_ascii_alphanumeric());
        Down {
            ctrl: held.control,
            alt: held.alt,
            shift: held.shift,
            win: held.platform,
            letters: letters.collect(),
        }
    })
}

/// What else there is around a window, in the tests.
#[derive(Clone, Default)]
pub struct Props {
    pub cinema: Cinema,
    pub shelf: Arc<Shelf>,
    pub picker: Picker,
    pub desk: Arc<Desk>,
}

impl Props {
    /// Everything the window needs, and none of it real.
    pub fn world(&self, recorder: &Arc<StandIn>) -> World {
        World {
            link: Arc::clone(recorder) as _,
            clock: noon(),
            videos: self.cinema.videos(),
            memory: Memory::default(),
            dialogs: self.picker.dialogs(),
            keyboard: plain_keyboard(),
            updater: Arc::clone(&self.shelf) as _,
            programs: Arc::clone(&self.desk) as _,
        }
    }
}

/// Screenshots of three days, the newest from four minutes before [`noon`].
pub fn sample_shots() -> Vec<ShotMeta> {
    let days = [("20261220", 13, 5), ("20261219", 21, 3), ("20261101", 18, 9)];
    let mut shots = Vec::new();
    for (day, hour, count) in days {
        for number in 0..count {
            let mut shot = shots::sample(&format!("{day}_{hour}{:02}00", 48 - 5 * number));
            shot.bytes = 1_300_000 + 210_000 * (number as u64 * 3 % 5);
            shots.push(shot);
        }
    }
    shots
}

/// Clips of several days, the newest from two minutes before [`noon`].
pub fn sample_library() -> Vec<ClipMeta> {
    let days = [
        ("20261220", "2026-12-20", 6),
        ("20261219", "2026-12-19", 4),
        ("20261214", "2026-12-14", 9),
        ("20251119", "2025-11-19", 2),
    ];
    let titles = [
        "Clutch 1v3 on B site",
        "Ace with the Deagle",
        "Untitled clip",
        "Last-second defuse that nobody in the whole lobby believed",
        "Photo finish",
        "Triple jump",
        "clip_20261219_231502",
    ];
    let mut clips = Vec::new();
    for (id, date, count) in days {
        for number in 0..count {
            let minute = 50 - 7 * number;
            let (hour, minute) = if minute < 0 { (12, minute + 60) } else { (13, minute) };
            let mut clip = sample(&format!("{id}_{hour}{minute:02}00"));
            let at = clips.len();
            clip.created = format!("{date}T{hour}:{minute:02}:00+03:00");
            clip.title = titles[at % titles.len()].to_string();
            clip.duration_ms = 15_000 - 700 * (at as u64 % 5);
            clip.bytes = 18_400_000 + 1_300_000 * (at as u64 * 5 % 7);
            clip.favorite = at % 6 == 1;
            clip.encoder = "Intel\u{ae} Quick Sync Video H.264 Encoder MFT".to_string();
            clips.push(clip);
        }
    }
    clips
}

/// A program that nobody has set anything for yet.
pub fn program(exe: &str, name: &str) -> Game {
    let path = format!(r"C:\Games\{exe}");
    Game { exe: exe.to_string(), name: name.to_string(), path, settings: Map::new() }
}

/// Three games: one with much of its own, one with a little, one with nothing. Nobody
/// knows any more where the last one is.
pub fn sample_games() -> Vec<Game> {
    let mut games = vec![
        program("cs2.exe", "Counter-Strike 2"),
        program("VALORANT-Win64-Shipping.exe", "VALORANT"),
        program("javaw.exe", "Minecraft"),
    ];
    let much = json!({
        "replay_seconds": 60, "fps": 120, "bitrate_kbps": 20_000, "mic_volume": 140,
    });
    games[0].settings.extend(much.as_object().cloned().unwrap());
    games[1].settings.insert("capture_method".to_string(), json!("dd"));
    games[2].path.clear();
    games
}

/// What it knows, and what it says to a command.
pub struct Recorder {
    pub folder: PathBuf,
    /// Newest first: their ids go down.
    pub clips: Vec<ClipMeta>,
    /// A clip it can do nothing with.
    pub stuck: Option<&'static str>,
    /// Newest first as well.
    pub shots: Vec<ShotMeta>,
    /// It cannot read its own folder.
    pub blind: bool,
    pub state: &'static str,
    pub config: Config,
    pub games: Vec<Game>,
    pub share: ShareState,
    /// There is a `config.toml`.
    pub set_up: bool,
    /// Whether Windows gave it the clip hotkey.
    pub bound: bool,
    /// Why it takes no setting.
    pub refuses: Option<&'static str>,
    /// What it says about the microphone.
    pub level: Value,
    /// How often it was asked that.
    pub levels: usize,
    /// Every command that changes something, with its arguments.
    pub told: Vec<(String, Value)>,
}

impl Recorder {
    pub fn with(clips: Vec<ClipMeta>) -> Self {
        Self {
            folder: PathBuf::from(FOLDER),
            clips,
            stuck: None,
            shots: Vec::new(),
            blind: false,
            state: "ready",
            config: preferences::sample(),
            games: Vec::new(),
            share: ShareState {
                revision: 0,
                available: true,
                channel: None,
                boost_level: 0,
                limit_bytes: limit_bytes(0),
                jobs: Vec::new(),
            },
            set_up: true,
            bound: true,
            refuses: None,
            level: json!({ "active": true, "peak": 0.25, "requires_rearm": [] }),
            levels: 0,
            told: Vec::new(),
        }
    }

    pub fn status(&self) -> Value {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "state": self.state,
            "problem": null,
            "clip_dir": self.folder,
            "config_file_exists": self.set_up,
            "clip_hotkey_bound": self.bound,
            "screenshot_hotkey_bound": true,
        })
    }

    /// All settings, and where the clips really are.
    fn all_settings(&self) -> Value {
        let mut config = self.config.clone();
        config.insert("clip_dir_resolved".to_string(), json!(self.folder));
        Value::Object(config)
    }

    pub fn answer(&mut self, command: &str, args: &Map<String, Value>) -> Result<Value, String> {
        let number = |name| args.get(name).and_then(Value::as_u64).unwrap_or_default() as usize;
        let text = |name| args.get(name).and_then(Value::as_str).unwrap_or_default();
        let id = text("clip_id");
        let shot = text("shot_id");
        let only_asks = [
            "status",
            "config.get",
            "library.list",
            "library.keyframes",
            "shots.list",
            "monitors.list",
            "encoders.list",
            "audio.inputs",
            "audio.input_level",
            "games.list",
            "share.get",
        ];
        if !only_asks.contains(&command) {
            self.told.push((command.to_string(), json!(args)));
        }
        if self.stuck.is_some_and(|stuck| [id, shot].contains(&stuck)) {
            return Err("file in use".to_string());
        }
        match command {
            "status" => Ok(self.status()),
            "arm" => {
                self.state = "ready";
                Ok(self.status())
            }
            "disarm" => {
                self.state = "idle";
                Ok(json!({}))
            }
            "config.get" => Ok(self.all_settings()),
            "config.set" => {
                if let Some(why) = self.refuses {
                    return Err(why.to_string());
                }
                let values = args.get("values").and_then(Value::as_object).unwrap_or(args);
                self.config.extend(values.clone());
                self.set_up = true;
                match values.get("clip_dir").and_then(Value::as_str) {
                    Some("") => self.folder = PathBuf::from(FOLDER),
                    Some(folder) => self.folder = PathBuf::from(folder),
                    None => {}
                }
                Ok(json!({ "accepted": values, "requires_rearm": [] }))
            }
            "games.list" => Ok(json!({ "games": self.games })),
            "share.get" => Ok(json!(self.share)),
            "games.set" | "games.remove" if let Some(why) = self.refuses => Err(why.to_string()),
            _ if let (Some(why), true) = (self.refuses, command.starts_with("share.")) => {
                Err(why.to_string())
            }
            "share.link" => Ok(json!({
                "clip_id": id,
                "url": LINK,
                "until": "2026-12-21T13:52:00+03:00",
            })),
            "share.delete" => self.edit(id, |clip| clip.shared = None),
            _ if let Some(what) = command.strip_prefix("share.") => {
                match what {
                    "connect" => {
                        self.share.channel = Some(Channel { name: "Trix clips".to_string() });
                    }
                    "disconnect" => self.share.channel = None,
                    "set" => {
                        self.share.boost_level = number("boost_level") as u8;
                        self.share.limit_bytes = limit_bytes(self.share.boost_level);
                    }
                    _ => self.share.jobs.retain(|job| job.clip_id != id),
                }
                if what == "send" {
                    self.share.jobs.push(Job {
                        clip_id: id.to_string(),
                        shrink: args.get("shrink").and_then(Value::as_bool).unwrap_or_default(),
                        part: serde_json::from_value::<Part>(json!(args)).ok(),
                        stage: Stage::Waiting,
                        news: false,
                    });
                }
                self.share.revision += 1;
                Ok(json!(self.share))
            }
            "games.set" => {
                let game: Game = serde_json::from_value(json!(args)["game"].take()).unwrap();
                match self.games.iter_mut().find(|other| other.is(&game.exe)) {
                    Some(other) => *other = game.clone(),
                    None => self.games.push(game.clone()),
                }
                Ok(json!(game))
            }
            "games.remove" => {
                self.games.retain(|game| !game.is(text("exe")));
                Ok(json!({ "exe": text("exe") }))
            }
            "monitors.list" => Ok(json!({ "monitors": [
                {
                    "index": 0, "name": "\\\\.\\DISPLAY1", "width": 1920, "height": 1200,
                    "left": 0, "top": 0, "adapter": "NVIDIA GeForce RTX 5060",
                },
                {
                    "index": 1, "name": "\\\\.\\DISPLAY2", "width": 2560, "height": 1440,
                    "left": 1920, "top": 0, "adapter": "NVIDIA GeForce RTX 5060",
                },
            ] })),
            "encoders.list" => Ok(json!({ "encoders": [] })),
            "audio.inputs" => Ok(json!({ "inputs": [
                { "id": "{one}", "name": "Microphone (Realtek High Definition Audio)" },
                { "id": "{two}", "name": "Headset (Arctis Nova 7)", "is_default": true },
            ] })),
            "audio.input_level" => {
                self.levels += 1;
                Ok(self.level.clone())
            }
            "sound.test" => Ok(json!({})),
            "shots.list" | "library.list" if self.blind => Err("access denied".to_string()),
            "shots.list" => {
                let page = self.shots.iter().skip(number("offset")).take(number("limit"));
                let page: Vec<_> = page.collect();
                Ok(json!({
                    "shots": page, "total": self.shots.len(), "offset": number("offset"),
                }))
            }
            "shots.reveal" | "shots.copy" => Ok(json!({})),
            "shots.delete" => {
                self.shots.retain(|other| other.id != shot);
                Ok(json!({}))
            }
            "library.list" => {
                let page = self.clips.iter().skip(number("offset")).take(number("limit"));
                Ok(json!({
                    "clips": page.collect::<Vec<_>>(),
                    "total": self.clips.len(),
                    "offset": number("offset"),
                    "total_bytes": self.clips.iter().map(|clip| clip.bytes).sum::<u64>(),
                    "snapshot": self.clips.first().map(|clip| &clip.id),
                }))
            }
            "library.rename" => self.edit(id, |clip| clip.title = text("title").to_string()),
            "library.favorite" => {
                let on = args.get("favorite").and_then(Value::as_bool).unwrap_or_default();
                self.edit(id, |clip| clip.favorite = on)
            }
            "library.reveal" => Ok(json!({})),
            "library.delete" => {
                self.clips.retain(|clip| clip.id != id);
                Ok(json!({}))
            }
            "library.keyframes" => {
                let place = self.clips.iter().position(|clip| clip.id == id);
                let cuts = self.cuts(place.ok_or("no such clip")?);
                Ok(json!({
                    "clip_id": id,
                    "keyframes": cuts.iter().map(|cut| cut.at).collect::<Vec<_>>(),
                    "bytes": cuts.iter().map(|cut| cut.before).collect::<Vec<_>>(),
                }))
            }
            "library.export" => {
                let clip = self.clips.iter().find(|clip| clip.id == id).ok_or("no such clip")?;
                let mut trim = clip.clone();
                trim.id = format!("20261220_1352{:02}", self.clips.len() % 60);
                trim.created = "2026-12-20T13:52:00+03:00".to_string();
                trim.title = format!("{} (trimmed)", clip.title);
                trim.duration_ms = (number("end_ms") - number("start_ms")) as u64;
                self.clips.insert(0, trim.clone());
                Ok(json!(trim))
            }
            _ => Err(format!("unknown command: {command}")),
        }
    }

    /// Where it cuts this clip, if somebody asks.
    pub fn cuts(&self, place: usize) -> Vec<Cut> {
        let clip = &self.clips[place];
        let each_second = (0..clip.duration_ms).step_by(1000);
        each_second.map(|at| Cut { at, before: clip.bytes * at / clip.duration_ms }).collect()
    }

    fn edit(&mut self, id: &str, how: impl FnOnce(&mut ClipMeta)) -> Result<Value, String> {
        let clip = self.clips.iter_mut().find(|clip| clip.id == id).ok_or("no such clip")?;
        how(clip);
        Ok(json!(clip))
    }
}

/// The recorder together with its end of the connection.
pub struct StandIn {
    recorder: Mutex<Recorder>,
    connected: Mutex<bool>,
    tell: mpsc::UnboundedSender<Notice>,
}

impl StandIn {
    /// And what a window hears from it. It says nothing before
    /// [`StandIn::connect`].
    pub fn new(clips: Vec<ClipMeta>) -> (Arc<Self>, mpsc::UnboundedReceiver<Notice>) {
        let (tell, told) = mpsc::unbounded();
        let recorder = Mutex::new(Recorder::with(clips));
        (Arc::new(Self { recorder, connected: Mutex::new(false), tell }), told)
    }

    pub fn recorder(&self) -> MutexGuard<'_, Recorder> {
        self.recorder.lock().unwrap()
    }

    pub fn connect(&self) {
        *self.connected.lock().unwrap() = true;
        let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok();
        let status = self.recorder().status();
        self.say(Notice::Connected { status, peer: Peer { pid: 7, exe } });
    }

    pub fn disconnect(&self) {
        *self.connected.lock().unwrap() = false;
        self.say(Notice::Disconnected);
    }

    /// What it says unasked.
    pub fn tell(&self, event: &str, data: Value) {
        self.say(Notice::Event(Event::new(event, data)));
    }

    pub fn save(&self, clip: ClipMeta) {
        let mut recorder = self.recorder();
        recorder.clips.insert(0, clip.clone());
        let mut data = json!(clip);
        data["library_total"] = json!(recorder.clips.len());
        drop(recorder);
        self.tell("clip_saved", data);
    }

    /// Somebody took a screenshot.
    pub fn shoot(&self, id: &str) {
        let shot = shots::sample(id);
        self.recorder().shots.insert(0, shot.clone());
        self.tell("shot_saved", json!(shot));
    }

    /// A clip that is to be sent has come this far.
    pub fn gets_to(&self, id: &str, stage: Stage) {
        let mut recorder = self.recorder();
        let job = recorder.share.jobs.iter_mut().find(|job| job.clip_id == id);
        job.expect("it was told to send this clip").stage = stage;
        recorder.share.revision += 1;
        let state = json!(recorder.share);
        drop(recorder);
        self.tell("share_changed", state);
    }

    /// And now it is on Discord.
    pub fn arrives(&self, id: &str) {
        let mut recorder = self.recorder();
        let clip = recorder.edit(id, |clip| clip.shared = Some(shared())).unwrap();
        recorder.share.jobs.retain(|job| job.clip_id != id);
        recorder.share.revision += 1;
        let state = json!(recorder.share);
        drop(recorder);
        self.tell("clip_changed", clip);
        self.tell("share_changed", state);
    }

    pub fn use_folder(&self, folder: &Path, clips: Vec<ClipMeta>) {
        let mut recorder = self.recorder();
        recorder.folder = folder.to_path_buf();
        recorder.clips = clips;
        drop(recorder);
        self.tell("config_changed", json!({ "clip_dir_resolved": folder }));
    }

    fn say(&self, notice: Notice) {
        let _ = self.tell.unbounded_send(notice);
    }
}

impl Link for StandIn {
    fn call(&self, command: &str, args: Map<String, Value>) -> Result<Value, String> {
        if !self.is_connected() {
            return Err("not connected".to_string());
        }
        let before = self.recorder().share.revision;
        let answer = self.recorder().answer(command, &args);
        let state = self.recorder().share.clone();
        if state.revision != before {
            self.tell("share_changed", json!(state));
        }
        if command == "share.delete"
            && let Ok(clip) = &answer
        {
            self.tell("clip_changed", clip.clone());
        }
        if command == "library.export"
            && let Ok(trim) = &answer
        {
            self.tell("clip_saved", trim.clone());
        }
        if matches!(command, "games.set" | "games.remove") && answer.is_ok() {
            let games = self.recorder().games.clone();
            self.tell("games_changed", json!({ "games": games }));
        }
        if command == "config.set"
            && let Ok(answer) = &answer
        {
            let mut changed = answer["accepted"].clone();
            changed["clip_dir_resolved"] = json!(self.recorder().folder);
            let (spec, registered) = (changed["clip_hotkey"].clone(), self.recorder().bound);
            self.tell("config_changed", changed);
            if spec.is_string() {
                self.tell("hotkey_rebound", json!({ "spec": spec, "registered": registered }));
            }
        }
        answer
    }

    fn is_connected(&self) -> bool {
        *self.connected.lock().unwrap()
    }

    fn is_there(&self) -> bool {
        true
    }

    fn ensure(&self) -> Result<(), String> {
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Where a newer Trix would come from. There is none until a test puts one there.
#[derive(Default)]
pub struct Shelf {
    pub newest: Mutex<Option<Release>>,
    /// Why nothing comes from there.
    pub closed: Mutex<Option<String>>,
    /// How often somebody came to look.
    pub looks: Mutex<usize>,
    /// What they were shown in their browser.
    pub pages: Mutex<Vec<String>>,
}

impl Updater for Shelf {
    fn look(&self) -> Result<Option<Release>, String> {
        *self.looks.lock().unwrap() += 1;
        match &*self.closed.lock().unwrap() {
            Some(why) => Err(why.clone()),
            None => Ok(self.newest.lock().unwrap().clone()),
        }
    }

    fn install(&self, _: &Release, report: &dyn Fn(UpdateState)) -> Result<(), String> {
        report(UpdateState::Downloading { received: 10, total: 100 });
        match &*self.closed.lock().unwrap() {
            Some(why) => Err(why.clone()),
            None => {
                report(UpdateState::Installing);
                report(UpdateState::Restarting);
                Ok(())
            }
        }
    }

    fn open(&self, page: &str) -> Result<(), String> {
        self.pages.lock().unwrap().push(page.to_string());
        Ok(())
    }
}

/// The computer it all runs on: which programs are open there, and what they look like.
#[derive(Default)]
pub struct Desk {
    pub open: Mutex<Vec<Game>>,
    /// Whose pictures somebody wanted to see, and how large.
    pub seen: Mutex<Vec<(PathBuf, u32)>>,
    /// What somebody was shown on Discord.
    pub posts: Mutex<Vec<Shared>>,
}

impl Programs for Desk {
    fn running(&self) -> Vec<Game> {
        self.open.lock().unwrap().clone()
    }

    fn in_file(&self, path: &Path) -> Option<Game> {
        let (exe, name) =
            (path.file_name()?.to_string_lossy(), path.file_stem()?.to_string_lossy());
        let path = path.to_string_lossy().into_owned();
        Some(Game { path, ..program(&exe, &name) })
    }

    fn show_post(&self, post: &Shared) -> Result<(), String> {
        self.posts.lock().unwrap().push(post.clone());
        Ok(())
    }

    /// A disc in a colour of its own, for every other one.
    fn picture(&self, path: &Path, size: u32) -> Option<Arc<RenderImage>> {
        self.seen.lock().unwrap().push((path.to_path_buf(), size));
        let number: u32 = path.to_string_lossy().bytes().map(u32::from).sum();
        if path.as_os_str().is_empty() || number % 2 == 1 {
            return None;
        }
        let (middle, tint) = (size as f32 / 2.0, (number % 200) as u8);
        let disc = image::RgbaImage::from_fn(size, size, |x, y| {
            let away = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle);
            let seen = ((middle - away).clamp(0.0, 1.0) * 255.0) as u8;
            image::Rgba([230 - tint, 90, 40 + tint, seen])
        });
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(disc)])))
    }
}

/// Dialogs that are answered before anybody could see them.
#[derive(Clone, Default)]
pub struct Picker {
    /// What the user picks next. If it is nothing, they change their mind.
    pub answer: Rc<RefCell<Option<String>>>,
    pub asked: Rc<RefCell<Vec<Pick>>>,
}

impl Picker {
    fn dialogs(&self) -> Dialogs {
        let picker = self.clone();
        Rc::new(move |what, _| {
            let (tell, picked) = oneshot::channel();
            picker.asked.borrow_mut().push(what);
            let _ = tell.send(Ok(picker.answer.take()));
            picked
        })
    }
}

/// Videos nobody sees. They remember what became of them.
#[derive(Clone, Default)]
pub struct Cinema {
    films: Rc<RefCell<Vec<Film>>>,
    /// Their files stay in use until [`Film::lets_go`].
    pub holds_on: Rc<Cell<bool>>,
}

#[derive(Clone)]
pub struct Film {
    pub file: PathBuf,
    pub how: How,
    /// Where it was put last.
    pub spot: Option<Spot>,
    pub shown: bool,
    pub playing: bool,
    /// How loud it was told to be. `None` until somebody did.
    pub volume: Option<u8>,
    /// Where it was sent, with the numbers.
    pub seeks: Vec<(u64, u32)>,
    pub over: bool,
    say: mpsc::UnboundedSender<Said>,
}

impl Film {
    pub fn says(&self, said: Said) {
        let _ = self.say.unbounded_send(said);
    }

    /// It has been put somewhere by then.
    pub fn place(&self) -> Bounds<Pixels> {
        self.spot.unwrap().bounds
    }

    /// Its file is free. The ones of a [`Cinema`] let go as soon as they are over,
    /// if it was not told otherwise.
    pub fn lets_go(&self) {
        self.say.close_channel();
    }
}

impl Cinema {
    pub fn videos(&self) -> Videos {
        let cinema = self.clone();
        Rc::new(move |file, how, _| {
            let (say, said) = mpsc::unbounded();
            let mut films = cinema.films.borrow_mut();
            films.push(Film {
                file: file.to_path_buf(),
                how,
                spot: None,
                shown: false,
                playing: true,
                volume: None,
                seeks: Vec::new(),
                over: false,
                say,
            });
            let ticket = Ticket { cinema: cinema.clone(), number: films.len() - 1 };
            Ok((Rc::new(ticket), said))
        })
    }

    /// All there have been.
    pub fn films(&self) -> Vec<Film> {
        self.films.borrow().clone()
    }

    /// The one that was begun last.
    pub fn last(&self) -> Film {
        self.films.borrow().last().unwrap().clone()
    }
}

/// What a page holds of a film.
struct Ticket {
    cinema: Cinema,
    number: usize,
}

impl Ticket {
    fn film(&self) -> RefMut<'_, Film> {
        RefMut::map(self.cinema.films.borrow_mut(), |films| &mut films[self.number])
    }
}

impl Video for Ticket {
    fn place(&self, spot: Spot, _: f32) {
        self.film().spot = Some(spot);
    }

    fn show(&self) {
        self.film().shown = true;
    }

    fn play(&self) {
        self.film().playing = true;
    }

    fn pause(&self) {
        self.film().playing = false;
    }

    fn seek(&self, to: u64, number: u32) {
        self.film().seeks.push((to, number));
    }

    fn volume(&self, level: u8) {
        self.film().volume = Some(level);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let holds_on = self.cinema.holds_on.get();
        let mut film = self.film();
        film.over = true;
        if !holds_on {
            film.lets_go();
        }
    }
}
