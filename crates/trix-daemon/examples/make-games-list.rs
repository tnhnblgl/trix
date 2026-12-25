//! Makes `assets/games.txt`, the games that the card on Discord can name, out of the list
//! Discord has for everybody.
//!
//! Its output is committed, so building Trix asks nobody for anything. Run it before a
//! release: a game that has come out since the last time is unknown until then.
//!
//! ```text
//! Invoke-WebRequest https://discord.com/api/v9/applications/detectable -OutFile target\discord.json
//! cargo run -p trix-daemon --example make-games-list -- target\discord.json crates\trix-daemon\assets\games.txt
//! ```
//!
//! What a line of it says stands in `src/known.rs`, which reads it.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;

/// They are on the list and are no games. Nobody plays them, and nobody clips them.
const TOOLS: [&str; 47] = [
    "3DMark",
    "AI Image Generator",
    "AppGameKit Classic",
    "Aseprite",
    "CPUCores :: Maximize Your FPS",
    "Construct 2 Free",
    "DPET : Desktop Pet Engine",
    "DSX",
    "DayZ Server",
    "Discord Bot Maker",
    "Disney Dreamlight Valley - Avatar Designer Tool",
    "Driver Booster 5 for Steam",
    "Ezbench",
    "FireAlpaca SE",
    "Game Master Engine",
    "GameMaker",
    "Gravity Sketch VR",
    "How 2 Escape - Companion App",
    "HudSight - custom crosshair overlay",
    "IRFaceRig",
    "Illwinter's Floorplan Generator",
    "Krita",
    "Live2DViewerEX",
    "Lossless Scaling",
    "Monster Hunter Wilds Benchmark",
    "Movavi Video Suite",
    "MyDockFinder",
    "OCCT",
    "OVRdrop",
    "PlayClaw 7",
    "RPG Maker 2003",
    "RPG Maker MV",
    "RPG Maker MZ",
    "RPG Maker VX Ace",
    "RPG Maker VX Ace Lite",
    "RPG Maker XP",
    "SRPG Studio",
    "Satisfactory Modeler",
    "Skyrim Special Edition: Creation Kit",
    "Smart Game Booster",
    "Source Filmmaker",
    "The RPG Engine",
    "The Witcher 3 REDkit",
    "VBridger",
    "VRMark",
    "Visual Novel Maker",
    "VoiceAttack",
];

/// Names that begin a word of a game for adults. Discord marks most of these games, but
/// not all. One too many does no harm: for these the card says what it says without a game.
const ADULT: [&str; 26] = [
    "anime girls",
    "bondage",
    "boob",
    "breeding",
    "femboy",
    "fetish",
    "futa",
    "harem",
    "hentai",
    "hotties",
    "kinki",
    "lewd",
    "lust",
    "massage",
    "milf",
    "monster girl",
    "nsfw",
    "pussy",
    "seduce",
    "sex",
    "stepbro",
    "stepmom",
    "succubus",
    "waifu",
    "washing machine",
    "wife next door",
];

/// Much played, and Discord's list has their program wrong or not at all. The program, what
/// the card calls the game, and the game on the list whose logo it gets.
const BY_HAND: [(&str, &str, &str); 13] = [
    // Started without Steam. With it, it is a `hl.exe`, see `known.rs`.
    ("cstrike.exe", "Counter-Strike", "Counter-Strike"),
    ("fivem_gtaprocess.exe", "FiveM", "Grand Theft Auto V Legacy"),
    ("redm_gtaprocess.exe", "RedM", "Red Dead Redemption 2"),
    ("forzahorizon6.exe", "Forza Horizon 6", "Forza Horizon 6"),
    ("muck.exe", "Muck", "Muck"),
    ("pointblank.exe", "Point Blank", "Point Blank"),
    ("pummelparty.exe", "Pummel Party", "Pummel Party"),
    ("half-life 2/hl2.exe", "Half-Life 2", "Half-Life 2"),
    ("team fortress 2/hl2.exe", "Team Fortress 2", "Team Fortress 2"),
    ("team fortress 2/tf.exe", "Team Fortress 2", "Team Fortress 2"),
    ("tf_win64.exe", "Team Fortress 2", "Team Fortress 2"),
    // Two games have it on the list, and the other one's is another.
    ("t6sp.exe", "Call of Duty: Black Ops II", "Call of Duty: Black Ops II"),
    ("tmforever.exe", "TrackMania Nations Forever", "TrackMania Nations Forever"),
];

/// A game as its lines have it. Both are empty for one that the card keeps to itself.
#[derive(Clone, PartialEq)]
struct Game {
    name: String,
    logo: String,
}

