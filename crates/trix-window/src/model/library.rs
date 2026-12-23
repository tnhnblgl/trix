//! The clips: which there are, which are shown, which are selected, and what
//! the recorder has to be asked for that.
//!
//! [`Library`] never waits. What the recorder is to be asked comes back as an
//! [`Order`], and its answer is brought to [`Library::answered`] whenever it
//! arrives. By then the folder may be another one or the list may have changed,
//! so every answer is checked against what is true now.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Map, Value};
use trix_proto::{ClipMeta, Event};

use super::text;
use super::time::Made;
use super::toasts::Toast;
use super::trim::Cut;

/// How many clips are asked for at a time.
const PAGE: usize = 200;

/// How often reading the library may begin again because it changed meanwhile.
const RESTARTS: u8 = 3;

/// Two clips saved at the same time can be announced in the wrong order. Once
/// it has been quiet for this long, the list is read again.
const SETTLE: Duration = Duration::from_millis(100);

/// How long an empty screen may stay empty before it says that it is loading.
/// The clips are nearly always there sooner.
const PATIENCE: Duration = Duration::from_millis(300);

const GONE: &str = "The recorder stopped answering. Try again in a moment.";
const ELSEWHERE: &str = "The clips folder changed, so the rest was kept.";
const SILENT: &str = "The trim was saved without sound: this clip's audio could not be copied.";

/// Something the recorder is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Config,
    Page {
        load: u64,
        offset: usize,
    },
    Rename {
        id: String,
        title: String,
    },
    Favourite {
        id: String,
        on: bool,
    },
    Reveal {
        id: String,
    },
    Delete {
        id: String,
    },
    Keyframes {
        id: String,
    },
    /// `sound`: the clip has some, so the trim should as well.
    Export {
        id: String,
        from: u64,
        to: u64,
        sound: bool,
    },
}

impl Ask {
    /// The command and its arguments.
    pub fn request(&self) -> (&'static str, Map<String, Value>) {
        let clip = |id: &String| ("clip_id", Value::from(id.as_str()));
        let (command, arguments) = match self {
            Self::Config => ("config.get", vec![]),
            Self::Page { offset, .. } => (
                "library.list",
                vec![("offset", Value::from(*offset)), ("limit", Value::from(PAGE))],
            ),
            Self::Rename { id, title } => {
                ("library.rename", vec![clip(id), ("title", Value::from(title.as_str()))])
            }
            Self::Favourite { id, on } => {
                ("library.favorite", vec![clip(id), ("favorite", Value::from(*on))])
            }
            Self::Reveal { id } => ("library.reveal", vec![clip(id)]),
            Self::Delete { id } => ("library.delete", vec![clip(id)]),
            Self::Keyframes { id } => ("library.keyframes", vec![clip(id)]),
            Self::Export { id, from, to, .. } => (
                "library.export",
                vec![
                    clip(id),
                    ("start_ms", Value::from(*from)),
                    ("end_ms", Value::from(*to)),
                    ("mode", Value::from("fast")),
                ],
            ),
        };
        (command, arguments.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
    }
}

/// What the recorder said, or `None` if it went away instead.
pub type Answer = Option<Result<Value, String>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Ask(Ask),
    Say(Toast),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub meta: ClipMeta,
    pub made: Made,
}

impl From<ClipMeta> for Clip {
    fn from(meta: ClipMeta) -> Self {
        Self { made: Made::new(&meta.created, &meta.id), meta }
    }
}

/// Why there is not a single clip to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nothing {
    /// They are on their way, and it is too early to speak of it.
    Yet,
    Loading,
    /// [`Library::error`] says why.
    Failed,
    NoClips,
    NoFavourites,
}

/// What the user is asked before anything is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    ids: Vec<String>,
    /// Of the only clip, if it is one.
    pub title: Option<String>,
    /// Some of it was posted on Discord, and stays there.
    pub posted: bool,
}

impl Question {
    pub fn count(&self) -> usize {
        self.ids.len()
    }
}

/// Reading the whole library, page by page.
#[derive(Debug)]
struct Load {
    number: u64,
    /// Whether the favourites filter goes on showing the clips it shows.
    keep_filter: bool,
    /// [`Library::changes`] when it began.
    changes: u64,
    restarts: u8,
    /// Total and snapshot of the first page. The others have to agree, or they
    /// are pages of another list.
    first: Option<(usize, Option<String>)>,
    read: usize,
    ids: HashSet<String>,
    found: Vec<ClipMeta>,
}

/// Deleting clips, one request after the other: a large selection must not
/// keep the recorder from everything else.
#[derive(Debug)]
struct Deletion {
    context: u64,
    queue: VecDeque<String>,
    total: usize,
    removed: usize,
    failed: usize,
    why: Option<String>,
}

/// Where a clip can be cut, and how much of its file comes before each of these places.
#[derive(Debug, Deserialize)]
struct Keyframes {
    keyframes: Vec<u64>,
    bytes: Vec<u64>,
}

#[derive(Debug, Deserialize)]
struct Page {
    clips: Vec<ClipMeta>,
    total: usize,
    total_bytes: Option<u64>,
    snapshot: Option<String>,
}

#[derive(Debug)]
pub struct Library {
    connected: bool,
    folder: PathBuf,
    hotkey: Option<String>,
    /// Newest first, as the recorder lists them.
    clips: Vec<Clip>,
    total: usize,
    bytes: Option<u64>,
    /// Those of `clips` that are shown.
    shown: Vec<usize>,
    /// What the filter shows. It is made when the filter is switched on, so that
    /// a clip whose star is taken away does not vanish from under the pointer.
    favourites: Option<HashSet<String>>,
    /// A place in `shown`.
    selected: usize,
    /// The user selected something. Until then the keys start from the latest
    /// clip, and nothing is marked.
    chosen: bool,
    selecting: bool,
    ticked: HashSet<String>,
    /// Where a range begins.
    anchor: Option<String>,
    loads: u64,
    load: Option<Load>,
    /// All clips of this folder have been read once.
    loaded: bool,
    error: Option<String>,
    waiting_since: Option<Instant>,
    reload_at: Option<Instant>,
    /// Grows with everything that happens to the clips. A load that finds it
    /// grown has read a list that is out of date.
    changes: u64,
    /// Grows with every folder and every connection.
    context: u64,
    question: Option<Question>,
    deletion: Option<Deletion>,
    reload_after_deletion: bool,
    /// Of the clip that was asked about last, once the recorder has answered.
    cuts: Option<(String, Vec<Cut>)>,
    exporting: bool,
    revision: u64,
}

impl Library {
    pub fn new(now: Instant) -> Self {
        Self {
            connected: false,
            folder: PathBuf::new(),
            hotkey: None,
            clips: Vec::new(),
            total: 0,
            bytes: None,
            shown: Vec::new(),
            favourites: None,
            selected: 0,
            chosen: false,
            selecting: false,
            ticked: HashSet::new(),
            anchor: None,
            loads: 0,
            load: None,
            loaded: false,
            error: None,
            waiting_since: Some(now),
            reload_at: None,
            changes: 0,
            context: 0,
            question: None,
            deletion: None,
            reload_after_deletion: false,
            cuts: None,
            exporting: false,
            revision: 0,
        }
    }

    // What there is to see.

    /// Grows whenever the list may hold other clips, or the same ones in other
    /// places.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// How many clips are shown.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// The clip at a place of those shown.
    pub fn clip(&self, place: usize) -> Option<&Clip> {
        self.clips.get(*self.shown.get(place)?)
    }

