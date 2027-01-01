//! Makes `assets/games.txt` and `assets/steam.txt`, the games that the card on Discord can
//! name, out of the list Discord has for everybody and what Steam says about it.
//!
//! Both are committed, so building Trix asks nobody for anything. They are made before a
//! release, by `scripts\games-list.ps1`, which gets what this needs:
//!
//! ```text
//! make-games-list <what Discord answered>
//! make-games-list <what Discord answered> <what Steam answered> <the folder for both>
//! ```
//!
//! The first says which numbers on Steam there are on Discord's list, for the script to ask
//! about. Steam's answers are one line for each that it has: the number and its type. What the
//! lines made of it say stands in `src/known.rs`, which reads them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;
use trix_core::steam::{Kind, kind, tidy};

/// They are on the list and are no games, and Steam does not say so. Nobody plays them, and
/// nobody clips them.
const TOOLS: [&str; 9] = [
    "AI Image Generator",
    "Construct 2 Free",
    "DPET : Desktop Pet Engine",
    "DayZ Server",
    "Disney Dreamlight Valley - Avatar Designer Tool",
    "Game Master Engine",
    "How 2 Escape - Companion App",
    "Monster Hunter Wilds Benchmark",
    "The RPG Engine",
];

/// Programs that come with many games and are none. On the list each of them is one.
const HELPERS: [&str; 1] = ["easyanticheat_eos_setup.exe"];

/// What stands in `steam.txt` in place of a logo.
const IS_NO_GAME: &str = "no game";

/// One number on Steam and several games in one folder, each with a program of its own. For
/// these the program says more: this one is all of Call of Duty since Modern Warfare II.
const SEVERAL: [u32; 1] = [1_938_090];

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

/// A game as its lines have it.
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

fn text<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry[key].as_str().unwrap_or_default()
}

/// Where Discord keeps the logo: its own if there is one, or else the picture of the box.
fn logo(entry: &Value) -> String {
    let picture = [text(entry, "icon_hash"), text(entry, "cover_image_hash")];
    let picture = picture.into_iter().find(|hash| !hash.is_empty());
    picture.map(|hash| format!("{}/{hash}", text(entry, "id"))).unwrap_or_default()
}

/// The numbers it has on Steam. A game can have several, and one that is not there has none.
fn numbers(entry: &Value) -> Vec<u32> {
    let shops = entry["third_party_skus"].as_array().into_iter().flatten();
    let on_steam = shops.filter(|shop| shop["distributor"] == "steam");
    on_steam.filter_map(|shop| text(shop, "id").parse().ok()).collect()
}

/// What Steam says about the numbers that it has in its store.
fn what_steam_said(from: &str) -> Result<BTreeMap<u32, Kind>> {
    let read = std::fs::read_to_string(from).with_context(|| format!("reading {from}"))?;
    let said = read.lines().map(|line| {
        let parts = line.split_once(' ');
        let (number, of) = parts.with_context(|| format!("{line:?} says too little"))?;
        Ok((number.parse()?, kind(of.parse()?)))
    });
    said.collect()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(from) = args.first() else { bail!("the top of this file says what it takes") };
    let read = std::fs::read_to_string(from).with_context(|| format!("reading {from}"))?;
    let entries: Vec<Value> = serde_json::from_str(&read).context("this is no list of games")?;
    match &args[1..] {
        [] => {
            for number in entries.iter().flat_map(numbers).collect::<BTreeSet<_>>() {
                println!("{number}");
            }
            Ok(())
        }
        [steam, assets] => make(&entries, &what_steam_said(steam)?, Path::new(assets)),
        _ => bail!("the top of this file says what it takes"),
    }
}

fn make(entries: &[Value], steam: &BTreeMap<u32, Kind>, assets: &Path) -> Result<()> {
    // Sorted by the file, letter by letter as Rust compares them: `known.rs` relies on it.
    let mut lines: BTreeMap<(String, String), Game> = BTreeMap::new();
    // By the number, for the same reason.
    let mut by_number: BTreeMap<u32, String> = BTreeMap::new();
    // Of several games with the same program the one with the shortest name counts, which is
    // the one that is no trial, no beta and no special edition.
    let mut sorted: Vec<&Value> = entries.iter().collect();
    sorted.sort_by_key(|entry| (logo(entry).is_empty(), text(entry, "name").len()));
    for entry in sorted {
        let name = tidy(text(entry, "name"));
        if name.is_empty() {
            continue;
        }
        // Steam does not have all of them any more, or not yet. Discord's word has to do then.
        let said: Vec<Kind> =
            numbers(entry).iter().filter_map(|it| steam.get(it)).copied().collect();
        // Of a game with several numbers one can be its music.
        let no_game =
            TOOLS.contains(&name.as_str()) || !(said.is_empty() || said.contains(&Kind::Game));
        for number in numbers(entry) {
            let is_none = no_game || steam.get(&number) == Some(&Kind::NoGame);
            let line = if is_none { IS_NO_GAME.to_string() } else { logo(entry) };
            by_number.entry(number).or_insert(line);
        }
        if no_game {
            continue;
        }
        let game = Game { name, logo: logo(entry) };
        for program in entry["executables"].as_array().into_iter().flatten() {
            let path = text(program, "name").to_lowercase();
            let launcher = program["is_launcher"] == true;
            // `>` stands before a program that only its arguments tell apart, and Trix does
            // not ask for those. `hl2.exe` is one of them: it runs a dozen games.
            let several = path.starts_with('>') || path == "hl2.exe";
            if text(program, "os") != "win32" || launcher || several || path.contains('\t') {
                continue;
            }
            let (file, folders) = apart(&path);
            if !HELPERS.contains(&file.as_str()) {
                lines.entry((file, folders)).or_insert_with(|| game.clone());
            }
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
    std::fs::write(assets.join("games.txt"), &list).context("writing games.txt")?;
    let named: BTreeSet<_> = lines.values().map(|game| &game.name).collect();
    println!("{} programs of {} games, {} bytes", lines.len(), named.len(), list.len());

    by_number.retain(|number, _| !SEVERAL.contains(number));
    let mut list = String::new();
    for (number, logo) in &by_number {
        list += &format!("{number}\t{logo}\n");
    }
    std::fs::write(assets.join("steam.txt"), &list).context("writing steam.txt")?;
    let with = |what: &str| by_number.values().filter(|line| *line == what).count();
    println!(
        "{} numbers on Steam: {} no games, {} without a logo, {} bytes",
        by_number.len(),
        with(IS_NO_GAME),
        with(""),
        list.len()
    );
    Ok(())
}
