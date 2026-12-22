//! Short messages in the corner that go away by themselves.

use std::time::{Duration, Instant};

use serde_json::Value;
use trix_proto::Event;

/// How long one stays.
const STAYS: Duration = Duration::from_secs(6);

/// More than this would cover the screen they are about.
const AT_ONCE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub tone: Tone,
    pub text: String,
}

impl Toast {
    pub fn info(text: impl Into<String>) -> Self {
        Self { tone: Tone::Info, text: text.into() }
    }

    pub fn problem(text: impl Into<String>) -> Self {
        Self { tone: Tone::Problem, text: text.into() }
    }
}

/// What to say when the recorder could not do something that was not asked for
/// here: a hotkey or another program wanted it.
pub fn complaint(event: &Event) -> Option<Toast> {
    let text = |name| event.data.get(name).and_then(Value::as_str);
    // Why Trix is not recording stands under the title bar, for as long as it is
    // true.
    let for_the_bar = text("cmd") == Some("arm");
    let why = text("error").filter(|_| event.event == "error" && !for_the_bar)?;
    Some(Toast::problem(why))
}

#[derive(Debug, Default)]
pub struct Toasts {
    /// Oldest first, each with its number and the moment it goes.
    shown: Vec<(u64, Toast, Instant)>,
    next: u64,
}

impl Toasts {
    pub fn add(&mut self, toast: Toast, now: Instant) {
        // Said again it stays longer, but is not shown twice.
        self.shown.retain(|(_, other, _)| *other != toast);
        if self.shown.len() >= AT_ONCE {
            self.shown.remove(0);
        }
        self.shown.push((self.next, toast, now + STAYS));
        self.next += 1;
    }

    /// Takes away those whose time is up.
    pub fn tidy(&mut self, now: Instant) {
        self.shown.retain(|(_, _, until)| *until > now);
    }

    /// When the next one goes.
    pub fn next_look(&self) -> Option<Instant> {
        self.shown.iter().map(|(_, _, until)| *until).min()
    }

    /// Each with a number that no other one ever had.
    pub fn iter(&self) -> impl Iterator<Item = (u64, &Toast)> {
        self.shown.iter().map(|(number, toast, _)| (*number, toast))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_the_recorder_could_not_do_is_said() {
        let said = |event: &str, data| complaint(&Event::new(event, data));
        let clip = json!({ "cmd": "clip", "error": "the disk is full" });
        assert_eq!(said("error", clip.clone()), Some(Toast::problem("the disk is full")));
        assert_eq!(said("error", json!({ "cmd": "arm", "error": "no monitor" })), None);
        assert_eq!(said("clip_failed", clip), None);
        assert_eq!(said("error", json!({ "cmd": "clip" })), None);
    }

    fn texts(toasts: &Toasts) -> Vec<&str> {
        toasts.iter().map(|(_, toast)| toast.text.as_str()).collect()
    }

    #[test]
    fn each_goes_after_six_seconds() {
        let start = Instant::now();
        let mut toasts = Toasts::default();
        assert_eq!(toasts.next_look(), None);
        toasts.add(Toast::info("first"), start);
        toasts.add(Toast::problem("second"), start + Duration::from_secs(2));
        assert_eq!(toasts.next_look(), Some(start + STAYS));
        toasts.tidy(start + Duration::from_millis(5999));
        assert_eq!(texts(&toasts), ["first", "second"]);
        toasts.tidy(start + STAYS);
        assert_eq!(texts(&toasts), ["second"]);
        toasts.tidy(start + Duration::from_secs(8));
        assert_eq!(toasts.next_look(), None);
    }

    #[test]
    fn the_same_words_are_shown_once() {
        let start = Instant::now();
        let mut toasts = Toasts::default();
        toasts.add(Toast::problem("no"), start);
        toasts.add(Toast::info("yes"), start);
        let first = toasts.iter().next().map(|(number, _)| number);
        toasts.add(Toast::problem("no"), start + Duration::from_secs(3));
        assert_eq!(texts(&toasts), ["yes", "no"]);
        assert_eq!(toasts.next_look(), Some(start + STAYS));
        assert!(
            toasts.iter().all(|(number, _)| Some(number) != first),
            "a new message is read out"
        );
    }

    #[test]
    fn they_never_fill_the_screen() {
        let start = Instant::now();
        let mut toasts = Toasts::default();
        for text in ["a", "b", "c", "d", "e"] {
            toasts.add(Toast::info(text), start);
        }
        assert_eq!(texts(&toasts), ["b", "c", "d", "e"]);
    }
}
