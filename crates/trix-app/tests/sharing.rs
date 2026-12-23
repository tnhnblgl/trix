//! A clip on its way to Discord, with everything as it is on a user's computer: the
//! recorder as a program, the one that sends as another, and the pipe a window would use.
//! Only Discord is one of our own.
//!
//! There can be one recorder at a time, so no Trix may run while this does. Nothing of the
//! user's is touched, nothing is recorded, and all there is to see is a tray icon.
//!
//! ```text
//! cargo build -p trix-share -p trix-app --examples
//! TRIX_TEST_CLIP=... cargo test -p trix-app --test sharing -- --ignored --test-threads 1
//! ```
//!
//! `TRIX_TEST_CLIP` is a real clip of more than 20 MB.

#[path = "../../trix-share/tests/our_discord/mod.rs"]
mod our_discord;

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use our_discord::{Answer, Asked, LINK, OurDiscord, TOKEN, address, posted};
use serde_json::{Value, json};

const PIPE: &str = r"\\.\pipe\trix-control";
const ID: &str = "20261222_211405";
const OTHER: &str = "20261222_220000";
const WEBHOOK: &str =
    r#"{"id":"1184561234567890123","name":"Trix clips","channel_id":"33","guild_id":"22"}"#;

/// `target/debug/examples` or wherever this one lies.
fn example(name: &str) -> PathBuf {
    let here = std::env::current_exe().unwrap();
    here.ancestors()
        .map(|folder| folder.join("examples").join(name))
        .find(|program| program.is_file())
        .unwrap_or_else(|| panic!("{name} is not built, see above"))
}

/// A Discord that takes a clip at the speed of `pause` for each 64 KiB.
fn discord(pause: Duration) -> OurDiscord {
    OurDiscord::new(move |asked: &Asked, _| {
        match (&*asked.method, asked.path.contains("messages")) {
            ("GET", false) => Answer::Say(200, WEBHOOK.to_string()),
            ("DELETE", _) => Answer::Say(204, String::new()),
            ("POST", _) if !pause.is_zero() => Answer::Slowly(pause, 200, posted("99", "33")),
            _ => Answer::Say(200, posted("99", "33")),
        }
    })
}

/// A recorder with two clips, in a folder of its own that is gone afterwards.
struct Recorder {
    folder: PathBuf,
    process: Child,
    say: trix_pipe::WriteHalf,
    /// Everything it has said, answers and events.
    lines: Receiver<Value>,
    asked: u64,
}

impl Recorder {
    fn start(name: &str, discord: &OurDiscord) -> Self {
        assert!(trix_pipe::open(PIPE).is_err(), "Trix is running. Close it first.");
        let folder =
            std::env::temp_dir().join(format!("trix-sharing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for inside in ["clips", "temp", "appdata/trix"] {
            std::fs::create_dir_all(folder.join(inside)).unwrap();
        }
        let clip = std::env::var_os("TRIX_TEST_CLIP").expect("which clip?");
        for id in [ID, OTHER] {
            std::fs::copy(&clip, folder.join("clips").join(format!("{id}.mp4"))).unwrap();
        }
        let clips = folder.join("clips").to_string_lossy().replace('\\', "/");
        std::fs::write(
            folder.join("appdata/trix/config.toml"),
            format!("clip_dir = \"{clips}\"\nclip_sound = false\nauto_arm = false\n"),
        )
        .unwrap();
        let log = std::fs::File::create(folder.join("log.txt")).unwrap();
        let process = Command::new(example("recorder.exe"))
            .arg("--verbose")
            .env("APPDATA", folder.join("appdata"))
            .env("LOCALAPPDATA", folder.join("appdata"))
            .env("TEMP", folder.join("temp"))
            .env("TMP", folder.join("temp"))
            .env("TRIX_HELPER", example("helper.exe"))
            .env("TRIX_OUR_DISCORD", &discord.base)
            .stdin(Stdio::null())
            .stderr(log.try_clone().unwrap())
            .stdout(log)
            .spawn()
            .unwrap();

        let begun = Instant::now();
        let (read, say) = loop {
            match trix_pipe::open(PIPE) {
                Ok(both) => break both,
                Err(e) => assert!(begun.elapsed() < Duration::from_secs(20), "{e}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let (heard, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(read).lines().map_while(Result::ok) {
                if heard.send(serde_json::from_str(&line).unwrap()).is_err() {
                    return;
                }
            }
        });
        Self { folder, process, say, lines, asked: 0 }
    }

    /// Asks, and gives the answer with everything that came before it.
    fn ask(&mut self, cmd: &str, args: Value) -> (Value, Vec<Value>) {
        self.asked += 1;
        let id = self.asked;
        let mut request = args;
        request["id"] = json!(id);
        request["cmd"] = json!(cmd);
        self.say.write_all(format!("{request}\n").as_bytes()).unwrap();
        let mut before = Vec::new();
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(40)).expect("an answer");
            if line["id"] == json!(id) {
                return (line, before);
            }
            before.push(line);
        }
    }

    /// Asks for something that works.
    fn done(&mut self, cmd: &str, args: Value) -> Value {
        let (answer, _) = self.ask(cmd, args);
        assert_eq!(answer["ok"], json!(true), "{cmd}: {answer}");
        answer["data"].clone()
    }

    /// Every event until one is wanted, that one included.
    fn until(&self, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut heard = Vec::new();
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(60)).expect("an event");
            let last = wanted(&line);
            heard.push(line);
            if last {
                return heard;
            }
        }
    }

    fn until_nothing_is_on_its_way(&self) -> Vec<Value> {
        self.until(|it| it["event"] == "share_changed" && it["data"]["jobs"] == json!([]))
    }

    /// What is left of the files it needs for a moment.
    fn left_behind(&self) -> Vec<PathBuf> {
        fn all(folder: &Path, into: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                match entry.path() {
                    path if path.is_dir() => all(&path, into),
                    path => into.push(path),
                }
            }
        }
        let mut left = Vec::new();
        all(&self.folder.join("temp"), &mut left);
        left
    }

    fn sent(&self, to: &OurDiscord) -> Vec<Asked> {
        to.asked().into_iter().filter(|asked| asked.method == "POST").collect()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

/// How many programs of this name run.
fn running(name: &str) -> usize {
    let list = Command::new("tasklist").args(["/fo", "csv", "/nh"]).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout).to_lowercase();
    list.lines().filter(|line| line.starts_with(&format!("\"{name}\""))).count()
}

