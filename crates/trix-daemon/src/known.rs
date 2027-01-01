//! What Trix knows by itself about the program in front: which game it is, what that is
//! called and where its logo is.
//!
//! Two lists come with it. They are made from Discord's own and from what Steam says about
//! that, by `scripts/games-list.ps1` and `examples/make-games-list.rs`. What came out after
//! them is on neither, and only a game of Steam is still known then (`steam.rs`).
//!
//! One has a line for each program, sorted by its file:
//!
//! ```text
//! cs2.exe    win64    Counter-Strike 2    1158877933042143272/558f5a26ecb3b17c3dea3d15c1df537a
//! ```
//!
//! The file, the folders it has to lie in, which may be none, the name of the game and its
//! logo, with a tab between them.
//!
//! The other has a line for each number on Steam, sorted by that, with the logo, or what
//! there is to say instead. Discord adds new games without their program, so this is the one
//! that knows them. Their names are not in it: Steam has written them down beside the game.
//!
//! ```text
//! 730    1158877933042143272/558f5a26ecb3b17c3dea3d15c1df537a
//! 1840   no game
//! ```
//!
//! They are searched where they lie. In memory they would be two megabytes that the recorder
//! keeps for one short question each time another program comes to the front.

use crate::presence::Named;
use crate::steam::Installed;

const BY_PROGRAM: &str = include_str!("../assets/games.txt");
const ON_STEAM: &str = include_str!("../assets/steam.txt");

/// Programs that run more than one game. How the title of the window begins says which, and
/// the last one is a program that only this game has.
const BY_TITLE: [(&str, &str, &str); 5] = [
    ("java.exe", "Minecraft", "minecraft.windows.exe"),
    ("javaw.exe", "Minecraft", "minecraft.windows.exe"),
    ("javaw.exe", "Lunar Client", "minecraft.windows.exe"),
    ("hl.exe", "Counter-Strike", "cstrike.exe"),
    ("hl.exe", "Condition Zero", "cstrike.exe"),
];

/// What is known about a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Known {
    Game(Named),
    /// It counts as a game only if the user says so, with a place on their own list.
    NoGame,
    /// Steam has been asked, and says in a moment what it is.
    NotYet,
}

impl Known {
    /// A game as a list has it. Discord goes to the logo, not Trix.
    fn game(name: &str, logo: &str) -> Self {
        let place = || format!("https://cdn.discordapp.com/app-icons/{logo}.png?size=256");
        Self::Game(Named { name: name.to_string(), logo: (!logo.is_empty()).then(place) })
    }
}

/// Whether it takes the title of the window to know what this program runs.
pub(crate) fn takes_the_title(exe: &str) -> bool {
    BY_TITLE.iter().any(|(program, ..)| exe.eq_ignore_ascii_case(program))
}

/// The game whose program lies at `path`. `title` is what stands on its window, for the few
/// programs that [`takes_the_title`] is true of.
pub(crate) fn find(path: &str, title: &str) -> Option<Known> {
    find_in(BY_PROGRAM, path, title)
}

/// What Steam has installed there.
pub(crate) fn on_steam(app: &Installed) -> Option<Known> {
    on_steam_in(ON_STEAM, app)
}

fn on_steam_in(list: &str, app: &Installed) -> Option<Known> {
    let number = |line: &str| line.split('\t').next()?.parse::<u32>().ok();
    let line = from(list, |line| number(line) < Some(app.number)).next()?;
    let logo = line.split('\t').nth(1).filter(|_| number(line) == Some(app.number))?;
    Some(match logo {
        "no game" => Known::NoGame,
        logo => Known::game(&app.name, logo),
    })
}

fn find_in(list: &str, path: &str, title: &str) -> Option<Known> {
    let path = path.to_lowercase().replace('\\', "/");
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", &path));
    // Minecraft writes this on the window of a server.
    let titled = BY_TITLE.iter().find(|(program, begins, _)| {
        *program == file && title.starts_with(begins) && !title.starts_with("Minecraft server")
    });
    let file = titled.map_or_else(|| without_build(file), |(.., only)| (*only).to_string());
    lines_of(list, &file)
        .filter(|(within, ..)| lies_in(folders, within))
        .max_by_key(|(within, ..)| within.len())
        .map(|(_, name, logo)| Known::game(name, logo))
}

/// FiveM and RedM call their program after the build of the game that runs in it:
/// `FiveM_b3258_GTAProcess.exe`.
fn without_build(file: &str) -> String {
    let build = file.split_once("_b").and_then(|(name, rest)| {
        let rest = rest.trim_start_matches(|letter: char| letter.is_ascii_digit());
        rest.starts_with("_gtaprocess").then(|| format!("{name}{rest}"))
    });
    build.unwrap_or_else(|| file.to_string())
}

/// Whether `folders` ends with `within`, and does not only look like it.
fn lies_in(folders: &str, within: &str) -> bool {
    let before = folders.strip_suffix(within);
    before.is_some_and(|before| within.is_empty() || before.is_empty() || before.ends_with('/'))
}

