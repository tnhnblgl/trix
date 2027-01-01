//! What can be set, as the Settings page lists it.
//!
//! The settings are the recorder's, and so is the decision what it accepts. What
//! stands here is how each one is shown: its name, what it does, and the
//! control it is changed with. The bounds are repeated from the recorder so
//! that a button can rest at the end of its range.

use serde::Deserialize;
use serde_json::{Map, Value};

/// The settings by the names they have in `config.toml`.
pub type Config = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Capture,
    Audio,
    Quality,
    /// Those that are recorded in their own way. It has none of the [`ROWS`].
    Games,
    Clips,
    /// Which channel clips go to. It is not in the recorder's settings either.
    Sharing,
    Trix,
    Updates,
}

impl Section {
    pub const ALL: [Self; 8] = [
        Self::Capture,
        Self::Audio,
        Self::Quality,
        Self::Games,
        Self::Clips,
        Self::Sharing,
        Self::Trix,
        Self::Updates,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Capture => "Capture",
            Self::Audio => "Audio",
            Self::Quality => "Quality",
            Self::Games => "Games",
            Self::Clips => "Clips",
            Self::Sharing => "Sharing",
            Self::Trix => "Trix",
            Self::Updates => "Updates",
        }
    }

    pub fn rows(self) -> impl Iterator<Item = &'static Row> {
        ROWS.iter().filter(move |row| row.section == self)
    }
}

/// One of a few fixed choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub value: &'static str,
    pub label: &'static str,
    /// Stands under the control while this one is chosen.
    pub note: Option<&'static str>,
}

pub const fn choice(value: &'static str, label: &'static str) -> Choice {
    Choice { value, label, note: None }
}

