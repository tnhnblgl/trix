//! The window with the recorder itself. In all other tests that one is made up, and so
//! is everything it says.
//!
//! It is a program of its own, so this runs only when it is asked for:
//!
//! ```text
//! powershell -File scripts\build-app.ps1
//! cargo test -p trix-window with_recorder -- --ignored
//! ```
//!
//! Nothing is recorded, because it is told to record a monitor that does not exist. All
//! there is to see of it is a tray icon, for a few seconds.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use trix_client::daemon::{Notice, RecorderProgram, Supervisor, pipe_exists};
use trix_client::peer::Peer;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_HOTKEY};
use windows::core::w;

use super::tests::{Opened, open_in, what_is_told};
use crate::clock;
use crate::link::Link;
use crate::programs::{OfWindows, Programs};
use crate::stand_in::{Props, StandIn, program};
use crate::video::Said;
use crate::world::World;

/// What the window may say to it. Whoever sits at this computer would notice the rest:
/// a sound, an Explorer window, something else on the clipboard.
const HARMLESS: [&str; 22] = [
    "arm",
    "audio.inputs",
    "config.get",
    "config.set",
    "encoders.list",
    "games.list",
    "games.remove",
    "games.set",
    "library.delete",
    "library.export",
    "library.favorite",
    "library.keyframes",
    "library.list",
    "library.rename",
    "monitors.list",
    "share.connect",
    "share.get",
    "share.set",
    "shots.delete",
    "shots.list",
    "shutdown",
    "status",
];

struct Careful(Arc<Supervisor>);

impl Link for Careful {
    fn call(&self, command: &str, args: Map<String, Value>) -> Result<Value, String> {
        let changes_windows = args.get("values").is_some_and(|all| !all["autostart"].is_null());
        // Any other address goes no further than the recorder's own helper.
        let asks_discord = args.get("address").is_some_and(|it| it.to_string().contains("discord"));
        let harmless = HARMLESS.contains(&command) && !changes_windows && !asks_discord;
        assert!(harmless, "{command} {args:?}");
        self.0.call(command, args)
    }

    fn is_connected(&self) -> bool {
        self.0.is_connected()
    }

    fn is_there(&self) -> bool {
        pipe_exists()
    }

    /// It would start one with the settings and the clips of whoever sits here.
    fn ensure(&self) -> Result<(), String> {
        Err("this one is not to be replaced".to_string())
    }

    fn stop(&self) -> Result<(), String> {
        self.0.stop()
    }
}

/// There is one pipe, and so one recorder at a time.
static ALONE: Mutex<()> = Mutex::new(());

/// The recorder, and the folder with everything it knows.
struct Running {
    home: PathBuf,
    program: PathBuf,
    recorder: Child,
    _alone: MutexGuard<'static, ()>,
}

