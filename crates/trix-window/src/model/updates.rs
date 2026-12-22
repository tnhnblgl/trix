//! Whether there is a newer Trix, and how far its installation has come.
//!
//! Trix looks once per launch by itself, if the user lets it, and whenever they
//! ask. It installs nothing before they click.

use trix_client::update::{RELEASES_URL, Release, UpdateState};

use super::settings::{self, Config};
use super::toasts::Toast;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// Ask GitHub.
    Look,
    Install(Release),
    /// One of Trix's own pages, in the browser.
    Open(String),
    Say(Toast),
    /// The new one is in place, and starts as soon as this one is gone.
    Close,
}

/// What stands under the title bar.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Offer {
        version: String,
    },
    Busy {
        says: String,
        /// How much of the download is done, from 0 to 1.
        part: Option<f32>,
    },
    Failed {
        why: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    ByItself,
    ByHand,
}

#[derive(Debug, Default)]
pub struct Updates {
    /// The one look that nobody asked for has been, or will never be.
    looked: bool,
    looking: Option<Look>,
    /// The last look found nothing newer.
    up_to_date: bool,
    release: Option<Release>,
    /// It is being installed, and that far along.
    installing: Option<(Release, UpdateState)>,
    failed: Option<String>,
}

impl Updates {
    // What there is to see.

    pub fn line(&self) -> Option<Line> {
        if let Some((release, state)) = &self.installing {
            let version = &release.version;
            let (says, part) = match state {
                UpdateState::Verifying => ("Checking the download…".to_string(), None),
                UpdateState::Installing => (format!("Installing Trix {version}…"), None),
                UpdateState::Restarting => ("Restarting…".to_string(), None),
                UpdateState::Downloading { received, total } if *total > 0 => {
                    let percent = (received.saturating_mul(100) / total).min(100);
                    (format!("Downloading Trix {version}… {percent}%"), Some(percent as f32 / 100.))
                }
                _ => (format!("Downloading Trix {version}…"), None),
            };
            return Some(Line::Busy { says, part });
        }
        if let Some(why) = &self.failed {
            return Some(Line::Failed { why: why.clone() });
        }
        self.release.as_ref().map(|release| Line::Offer { version: release.version.clone() })
    }

    /// What is known, for beside the version on the Settings page. Empty if that
    /// is nothing.
    pub fn standing(&self) -> String {
        match &self.release {
            _ if self.installing.is_some() => "Updating…".to_string(),
            _ if self.looking.is_some() => "Checking…".to_string(),
            Some(release) => format!("Trix {} is available", release.version),
            None if self.up_to_date => "Up to date".to_string(),
            None => String::new(),
        }
    }

    /// Whether one can look now.
    pub fn can_look(&self) -> bool {
        self.installing.is_none() && self.looking.is_none()
    }

    /// The programs are being exchanged. The recorder is gone meanwhile, and that
    /// is no reason to call for it.
    pub fn is_replacing(&self) -> bool {
        let state = self.installing.as_ref().map(|(_, state)| state);
        matches!(state, Some(UpdateState::Installing | UpdateState::Restarting))
    }

    // What happens.

    /// The recorder has said what the user wants. It says so with every
    /// connection, and only the first one of a launch counts, also if the answer
    /// was no: "once per launch" is what the setting promises.
    pub fn settings_known(&mut self, config: &Config) -> Vec<Order> {
        if std::mem::replace(&mut self.looked, true) {
            return Vec::new();
        }
        if !settings::is_on(config, "check_for_updates") { Vec::new() } else { self.look(false) }
    }

    /// "Check now".
    pub fn check_now(&mut self) -> Vec<Order> {
        self.look(true)
    }

    fn look(&mut self, by_hand: bool) -> Vec<Order> {
        if self.installing.is_some() {
            return Vec::new();
        }
        let orders = if self.looking.is_none() { vec![Order::Look] } else { Vec::new() };
        if by_hand {
            self.looking = Some(Look::ByHand);
        } else {
            self.looking.get_or_insert(Look::ByItself);
        }
        orders
    }