const fn noted(value: &'static str, label: &'static str, note: &'static str) -> Choice {
    Choice { value, label, note: Some(note) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub least: u32,
    pub most: u32,
    pub unit: &'static str,
}

const fn range(least: u32, most: u32, unit: &'static str) -> Range {
    Range { least, most, unit }
}

/// Loudness in percent. 100 leaves a sound as it is, everything above
/// amplifies it.
pub const LEVEL: Range = range(0, 200, "%");

/// What a setting is changed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Switch,
    Number(Range),
    /// 0 to 200 percent.
    Level,
    /// Side by side.
    Segments(&'static [Choice]),
    /// In a list that opens, because they are long.
    List(&'static [Choice]),
    /// The screens there are.
    Monitor,
    /// The microphones there are, and how loud it is right now.
    Microphone,
    /// [`TIERS`], and a number of one's own.
    Bitrate(Range),
    Folder,
    Sound,
    Hotkey(Hotkey),
}

/// What is special about a combination of keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    /// Which part of the recorder's `status` says whether Windows gave it to
    /// Trix.
    pub bound: &'static str,
    /// The recorder tells when it is pressed. It does so for the clip hotkey
    /// only: a press of the other one must not look like an answer to its test.
    pub tested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub key: &'static str,
    pub section: Section,
    pub name: &'static str,
    pub help: &'static str,
    pub control: Control,
}

const fn row(
    section: Section,
    key: &'static str,
    name: &'static str,
    control: Control,
    help: &'static str,
) -> Row {
    Row { key, section, name, help, control }
}

/// All of them, in the order they are shown.
pub const ROWS: [Row; 23] = [
    row(
        Section::Capture,
        "monitor_index",
        "Monitor",
        Control::Monitor,
        "Which screen is captured.",
    ),
    row(
        Section::Capture,
        "fps",
        "Frame rate",
        Control::Number(range(1, 480, "fps")),
        "Capture and encode rate.",
    ),
    row(
        Section::Capture,
        "replay_seconds",
        "Replay buffer",
        Control::Number(range(1, 600, "s")),
        "Seconds kept in RAM. Memory cost scales with this times the bitrate.",
    ),
    row(
        Section::Capture,
        "gpu_priority",
        "GPU priority",
        Control::Segments(&[
            noted("low", "Low", "Never costs game fps"),
            noted("normal", "Normal", "Smoother capture"),
        ]),
        "Low drops capture frames under contention instead of taking frames from the game.",
    ),
    row(
        Section::Capture,
        "capture_method",
        "Capture method",
        Control::List(&[
            choice("auto", "Automatic"),
            choice("wgc", "Windows Graphics Capture"),
            choice("dd", "Desktop Duplication"),
        ]),
        "If Windows draws a yellow border around your screen while Trix records, choose Desktop \
         Duplication, which is not subject to that border. It cannot record the mouse cursor, in \
         clips or in screenshots. Automatic is Windows Graphics Capture.",
    ),
    row(
        Section::Audio,
        "system_volume",
        "PC sound",
        Control::Level,
        "How loud your PC's own sound is in the clip. Affects the recording only, never your \
         Windows volume. 100 is the sound untouched; above that Trix amplifies it, which can \
         distort. 0 turns it off.",
    ),
    row(
        Section::Audio,
        "mic_volume",
        "Microphone",
        Control::Level,
        "How loud your voice is in the clip. 100 is your microphone untouched; above that Trix \
         amplifies it, which is the fix for a mic that stays too quiet even at full Windows \
         level, and can distort. 0 closes the microphone entirely, so Windows stops showing Trix \
         as using it.",
    ),
    row(
        Section::Audio,
        "mic_device",
        "Input device",
        Control::Microphone,
        "The microphone used in your clips.",
    ),
    row(
        Section::Quality,
        "bitrate_kbps",
        "Target bitrate",
        Control::Bitrate(range(1, 200_000, "kbps")),
        "How much data a second of video gets. Higher tiers hold up better in fast motion and \
         cost more disk per clip, and more RAM for the replay buffer. Custom takes any number.",
    ),
    row(
        Section::Quality,
        "max_bitrate_kbps",
        "Peak bitrate",
        Control::Number(range(0, 200_000, "kbps")),
        "0 means 1.5× the target. This cap is also the replay buffer's worst-case RAM.",
    ),
    row(
        Section::Quality,
        "rate_control",
        "Rate control",
        Control::Segments(&[
            noted("vbr", "VBR", "Quality-leaning"),
            noted("cbr", "CBR", "Predictable size"),
        ]),
        "How the encoder spends its bitrate.",
    ),
    row(
        Section::Clips,
        "clip_dir",
        "Clips folder",
        Control::Folder,
        "Where clips and screenshots are saved. Reset goes back to Videos\\Trix.",
    ),
    row(
        Section::Clips,
        "max_library_gb",
        "Library limit",
        Control::Number(range(0, 10_000, "GB")),
        "When it is exceeded, the oldest clips that are not favourites are deleted. 0 turns the \
         limit off.",
    ),
    row(
        Section::Trix,
        "clip_hotkey",
        "Clip hotkey",
        Control::Hotkey(Hotkey { bound: "clip_hotkey_bound", tested: true }),
        "Click Test and press the combination. If the test does nothing, or if it works here but \
         your game ignores the key, try Hotkey detection below: overlays and some games take the \
         key before Trix ever sees it.",
    ),
    row(
        Section::Trix,
        "screenshot_hotkey",
        "Screenshot hotkey",
        Control::Hotkey(Hotkey { bound: "screenshot_hotkey_bound", tested: false }),
        "Saves a picture of the screen and copies it to your clipboard. Only works while Trix is \
         ready, because the picture comes from the recording that is already running.",
    ),
    row(
        Section::Trix,
        "hotkey_mode",
        "Hotkey detection",
        Control::Segments(&[choice("standard", "Standard"), choice("low_level", "Low level")]),
        "Use Low level if a hotkey does nothing in a game. Anti-cheat software may block it; \
         games running as administrator need Trix running as administrator too.",
    ),
    row(
        Section::Trix,
        "screenshot_sound",
        "Screenshot sound",
        Control::Switch,
        "A short blip when a screenshot is saved, different from the clip sound so you can tell \
         them apart without looking.",
    ),
    row(
        Section::Trix,
        "clip_sound",
        "Clip sound",
        Control::Switch,
        "Plays a sound when a clip is saved, even when the Trix window is closed.",
    ),
    row(
        Section::Trix,
        "clip_sound_path",
        "Sound file",
        Control::Sound,
        "Your own sound, or Trix's built-in one. mp3, wav, m4a and anything else Windows can \
         play. Only the first 10 seconds are used.",
    ),
    row(
        Section::Trix,
        "autostart",
        "Start with Windows",
        Control::Switch,
        "Trix then waits in the tray, without a window. Off by default.",
    ),
    row(
        Section::Trix,
        "auto_arm",
        "Be ready right after Windows starts",
        Control::Switch,
        "Trix records from the moment it starts with Windows, and holds the video encoder and \
         the buffer's memory from then on. Switched off, it waits until you open its window.",
    ),
    row(
        Section::Trix,
        "discord_presence",
        "Discord presence",
        Control::Switch,
        "Shows on your Discord profile which game you clip with Trix, with the game’s logo and a \
         button your friends can use to get Trix. Between games it only says “Clipping with \
         Trix”. Talks to the Discord app on this PC, and asks Steam what a new game is.",
    ),
    row(
        Section::Updates,
        "check_for_updates",
        "Check for updates",
        Control::Switch,
        "Asks github.com once per launch whether a newer Trix exists. Sends nothing about you. \
         Updates are never installed without you clicking.",
    ),
];

/// The row that shows this setting.
pub fn row_of(key: &str) -> Option<&'static Row> {
    ROWS.iter().find(|row| row.key == key)
}

