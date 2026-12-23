//! The program that sends clips, seen from the recorder. It is started for one
//! order and ends with that. Here it is told what to do, listened to, and ended
//! when it is not wanted any more or has gone silent.

use std::io::{BufReader, Write as _};
use std::os::windows::io::{AsHandle as _, AsRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

use anyhow::{Context as _, Result};
use trix_core::share::{Order, Word, line};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, TerminateProcess, WaitForSingleObject};

use crate::pipe::read_line_capped;
use crate::speed;

/// How to start it.
#[derive(Debug, Clone)]
pub(crate) struct Sender {
    pub(crate) program: PathBuf,
    pub(crate) args: Vec<String>,
    /// For the files it needs for a moment. Nobody else has anything in there.
    pub(crate) work: PathBuf,
}

/// The process, for everybody who may have to end it.
pub(crate) struct Process(OwnedHandle);

impl Process {
    /// Ends it, whatever it is at.
    pub(crate) fn end(&self) {
        // It fails if the process has ended already.
        let _ = unsafe { TerminateProcess(self.handle(), 1) };
    }

    /// Whether it is gone, at the latest after this time.
    pub(crate) fn gone_within(&self, wait: Duration) -> bool {
        let wait = wait.as_millis().try_into().unwrap_or(u32::MAX - 1);
        unsafe { WaitForSingleObject(self.handle(), wait) == WAIT_OBJECT_0 }
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle().cast())
    }
}

/// How it ended.
#[derive(Debug, PartialEq)]
pub(crate) enum End {
    /// With this as its last word.
    Said(Word),
    /// It had to be ended because nothing was heard of it.
    Silent,
    /// By itself, or somebody else has ended it.
    Broke,
}

/// One that has been given its order.
pub(crate) struct Helper {
    process: Arc<Process>,
    words: Receiver<Word>,
    /// Open for as long as it is wanted. When this ends, it ends itself.
    _input: ChildStdin,
}

/// How long it may take to be gone once there is nothing left to do.
const A_MOMENT: Duration = Duration::from_secs(2);