    /// Those shown, newest first.
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.shown.iter().filter_map(|at| self.clips.get(*at))
    }

    pub fn place_of(&self, id: &str) -> Option<usize> {
        self.clips().position(|clip| clip.meta.id == id)
    }

    fn id_at(&self, place: usize) -> Option<String> {
        self.clip(place).map(|clip| clip.meta.id.clone())
    }

    /// A file of a clip. The library is flat: the id and an ending.
    pub fn file(&self, id: &str, ending: &str) -> PathBuf {
        self.folder.join(format!("{id}.{ending}"))
    }

    /// "202 clips · 4.3 GB" or "12 of 202 clips".
    pub fn summary(&self) -> String {
        let all = text::clips(self.total);
        match self.bytes {
            _ if self.only_favourites() => format!("{} of {all}", self.len()),
            Some(bytes) => format!("{all} · {}", text::size(bytes)),
            None => all,
        }
    }

    /// Why nothing is shown. Only worth asking if [`Library::is_empty`].
    pub fn nothing(&self, now: Instant) -> Nothing {
        if !self.clips.is_empty() {
            Nothing::NoFavourites
        } else if self.error.is_some() {
            Nothing::Failed
        } else if self.loaded {
            Nothing::NoClips
        } else if self.waiting_since.is_some_and(|since| now < since + PATIENCE) {
            Nothing::Yet
        } else {
            Nothing::Loading
        }
    }

    /// Whether a clip that is not listed does not exist.
    pub fn is_complete(&self) -> bool {
        self.loaded && self.load.is_none()
    }

    /// Why some or all clips are missing.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The keys that save a clip, as far as known.
    pub fn hotkey(&self) -> Option<&str> {
        self.hotkey.as_deref()
    }

    /// When to call [`Library::time_passed`], and to draw again.
    pub fn next_look(&self, now: Instant) -> Option<Instant> {
        let patience = self.waiting_since.map(|since| since + PATIENCE).filter(|at| *at > now);
        [patience, self.reload_at].into_iter().flatten().min()
    }

    // What happens.

    /// `status` is what the recorder says about itself.
    pub fn connected(&mut self, status: &Value, now: Instant) -> Vec<Order> {
        self.connected = true;
        if let Some(folder) = text_of(status, "clip_dir") {
            self.enter(Path::new(folder), now);
        }
        let mut orders = vec![Order::Ask(Ask::Config)];
        orders.extend(self.load(false));
        orders
    }

    /// The clips stay on the screen. They are still there.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.leave();
    }

    pub fn event(&mut self, event: &Event, now: Instant) -> Vec<Order> {
        match event.event.as_str() {
            "clip_saved" => self.saved(&event.data, now),
            "clip_changed" => {
                self.changed(&event.data);
                Vec::new()
            }
            "config_changed" => {
                self.configured(&event.data);
                match text_of(&event.data, "clip_dir_resolved").map(Path::new) {
                    Some(folder) if folder != self.folder => {
                        self.enter(folder, now);
                        self.load(false)
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    pub fn time_passed(&mut self, now: Instant) -> Vec<Order> {
        if self.reload_at.is_some_and(|at| at <= now) {
            self.reload_at = None;
            return self.load(true);
        }
        Vec::new()
    }

    /// The button beside [`Library::error`].
    pub fn retry(&mut self) -> Vec<Order> {
        self.load(false)
    }

    pub fn answered(&mut self, ask: Ask, answer: Answer) -> Vec<Order> {
        match ask {
            Ask::Config => {
                if let Some(Ok(config)) = answer {
                    // The folder came with the connection. It is only missing
                    // if the recorder was too busy to say anything then.
                    if let Some(folder) = text_of(&config, "clip_dir_resolved")
                        && self.folder.as_os_str().is_empty()
                    {
                        self.folder = PathBuf::from(folder);
                    }
                    self.configured(&config);
                }
                Vec::new()
            }
            Ask::Page { load, .. } => self.page(load, answer),
            Ask::Rename { .. } | Ask::Favourite { .. } => match told(answer) {
                Ok(clip) => {
                    self.changed(&clip);
                    Vec::new()
                }
                Err(why) => vec![Order::Say(Toast::problem(why))],
            },
            Ask::Reveal { .. } => match told(answer) {
                Ok(_) => Vec::new(),
                Err(why) => vec![Order::Say(Toast::problem(why))],
            },
            Ask::Delete { id } => self.deleted(&id, answer),
            Ask::Keyframes { id } => {
                // Without them the clip plays and is trimmed all the same.
                let found = answer.and_then(Result::ok);
                let found = found.and_then(|found| serde_json::from_value::<Keyframes>(found).ok());
                self.cuts = found.map(|Keyframes { keyframes, bytes }| {
                    let cuts = keyframes.into_iter().zip(bytes);
                    (id, cuts.map(|(at, before)| Cut { at, before }).collect())
                });
                Vec::new()
            }
            Ask::Export { sound, .. } => {
                self.exporting = false;
                match told(answer) {
                    // That it was saved is said with its `clip_saved`.
                    Ok(trim) if sound && trim.get("has_audio") == Some(&Value::Bool(false)) => {
                        vec![Order::Say(Toast::problem(SILENT))]
                    }
                    Ok(_) => Vec::new(),
                    Err(why) => vec![Order::Say(Toast::problem(why))],
                }
            }
        }
    }

    fn configured(&mut self, config: &Value) {
        if let Some(hotkey) = text_of(config, "clip_hotkey") {
            self.hotkey = Some(hotkey.to_string());
        }
    }

    fn saved(&mut self, data: &Value, now: Instant) -> Vec<Order> {
        let Ok(saved) = serde_json::from_value::<ClipMeta>(data.clone()) else {
            return Vec::new();
        };
        self.changes += 1;
        self.reload_at = self.connected.then_some(now + SETTLE);

        // Those the library limit made room with.
        let removed = data.get("removed_ids").and_then(Value::as_array);
        let removed: HashSet<&str> =
            removed.into_iter().flatten().filter_map(Value::as_str).collect();
        let known = self.clips.iter().any(|clip| clip.meta.id == saved.id);
        let gone = self.clips.iter().map(|clip| &clip.meta);
        let gone = gone.filter(|clip| clip.id == saved.id || removed.contains(clip.id.as_str()));
        let gone: u64 = gone.map(|clip| clip.bytes).sum();
        let counted = |name| data.get(name).and_then(Value::as_u64);
        self.bytes = counted("library_bytes")
            .or_else(|| Some((self.bytes? + saved.bytes).saturating_sub(gone)));
        self.total = counted("library_total")
            .and_then(|total| usize::try_from(total).ok())
            .unwrap_or((self.total + usize::from(!known)).saturating_sub(removed.len()));

        let announcement = format!("Saved {}", saved.title);
        self.change(|library| {
            if let Some(new) = library.replace(saved) {
                let place = library.clips.partition_point(|clip| clip.meta.id > new.meta.id);
                library.clips.insert(place, new);
            }
            library.clips.retain(|clip| !removed.contains(clip.meta.id.as_str()));
        });
        if known { Vec::new() } else { vec![Order::Say(Toast::info(announcement))] }
    }

    /// A clip has another title, a star, or is on Discord now.
    fn changed(&mut self, clip: &Value) {
        if let Ok(clip) = serde_json::from_value::<ClipMeta>(clip.clone()) {
            self.changes += 1;
            self.change(|library| {
                library.replace(clip);
            });
        }
    }

    /// Puts a clip in the place of its older self, or gives it back if there is
    /// none.
    fn replace(&mut self, new: ClipMeta) -> Option<Clip> {
        match self.clips.iter_mut().find(|clip| clip.meta.id == new.id) {
            Some(clip) => {
                *clip = new.into();
                None
            }
            None => Some(new.into()),
        }
    }

    /// Goes to another folder, or stays if it is the same.
    fn enter(&mut self, folder: &Path, now: Instant) {
        if folder == self.folder {
            return;
        }
        self.leave();
        self.folder = folder.to_path_buf();
        self.total = 0;
        self.bytes = None;
        self.loaded = false;
        self.waiting_since = Some(now);
        self.change(|library| library.clips.clear());
    }

    /// What was asked so far is answered about something else from now on.
    fn leave(&mut self) {
        self.context += 1;
        self.load = None;
        self.reload_at = None;
        self.error = None;
        // While clips are being deleted, its answer tells how that ended.
        if self.deletion.is_none() {
            self.question = None;
        }
        self.stop_selecting();
    }

    /// Does something to the clips. The selection stays with its clip, and goes
    /// to the next one if that is gone.
    fn change(&mut self, how: impl FnOnce(&mut Self)) {
        let selected = self.id_at(self.selected);
        how(self);
        let filter = self.favourites.as_ref();
        let wanted =
            self.clips.iter().enumerate().filter(|(_, clip)| {
                filter.is_none_or(|favourites| favourites.contains(&clip.meta.id))
            });
        self.shown = wanted.map(|(at, _)| at).collect();
        self.chosen &= !self.shown.is_empty();
        self.selected = if self.chosen {
            selected
                .and_then(|id| self.place_of(&id))
                .unwrap_or(self.selected.min(self.len().saturating_sub(1)))
        } else {
            0
        };
        if !self.ticked.is_empty() {
            let there: HashSet<String> = self.clips().map(|clip| clip.meta.id.clone()).collect();
            self.ticked.retain(|id| there.contains(id));
        }
        self.revision += 1;
    }

    // Reading the library.

    fn load(&mut self, keep_filter: bool) -> Vec<Order> {
        if !self.connected {
            return Vec::new();
        }
        if self.deletion.is_some() {
            self.reload_after_deletion = true;
            return Vec::new();
        }
        self.error = None;
        self.reload_at = None;
        // A filter over a list that was never complete has missed some.
        self.begin(keep_filter && self.loaded, 0)
    }

    fn begin(&mut self, keep_filter: bool, restarts: u8) -> Vec<Order> {
        self.loads += 1;
        self.load = Some(Load {
            number: self.loads,
            keep_filter,
            changes: self.changes,
            restarts,
            first: None,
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
        let same_list = load
            .first
            .as_ref()
            .is_none_or(|(total, snapshot)| *total == page.total && *snapshot == page.snapshot);
        if load.changes != self.changes || !same_list {
            if load.restarts == RESTARTS {
                return self.not_loaded("The library keeps changing.".to_string());
            }
            return self.begin(load.keep_filter, load.restarts + 1);
        }
        load.first.get_or_insert_with(|| (page.total, page.snapshot.clone()));
        self.total = page.total;
        self.bytes = page.total_bytes;

        let more = !page.clips.is_empty();
        load.read += page.clips.len();
        for clip in page.clips {
            if load.ids.insert(clip.id.clone()) {
                load.found.push(clip);
            }
        }
        if load.read < page.total && more {
            let offset = load.read;
            // The first page is what the screen opens with.
            if self.clips.is_empty() {
                self.take(load.found.clone(), load.keep_filter);
            }
            self.load = Some(load);
            return vec![Order::Ask(Ask::Page { load: number, offset })];
        }
        let complete = load.found.len() == page.total;
        self.take(load.found, load.keep_filter);
        if !complete {
            return self.not_loaded("The list ended early.".to_string());
        }
        self.loaded = true;
        let counted = self.clips.iter().map(|clip| clip.meta.bytes).sum();
        self.bytes.get_or_insert(counted);
        Vec::new()
    }

    fn not_loaded(&mut self, why: String) -> Vec<Order> {
        self.error = Some(why);
        self.waiting_since = None;
        Vec::new()
    }

    fn take(&mut self, found: Vec<ClipMeta>, keep_filter: bool) {
        self.waiting_since = None;
        self.change(|library| {
            library.clips = found.into_iter().map(Clip::from).collect();
            if library.only_favourites() && !keep_filter {
                library.favourites = Some(library.starred());
            }
        });
    }

    // What the user does.

    /// The place the keys start from.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Whether the clip there is to be marked as the selected one.
    pub fn is_selected(&self, place: usize) -> bool {
        self.chosen && self.selected == place
    }

    pub fn select(&mut self, place: usize) {
        if place < self.len() {
            self.selected = place;
            self.chosen = true;
        }
    }

    /// Selects the clip before or after the selected one. There is none beyond
    /// the ends.
    pub fn step(&mut self, forward: bool) {
        let here = self.selected;
        let there = if forward { here.checked_add(1) } else { here.checked_sub(1) };
        if let Some(there) = there {
            self.select(there);
        }
    }

    /// Marks nothing any more.
    pub fn unselect(&mut self) {
        self.chosen = false;
        self.selected = 0;
    }

    pub fn only_favourites(&self) -> bool {
        self.favourites.is_some()
    }

    pub fn show_favourites(&mut self, only: bool) {
        self.stop_selecting();
        let selected = self.id_at(self.selected);
        self.change(|library| library.favourites = only.then(|| library.starred()));
        if selected.is_none_or(|id| self.place_of(&id).is_none()) {
            self.unselect();
        }
    }

    fn starred(&self) -> HashSet<String> {
        let stars = self.clips.iter().filter(|clip| clip.meta.favorite);
        stars.map(|clip| clip.meta.id.clone()).collect()
    }

    /// Whether clips can be ticked: not while some are missing or going.
    pub fn can_tick(&self) -> bool {
        self.loaded && self.error.is_none() && self.deletion.is_none() && !self.is_empty()
    }

    /// Select mode is on: a click ticks a clip instead of selecting it.
    pub fn is_selecting(&self) -> bool {
        self.selecting
    }

    pub fn start_selecting(&mut self) {
        self.selecting |= self.can_tick();
    }

    pub fn stop_selecting(&mut self) {
        self.selecting = false;
        self.untick_all();
    }

    pub fn is_ticked(&self, place: usize) -> bool {
        self.clip(place).is_some_and(|clip| self.ticked.contains(&clip.meta.id))
    }

    /// How many clips are ticked, and how many bytes they have.
    pub fn ticked(&self) -> (usize, u64) {
        let these = self.clips().filter(|clip| self.ticked.contains(&clip.meta.id));
        these.fold((0, 0), |(count, bytes), clip| (count + 1, bytes + clip.meta.bytes))
    }

    /// Ticks the clip there or takes its tick away. With `range`, ticks all from
    /// the last one ticked up to it.
    pub fn tick(&mut self, place: usize, range: bool) {
        let Some(id) = self.id_at(place) else { return };
        if !self.can_tick() {
            return self.select(place);
        }
        if !self.selecting && self.chosen && self.selected != place {
            // As in Explorer, the clip that was selected comes along.
            self.anchor = self.id_at(self.selected);
            self.ticked.extend(self.anchor.clone());
        }
        self.selecting = true;
        match self.anchor.as_ref().and_then(|id| self.place_of(id)) {
            Some(anchor) if range => {
                let range = anchor.min(place)..=anchor.max(place);
                let these: Vec<String> = range.filter_map(|place| self.id_at(place)).collect();
                self.ticked.extend(these);
            }
            _ => {
                if !self.ticked.remove(&id) {
                    self.ticked.insert(id.clone());
                }
                self.anchor = Some(id);
            }
        }
        self.select(place);
    }

    /// Moves the selection and ticks everything on the way.
    pub fn extend(&mut self, place: usize) {
        if self.can_tick() && self.anchor.is_none() {
            self.anchor = self.id_at(self.selected);
        }
        self.tick(place, true);
    }

    pub fn tick_all(&mut self) {
        if !self.can_tick() {
            return;
        }
        self.selecting = true;
        self.ticked = self.clips().map(|clip| clip.meta.id.clone()).collect();
        self.anchor = self.id_at(0);
    }

    pub fn untick_all(&mut self) {
        self.ticked.clear();
        self.anchor = None;
    }

    /// Nothing is asked for a title that is empty or the old one.
    pub fn rename(&mut self, id: &str, title: &str) -> Vec<Order> {
        let title = title.trim();
        let old = self.place_of(id).and_then(|place| self.clip(place));
        if title.is_empty() || old.is_none_or(|clip| clip.meta.title == title) {
            return Vec::new();
        }
        vec![Order::Ask(Ask::Rename { id: id.to_string(), title: title.to_string() })]
    }

    /// Gives the clip a star or takes it away.
    pub fn toggle_favourite(&mut self, id: &str) -> Vec<Order> {
        match self.place_of(id).and_then(|place| self.clip(place)) {
            Some(clip) => {
                vec![Order::Ask(Ask::Favourite { id: id.to_string(), on: !clip.meta.favorite })]
            }
            None => Vec::new(),
        }
    }

    pub fn reveal(&mut self, id: &str) -> Vec<Order> {
        vec![Order::Ask(Ask::Reveal { id: id.to_string() })]
    }

    // Trimming.

    pub fn find_keyframes(&mut self, id: &str) -> Vec<Order> {
        self.cuts = None;
        vec![Order::Ask(Ask::Keyframes { id: id.to_string() })]
    }

    /// Where a trim of this clip can begin. Empty until the recorder has said so.
    pub fn cuts(&self, id: &str) -> &[Cut] {
        match &self.cuts {
            Some((of, cuts)) if of == id => cuts,
            _ => &[],
        }
    }

    /// Saves a part of a clip as a clip of its own. One at a time: whoever leans
    /// on the key does not want ten of them.
    pub fn export(&mut self, id: &str, from: u64, to: u64) -> Vec<Order> {
        let clip = self.place_of(id).and_then(|place| self.clip(place));
        let Some(sound) = clip.map(|clip| clip.meta.has_audio).filter(|_| !self.exporting) else {
            return Vec::new();
        };
        self.exporting = true;
        vec![Order::Ask(Ask::Export { id: id.to_string(), from, to, sound })]
    }

    pub fn is_exporting(&self) -> bool {
        self.exporting
    }

    // Deleting.

    /// What has to be answered before anything is deleted, also while it is.
    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
    }

    /// How many are done, of how many.
    pub fn deletion(&self) -> Option<(usize, usize)> {
        self.deletion.as_ref().map(|it| (it.removed + it.failed, it.total))
    }

    pub fn ask_to_delete(&mut self, place: usize) {
        self.ask_to_delete_these(self.id_at(place).into_iter().collect());
    }

    pub fn ask_to_delete_ticked(&mut self) {
        let ids = self.clips().map(|clip| &clip.meta.id);
        self.ask_to_delete_these(ids.filter(|id| self.ticked.contains(*id)).cloned().collect());
    }

    fn ask_to_delete_these(&mut self, ids: Vec<String>) {
        if self.deletion.is_some() || ids.is_empty() {
            return;
        }
        let mut these = self.clips.iter().filter(|clip| ids.contains(&clip.meta.id));
        let posted = these.clone().any(|clip| clip.meta.shared.is_some());
        let only = these.next().filter(|_| ids.len() == 1);
        let title = only.map(|clip| clip.meta.title.clone());
        self.question = Some(Question { title, posted, ids });
    }

    /// The answer is no.
    pub fn keep(&mut self) {
        if self.deletion.is_none() {
            self.question = None;
        }
    }

    /// The answer is yes.
    pub fn delete(&mut self) -> Vec<Order> {
        let Some(question) = self.question.as_ref().filter(|_| self.deletion.is_none()) else {
            return Vec::new();
        };
        let mut queue = VecDeque::from(question.ids.clone());
        let total = queue.len();
        let Some(id) = queue.pop_front() else { return Vec::new() };
        // It would only find clips that are gone by the time it ends.
        self.reload_after_deletion = self.load.take().is_some();
        self.deletion = Some(Deletion {
            context: self.context,
            queue,
            total,
            removed: 0,
            failed: 0,
            why: None,
        });
        vec![Order::Ask(Ask::Delete { id })]
    }

    fn deleted(&mut self, id: &str, answer: Answer) -> Vec<Order> {
        let Some(mut deletion) = self.deletion.take() else { return Vec::new() };
        let here = deletion.context == self.context;
        let answering = answer.is_some();
        match told(answer) {
            Ok(_) => {
                deletion.removed += 1;
                if here {
                    self.remove(id);
                }
            }
            // Only what the recorder says is gone leaves the screen.
            Err(why) => {
                deletion.failed += 1;
                deletion.why.get_or_insert(why);
            }
        }
        if here
            && answering
            && let Some(id) = deletion.queue.pop_front()
        {
            self.deletion = Some(deletion);
            return vec![Order::Ask(Ask::Delete { id })];
        }

        let kept = deletion.failed + deletion.queue.len();
        let toast = if kept == 0 {
            Toast::info(format!("Deleted {}.", text::clips(deletion.removed)))
        } else {
            let why = deletion.why.as_deref().unwrap_or(ELSEWHERE);
            Toast::problem(format!("{} deleted; {kept} not deleted. {why}", deletion.removed))
        };
        self.question = None;
        // What could not be deleted stays ticked, to try again.
        if self.ticked.is_empty() {
            self.stop_selecting();
        }
        let mut orders = vec![Order::Say(toast)];
        if std::mem::take(&mut self.reload_after_deletion) {
            orders.extend(self.load(here));
        }
        orders
    }

    fn remove(&mut self, id: &str) {
        self.changes += 1;
        let Some(clip) = self.clips.iter().find(|clip| clip.meta.id == id) else { return };
        let bytes = clip.meta.bytes;
        self.total = self.total.saturating_sub(1);
        self.bytes = self.bytes.map(|all| all.saturating_sub(bytes));
        self.change(|library| library.clips.retain(|clip| clip.meta.id != id));
    }
}

/// The same with words for a recorder that is gone.
pub(super) fn told(answer: Answer) -> Result<Value, String> {
    answer.unwrap_or_else(|| Err(GONE.to_string()))
}

fn text_of<'a>(data: &'a Value, name: &str) -> Option<&'a str> {
    data.get(name).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::text::sample;
    use super::super::toasts::Tone;
    use super::*;
    use crate::stand_in::{FOLDER, Recorder};

    const OTHER: &str = r"D:\clips";
    /// Of every [`sample`].
    const BYTES: u64 = 19_812_352;

    fn reply(recorder: &mut Recorder, ask: &Ask) -> Answer {
        let (command, args) = ask.request();
        Some(recorder.answer(command, &args))
    }

    /// Answers everything the library asks until it asks for nothing more, and
    /// returns what it said meanwhile.
    fn settle(library: &mut Library, recorder: &mut Recorder, orders: Vec<Order>) -> Vec<Toast> {
        let mut said = Vec::new();
        let mut orders = VecDeque::from(orders);
        while let Some(order) = orders.pop_front() {
            match order {
                Order::Say(toast) => said.push(toast),
                Order::Ask(ask) => {
                    let answer = reply(recorder, &ask);
                    orders.extend(library.answered(ask, answer));
                }
            }
        }
        said
    }

    fn status(folder: &str) -> Value {
        json!({ "clip_dir": folder })
    }

    fn opened(clips: Vec<ClipMeta>) -> (Library, Recorder) {
        let mut recorder = Recorder::with(clips);
        let mut library = Library::new(Instant::now());
        let orders = library.connected(&status(FOLDER), Instant::now());
        assert_eq!(settle(&mut library, &mut recorder, orders), []);
        (library, recorder)
    }

    fn favourite(id: &str) -> ClipMeta {
        ClipMeta { favorite: true, ..sample(id) }
    }

    fn saved(clip: &ClipMeta, more: Value) -> Event {
        let mut data = json!(clip);
        let more = more.as_object().cloned().unwrap_or_default();
        data.as_object_mut().unwrap().extend(more);
        Event { event: "clip_saved".to_string(), data }
    }

    fn moved(folder: &str) -> Event {
        let data = json!({ "clip_dir": folder, "clip_dir_resolved": folder });
        Event { event: "config_changed".to_string(), data }
    }

    /// The only page that is asked for.
    fn page(orders: &[Order]) -> Ask {
        let pages = orders.iter().filter_map(|order| match order {
            Order::Ask(ask @ Ask::Page { .. }) => Some(ask.clone()),
            _ => None,
        });
        let pages: Vec<Ask> = pages.collect();
        assert_eq!(pages.len(), 1, "{orders:?}");
        pages[0].clone()
    }

    fn ids(library: &Library) -> Vec<&str> {
        library.clips().map(|clip| clip.meta.id.as_str()).collect()
    }

    fn marked(library: &Library) -> Option<&str> {
        let place = (0..library.len()).find(|place| library.is_selected(*place))?;
        library.clip(place).map(|clip| clip.meta.id.as_str())
    }

    fn ticked(library: &Library) -> Vec<&str> {
        let places = (0..library.len()).filter(|place| library.is_ticked(*place));
        places.map(|place| library.clip(place).unwrap().meta.id.as_str()).collect()
    }

    fn texts(toasts: &[Toast]) -> Vec<&str> {
        toasts.iter().map(|toast| toast.text.as_str()).collect()
    }

    // Reading the library.

    #[test]
    fn every_page_is_read_and_the_first_one_is_shown_at_once() {
        let mut clips: Vec<ClipMeta> =
            (0..1205).rev().map(|n| sample(&format!("{n:04}"))).collect();
        clips[1204].favorite = true;
        let mut recorder = Recorder::with(clips);
        let mut library = Library::new(Instant::now());
        let orders = library.connected(&status(FOLDER), Instant::now());

        let first = page(&orders);
        assert_eq!(first.request().1["offset"], 0);
        let answer = reply(&mut recorder, &first);
        let orders = library.answered(first, answer);
        assert_eq!(library.len(), 200);
        assert_eq!(library.summary(), "1205 clips · 22.2\u{a0}GB");
        assert!(!library.can_tick(), "select all would miss the others");
        assert_eq!(page(&orders).request().1["offset"], 200);

        assert_eq!(settle(&mut library, &mut recorder, orders), []);
        assert_eq!(library.len(), 1205);
        assert!(library.can_tick());
        assert_eq!(library.clip(1204).map(|clip| clip.meta.id.as_str()), Some("0000"));
        library.show_favourites(true);
        assert_eq!(ids(&library), ["0000"]);
        assert_eq!(library.summary(), "1 of 1205 clips");
    }

    #[test]
    fn a_library_that_changes_between_two_pages_is_read_again() {
        let clips: Vec<ClipMeta> = (0..300).rev().map(|n| sample(&format!("{n:04}"))).collect();
        let mut recorder = Recorder::with(clips);
        let mut library = Library::new(Instant::now());
        let first = page(&library.connected(&status(FOLDER), Instant::now()));
        let answer = reply(&mut recorder, &first);
        let second = page(&library.answered(first, answer));

        recorder.clips.remove(0);
        let answer = reply(&mut recorder, &second);
        let orders = library.answered(second, answer);
        assert_eq!(page(&orders).request().1["offset"], 0);
        settle(&mut library, &mut recorder, orders);
        assert_eq!(library.len(), 299);
        assert_eq!(library.clip(0).map(|clip| clip.meta.id.as_str()), Some("0298"));
        assert_eq!(library.error(), None);
    }

    #[test]
    fn a_library_that_never_rests_is_given_up_on() {
        let mut library = Library::new(Instant::now());
        let mut orders = library.connected(&status(FOLDER), Instant::now());
        for load in 0..4 {
            assert_eq!(library.error(), None, "load {load}");
            for total in [300, 301] {
                let clips: Vec<ClipMeta> = vec![sample("a")];
                let answer = Some(Ok(json!({ "clips": clips, "total": total })));
                orders = library.answered(page(&orders), answer);
            }
        }
        assert_eq!(orders, []);
        assert_eq!(library.error(), Some("The library keeps changing."));
    }

    #[test]
    fn the_answer_to_an_older_question_is_ignored() {
        let mut library = Library::new(Instant::now());
        let old = page(&library.connected(&status(FOLDER), Instant::now()));
        let new = page(&library.event(&moved(OTHER), Instant::now()));
        let mut recorder = Recorder::with(vec![sample("new")]);
        let answer = reply(&mut recorder, &new);
        library.answered(new, answer);
        let mut recorder = Recorder::with(vec![sample("old")]);
        let answer = reply(&mut recorder, &old);
        assert_eq!(library.answered(old, answer), []);
        assert_eq!(ids(&library), ["new"]);
        assert_eq!(library.file("new", "jpg"), Path::new(OTHER).join("new.jpg"));
    }

    #[test]
    fn a_page_that_fails_can_be_asked_for_again() {
        let clips: Vec<ClipMeta> = (0..201).rev().map(|n| sample(&format!("{n:04}"))).collect();
        let mut recorder = Recorder::with(clips);
        let mut library = Library::new(Instant::now());
        let first = page(&library.connected(&status(FOLDER), Instant::now()));
        let answer = reply(&mut recorder, &first);
        let second = page(&library.answered(first, answer));
        assert_eq!(library.answered(second, Some(Err("disk on fire".to_string()))), []);
        assert_eq!(library.error(), Some("disk on fire"));
        assert_eq!(library.len(), 200, "those that came are shown");
        assert!(!library.can_tick());

        let orders = library.retry();
        assert_eq!(library.error(), None);
        settle(&mut library, &mut recorder, orders);
        assert_eq!(library.len(), 201);
        assert!(library.can_tick());
    }

    #[test]
    fn a_list_that_ends_early_is_not_taken_for_complete() {
        let mut library = Library::new(Instant::now());
        let first = page(&library.connected(&status(FOLDER), Instant::now()));
        let answer = Some(Ok(json!({ "clips": [sample("a"), sample("a")], "total": 2 })));
        library.answered(first, answer);
        assert_eq!(ids(&library), ["a"]);
        assert_eq!(library.error(), Some("The list ended early."));
    }

    #[test]
    fn a_recorder_that_counts_no_bytes_is_helped() {
        let mut library = Library::new(Instant::now());
        let first = page(&library.connected(&status(FOLDER), Instant::now()));
        let answer = Some(Ok(json!({ "clips": [sample("b"), sample("a")], "total": 2 })));
        library.answered(first, answer);
        assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
    }

    #[test]
    fn an_empty_screen_says_why() {
        let start = Instant::now();
        let mut library = Library::new(start);
        let first = page(&library.connected(&status(FOLDER), start));
        assert_eq!(library.nothing(start), Nothing::Yet);
        assert_eq!(library.next_look(start), Some(start + PATIENCE));
        assert_eq!(library.nothing(start + PATIENCE), Nothing::Loading);
        assert_eq!(library.next_look(start + PATIENCE), None);

        library.answered(first, Some(Err("no".to_string())));
        assert_eq!(library.nothing(start), Nothing::Failed);
        let mut recorder = Recorder::with(Vec::new());
        let orders = library.retry();
        assert_eq!(library.nothing(start), Nothing::Loading, "the button has done something");
        settle(&mut library, &mut recorder, orders);
        assert_eq!(library.nothing(start), Nothing::NoClips);
        assert_eq!(library.next_look(start), None);

        let (mut library, _) = opened(vec![sample("a")]);
        library.show_favourites(true);
        assert!(library.is_empty());
        assert_eq!(library.nothing(start), Nothing::NoFavourites);
    }

    #[test]
    fn the_hotkey_is_known_and_follows_the_settings() {
        let mut library = Library::new(Instant::now());
        assert_eq!(library.hotkey(), None);
        library.answered(Ask::Config, Some(Ok(json!({ "clip_hotkey": "alt+f10" }))));
        assert_eq!(library.hotkey(), Some("alt+f10"));
        let data = json!({ "clip_hotkey": "ctrl+f9" });
        library.event(&Event { event: "config_changed".to_string(), data }, Instant::now());
        assert_eq!(library.hotkey(), Some("ctrl+f9"));
        library.answered(Ask::Config, None);
        assert_eq!(library.hotkey(), Some("ctrl+f9"));
    }

    #[test]
    fn a_recorder_too_busy_for_its_status_still_names_the_folder() {
        let mut library = Library::new(Instant::now());
        let orders = library.connected(&Value::Null, Instant::now());
        settle(&mut library, &mut Recorder::with(vec![sample("a")]), orders);
        assert_eq!(library.file("a", "jpg"), Path::new(FOLDER).join("a.jpg"));
        assert_eq!(ids(&library), ["a"]);
    }

    #[test]
    fn a_lost_connection_leaves_the_clips_where_they_are() {
        let (mut library, mut recorder) = opened(vec![sample("b"), sample("a")]);
        library.select(1);
        library.disconnected();
        assert_eq!(ids(&library), ["b", "a"]);
        assert_eq!(library.retry(), [], "there is nobody to ask");

        recorder.clips.insert(0, sample("c"));
        let orders = library.connected(&status(FOLDER), Instant::now());
        assert_eq!(settle(&mut library, &mut recorder, orders), []);
        assert_eq!(ids(&library), ["c", "b", "a"]);
        assert_eq!(marked(&library), Some("a"));
    }

    // Clips that are saved meanwhile.

    #[test]
    fn a_saved_clip_comes_first_and_is_announced() {
        let (mut library, _) = opened(vec![sample("b"), sample("a")]);
        library.select(1);
        let orders = library.event(&saved(&sample("c"), json!({})), Instant::now());
        assert_eq!(orders, [Order::Say(Toast::info("Saved clip_c"))]);
        assert_eq!(ids(&library), ["c", "b", "a"]);
        assert_eq!(library.summary(), "3 clips · 56.7\u{a0}MB");
        assert_eq!(marked(&library), Some("a"));
    }

    #[test]
    fn without_a_choice_the_keys_start_from_the_latest_clip() {
        let (mut library, _) = opened(vec![sample("a")]);
        library.event(&saved(&sample("b"), json!({})), Instant::now());
        assert_eq!(library.selected(), 0);
        assert_eq!(marked(&library), None);
        library.select(1);
        library.unselect();
        library.event(&saved(&sample("c"), json!({})), Instant::now());
        assert_eq!(library.selected(), 0);
        assert_eq!(marked(&library), None);
    }

    #[test]
    fn a_clip_that_is_there_already_changes_in_its_place() {
        let (mut library, _) = opened(vec![sample("b"), sample("a")]);
        let renamed = ClipMeta { title: "renamed elsewhere".to_string(), ..sample("a") };
        assert_eq!(library.event(&saved(&renamed, json!({})), Instant::now()), []);
        assert_eq!(ids(&library), ["b", "a"]);
        assert_eq!(library.clip(1).map(|clip| clip.meta.title.as_str()), Some("renamed elsewhere"));
        assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
    }

    #[test]
    fn clips_that_made_room_are_gone() {
        let (mut library, _) = opened(vec![sample("b"), sample("a")]);
        library.select(0);
        let totals =
            json!({ "removed_ids": ["a"], "library_total": 2, "library_bytes": 2 * BYTES });
        library.event(&saved(&sample("c"), totals), Instant::now());
        assert_eq!(ids(&library), ["c", "b"]);
        assert_eq!(marked(&library), Some("b"));
        assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
        // A recorder that does not count them.
        library.event(&saved(&sample("d"), json!({ "removed_ids": ["b"] })), Instant::now());
        assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
    }

    #[test]
    fn two_saves_told_in_the_wrong_order_are_put_right() {
        let start = Instant::now();
        let (mut library, mut recorder) = opened(vec![favourite("a")]);
        library.show_favourites(true);
        recorder.clips = vec![sample("c"), sample("b"), sample("a")];
        let counted =
            |count: u64| json!({ "library_total": count, "library_bytes": count * BYTES });
        library.event(&saved(&sample("c"), counted(3)), start);
        library.event(&saved(&sample("b"), counted(2)), start + Duration::from_millis(50));
        assert_eq!(library.summary(), "1 of 2 clips");

        let due = start + Duration::from_millis(150);
        assert_eq!(library.next_look(start), Some(due));
        assert_eq!(library.time_passed(due - Duration::from_millis(1)), []);
        // Also when the window comes late.
        assert_eq!(library.next_look(due + Duration::from_secs(1)), Some(due));
        let orders = library.time_passed(due + Duration::from_secs(1));
        settle(&mut library, &mut recorder, orders);
        assert_eq!(library.next_look(due), None);
        assert_eq!(library.summary(), "1 of 3 clips");
        assert_eq!(ids(&library), ["a"], "it lost its star, but stays until the filter changes");
        library.show_favourites(false);
        assert_eq!(ids(&library), ["c", "b", "a"]);
    }

    #[test]
    fn a_clip_saved_while_the_library_is_read_is_not_lost() {
        let clips: Vec<ClipMeta> = (0..300).rev().map(|n| sample(&format!("{n:04}"))).collect();
        let mut recorder = Recorder::with(clips);
        let mut library = Library::new(Instant::now());
        let first = page(&library.connected(&status(FOLDER), Instant::now()));
        let late = reply(&mut recorder, &first);
        let new = favourite("0300");
        recorder.clips.insert(0, new.clone());
        library.event(&saved(&new, json!({})), Instant::now());
        let orders = library.answered(first, late);
        settle(&mut library, &mut recorder, orders);
        assert_eq!(library.len(), 301);
    }

    #[test]
    fn nonsense_from_the_recorder_changes_nothing() {
        let (mut library, _) = opened(vec![sample("a")]);
        for data in [Value::Null, json!({ "id": 7 }), json!([])] {
            let event = Event { event: "clip_saved".to_string(), data };
            assert_eq!(library.event(&event, Instant::now()), []);
        }
        assert_eq!(ids(&library), ["a"]);
    }

    // Changing a clip.

    #[test]
    fn a_clip_can_be_renamed_and_starred() {
        let (mut library, mut recorder) = opened(vec![sample("b"), sample("a")]);
        let orders = library.rename("a", "  Ace on Ascent ");
        assert_eq!(settle(&mut library, &mut recorder, orders), []);
        let orders = library.toggle_favourite("a");
        assert_eq!(settle(&mut library, &mut recorder, orders), []);
        let clip = &library.clip(1).unwrap().meta;
        assert_eq!((clip.title.as_str(), clip.favorite), ("Ace on Ascent", true));
        let orders = library.toggle_favourite("a");
        settle(&mut library, &mut recorder, orders);
        assert!(!library.clip(1).unwrap().meta.favorite);

        assert_eq!(library.rename("a", "Ace on Ascent"), []);
        assert_eq!(library.rename("a", "   "), []);
        assert_eq!(library.rename("z", "new"), []);
    }

    /// The recorder says so by itself. Whoever has the clip selected keeps it.
    #[test]
    fn a_clip_that_was_sent_knows_where_it_is() {
        let (mut library, _) = opened(vec![sample("b"), sample("a")]);
        library.select(1);
        let shared = Some(text::shared());
        let sent = ClipMeta { shared: shared.clone(), ..sample("a") };
        let changed = |clip: &ClipMeta| Event::new("clip_changed", json!(clip));
        assert_eq!(library.event(&changed(&sent), Instant::now()), []);
        assert_eq!(library.clip(1).unwrap().meta.shared, shared);
        assert_eq!((ids(&library), marked(&library)), (vec!["b", "a"], Some("a")));
        // One of another folder.
        library.event(&changed(&sample("z")), Instant::now());
        assert_eq!(ids(&library), ["b", "a"]);
    }

    #[test]
    fn who_deletes_a_clip_hears_that_its_post_stays() {
        let posted = ClipMeta { shared: Some(text::shared()), ..sample("a") };
        let (mut library, _) = opened(vec![sample("c"), sample("b"), posted]);
        let mut asked = |places: &[usize]| {
            library.untick_all();
            places.iter().for_each(|place| library.tick(*place, false));
            library.ask_to_delete_ticked();
            library.question().map(|question| (question.count(), question.posted))
        };
        assert_eq!(asked(&[2]), Some((1, true)));
        assert_eq!(asked(&[0]), Some((1, false)));
        assert_eq!(asked(&[0, 1]), Some((2, false)));
        assert_eq!(asked(&[0, 1, 2]), Some((3, true)));
    }

    #[test]
    fn what_could_not_be_done_is_said() {
        let (mut library, mut recorder) = opened(vec![sample("a")]);
        recorder.stuck = Some("a");
        for orders in
            [library.rename("a", "new"), library.toggle_favourite("a"), library.reveal("a")]
        {
            let said = settle(&mut library, &mut recorder, orders);
            assert_eq!(said, [Toast::problem("file in use")]);
        }
        let [Order::Ask(ask)] = &library.reveal("a")[..] else { panic!() };
        assert_eq!(library.answered(ask.clone(), None), [Order::Say(Toast::problem(GONE))]);
    }

    #[test]
    fn the_commands_are_those_the_recorder_knows() {
        let id = || "a".to_string();
        for (ask, command, arguments) in [
            (Ask::Config, "config.get", json!({})),
            (
                Ask::Page { load: 7, offset: 200 },
                "library.list",
                json!({ "offset": 200, "limit": 200 }),
            ),
            (
                Ask::Rename { id: id(), title: "b".to_string() },
                "library.rename",
                json!({ "clip_id": "a", "title": "b" }),
            ),
            (
                Ask::Favourite { id: id(), on: true },
                "library.favorite",
                json!({ "clip_id": "a", "favorite": true }),
            ),
            (Ask::Reveal { id: id() }, "library.reveal", json!({ "clip_id": "a" })),
            (Ask::Delete { id: id() }, "library.delete", json!({ "clip_id": "a" })),
        ] {
            let (said, with) = ask.request();
            assert_eq!((said, Value::from(with)), (command, arguments));
        }
    }

    // The favourites filter.

    #[test]
    fn the_filter_shows_what_was_a_favourite_when_it_was_switched_on() {
        let clips = vec![favourite("d"), sample("c"), favourite("b"), sample("a")];
        let (mut library, mut recorder) = opened(clips);
        library.show_favourites(true);
        library.select(1);
        assert_eq!(ids(&library), ["d", "b"]);
        let orders = library.toggle_favourite("b");
        settle(&mut library, &mut recorder, orders);
        assert_eq!(ids(&library), ["d", "b"], "nothing jumps");
        assert_eq!(marked(&library), Some("b"));
        library.show_favourites(false);
        assert_eq!(ids(&library), ["d", "c", "b", "a"]);
        assert_eq!(marked(&library), Some("b"));
        library.show_favourites(true);
        assert_eq!(ids(&library), ["d"]);
        assert_eq!(marked(&library), None, "its clip is not shown");
    }

    #[test]
    fn the_filter_is_made_again_with_the_whole_library() {
        let (mut library, mut recorder) = opened(vec![favourite("a")]);
        library.show_favourites(true);
        recorder.clips = vec![favourite("y"), sample("x")];
        let orders = library.retry();
        settle(&mut library, &mut recorder, orders);
        assert!(library.only_favourites());
        assert_eq!(ids(&library), ["y"]);
    }

    #[test]
    fn a_new_clip_the_filter_hides_moves_nothing() {
        let (mut library, _) = opened(vec![favourite("b"), favourite("a")]);
        library.show_favourites(true);
        library.select(1);
        library.event(&saved(&sample("c"), json!({})), Instant::now());
        assert_eq!(ids(&library), ["b", "a"]);
        assert_eq!(marked(&library), Some("a"));
        assert_eq!(library.summary(), "2 of 3 clips");
    }

    // Ticking.

    #[test]
    fn ticks_come_and_go_and_a_range_only_adds() {
        let (mut library, _) = opened(["e", "d", "c", "b", "a"].map(sample).to_vec());
        library.tick(3, false);
        assert!(library.is_selecting());
        assert_eq!(library.selected(), 3);
        library.tick(1, true);
        assert_eq!(ticked(&library), ["d", "c", "b"]);
        library.tick(4, true);
        assert_eq!(ticked(&library), ["d", "c", "b", "a"], "still from the same beginning");
        library.tick(2, false);
        assert_eq!(ticked(&library), ["d", "b", "a"]);
        assert_eq!(library.ticked(), (3, 3 * BYTES));
        library.untick_all();
        assert!(library.is_selecting());
        library.tick(2, true);
        assert_eq!(ticked(&library), ["c"], "no beginning any more");
        library.tick_all();
        assert_eq!(library.ticked().0, 5);
        library.stop_selecting();
        assert_eq!((library.is_selecting(), library.ticked()), (false, (0, 0)));
    }

    #[test]
    fn the_selected_clip_comes_along_as_in_explorer() {
        let (mut library, _) = opened(["d", "c", "b", "a"].map(sample).to_vec());
        library.select(0);
        library.tick(2, true);
        assert_eq!(ticked(&library), ["d", "c", "b"]);
        library.stop_selecting();
        library.select(0);
        library.tick(2, false);
        assert_eq!(ticked(&library), ["d", "b"]);
        library.stop_selecting();
        library.select(1);
        library.tick(1, false);
        assert_eq!(ticked(&library), ["c"], "the same clip is only ticked");
        library.stop_selecting();
        library.unselect();
        library.tick(2, false);
        assert_eq!(ticked(&library), ["b"], "nothing was selected");
    }

    #[test]
    fn shift_and_an_arrow_tick_from_where_they_started() {
        let (mut library, _) = opened(["d", "c", "b", "a"].map(sample).to_vec());
        library.extend(1);
        library.extend(2);
        assert_eq!(ticked(&library), ["d", "c", "b"]);
        assert_eq!(library.selected(), 2);
    }

    #[test]
    fn nothing_can_be_ticked_while_clips_are_missing() {
        let mut library = Library::new(Instant::now());
        let first = page(&library.connected(&status(FOLDER), Instant::now()));
        let answer = Some(Ok(json!({ "clips": [sample("b"), sample("a")], "total": 300 })));
        library.answered(first, answer);
        library.tick(1, false);
        library.tick_all();
        library.start_selecting();
        assert!(!library.is_selecting());
        assert_eq!(library.ticked(), (0, 0));
        assert_eq!(marked(&library), Some("a"), "but the click has selected it");
        library.extend(0);
        assert_eq!(marked(&library), Some("b"));
    }

    #[test]
    fn another_filter_ends_select_mode() {
        let (mut library, _) = opened(vec![favourite("b"), sample("a")]);
        library.tick_all();
        library.show_favourites(true);
        assert_eq!((library.is_selecting(), library.ticked()), (false, (0, 0)));
    }

    // Deleting.

    #[test]
    fn nothing_is_deleted_without_a_yes() {
        let (mut library, _) = opened(vec![sample("b"), sample("a")]);
        assert_eq!(library.delete(), []);
        library.ask_to_delete(7);
        library.ask_to_delete_ticked();
        assert_eq!(library.question(), None);
        library.ask_to_delete(1);
        assert_eq!(library.question().unwrap().title.as_deref(), Some("clip_a"));
        library.keep();
        assert_eq!(library.question(), None);
        assert_eq!(library.delete(), []);
        library.tick_all();
        library.ask_to_delete_ticked();
        let question = library.question().unwrap();
        assert_eq!((question.count(), &question.title), (2, &None));
    }

    #[test]
    fn a_deleted_clip_hands_the_selection_to_the_next() {
        for (selected, deleted, then) in [
            (1, 1, Some("a")),
            (2, 2, Some("b")),
            (2, 0, Some("a")),
            (0, 2, Some("c")),
            (0, 0, Some("b")),
        ] {
            let (mut library, mut recorder) = opened(["c", "b", "a"].map(sample).to_vec());
            library.select(selected);
            library.ask_to_delete(deleted);
            let orders = library.delete();
            let said = settle(&mut library, &mut recorder, orders);
            assert_eq!(said, [Toast::info("Deleted 1 clip.")]);
            assert_eq!(marked(&library), then, "{deleted} of {selected}");
            assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
            assert_eq!(library.question(), None);
        }
    }

    #[test]
    fn the_next_clip_is_the_next_one_shown() {
        let clips = vec![favourite("d"), favourite("c"), sample("b"), favourite("a")];
        let (mut library, mut recorder) = opened(clips);
        library.show_favourites(true);
        library.select(1);
        library.ask_to_delete(1);
        let orders = library.delete();
        settle(&mut library, &mut recorder, orders);
        assert_eq!(marked(&library), Some("a"));
    }

    #[test]
    fn the_whole_library_can_go() {
        let (mut library, mut recorder) = opened(["c", "b", "a"].map(sample).to_vec());
        library.tick_all();
        library.ask_to_delete_ticked();
        let orders = library.delete();
        assert_eq!(library.deletion(), Some((0, 3)));
        assert!(!library.can_tick());
        let said = settle(&mut library, &mut recorder, orders);
        assert_eq!(said, [Toast::info("Deleted 3 clips.")]);
        assert!(library.is_empty());
        assert_eq!(library.nothing(Instant::now()), Nothing::NoClips);
        assert_eq!(library.summary(), "0 clips · 0\u{a0}B");
        assert_eq!((library.is_selecting(), library.deletion()), (false, None));
        assert_eq!(library.selected(), 0);
    }

    #[test]
    fn what_could_not_be_deleted_stays_ticked() {
        let (mut library, mut recorder) = opened(["c", "b", "a"].map(sample).to_vec());
        recorder.stuck = Some("b");
        library.tick_all();
        library.ask_to_delete_ticked();
        let orders = library.delete();
        let said = settle(&mut library, &mut recorder, orders);
        assert_eq!(said, [Toast::problem("2 deleted; 1 not deleted. file in use")]);
        assert_eq!(ids(&library), ["b"]);
        assert_eq!(ticked(&library), ["b"]);
        assert!(library.is_selecting());
        assert_eq!(library.summary(), "1 clip · 18.9\u{a0}MB");
    }

    #[test]
    fn the_dialog_shows_how_far_it_is() {
        let (mut library, mut recorder) = opened(["c", "b", "a"].map(sample).to_vec());
        library.tick_all();
        library.ask_to_delete_ticked();
        let [Order::Ask(first)] = &library.delete()[..] else { panic!() };
        let answer = reply(&mut recorder, first);
        let orders = library.answered(first.clone(), answer);
        assert_eq!(orders, [Order::Ask(Ask::Delete { id: "b".to_string() })]);
        assert_eq!(library.deletion(), Some((1, 3)));
        assert_eq!(ids(&library), ["b", "a"]);
        library.keep();
        assert!(library.question().is_some(), "too late to change one's mind");
        assert_eq!(library.delete(), [], "or to begin again");
        library.ask_to_delete(0);
        assert_eq!(library.question().unwrap().count(), 3);
    }

    #[test]
    fn another_folder_keeps_the_rest_of_a_deletion_away() {
        let (mut library, mut recorder) = opened(["c", "b", "a"].map(sample).to_vec());
        library.tick_all();
        library.ask_to_delete_ticked();
        let [Order::Ask(first)] = &library.delete()[..] else { panic!() };
        let answer = reply(&mut recorder, first);
        assert_eq!(library.event(&moved(OTHER), Instant::now()), [], "one thing at a time");
        assert!(library.is_empty());

        recorder.clips = vec![sample("c"), sample("b")];
        let orders = library.answered(first.clone(), answer);
        let said = settle(&mut library, &mut recorder, orders);
        assert_eq!(texts(&said), [format!("1 deleted; 2 not deleted. {ELSEWHERE}")]);
        assert_eq!(said[0].tone, Tone::Problem);
        assert_eq!(recorder.clips.len(), 2, "clips of the same name are other clips");
        assert_eq!(ids(&library), ["c", "b"]);
        assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
        assert_eq!(library.question(), None);
    }

    #[test]
    fn a_question_about_another_folder_is_taken_back() {
        let (mut library, _) = opened(vec![sample("a")]);
        library.ask_to_delete(0);
        library.event(&moved(OTHER), Instant::now());
        assert_eq!(library.question(), None);
        assert_eq!(library.delete(), []);

        let (mut library, _) = opened(vec![sample("a")]);
        library.tick_all();
        library.ask_to_delete(0);
        library.disconnected();
        assert_eq!((library.question(), library.is_selecting()), (None, false));
    }

    #[test]
    fn a_recorder_that_goes_away_ends_the_deletion() {
        let (mut library, mut recorder) = opened(["c", "b", "a"].map(sample).to_vec());
        library.tick_all();
        library.ask_to_delete_ticked();
        let [Order::Ask(first)] = &library.delete()[..] else { panic!() };
        library.disconnected();
        let orders = library.answered(first.clone(), None);
        assert_eq!(
            orders,
            [Order::Say(Toast::problem(format!("0 deleted; 3 not deleted. {GONE}")))]
        );
        assert_eq!((library.question(), library.deletion()), (None, None));
        // Whatever it did before it went, the next list is right.
        recorder.clips.remove(0);
        let orders = library.connected(&status(FOLDER), Instant::now());
        settle(&mut library, &mut recorder, orders);
        assert_eq!(ids(&library), ["b", "a"]);
    }

    #[test]
    fn a_deletion_and_a_load_do_not_mix() {
        let clips: Vec<ClipMeta> = (0..201).rev().map(|n| sample(&format!("{n:04}"))).collect();
        let (mut library, mut recorder) = opened(clips);
        let old = page(&library.retry());
        let late = reply(&mut recorder, &old);
        library.ask_to_delete(0);
        let [Order::Ask(delete)] = &library.delete()[..] else { panic!() };
        assert_eq!(library.answered(old, late), [], "that list has the clip still in it");
        assert_eq!(library.retry(), [], "nor is a new one begun");
        let answer = reply(&mut recorder, delete);
        let orders = library.answered(delete.clone(), answer);
        settle(&mut library, &mut recorder, orders);
        assert_eq!(library.len(), 200);
        assert!(library.can_tick());
    }

    #[test]
    fn a_clip_saved_during_a_deletion_is_counted_once() {
        let start = Instant::now();
        let (mut library, mut recorder) = opened(vec![sample("b"), sample("a")]);
        library.ask_to_delete(1);
        let [Order::Ask(delete)] = &library.delete()[..] else { panic!() };
        let answer = reply(&mut recorder, delete);
        recorder.clips.insert(0, sample("c"));
        // The recorder has deleted the one when it counts the other.
        let totals = json!({ "library_total": 2, "library_bytes": 2 * BYTES });
        library.event(&saved(&sample("c"), totals), start);
        let orders = library.answered(delete.clone(), answer);
        settle(&mut library, &mut recorder, orders);
        let orders = library.time_passed(start + SETTLE);
        settle(&mut library, &mut recorder, orders);
        assert_eq!(ids(&library), ["c", "b"]);
        assert_eq!(library.summary(), "2 clips · 37.8\u{a0}MB");
    }

    /// The rows are laid out again when this number has changed, and only then.
    #[test]
    fn another_list_is_noticed() {
        let (mut library, mut recorder) = opened(vec![sample("b"), sample("a")]);
        let last = library.revision();
        library.select(1);
        library.unselect();
        library.start_selecting();
        library.tick(0, false);
        library.tick_all();
        library.ask_to_delete_ticked();
        library.keep();
        library.untick_all();
        library.stop_selecting();
        assert_eq!(library.revision(), last);

        let mut last = last;
        let mut changed = |library: &Library, what: &str| {
            assert!(library.revision() > last, "{what}");
            last = library.revision();
        };
        library.show_favourites(true);
        changed(&library, "favourites only");
        library.show_favourites(false);
        changed(&library, "all again");
        library.ask_to_delete(0);
        let orders = library.delete();
        settle(&mut library, &mut recorder, orders);
        changed(&library, "one was deleted");
        library.event(&saved(&sample("c"), json!({})), Instant::now());
        changed(&library, "one was saved");
        recorder.folder = OTHER.into();
        let moved = json!({ "clip_dir_resolved": OTHER });
        library.event(&Event::new("config_changed", moved), Instant::now());
        changed(&library, "another folder");
    }

    // The page of a clip.

    #[test]
    fn stepping_ends_at_both_ends() {
        let (mut library, _) = opened(vec![sample("c"), sample("b"), sample("a")]);
        library.select(1);
        library.step(false);
        assert_eq!(marked(&library), Some("c"));
        library.step(false);
        assert_eq!(marked(&library), Some("c"));
        library.step(true);
        library.step(true);
        library.step(true);
        assert_eq!(marked(&library), Some("a"));
    }

    #[test]
    fn keyframes_belong_to_the_clip_that_was_asked_about() {
        let (mut library, _) = opened(vec![sample("b"), sample("a")]);
        let Ok([Order::Ask(of_b)]) = <[Order; 1]>::try_from(library.find_keyframes("b")) else {
            panic!("it asks")
        };
        assert_eq!(of_b.request(), ("library.keyframes", clip_id("b")));
        let of_a = library.find_keyframes("a");
        assert!(library.cuts("a").is_empty());
        library.answered(of_b, Some(Ok(json!({ "keyframes": [0, 1000], "bytes": [40, 900] }))));
        assert!(library.cuts("a").is_empty(), "those are b's");

        let Some(Order::Ask(of_a)) = of_a.into_iter().next() else { panic!("it asks") };
        let found = json!({ "keyframes": [0, 900, 1800], "bytes": [40, 700, 1500] });
        library.answered(of_a.clone(), Some(Ok(found)));
        let cuts = [(0, 40), (900, 700), (1800, 1500)].map(|(at, before)| Cut { at, before });
        assert_eq!(library.cuts("a"), cuts);
        assert!(library.cuts("b").is_empty());
        // A clip that cannot be read is no reason to complain.
        for answer in [None, Some(Err("broken".to_string())), Some(Ok(json!({})))] {
            assert_eq!(library.answered(of_a.clone(), answer), []);
            assert!(library.cuts("a").is_empty());
        }
    }

    fn clip_id(id: &str) -> Map<String, Value> {
        Map::from_iter([("clip_id".to_string(), Value::from(id))])
    }

    #[test]
    fn one_trim_is_saved_at_a_time() {
        let (mut library, _) =
            opened(vec![sample("b"), ClipMeta { has_audio: false, ..sample("a") }]);
        let asked = |orders: Vec<Order>| match orders.into_iter().next() {
            Some(Order::Ask(ask)) => ask,
            other => panic!("{other:?}"),
        };
        let first = asked(library.export("b", 2000, 10_400));
        let (command, args) = first.request();
        assert_eq!(command, "library.export");
        assert_eq!(
            Value::from(args),
            json!({ "clip_id": "b", "start_ms": 2000, "end_ms": 10_400, "mode": "fast" })
        );
        assert!(library.is_exporting());
        assert_eq!(library.export("b", 0, 1000), []);

        let trim = |sound| Some(Ok(json!(ClipMeta { has_audio: sound, ..sample("c") })));
        assert_eq!(library.answered(first.clone(), trim(true)), [], "`clip_saved` says it");
        assert!(!library.is_exporting());

        library.export("b", 0, 1000);
        let said = library.answered(first.clone(), trim(false));
        assert_eq!(said, [Order::Say(Toast::problem(SILENT))]);
        // This one never had any.
        let silent = asked(library.export("a", 0, 1000));
        assert_eq!(library.answered(silent, trim(false)), []);

        library.export("b", 0, 1000);
        let said = library.answered(first.clone(), Some(Err("disk full".to_string())));
        assert_eq!(said, [Order::Say(Toast::problem("disk full"))]);
        library.export("b", 0, 1000);
        assert_eq!(library.answered(first, None), [Order::Say(Toast::problem(GONE))]);
        assert!(!library.is_exporting());
        assert_eq!(library.export("gone", 0, 1000), []);
        assert!(!library.is_exporting());
    }
}