// The settings by kind. A recorder that leaves one out, or sends something else
// than it always did, gets the value that promises least.

pub fn number(config: &Config, key: &str) -> u32 {
    config.get(key).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

pub fn is_on(config: &Config, key: &str) -> bool {
    config.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub fn words<'a>(config: &'a Config, key: &str) -> &'a str {
    config.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether a row has nothing to change right now, because another one is off.
pub fn rests(key: &str, config: &Config) -> bool {
    match key {
        "clip_sound_path" => !is_on(config, "clip_sound"),
        // It is about starting with Windows. A window that opens has the
        // recorder record whatever this says.
        "auto_arm" => !is_on(config, "autostart"),
        _ => false,
    }
}

/// What the recorder keeps beside the seconds that are asked for, so that a clip
/// can begin on a keyframe (`KEYFRAME_MARGIN_100NS` in `trix-core`).
const MARGIN_SECONDS: u64 = 3;

/// The sound in the replay buffer, in kbit/s: 48 kHz, 16 bits, two channels. It
/// is compressed only when a clip is saved.
const SOUND_KBPS: u64 = 48 * 16 * 2;

/// "≈ 21.5 MB of RAM · at most 30.5 MB": what the replay buffer takes, worked
/// out from the settings alone.
pub fn memory(config: &Config) -> String {
    let seconds = u64::from(number(config, "replay_seconds")) + MARGIN_SECONDS;
    let target = u64::from(number(config, "bitrate_kbps"));
    let peak = match u64::from(number(config, "max_bitrate_kbps")) {
        _ if words(config, "rate_control") == "cbr" => target,
        0 => target * 3 / 2,
        peak => peak,
    };
    // In thousands, as bitrates count, and to one decimal place.
    let write = |kilobytes: u64, tenths: fn(u64, u64) -> u64| {
        let gigabytes = kilobytes >= 1_000_000;
        let tenths = tenths(kilobytes, if gigabytes { 100_000 } else { 100 });
        let decimal =
            if tenths.is_multiple_of(10) { String::new() } else { format!(".{}", tenths % 10) };
        format!("{}{decimal}\u{a0}{}", tenths / 10, if gigabytes { "GB" } else { "MB" })
    };
    let nearest = |value: u64, unit: u64| (value + unit / 2) / unit;
    let size = |video: u64| seconds * (video + SOUND_KBPS) / 8;
    let about = format!("≈ {} of RAM", write(size(target), nearest));
    if peak <= target {
        return about;
    }
    // Rounded down it would not be the most.
    format!("{about} · at most {}", write(size(peak), u64::div_ceil))
}

/// Bitrates that have a name, in kbit/s.
///
/// Each is about one and a half times the one before. 8000 is what Trix comes
/// with. The name is not kept anywhere: it follows from the number, so a number
/// written into `config.toml` by hand is never at odds with it.
pub const TIERS: [(u32, &str); 4] =
    [(5000, "Low"), (8000, "Medium"), (14_000, "High"), (20_000, "Extra high")];

/// What a list offers, and what of it is chosen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Options {
    pub labels: Vec<String>,
    /// What each one sets. `None` sets nothing by itself: a number follows.
    pub values: Vec<Option<Value>>,
    pub chosen: Option<usize>,
}

impl Options {
    fn new(options: impl IntoIterator<Item = (Option<Value>, String)>) -> Self {
        let (values, labels) = options.into_iter().unzip();
        Self { labels, values, chosen: None }
    }

    fn choose(mut self, value: &Value) -> Self {
        self.chosen = self.values.iter().position(|option| option.as_ref() == Some(value));
        self
    }

    pub fn fixed(choices: &[Choice], value: &str) -> Self {
        Self::new(choices.iter().map(|c| (Some(Value::from(c.value)), c.label.to_string())))
            .choose(&Value::from(value))
    }

