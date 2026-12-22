//! Setting Trix up: which screen, whether the hotkey gets through, and where
//! the clips go.
//!
//! Three things that are wrong on enough computers to ask about them, and
//! nothing else. The screen is saved at the end only, because the first saved
//! setting is what ends the first run. A hotkey has to be saved to find out
//! whether Windows gives it to Trix, so whoever changes that one and then closes
//! the window has set Trix up as well.

use super::preferences::Preferences;
use super::settings::{self, Config};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Screen,
    Hotkey,
    Folder,
}

impl Step {
    pub const ALL: [Self; 3] = [Self::Screen, Self::Hotkey, Self::Folder];

    pub fn question(self) -> &'static str {
        match self {
            Self::Screen => "Which screen do you play on?",
            Self::Hotkey => "Press your clip hotkey",
            Self::Folder => "Where should clips go?",
        }
    }

    /// Below the question.
    pub fn explains(self) -> &'static str {
        match self {
            Self::Screen => "Trix records this one.",
            Self::Hotkey => {
                "Some overlays quietly take a hotkey inside games. Press it once, and Trix can \
                 tell whether it gets through."
            }
            Self::Folder => "You can change this any time in Settings.",
        }
    }
}

/// What is known about the hotkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    NotYet,
    Yes,
    /// Windows gave it to another program.
    Never(String),
}

#[derive(Debug, Default)]
pub struct FirstRun {
    step: Step,
    screen: Option<u32>,
    /// The combination that got through. Another one has to prove itself anew.
    heard: Option<String>,
    saving: bool,
}

impl FirstRun {
    pub fn step(&self) -> Step {
        self.step
    }

    /// "Step 2 of 3".
    pub fn progress(&self) -> String {
        format!("Step {} of {}", self.step as usize + 1, Step::ALL.len())
    }

    /// The screen that will be recorded.
    pub fn screen(&self, preferences: &Preferences) -> u32 {
        let known = settings::number(&preferences.shown(), "monitor_index");
        self.screen.unwrap_or(known)
    }

    pub fn choose_screen(&mut self, index: u32) {
        self.screen = Some(index);
    }

    pub fn heard(&self, preferences: &Preferences) -> Heard {
        let hotkey = preferences.shown();
        let hotkey = settings::words(&hotkey, "clip_hotkey");
        let row = settings::row_of("clip_hotkey");
        if row.is_some_and(|row| preferences.hotkey_problem(row).is_some()) {
            // On the Settings page there is another way out as well. Here is only
            // this one.
            return Heard::Never(format!(
                "{} is already taken by another program, so Trix never sees it. Click the keys \
                 above to pick a different combination.",
                hotkey.to_uppercase()
            ));
        }
        if self.heard.as_deref() == Some(hotkey) { Heard::Yes } else { Heard::NotYet }
    }

    /// The recorder says that the hotkey was pressed.
    pub fn pressed(&mut self, preferences: &Preferences) {
        self.heard = Some(settings::words(&preferences.shown(), "clip_hotkey").to_string());
    }

    pub fn back(&mut self) {
        self.step = match self.step {
            Step::Screen | Step::Hotkey => Step::Screen,
            Step::Folder => Step::Hotkey,
        };
    }

    /// The button at the end of a step. The last one gives the settings to save.
    pub fn next(&mut self, preferences: &Preferences) -> Option<Config> {
        match self.step {
            Step::Screen => self.step = Step::Hotkey,
            Step::Hotkey => self.step = Step::Folder,
            Step::Folder if self.saving || !preferences.usable() => {}
            Step::Folder => {
                self.saving = true;
                let hotkey = preferences.shown().get("clip_hotkey").cloned();
                let screen = self.screen(preferences).into();
                let settings = [("monitor_index", Some(screen)), ("clip_hotkey", hotkey)];
                let settings = settings.into_iter();
                return Some(
                    settings.filter_map(|(name, value)| Some((name.to_string(), value?))).collect(),
                );
            }
        }
        None
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// They could not be saved. The button can be pressed again.
    pub fn not_saved(&mut self) {
        self.saving = false;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use trix_proto::Event;

    use super::*;
    use crate::model::preferences::{self, Ask};

    /// Of a recorder that says `status` about itself.
    fn preferences(status: Value) -> Preferences {
        let mut preferences = Preferences::default();
        preferences.connected(&status);
        preferences.answered(&Ask::Config, Some(Ok(Value::Object(preferences::sample()))));
        preferences
    }

    fn changed(preferences: &mut Preferences, values: Value) {
        preferences.event(&Event { event: "config_changed".to_string(), data: values });
    }

    #[test]
    fn three_steps_and_a_way_back() {
        let preferences = preferences(json!({}));
        let mut run = FirstRun::default();
        assert_eq!((run.step(), run.progress().as_str()), (Step::Screen, "Step 1 of 3"));
        run.back();
        assert_eq!(run.step(), Step::Screen);
        assert_eq!(run.next(&preferences), None);
        assert_eq!((run.step(), run.progress().as_str()), (Step::Hotkey, "Step 2 of 3"));
        run.next(&preferences);
        assert_eq!((run.step(), run.progress().as_str()), (Step::Folder, "Step 3 of 3"));
        run.back();
        run.back();
        assert_eq!(run.step(), Step::Screen);
    }

    #[test]
    fn the_end_saves_what_was_chosen() {
        let mut preferences = preferences(json!({}));
        let mut run = FirstRun::default();
        assert_eq!(run.screen(&preferences), 0);
        run.choose_screen(1);
        run.next(&preferences);
        changed(&mut preferences, json!({ "clip_hotkey": "ctrl+f9" }));
        run.next(&preferences);
        let saved = run.next(&preferences).unwrap();
        assert_eq!(Value::Object(saved), json!({ "monitor_index": 1, "clip_hotkey": "ctrl+f9" }));

        assert!(run.is_saving());
        assert_eq!(run.next(&preferences), None, "a second click");
        run.not_saved();
        assert!(run.next(&preferences).is_some());
    }

    #[test]
    fn nothing_is_saved_while_nobody_is_there() {
        let mut preferences = preferences(json!({}));
        let mut run = FirstRun::default();
        run.next(&preferences);
        run.next(&preferences);
        preferences.disconnected();
        assert_eq!(run.next(&preferences), None);
        assert!(!run.is_saving());
    }

    #[test]
    fn a_hotkey_proves_itself_by_being_pressed() {
        let mut preferences = preferences(json!({ "clip_hotkey_bound": true }));
        let mut run = FirstRun::default();
        assert_eq!(run.heard(&preferences), Heard::NotYet);
        run.pressed(&preferences);
        assert_eq!(run.heard(&preferences), Heard::Yes);
        // The one before says nothing about this one.
        changed(&mut preferences, json!({ "clip_hotkey": "ctrl+f9" }));
        assert_eq!(run.heard(&preferences), Heard::NotYet);
        run.pressed(&preferences);
        assert_eq!(run.heard(&preferences), Heard::Yes);
    }

    #[test]
    fn a_hotkey_that_belongs_to_somebody_else_is_never_heard() {
        let preferences = preferences(json!({ "clip_hotkey_bound": false }));
        let Heard::Never(why) = FirstRun::default().heard(&preferences) else {
            panic!("it is taken")
        };
        assert!(why.starts_with("ALT+F10 is already taken"), "{why}");
    }
}