impl Running {
    fn start() -> Self {
        let alone = ALONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(!pipe_exists(), "Trix is running. Quit it first.");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..");
        let program = root.join(r"target\app\Trix.exe");
        assert!(program.exists(), "powershell -File scripts\\build-app.ps1");
        let home = std::env::temp_dir().join(format!("trix-with-recorder-{}", std::process::id()));
        let clips = home.join("clips");
        let filled = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(root.join(r"scripts\sample-library.ps1"))
            .arg("-Folder")
            .arg(&clips)
            .args(["-Shots", "6"])
            .status();
        assert!(filled.unwrap().success());
        fs::create_dir_all(home.join("trix")).unwrap();
        let settings = format!(
            "clip_dir = '{}'\nmonitor_index = 9\nreplay_seconds = 5\n\
             clip_hotkey = \"ctrl+alt+shift+f9\"\nscreenshot_hotkey = \"ctrl+alt+shift+f8\"\n\
             clip_sound = false\nscreenshot_sound = false\n\
             discord_presence = false\ncheck_for_updates = false\n",
            clips.display()
        );
        fs::write(home.join(r"trix\config.toml"), settings).unwrap();
        let recorder = Command::new(&program)
            .arg("--background")
            .env("APPDATA", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let running = Self { home, program, recorder: recorder.unwrap(), _alone: alone };
        wait_until("it answers", pipe_exists);
        running
    }

    /// It keeps what it has read, but takes this for its first time.
    fn forget(&self) {
        fs::remove_file(self.home.join(r"trix\config.toml")).unwrap();
    }

    /// What it has written down about the clip with this title.
    fn clip(&self, title: &str) -> Option<Value> {
        let files = fs::read_dir(self.home.join("clips")).unwrap().map(|file| file.unwrap().path());
        let clips = files.filter(|file| file.extension().is_some_and(|ending| ending == "json"));
        let mut clips = clips.map(|file| {
            serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap_or_default()
        });
        clips.find(|clip| clip["title"] == title)
    }

    fn settings(&self) -> String {
        fs::read_to_string(self.home.join(r"trix\config.toml")).unwrap()
    }

    /// Those with settings of their own. The first one makes the file.
    fn games(&self) -> String {
        fs::read_to_string(self.home.join(r"trix\games.toml")).unwrap_or_default()
    }

    /// What is set up about sharing.
    fn sharing(&self) -> String {
        fs::read_to_string(self.home.join(r"trix\share.toml")).unwrap_or_default()
    }

    fn shots(&self) -> usize {
        fs::read_dir(self.home.join(r"clips\Screenshots")).unwrap().count()
    }

    /// Asks it to go, and waits until it has.
    fn end(&mut self, link: &Supervisor) {
        link.call("shutdown", Map::new()).unwrap();
        wait_until("it goes", || self.recorder.try_wait().unwrap().is_some());
        assert!(self.recorder.wait().unwrap().success());
    }
}

fn wait_until(what: &str, is_so: impl FnMut() -> bool) {
    let (begun, mut is_so) = (Instant::now(), is_so);
    while !is_so() {
        assert!(begun.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.recorder.kill();
        let _ = self.recorder.wait();
        let _ = fs::remove_dir_all(&self.home);
    }
}

struct Together<'a> {
    window: Opened<'a>,
    /// What the recorder has said and the window has not heard yet. gpui's tests want to
    /// be woken by nobody else.
    said: mpsc::Receiver<Notice>,
    tell: UnboundedSender<Notice>,
    link: Arc<Supervisor>,
    running: Running,
}

impl<'a> Together<'a> {
    fn open(cx: &'a mut TestAppContext, running: Running) -> Self {
        let (say, said) = mpsc::channel();
        let program = RecorderProgram { program: running.program.clone(), args: Vec::new() };
        // The window would have a recorder go that is not the program it runs in.
        let me = std::env::current_exe().and_then(fs::canonicalize).ok();
        let link = Supervisor::start(program, move |notice| {
            let _ = say.send(match notice {
                Notice::Connected { status, peer } => {
                    Notice::Connected { status, peer: Peer { exe: me.clone(), ..peer } }
                }
                other => other,
            });
        });
        let (tell, told) = unbounded();
        let (nobody, _) = StandIn::new(Vec::new());
        let props = Props::default();
        let world = World {
            link: Arc::new(Careful(Arc::clone(&link))),
            clock: clock::of_windows(),
            ..props.world(&nobody)
        };
        let window = open_in(cx, world, told, nobody, props);
        window.cx.simulate_accessibility_activation();
        Self { window, said, tell, link, running }
    }