impl Helper {
    pub(crate) fn start(sender: &Sender, order: &Order) -> Result<Self> {
        let order = line(order)?;
        let mut child = Command::new(&sender.program)
            .args(&sender.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .with_context(|| format!("starting {}", sender.program.display()))?;
        // Somebody may be playing, and nobody waits for this in front of a game.
        speed::behind(HANDLE(child.as_raw_handle()));
        let mut input = child.stdin.take().context("it has no input")?;
        let output = child.stdout.take().context("it has no output")?;
        let process = child.as_handle().try_clone_to_owned().context("keeping hold of it")?;
        // A program that does not read this has ended, and the words tell that.
        let _ = input.write_all(order.as_bytes());

        let (say, words) = sync_channel(16);
        std::thread::Builder::new()
            .name("trix-share-words".into())
            .spawn(move || pass_on(output, &say))
            .context("starting the thread that listens to it")?;
        Ok(Self { process: Arc::new(Process(process)), words, _input: input })
    }

    pub(crate) fn process(&self) -> Arc<Process> {
        Arc::clone(&self.process)
    }

    /// Hears it out. `hear` is told every step, and what it ends with is the
    /// answer. More than `silence` without a word is too long, unless it has
    /// said so before.
    pub(crate) fn listen(self, silence: Duration, mut hear: impl FnMut(Word)) -> End {
        let mut patience = silence;
        let end = loop {
            match self.words.recv_timeout(patience) {
                Ok(Word::Patience { seconds }) => {
                    patience = silence.max(Duration::from_secs(seconds));
                }
                Ok(word) if word.is_last() => break End::Said(word),
                Ok(word) => {
                    patience = silence;
                    hear(word);
                }
                Err(RecvTimeoutError::Timeout) => break End::Silent,
                Err(RecvTimeoutError::Disconnected) => break End::Broke,
            }
        };
        // Its files are free only once it is gone.
        let said = matches!(end, End::Said(_));
        if !(said && self.process.gone_within(A_MOMENT)) {
            self.process.end();
            self.process.gone_within(A_MOMENT);
        }
        end
    }
}

/// Until its output ends, or makes no sense.
fn pass_on(output: ChildStdout, say: &SyncSender<Word>) {
    let mut output = BufReader::new(output);
    let mut line = String::new();
    while matches!(read_line_capped(&mut output, &mut line), Ok(true)) {
        let Ok(word) = serde_json::from_str(&line) else {
            tracing::warn!("the program that sends said something that is no word");
            return;
        };
        if say.send(word).is_err() {
            return;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Instant;

    use trix_proto::share::Secret;
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, IDLE_PRIORITY_CLASS,
        NORMAL_PRIORITY_CLASS,
    };

    use super::*;

    /// A folder with scripts for `examples/fake_helper.rs`.
    pub(crate) struct Scripts(pub(crate) PathBuf);

    impl Scripts {
        pub(crate) fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("trix-scripts-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        /// What happens at the next order of this kind, and at those after it.
        pub(crate) fn on(&self, order: &str, steps: &[&str]) {
            std::fs::write(self.0.join(format!("{order}.txt")), steps.join("\n")).unwrap();
        }

        /// Every order so far.
        pub(crate) fn asked(&self) -> Vec<Order> {
            let asked = std::fs::read_to_string(self.0.join("asked.txt")).unwrap_or_default();
            asked.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
        }

        pub(crate) fn sender(&self) -> Sender {
            let here = std::env::current_exe().unwrap();
            let program = here
                .ancestors()
                .map(|folder| folder.join("examples").join("fake_helper.exe"))
                .find(|program| program.is_file())
                .expect("`cargo test -p trix-daemon` builds it, with --lib it does not");
            let args = vec![self.0.to_string_lossy().into_owned()];
            Sender { program, args, work: self.0.join("work") }
        }
    }

    impl Drop for Scripts {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Long enough for a program that is started for the first time, which a
    /// virus scanner wants to look at.
    const SILENCE: Duration = Duration::from_millis(1500);

    fn order() -> Order {
        Order::Check { address: Secret("https://example".to_string()) }
    }

    fn run(scripts: &Scripts) -> (Vec<Word>, End, Duration) {
        let mut heard = Vec::new();
        let begun = Instant::now();
        let helper = Helper::start(&scripts.sender(), &order()).unwrap();
        let process = helper.process();
        let end = helper.listen(SILENCE, |word| heard.push(word));
        assert!(process.gone_within(Duration::ZERO), "it is still there");
        (heard, end, begun.elapsed())
    }

    #[test]
    fn it_gets_its_order_and_is_heard_out() {
        let scripts = Scripts::new("heard-out");
        scripts.on(
            "check",
            &[
                r#"{"word":"cutting"}"#,
                r#"{"word":"shrinking","percent":40}"#,
                r#"{"word":"deleted"}"#,
            ],
        );
        let (heard, end, _) = run(&scripts);
        assert_eq!(heard, [Word::Cutting, Word::Shrinking { percent: 40 }]);
        assert_eq!(end, End::Said(Word::Deleted));
        assert_eq!(scripts.asked(), [order()]);
    }

    #[test]
    fn one_that_goes_silent_is_ended() {
        let scripts = Scripts::new("silent");
        scripts.on("check", &[r#"{"word":"cutting"}"#, "hang"]);
        let (heard, end, took) = run(&scripts);
        assert_eq!((heard, end), (vec![Word::Cutting], End::Silent));
        assert!(took >= SILENCE && took < SILENCE * 4, "{took:?}");
    }

    /// It has said that the next word will take a while. The one after that may
    /// not.
    #[test]
    fn one_that_asks_for_patience_gets_it_once() {
        let scripts = Scripts::new("patience");
        let patience = r#"{"word":"patience","seconds":30}"#;
        scripts.on("check", &[patience, "wait 1700", r#"{"word":"cutting"}"#, "hang"]);
        let (heard, end, took) = run(&scripts);
        assert_eq!((heard, end), (vec![Word::Cutting], End::Silent));
        assert!(took >= Duration::from_millis(3200) && took < Duration::from_secs(15), "{took:?}");
    }

    #[test]
    fn one_that_breaks_or_babbles_is_noticed_at_once() {
        let scripts = Scripts::new("breaks");
        for steps in [&["break"][..], &[], &["hello", "hang"]] {
            scripts.on("check", steps);
            let (heard, end, took) = run(&scripts);
            assert_eq!((heard, end), (vec![], End::Broke), "{steps:?}");
            assert!(took < SILENCE, "{steps:?}: {took:?}");
        }
    }

    #[test]
    fn it_can_be_ended_from_elsewhere() {
        let scripts = Scripts::new("ended");
        scripts.on("check", &[r#"{"word":"patience","seconds":60}"#, "hang"]);
        let helper = Helper::start(&scripts.sender(), &order()).unwrap();
        let process = helper.process();
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            process.end();
        });
        assert_eq!(helper.listen(SILENCE, |_| ()), End::Broke);
        ending.join().unwrap();
    }

    /// The recorder may go in any way, also without being able to end anything.
    #[test]
    fn it_does_not_outlive_whoever_wanted_it() {
        let scripts = Scripts::new("outlive");
        scripts.on("check", &["hang"]);
        let helper = Helper::start(&scripts.sender(), &order()).unwrap();
        let process = helper.process();
        assert!(!process.gone_within(Duration::from_millis(300)));
        drop(helper);
        assert!(process.gone_within(Duration::from_secs(5)));
    }

    /// Somebody may be playing while a clip is on its way. But below everything
    /// else it would not come to an end, or even end when it is told to, beside
    /// a game that takes the whole processor.
    #[test]
    fn it_leaves_a_game_the_big_cores_and_still_gets_on() {
        let scripts = Scripts::new("game");
        scripts.on("check", &["hang"]);
        let helper = Helper::start(&scripts.sender(), &order()).unwrap();
        let process = helper.process();
        assert!(speed::is_behind(process.handle()), "it may have the big cores");
        // Windows hands a low class on to whatever is started, and GitHub runs the
        // tests in one.
        let own = unsafe { GetPriorityClass(GetCurrentProcess()) };
        let low = [IDLE_PRIORITY_CLASS.0, BELOW_NORMAL_PRIORITY_CLASS.0].contains(&own);
        let class = unsafe { GetPriorityClass(process.handle()) };
        assert_eq!(class, if low { own } else { NORMAL_PRIORITY_CLASS.0 });
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        let scripts = Scripts::new("not-there");
        let program = scripts.0.join("nothing.exe");
        let error = Helper::start(&Sender { program, ..scripts.sender() }, &order()).err();
        assert!(error.unwrap().to_string().contains("nothing.exe"));
    }
}