/// The lines for this file: the folders in them, the name of the game and its logo.
fn lines_of<'a>(
    list: &'a str,
    file: &'a str,
) -> impl Iterator<Item = (&'a str, &'a str, &'a str)> + 'a {
    let lines = from(list, |line| line.split('\t').next().unwrap_or_default() < file);
    lines.map_while(move |line| {
        let mut parts = line.split('\t');
        let same = parts.next()? == file;
        let rest = (parts.next()?, parts.next()?, parts.next()?);
        same.then_some(rest)
    })
}

/// The lines of a sorted list, from the first one on that does not come `before` what is
/// looked for.
fn from(list: &str, before: impl Fn(&str) -> bool) -> std::str::Lines<'_> {
    // Both ends are always the start of a line or the end of the list.
    let (mut low, mut high) = (0, list.len());
    while low < high {
        let middle = low + (high - low) / 2;
        let left = &list.as_bytes()[..middle];
        let start = left.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
        if before(list[start..].lines().next().unwrap_or_default()) {
            let end = list.as_bytes()[middle..].iter().position(|byte| *byte == b'\n');
            low = end.map_or(list.len(), |at| middle + at + 1);
        } else {
            high = start;
        }
    }
    // `lines` also takes a line end with two characters, which git may have made of one.
    list[low..].lines()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the card calls it.
    fn called(known: Option<Known>) -> Option<String> {
        known.map(|known| match known {
            Known::Game(game) => game.name,
            other => panic!("{other:?} is no game"),
        })
    }

    fn name(path: &str) -> Option<String> {
        called(find(path, ""))
    }

    #[test]
    fn a_program_is_known_by_its_file_and_its_folders() {
        let steam = r"D:\SteamLibrary\steamapps\common";
        let cs2 = format!(r"{steam}\Counter-Strike Global Offensive\game\bin\win64\cs2.exe");
        let Some(Known::Game(cs2)) = find(&cs2, "") else { panic!("everybody knows it") };
        assert_eq!(cs2.name, "Counter-Strike 2");
        let logo = cs2.logo.expect("and its logo");
        let place = "https://cdn.discordapp.com/app-icons/1158877933042143272/";
        assert!(logo.starts_with(place) && logo.ends_with(".png?size=256"), "{logo}");

        for (path, game) in [
            (
                r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
                "VALORANT",
            ),
            (r"C:\Riot Games\League of Legends\Game\League of Legends.exe", "League of Legends"),
            (
                r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteClient-Win64-Shipping.exe",
                "Fortnite",
            ),
            (
                r"C:\Program Files\WindowsApps\Microsoft.MinecraftUWP_1.21\Minecraft.Windows.exe",
                "Minecraft",
            ),
            (r"D:\Games\Metin2\metin2client.exe", "Metin2"),
            (r"D:\steamapps\common\Garrysmod\hl2.exe", "Garry's Mod"),
            (r"D:\steamapps\common\Team Fortress 2\tf_win64.exe", "Team Fortress 2"),
            (r"D:\steamapps\common\Half-Life 2\hl2.exe", "Half-Life 2"),
            (r"C:\x\FiveM.app\data\cache\subprocess\FiveM_b3258_GTAProcess.exe", "FiveM"),
        ] {
            assert_eq!(name(path).as_deref(), Some(game), "{path}");
        }
        // Many games have a `game.exe`, and nothing is one because of that alone.
        for path in
            [r"C:\Work\game.exe", r"C:\Program Files\Google\Chrome\chrome.exe", "", "cs2.exe"]
        {
            assert_eq!(name(path), None, "{path}");
        }
    }

    #[test]
    fn a_program_that_runs_many_games_is_told_by_its_window() {
        let java = r"C:\Users\x\runtime\bin\javaw.exe";
        let of = |path, title| called(find(path, title));
        assert!(takes_the_title("JavaW.exe") && !takes_the_title("cs2.exe"));
        for title in ["Minecraft 1.21.4 - Singleplayer", "Minecraft* 1.20.1", "Lunar Client 1.8.9"]
        {
            assert_eq!(of(java, title).as_deref(), Some("Minecraft"), "{title}");
        }
        for title in ["", "Minecraft server", "Accounts of Minecraft"] {
            assert_eq!(of(java, title), None, "{title}");
        }
        let hl = |title| of(r"C:\hl\hl.exe", title);
        assert_eq!(hl("Counter-Strike").as_deref(), Some("Counter-Strike"));
        assert_eq!(hl("Half-Life").as_deref(), Some("Half-Life"));
        assert_eq!(of(r"C:\x\cs2.exe", "Minecraft"), None, "nobody asked for the title");
    }

    #[test]
    fn the_folders_that_say_most_decide() {
        let list =
            "a.exe\t\tAnywhere\t\na.exe\tbin/x\tDeep\t1/a\na.exe\tx\tNear\t\nb.exe\ty\tB\t\n";
        let of = |path| find_in(list, path, "");
        let game = |name| Some(Known::Game(Named { name: String::from(name), logo: None }));
        let deep = called(of(r"C:\bin\x\A.EXE"));
        assert_eq!(deep.as_deref(), Some("Deep"));
        assert_eq!(of(r"C:\other\x\a.exe"), game("Near"));
        assert_eq!(of(r"C:\ax\a.exe"), game("Anywhere"), "`ax` is not `x`");
        assert_eq!(of(r"x\a.exe"), game("Near"));
        assert_eq!(of(r"C:\y\b.exe"), game("B"));
        assert_eq!(of(r"C:\b.exe"), None);
        assert_eq!(of(r"C:\c.exe"), None);
        assert_eq!(find_in("", r"C:\a.exe", ""), None);
    }

    /// Git makes two characters of a line end on some computers, and the one that builds the
    /// releases is one of them.
    #[test]
    fn the_end_of_a_line_is_no_part_of_the_logo() {
        let game = find_in("a.exe\t\tA\t1/a\r\nb.exe\t\tB\t2/b\r\n", r"C:\a.exe", "");
        assert_eq!(game, Some(Known::game("A", "1/a")));
    }

    /// The search relies on the order, and Discord on the rest.
    #[test]
    fn every_line_of_the_list_can_be_found_and_shown() {
        let mut before = ("", "");
        let mut count = 0;
        for line in BY_PROGRAM.lines() {
            let parts: Vec<_> = line.split('\t').collect();
            let [file, within, name, logo] = parts[..] else { panic!("{line:?}") };
            assert!(before < (file, within), "{line:?} is in the wrong place");
            before = (file, within);
            assert_eq!(file, file.to_lowercase());
            assert!(!file.contains('/') && !within.ends_with('/'), "{line:?}");
            let length = name.encode_utf16().count();
            assert!((1..100).contains(&length), "{line:?} has no name that fits");
            let picture = logo.split_once('/').is_some_and(|(id, hash)| {
                id.bytes().all(|byte| byte.is_ascii_digit()) && hash.len() == 32
            });
            assert!(logo.is_empty() || picture, "{line:?}");
            count += 1;
            // All of it would take a debug build a while.
            if count % 50 == 0 {
                let found = self::name(&format!("c:/{within}/{file}"));
                assert_eq!(found.as_deref(), Some(name), "{line:?}");
            }
        }
        assert!(count > 5_000, "{count} lines are not the whole list");
    }

    fn app(number: u32) -> Installed {
        Installed { number, name: "As Steam says".to_string() }
    }

    #[test]
    fn a_game_on_steam_is_known_by_its_number() {
        let Some(Known::Game(rob_run)) = on_steam(&app(4_262_460)) else {
            panic!("Discord has it, and not its program")
        };
        assert_eq!(rob_run.name, "As Steam says");
        let logo = rob_run.logo.expect("and its logo");
        let place = "https://cdn.discordapp.com/app-icons/1566301766029410356/";
        assert!(logo.starts_with(place) && logo.ends_with(".png?size=256"), "{logo}");
        // Every Call of Duty has this one, and their programs say which it is.
        assert_eq!(on_steam(&app(1_938_090)), None);

        let list = "7\t1/a\n10\t2/b\n200\tno game\n300\t\n";
        // Git may have made two characters of a line end, as in the other list.
        for list in [list, &list.replace('\n', "\r\n")] {
            let of = |number| on_steam_in(list, &app(number));
            assert_eq!(of(7), Some(Known::game("As Steam says", "1/a")));
            assert_eq!(of(10), Some(Known::game("As Steam says", "2/b")));
            assert_eq!(of(200), Some(Known::NoGame));
            assert_eq!(of(300), Some(Known::game("As Steam says", "")));
            for number in [0, 1, 8, 30, 301, u32::MAX] {
                assert_eq!(of(number), None, "{number}");
            }
        }
        assert_eq!(on_steam_in("", &app(7)), None);
    }

    #[test]
    fn every_number_can_be_found_and_shown() {
        let (mut before, mut count) = (0, 0);
        for line in ON_STEAM.lines() {
            let (number, logo) = line.split_once('\t').unwrap();
            let number = number.parse().unwrap();
            assert!(before < number, "{line:?} is in the wrong place");
            before = number;
            let picture = logo.split_once('/').is_some_and(|(id, hash)| {
                id.bytes().all(|byte| byte.is_ascii_digit()) && hash.len() == 32
            });
            assert!(["", "no game"].contains(&logo) || picture, "{line:?}");
            count += 1;
            if count % 50 == 0 {
                let known = match logo {
                    "no game" => Known::NoGame,
                    logo => Known::game("As Steam says", logo),
                };
                assert_eq!(on_steam(&app(number)), Some(known), "{line:?}");
            }
        }
        assert!(count > 15_000, "{count} lines are not the whole list");
    }
}
