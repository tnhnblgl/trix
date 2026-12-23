//! The screenshots: which there are, which one is selected or looked at, and
//! what the recorder has to be asked for that.
//!
//! It works like [`super::library`], for less: a screenshot has no title, no
//! star and no sound. The recorder keeps no list of them, it looks into the
//! folder whenever it is asked. So they are read whenever somebody comes to see
//! them, and not before.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Map, Value};
use trix_proto::{Event, ShotMeta};

use super::library::Answer;
use super::text;
use super::time::Made;
use super::toasts::Toast;

/// How many are asked for at a time. The recorder gives no more at once.
const PAGE: usize = 500;

/// How often reading them may begin again because there are others meanwhile.
const RESTARTS: u8 = 3;

/// How long an empty screen may stay empty before it says that it is loading.
const PATIENCE: Duration = Duration::from_millis(300);

const GONE: &str = "The recorder stopped answering. Try again in a moment.";

/// Something the recorder is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Page { load: u64, offset: usize },
    Reveal { id: String },
    Copy { id: String },
    Delete { id: String },
}

impl Ask {
    /// The command and its arguments.
    pub fn request(&self) -> (&'static str, Map<String, Value>) {
        let shot = |id: &String| vec![("shot_id", Value::from(id.as_str()))];
        let (command, arguments) = match self {
            Self::Page { offset, .. } => {
                ("shots.list", vec![("offset", Value::from(*offset)), ("limit", Value::from(PAGE))])
            }
            Self::Reveal { id } => ("shots.reveal", shot(id)),
            Self::Copy { id } => ("shots.copy", shot(id)),
            Self::Delete { id } => ("shots.delete", shot(id)),
        };
        (command, arguments.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Ask(Ask),
    Say(Toast),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub meta: ShotMeta,
    pub made: Made,
}

impl From<ShotMeta> for Shot {
    fn from(meta: ShotMeta) -> Self {
        Self { made: Made::new(&meta.created, &meta.id), meta }
    }
}

/// Why there is not a single one to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nothing {
    /// They are on their way, and it is too early to speak of it.
    Yet,
    Loading,
    /// [`Shots::error`] says why.
    Failed,
    NoShots,
}

/// Reading all of them, page by page.
#[derive(Debug)]
struct Load {
    number: u64,
    /// [`Shots::changes`] when it began.
    changes: u64,
    restarts: u8,
    /// How many there were when it began. If there are more or fewer now, the
    /// next page does not follow the one before.
    total: Option<usize>,
    read: usize,
    ids: HashSet<String>,
    found: Vec<ShotMeta>,
}

#[derive(Debug, Deserialize)]
struct Page {
    shots: Vec<ShotMeta>,
    total: usize,
}

#[derive(Debug, Default)]
pub struct Shots {
    connected: bool,
    /// Somebody has come to see them.
    wanted: bool,
    /// That of the clips. The screenshots are in a folder of their own in there,
    /// where their names cannot meet the pictures of the clips.
    folder: PathBuf,
    /// Newest first, as the recorder lists them.
    shots: Vec<Shot>,
    selected: usize,
    /// The user selected something. Until then the keys start from the newest
    /// one, and nothing is marked.
    chosen: bool,
    /// The selected one is shown large.
    viewing: bool,
    loads: u64,
    load: Option<Load>,
    /// All of this folder have been read once.
    loaded: bool,
    error: Option<String>,
    waiting_since: Option<Instant>,
    /// Grows with everything that happens to them. A load that finds it grown
    /// has read a list that is out of date.
    changes: u64,
    /// Grows with every folder.
    context: u64,
    question: Option<Shot>,
    /// One is being deleted, out of the folder that was `context` then.
    deleting: Option<u64>,
    revision: u64,
}

impl Shots {
    // What there is to see.

    /// Grows whenever the list may hold others, or the same ones in other
    /// places.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.shots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shots.is_empty()
    }

    pub fn shot(&self, place: usize) -> Option<&Shot> {
        self.shots.get(place)
    }

    /// Newest first.
    pub fn iter(&self) -> impl Iterator<Item = &Shot> {
        self.shots.iter()
    }