/// The name of the file, and the folders it has to lie in, which may be none.
fn apart(program: &str) -> (String, String) {
    let (folders, file) = program.rsplit_once('/').unwrap_or(("", program));
    (file.to_string(), folders.to_string())
}

/// Without the signs that stand for who owns it.
fn tidy(name: &str) -> String {
    let name: String = name.chars().filter(|letter| !"™®©\u{200b}".contains(*letter)).collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry[key].as_str().unwrap_or_default()
}

/// Where Discord keeps the logo: its own if there is one, or else the picture of the box.
fn logo(entry: &Value) -> String {
    let picture = [text(entry, "icon_hash"), text(entry, "cover_image_hash")];
    let picture = picture.into_iter().find(|hash| !hash.is_empty());
    picture.map(|hash| format!("{}/{hash}", text(entry, "id"))).unwrap_or_default()
}

fn is_for_adults(entry: &Value) -> bool {
    let marked = entry["themes"].as_array().into_iter().flatten().any(|theme| theme == "Erotic");
    let name = text(entry, "name").to_lowercase();
    marked
        || ADULT.iter().any(|word| {
            name.match_indices(word).any(|(at, _)| !name[..at].ends_with(char::is_alphanumeric))
        })
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        bail!("usage: make-games-list <what Discord answered> <games.txt>");
    };
    let read = std::fs::read_to_string(&from).with_context(|| format!("reading {from}"))?;
    let entries: Vec<Value> = serde_json::from_str(&read).context("this is no list of games")?;

    // Sorted by the file, letter by letter as Rust compares them: `known.rs` relies on it.
    let mut lines: BTreeMap<(String, String), Game> = BTreeMap::new();
    let mut hidden = 0;
    // Of several games with the same program the one with the shortest name counts, which is
    // the one that is no trial, no beta and no special edition.
    let mut sorted: Vec<&Value> = entries.iter().collect();
    sorted.sort_by_key(|entry| (logo(entry).is_empty(), text(entry, "name").len()));
    for entry in sorted {
        let name = tidy(text(entry, "name"));
        if name.is_empty() || TOOLS.contains(&name.as_str()) {
            continue;
        }
        let game = if is_for_adults(entry) {
            hidden += 1;
            Game { name: String::new(), logo: String::new() }
        } else {
            Game { name, logo: logo(entry) }
        };
        for program in entry["executables"].as_array().into_iter().flatten() {
            let path = text(program, "name").to_lowercase();
            let launcher = program["is_launcher"] == true;
            // `>` stands before a program that only its arguments tell apart, and Trix does
            // not ask for those. `hl2.exe` is one of them: it runs a dozen games.
            let several = path.starts_with('>') || path == "hl2.exe";
            if text(program, "os") != "win32" || launcher || several || path.contains('\t') {
                continue;
            }
            lines.entry(apart(&path)).or_insert_with(|| game.clone());
        }
    }
    for (program, name, of) in BY_HAND {
        let with_logo = entries.iter().filter(|entry| tidy(text(entry, "name")) == of);
        let entry = with_logo.min_by_key(|entry| logo(entry).is_empty());
        let logo = logo(entry.with_context(|| format!("{of:?} is no longer on the list"))?);
        let (file, folders) = apart(program);
        if folders.is_empty() {
            lines.retain(|(known, _), _| *known != file);
        }
        lines.insert((file, folders), Game { name: name.to_string(), logo });
    }
    // A program that is the same game wherever it lies needs to be there only once.
    let anywhere: BTreeMap<String, Game> = lines
        .iter()
        .filter(|((_, folders), _)| folders.is_empty())
        .map(|((file, _), game)| (file.clone(), game.clone()))
        .collect();
    lines.retain(|(file, folders), game| {
        folders.is_empty() || anywhere.get(file).is_none_or(|other| other != game)
    });

    let mut list = String::new();
    for ((file, folders), Game { name, logo }) in &lines {
        ensure!(!format!("{file}{folders}{name}{logo}").contains(['\t', '\n', '\r']), "{name:?}");
        list += &format!("{file}\t{folders}\t{name}\t{logo}\n");
    }
    std::fs::write(&to, &list).with_context(|| format!("writing {to}"))?;
    let named: std::collections::BTreeSet<_> = lines.values().map(|game| &game.name).collect();
    println!(
        "{} programs of {} games, {hidden} on Discord's list kept silent, {} bytes",
        lines.len(),
        named.len(),
        list.len()
    );
    Ok(())
}