    /// Waits until this is so. The recorder takes its time, and the window's clock goes
    /// along.
    fn until(&mut self, what: &str, is_so: impl Fn(&mut Self) -> bool) {
        let begun = Instant::now();
        loop {
            while let Ok(notice) = self.said.try_recv() {
                let _ = self.tell.unbounded_send(notice);
            }
            self.window.wait(Duration::from_millis(20));
            if is_so(self) {
                return;
            }
            if begun.elapsed() > Duration::from_secs(10) {
                let names = self.names();
                panic!("{what}\nsaid: {:?}\n{}", self.window.said(), names.join("\n"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// What a screen reader is told, one line for each thing there is.
    fn names(&mut self) -> Vec<String> {
        let nodes = what_is_told(&mut self.window);
        let names = nodes.iter().map(|node| {
            let parts = ["role", "label", "value"].map(|part| node[part].as_str().unwrap_or(""));
            parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
        });
        names.collect()
    }

    fn hears(&mut self, what: &str) -> bool {
        self.names().iter().any(|name| name.starts_with(what))
    }

    fn cards(&mut self) -> usize {
        self.names().iter().filter(|name| name.starts_with("ListBoxOption")).count()
    }

    /// What a slider or a number stands at.
    fn value(&mut self, name: &str) -> f64 {
        let nodes = what_is_told(&mut self.window);
        let node =
            nodes.iter().find(|node| node["label"] == name && !node["numeric_value"].is_null());
        node.map_or(f64::NAN, |node| node["numeric_value"].as_f64().unwrap())
    }
}

#[gpui::test]
#[ignore = "needs target\\app\\Trix.exe, which shows a tray icon meanwhile"]
fn they_understand_each_other(cx: &mut TestAppContext) {
    let mut both = Together::open(cx, Running::start());

    // The clips.
    both.until("all clips", |both| both.cards() == 12);
    assert!(both.hears("ListBoxOption Sunset 1, 0:04, Today "));
    both.until("why nothing is recorded", |both| both.hears("Button Choose monitor"));
    assert!(both.hears("Button Not recording"));
    both.window.keys("right right menu down enter");
    both.until("a favourite", |both| {
        both.running.clip("Sunset 2").is_some_and(|clip| clip["favorite"] == true)
    });
    both.window.keys("menu down down enter");
    both.window.write("Şık gol");
    both.window.keys("enter");
    both.until("another title", |both| both.running.clip("Şık gol").is_some());
    let name =
        both.names().into_iter().find(|name| name.starts_with("ListBoxOption Şık gol, 0:04"));
    assert!(name.as_ref().is_some_and(|name| name.ends_with(", favourite")), "{name:?}");

    // The page of one.
    both.window.keys("enter");
    both.until("its page", |both| both.hears("Label Clip 2 of 12"));
    both.until("somewhere to share", |both| both.window.is_there("share"));
    both.window.click("share");
    assert!(both.hears("AlertDialog Send clips to Discord"));
    both.window.keys("escape");
    both.window.says(Said::At { at: 1_400, seek: 0 });
    both.window.keys("i");
    assert_eq!(both.value("Trim start"), 1.0, "the recorder said where it can cut");
    both.window.says(Said::At { at: 3_000, seek: 0 });
    both.window.keys("o ctrl-e");
    both.until("a new clip", |both| both.hears("Label Clip 3 of 13"));
    let part = both.running.clip("Şık gol (trimmed)").unwrap();
    assert!(part["duration_ms"].as_u64().unwrap().abs_diff(2_000) <= 100, "{part}");
    both.window.keys("delete");
    both.window.click("go");
    both.until("it is gone", |both| both.running.clip("Şık gol").is_none());
    both.until("the next one", |both| both.hears("Label Clip 3 of 12"));
    both.window.keys("escape");
    both.until("the list", |both| both.cards() == 12);

    // The screenshots.
    both.window.click("Shots");
    both.until("all screenshots", |both| both.cards() == 6);
    both.window.keys("right enter");
    both.until("a large one", |both| both.hears("Label Screenshot 1 of 6"));
    both.window.keys("escape delete");
    both.window.click("go");
    both.until("one less", |both| both.cards() == 5 && both.running.shots() == 10);

    // The settings.
    both.window.click("fix");
    both.until("the settings", |both| both.value("Replay buffer") == 5.0);
    assert!(both.hears("ComboBox Monitor Not connected"));
    both.window.click("monitor_index");
    both.until("a real monitor", |both| both.names().iter().any(|name| name.contains('×')));
    both.window.keys("escape");
    both.window.click("replay_seconds-more");
    both.until("a number that is saved", |both| {
        both.running.settings().contains("replay_seconds = 6")
    });
    both.link.call("config.set", args(json!({ "values": { "fps": 30 } }))).unwrap();
    both.until("what somebody else has set", |both| both.value("Frame rate") == 30.0);
    both.window.bring("clip_hotkey");
    both.window.click("clip_hotkey");
    both.window.keys("f24");
    both.until("a hotkey", |both| {
        both.running.settings().contains("clip_hotkey = \"f24\"")
            && both.window.shows("clip_hotkey") == "f24"
    });
    assert!(!both.hears("Status F24 is already taken"));

    // A game with settings of its own.
    *both.window.desk.open.lock().unwrap() = vec![program("Şah.exe", "Şah")];
    both.window.click("to-games");
    both.window.click("add-game");
    both.window.click("Şah");
    both.until("a game", |both| both.running.games().contains("name = \"Şah\""));
    assert!(both.hears("Heading Şah") && both.value("Frame rate") == 30.0);
    both.window.click("fps-more");
    both.until("a frame rate of its own", |both| both.running.games().contains("fps = 31"));
    assert!(both.running.settings().contains("fps = 30"), "and all others keep the usual one");
    let more = json!({ "exe": "şah.EXE", "name": "Satranç", "settings": { "fps": 144 } });
    both.link.call("games.set", args(json!({ "game": more }))).unwrap();
    both.until("what somebody else has set", |both| both.value("Frame rate") == 144.0);
    assert!(both.hears("Heading Satranç"));
    both.window.click("reset-fps");
    both.until("the usual one again", |both| !both.running.games().contains("fps"));
    both.window.click("remove-game");
    both.until("none", |both| !both.running.games().contains("Satranç"));
    assert!(both.hears("Button Add a game") && !both.hears("Button Satranç"));

    // Sharing. The part of Trix that sends clips begins, and refuses what cannot be the
    // address of a channel. It does not ask Discord about that.
    both.window.click("to-sharing");
    both.window.click("webhook");
    both.window.write("https://example.com/api/webhooks/1/a-secret");
    both.window.keys("enter");
    both.until("a refusal", |both| both.hears("Status That is no webhook URL."));
    assert!(both.window.is_there("webhook"));
    both.window.click("2");
    both.until("a level", |both| both.running.sharing().contains("boost_level = 2"));
    assert!(!both.running.sharing().contains("a-secret"));

    both.window.bring("diagnostics");
    both.window.click("copy-diagnostics");
    let told = |both: &mut Together<'_>| {
        let copied = both.window.cx.read_from_clipboard();
        copied.and_then(|copied| copied.text()).unwrap_or_default()
    };
    both.until("the diagnostics", |both| told(both).contains("Trix "));
    let told = told(&mut both);
    let user = std::env::var("USERNAME").unwrap();
    assert!(!told.contains(&user) && !told.contains(":\\"), "{told}");

    both.running.end(&both.link);
}

/// Every program that is open now is put on the list. So one of them is in front, whatever
/// somebody does at this computer meanwhile.
#[gpui::test]
#[ignore = "needs target\\app\\Trix.exe, which shows a tray icon meanwhile"]
fn the_recorder_knows_which_game_is_in_front(cx: &mut TestAppContext) {
    let mut both = Together::open(cx, Running::start());
    let playing = |both: &mut Together<'_>| {
        let status = both.link.call("status", Map::new()).unwrap();
        status["game"].as_str().map(str::to_string)
    };
    both.until("it listens", |both| both.link.is_connected());
    assert_eq!(playing(&mut both), None);
    let mut open = OfWindows.running();
    open.push(program("explorer.exe", "The desktop"));
    for game in &open {
        both.link.call("games.set", args(json!({ "game": game }))).unwrap();
    }
    both.until("the one in front", |both| playing(both).is_some());
    let name = playing(&mut both).unwrap();
    let front: Vec<_> = open.iter().filter(|game| game.name == name).collect();
    assert!(!front.is_empty());

    // Its row says the same as the list of programs.
    both.window.click("Settings");
    both.until("its row", |both| both.hears(&format!("Button {name}")));
    for game in front {
        both.link.call("games.remove", args(json!({ "exe": game.exe }))).unwrap();
    }
    assert_ne!(playing(&mut both), Some(name), "it is not on the list any more");
    both.running.end(&both.link);
}

/// Up to its last button: with a real monitor chosen, that one starts a recording.
#[gpui::test]
#[ignore = "needs target\\app\\Trix.exe, which shows a tray icon meanwhile"]
fn they_go_through_the_first_run(cx: &mut TestAppContext) {
    let running = Running::start();
    running.forget();
    let mut both = Together::open(cx, running);
    both.until("the first question", |both| both.hears("Heading Which screen do you play on?"));
    both.until("a real monitor", |both| both.hears("RadioButton Display 1 · "));
    both.window.click("step-on");
    both.until("the second one", |both| both.hears("Heading Press your clip hotkey"));
    both.window.click("clip_hotkey");
    both.window.keys("f24");
    both.until("the hotkey is free", |both| both.hears("Status Waiting for a press."));
    // As Windows says it when the keys are pressed.
    let press = || unsafe {
        let recorder = FindWindowW(w!("TrixDaemonWindow"), w!("Trix"))?;
        PostMessageW(Some(recorder), WM_HOTKEY, WPARAM(1), LPARAM(0))
    };
    press().unwrap();
    both.until("it was heard", |both| both.hears("Status Trix received it."));
    both.window.click("step-on");
    let clips = both.running.home.join("clips");
    let folder = format!("Label {}", clips.display());
    both.until("where the clips go", |both| {
        both.names().iter().any(|name| name.starts_with(&folder))
    });
    assert!(both.hears("Button Finish"));
    let state = both.link.call("status", Map::new()).unwrap()["state"].clone();
    assert_eq!(state, "idle", "nobody has asked for a recording yet");
    both.running.end(&both.link);
}

fn args(of: Value) -> Map<String, Value> {
    of.as_object().cloned().unwrap()
}