    pub fn place_of(&self, id: &str) -> Option<usize> {
        self.shots.iter().position(|shot| shot.meta.id == id)
    }

    pub fn picture(&self, id: &str) -> PathBuf {
        self.folder.join("Screenshots").join(format!("{id}.jpg"))
    }

    /// The small one for the list. One that somebody deleted, or that could not
    /// be made, is missing.
    pub fn thumbnail(&self, id: &str) -> PathBuf {
        self.folder.join("Screenshots").join(format!("{id}.thumb.jpg"))
    }

    /// "12 screenshots · 8.4 MB".
    pub fn summary(&self) -> String {
        let all = text::shots(self.len());
        let bytes = self.shots.iter().map(|shot| shot.meta.bytes).sum();
        if self.loaded { format!("{all} · {}", text::size(bytes)) } else { all }
    }

    /// Why nothing is shown. Only worth asking if [`Shots::is_empty`].
    pub fn nothing(&self, now: Instant) -> Nothing {
        if self.error.is_some() {
            Nothing::Failed
        } else if self.loaded {
            Nothing::NoShots
        } else if self.waiting_since.is_none_or(|since| now < since + PATIENCE) {
            Nothing::Yet
        } else {
            Nothing::Loading
        }
    }

    /// Why some or all are missing.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// When to draw again, if what is shown changes by time alone.
    pub fn next_look(&self, now: Instant) -> Option<Instant> {
        self.waiting_since.map(|since| since + PATIENCE).filter(|at| *at > now)
    }

    // What happens.

    /// `status` is what the recorder says about itself.
    pub fn connected(&mut self, status: &Value) -> Vec<Order> {
        self.connected = true;
        if let Some(folder) = status.get("clip_dir").and_then(Value::as_str) {
            self.enter(Path::new(folder));
        }
        self.load()
    }