fn gone(name: &str, within: Duration) -> bool {
    let begun = Instant::now();
    while running(name) > 0 {
        if begun.elapsed() > within {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Set up, sent, linked and deleted, as somebody would do it.
#[test]
#[ignore = "needs a real clip, and that no Trix runs"]
fn from_the_button_to_the_channel() {
    let ours = discord(Duration::ZERO);
    let mut recorder = Recorder::start("whole", &ours);
    let state = recorder.done("share.get", json!({}));
    assert_eq!((&state["available"], &state["channel"]), (&json!(true), &Value::Null));
    let state = recorder.done("share.connect", json!({"address": address()}));
    assert_eq!(state["channel"], json!({"name": "Trix clips"}));

    let begun = Instant::now();
    recorder.done("share.send", json!({"clip_id": ID, "shrink": true}));
    let heard = recorder.until_nothing_is_on_its_way();
    println!("sent after {:?}, {} events", begun.elapsed(), heard.len());
    let stages: Vec<&str> =
        heard.iter().filter_map(|it| it["data"]["jobs"][0]["stage"].as_str()).collect();
    assert!(stages.contains(&"shrinking") && stages.contains(&"sending"), "{stages:?}");
    let clip = heard.iter().find(|it| it["event"] == "clip_changed").expect("the clip knows it");
    let bytes = clip["data"]["shared"]["bytes"].as_u64().unwrap();
    let (name, video) = recorder.sent(&ours)[0].file();
    assert_eq!((name, video.len() as u64), (format!("clip_{ID}.mp4"), bytes));
    assert!(bytes <= 20 * 1024 * 1024 && bytes > 15 * 1024 * 1024, "{bytes}");
    assert_eq!(recorder.left_behind(), Vec::<PathBuf>::new());

    let link = recorder.done("share.link", json!({"clip_id": ID}));
    assert_eq!(link["url"], json!(LINK));
    let clip = recorder.done("share.delete", json!({"clip_id": ID}));
    assert_eq!(clip.get("shared"), None);
    let (refused, _) = recorder.ask("share.link", json!({"clip_id": ID}));
    assert_eq!(refused["ok"], json!(false));
    assert!(gone("helper.exe", Duration::from_secs(3)));

    // The address is with Discord, sealed in one file, and nowhere else.
    let secret = |text: &str| text.contains(TOKEN);
    assert!(ours.asked().iter().all(|asked| secret(&asked.path)));
    for (file, kept) in [("log.txt", "Trix clips"), ("appdata/trix/share.toml", "sealed")] {
        let text = std::fs::read_to_string(recorder.folder.join(file)).unwrap();
        assert!(!secret(&text), "{file}");
        // The other half of it: that this is the file it would be in.
        assert!(file == "log.txt" || text.contains(kept), "{text}");
    }
    let said: Vec<Value> = heard.into_iter().chain([state, link, clip, refused]).collect();
    assert!(!secret(&json!(said).to_string()));
}

/// Called off, and the recorder told to quit, both in the middle of it.
#[test]
#[ignore = "needs a real clip, and that no Trix runs"]
fn nothing_goes_on_that_is_not_wanted() {
    let slow = discord(Duration::from_millis(200));
    let mut recorder = Recorder::start("stopped", &slow);
    recorder.done("share.connect", json!({"address": address()}));
    recorder.done("share.set", json!({"boost_level": 3}));
    let sending = |it: &Value| it["data"]["jobs"][0]["stage"] == "sending";
    let shrinking = |it: &Value| it["data"]["jobs"][0]["stage"] == "shrinking";

    recorder.done("share.send", json!({"clip_id": ID, "shrink": false}));
    recorder.until(sending);
    let begun = Instant::now();
    recorder.done("share.cancel", json!({"clip_id": ID}));
    assert!(gone("helper.exe", Duration::from_secs(3)));
    println!("called off in {:?}", begun.elapsed());

    // While the graphics card is at it.
    recorder.done("share.set", json!({"boost_level": 0}));
    recorder.done("share.send", json!({"clip_id": ID, "shrink": true}));
    recorder.done("share.send", json!({"clip_id": OTHER, "shrink": true}));
    recorder.until(|it| shrinking(it) && it["data"]["jobs"][0]["percent"].as_u64() > Some(5));
    recorder.done("share.cancel", json!({"clip_id": OTHER}));
    let begun = Instant::now();
    recorder.done("shutdown", json!({}));
    recorder.process.wait().unwrap();
    println!("ended in {:?}", begun.elapsed());
    assert!(begun.elapsed() < Duration::from_secs(4), "{:?}", begun.elapsed());
    assert_eq!(running("helper.exe"), 0);
    assert_eq!(recorder.left_behind(), Vec::<PathBuf>::new());
    assert!(!recorder.folder.join("temp/Trix-share").exists());
}

/// The recorder is ended from outside, so it can tell nobody.
#[test]
#[ignore = "needs a real clip, and that no Trix runs"]
fn what_sends_does_not_outlive_the_recorder() {
    let slow = discord(Duration::from_millis(200));
    let mut recorder = Recorder::start("killed", &slow);
    recorder.done("share.connect", json!({"address": address()}));
    recorder.done("share.send", json!({"clip_id": ID, "shrink": true}));
    let shrinking = |it: &Value| it["data"]["jobs"][0]["stage"] == "shrinking";
    recorder.until(|it| shrinking(it) && it["data"]["jobs"][0]["percent"].as_u64() > Some(5));
    assert_eq!(running("helper.exe"), 1);
    recorder.process.kill().unwrap();
    assert!(gone("helper.exe", Duration::from_secs(3)));
}

/// Twenty clips in a row, one after the other, half of them made smaller. The recorder
/// runs for days, and must be the same afterwards.
#[test]
#[ignore = "needs a real clip, and that no Trix runs"]
fn twenty_clips_leave_nothing_in_the_recorder() {
    let ours = discord(Duration::ZERO);
    let mut recorder = Recorder::start("twenty", &ours);
    let at_first = Used::by(&recorder.process);
    recorder.done("share.connect", json!({"address": address()}));
    let mut after = Vec::new();
    for round in 0..10 {
        for (level, shrink) in [(0, true), (3, false)] {
            recorder.done("share.set", json!({"boost_level": level}));
            recorder.done("share.send", json!({"clip_id": ID, "shrink": shrink}));
            let heard = recorder.until_nothing_is_on_its_way();
            assert!(heard.iter().any(|it| it["event"] == "clip_changed"), "{:?}", heard.last());
        }
        if round == 0 || round == 9 {
            after.push(Used::by(&recorder.process));
        }
    }
    println!("at first {at_first:?}\nafter 2 {:?}\nafter 20 {:?}", after[0], after[1]);
    assert_eq!(recorder.sent(&ours).len(), 20);
    assert_eq!(recorder.left_behind(), Vec::<PathBuf>::new());
    assert!(after[1].handles <= after[0].handles + 2, "handles");
    assert!(after[1].threads <= after[0].threads, "threads");
    assert!(after[1].private_kib <= after[0].private_kib + 300, "memory");
    assert_eq!(after[1].modules, at_first.modules, "libraries");
}

#[derive(Debug)]
struct Used {
    private_kib: u64,
    handles: u64,
    threads: u64,
    modules: u64,
}

impl Used {
    fn by(process: &Child) -> Self {
        // Whatever ended just now is given a moment to be gone.
        std::thread::sleep(Duration::from_millis(1500));
        let ask = format!(
            "$p = Get-Process -Id {}; \"$($p.PrivateMemorySize64 / 1KB) $($p.HandleCount) \
             $($p.Threads.Count) $($p.Modules.Count)\"",
            process.id()
        );
        let told = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ask])
            .output()
            .unwrap();
        let told = String::from_utf8_lossy(&told.stdout).into_owned();
        let numbers: Vec<u64> =
            told.split_whitespace().map(|it| it.parse::<f64>().unwrap() as u64).collect();
        let [private_kib, handles, threads, modules] = numbers[..] else { panic!("{told}") };
        Self { private_kib, handles, threads, modules }
    }
}