    pub fn looked(&mut self, found: Result<Option<Release>, String>) -> Vec<Order> {
        // Nobody asked, so nobody waits for an answer. That GitHub is out of
        // reach is no news to somebody who is offline.
        let by_hand = self.looking.take() == Some(Look::ByHand);
        let toast = match found {
            Ok(Some(release)) => {
                let toast = Toast::info(format!("Trix {} is available.", release.version));
                self.release = Some(release);
                self.failed = None;
                toast
            }
            Ok(None) => {
                self.release = None;
                self.failed = None;
                self.up_to_date = true;
                Toast::info("Trix is up to date.")
            }
            Err(why) => Toast::problem(why),
        };
        if by_hand { vec![Order::Say(toast)] } else { Vec::new() }
    }

    /// "Update", and "Try again" after it did not work.
    pub fn install(&mut self) -> Vec<Order> {
        // The second half of a double click.
        if self.installing.is_some() {
            return Vec::new();
        }
        let Some(release) = self.release.clone() else { return Vec::new() };
        self.failed = None;
        let begun = UpdateState::Downloading { received: 0, total: 0 };
        self.installing = Some((release.clone(), begun));
        vec![Order::Install(release)]
    }

    /// The installation tells how far it is. How it ends is said by
    /// [`Updates::installed`].
    pub fn progressed(&mut self, new: UpdateState) {
        let is_progress = matches!(
            new,
            UpdateState::Downloading { .. }
                | UpdateState::Verifying
                | UpdateState::Installing
                | UpdateState::Restarting
        );
        if let Some((_, state)) = self.installing.as_mut().filter(|_| is_progress) {
            *state = new;
        }
    }

    pub fn installed(&mut self, result: Result<(), String>) -> Vec<Order> {
        match result {
            Ok(()) => vec![Order::Close],
            Err(why) => {
                self.installing = None;
                self.failed = Some(why);
                Vec::new()
            }
        }
    }

    /// "What's new".
    pub fn read_notes(&self) -> Vec<Order> {
        let release = self.release.iter();
        release.map(|release| Order::Open(release.notes_url.clone())).collect()
    }

    /// "Download it by hand".
    pub fn by_hand(&self) -> Vec<Order> {
        vec![Order::Open(RELEASES_URL.to_string())]
    }
}