    /// They stay on the screen. They are still there.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.load = None;
    }

    /// Somebody comes to see them.
    pub fn opened(&mut self, now: Instant) -> Vec<Order> {
        self.wanted = true;
        if !self.loaded {
            self.waiting_since = Some(now);
        }
        self.load()
    }

    /// The button beside [`Shots::error`].
    pub fn retry(&mut self) -> Vec<Order> {
        self.load()
    }

    pub fn event(&mut self, event: &Event) -> Vec<Order> {
        match event.event.as_str() {
            "shot_saved" => self.saved(&event.data),
            "config_changed" => {
                let folder = event.data.get("clip_dir_resolved").and_then(Value::as_str);
                match folder.map(Path::new) {
                    Some(folder) if folder != self.folder => {
                        self.enter(folder);
                        self.load()
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    pub fn answered(&mut self, ask: &Ask, answer: Answer) -> Vec<Order> {
        let done = match ask {
            Ask::Page { load, .. } => return self.page(*load, answer),
            // The folder that opens is the answer.
            Ask::Reveal { .. } => None,
            Ask::Copy { .. } => Some("Screenshot copied"),
            Ask::Delete { id } => {
                self.question = None;
                let here = self.deleting.take() == Some(self.context);
                if here && matches!(answer, Some(Ok(_))) {
                    self.changes += 1;
                    self.change(|shots| shots.shots.retain(|shot| shot.meta.id != *id));
                }
                Some("Screenshot deleted")
            }
        };
        match answer {
            Some(Ok(_)) => done.map(|done| Order::Say(Toast::info(done))).into_iter().collect(),
            Some(Err(why)) => {
                // Most likely because the file is no longer there.
                let mut orders = vec![Order::Say(Toast::problem(why))];
                orders.extend(self.load());
                orders
            }
            None => vec![Order::Say(Toast::problem(GONE))],
        }
    }

    fn saved(&mut self, data: &Value) -> Vec<Order> {
        let Ok(saved) = serde_json::from_value::<ShotMeta>(data.clone()) else {
            return Vec::new();
        };
        if self.place_of(&saved.id).is_some() {
            return Vec::new();
        }
        self.changes += 1;
        // Before they have been read there is no list to put it into.
        if self.loaded || !self.is_empty() {
            self.change(|shots| {
                let place = shots.shots.partition_point(|shot| shot.meta.id > saved.id);
                shots.shots.insert(place, saved.into());
            });
        }
        // The hotkey answers with nothing one could see, in whichever tab.
        vec![Order::Say(Toast::info("Screenshot saved"))]
    }

    /// Goes to another folder, or stays if it is the same.
    fn enter(&mut self, folder: &Path) {
        if folder == self.folder {
            return;
        }
        self.folder = folder.to_path_buf();
        self.context += 1;
        self.load = None;
        self.loaded = false;
        self.error = None;
        if self.deleting.is_none() {
            self.question = None;
        }
        self.change(|shots| shots.shots.clear());
    }

    /// Does something to them. The selection stays with its screenshot, and goes
    /// to the next one if that is gone.
    fn change(&mut self, how: impl FnOnce(&mut Self)) {
        let selected = self.shot(self.selected).map(|shot| shot.meta.id.clone());
        how(self);
        self.chosen &= !self.is_empty();
        self.viewing &= !self.is_empty();
        self.selected = if self.chosen {
            selected
                .and_then(|id| self.place_of(&id))
                .unwrap_or(self.selected.min(self.len().saturating_sub(1)))
        } else {
            0
        };
        self.revision += 1;
    }

    // Reading them.

    fn load(&mut self) -> Vec<Order> {
        if !self.connected || !self.wanted {
            return Vec::new();
        }
        self.error = None;
        self.begin(0)
    }

    fn begin(&mut self, restarts: u8) -> Vec<Order> {
        self.loads += 1;
        self.load = Some(Load {
            number: self.loads,
            changes: self.changes,
            restarts,
            total: None,
            read: 0,
            ids: HashSet::new(),
            found: Vec::new(),
        });
        vec![Order::Ask(Ask::Page { load: self.loads, offset: 0 })]
    }

    fn page(&mut self, number: u64, answer: Answer) -> Vec<Order> {
        let Some(mut load) = self.load.take_if(|load| load.number == number) else {
            return Vec::new();
        };
        let page = match answer {
            // The next connection reads everything again.
            None => return Vec::new(),
            Some(Err(why)) => return self.not_loaded(why),
            Some(Ok(page)) => match serde_json::from_value::<Page>(page) {
                Ok(page) => page,
                Err(why) => return self.not_loaded(why.to_string()),
            },
        };
        if load.changes != self.changes || load.total.is_some_and(|total| total != page.total) {
            if load.restarts == RESTARTS {
                return self.not_loaded("The folder keeps changing.".to_string());
            }
            return self.begin(load.restarts + 1);
        }
        load.total = Some(page.total);
        let more = !page.shots.is_empty();
        load.read += page.shots.len();
        for shot in page.shots {
            if load.ids.insert(shot.id.clone()) {
                load.found.push(shot);
            }
        }
        if load.read < page.total && more {
            let offset = load.read;
            // The first page is what the screen opens with.
            if self.is_empty() {
                self.take(load.found.clone());
            }
            self.load = Some(load);
            return vec![Order::Ask(Ask::Page { load: number, offset })];
        }
        self.loaded = true;
        self.take(load.found);
        Vec::new()
    }

    fn not_loaded(&mut self, why: String) -> Vec<Order> {
        self.error = Some(why);
        self.waiting_since = None;
        Vec::new()
    }

    fn take(&mut self, found: Vec<ShotMeta>) {
        self.waiting_since = None;
        // Nearly always nothing has changed since the last time.
        if !self.shots.iter().map(|shot| &shot.meta).eq(&found) {
            self.change(|shots| shots.shots = found.into_iter().map(Shot::from).collect());
        }
    }

    // What the user does.

    /// The place the keys start from.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Whether the one there is to be marked as the selected one.
    pub fn is_selected(&self, place: usize) -> bool {
        self.chosen && self.selected == place
    }

    pub fn select(&mut self, place: usize) {
        if place < self.len() {
            self.selected = place;
            self.chosen = true;
        }
    }

    /// Marks nothing any more.
    pub fn unselect(&mut self) {
        self.chosen = false;
        self.selected = 0;
    }

    /// The one that is looked at.
    pub fn viewed(&self) -> Option<&Shot> {
        self.shot(self.selected).filter(|_| self.viewing)
    }

    pub fn view(&mut self, place: usize) {
        self.select(place);
        self.viewing = place < self.len();
    }

    /// Back to the list. The last one looked at stays selected there.
    pub fn close(&mut self) {
        self.viewing = false;
    }

    /// To the one before or after. There is none beyond the ends.
    pub fn step(&mut self, forward: bool) {
        let here = self.selected;
        let there = if forward { here.checked_add(1) } else { here.checked_sub(1) };
        if let Some(there) = there {
            self.select(there);
        }
    }

    pub fn reveal(&self, id: &str) -> Vec<Order> {
        vec![Order::Ask(Ask::Reveal { id: id.to_string() })]
    }

    pub fn copy(&self, id: &str) -> Vec<Order> {
        vec![Order::Ask(Ask::Copy { id: id.to_string() })]
    }

    /// The one that will be deleted, if the answer is yes. Also while it is
    /// being deleted.
    pub fn question(&self) -> Option<&Shot> {
        self.question.as_ref()
    }

    pub fn is_deleting(&self) -> bool {
        self.deleting.is_some()
    }

    pub fn ask_to_delete(&mut self, id: &str) {
        if self.deleting.is_none() {
            self.question = self.place_of(id).and_then(|place| self.shot(place)).cloned();
        }
    }

    /// The answer is no.
    pub fn keep(&mut self) {
        if self.deleting.is_none() {
            self.question = None;
        }
    }

    /// The answer is yes.
    pub fn delete(&mut self) -> Vec<Order> {
        let Some(shot) = self.question.as_ref().filter(|_| self.deleting.is_none()) else {
            return Vec::new();
        };
        self.deleting = Some(self.context);
        vec![Order::Ask(Ask::Delete { id: shot.meta.id.clone() })]
    }
}

/// A screenshot for a test. The id says when it was taken.
#[cfg(test)]
pub(crate) fn sample(id: &str) -> ShotMeta {
    let part = |from: usize, to: usize| id.get(from..to).unwrap_or("00");
    ShotMeta {
        id: id.to_string(),
        created: format!(
            "{}-{}-{}T{}:{}:{}",
            part(0, 4),
            part(4, 6),
            part(6, 8),
            part(9, 11),
            part(11, 13),
            part(13, 15)
        ),
        bytes: 1_048_576,
        width: 1920,
        height: 1200,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model::toasts::Tone;

    const A: &str = "20261221_120000";
    const B: &str = "20261221_110000";
    const C: &str = "20261220_100000";
    const NEW: &str = "20261221_130000";

    fn page(ids: &[&str], total: usize) -> Answer {
        let shots: Vec<ShotMeta> = ids.iter().map(|id| sample(id)).collect();
        Some(Ok(json!({ "shots": shots, "total": total, "offset": 0 })))
    }

    fn event(name: &str, data: Value) -> Event {
        Event { event: name.to_string(), data }
    }

    fn saved(id: &str) -> Event {
        event("shot_saved", serde_json::to_value(sample(id)).unwrap())
    }

    /// The only thing that is asked.
    fn asked(orders: &[Order]) -> Ask {
        match orders {
            [Order::Ask(ask)] => ask.clone(),
            other => panic!("one question, not {other:?}"),
        }
    }

    fn said(orders: &[Order]) -> Vec<(Tone, &str)> {
        let toasts = orders.iter().filter_map(|order| match order {
            Order::Say(toast) => Some((toast.tone, toast.text.as_str())),
            Order::Ask(_) => None,
        });
        toasts.collect()
    }

    fn ids(shots: &Shots) -> Vec<&str> {
        shots.iter().map(|shot| shot.meta.id.as_str()).collect()
    }

    fn connected() -> Shots {
        let mut shots = Shots::default();
        assert_eq!(shots.connected(&json!({ "clip_dir": "D:\\Trix" })), []);
        shots
    }

    fn showing(these: &[&str]) -> Shots {
        let mut shots = connected();
        let ask = asked(&shots.opened(Instant::now()));
        assert_eq!(shots.answered(&ask, page(these, these.len())), []);
        assert_eq!(ids(&shots), these);
        shots
    }

    #[test]
    fn the_folder_is_read_when_somebody_comes_to_see_it() {
        let mut shots = connected();
        let ask = asked(&shots.opened(Instant::now()));
        assert_eq!(ask, Ask::Page { load: 1, offset: 0 });
        assert_eq!(ask.request().0, "shots.list");
        assert_eq!(ask.request().1["limit"], 500);
        shots.answered(&ask, page(&[A, B], 2));
        assert_eq!(shots.summary(), "2 screenshots · 2.0\u{a0}MB");

        // One was deleted in the Explorer meanwhile.
        let ask = asked(&shots.opened(Instant::now()));
        assert_eq!(ids(&shots), [A, B], "the old list stays until the new one is there");
        shots.answered(&ask, page(&[B], 1));
        assert_eq!(ids(&shots), [B]);
    }

    #[test]
    fn a_folder_that_has_not_changed_is_not_drawn_anew() {
        let mut shots = showing(&[A, B]);
        let before = shots.revision();
        let ask = asked(&shots.opened(Instant::now()));
        shots.answered(&ask, page(&[A, B], 2));
        assert_eq!(shots.revision(), before);
    }

    #[test]
    fn every_connection_reads_it_again() {
        let mut shots = showing(&[A]);
        shots.disconnected();
        assert_eq!(ids(&shots), [A]);
        assert_eq!(shots.opened(Instant::now()), [], "nobody is there to ask");
        let ask = asked(&shots.connected(&json!({ "clip_dir": "D:\\Trix" })));
        shots.answered(&ask, page(&[NEW, A], 2));
        assert_eq!(ids(&shots), [NEW, A]);
    }

    #[test]
    fn they_are_beside_the_clips_and_not_among_them() {
        let mut shots = connected();
        assert_eq!(shots.picture(A), Path::new(r"D:\Trix\Screenshots\20261221_120000.jpg"));
        assert_eq!(shots.thumbnail(A), Path::new(r"D:\Trix\Screenshots\20261221_120000.thumb.jpg"));
        for (folder, expected) in [
            ("D:\\", r"D:\Screenshots\20261221_120000.jpg"),
            ("D:\\Videos\\Trix\\", r"D:\Videos\Trix\Screenshots\20261221_120000.jpg"),
        ] {
            shots.event(&event("config_changed", json!({ "clip_dir_resolved": folder })));
            assert_eq!(shots.picture(A), Path::new(expected));
        }
    }

    #[test]
    fn another_folder_has_other_screenshots() {
        let mut shots = showing(&[A, B]);
        shots.view(1);
        let moved = event("config_changed", json!({ "clip_dir_resolved": "E:\\Clips" }));
        let ask = asked(&shots.event(&moved));
        assert!(shots.is_empty() && shots.viewed().is_none());
        shots.answered(&ask, page(&[C], 1));
        assert_eq!(ids(&shots), [C]);
        // A change of something else changes nothing here.
        shots.select(0);
        assert_eq!(shots.event(&event("config_changed", json!({ "fps": 30 }))), []);
        assert_eq!(shots.event(&moved), []);
        assert!(shots.is_selected(0));
    }

    #[test]
    fn an_empty_screen_says_why() {
        let start = Instant::now();
        let mut shots = connected();
        assert_eq!(shots.nothing(start), Nothing::Yet);
        let ask = asked(&shots.opened(start));
        assert_eq!(shots.nothing(start), Nothing::Yet);
        assert_eq!(shots.next_look(start), Some(start + PATIENCE));
        assert_eq!(shots.nothing(start + PATIENCE), Nothing::Loading);
        shots.answered(&ask, page(&[], 0));
        assert_eq!(shots.nothing(start), Nothing::NoShots);
        assert_eq!(shots.summary(), "0 screenshots · 0\u{a0}B");

        let ask = asked(&shots.retry());
        shots.answered(&ask, Some(Err("The disk is on fire.".to_string())));
        assert_eq!(shots.nothing(start), Nothing::Failed);
        assert_eq!(shots.error(), Some("The disk is on fire."));
        let ask = asked(&shots.retry());
        assert_eq!(shots.error(), None);
        shots.answered(&ask, page(&[A], 1));
        assert_eq!(shots.len(), 1);
    }

    #[test]
    fn a_long_list_comes_in_pages() {
        let mut shots = connected();
        let first = asked(&shots.opened(Instant::now()));
        let next = asked(&shots.answered(&first, page(&[A, B], 3)));
        assert_eq!(next, Ask::Page { load: 1, offset: 2 });
        assert_eq!(ids(&shots), [A, B], "what is there is shown");
        assert_eq!(shots.summary(), "2 screenshots");
        // B again: one more was saved in between, but it was not in the total.
        assert_eq!(shots.answered(&next, page(&[B, C], 3)), []);
        assert_eq!(ids(&shots), [A, B, C]);
    }

    #[test]
    fn a_list_that_changes_while_it_is_read_is_read_again() {
        let mut shots = connected();
        let first = asked(&shots.opened(Instant::now()));
        let next = asked(&shots.answered(&first, page(&[A, B], 3)));
        shots.event(&saved(NEW));
        let again = asked(&shots.answered(&next, page(&[C], 4)));
        assert_eq!(again, Ask::Page { load: 2, offset: 0 });
        shots.answered(&again, page(&[NEW, A, B, C], 4));
        assert_eq!(ids(&shots), [NEW, A, B, C]);

        // But not for ever.
        let mut ask = asked(&shots.opened(Instant::now()));
        for _ in 0..RESTARTS {
            shots.event(&saved(&format!("20261222_00000{}", shots.len())));
            ask = asked(&shots.answered(&ask, page(&[A], 1)));
        }
        shots.event(&saved("20261222_230000"));
        assert_eq!(shots.answered(&ask, page(&[A], 1)), []);
        assert!(shots.error().is_some_and(|why| why.contains("keeps changing")));
    }

    #[test]
    fn a_late_answer_belongs_to_the_question_before() {
        let mut shots = connected();
        let first = asked(&shots.opened(Instant::now()));
        let second = asked(&shots.opened(Instant::now()));
        assert_eq!(shots.answered(&first, page(&[C], 1)), []);
        assert!(shots.is_empty());
        shots.answered(&second, page(&[A], 1));
        assert_eq!(ids(&shots), [A]);
    }

    #[test]
    fn a_new_one_is_announced_and_put_on_top() {
        let mut shots = showing(&[A, B]);
        shots.select(1);
        let orders = shots.event(&saved(NEW));
        assert_eq!(said(&orders), [(Tone::Info, "Screenshot saved")]);
        assert_eq!(ids(&shots), [NEW, A, B]);
        assert!(shots.is_selected(2), "still the one the user had");
        // It can be in the list already, when both come at the same time.
        assert_eq!(shots.event(&saved(NEW)), []);
        assert_eq!(shots.len(), 3);
        assert!(shots.is_selected(2));

        let mut shots = showing(&[]);
        shots.event(&saved(NEW));
        assert_eq!((ids(&shots), shots.is_selected(0)), (vec![NEW], false));
    }

    /// The hotkey is heard in every tab.
    #[test]
    fn a_new_one_is_announced_before_anybody_has_seen_the_others() {
        let mut shots = connected();
        assert_eq!(said(&shots.event(&saved(NEW))), [(Tone::Info, "Screenshot saved")]);
        assert!(shots.is_empty(), "one alone would look like all there are");
        assert_eq!(shots.event(&event("shot_saved", json!({ "id": 3 }))), []);
    }

    #[test]
    fn looking_at_one_is_selecting_it() {
        let mut shots = showing(&[A, B, C]);
        assert!(!shots.is_selected(0));
        shots.view(1);
        assert_eq!(shots.viewed().map(|shot| shot.meta.id.as_str()), Some(B));
        shots.step(true);
        shots.step(true);
        assert_eq!(shots.viewed().map(|shot| shot.meta.id.as_str()), Some(C), "the last one");
        shots.event(&saved(NEW));
        assert_eq!(shots.viewed().map(|shot| shot.meta.id.as_str()), Some(C));
        shots.close();
        assert!(shots.viewed().is_none() && shots.is_selected(3));
        shots.select(0);
        shots.step(false);
        assert!(shots.is_selected(0));
        shots.view(17);
        assert!(shots.viewed().is_none());
    }

    #[test]
    fn nothing_is_deleted_without_a_yes() {
        let mut shots = showing(&[A, B, C]);
        assert_eq!(shots.delete(), []);
        shots.ask_to_delete(B);
        assert_eq!(shots.question().map(|shot| shot.meta.id.as_str()), Some(B));
        shots.keep();
        assert_eq!(shots.question(), None);
        assert_eq!(shots.delete(), []);

        shots.view(1);
        shots.ask_to_delete(B);
        let ask = asked(&shots.delete());
        assert_eq!((ask.request().0, &ask.request().1["shot_id"]), ("shots.delete", &json!(B)));
        assert!(shots.is_deleting());
        assert_eq!(shots.delete(), [], "a second click");
        shots.keep();
        assert!(shots.question().is_some(), "too late");
        let orders = shots.answered(&ask, Some(Ok(json!({}))));
        assert_eq!(said(&orders), [(Tone::Info, "Screenshot deleted")]);
        assert_eq!(ids(&shots), [A, C]);
        assert_eq!(shots.viewed().map(|shot| shot.meta.id.as_str()), Some(C), "the next one");
        assert!(shots.question().is_none() && !shots.is_deleting());
    }

    #[test]
    fn the_selection_never_points_past_the_end() {
        let mut shots = showing(&[A, B]);
        shots.view(1);
        shots.ask_to_delete(B);
        let ask = asked(&shots.delete());
        shots.answered(&ask, Some(Ok(json!({}))));
        assert_eq!(shots.viewed().map(|shot| shot.meta.id.as_str()), Some(A));

        shots.ask_to_delete(A);
        let ask = asked(&shots.delete());
        shots.answered(&ask, Some(Ok(json!({}))));
        assert!(shots.is_empty() && shots.viewed().is_none());
        assert_eq!((shots.selected(), shots.is_selected(0)), (0, false));
    }

    /// Deleting one that is not selected leaves the selection where it is.
    #[test]
    fn the_selection_stays_with_its_screenshot() {
        let mut shots = showing(&[A, B, C]);
        shots.select(2);
        shots.ask_to_delete(A);
        let ask = asked(&shots.delete());
        shots.answered(&ask, Some(Ok(json!({}))));
        assert_eq!(ids(&shots), [B, C]);
        assert!(shots.is_selected(1));
    }

    #[test]
    fn what_did_not_work_is_said_and_looked_into() {
        let mut shots = showing(&[A, B]);
        shots.ask_to_delete(A);
        let ask = asked(&shots.delete());
        let orders = shots.answered(&ask, Some(Err("no such screenshot".to_string())));
        assert_eq!(said(&orders), [(Tone::Problem, "no such screenshot")]);
        assert_eq!(ids(&shots), [A, B], "until the folder has been read");
        assert!(matches!(orders[1], Order::Ask(Ask::Page { offset: 0, .. })));
        assert!(shots.question().is_none());

        let ask = asked(&shots.copy(B));
        assert_eq!(ask.request().0, "shots.copy");
        let done = shots.answered(&ask, Some(Ok(json!({}))));
        assert_eq!(said(&done), [(Tone::Info, "Screenshot copied")]);
        let ask = asked(&shots.reveal(B));
        assert_eq!(ask.request().0, "shots.reveal");
        assert_eq!(shots.answered(&ask, Some(Ok(json!({})))), []);
        assert_eq!(said(&shots.answered(&ask, None)), [(Tone::Problem, GONE)]);
    }

    /// The folder was changed while one was being deleted. Whatever has the same
    /// name in the new one is another screenshot.
    #[test]
    fn an_answer_about_the_old_folder_deletes_nothing_in_the_new_one() {
        let mut shots = showing(&[A]);
        shots.ask_to_delete(A);
        let delete = asked(&shots.delete());
        let moved = event("config_changed", json!({ "clip_dir_resolved": "E:\\Clips" }));
        let ask = asked(&shots.event(&moved));
        shots.answered(&ask, page(&[A], 1));
        shots.answered(&delete, Some(Ok(json!({}))));
        assert_eq!(ids(&shots), [A]);
        assert!(!shots.is_deleting() && shots.question().is_none());
    }
}