    /// A number without a name is one of one's own, and so is every number
    /// while `own` says that the user is about to enter one.
    pub fn tiers(bitrate: u32, own: bool) -> Self {
        let tiers =
            TIERS.map(|(kbps, name)| (Some(Value::from(kbps)), format!("{name} · {kbps} kbps")));
        let last = tiers.len();
        let mut options = Self::new(tiers.into_iter().chain([(None, "Custom…".to_string())]))
            .choose(&Value::from(bitrate));
        if own || options.chosen.is_none() {
            options.chosen = Some(last);
        }
        options
    }

    pub fn monitors(monitors: &[Monitor], index: u32) -> Self {
        // Only then does it help to tell them apart.
        let several = monitors.iter().any(|other| other.adapter != monitors[0].adapter);
        let label = |monitor: &Monitor| match several {
            true => format!("{} · {}", monitor.label(monitors), monitor.adapter),
            false => monitor.label(monitors),
        };
        let mut options =
            Self::new(monitors.iter().map(|one| (Some(Value::from(one.index)), label(one))));
        // Before the list is there, nothing can be said about it.
        if !monitors.is_empty() && !monitors.iter().any(|monitor| monitor.index == index) {
            options.values.push(Some(Value::from(index)));
            options.labels.push("Not connected".to_string());
        }
        options.choose(&Value::from(index))
    }