/// A release for a test.
#[cfg(test)]
pub(crate) fn sample(version: &str) -> Release {
    Release {
        version: version.to_string(),
        notes_url: format!("{RELEASES_URL}/tag/v{version}"),
        zip_url: String::new(),
        sums_url: String::new(),
        size: 1000,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::preferences;

    fn wanted(on: bool) -> Config {
        let mut config = preferences::sample();
        config.insert("check_for_updates".to_string(), json!(on));
        config
    }

    fn found() -> Updates {
        let mut updates = Updates::default();
        assert_eq!(updates.settings_known(&wanted(true)), [Order::Look]);
        assert_eq!(updates.looked(Ok(Some(sample("2.1.0")))), []);
        updates
    }

    fn installing() -> Updates {
        let mut updates = found();
        assert_eq!(updates.install(), [Order::Install(sample("2.1.0"))]);
        updates
    }

    #[test]
    fn it_looks_once_per_launch() {
        let mut updates = Updates::default();
        assert_eq!(updates.settings_known(&wanted(true)), [Order::Look]);
        assert_eq!(updates.settings_known(&wanted(true)), [], "the recorder was restarted");
        assert_eq!(updates.standing(), "Checking…");
        assert_eq!(updates.looked(Ok(None)), [], "nobody asked");
        assert_eq!((updates.line(), updates.standing().as_str()), (None, "Up to date"));
    }

    #[test]
    fn whoever_switched_it_off_is_not_looked_up_later() {
        let mut updates = Updates::default();
        assert_eq!(updates.settings_known(&wanted(false)), []);
        assert_eq!(updates.settings_known(&wanted(true)), []);
        assert_eq!(updates.standing(), "");
    }

    #[test]
    fn a_launch_without_a_network_stays_quiet() {
        let mut updates = Updates::default();
        updates.settings_known(&wanted(true));
        assert_eq!(updates.looked(Err("GitHub could not be reached.".to_string())), []);
        assert_eq!((updates.line(), updates.standing().as_str()), (None, ""));
    }

    #[test]
    fn whoever_asks_is_answered() {
        let mut updates = Updates::default();
        for (answer, expected) in [
            (Ok(None), Toast::info("Trix is up to date.")),
            (Ok(Some(sample("2.1.0"))), Toast::info("Trix 2.1.0 is available.")),
            (Err("No.".to_string()), Toast::problem("No.")),
        ] {
            assert_eq!(updates.check_now(), [Order::Look]);
            assert_eq!(updates.check_now(), [], "a second click");
            assert!(!updates.can_look());
            assert_eq!(updates.looked(answer), [Order::Say(expected)]);
            assert!(updates.can_look());
        }
        // What was found before is still there.
        assert_eq!(updates.line(), Some(Line::Offer { version: "2.1.0".to_string() }));

        // The answer to the look that began by itself.
        let mut updates = Updates::default();
        updates.settings_known(&wanted(true));
        assert_eq!(updates.check_now(), []);
        assert_eq!(updates.looked(Ok(None)), [Order::Say(Toast::info("Trix is up to date."))]);
    }

    #[test]
    fn a_new_one_is_offered_and_never_installed_by_itself() {
        let updates = found();
        assert_eq!(updates.line(), Some(Line::Offer { version: "2.1.0".to_string() }));
        assert_eq!(updates.standing(), "Trix 2.1.0 is available");
        let notes = format!("{RELEASES_URL}/tag/v2.1.0");
        assert_eq!(updates.read_notes(), [Order::Open(notes)]);

        // It was withdrawn.
        let mut updates = updates;
        updates.check_now();
        updates.looked(Ok(None));
        assert_eq!(updates.line(), None);
        assert_eq!((updates.install(), updates.read_notes()), (vec![], vec![]));
    }

    #[test]
    fn the_line_says_how_far_it_is() {
        let mut updates = installing();
        assert_eq!(updates.install(), [], "a double click");
        assert_eq!((updates.check_now(), updates.can_look()), (vec![], false));
        assert_eq!(updates.standing(), "Updating…");
        let line = |updates: &Updates| match updates.line() {
            Some(Line::Busy { says, part }) => (says, part),
            other => panic!("{other:?}"),
        };
        assert_eq!(line(&updates), ("Downloading Trix 2.1.0…".to_string(), None));
        for (state, says, part) in [
            (
                UpdateState::Downloading { received: 5, total: 10 },
                "Downloading Trix 2.1.0… 50%",
                Some(0.5),
            ),
            (
                UpdateState::Downloading { received: 999, total: 1000 },
                "Downloading Trix 2.1.0… 99%",
                Some(0.99),
            ),
            (UpdateState::Verifying, "Checking the download…", None),
            (UpdateState::Installing, "Installing Trix 2.1.0…", None),
            (UpdateState::Restarting, "Restarting…", None),
        ] {
            updates.progressed(state);
            assert_eq!(line(&updates), (says.to_string(), part));
        }
        assert_eq!(updates.installed(Ok(())), [Order::Close]);
    }

    /// During the first half the recorder is untouched. If it goes away then,
    /// something is wrong.
    #[test]
    fn only_the_exchange_excuses_the_recorder() {
        let mut updates = installing();
        for (state, replacing) in [
            (UpdateState::Downloading { received: 1, total: 10 }, false),
            (UpdateState::Verifying, false),
            (UpdateState::Installing, true),
            (UpdateState::Restarting, true),
        ] {
            updates.progressed(state);
            assert_eq!(updates.is_replacing(), replacing);
        }
        updates.installed(Err("The disk is full.".to_string()));
        assert!(!updates.is_replacing());
    }

    #[test]
    fn what_did_not_work_can_be_tried_again() {
        let mut updates = installing();
        // The end is told in two ways. Only one of them counts.
        updates.progressed(UpdateState::Failed { message: "No.".to_string() });
        assert!(matches!(updates.line(), Some(Line::Busy { .. })));
        assert_eq!(updates.installed(Err("The checksum did not match.".to_string())), []);
        let why = "The checksum did not match.".to_string();
        assert_eq!(updates.line(), Some(Line::Failed { why }));
        assert_eq!(updates.by_hand(), [Order::Open(RELEASES_URL.to_string())]);

        assert_eq!(updates.install(), [Order::Install(sample("2.1.0"))]);
        updates.installed(Err("No.".to_string()));
        updates.check_now();
        updates.looked(Ok(Some(sample("2.1.1"))));
        assert_eq!(updates.line(), Some(Line::Offer { version: "2.1.1".to_string() }));
        assert_eq!(updates.install(), [Order::Install(sample("2.1.1"))]);
    }
}