    pub fn microphones(microphones: &[Microphone], id: &str) -> Self {
        let device = |one: &Microphone| (Some(Value::from(one.id.as_str())), one.name.clone());
        let windows = (Some(Value::from("")), "Windows default".to_string());
        let mut options = Self::new([windows].into_iter().chain(microphones.iter().map(device)));
        // It stays chosen while it is unplugged: another one in its place would
        // record somebody's room.
        if !id.is_empty() && !microphones.iter().any(|microphone| microphone.id == id) {
            options.values.push(Some(Value::from(id)));
            options.labels.push("Selected microphone (unavailable)".to_string());
        }
        options.choose(&Value::from(id))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Monitor {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub left: i32,
    #[serde(default)]
    pub top: i32,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub built_in: bool,
    #[serde(default)]
    pub adapter: String,
}

impl Monitor {
    /// "DELL U2720Q · main, right · 1920×1080", or "Display 1 · 1920×1200" for
    /// the only one there is, of a model that Windows does not know.
    pub fn label(&self, all: &[Self]) -> String {
        let (called, place) = (self.called(), self.place(all));
        let mut parts = vec![called.to_string()];
        // Two of a model may be in the same place too: mirrored, or both in the
        // middle of four.
        let alike = |other: &&Self| other.called() == called && other.place(all) == place;
        if called.is_empty() || all.iter().filter(alike).count() > 1 {
            parts.push(self.short_name());
        }
        parts.extend([place, format!("{}×{}", self.width, self.height)]);
        parts.retain(|part| !part.is_empty());
        parts.join(" · ")
    }

    /// Nothing if Windows does not know it.
    fn called(&self) -> &str {
        // The model of a laptop's own screen is the part number of a panel.
        if self.built_in { "Built-in screen" } else { &self.model }
    }

    /// "main, right": where it stands among the others. Nothing for the only one.
    fn place(&self, all: &[Self]) -> String {
        if all.len() < 2 {
            return String::new();
        }
        let across = |one: &Self| (i64::from(one.left), i64::from(one.width));
        let down = |one: &Self| (i64::from(one.top), i64::from(one.height));
        let side = |span: &dyn Fn(&Self) -> (i64, i64), first, last| {
            let (start, length) = span(self);
            let before = all.iter().map(span).any(|(at, long)| at + long <= start);
            let after = all.iter().map(span).any(|(at, _)| start + length <= at);
            match (before, after) {
                (false, true) => first,
                (true, false) => last,
                (true, true) => "middle",
                (false, false) => "",
            }
        };
        let (row, column) = (side(&down, "top", "bottom"), side(&across, "left", "right"));
        let spot = match (row, column) {
            ("", one) | (one, "") => one.to_string(),
            ("middle", "middle") => "middle".to_string(),
            _ => format!("{row} {column}"),
        };
        // Windows puts the main one at the origin, and the others around it.
        match (self.left, self.top) {
            (0, 0) if spot.is_empty() => "main".to_string(),
            (0, 0) => format!("main, {spot}"),
            _ => spot,
        }
    }

    /// `\\.\DISPLAY1` is the first display for Windows' own settings too.
    pub fn short_name(&self) -> String {
        match self.name.strip_prefix(r"\\.\DISPLAY") {
            Some(number) => format!("Display {number}"),
            None => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

/// Why a combination does nothing, if that is known.
///
/// `bound` is what the recorder says: whether Windows gave it the combination,
/// or `None` as long as it has not tried. Not yet tried is no reason to alarm
/// anyone.
///
/// The two ways to listen fail for opposite reasons, so the way out of one is
/// the other.
pub fn hotkey_problem(row: &Row, bound: Option<bool>, config: &Config) -> Option<String> {
    let Control::Hotkey(_) = row.control else { return None };
    if bound != Some(false) {
        return None;
    }
    let combination = match words(config, row.key) {
        "" => "That combination".to_string(),
        combination => combination.to_uppercase(),
    };
    Some(if words(config, "hotkey_mode") == "low_level" {
        format!(
            "Windows would not let Trix watch the keyboard for {combination}. Set Hotkey \
             detection back to Standard, or pick a different combination."
        )
    } else {
        format!(
            "{combination} is already taken by another program, so Trix never sees it. Pick a \
             different combination, or set Hotkey detection to Low level to hear it anyway."
        )
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn config(values: Value) -> Config {
        serde_json::from_value(values).unwrap()
    }

    /// Without the spaces and the underscores, which rustfmt and taste move
    /// about.
    fn dense(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace() && *c != '_').collect()
    }

    /// Settings that are for other clients and for `config.toml` only.
    const NOT_SHOWN: [&str; 1] = ["stats_seconds"];

    /// The recorder is the one who knows what can be set. This crate does not
    /// depend on it, so its source is asked: a setting added there has to turn
    /// up here, or somebody has to decide that it does not.
    #[test]
    fn every_setting_of_the_recorder_has_a_row() {
        let source = include_str!("../../../trix-core/src/config.rs");
        let fields = source.split_once("pub struct Config {").unwrap().1;
        let fields = fields.split_once("\n}").unwrap().0;
        let mut theirs: Vec<&str> = fields
            .lines()
            .filter_map(|line| line.trim().strip_prefix("pub ")?.split(':').next())
            .filter(|key| !NOT_SHOWN.contains(key))
            .collect();
        let mut ours: Vec<&str> = ROWS.iter().map(|row| row.key).collect();
        theirs.sort_unstable();
        ours.sort_unstable();
        assert_eq!(ours, theirs);
    }

    #[test]
    fn the_bounds_are_the_recorders() {
        let bounds = dense(include_str!("../../../trix-daemon/src/state.rs"));
        for row in &ROWS {
            let (Control::Number(range) | Control::Bitrate(range)) = row.control else { continue };
            let theirs = dense(&format!("({:?}, {}, {})", row.key, range.least, range.most));
            assert!(bounds.contains(&theirs), "{} is not {range:?} for the recorder", row.key);
        }
        let mixer = dense(include_str!("../../../trix-core/src/capture/audio/mixer.rs"));
        assert!(mixer.contains(&dense(&format!("MAX_VOLUME_PERCENT: u32 = {}", LEVEL.most))));
    }

    #[test]
    fn the_sections_hold_what_the_spec_lists() {
        let keys = |section: Section| section.rows().map(|row| row.key).collect::<Vec<_>>();
        assert_eq!(
            keys(Section::Capture),
            ["monitor_index", "fps", "replay_seconds", "gpu_priority", "capture_method"]
        );
        assert_eq!(keys(Section::Audio), ["system_volume", "mic_volume", "mic_device"]);
        assert_eq!(keys(Section::Quality), ["bitrate_kbps", "max_bitrate_kbps", "rate_control"]);
        assert!(keys(Section::Games).is_empty(), "there the games are");
        assert_eq!(keys(Section::Clips), ["clip_dir", "max_library_gb"]);
        assert!(keys(Section::Sharing).is_empty(), "none of that is in config.toml");
        assert_eq!(
            keys(Section::Trix),
            [
                "clip_hotkey",
                "screenshot_hotkey",
                "hotkey_mode",
                "screenshot_sound",
                "clip_sound",
                "clip_sound_path",
                "autostart",
                "auto_arm",
                "discord_presence"
            ]
        );
        assert_eq!(keys(Section::Updates), ["check_for_updates"]);
        assert_eq!(Section::ALL.iter().map(|one| one.rows().count()).sum::<usize>(), ROWS.len());
    }

    fn help(key: &str) -> String {
        row_of(key).unwrap().help.to_lowercase()
    }

    /// Whoever finds out about the missing pointer from their own clips calls it
    /// a bug, and is right to.
    #[test]
    fn desktop_duplication_tells_what_it_costs() {
        let help = help("capture_method");
        assert!(help.contains("cursor"));
        // What they see, not what it is called.
        assert!(help.contains("yellow border"));
        // It was true once, and it was a fault of Trix. It is mended.
        assert!(!help.contains("frame rate") && !help.contains("fewer frames"));
        let Control::List(methods) = row_of("capture_method").unwrap().control else { panic!() };
        assert!(methods.iter().any(|method| method.value == "dd"));
    }

    /// The low level sees more because it watches every key, which some
    /// anti-cheat software distrusts. The user carries that risk, so nothing may
    /// make it sound like the better of the two.
    #[test]
    fn the_low_level_is_offered_as_a_trade() {
        let help = help("hotkey_mode");
        for needed in ["anti-cheat", "does nothing", "administrator"] {
            assert!(help.contains(needed), "{needed}");
        }
        for praise in ["better", "recommended", "improved"] {
            assert!(!help.contains(praise), "{praise}");
        }
    }

    /// Refused by Windows or taken away inside the game: it looks the same, and
    /// the way out is the same setting.
    #[test]
    fn both_kinds_of_dead_hotkey_are_sent_to_the_same_setting() {
        let help = help("clip_hotkey");
        for needed in ["test does nothing", "works here", "hotkey detection"] {
            assert!(help.contains(needed), "{needed}");
        }
    }

    #[test]
    fn the_help_answers_what_would_be_asked() {
        assert!(help("screenshot_hotkey").contains("while trix is ready"));
        assert!(help("clip_sound_path").contains("mp3"));
        assert!(help("clip_sound_path").contains("10 seconds"));
        for row in &ROWS {
            let text = format!("{} {}", row.name, row.help).to_lowercase();
            assert!(
                !text.contains(" arm") && !text.contains("re-arm"),
                "{} speaks of arming",
                row.key
            );
            assert!(!text.contains("--"), "{} has a typewriter's dash", row.key);
        }
    }

    #[test]
    fn each_hotkey_has_an_answer_of_its_own() {
        let hotkeys: Vec<_> = ROWS
            .iter()
            .filter_map(|row| match row.control {
                Control::Hotkey(hotkey) => Some((row.key, hotkey)),
                _ => None,
            })
            .collect();
        assert_eq!(
            hotkeys.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            ["clip_hotkey", "screenshot_hotkey"]
        );
        for (key, hotkey) in hotkeys {
            assert_eq!(hotkey.bound, format!("{key}_bound"));
            assert_eq!(hotkey.tested, key == "clip_hotkey", "only its press is told");
        }
    }

    #[test]
    fn a_row_rests_while_what_it_belongs_to_is_off() {
        let off = config(json!({ "clip_sound": false, "autostart": false }));
        let on = config(json!({ "clip_sound": true, "autostart": true }));
        for key in ["clip_sound_path", "auto_arm"] {
            assert!(rests(key, &off) && !rests(key, &on), "{key}");
        }
        assert!(!rests("clip_sound", &off));
    }

    #[test]
    fn the_buffer_says_what_it_takes() {
        let of = |seconds: u32, target: u32, peak: u32, rate: &str| {
            memory(&config(json!({
                "replay_seconds": seconds,
                "bitrate_kbps": target,
                "max_bitrate_kbps": peak,
                "rate_control": rate,
            })))
        };
        assert_eq!(of(15, 8000, 0, "vbr"), "≈ 21.5\u{a0}MB of RAM · at most 30.5\u{a0}MB");
        assert_eq!(of(15, 8000, 10_000, "vbr"), "≈ 21.5\u{a0}MB of RAM · at most 26\u{a0}MB");
        assert_eq!(of(15, 8000, 0, "cbr"), "≈ 21.5\u{a0}MB of RAM");
        assert_eq!(
            of(15, 8000, 4000, "vbr"),
            "≈ 21.5\u{a0}MB of RAM",
            "a peak below the target is none"
        );
        assert_eq!(of(600, 20_000, 0, "vbr"), "≈ 1.6\u{a0}GB of RAM · at most 2.4\u{a0}GB");
        assert_eq!(of(600, 200_000, 200_000, "vbr"), "≈ 15.2\u{a0}GB of RAM");
        assert_eq!(of(1, 1000, 0, "cbr"), "≈ 1.3\u{a0}MB of RAM");
        assert_eq!(memory(&Config::new()), "≈ 0.6\u{a0}MB of RAM");
    }

    #[test]
    fn a_bitrate_with_a_name_shows_it() {
        for (place, (kbps, _)) in TIERS.iter().enumerate() {
            assert_eq!(Options::tiers(*kbps, false).chosen, Some(place));
        }
        let options = Options::tiers(8000, false);
        assert_eq!(options.labels[1], "Medium · 8000 kbps", "what Trix comes with keeps its name");
        assert_eq!(options.labels.last().map(String::as_str), Some("Custom…"));
        assert_eq!(options.values.last(), Some(&None), "to choose it changes nothing yet");
        assert!(TIERS.is_sorted());

        // Somebody's own number stays what it is.
        for (kbps, own) in [(9500, false), (0, false), (8000, true)] {
            assert_eq!(Options::tiers(kbps, own).chosen, Some(4), "{kbps}");
        }
        let Some(Control::Bitrate(range)) = row_of("bitrate_kbps").map(|row| row.control) else {
            panic!("the bitrate has names")
        };
        assert!(TIERS.iter().all(|(kbps, _)| (range.least..=range.most).contains(kbps)));
    }

    fn monitor(index: u32, name: &str, adapter: &str) -> Monitor {
        Monitor {
            index,
            name: name.into(),
            width: 1920,
            height: 1200,
            left: 1920 * index as i32,
            top: 0,
            model: String::new(),
            built_in: false,
            adapter: adapter.into(),
        }
    }

    #[test]
    fn a_screen_goes_by_the_number_windows_gives_it() {
        let mut screens =
            vec![monitor(0, r"\\.\DISPLAY1", "RTX"), monitor(1, r"\\.\DISPLAY3", "RTX")];
        let options = Options::monitors(&screens, 1);
        assert_eq!(
            options.labels,
            ["Display 1 · main, left · 1920×1200", "Display 3 · right · 1920×1200"]
        );
        assert_eq!((options.chosen, &options.values[1]), (Some(1), &Some(json!(1))));

        screens[1].adapter = "UHD".into();
        assert_eq!(Options::monitors(&screens, 0).labels[1], "Display 3 · right · 1920×1200 · UHD");
        assert_eq!(monitor(0, "Some name", "").label(&[]), "Some name · 1920×1200");
    }

    #[test]
    fn screens_of_the_same_size_are_told_apart() {
        let labels = |screens: &[(&str, i32, i32)]| {
            let screens: Vec<_> = (0..)
                .zip(screens)
                .map(|(index, &(model, left, top))| Monitor {
                    left,
                    top,
                    model: model.into(),
                    ..monitor(index, &format!(r"\\.\DISPLAY{}", index + 1), "RTX")
                })
                .collect();
            let labels = Options::monitors(&screens, 0).labels;
            labels.iter().map(|label| label.replace(" · 1920×1200", "")).collect::<Vec<_>>()
        };
        assert_eq!(labels(&[("DELL", 0, 0)]), ["DELL"], "nothing to tell it apart from");
        assert_eq!(
            labels(&[("DELL", 0, 0), ("LG", -1920, 90)]),
            ["DELL · main, right", "LG · left"]
        );
        assert_eq!(
            labels(&[("DELL", 0, 0), ("DELL", 1920, 0), ("", -1920, 0)]),
            ["DELL · main, middle", "DELL · right", "Display 3 · left"]
        );
        // A laptop below two screens, and four in a square.
        assert_eq!(
            labels(&[("", 0, 0), ("LG", -960, -1200), ("LG", 960, -1200)]),
            ["Display 1 · main, bottom", "LG · top left", "LG · top right"]
        );
        assert_eq!(
            labels(&[("A", 0, 0), ("A", 1920, 0), ("A", 0, 1200), ("A", 1920, 1200)]),
            ["A · main, top left", "A · top right", "A · bottom left", "A · bottom right"]
        );
        // Where the place does not say it, the number does.
        assert_eq!(
            labels(&[("A", 0, 0), ("A", 1920, 0), ("A", 3840, 0), ("A", 5760, 0)]),
            ["A · main, left", "A · Display 2 · middle", "A · Display 3 · middle", "A · right"]
        );
        assert_eq!(
            labels(&[("A", 0, 0), ("A", 0, 0)]),
            ["A · Display 1 · main", "A · Display 2 · main"]
        );
    }

    /// Windows has a name for a laptop's own screen too: the part number of its
    /// panel.
    #[test]
    fn a_built_in_screen_goes_by_that() {
        let screen = |index, model: &str, built_in, top| Monitor {
            model: model.into(),
            built_in,
            left: 0,
            top,
            ..monitor(index, r"\\.\DISPLAY1", "UHD")
        };
        let laptop = [screen(0, "NE160WUM-NXA", true, 0)];
        assert_eq!(Options::monitors(&laptop, 0).labels, ["Built-in screen · 1920×1200"]);

        let below = [screen(0, "", true, 0), screen(1, "LG", false, -1200)];
        assert_eq!(
            Options::monitors(&below, 0).labels,
            ["Built-in screen · main, bottom · 1920×1200", "LG · top · 1920×1200"]
        );

        // Some laptops have two of them, of different makes.
        let both = [screen(0, "NE160WUM-NXA", true, 0), screen(1, "B140UAN", true, 1200)];
        assert_eq!(
            Options::monitors(&both, 0).labels,
            ["Built-in screen · main, top · 1920×1200", "Built-in screen · bottom · 1920×1200"]
        );
    }

    /// Unplugged is not the same as another one chosen.
    #[test]
    fn a_screen_that_is_gone_is_still_the_chosen_one() {
        let options = Options::monitors(&[monitor(0, r"\\.\DISPLAY1", "RTX")], 2);
        assert_eq!(options.labels, ["Display 1 · 1920×1200", "Not connected"]);
        assert_eq!((options.chosen, &options.values[1]), (Some(1), &Some(json!(2))));
        assert_eq!(Options::monitors(&[], 2), Options::default(), "nobody has looked yet");
    }

    #[test]
    fn a_microphone_goes_by_its_id_and_not_by_its_name() {
        let microphone = |id: &str| Microphone { id: id.into(), name: "USB Microphone".into() };
        let two = [microphone("one"), microphone("two")];
        let options = Options::microphones(&two, "two");
        assert_eq!(options.labels, ["Windows default", "USB Microphone", "USB Microphone"]);
        assert_eq!(options.chosen, Some(2));
        assert_eq!(Options::microphones(&two, "").chosen, Some(0));

        let gone = Options::microphones(&[], "missing");
        assert_eq!(gone.labels, ["Windows default", "Selected microphone (unavailable)"]);
        assert_eq!((gone.chosen, &gone.values[1]), (Some(1), &Some(json!("missing"))));
        assert_eq!(Options::microphones(&[], "").labels, ["Windows default"]);
    }

    #[test]
    fn a_setting_nobody_knows_is_not_chosen() {
        let Control::Segments(choices) = row_of("gpu_priority").unwrap().control else { panic!() };
        assert_eq!(Options::fixed(choices, "normal").chosen, Some(1));
        assert_eq!(Options::fixed(choices, "turbo").chosen, None);
    }

    #[test]
    fn a_dead_hotkey_says_why_and_what_helps() {
        let clip = row_of("clip_hotkey").unwrap();
        let shot = row_of("screenshot_hotkey").unwrap();
        let mut set = config(json!({
            "clip_hotkey": "alt+f10",
            "screenshot_hotkey": "alt+f8",
            "hotkey_mode": "standard",
        }));
        assert_eq!(hotkey_problem(clip, None, &set), None, "the recorder has not tried yet");
        assert_eq!(hotkey_problem(clip, Some(true), &set), None);
        let taken = hotkey_problem(clip, Some(false), &set).unwrap();
        for needed in ["ALT+F10", "another program", "Pick a different", "Low level"] {
            assert!(taken.contains(needed), "{needed}: {taken}");
        }
        assert!(hotkey_problem(shot, Some(false), &set).unwrap().contains("ALT+F8"));

        // Nobody took it here. The advice they have already followed would only
        // confuse them.
        set.insert("hotkey_mode".into(), json!("low_level"));
        let refused = hotkey_problem(clip, Some(false), &set).unwrap();
        assert!(refused.contains("watch the keyboard") && refused.contains("Standard"));
        assert!(!refused.contains("another program"));

        set.remove("clip_hotkey");
        assert!(hotkey_problem(clip, Some(false), &set).unwrap().contains("That combination"));
        let method = row_of("capture_method").unwrap();
        assert_eq!(hotkey_problem(method, Some(false), &set), None);
    }
}
